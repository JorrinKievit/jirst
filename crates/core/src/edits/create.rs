//! New work items: their temporary ids, what goes along when Jira makes one, and how the real id
//! takes over.

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ureq::http::Method;

use super::{
    Change, Edit, EditError, EditState, Person, StatusRef, Subject, fields, files, jira_time,
    send::{MARKER, Next},
    stored::{
        self, STILL_WORKING, add, creates, delete, edits_of, fail, is_in_circle, me, read_edit,
        read_edits, refresh_facts, set_after, undo, value_before, waiting_for, write,
    },
};
use crate::{
    api::{ApiError, BATCH, Client, list, text, work_item_id},
    details,
    forms::create_fields,
    goals,
    model::WorkItem,
    store::{
        Store, StoreError, read_setting, read_work_time, save_work_item, set_setting,
        work_item_in_jira,
    },
    sync::{IDS_PAGE, SyncError, SyncEvent, Syncer},
};

/// Ids from here up to `i64::MAX` are temporary.
pub const NOT_IN_JIRA: u64 = 1 << 62;
/// The work items that Jirst made: their ids in Jira, with the time and the marker.
const MADE: &str = "sync.made";
/// The temporary ids of the last ones with their real ids, for what someone began before that came.
pub(super) const REAL_IDS: &str = "sync.real_ids";
const KEEP_REAL_IDS: usize = 500;
/// How long Jira's search may not know a work item that it just made.
const SEARCH_IS_BEHIND: TimeDelta = TimeDelta::minutes(5);

const WORK_TYPE: &str = "issuetype";
const PARENT: &str = "parent";
const ASSIGNEE: &str = "assignee";

/// A work item that Jira doesn't have yet.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct NewItem {
    /// As Jira gives them, just like the values of the fields.
    pub space: Value,
    pub work_type: Value,
    pub fields: Map<String, Value>,
    /// The one to show until Jira answers.
    pub status: StatusRef,
    /// Someone picked that status, so it has to become that.
    pub chosen: bool,
}

/// A temporary id for a new work item. Random, so later steps can use it before it is saved.
pub fn new_id() -> u64 {
    // The system can always give these. Without them there would be no key for the local copy.
    let random = getrandom::u64().expect("no random numbers");
    NOT_IN_JIRA | (random & (NOT_IN_JIRA - 1))
}

/// Whether this is a temporary id.
pub fn is_new(id: u64) -> bool {
    (NOT_IN_JIRA..=i64::MAX as u64).contains(&id)
}

/// What a new work item has for a key. No key in Jira has a colon.
pub fn new_key(id: u64) -> String {
    format!("new:{id}")
}

/// The id of a work item, such as the value of a parent.
pub(super) fn item_in(value: &Value) -> Option<u64> {
    match &value["id"] {
        Value::String(id) => id.parse().ok(),
        id => id.as_u64(),
    }
}

impl NewItem {
    pub(super) fn parent(&self) -> Option<u64> {
        item_in(self.fields.get(PARENT)?)
    }

    pub(super) fn summary(&self) -> &str {
        let summary = self.fields.get("summary").and_then(Value::as_str);
        summary.unwrap_or_default()
    }

    /// Makes a change part of it.
    fn take(&mut self, change: &Change) {
        let (field, value) = match change {
            Change::Status { to, .. } => {
                (self.status, self.chosen) = (to.clone(), true);
                return;
            }
            Change::Field { field, to, .. } if field == WORK_TYPE => {
                self.work_type = to.clone();
                return;
            }
            Change::Field { field, to, .. } => (field.as_str(), to.clone()),
            Change::Assignee { to, .. } => {
                (ASSIGNEE, to.as_ref().map_or(Value::Null, Person::json))
            }
            Change::Items {
                field, add, remove, ..
            } => {
                let mut all = Value::Object(std::mem::take(&mut self.fields));
                fields::put_items(&mut all, field, add, remove);
                if let Value::Object(all) = all {
                    self.fields = all;
                }
                return;
            }
            _ => return,
        };
        match details::is_empty(field, &value) {
            true => drop(self.fields.remove(field)),
            false => drop(self.fields.insert(field.into(), value)),
        }
    }
}

/// A new work item with its waiting edits in it.
struct Changed {
    new: NewItem,
    /// Those edits.
    taken: Vec<Edit>,
    /// Fields that someone filled in and another work type doesn't have, with their names. They
    /// are still in `new`.
    misfits: Vec<(String, String)>,
}

