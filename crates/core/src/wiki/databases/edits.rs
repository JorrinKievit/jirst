//! Adding and changing entries. Confluence has nothing against doing it twice, and says that one look
//! after a lost answer proves nothing. So after that Jirst looks three times, and then asks.

#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value as Json, json};
use ureq::http::Method;

use super::{Kind, Value, fetch::blank, read};
use crate::{
    api::Failed,
    edits::new_mark,
    store::StoreError,
    wiki::{
        Asked, Store,
        calls::databases as calls,
        edits::{
            ADD_ENTRIES, Arrived, CHANGE_ENTRIES, Next, Step, Why, WikiEdit, WikiState, refuse,
        },
        store::{
            databases::{
                BEHIND, Kept, Written, change_kept, fields, id_of, made_entry, put_made_entry,
            },
            edits as rows,
        },
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

/// When to look after a lost answer, counted from the request.
const LOOKS: [TimeDelta; 3] = [
    TimeDelta::seconds(5),
    TimeDelta::seconds(30),
    TimeDelta::minutes(5),
];
/// When this site last said that it takes no changes, and for how long that holds.
const CLOSED: &str = "entries closed";
const CLOSED_FOR: TimeDelta = TimeDelta::days(1);
/// In UTF-16.
const LONGEST_TEXT: usize = 100_000;
/// Confluence takes 5 MB in one request.
const MOST_BYTES: usize = 4_000_000;
/// The id of an entry that is only here starts with this.
const NEW: &str = "new:";

/// Another value for a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct CellChange {
    pub entry: String,
    pub field: String,
    /// What the person saw.
    pub saw: Value,
    pub to: Value,
}

/// Why something can't be changed here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CantChange {
    #[error("On this site, entries can only be changed in the browser")]
    NotOnThisSite,
    #[error("Confluence doesn't allow you to change this database")]
    NotAllowed,
    #[error("Confluence doesn't give the fields of this database yet")]
    NoFields,
    #[error("This field can only be changed in the browser")]
    Field,
    #[error("This text has formatting that would get lost. Change it in the browser")]
    Formatted,
    #[error("This text is too long for Confluence")]
    TooLong,
}

/// A change that Confluence doesn't have yet, per cell. A new entry has one without a field.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct EntryEdit {
    /// For [`Store::retry`] and [`Store::drop_edit`], which are about everything that went along
    /// with it.
    pub edit: i64,
    pub state: WikiState,
    pub entry: String,
    pub field: Option<String>,
    pub mine: Option<Value>,
    /// In a conflict.
    pub theirs: Option<Value>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Cell {
    entry: String,
    field: String,
    /// Every value that may be replaced: the one that the person saw, and what they gave it before
    /// while that was on its way.
    was: Vec<Json>,
    to: Json,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theirs: Option<Json>,
}

impl Cell {
    fn is_about(&self, other: &Cell) -> bool {
        (&self.entry, &self.field) == (&other.entry, &other.field)
    }
}

/// The data of a change.
#[derive(Clone, Serialize, Deserialize)]
struct Cells {
    cells: Vec<Cell>,
}

#[derive(Clone, Serialize, Deserialize)]
struct NewEntry {
    /// Its temporary id.
    id: String,
    values: BTreeMap<String, Json>,
}

/// The data of adding.
#[derive(Clone, Serialize, Deserialize)]
struct NewEntries {
    entries: Vec<NewEntry>,
}

/// To find new entries back.
#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// Those that were there before.
    there: HashSet<String>,
    /// What went out. The person can change the edit after its answer got lost.
    sent: Vec<NewEntry>,
    /// The answer got lost. "Try again" looks once more before it sends.
    is_lost: bool,
}

fn data<T: DeserializeOwned>(data: &Json) -> Result<T, StoreError> {
    T::deserialize(data).map_err(|_| StoreError::Damaged)
}

fn packed(value: &impl Serialize) -> Result<Json, StoreError> {
    serde_json::to_value(value).map_err(|_| StoreError::Damaged)
}

/// Whether two cells say the same. Confluence writes some values in several ways.
pub(in crate::wiki) fn same(a: &Json, b: &Json) -> bool {
    match (read::value(a), read::value(b)) {
        (Value::Text { plain: a, rich: x }, Value::Text { plain: b, rich: y }) => {
            let (x, y) = (x.filter(is_formatted), y.filter(is_formatted));
            clean(&a) == clean(&b) && x == y
        }
        (Value::Number { value: a, .. }, Value::Number { value: b, .. }) => a == b,
        (Value::Tags(a), Value::Tags(b)) => {
            let ids =
                |all: Vec<super::Tag>| all.into_iter().map(|it| it.id).collect::<BTreeSet<_>>();
            ids(a) == ids(b)
        }
        (a, b) => a == b,
    }
}

/// Whether plain text loses something of this.
pub fn is_formatted(rich: &Json) -> bool {
    fn has_marks(node: &Json) -> bool {
        let marks = node["marks"].as_array().is_some_and(|it| !it.is_empty());
        marks
            || node["content"]
                .as_array()
                .into_iter()
                .flatten()
                .any(has_marks)
    }
    read::has_more(rich) || has_marks(rich)
}

/// As Confluence keeps it.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // It would leave this out, and make one word of two.
    let text = text.replace('\t', " ");
    text.chars().filter(|c| *c == '\n' || *c >= ' ').collect()
}

