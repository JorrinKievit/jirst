//! The part of the local copy that keeps pending edits, transitions and drafts.

use std::{collections::HashSet, fmt::Write};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    Change, Edit, EditError, EditState, Person, Transition, apply,
    fields::{self, ORIGINAL, REMAINING},
};
use crate::{
    api::Moves,
    duration::WorkTime,
    model::WorkItem,
    store::{
        Draft, MY_ID, MY_NAME, Store, StoreError, read_setting, read_work_time, save_facts,
        save_work_item,
    },
};

/// Seconds until the next try of an edit that Jira gives an error on.
const RETRY_AFTER: [i64; 5] = [5, 10, 20, 60, 5 * 60];
/// How long Jira can still be working on a comment after the connection was lost.
pub(super) const STILL_WORKING: TimeDelta = TimeDelta::minutes(2);

/// How long the transitions of a work item stay. Someone can change the workflow.
const TRANSITIONS_KEEP: TimeDelta = TimeDelta::hours(1);

/// What Jira calls the kind of space in which comments go to customers.
pub(super) const SERVICE_SPACE: &str = "service_desk";
const MOVE_FAILED: &str = "The move didn't go through";

/// The key and summary follow the work item for as long as it is here.
const SELECT: &str = "SELECT edit.id, item, ifnull(work_item.key, edit.key),
        ifnull(iif(json_valid(fields), json_extract(fields, '$.summary'), NULL), summary), change, state, made, may_have_arrived,
        tries, first_try, last_try, next_try, marker
    FROM edit LEFT JOIN work_item ON work_item.id = item";

impl Store {
    /// Saves a change, to be sent to Jira. A second change of the same field takes the place of
    /// one that Jira certainly doesn't have, and going back to the first value takes it away.
    pub fn add_edit(
        &mut self,
        item: u64,
        change: Change,
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        self.add_move(item, change, None, now)
    }

    /// A move and the comment written with it, both or neither. A move with a form takes the
    /// place of a refused one with its comment, so offer both again in that form.
    pub fn add_move(
        &mut self,
        item: u64,
        change: Change,
        comment: Option<Value>,
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        let saving = self.change()?;
        let after = add(&saving, item, change, now)?;
        if let Some(body) = comment {
            add(&saving, item, Change::AddComment { body, after }, now)?;
        }
        refresh_facts(&saving, item)?;
        Ok(saving.commit()?)
    }

    /// Everything that Jira doesn't have, or that isn't fetched yet, in the order it was made.
    pub fn edits(&self) -> Result<Vec<Edit>, StoreError> {
        read_edits(&self.db, "", [])
    }

    /// Takes a change back. Also "use theirs", and "it's done" for one that nobody can check.
    /// `false` when it is too late, because it is being sent or was sent.
    pub fn discard_edit(&mut self, id: i64) -> Result<bool, StoreError> {
        let saving = self.change()?;
        let Some(edit) = read_edit(&saving, id)? else {
            return Ok(false);
        };
        match edit.state {
            EditState::Sending | EditState::Sent => return Ok(false),
            EditState::Unsure => release_comments(&saving, id)?,
            _ => undo(&saving, &edit)?,
        }
        delete(&saving, id)?;
        for mut comment in written_with(&saving, id)? {
            comment.change = without_move(comment.change);
            write(&saving, &comment)?;
        }
        refresh_facts(&saving, edit.item)?;
        saving.commit()?;
        Ok(true)
    }