/// `only_alone` is for what goes to Jira with it: it leaves out goals, and the edits that wait for
/// something besides this work item.
fn with_changes(db: &Connection, create: &Edit, only_alone: bool) -> Result<Changed, StoreError> {
    let old = new_in(create)?;
    let mut waiting = edits_of(db, create.item)?;
    waiting.retain(|edit| {
        edit.state == EditState::Waiting
            && edit.id != create.id
            && (!only_alone || edit.after.iter().all(|id| *id == create.id))
    });
    let mut changed = Changed {
        new: old.clone(),
        taken: Vec::new(),
        misfits: Vec::new(),
    };
    // First, because it decides what the others can be about.
    let is_type = |edit: &Edit| edit.change.field() == Some(WORK_TYPE);
    let (types, others): (Vec<_>, Vec<_>) = waiting.into_iter().partition(is_type);
    for edit in types {
        changed.new.take(&edit.change);
        changed.taken.push(edit);
    }
    let form_of = |work_type: &Value| {
        let id = |value: &Value| value["id"].as_str().unwrap_or_default().to_string();
        create_fields(db, &id(&old.space), &id(work_type))
    };
    let form = form_of(&changed.new.work_type)?;
    let has = |field: &str| {
        let mut fields = form.iter().flatten();
        fields.any(|it| it.id == field)
    };
    if form.is_some() && changed.new.work_type["id"] != old.work_type["id"] {
        let before = form_of(&old.work_type)?.unwrap_or_default();
        for field in old.fields.keys().filter(|field| !has(field)) {
            let name = before.iter().find(|it| it.id == *field);
            let name = name.map_or(field, |it| &it.name);
            changed.misfits.push((field.clone(), name.clone()));
        }
    }
    // The time that is left after logging some can't go before that.
    let mut logged = false;
    for edit in others {
        let is_time = edit.queue() == Subject::Time(edit.item);
        let fits = match &edit.change {
            _ if is_time && logged => false,
            Change::Status { .. } => !edit.change.is_filled_in(),
            // Jira would say nothing, and not have them. People do see them.
            Change::Items { field, .. } if only_alone && goals::is_goals(db, field)? => false,
            Change::Assignee { .. } | Change::Field { .. } | Change::Items { .. } => {
                let field = edit.change.field().unwrap_or(ASSIGNEE);
                // What it already has goes to Jira anyway, so rather the new value.
                let goes = old.fields.contains_key(field)
                    && !changed.misfits.iter().any(|(misfit, _)| misfit == field);
                has(field) || goes
            }
            _ => false,
        };
        logged |= is_time && !fits;
        if fits {
            changed.new.take(&edit.change);
            changed.taken.push(edit);
        }
    }
    Ok(changed)
}

fn new_in(create: &Edit) -> Result<&NewItem, StoreError> {
    match &create.change {
        Change::Create(new) => Ok(new),
        _ => Err(StoreError::Damaged),
    }
}

/// The edit that makes this new work item.
pub(super) fn create_of(db: &Connection, item: u64) -> Result<Option<Edit>, StoreError> {
    let edits = edits_of(db, item)?;
    Ok(edits.into_iter().find(Edit::is_create))
}

/// The parent that a new work item goes to Jira with.
fn parent_of(db: &Connection, create: &Edit) -> Result<Option<u64>, StoreError> {
    if !create.is_untouched() {
        // It went already. Another parent follows as an edit.
        return Ok(new_in(create)?.parent());
    }
    let changed = with_changes(db, create, false)?;
    let is_misfit = changed.misfits.iter().any(|(field, _)| field == PARENT);
    Ok(changed.new.parent().filter(|_| !is_misfit))
}

/// Works out again what a new work item waits for: its parent, when that is new too.
pub(super) fn wait_for_parent(saving: &Transaction, item: u64) -> Result<(), StoreError> {
    let Some(create) = create_of(saving, item)? else {
        return Ok(());
    };
    let mut after = create.after.clone();
    let others = creates(saving, &after)?;
    after.retain(|id| !others.contains(id));
    let parent = parent_of(saving, &create)?.filter(|id| is_new(*id) && *id != item);
    if let Some(parent) = parent
        && let Some(parent) = create_of(saving, parent)?
    {
        after.push(parent.id);
    }
    if after != create.after {
        set_after(saving, create.id, &after)?;
    }
    Ok(())
}

/// The first change of a parent among the new work items above this one.
pub(super) fn choice_above(saving: &Transaction, item: u64) -> Result<Option<Edit>, StoreError> {
    let (mut at, mut seen) = (item, HashSet::new());
    while seen.insert(at)
        && let Some(create) = create_of(saving, at)?
        && let Some(parent) = parent_of(saving, &create)?
    {
        let choice = edits_of(saving, at)?
            .into_iter()
            .rfind(|edit| edit.change.field() == Some(PARENT) && !edit.is_refused());
        if choice.is_some() {
            return Ok(choice);
        }
        at = parent;
    }
    Ok(None)
}

/// A new work item the way people see it until Jira has it, without its rank.
pub(super) fn row(saving: &Connection, create: &Edit) -> Result<WorkItem, StoreError> {
    let new = new_in(create)?;
    let made = jira_time(create.made);
    let me = me(saving)?.json();
    let mut all = json!({
        "project": new.space, "issuetype": new.work_type, "status": new.status.json,
        "created": made, "updated": made, "creator": me, "reporter": me,
        "comment": {"comments": [], "total": 0},
    });
    let time = read_work_time(saving)?;
    for (field, value) in &new.fields {
        fields::put(saving, &mut all, field, &Value::Null, value, &time)?;
    }
    Ok(WorkItem {
        id: create.item,
        key: new_key(create.item),
        space_key: new.space["key"].as_str().unwrap_or_default().into(),
        updated: create.made,
        fields: all,
    })
}