/// A cell with this value. `None` for what can't be written.
fn cell(kind: &Kind, value: &Value) -> Option<Json> {
    Some(match (kind, value) {
        (Kind::Text, Value::Empty) => json!({"type": "text", "plain": null}),
        (Kind::Text, Value::Text { plain, rich }) => {
            json!({"type": "text", "plain": plain, "rich": rich})
        }
        (Kind::Number, Value::Empty) => json!({"type": "number", "value": null}),
        (Kind::Number, Value::Number { text, .. }) => json!({"type": "number", "value": text}),
        (Kind::Checkbox, Value::Empty) => json!({"type": "checkbox", "value": null}),
        (Kind::Checkbox, Value::Checked(it)) => json!({"type": "checkbox", "value": it}),
        (Kind::Date, Value::Empty) => json!({"type": "date", "value": null}),
        (Kind::Date, Value::Day(day)) => json!({"type": "date", "value": day.to_string()}),
        (Kind::Date, Value::Time(time)) => {
            let time = time.format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string();
            json!({"type": "date", "value": time})
        }
        (Kind::Tags, Value::Empty) => json!({"type": "select", "value": null}),
        (Kind::Tags, Value::Tags(tags)) => json!({"type": "select", "value": tags}),
        _ => return None,
    })
}

/// The same for a new value, as Confluence takes it.
fn wanted(kind: &Kind, value: &Value) -> Result<Json, CantChange> {
    let value = match value {
        Value::Text { plain, .. } => {
            let plain = clean(plain);
            if plain.encode_utf16().count() > LONGEST_TEXT {
                return Err(CantChange::TooLong);
            }
            match plain.is_empty() {
                true => Value::Empty,
                false => Value::Text { plain, rich: None },
            }
        }
        // It takes no exponent.
        Value::Number { value, text } if text.contains(['e', 'E']) => Value::Number {
            value: *value,
            text: value.to_string(),
        },
        Value::Tags(tags) => {
            let mut seen = HashSet::new();
            let mut tags = tags.clone();
            tags.retain(|it| seen.insert(it.id.clone()));
            Value::Tags(tags)
        }
        value => value.clone(),
    };
    cell(kind, &value).ok_or(CantChange::Field)
}

/// A cell without what only an answer has.
fn outgoing(cell: &Json) -> Json {
    let mut cell = cell.clone();
    if let Some(cell) = cell.as_object_mut() {
        cell.remove("rich");
    }
    let tags = cell.get_mut("value").and_then(Json::as_array_mut);
    for tag in tags.into_iter().flatten() {
        *tag = json!({"id": tag["id"]});
    }
    cell
}

fn kind_of(fields: &[Json], field: &str) -> Option<Kind> {
    let field = fields.iter().find(|it| it["id"] == field)?;
    Some(read::kind(field["type"].as_str()?))
}

/// "Try again" in a conflict means that mine goes over theirs. Tells whether there was any.
pub(in crate::wiki) fn take_theirs(edit: &mut Json) -> bool {
    let Ok(mut all) = data::<Cells>(edit) else {
        return false;
    };
    let mut has_any = false;
    for cell in &mut all.cells {
        if let Some(theirs) = cell.theirs.take() {
            (cell.was, has_any) = (vec![theirs], true);
        }
    }
    if let Ok(new) = packed(&all) {
        *edit = new;
    }
    has_any
}

/// Puts what waits into the entries. A change that someone has to look at isn't shown as if it is
/// there, but a new entry stays in sight.
pub(super) fn lay_over(
    store: &Store,
    id: u64,
    kept: &mut Kept,
) -> Result<Vec<EntryEdit>, StoreError> {
    let mut all = Vec::new();
    let edits = rows::edits_of(&store.db, id)?;
    let places = kept.entries.iter().flatten().enumerate();
    let mut places: HashMap<String, usize> =
        places.map(|(at, it)| (id_of(it).to_string(), at)).collect();
    for edit in edits {
        // One that can't be read is in the list of waiting changes.
        if edit.step == ADD_ENTRIES
            && let Ok(new) = data::<NewEntries>(&edit.data)
        {
            for it in new.entries {
                let mut entry = blank(kept, &it.id);
                for (field, cell) in it.values {
                    entry["values"][field] = cell;
                }
                // Alone it would look like all there is.
                if let Some(entries) = &mut kept.entries {
                    places.insert(it.id.clone(), entries.len());
                    entries.push(entry);
                }
                all.push(EntryEdit {
                    edit: edit.id,
                    state: edit.state.clone(),
                    entry: it.id,
                    field: None,
                    mine: None,
                    theirs: None,
                });
            }
        } else if edit.step == CHANGE_ENTRIES
            && let Ok(cells) = data::<Cells>(&edit.data)
        {
            let is_going = matches!(edit.state, WikiState::Waiting | WikiState::Sending);
            for it in cells.cells {
                if is_going
                    && let Some(at) = places.get(&it.entry)
                    && let Some(entries) = &mut kept.entries
                {
                    entries[*at]["values"][&it.field] = it.to.clone();
                }
                all.push(EntryEdit {
                    edit: edit.id,
                    state: edit.state.clone(),
                    mine: Some(read::value(&it.to)),
                    theirs: it.theirs.as_ref().map(read::value),
                    entry: it.entry,
                    field: Some(it.field),
                });
            }
        }
    }
    Ok(all)
}