    /// Sends it again, from the value that Jira has now. Also "keep mine", and with the answers
    /// for a move that asks for more information.
    pub fn retry_edit(&mut self, id: i64, form: Option<Value>) -> Result<(), StoreError> {
        let saving = self.change()?;
        let Some(mut edit) = read_edit(&saving, id)? else {
            return Ok(());
        };
        let state = std::mem::replace(&mut edit.state, EditState::Waiting);
        match &state {
            EditState::Sending | EditState::Sent => return Ok(()),
            EditState::Conflict { theirs } => edit.change.set_from(theirs),
            EditState::Unsure => edit.may_have_arrived = false,
            EditState::Refused { .. } => {
                // On its own from now on, unless the move goes again and takes it along.
                edit.change = without_move(edit.change);
                if let Some(now) = value_before(&saving, &edit)? {
                    edit.change.set_from(&now);
                }
                if let Some((_, to)) = edit.change.values() {
                    rebase_next(&saving, &edit, &to)?;
                }
                for mut comment in written_with(&saving, id)? {
                    comment.state = EditState::Waiting;
                    write(&saving, &comment)?;
                }
            }
            EditState::Waiting | EditState::NeedsForm => {}
        }
        if let (Some(new), Change::Status { form, .. } | Change::Action { form, .. }) =
            (form, &mut edit.change)
        {
            *form = Some(new);
        }
        (edit.tries, edit.next_try) = (0, None);
        write(&saving, &edit)?;
        refresh_facts(&saving, edit.item)?;
        Ok(saving.commit()?)
    }

    /// Where a work item can go from the status it has in Jira. `None` when that isn't known.
    pub fn transitions(&self, item: u64) -> Result<Option<Vec<Transition>>, StoreError> {
        let sql = "SELECT list FROM transitions JOIN work_item ON work_item.id = item
                   WHERE item = ?1 AND status = json_extract(fields, '$.status.id')";
        let mut query = self.db.prepare_cached(sql)?;
        let list: Option<String> = query
            .query_row([item as i64], |row| row.get(0))
            .optional()?;
        list.map(|list| from_json(&list)).transpose()
    }

    /// `status` is the id of the status in Jira that these belong to.
    pub fn save_transitions(
        &mut self,
        item: u64,
        status: &str,
        all: &[Transition],
    ) -> Result<(), StoreError> {
        write_transitions(&self.db, item, status, all)
    }

    /// The same for many work items, in one go.
    pub(crate) fn save_all_transitions(&mut self, all: &[Moves]) -> Result<(), StoreError> {
        let saving = self.change()?;
        for moves in all {
            write_transitions(&saving, moves.item, &moves.status, &moves.all)?;
        }
        Ok(saving.commit()?)
    }