/// Saves a new work item that way.
pub(super) fn save_row(saving: &Transaction, create: &Edit) -> Result<(), StoreError> {
    let mut item = row(saving, create)?;
    if let Some(field) = rank_field(saving)? {
        let old = work_item_in_jira(saving, create.item)?;
        let old = old.and_then(|old| old.fields[&field].as_str().map(String::from));
        let rank = match old {
            Some(rank) => rank,
            None => crate::rank::between(last_rank(saving, &field)?.as_deref(), None),
        };
        item.fields[&field] = json!(rank);
    }
    save_work_item(saving, &item)?;
    Ok(())
}

fn rank_field(db: &Connection) -> Result<Option<String>, StoreError> {
    let sql = "SELECT id FROM reference WHERE kind = 'field'
               AND json_extract(json, '$.schema.custom') LIKE '%:gh-lexo-rank'";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([], |row| row.get(0)).optional()?)
}

/// The rank of the last work item. Reads it from the text of the facts, because reading all of
/// them takes much longer.
fn last_rank(db: &Connection, field: &str) -> Result<Option<String>, StoreError> {
    let sql = "SELECT max(substr(rest, 1, instr(rest, '\"') - 1)) FROM
                   (SELECT substr(data, instr(data, ?1) + length(?1), 300) AS rest FROM facts
                    WHERE instr(data, ?1))";
    let start = format!("[\"{field}\",{{\"s\":\"");
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([start], |row| row.get(0))?)
}

/// A new work item, the new ones below it, and every edit that is about one of them.
fn family(db: &Connection, item: u64) -> Result<(HashSet<u64>, Vec<Edit>), StoreError> {
    let all = read_edits(db, "", [])?;
    let mut parents = Vec::new();
    for create in all.iter().filter(|edit| edit.is_create()) {
        parents.push((create.item, parent_of(db, create)?));
    }
    let mut family = HashSet::from([item]);
    loop {
        let is_below = |(id, parent): &&(u64, Option<u64>)| {
            !family.contains(id) && parent.is_some_and(|parent| family.contains(&parent))
        };
        let below: Vec<u64> = parents.iter().filter(is_below).map(|(id, _)| *id).collect();
        if below.is_empty() {
            break;
        }
        family.extend(below);
    }
    let is_theirs = |edit: &Edit| {
        let mut names = edit.change.names().into_iter();
        family.contains(&edit.item) || !edit.is_create() && names.any(|id| family.contains(&id))
    };
    let theirs = all.into_iter().filter(is_theirs).collect();
    Ok((family, theirs))
}

/// Takes back a new work item with everything that `behind` gives.
pub(super) fn discard(saving: &Transaction, item: u64) -> Result<(), StoreError> {
    let (family, theirs) = family(saving, item)?;
    let mut taken_back = Vec::new();
    for edit in theirs.iter().filter(|edit| edit.is_create()) {
        taken_back.push((edit.item, with_changes(saving, edit, false)?.new));
    }
    for edit in &theirs {
        undo(saving, edit)?;
        if edit.is_create() {
            for next in waiting_for(saving, edit.id)? {
                fail(saving, next, stored::CHANGE_FAILED)?;
            }
        }
    }
    for edit in &theirs {
        delete(saving, edit.id)?;
    }
    for id in &family {
        for sql in [
            "DELETE FROM work_item WHERE id = ?1",
            "DELETE FROM facts WHERE id = ?1",
            "DELETE FROM draft WHERE item = ?1",
        ] {
            saving.prepare_cached(sql)?.execute([*id as i64])?;
        }
    }
    // What still names it as the parent that it had before.
    let is_gone = |value: &Value| item_in(value).is_some_and(|id| family.contains(&id));
    let mut touched: HashSet<u64> = theirs.iter().map(|edit| edit.item).collect();
    for mut edit in read_edits(saving, "", [])? {
        match &mut edit.change {
            Change::Create(new) if new.fields.get(PARENT).is_some_and(is_gone) => {
                new.fields.remove(PARENT);
                write(saving, &edit)?;
                save_row(saving, &edit)?;
            }
            Change::Field { field, from, .. } if field == PARENT && is_gone(from) => {
                *from = Value::Null;
                write(saving, &edit)?;
            }
            _ => continue,
        }
        touched.insert(edit.item);
    }
    for id in touched {
        refresh_facts(saving, id)?;
    }
    crate::plan::take_back(saving, taken_back)
}

/// What the site calls a field.
fn name_of(db: &Connection, field: &str) -> Result<String, StoreError> {
    let sql = "SELECT name FROM reference WHERE kind = 'field' AND id = ?1";
    let name = db.prepare_cached(sql)?.query_row([field], |row| row.get(0));
    Ok(name.optional()?.unwrap_or_else(|| field.into()))
}