/// Splits it into what fits in one request.
fn chunks<T: Serialize>(
    all: Vec<T>,
    entry: impl Fn(&T) -> &str,
) -> Result<Vec<Vec<T>>, StoreError> {
    let mut chunks: Vec<Vec<T>> = Vec::new();
    let (mut entries, mut bytes) = (HashSet::new(), 0);
    for it in all {
        let size = packed(&it)?.to_string().len();
        let is_new = !entries.contains(entry(&it));
        let is_full = is_new && entries.len() == calls::MOST_CHANGED || bytes + size > MOST_BYTES;
        if is_full || chunks.is_empty() {
            chunks.push(Vec::new());
            (entries, bytes) = (HashSet::new(), 0);
        }
        entries.insert(entry(&it).to_string());
        bytes += size;
        if let Some(chunk) = chunks.last_mut() {
            chunk.push(it);
        }
    }
    Ok(chunks)
}

impl Store {
    /// Whether entries can be added and changed, as far as Jirst knows. Atlassian only allows it on
    /// sites that take part in an early access.
    pub fn can_change_entries(
        &self,
        database: u64,
        now: DateTime<Utc>,
    ) -> Result<Result<(), CantChange>, StoreError> {
        if self.is_closed(now)? {
            return Ok(Err(CantChange::NotOnThisSite));
        }
        let operations = self.content(database)?.and_then(|it| it.operations);
        if operations.is_some_and(|it| !it.contains(&"update".into())) {
            return Ok(Err(CantChange::NotAllowed));
        }
        let fields = fields(&self.db, database)?;
        Ok(fields.map(|_| ()).ok_or(CantChange::NoFields))
    }

    fn is_closed(&self, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let since = self.setting(CLOSED)?.and_then(|it| it.parse().ok());
        Ok(since.is_some_and(|it: DateTime<Utc>| (now - it).abs() < CLOSED_FOR))
    }

    /// Adds entries behind the others, by field. Gives their temporary ids. A field that isn't in
    /// there gets what Confluence fills in by itself.
    pub fn add_entries(
        &mut self,
        database: u64,
        all: &[BTreeMap<String, Value>],
        now: DateTime<Utc>,
    ) -> Result<Result<Vec<String>, CantChange>, StoreError> {
        if let Err(why) = self.can_change_entries(database, now)? {
            return Ok(Err(why));
        }
        let change = self.change()?;
        let fields = fields(&change, database)?.unwrap_or_default();
        let mut new = Vec::new();
        for it in all {
            let mut values = BTreeMap::new();
            for (field, value) in it {
                let kind = kind_of(&fields, field).ok_or(CantChange::Field);
                match kind.and_then(|kind| wanted(&kind, value)) {
                    Ok(cell) => _ = values.insert(field.clone(), cell),
                    Err(why) => return Ok(Err(why)),
                }
            }
            if values.is_empty() {
                // Confluence wants a value, and "nothing" is one.
                let mut nothing = fields.iter().filter_map(|it| {
                    let id = it["id"].as_str()?;
                    Some((id.to_string(), cell(&kind_of(&fields, id)?, &Value::Empty)?))
                });
                match nothing.next() {
                    Some((field, cell)) => _ = values.insert(field, cell),
                    None => return Ok(Err(CantChange::Field)),
                }
            }
            let id = format!("{NEW}{}", new_mark());
            new.push(NewEntry { id, values });
        }
        let ids = new.iter().map(|it| it.id.clone()).collect();
        for entries in chunks(new, |it| &it.id)? {
            let data = packed(&NewEntries { entries })?;
            rows::insert(&change, database, (ADD_ENTRIES, ""), &data, now)?;
        }
        change.commit()?;
        Ok(Ok(ids))
    }

    /// Gives cells another value. All of them or none.
    pub fn change_entries(
        &mut self,
        database: u64,
        changes: &[CellChange],
        now: DateTime<Utc>,
    ) -> Result<Result<(), CantChange>, StoreError> {
        if let Err(why) = self.can_change_entries(database, now)? {
            return Ok(Err(why));
        }
        let change = self.change()?;
        let fields = fields(&change, database)?.unwrap_or_default();
        let mut queue = Queue::read(&change, database)?;
        let mut new = Vec::<Cell>::new();
        let mut places = HashMap::new();
        for it in changes {
            let Some(kind) = kind_of(&fields, &it.field) else {
                return Ok(Err(CantChange::Field));
            };
            if let Value::Text {
                rich: Some(rich), ..
            } = &it.saw
                && is_formatted(rich)
            {
                return Ok(Err(CantChange::Formatted));
            }
            let Some(saw) = cell(&kind, &it.saw) else {
                return Ok(Err(CantChange::Field));
            };
            let to = match wanted(&kind, &it.to) {
                Ok(to) => to,
                Err(why) => return Ok(Err(why)),
            };
            // A screen can still have the temporary id.
            let entry = made_entry(&change, &it.entry)?.unwrap_or_else(|| it.entry.clone());
            let cell = Cell {
                entry,
                field: it.field.clone(),
                was: vec![saw],
                to,
                theirs: None,
            };
            let about = (cell.entry.clone(), cell.field.clone());
            if let Some(at) = places.get(&about) {
                let same: &mut Cell = &mut new[*at];
                same.to = cell.to;
            } else if !queue.put_in_new(&cell, None)
                && let Some(cell) = queue.put_in_waiting(cell)
            {
                places.insert(about, new.len());
                new.push(cell);
            }
        }
        queue.save(&change)?;
        for cells in chunks(new, |it| &it.entry)? {
            let data = packed(&Cells { cells })?;
            rows::insert(&change, database, (CHANGE_ENTRIES, ""), &data, now)?;
        }
        change.commit()?;
        Ok(Ok(()))
    }
}