    /// Those of these work items whose transitions aren't here, are for another status than they
    /// have in Jira, or are old.
    pub(crate) fn without_transitions(
        &self,
        ids: &[u64],
        now: DateTime<Utc>,
    ) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT 1 FROM work_item LEFT JOIN transitions ON item = work_item.id
                   WHERE work_item.id = ?1 AND (status IS NULL
                       OR status != json_extract(fields, '$.status.id')
                       OR at NOT BETWEEN ?2 AND ?3)";
        let mut query = self.db.prepare_cached(sql)?;
        let (oldest, now) = (millis(now - TRANSITIONS_KEEP), millis(now));
        let mut due = Vec::new();
        for id in ids {
            if query.exists(params![*id as i64, oldest, now])? {
                due.push(*id);
            }
        }
        Ok(due)
    }

    /// What someone is still writing. `place` is `comment`, `comment:<id>` while changing one, or
    /// the id of a field.
    pub fn draft(&self, item: u64, place: &str) -> Result<Option<Draft>, StoreError> {
        let sql = "SELECT format, body FROM draft WHERE item = ?1 AND place = ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let found: Option<(String, String)> = query
            .query_row(params![item as i64, place], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let read = |(format, body): (String, String)| match &*format {
            "markdown" => Ok(Draft::Markdown(body)),
            _ => Ok(Draft::Document(from_json(&body)?)),
        };
        found.map(read).transpose()
    }

    /// `None` removes it.
    pub fn set_draft(
        &mut self,
        item: u64,
        place: &str,
        draft: Option<&Draft>,
    ) -> Result<(), StoreError> {
        let item = item as i64;
        let (format, body) = match draft {
            Some(Draft::Markdown(text)) => ("markdown", text.clone()),
            Some(Draft::Document(document)) => ("document", document.to_string()),
            None => {
                let sql = "DELETE FROM draft WHERE item = ?1 AND place = ?2";
                self.db.execute(sql, params![item, place])?;
                return Ok(());
            }
        };
        let sql = "INSERT OR REPLACE INTO draft (item, place, format, body)
                   VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![item, place, format, body])?;
        Ok(())
    }

    /// The first edit that can go out now and isn't in `tried`. Without one, the time at which
    /// the next one can. An edit waits for earlier ones about the same thing.
    pub(crate) fn next_edit(
        &self,
        now: DateTime<Utc>,
        tried: &HashSet<i64>,
    ) -> Result<(Option<Edit>, Option<DateTime<Utc>>), StoreError> {
        let mut held_up = HashSet::new();
        let mut soonest: Option<DateTime<Utc>> = None;
        for edit in self.edits()? {
            match &edit.state {
                EditState::Refused { .. } | EditState::Unsure => continue,
                EditState::Waiting
                    if matches!(edit.change, Change::AddComment { after: Some(_), .. }) =>
                {
                    continue;
                }
                EditState::Waiting if held_up.contains(&edit.subject()) => continue,
                // Jira has it, so the later ones can go.
                EditState::Sent => {}
                EditState::Waiting => {}
                EditState::Sending | EditState::Conflict { .. } | EditState::NeedsForm => {
                    held_up.insert(edit.subject());
                    continue;
                }
            }
            // Much later than we ever wait: the clock went back.
            let later = |at: &DateTime<Utc>| *at > now && *at < now + TimeDelta::minutes(10);
            let next = edit.next_try.filter(later);
            if next.is_none() && !tried.contains(&edit.id) {
                return Ok((Some(edit), None));
            }
            if let Some(next) = next {
                soonest = Some(soonest.map_or(next, |soonest| soonest.min(next)));
            }
            if edit.state == EditState::Waiting {
                held_up.insert(edit.subject());
            }
        }
        Ok((None, soonest))
    }

    /// Whether Jira made this work item in the last minutes.
    pub(super) fn is_new_in_jira(&self, id: u64, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let item = crate::store::work_item_in_jira(&self.db, id)?;
        let created = item.and_then(|item| crate::facts::time(item.fields["created"].as_str()?));
        Ok(created.is_some_and(|created| (now - created).abs() < STILL_WORKING))
    }

    /// Marks an edit as being sent, so nobody changes it any more. `None` when the person was
    /// faster and took it back.
    pub(super) fn claim_edit(&mut self, id: i64) -> Result<Option<Edit>, StoreError> {
        self.on_edit(id, |_, edit| {
            let waits = edit.state == EditState::Waiting;
            if waits {
                edit.state = EditState::Sending;
            }
            Ok(waits.then(|| edit.clone()))
        })
        .map(Option::flatten)
    }

    /// The request that changes something goes out now, so from here on it may have arrived.
    pub(super) fn trying_edit(&mut self, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
        self.on_edit(id, |_, edit| {
            edit.may_have_arrived = true;
            edit.first_try.get_or_insert(now);
            edit.last_try = Some(now);
            Ok(())
        })?;
        Ok(())
    }

    /// That request failed.
    pub(super) fn tried_edit(
        &mut self,
        id: i64,
        may_have_arrived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.on_edit(id, |_, edit| {
            edit.may_have_arrived = may_have_arrived;
            edit.last_try = Some(now);
            Ok(())
        })?;
        Ok(())
    }

    /// Lets an edit wait that is being sent or fetched. `failed` is the time at which it did, for
    /// an edit that Jira gives errors on.
    pub(super) fn put_back_edit(
        &mut self,
        id: i64,
        failed: Option<DateTime<Utc>>,
    ) -> Result<(), StoreError> {
        self.on_edit(id, |_, edit| {
            let_wait(edit);
            if let Some(now) = failed {
                let wait = RETRY_AFTER[(edit.tries as usize).min(RETRY_AFTER.len() - 1)];
                edit.tries += 1;
                edit.next_try = Some(now + TimeDelta::seconds(wait));
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Lets an edit wait again if it's still claimed.
    pub(super) fn release_edit(&mut self, id: i64) -> Result<(), StoreError> {
        self.put_back_edit(id, None)
    }

    /// A comment that isn't in Jira yet, and that Jira may still be working on.
    pub(super) fn look_again(&mut self, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
        self.put_back_edit(id, Some(now))?;
        self.on_edit(id, |_, edit| {
            let done = edit.last_try.map(|last| last + STILL_WORKING);
            edit.next_try = edit.next_try.min(done).or(edit.next_try);
            Ok(())
        })?;
        Ok(())
    }

    /// Jira has it. The comment that was written with it can go.
    pub(super) fn edit_arrived(&mut self, id: i64) -> Result<(), StoreError> {
        self.on_edit(id, |saving, edit| {
            edit.state = EditState::Sent;
            (edit.tries, edit.next_try) = (0, None);
            release_comments(saving, id)
        })?;
        Ok(())
    }

    /// The person has to look at it. Jira doesn't have it.
    pub(super) fn stop_edit(&mut self, stopped: &Edit, state: EditState) -> Result<(), StoreError> {
        self.on_edit(stopped.id, |saving, edit| {
            if matches!(state, EditState::Refused { .. }) {
                undo(saving, edit)?;
            }
            edit.change = stopped.change.clone();
            (edit.state, edit.may_have_arrived) = (state, false);
            (edit.tries, edit.next_try) = (0, None);
            Ok(())
        })?;
        Ok(())
    }

    /// What sync does to an edit, for tests of the app.
    #[doc(hidden)]
    pub fn set_edit_state(
        &mut self,
        id: i64,
        state: EditState,
        may_have_arrived: bool,
        next_try: Option<DateTime<Utc>>,
    ) -> Result<(), StoreError> {
        if let Some(edit) = read_edit(&self.db, id)? {
            self.stop_edit(&edit, state)?;
        }
        self.on_edit(id, |_, edit| {
            (edit.may_have_arrived, edit.next_try) = (may_have_arrived, next_try);
            Ok(())
        })?;
        Ok(())
    }

    /// Replaces an edit that arrived with what Jira has now, or removes the work item when it
    /// can't be seen any more. Tells whether that changed the lists of sprints, versions or
    /// components.
    pub(super) fn finish_edit(
        &mut self,
        edit: &Edit,
        item: Option<&WorkItem>,
    ) -> Result<bool, StoreError> {
        let saving = self.change()?;
        delete(&saving, edit.id)?;
        // What came in was fetched after these arrived too.
        let (mut arrived, waiting): (Vec<_>, Vec<_>) = edits_of(&saving, edit.item)?
            .into_iter()
            .partition(|other| other.state == EditState::Sent);
        arrived.iter().try_for_each(|it| delete(&saving, it.id))?;
        arrived.push(edit.clone());
        if let Some(item) = item {
            start_from_copy(&saving, &arrived, waiting, item)?;
        }
        let mut lists_changed = false;
        match item {
            Some(item) => lists_changed = save_work_item(&saving, item)?,
            None => {
                let id = edit.item as i64;
                saving.execute("DELETE FROM work_item WHERE id = ?1", [id])?;
                saving.execute("DELETE FROM facts WHERE id = ?1", [id])?;
            }
        }
        refresh_facts(&saving, edit.item)?;
        saving.commit()?;
        Ok(lists_changed)
    }

    /// For the start of sync: nothing is being sent now, whatever happened before.
    pub(crate) fn release_edits(&mut self) -> Result<(), StoreError> {
        for edit in self.edits()? {
            if edit.state == EditState::Sending {
                self.put_back_edit(edit.id, None)?;
            }
        }
        Ok(())
    }

    /// Changes one edit, if it is there, and what follows from it.
    fn on_edit<T>(
        &mut self,
        id: i64,
        act: impl FnOnce(&Transaction, &mut Edit) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let saving = self.change()?;
        let Some(mut edit) = read_edit(&saving, id)? else {
            return Ok(None);
        };
        let was_refused = edit.is_refused();
        let result = act(&saving, &mut edit)?;
        write(&saving, &edit)?;
        if edit.is_refused() != was_refused {
            refresh_facts(&saving, edit.item)?;
        }
        saving.commit()?;
        Ok(Some(result))
    }
}

/// A work item from Jira with its pending edits.
pub(crate) fn with_edits(db: &Connection, mut item: WorkItem) -> Result<WorkItem, StoreError> {
    let edits = edits_of(db, item.id)?;
    if !edits.is_empty() {
        let me = Person {
            id: read_setting(db, MY_ID)?.unwrap_or_default(),
            name: read_setting(db, MY_NAME)?.unwrap_or_default(),
            email: None,
        };
        apply(db, &mut item, &edits, &me, &read_work_time(db)?)?;
    }
    Ok(item)
}

/// Jira gives the first of the two estimates to the other one too, without anyone asking. An edit
/// of that other one starts from this copy, or our own value would be a conflict.
fn start_from_copy(
    saving: &Transaction,
    arrived: &[Edit],
    waiting: Vec<Edit>,
    item: &WorkItem,
) -> Result<(), StoreError> {
    for mut edit in waiting {
        let other = match edit.change.field() {
            Some(REMAINING) => ORIGINAL,
            Some(ORIGINAL) => REMAINING,
            _ => continue,
        };
        let Some((from, _)) = edit.change.values() else {
            continue;
        };
        let now = &item.fields[edit.change.field().unwrap_or_default()];
        let is_ours = |it: &Edit| {
            it.change.field() == Some(other)
                && (it.change.values()).is_some_and(|(_, to)| fields::same(other, &to, now))
        };
        if edit.state == EditState::Waiting
            && fields::same(other, &from, &Value::Null)
            && arrived.iter().any(is_ours)
        {
            edit.change.set_from(now);
            write(saving, &edit)?;
        }
    }
    Ok(())
}

/// Adds a change, and gives the id of the edit it ended up in. `None` when nothing is left to do.
fn add(
    saving: &Transaction,
    item: u64,
    mut change: Change,
    now: DateTime<Utc>,
) -> Result<Option<i64>, EditError> {
    let is_text = matches!(
        change,
        Change::AddComment { .. } | Change::EditComment { .. }
    );
    if is_text && is_in_service_space(saving, item)? {
        return Err(EditError::ServiceSpace);
    }
    if let Some(id) = change.own_comment() {
        return change_unsent_comment(saving, id, change);
    }
    let sql = "SELECT key, ifnull(json_extract(fields, '$.summary'), '') FROM work_item
               WHERE id = ?1";
    let known: Option<(String, String)> = saving
        .prepare_cached(sql)?
        .query_row([item as i64], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let (key, summary) = known.ok_or(EditError::Gone)?;
    if let Change::Field {
        field, from, to, ..
    } = &mut change
    {
        // So there is one edit for it, wherever it was changed.
        if field == "assignee" {
            change = Change::Assignee {
                from: Person::of(from),
                to: Person::of(to),
            };
        } else {
            *from = fields::only_open(saving, from)?;
            // A sprint that someone chose is open, also when our list doesn't know that yet.
            if to.is_array() {
                *to = fields::only_open(saving, to)?;
            }
        }
    }
    let mut new = Edit {
        id: 0,
        item,
        key,
        summary,
        change: change.clone(),
        state: EditState::Waiting,
        made: now,
        may_have_arrived: false,
        next_try: None,
        tries: 0,
        first_try: None,
        last_try: None,
        marker: String::new(),
    };
    let mut earlier = edits_of(saving, item)?;
    earlier.retain(|edit| edit.subject() == new.subject());
    if change.values().is_some() || matches!(change, Change::Action { .. }) {
        let refused = earlier.iter().filter(|edit| edit.is_refused());
        for refused in refused.filter(|edit| change.replaces(&edit.change)) {
            make_way(saving, refused, &change)?;
        }
    }
    if let Some((_, to)) = change.values() {
        let last = earlier.iter().rfind(|edit| !edit.is_refused());
        if let Some((last, (from, last_to))) = last.and_then(|it| Some((it, it.change.values()?))) {
            if last.is_untouched() {
                // Who goes on writing doesn't choose between the two texts. Who starts from
                // theirs does.
                if let EditState::Conflict { theirs } = &last.state
                    && (change.is_written() || fields::is_written(theirs))
                    && !change.is_same(theirs, &to)
                    && !change.is_same(theirs, &change.values().unwrap_or_default().0)
                {
                    change.set_from(&from);
                    if change.is_same(&from, &to) {
                        return Ok(replace(saving, last, change, now)?);
                    }
                    let mut edit = last.clone();
                    (edit.change, edit.made) = (change, now);
                    write(saving, &edit)?;
                    return Ok(Some(edit.id));
                }
                change.set_from(match &last.state {
                    EditState::Conflict { theirs } => theirs,
                    _ => &from,
                });
                return Ok(replace(saving, last, change, now)?);
            }
            change.set_from(&last_to);
        }
        let (from, _) = change.values().unwrap_or_default();
        if change.is_same(&from, &to) && !change.is_filled_in() {
            return Ok(None);
        }
    }
    if let Change::Items { add, remove, .. } = &change {
        for old in edits_of(saving, item)? {
            if old.is_refused() && old.change == change {
                delete(saving, old.id)?;
            }
        }
        if let Some(old) = edits_of(saving, item)?
            .into_iter()
            // A refused one stays, because something in it can be fine.
            .rfind(|edit| edit.subject() == new.subject() && !edit.is_refused())
            && old.is_untouched()
        {
            let before = value_before(saving, &old)?.unwrap_or_default();
            if let Some(merged) = merge_items(&old, &change, &before) {
                return Ok(replace(saving, &old, merged, now)?);
            }
        }
        if add.is_empty() && remove.is_empty() {
            return Ok(None);
        }
    }
    let mut marker = [0; 16];
    getrandom::fill(&mut marker).map_err(|_| StoreError::Damaged)?;
    new.marker = marker.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    let sql = "INSERT INTO edit (item, key, summary, change, state, made, marker)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
    saving.prepare_cached(sql)?.execute(params![
        item as i64,
        new.key,
        new.summary,
        to_json(&change)?,
        to_json(&new.state)?,
        millis(now),
        new.marker,
    ])?;
    Ok(Some(saving.last_insert_rowid()))
}

/// `before` is the list without either of them. `None` when the older one isn't about a list.
fn merge_items(old: &Edit, new: &Change, before: &Value) -> Option<Change> {
    let Change::Items { add, remove, .. } = new else {
        return None;
    };
    let mut merged = old.change.clone();
    let Change::Items {
        add: all,
        remove: gone,
        ..
    } = &mut merged
    else {
        return None;
    };
    fields::merge((all, gone), (add, remove), before);
    Some(merged)
}

fn is_in_service_space(saving: &Transaction, item: u64) -> Result<bool, StoreError> {
    let sql = "SELECT 1 FROM work_item LEFT JOIN reference ON kind = 'space'
                   AND reference.id = json_extract(fields, '$.project.id')
               WHERE work_item.id = ?1 AND ?2 IN (json_extract(json, '$.projectTypeKey'),
                   json_extract(fields, '$.project.projectTypeKey'))";
    let mut query = saving.prepare_cached(sql)?;
    Ok(query.exists(params![item as i64, SERVICE_SPACE])?)
}

/// Puts a new choice in the place of one that Jira doesn't have.
fn replace(
    saving: &Transaction,
    old: &Edit,
    change: Change,
    now: DateTime<Utc>,
) -> Result<Option<i64>, StoreError> {
    let (_, old_to) = old.change.values().unwrap_or_default();
    let (from, to) = change.values().unwrap_or_default();
    let is_undone = match &change {
        Change::Items { add, remove, .. } => add.is_empty() && remove.is_empty(),
        _ => change.is_same(&from, &to) && !change.is_filled_in(),
    };
    if is_undone || !change.is_same(&old_to, &to) {
        // It was written for another move.
        for mut comment in written_with(saving, old.id)? {
            comment.change = without_move(comment.change);
            comment.state = refused(MOVE_FAILED);
            write(saving, &comment)?;
        }
    }
    if is_undone {
        delete(saving, old.id)?;
        return Ok(None);
    }
    let mut edit = old.clone();
    (edit.change, edit.state, edit.made) = (change, EditState::Waiting, now);
    (edit.tries, edit.next_try) = (0, None);
    write(saving, &edit)?;
    Ok(Some(edit.id))
}

/// Removes a refused edit when someone makes a new choice. What was typed for it stays, unless
/// it comes back in the form of the new one.
fn make_way(saving: &Transaction, refused: &Edit, new: &Change) -> Result<(), StoreError> {
    if refused.change.is_text() || (refused.change.is_filled_in() && !new.has_form()) {
        return Ok(());
    }
    for mut comment in written_with(saving, refused.id)? {
        if new.has_form() {
            delete(saving, comment.id)?;
        } else {
            comment.change = without_move(comment.change);
            write(saving, &comment)?;
        }
    }
    delete(saving, refused.id)
}

fn change_unsent_comment(
    saving: &Transaction,
    id: i64,
    change: Change,
) -> Result<Option<i64>, EditError> {
    let edit = read_edit(saving, id)?.filter(Edit::is_untouched);
    let mut edit = edit.ok_or(EditError::BeingSent)?;
    let Change::EditComment { to, .. } = change else {
        delete(saving, id)?;
        return Ok(None);
    };
    if edit.is_refused() {
        edit.change = without_move(edit.change);
    }
    if let Change::AddComment { body, .. } = &mut edit.change {
        *body = to;
    }
    edit.state = EditState::Waiting;
    (edit.tries, edit.next_try) = (0, None);
    write(saving, &edit)?;
    Ok(Some(id))
}

/// What follows when a change doesn't happen: the next one about the same thing starts from the
/// value before it, and the comment that was written with it waits for the person.
fn undo(saving: &Transaction, edit: &Edit) -> Result<(), StoreError> {
    // A refused one already had this.
    if edit.is_refused() {
        return Ok(());
    }
    if let Some((from, _)) = edit.change.values() {
        let before = match &edit.state {
            EditState::Conflict { theirs } => theirs,
            _ => &from,
        };
        rebase_next(saving, edit, before)?;
    }
    for mut comment in written_with(saving, edit.id)? {
        comment.state = refused(MOVE_FAILED);
        write(saving, &comment)?;
    }
    Ok(())
}

/// Makes the next change of the same thing start from this value.
fn rebase_next(saving: &Transaction, edit: &Edit, value: &Value) -> Result<(), StoreError> {
    let later = edits_of(saving, edit.item)?.into_iter().find(|later| {
        later.id > edit.id
            && later.subject() == edit.subject()
            && !later.is_refused()
            && later.change.values().is_some()
    });
    if let Some(mut later) = later {
        later.change.set_from(value);
        write(saving, &later)?;
    }
    Ok(())
}

/// The value that a change starts from: the one in Jira, with the earlier edits.
fn value_before(saving: &Transaction, edit: &Edit) -> Result<Option<Value>, StoreError> {
    let Some(mut item) = crate::store::work_item_in_jira(saving, edit.item)? else {
        return Ok(None);
    };
    let mut earlier = edits_of(saving, edit.item)?;
    earlier.retain(|earlier| earlier.id < edit.id);
    let nobody = Person {
        id: String::new(),
        name: String::new(),
        email: None,
    };
    apply(saving, &mut item, &earlier, &nobody, &WorkTime::default())?;
    Ok(match &edit.change {
        Change::Status { .. } => Some(item.fields["status"].take()),
        Change::Assignee { .. } => Some(item.fields["assignee"].take()),
        Change::EditComment { id, .. } | Change::DeleteComment { id, .. } => {
            let comments = item.fields["comment"]["comments"].as_array();
            let comment = comments.and_then(|all| all.iter().find(|it| it["id"] == **id));
            comment.map(|comment| comment["body"].clone())
        }
        Change::Items { field, .. } => Some(item.fields[field.as_str()].clone()),
        Change::Field { field, .. } | Change::Estimate { field, .. } => {
            Some(fields::only_open(saving, &item.fields[field.as_str()])?)
        }
        Change::Action { .. } | Change::Rank { .. } | Change::AddComment { .. } => None,
    })
}

fn refused(reason: &str) -> EditState {
    EditState::Refused {
        reason: reason.into(),
    }
}

/// Back to waiting, after a try that is over. Jira does an action as often as we ask, and shows
/// nothing of it. So when one may have arrived, only the person can send it again.
fn let_wait(edit: &mut Edit) {
    if edit.state == EditState::Sending {
        let unclear = matches!(edit.change, Change::Action { .. }) && edit.may_have_arrived;
        edit.state = match unclear {
            true => EditState::Unsure,
            false => EditState::Waiting,
        };
    }
}

/// The comments that belong to a move.
fn written_with(db: &Connection, id: i64) -> Result<Vec<Edit>, StoreError> {
    let filter = "WHERE json_extract(change, '$.AddComment.after') = ?1";
    read_edits(db, filter, [id])
}

fn release_comments(saving: &Transaction, id: i64) -> Result<(), StoreError> {
    for mut comment in written_with(saving, id)? {
        comment.change = without_move(comment.change);
        write(saving, &comment)?;
    }
    Ok(())
}

fn without_move(change: Change) -> Change {
    match change {
        Change::AddComment { body, .. } => Change::AddComment { body, after: None },
        change => change,
    }
}

fn refresh_facts(saving: &Transaction, item: u64) -> Result<(), StoreError> {
    if let Some(item) = crate::store::work_item_in_jira(saving, item)? {
        save_facts(saving, &item)?;
    }
    Ok(())
}

fn edits_of(db: &Connection, item: u64) -> Result<Vec<Edit>, StoreError> {
    read_edits(db, "WHERE item = ?1", [item as i64])
}

fn read_edit(db: &Connection, id: i64) -> Result<Option<Edit>, StoreError> {
    Ok(read_edits(db, "WHERE edit.id = ?1", [id])?.pop())
}

fn read_edits(
    db: &Connection,
    filter: &str,
    values: impl rusqlite::Params,
) -> Result<Vec<Edit>, StoreError> {
    let mut query = db.prepare_cached(&format!("{SELECT} {filter} ORDER BY edit.id"))?;
    let rows = query.query_map(values, |row| Ok(read(row)))?;
    rows.map(|row| row?).collect()
}

fn read(row: &Row) -> Result<Edit, StoreError> {
    let time = |at: usize| -> Result<Option<DateTime<Utc>>, StoreError> {
        let millis: Option<i64> = row.get(at)?;
        let time = millis.map(DateTime::from_timestamp_millis);
        time.map(|time| time.ok_or(StoreError::Damaged)).transpose()
    };
    Ok(Edit {
        id: row.get(0)?,
        item: row.get::<_, i64>(1)? as u64,
        key: row.get(2)?,
        summary: row.get(3)?,
        change: from_json(&row.get::<_, String>(4)?)?,
        state: from_json(&row.get::<_, String>(5)?)?,
        made: time(6)?.ok_or(StoreError::Damaged)?,
        may_have_arrived: row.get(7)?,
        tries: row.get(8)?,
        first_try: time(9)?,
        last_try: time(10)?,
        next_try: time(11)?,
        marker: row.get(12)?,
    })
}

fn write(saving: &Transaction, edit: &Edit) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET change = ?2, state = ?3, may_have_arrived = ?4, tries = ?5,
                   first_try = ?6, last_try = ?7, next_try = ?8, made = ?9 WHERE id = ?1";
    saving.prepare_cached(sql)?.execute(params![
        edit.id,
        to_json(&edit.change)?,
        to_json(&edit.state)?,
        edit.may_have_arrived,
        edit.tries,
        edit.first_try.map(millis),
        edit.last_try.map(millis),
        edit.next_try.map(millis),
        millis(edit.made),
    ])?;
    Ok(())
}

fn delete(saving: &Transaction, id: i64) -> Result<(), StoreError> {
    let sql = "DELETE FROM edit WHERE id = ?1";
    saving.prepare_cached(sql)?.execute([id])?;
    Ok(())
}

fn write_transitions(
    db: &Connection,
    item: u64,
    status: &str,
    all: &[Transition],
) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO transitions (item, status, list, at)
               VALUES (?1, ?2, ?3, ?4)";
    let values = params![item as i64, status, to_json(&all)?, millis(Utc::now())];
    db.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

fn millis(time: DateTime<Utc>) -> i64 {
    time.timestamp_millis()
}

fn to_json(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Damaged)
}

fn from_json<T: DeserializeOwned>(json: &str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}