/// What the new work item in a plan differs in from the one that was saved out of another
/// scenario, as changes of that one.
pub(crate) fn differences(
    db: &Connection,
    item: u64,
    ours: &NewItem,
) -> Result<Vec<Change>, StoreError> {
    let Some(create) = create_of(db, item)? else {
        return Ok(Vec::new());
    };
    let saved = with_changes(db, &create, false)?.new;
    let change = |field: &str, from: &Value, to: &Value| -> Result<Option<Change>, StoreError> {
        if fields::same(field, from, to) {
            return Ok(None);
        }
        Ok(Some(match field {
            ASSIGNEE => Change::Assignee {
                from: Person::of(from),
                to: Person::of(to),
            },
            _ => Change::Field {
                field: field.into(),
                name: name_of(db, field)?,
                from: from.clone(),
                to: to.clone(),
            },
        }))
    };
    let mut all = Vec::new();
    all.extend(change(WORK_TYPE, &saved.work_type, &ours.work_type)?);
    let mut names: Vec<&String> = saved.fields.keys().chain(ours.fields.keys()).collect();
    names.sort();
    names.dedup();
    for field in names {
        let value = |new: &NewItem| new.fields.get(field).cloned().unwrap_or_default();
        all.extend(change(field, &value(&saved), &value(ours))?);
    }
    if ours.chosen && ours.status.id != saved.status.id {
        all.push(Change::Status {
            from: saved.status,
            to: ours.status.clone(),
            transition: String::new(),
            form: None,
        });
    }
    Ok(all)
}

/// A field that Jira doesn't take while it makes this work item, so it follows as an edit.
fn leave(
    saving: &Transaction,
    create: &Edit,
    field: &str,
    name: &str,
    value: Value,
) -> Result<(), StoreError> {
    let is_same = |edit: &Edit| match &edit.change {
        Change::Assignee { .. } => field == ASSIGNEE,
        change => change.field() == Some(field),
    };
    let waiting = edits_of(saving, create.item)?;
    if let Some(mut edit) = waiting
        .into_iter()
        .find(|edit| is_same(edit) && !edit.is_refused())
    {
        if let Change::Items { add, remove, .. } = &mut edit.change {
            let mut all = match value {
                Value::Array(all) => all,
                one => vec![one],
            };
            all.retain(|it| !fields::has(remove, it) && !fields::has(add, it));
            all.append(add);
            *add = all;
        } else {
            edit.change.set_from(&Value::Null);
        }
        return write(saving, &edit);
    }
    let change = match value {
        Value::Array(add) if goals::is_goals(saving, field)? => Change::Items {
            field: field.into(),
            name: name.into(),
            add,
            remove: Vec::new(),
        },
        to => Change::Field {
            field: field.into(),
            name: name.into(),
            from: Value::Null,
            to,
        },
    };
    match add(saving, create.item, change, create.made, &[]) {
        Ok(_) => Ok(()),
        Err(EditError::Store(error)) => Err(error),
        Err(_) => Err(StoreError::Damaged),
    }
}

/// A work item that Jirst made.
#[derive(Clone, Serialize, Deserialize)]
struct Made {
    id: u64,
    key: String,
    at: DateTime<Utc>,
    marker: String,
}

/// What changed when a real id took over.
pub(super) struct TakenOver {
    pub was: u64,
    /// Of every work item that looks different now.
    pub keys: Vec<String>,
    /// The lists of sprints, versions or components did.
    pub lists: bool,
}