/// The queue of a database, read once for all cells that change together.
struct Queue {
    edits: Vec<Queued>,
    /// Something else that waits, such as a restriction. What was typed after it may not go before
    /// it.
    last_other: Option<i64>,
}

struct Queued {
    edit: WikiEdit,
    what: What,
    is_changed: bool,
}

enum What {
    New(NewEntries),
    Cells(Cells),
    Other,
}

impl Queue {
    fn read(change: &Transaction, database: u64) -> Result<Queue, StoreError> {
        let mut edits = Vec::new();
        let mut last_other = None;
        for edit in rows::edits_of(change, database)? {
            let what = match &*edit.step {
                ADD_ENTRIES | CHANGE_ENTRIES if edit.is_unreadable() => What::Other,
                ADD_ENTRIES => What::New(data(&edit.data)?),
                CHANGE_ENTRIES => What::Cells(data(&edit.data)?),
                _ => {
                    last_other = Some(edit.id);
                    What::Other
                }
            };
            edits.push(Queued {
                edit,
                what,
                is_changed: false,
            });
        }
        Ok(Queue { edits, last_other })
    }

    fn save(self, change: &Transaction) -> Result<(), StoreError> {
        for it in self.edits.iter().filter(|it| it.is_changed) {
            match &it.what {
                What::New(all) => rows::set_data(change, it.edit.id, &packed(all)?)?,
                What::Cells(all) => put_cells(change, it.edit.id, all)?,
                What::Other => {}
            }
        }
        Ok(())
    }

    /// Changes an entry that isn't on its way yet. `false` when there is no such one, or when
    /// something else waits behind it. `from` is the edit that the cell comes out of, when it is the
    /// turn of that one: then nothing else does.
    fn put_in_new(&mut self, cell: &Cell, from: Option<i64>) -> bool {
        if !cell.entry.starts_with(NEW) {
            return false;
        }
        let last_other = self.last_other.filter(|_| from.is_none());
        let mut is_in = false;
        for it in &mut self.edits {
            let is_behind = last_other.is_some_and(|other| other > it.edit.id);
            if !it.edit.is_here() || is_behind {
                continue;
            }
            let What::New(all) = &mut it.what else {
                continue;
            };
            if let Some(entry) = all.entries.iter_mut().find(|it| it.id == cell.entry) {
                entry.values.insert(cell.field.clone(), cell.to.clone());
                it.is_changed = true;
                is_in = true;
                break;
            }
        }
        if is_in {
            // Earlier changes of it are older than what the entry has now.
            self.remove_before(from, |it| it.is_about(cell));
        }
        is_in
    }

    /// Takes cells out of the changes before this one, or out of all of them.
    fn remove_before(&mut self, before: Option<i64>, is_old: impl Fn(&Cell) -> bool) {
        for it in &mut self.edits {
            if before.is_some_and(|before| it.edit.id >= before) || !it.edit.is_here() {
                continue;
            }
            if let What::Cells(all) = &mut it.what {
                let count = all.cells.len();
                all.cells.retain(|it| !is_old(it));
                it.is_changed |= all.cells.len() < count;
            }
        }
    }

    /// Lets a cell take the place of earlier changes of it. Gives it back when it needs an edit of
    /// its own.
    fn put_in_waiting(&mut self, mut new: Cell) -> Option<Cell> {
        let mut is_after_another = false;
        for it in self.edits.iter_mut().rev() {
            let What::Cells(all) = &mut it.what else {
                continue;
            };
            let Some(at) = all.cells.iter().position(|it| it.is_about(&new)) else {
                continue;
            };
            let old = all.cells[at].clone();
            let is_waiting = it.edit.is_here() && it.edit.state == WikiState::Waiting;
            let is_last = self.last_other.is_none_or(|other| other < it.edit.id);
            if is_waiting && !is_after_another && is_last {
                if let [was] = &old.was[..]
                    && same(was, &new.to)
                {
                    all.cells.remove(at);
                } else {
                    all.cells[at].to = new.to;
                }
                it.is_changed = true;
                return None;
            }
            if it.edit.is_here() && !is_waiting {
                // The person saw what the site has, and this is their answer.
                all.cells.remove(at);
                it.is_changed = true;
                if it.edit.state != WikiState::Unsure {
                    continue;
                }
            }
            // It may have arrived, or still will.
            new.was.extend(old.was);
            new.was.push(old.to);
            is_after_another = true;
        }
        let is_same = !is_after_another && new.was.iter().all(|it| same(it, &new.to));
        (!is_same).then_some(new)
    }

    /// Confluence made an entry. What waits for it gets its id, and also accepts what the entry
    /// went out with. Gives back what doesn't go along with one of those. A change of that cell
    /// that is still here was always typed later, see [`Queue::put_in_new`].
    fn take_real_id(&mut self, was: &str, id: &str, mut newer: Vec<Cell>) -> Vec<Cell> {
        for it in &mut self.edits {
            let What::Cells(all) = &mut it.what else {
                continue;
            };
            for cell in all.cells.iter_mut().filter(|it| it.entry == was) {
                cell.entry = id.into();
                it.is_changed = true;
                if let Some(at) = newer.iter().position(|it| it.is_about(cell)) {
                    cell.was.extend(newer[at].was.iter().cloned());
                    cell.was.push(newer[at].to.clone());
                    // One that was stopped may never go.
                    if it.edit.state == WikiState::Waiting {
                        newer.remove(at);
                    }
                }
            }
        }
        newer
    }
}

/// Without any the edit goes.
fn put_cells(change: &Transaction, edit: i64, all: &Cells) -> Result<(), StoreError> {
    match all.cells.is_empty() {
        true => rows::remove(change, edit),
        false => rows::set_data(change, edit, &packed(all)?),
    }
}

/// What became of the cells that don't go out.
type Stops = Vec<(WikiState, Vec<Cell>)>;

/// What to do with an edit after a part of it was stopped.
enum Rest {
    /// The cells that can go. Can be none.
    Goes,
    /// All of it has this state.
    Stops(WikiState),
    /// The person changed it meanwhile.
    Changed,
}

impl Store {
    /// Makes a change ready to go: with real ids, and without what is newer elsewhere. `None` when
    /// the person took it back.
    fn ready_cells(&mut self, edit: &WikiEdit) -> Result<Option<(Json, Cells)>, StoreError> {
        let change = self.change()?;
        let Some(now) = rows::edit(&change, edit.id)? else {
            return Ok(None);
        };
        let mut all: Cells = data(&now.data)?;
        let mut queue = Queue::read(&change, edit.content)?;
        // Someone has to look at a new entry first, and it takes this along. Without that entry
        // there is nothing to change.
        all.cells.retain(|it| {
            let is_only_here = it.entry.starts_with(NEW);
            if is_only_here {
                queue.put_in_new(it, Some(edit.id));
            }
            !is_only_here
        });
        // These were stopped after the person gave the cell yet another value.
        queue.remove_before(Some(edit.id), |it| {
            all.cells.iter().any(|new| new.is_about(it))
        });
        queue.save(&change)?;
        let data = packed(&all)?;
        rows::set_data(&change, edit.id, &data)?;
        change.commit()?;
        Ok(Some((data, all)))
    }

    /// Keeps these cells in the edit, and gives the others an edit of their own, so that one doesn't
    /// hold up the rest.
    fn split(
        &mut self,
        edit: &WikiEdit,
        before: &Json,
        goes: &[Cell],
        stops: Stops,
    ) -> Result<Rest, StoreError> {
        let change = self.change()?;
        if rows::edit(&change, edit.id)?.is_none_or(|it| it.data != *before) {
            return Ok(Rest::Changed);
        }
        // The person gave some of these another value since, and that one gets its own answer.
        let queue = Queue::read(&change, edit.content)?;
        let later = queue.edits.iter().filter(|it| it.edit.id > edit.id);
        let later: Vec<&Cell> = later
            .filter_map(|it| match &it.what {
                What::Cells(all) => Some(&all.cells),
                _ => None,
            })
            .flatten()
            .collect();
        let mut stops = stops;
        for (_, cells) in &mut stops {
            cells.retain(|it| !later.iter().any(|new| new.is_about(it)));
        }
        stops.retain(|it| !it.1.is_empty());
        let mut rest = Rest::Goes;
        if goes.is_empty() && stops.len() == 1 {
            let (state, cells) = stops.remove(0);
            rows::set_data(&change, edit.id, &packed(&Cells { cells })?)?;
            rest = Rest::Stops(state);
        } else {
            let cells = goes.to_vec();
            rows::set_data(&change, edit.id, &packed(&Cells { cells })?)?;
        }
        for (state, cells) in stops {
            let data = packed(&Cells { cells })?;
            let about = (CHANGE_ENTRIES, "");
            let new = rows::insert(&change, edit.content, about, &data, edit.made)?;
            rows::set_state(&change, new, &state)?;
        }
        change.commit()?;
        Ok(rest)
    }

    /// Confluence has these, so the edit goes.
    fn cells_arrived(
        &mut self,
        edit: &WikiEdit,
        cells: Vec<Cell>,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        change_kept(&change, edit.content, |kept| {
            for it in cells {
                kept.wrote(Written {
                    at: now,
                    entry: it.entry,
                    field: Some(it.field),
                    was: it.was,
                    to: it.to,
                });
            }
        })?;
        rows::remove(&change, edit.id)?;
        Ok(change.commit()?)
    }