impl Store {
    /// A new work item as it was filled in, with what was changed since. `None` when it isn't
    /// new, or Jira has it now.
    pub fn new_item(&self, id: u64) -> Result<Option<NewItem>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        let create = create_of(&now, id)?;
        create
            .map(|create| Ok(with_changes(&now, &create, false)?.new))
            .transpose()
    }

    /// Replaces what [`Store::new_item`] gave. A refused one still needs a new try after this.
    pub fn change_new(&mut self, id: u64, item: NewItem) -> Result<(), EditError> {
        let saving = self.change()?;
        let mut create = create_of(&saving, id)?.ok_or(EditError::Gone)?;
        if !create.is_untouched() {
            return Err(EditError::BeingSent);
        }
        check_parent(&saving, &item)?;
        let mut change = Change::Create(item);
        files::fill_in_change(&saving, &mut change)?;
        let mut later = Vec::new();
        if let Change::Create(item) = &mut change {
            later = files::take_out(item);
        }
        for edit in with_changes(&saving, &create, false)?.taken {
            take(&saving, edit.id, create.id)?;
        }
        create.change = change;
        write(&saving, &create)?;
        save_row(&saving, &create)?;
        add_later(&saving, id, new_in(&create)?, later, Utc::now())?;
        files::follow_pictures(&saving, id, true)?;
        refresh_facts(&saving, id)?;
        if is_in_circle(&saving, id)? {
            return Err(EditError::Circle);
        }
        Ok(saving.commit()?)
    }

    /// Everything that goes when this new work item is discarded: its own edits, new work items
    /// below it, and edits of others that name it.
    pub fn behind(&self, item: u64) -> Result<Vec<Edit>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        Ok(family(&now, item)?.1)
    }

    /// The request that makes a work item goes out now, with the changes that waited for it. From
    /// here on it may have arrived. `None` when it is gone.
    fn take_in(&mut self, id: i64, now: DateTime<Utc>) -> Result<Option<Edit>, StoreError> {
        let saving = self.change()?;
        let Some(mut create) = read_edit(&saving, id)? else {
            return Ok(None);
        };
        // Until it's sure that Jira doesn't have it, nothing about it goes along.
        create.may_have_arrived = false;
        let Changed {
            mut new,
            taken,
            misfits,
        } = with_changes(&saving, &create, true)?;
        for edit in taken {
            take(&saving, edit.id, create.id)?;
        }
        for (field, name) in misfits {
            if let Some(value) = new.fields.remove(&field) {
                leave(&saving, &create, &field, &name, value)?;
            }
        }
        // Jira would say nothing, and not have them.
        for field in new.fields.keys().cloned().collect::<Vec<_>>() {
            if goals::is_goals(&saving, &field)?
                && let Some(value) = new.fields.remove(&field)
            {
                let name = name_of(&saving, &field)?;
                leave(&saving, &create, &field, &name, value)?;
            }
        }
        // Another one was chosen, and that choice waits for something.
        // ponytail: if that choice is refused and taken back, this one stays without a parent.
        if new.parent().is_some_and(is_new)
            && let Some(value) = new.fields.remove(PARENT)
        {
            leave(&saving, &create, PARENT, "Parent", value)?;
        }
        take_first(&saving, create.item, &mut new)?;
        create.change = Change::Create(new);
        files::without_marks(&saving, &mut create.change)?;
        create.may_have_arrived = true;
        create.first_try.get_or_insert(now);
        create.last_try = Some(now);
        write(&saving, &create)?;
        save_row(&saving, &create)?;
        saving.commit()?;
        Ok(Some(create))
    }

    fn made(&self) -> Result<Vec<Made>, StoreError> {
        let made = read_setting(&self.db, MADE)?;
        let made = made.and_then(|json| serde_json::from_str(&json).ok());
        Ok(made.unwrap_or_default())
    }

    /// The work items that Jirst made or restored so recently that Jira's search may not have them.
    pub(crate) fn just_made(&self, now: DateTime<Utc>) -> Result<HashSet<u64>, StoreError> {
        let mut made = self.made()?;
        made.retain(|it| (now - it.at).abs() < SEARCH_IS_BEHIND);
        let made = made.into_iter().map(|it| it.id);
        Ok(made.chain(self.restoring()?).collect())
    }

    /// The same goes for work items that came out of the archive.
    pub(super) fn remember_restored(
        &mut self,
        items: &[WorkItem],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        for item in items {
            self.remember_made((item.id, &item.key), "", now)?;
        }
        Ok(())
    }

    fn remember_made(
        &mut self,
        (id, key): (u64, &str),
        marker: &str,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let waiting: HashSet<String> = self.edits()?.into_iter().map(|it| it.marker).collect();
        let mut made = self.made()?;
        made.retain(|it| {
            it.id != id && ((now - it.at).abs() < SEARCH_IS_BEHIND || waiting.contains(&it.marker))
        });
        made.push(Made {
            id,
            key: key.into(),
            at: now,
            marker: marker.into(),
        });
        let made = serde_json::to_string(&made).map_err(|_| StoreError::Damaged)?;
        set_setting(&self.db, MADE, &made)
    }

    /// The new work items that Jira may have already.
    fn maybe_made(&self) -> Result<Vec<Edit>, StoreError> {
        let filter = "WHERE may_have_arrived AND item >= ?1";
        let mut edits = read_edits(&self.db, filter, [NOT_IN_JIRA as i64])?;
        edits.retain(Edit::is_create);
        Ok(edits)
    }

    /// What sync does when Jira made a new work item, for tests of the app.
    #[doc(hidden)]
    pub fn make_real(&mut self, create: i64, real: &WorkItem) -> Result<Vec<String>, StoreError> {
        let taken = self.take_over(create, (real.id, &real.key), Some(real))?;
        Ok(taken.map_or(Vec::new(), |it| it.keys))
    }

    /// Puts the real id in every place that holds the temporary one, and the version of Jira in
    /// place of ours. `real` is `None` when we can't see the work item. Gives `None` when the
    /// edit is gone.
    fn take_over(
        &mut self,
        create: i64,
        (id, key): (u64, &str),
        real: Option<&WorkItem>,
    ) -> Result<Option<TakenOver>, StoreError> {
        let saving = self.change()?;
        let Some(create) = read_edit(&saving, create)?.filter(Edit::is_create) else {
            return Ok(None);
        };
        let new = new_in(&create)?.clone();
        let was = create.item;
        let mut touched = HashSet::from([id]);
        for edit in read_edits(&saving, "", [])? {
            if edit.item != was && edit.change.names().contains(&was) {
                touched.insert(edit.item);
            } else if edit.item == was
                && let Some((_, _, other)) = edit.change.link()
            {
                touched.insert(other.id);
            }
        }
        delete(&saving, create.id)?;
        let ids = params![id as i64, was as i64];
        // The answers of Jira hold only real ones, and nobody can ask for its transitions.
        for sql in [
            "UPDATE edit SET item = ?1 WHERE item = ?2",
            "UPDATE OR REPLACE draft SET item = ?1 WHERE item = ?2",
            "UPDATE OR REPLACE web_link SET item = ?1 WHERE item = ?2",
            "UPDATE OR REPLACE history SET item = ?1 WHERE item = ?2",
            "UPDATE OR REPLACE viewed SET id = CAST(?1 AS TEXT)
             WHERE kind = 'item' AND id = CAST(?2 AS TEXT)",
        ] {
            saving.execute(sql, ids)?;
        }
        for sql in [
            "DELETE FROM work_item WHERE id = ?1",
            "DELETE FROM facts WHERE id = ?1",
            "DELETE FROM transitions WHERE item = ?1",
        ] {
            saving.execute(sql, [was as i64])?;
        }
        // Nothing else looks like this number, so this finds it wherever it is in a text.
        let (was_key, was_id) = (new_key(was), was.to_string());
        let texts = params![was_key, key, was_id, id.to_string()];
        let real_one = |column: &str| format!("replace(replace({column}, ?1, ?2), ?3, ?4)");
        for (table, columns) in [
            ("edit", &["key", "change", "state"][..]),
            ("draft", &["body"]),
            ("setting", &["name", "value"]),
            ("unfinished", &["change", "open", "stuck"]),
        ] {
            let set = columns.iter().map(|it| format!("{it} = {}", real_one(it)));
            let set: Vec<String> = set.collect();
            let holds: Vec<String> = columns
                .iter()
                .map(|it| format!("instr({it}, ?3)"))
                .collect();
            let (set, holds) = (set.join(", "), holds.join(" OR "));
            let sql = format!("UPDATE OR REPLACE {table} SET {set} WHERE {holds}");
            saving.execute(&sql, texts)?;
        }
        // Only a new one can have it as the parent it was made with.
        let sql = format!(
            "UPDATE work_item SET fields = {} WHERE id >= {NOT_IN_JIRA} AND instr(fields, ?3)
             RETURNING id",
            real_one("fields")
        );
        let mut query = saving.prepare(&sql)?;
        let below = query.query_map(texts, |row| Ok(row.get::<_, i64>(0)? as u64))?;
        touched.extend(below.collect::<rusqlite::Result<Vec<_>>>()?);
        drop(query);

        let mut lists = false;
        if let Some(real) = real {
            lists = save_work_item(&saving, real)?;
            start_from_real(&saving, &new, &create, real)?;
        }
        remember_real_id(&saving, was, id)?;
        let mut keys = vec![was_key, key.to_string()];
        for item in touched {
            refresh_facts(&saving, item)?;
            let sql = "SELECT key FROM work_item WHERE id = ?1";
            let key = saving.query_row(sql, [item as i64], |row| row.get(0));
            keys.extend(key.optional()?.filter(|it| !keys.contains(it)));
        }
        saving.commit()?;
        Ok(Some(TakenOver { was, keys, lists }))
    }
}

fn real_ids(db: &Connection) -> Result<Vec<(u64, u64)>, StoreError> {
    let all = read_setting(db, REAL_IDS)?;
    let all = all.map(|it| serde_json::from_str(&it)).transpose();
    Ok(all.map_err(|_| StoreError::Damaged)?.unwrap_or_default())
}

fn remember_real_id(saving: &Transaction, was: u64, id: u64) -> Result<(), StoreError> {
    let mut all = real_ids(saving)?;
    all.push((was, id));
    let old = all.len().saturating_sub(KEEP_REAL_IDS);
    let all = serde_json::to_string(&all[old..]).map_err(|_| StoreError::Damaged)?;
    set_setting(saving, REAL_IDS, &all)
}

/// The same text with the real ids of work items that Jira has by now. Nothing else looks like a
/// temporary one.
pub(crate) fn with_real_ids(db: &Connection, mut text: String) -> Result<String, StoreError> {
    for (was, id) in real_ids(db)? {
        let was = was.to_string();
        if text.contains(&was) {
            text = text.replace(&was, &id.to_string());
        }
    }
    Ok(text)
}

/// Has a dialog that was open for a while not name a parent that was discarded since.
fn check_parent(db: &Connection, new: &NewItem) -> Result<(), EditError> {
    match new.parent().filter(|id| is_new(*id)) {
        Some(parent) if create_of(db, parent)?.is_none() => Err(EditError::Gone),
        _ => Ok(()),
    }
}

/// The texts with pictures of a new work item, as edits. `later` has each with its field and the
/// text without them, which the work item is made with.
pub(super) fn add_later(
    saving: &Transaction,
    item: u64,
    new: &NewItem,
    later: Vec<(String, Value, Value)>,
    now: DateTime<Utc>,
) -> Result<(), EditError> {
    if later.is_empty() {
        return Ok(());
    }
    let id = |value: &Value| value["id"].as_str().unwrap_or_default().to_string();
    let form = create_fields(saving, &id(&new.space), &id(&new.work_type))?;
    for (field, from, to) in later {
        let known = form.iter().flatten().find(|it| it.id == field);
        let name = match known {
            Some(known) => known.name.clone(),
            None if field == "description" => "Description".into(),
            None => field.clone(),
        };
        let change = Change::Field {
            field,
            name,
            from,
            to,
        };
        add(saving, item, change, now, &[])?;
    }
    Ok(())
}

/// Gives a new work item its texts that wait for files, as Jira can take them now. The edits stay,
/// and start from that.
fn take_first(saving: &Transaction, item: u64, new: &mut NewItem) -> Result<(), StoreError> {
    let id = |value: &Value| value["id"].as_str().unwrap_or_default().to_string();
    let form = create_fields(saving, &id(&new.space), &id(&new.work_type))?;
    for mut edit in edits_of(saving, item)? {
        let Change::Field { field, to, .. } = &edit.change else {
            continue;
        };
        let is_on_it = form.iter().flatten().any(|it| it.id == *field);
        if edit.state != EditState::Waiting || !(is_on_it || new.fields.contains_key(field)) {
            continue;
        }
        if let Some(first) = files::without_waiting(to) {
            new.fields.insert(field.clone(), first.clone());
            edit.change.set_from(&first);
            write(saving, &edit)?;
        }
    }
    Ok(())
}