    /// The same for new entries, as they went out and with the ids that they got. What the person
    /// changed since then becomes a change, in the same place: anything after it was typed later.
    fn entries_arrived(
        &mut self,
        edit: &WikiEdit,
        made: &[(NewEntry, String)],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        let mut there = HashMap::new();
        change_kept(&change, edit.content, |kept| {
            for (new, id) in made {
                let mut entry = blank(kept, id);
                for (field, cell) in &new.values {
                    entry["values"][field] = cell.clone();
                }
                there.insert(id, entry.clone());
                kept.wrote(Written {
                    at: now,
                    entry: id.clone(),
                    field: None,
                    was: Vec::new(),
                    to: entry,
                });
            }
        })?;
        let wanted: NewEntries = match rows::edit(&change, edit.id)? {
            Some(edit) => data(&edit.data)?,
            None => NewEntries {
                entries: Vec::new(),
            },
        };
        let mut queue = Queue::read(&change, edit.content)?;
        let mut newer = Vec::new();
        for (new, id) in made {
            put_made_entry(&change, edit.content, &new.id, id)?;
            let wanted = wanted.entries.iter().find(|it| it.id == new.id);
            let values = wanted.into_iter().flat_map(|it| &it.values);
            let values = values.filter(|(field, to)| new.values.get(*field) != Some(*to));
            let cells = values.map(|(field, to)| {
                let was = there.get(id).and_then(|it| it["values"].get(field));
                Cell {
                    entry: id.clone(),
                    field: field.clone(),
                    was: was.cloned().into_iter().collect(),
                    to: to.clone(),
                    theirs: None,
                }
            });
            newer.extend(queue.take_real_id(&new.id, id, cells.collect()));
        }
        queue.save(&change)?;
        match newer.is_empty() {
            true => rows::remove(&change, edit.id)?,
            false => {
                let data = packed(&Cells { cells: newer })?;
                rows::becomes(&change, edit.id, CHANGE_ENTRIES, &data)?;
            }
        }
        Ok(change.commit()?)
    }
}

/// What the site has of the cells of a change.
#[derive(Default)]
struct Compared {
    mine: Vec<Cell>,
    before: Vec<Cell>,
    theirs: Vec<Cell>,
    entry_gone: Vec<Cell>,
    field_gone: Vec<Cell>,
}

impl Compared {
    fn of(cells: Vec<Cell>, now: &HashMap<String, Json>) -> Compared {
        let mut all = Compared::default();
        for mut cell in cells {
            let Some(entry) = now.get(&cell.entry) else {
                all.entry_gone.push(cell);
                continue;
            };
            let Some(value) = entry["values"].get(&cell.field) else {
                all.field_gone.push(cell);
                continue;
            };
            cell.theirs = None;
            if same(value, &cell.to) {
                all.mine.push(cell);
            } else if cell.was.iter().any(|it| same(it, value)) {
                all.before.push(cell);
            } else {
                cell.theirs = Some(value.clone());
                all.theirs.push(cell);
            }
        }
        all
    }

    fn stops(self) -> Stops {
        vec![
            (WikiState::Conflict, self.theirs),
            (WikiState::Refused(Why::EntryGone), self.entry_gone),
            (WikiState::Refused(Why::FieldGone), self.field_gone),
        ]
    }
}

fn entries_in(cells: &[Cell]) -> Vec<String> {
    let ids: BTreeSet<&String> = cells.iter().map(|it| &it.entry).collect();
    ids.into_iter().cloned().collect()
}

/// How long until the next look. `None` after the last one.
fn next_look(edit: &WikiEdit, now: DateTime<Utc>) -> Option<Duration> {
    let past = now - edit.last_try?;
    let next = LOOKS.into_iter().find(|it| *it > past)?;
    // A clock that went back may not make it wait for hours.
    (next - past).min(LOOKS[2]).to_std().ok()
}

pub(in crate::wiki) struct Change;

impl Step for Change {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        if to.store.is_closed(to.now())? {
            return Ok(refuse(Why::NotOnThisSite));
        }
        let Some((before, all)) = to.store.ready_cells(edit)? else {
            return Ok(Next::Dropped);
        };
        if all.cells.is_empty() {
            return Ok(Next::Done);
        }
        let now = match to.entries_now(edit.content, &entries_in(&all.cells))? {
            Ok(now) => now,
            Err(why) => return Ok(refuse(why)),
        };
        let mut compared = Compared::of(all.cells, &now);
        let goes = std::mem::take(&mut compared.before);
        match to.store.split(edit, &before, &goes, compared.stops())? {
            Rest::Goes if goes.is_empty() => return Ok(Next::Done),
            Rest::Goes => {}
            Rest::Stops(state) => return Ok(Next::Stop(state)),
            Rest::Changed => return Ok(Next::Later(Duration::ZERO)),
        }
        // From here on the person can't change it any more.
        if !to.holds(
            edit,
            &packed(&Cells {
                cells: goes.clone(),
            })?,
        )? {
            return Ok(Next::Later(Duration::ZERO));
        }
        let mut entries = BTreeMap::<&str, serde_json::Map<String, Json>>::new();
        for it in &goes {
            let values = entries.entry(&it.entry).or_default();
            values.insert(it.field.clone(), outgoing(&it.to));
        }
        let entries = entries.into_iter();
        let entries: Vec<_> = entries
            .map(|(id, values)| json!({"id": id, "values": values}))
            .collect();
        if let Err(next) = to.write_entries(edit, Method::PATCH, &json!({"entries": entries}))? {
            return Ok(next);
        }
        to.store.cells_arrived(edit, goes, to.now())?;
        to.look_soon(edit.content);
        Ok(Next::Done)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let all: Cells = data(&edit.data)?;
        let now = match to.entries_now(edit.content, &entries_in(&all.cells))? {
            Ok(now) => now,
            Err(why) => return Ok(Arrived::Stop(WikiState::Refused(why))),
        };
        let mut compared = Compared::of(all.cells, &now);
        let is_proof = |it: &Cell| !it.was.iter().any(|was| same(was, &it.to));
        let count = [&compared.before, &compared.theirs];
        let is_mine = count.iter().all(|it| it.is_empty()) && !compared.mine.is_empty();
        // Confluence does all of it or nothing. So what differs by now came after mine.
        if is_mine || compared.mine.iter().any(is_proof) {
            let mine = std::mem::take(&mut compared.mine);
            to.store.cells_arrived(edit, mine, to.now())?;
            to.look_soon(edit.content);
            return Ok(Arrived::Yes);
        }
        if !compared.before.is_empty()
            && let Some(wait) = next_look(edit, to.now())
        {
            return Ok(Arrived::LookAgain(wait));
        }
        let unsure = std::mem::take(&mut compared.before);
        let mut stops = compared.stops();
        stops.push((WikiState::Unsure, unsure));
        Ok(match to.store.split(edit, &edit.data, &[], stops)? {
            Rest::Stops(state) => Arrived::Stop(state),
            // The others have an edit of their own now.
            Rest::Goes => Arrived::Yes,
            Rest::Changed => Arrived::LookAgain(Duration::from_secs(1)),
        })
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}