/// An edit is part of the new work item now. What waited for it waits for that.
fn take(saving: &Transaction, id: i64, create: i64) -> Result<(), StoreError> {
    let sql = "UPDATE OR REPLACE edit_after SET waits_for = ?2 WHERE waits_for = ?1";
    saving.prepare_cached(sql)?.execute([id, create])?;
    delete(saving, id)
}

/// Jira can have filled in more than we sent. The edits that still wait start from that.
fn start_from_real(
    saving: &Transaction,
    new: &NewItem,
    create: &Edit,
    real: &WorkItem,
) -> Result<(), StoreError> {
    let is_move = |edit: &Edit| matches!(edit.change, Change::Status { .. }) && !edit.is_refused();
    if new.chosen
        && !edits_of(saving, real.id)?.iter().any(is_move)
        && let Some(from) = StatusRef::of(&real.fields["status"])
        && from.id != new.status.id
    {
        let change = Change::Status {
            from,
            to: new.status.clone(),
            transition: String::new(),
            form: None,
        };
        match add(saving, real.id, change, create.made, &[]) {
            Ok(_) => {}
            Err(EditError::Store(error)) => return Err(error),
            Err(_) => return Err(StoreError::Damaged),
        }
    }
    for mut edit in edits_of(saving, real.id)? {
        let Some((_, to)) = edit.change.values().filter(|_| !edit.is_refused()) else {
            continue;
        };
        let Some(now) = value_before(saving, &edit)? else {
            continue;
        };
        edit.change.set_from(&now);
        match edit.change.is_same(&now, &to) && !edit.change.does_more() {
            true => delete(saving, edit.id)?,
            false => write(saving, &edit)?,
        }
    }
    Ok(())
}

/// A work item in Jira that Jirst made.
struct Marked {
    id: u64,
    key: String,
    marker: String,
}

impl Client {
    /// Which of these work items Jirst made, with their markers.
    fn marked(&self, ids: &[u64]) -> Result<Vec<Marked>, ApiError> {
        let mut marked = Vec::new();
        for ids in ids.chunks(BATCH) {
            let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
            let body = json!({"issueIdsOrKeys": ids, "fields": ["status"], "properties": [MARKER]});
            let mut answer = self.post("/rest/api/3/issue/bulkfetch", &body)?;
            for item in list(&mut answer, "issues")? {
                if let Some(marker) = item["properties"][MARKER]["id"].as_str() {
                    marked.push(Marked {
                        id: work_item_id(&item)?,
                        key: text(&item, "key")?,
                        marker: marker.into(),
                    });
                }
            }
        }
        Ok(marked)
    }
}

/// Whether an error is about the connection or the account, and not about what we asked.
fn is_for_all(error: &ApiError) -> bool {
    matches!(
        error,
        ApiError::SignIn | ApiError::SlowDown { .. } | ApiError::Offline
    )
}

impl Syncer {
    /// Has Jira make a work item, unless it did that before the connection was lost.
    pub(super) fn create(
        &mut self,
        edit: &mut Edit,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Next, SyncError> {
        self.check_stop()?;
        if edit.may_have_arrived {
            // Also when the clock went back a little.
            let is_recent = |last: DateTime<Utc>| (now() - last).abs() < STILL_WORKING;
            let is_recent = edit.last_try.is_some_and(is_recent);
            match self.find_made(edit, now()) {
                Ok(Some((id, key))) => return self.meet(edit, id, &key, is_recent),
                Ok(None) => {}
                // Never "refused", because then someone would make it again.
                Err(SyncError::Api(error)) if !is_for_all(&error) => {
                    self.check_sign_in()?;
                    return Ok(Next::LookAgain);
                }
                Err(error) => return Err(error),
            }
            // A dead token finds nothing too.
            self.check_sign_in()?;
            if is_recent {
                return Ok(Next::LookAgain);
            }
        }
        self.check_stop()?;
        let Some(create) = self.store.take_in(edit.id, now())? else {
            return Ok(Next::Done);
        };
        *edit = create;
        let body = self.body_of(edit)?;
        let path = "/rest/api/3/issue";
        let answer = match self.client.change(Method::POST, path, Some(&body)) {
            Ok(answer) => answer,
            Err(failed) => {
                self.store
                    .tried_edit(edit.id, failed.may_have_arrived, now())?;
                return Err(failed.error.into());
            }
        };
        let (id, key) = (work_item_id(&answer)?, text(&answer, "key")?);
        self.store.remember_made((id, &key), &edit.marker, now())?;
        self.meet(edit, id, &key, true)
    }

    fn body_of(&self, create: &Edit) -> Result<Value, SyncError> {
        let new = new_in(create)?;
        if new.parent().is_some_and(is_new) {
            return Err(StoreError::Damaged.into());
        }
        let mut all = self.form_for_jira(&new.fields)?;
        all["project"] = fields::for_jira(&new.space, false);
        all["issuetype"] = fields::for_jira(&new.work_type, false);
        let marker = json!([{"key": MARKER, "value": {"id": create.marker}}]);
        Ok(json!({"fields": all, "properties": marker}))
    }

    /// Looks for a new work item among what this person made in its space, newest first.
    fn find_made(
        &mut self,
        edit: &Edit,
        now: DateTime<Utc>,
    ) -> Result<Option<(u64, String)>, SyncError> {
        let known = self.store.made()?;
        if let Some(made) = known.into_iter().find(|it| it.marker == edit.marker) {
            return Ok(Some((made.id, made.key)));
        }
        let first = edit.first_try.unwrap_or(edit.made);
        // At least a day, because our clock can be wrong.
        let minutes = ((now - first).num_minutes().abs() + 5).max(24 * 60);
        let space = item_in(&new_in(edit)?.space).ok_or(StoreError::Damaged)?;
        let jql = format!(
            "creator = currentUser() AND project = {space} AND created >= \"-{minutes}m\" \
             ORDER BY created DESC"
        );
        let mut next = None;
        loop {
            self.check_stop()?;
            let page = self.client.search(&jql, "id", IDS_PAGE, next.as_deref())?;
            let ids: Vec<u64> = page
                .items
                .iter()
                .map(work_item_id)
                .collect::<Result<_, _>>()?;
            for ids in ids.chunks(BATCH) {
                self.check_stop()?;
                let marked = self.client.marked(ids)?;
                let ours = marked.into_iter().find(|it| it.marker == edit.marker);
                if let Some(Marked { id, key, marker }) = ours {
                    self.store.remember_made((id, &key), &marker, now)?;
                    return Ok(Some((id, key)));
                }
            }
            next = page.next;
            if next.is_none() {
                return Ok(None);
            }
        }
    }

    /// Jira has made this one, so its version takes the place of ours. When it did that just now, it
    /// can be that Jira only doesn't give it yet.
    fn meet(
        &mut self,
        edit: &Edit,
        id: u64,
        key: &str,
        is_recent: bool,
    ) -> Result<Next, SyncError> {
        let real = match self.client.work_items(&[id]) {
            Ok(mut items) => items.pop(),
            Err(error) if is_for_all(&error) => return Err(error.into()),
            // Never "refused", because then someone would make it again.
            Err(_) => return Ok(Next::LookAgain),
        };
        match real {
            Some(real) => self.take_over(edit, real)?,
            None => {
                // Someone can make work items that they can't see. A dead token looks the same.
                self.check_sign_in()?;
                if is_recent {
                    return Ok(Next::LookAgain);
                }
                self.tell_taken_over(edit.id, (id, key), None)?;
            }
        }
        Ok(Next::Done)
    }

    fn take_over(&mut self, edit: &Edit, real: WorkItem) -> Result<(), SyncError> {
        self.check_lists(std::slice::from_ref(&real))?;
        let id = (real.id, &*real.key);
        if !self.tell_taken_over(edit.id, id, Some(&real))? {
            // Someone discarded it just now, and Jira has it all the same.
            self.save(vec![real])?;
        }
        Ok(())
    }

    fn tell_taken_over(
        &mut self,
        edit: i64,
        (id, key): (u64, &str),
        real: Option<&WorkItem>,
    ) -> Result<bool, SyncError> {
        let Some(taken) = self.store.take_over(edit, (id, key), real)? else {
            return Ok(false);
        };
        let TakenOver { was, keys, lists } = taken;
        if lists {
            self.send(SyncEvent::ReferencesChanged);
        }
        let key = key.to_string();
        self.send(SyncEvent::Created { was, id, key });
        self.send(SyncEvent::WorkItemsChanged { keys });
        Ok(true)
    }

    /// Takes out the work items that Jirst made itself without knowing that they arrived, so they
    /// never show twice. Gives the others.
    pub(crate) fn meet_new(&mut self, items: Vec<WorkItem>) -> Result<Vec<WorkItem>, SyncError> {
        let maybe = self.store.maybe_made()?;
        if maybe.is_empty() || items.is_empty() {
            return Ok(items);
        }
        let mut unknown = Vec::new();
        for item in &items {
            let is_ours = item.fields["creator"]["accountId"] == *self.account.account_id;
            if is_ours && self.store.is_unknown(item.id)? {
                unknown.push(item.id);
            }
        }
        let marked = self.client.marked(&unknown)?;
        let mut others = Vec::new();
        for item in items {
            let mark = marked.iter().find(|it| it.id == item.id);
            let edit = mark.and_then(|mark| maybe.iter().find(|it| it.marker == mark.marker));
            match edit {
                Some(edit) => {
                    let made = (item.id, &*item.key);
                    self.store.remember_made(made, &edit.marker, Utc::now())?;
                    self.take_over(edit, item)?;
                }
                None => others.push(item),
            }
        }
        Ok(others)
    }
}

impl Store {
    pub(crate) fn is_unknown(&self, id: u64) -> Result<bool, StoreError> {
        let sql = "SELECT 1 FROM work_item WHERE id = ?1";
        Ok(!self.db.prepare_cached(sql)?.exists([id as i64])?)
    }
}