/// Which of the entries on the site are the new ones.
enum Found {
    All(Vec<String>),
    /// Someone else added the same.
    TooMany,
    /// None, or not all of them.
    TooFew,
}

fn find(new: &[NewEntry], site: &[Json], there: &HashSet<String>) -> Found {
    let mut left: Vec<&Json> = site
        .iter()
        .filter(|it| !there.contains(id_of(it)))
        .collect();
    let is_it = |new: &NewEntry, it: &Json| {
        let mut values = new.values.iter();
        values.all(|(field, cell)| {
            let value = it["values"].get(field);
            value.is_some_and(|it| same(it, cell))
        })
    };
    // The one with the most in it first, because the others fit on more. They are in the order in
    // which they were sent.
    let mut order: Vec<usize> = (0..new.len()).collect();
    order.sort_by_key(|at| std::cmp::Reverse(new[*at].values.len()));
    let mut ids = vec![String::new(); new.len()];
    for at in order {
        let Some(place) = left.iter().position(|it| is_it(&new[at], it)) else {
            return Found::TooFew;
        };
        ids[at] = id_of(left.remove(place)).into();
    }
    match left.iter().any(|it| new.iter().any(|new| is_it(new, it))) {
        true => Found::TooMany,
        false => Found::All(ids),
    }
}

pub(in crate::wiki) struct Add;

impl Step for Add {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        if to.store.is_closed(to.now())? {
            return Ok(refuse(Why::NotOnThisSite));
        }
        let Some(all) = to.take_entries(edit.content)? else {
            return Ok(refuse(Why::DatabaseGone));
        };
        let Some(edit) = to.store.edit(edit.id)? else {
            return Ok(Next::Dropped);
        };
        let new: NewEntries = data(&edit.data)?;
        let old: Option<Progress> = rows::progress(&to.store.db, edit.id)?;
        if let Some(old) = old.filter(|it| it.is_lost) {
            match find(&old.sent, &all.entries, &old.there) {
                // It came after all.
                Found::All(ids) => {
                    to.take_entries_made(&edit, old.sent, ids)?;
                    return Ok(Next::Done);
                }
                // One of them is most likely mine, and another one doesn't help.
                Found::TooMany => return Ok(Next::Stop(WikiState::Unsure)),
                Found::TooFew => {}
            }
        }
        let there = all.entries.iter().map(|it| id_of(it).to_string()).collect();
        let progress = Progress {
            there,
            sent: new.entries.clone(),
            is_lost: false,
        };
        rows::set_progress(&to.store.db, edit.id, &progress)?;
        if !to.holds(&edit, &edit.data)? {
            return Ok(Next::Later(Duration::ZERO));
        }
        let entries = new.entries.iter().map(|it| {
            let values = it.values.iter();
            let values: serde_json::Map<_, _> = values
                .map(|(field, cell)| (field.clone(), outgoing(cell)))
                .collect();
            json!({"values": values})
        });
        let body = json!({"entries": entries.collect::<Vec<_>>()});
        let answer = match to.write_entries(&edit, Method::POST, &body)? {
            Ok(answer) => answer,
            Err(next) => return Ok(next),
        };
        // Without its ids it is as good as no answer.
        let unreadable = || Asked::Unexpected("new entries without their ids".into());
        let ids = made_ids(&answer, new.entries.len()).ok_or_else(unreadable)?;
        to.take_entries_made(&edit, new.entries, ids)?;
        Ok(Next::Done)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(mut progress): Option<Progress> = rows::progress(&to.store.db, edit.id)? else {
            return Ok(Arrived::Unknown);
        };
        // Before anything that can stop it: "Try again" has to know this.
        progress.is_lost = true;
        rows::set_progress(&to.store.db, edit.id, &progress)?;
        let Some(all) = to.take_entries(edit.content)? else {
            return Ok(Arrived::Stop(WikiState::Refused(Why::DatabaseGone)));
        };
        Ok(match find(&progress.sent, &all.entries, &progress.there) {
            Found::All(ids) => {
                to.take_entries_made(edit, progress.sent, ids)?;
                Arrived::Yes
            }
            Found::TooMany => Arrived::Unknown,
            Found::TooFew => match next_look(edit, to.now()) {
                Some(wait) => Arrived::LookAgain(wait),
                None => Arrived::Unknown,
            },
        })
    }

    fn after(&self, _: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // It can be a change by now, and that one still has to go.
        Ok(match &*edit.step {
            ADD_ENTRIES => Next::Done,
            _ => Next::Dropped,
        })
    }
}

/// The ids in the answer, in the order of the request.
fn made_ids(answer: &Json, count: usize) -> Option<Vec<String>> {
    let mut ids = vec![None; count];
    for it in answer["results"].as_array()? {
        let place = ids.get_mut(it["index"].as_u64()? as usize)?;
        *place = Some(it["id"].as_str()?.to_string());
    }
    ids.into_iter().collect()
}

impl WikiSyncer {
    /// Marks an edit as on its way, so that the person can't change it any more. `false` when they
    /// did since it was read.
    fn holds(&mut self, edit: &WikiEdit, data: &Json) -> Result<bool, Halt> {
        if !self.store.trying_edit(edit.id, self.now())? {
            return Ok(false);
        }
        let is_same = self.store.edit(edit.id)?.is_some_and(|it| it.data == *data);
        if !is_same {
            self.store.never_arrived(edit.id)?;
        }
        Ok(is_same)
    }

    fn take_entries_made(
        &mut self,
        edit: &WikiEdit,
        new: Vec<NewEntry>,
        ids: Vec<String>,
    ) -> Result<(), Halt> {
        let made: Vec<(NewEntry, String)> = new.into_iter().zip(ids).collect();
        self.store.entries_arrived(edit, &made, self.now())?;
        for (new, id) in made {
            self.way.tell(WikiEvent::MadeEntry {
                database: edit.content,
                was: new.id,
                id,
            });
        }
        // Confluence fills in some fields by itself.
        self.look_soon(edit.content);
        Ok(())
    }

    /// Sends a change of entries. The inner error is for when Confluence says why not.
    fn write_entries(
        &mut self,
        edit: &WikiEdit,
        method: Method,
        body: &Json,
    ) -> Result<Result<Json, Next>, Halt> {
        let path = calls::entries(edit.content);
        let code = RefCell::new(None);
        let sent = self.write_with(edit, |client| {
            let sent = client.change(method.clone(), &path, Some(body));
            sent.map_err(|failed| {
                // The documentation says that these save nothing.
                let nothing = [
                    "WRITE_FAILED",
                    "RESPONSE_VALIDATION_FAILED",
                    "SERVICE_DISABLED",
                ];
                let is_nothing = |it: &String| nothing.contains(&&**it);
                let is_saved = !failed.code.as_ref().is_some_and(is_nothing);
                code.replace(failed.code.clone());
                Failed {
                    may_have_arrived: failed.may_have_arrived && is_saved,
                    ..failed
                }
            })
        });
        let why = match sent {
            Ok(Some(answer)) => return Ok(Ok(answer)),
            Ok(None) => return Ok(Err(Next::Dropped)),
            Err(Halt::Asked(why)) => why,
            Err(halt) => return Err(halt),
        };
        Ok(Err(match (&why, code.into_inner().as_deref()) {
            (Asked::NotAllowed, Some("FEATURE_NOT_ENABLED")) => {
                let now = self.now().to_rfc3339();
                self.store.set_setting(CLOSED, &now)?;
                refuse(Why::NotOnThisSite)
            }
            (Asked::Gone, Some("ENTRY_NOT_FOUND")) if method == Method::PATCH => {
                self.entry_not_found(edit)?
            }
            // It was just there, so this person may only look at it.
            (Asked::Gone | Asked::NotAllowed, _) => refuse(Why::NotAllowed),
            _ => return Err(why.into()),
        }))
    }
    /// One of the entries went since the last look, or Confluence doesn't know it yet because it was
    /// just made here. Confluence doesn't say which one, so each gets an edit of its own.
    fn entry_not_found(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(edit) = self.store.edit(edit.id)? else {
            return Ok(Next::Dropped);
        };
        let all: Cells = data(&edit.data)?;
        let mut each = BTreeMap::<String, Vec<Cell>>::new();
        for it in all.cells {
            each.entry(it.entry.clone()).or_default().push(it);
        }
        let Some((entry, cells)) = each.pop_first() else {
            return Ok(Next::Done);
        };
        if !each.is_empty() {
            let others = each.into_values().map(|it| (WikiState::Waiting, it));
            let others = others.collect();
            self.store.split(&edit, &edit.data, &cells, others)?;
            return Ok(Next::Later(Duration::ZERO));
        }
        let kept = self.store.kept(edit.content)?;
        let mut written = kept.iter().flat_map(|it| &it.written);
        let is_just_made = written.any(|it| {
            it.field.is_none() && it.entry == entry && (self.now() - it.at).abs() <= BEHIND
        });
        if edit.tries >= 5 && !is_just_made {
            return Ok(refuse(Why::EntryGone));
        }
        self.store.failed_edit(edit.id, self.now())?;
        Ok(Next::Dropped)
    }
}
