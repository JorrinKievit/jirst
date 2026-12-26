//! What changed on work items and when: the log in the local copy, and what a field was at any
//! moment.

mod fetch;
mod past;
#[cfg(test)]
pub(crate) mod tests;

use std::{collections::HashMap, fmt, panic::resume_unwind, sync::Arc};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use serde_json::json;

use crate::{
    board::{Sprint, StatusChange, refresh::sprint, time_in_column::History},
    details::type_of,
    edits::{
        NOT_IN_JIRA, Person, all_edits, edits_of,
        fields::{ORIGINAL, REMAINING},
    },
    model::{RefKind, Reference},
    notices::on_history,
    store::{Store, StoreError, save_references, set_setting},
};

pub(crate) use fetch::{Histories, HistorySlot};
pub use past::Past;
pub(crate) use past::ids_in;

pub(crate) const STATUS: &str = "status";
pub(crate) const SPENT: &str = "timespent";
const RESOLUTION: &str = "resolution";
const FIX_VERSIONS: &str = "fixVersions";
/// Only in the history of a parent. No work item has a field with this id.
const CHILD: &str = "child";
const DESCRIPTION: &str = "description";

/// The fields with story points, by their type and English name: the one of team-managed spaces, and
/// a plain number in the others.
pub(crate) const STORY_POINTS: [fn(&str, &str) -> bool; 2] = [
    |kind, _| kind == "jsw-story-points",
    |kind, name| kind == "float" && name == "Story Points",
];

/// When the closed sprints of a board came in, per board, in milliseconds. Gone once another one is
/// closed.
pub(crate) const CLOSED_SPRINTS: &str = "sync.closed_sprints.";

/// The fields whose changes the log keeps.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Logged {
    Status,
    Resolution,
    Sprint,
    /// The id of a field with a number.
    Estimate(String),
    OriginalTime,
    TimeLeft,
    TimeSpent,
    FixVersions,
    /// Of a parent: a work item that came or went.
    Child,
    Assignee,
    Priority,
    Flag,
    DueDate,
    WorkType,
    Summary,
    Components,
    Labels,
    Attachment,
    Space,
    /// Without its texts.
    Description,
}

/// One field in one change. `from` and `to` are ids for a status, person, version, component or
/// child, all ids with a comma in between for sprints, a number as text for estimates, and
/// seconds for time. Swapping a version is two of these.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub at: DateTime<Utc>,
    pub by: Option<Arc<Person>>,
    pub field: Logged,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Without the values, so Jira content can't end up in a log.
impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Entry({} {:?} at {})", self.id, self.field, self.at)
    }
}

/// How many work items have the history that every report needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryState {
    pub known: usize,
    pub all: usize,
}

/// What Jira gave for a work item: its id, when it was updated in the version that this belongs to,
/// and its entries.
pub type Fetched = (u64, DateTime<Utc>, Vec<Entry>);

/// The ids that fields have on this site.
pub(crate) struct Fields {
    sprint: Option<String>,
    flag: Option<String>,
    points: Vec<String>,
}

impl Fields {
    pub fn load(store: &Store) -> Result<Fields, StoreError> {
        let all = store.references_in_order(RefKind::Field)?;
        let find = |is: &dyn Fn(&str, &str) -> bool| {
            let found = all.iter().find(|field| {
                let name = field.json["untranslatedName"].as_str();
                is(type_of(&field.json["schema"]), name.unwrap_or(&field.name))
            });
            found.map(|field| field.id.clone())
        };
        // As in `Names::flag_field`: many fields have the type of a flag, so its name tells.
        let points = STORY_POINTS.map(|is_it| find(&is_it));
        Ok(Fields {
            sprint: find(&|kind, _| kind == "gh-sprint"),
            flag: find(&|kind, name| kind == "multicheckboxes" && name == "Flagged"),
            points: points.into_iter().flatten().collect(),
        })
    }

    /// What every report needs. Jira takes at most ten per request.
    pub fn first(&self) -> Vec<String> {
        let all = [STATUS, RESOLUTION, ORIGINAL, REMAINING, SPENT];
        let all = all.into_iter().chain([FIX_VERSIONS, CHILD]);
        let own = self.sprint.iter().chain(&self.points).cloned();
        all.map(String::from).chain(own).collect()
    }

    /// What else someone wants to know about their own work.
    pub fn second(&self) -> Vec<String> {
        let all = [
            "assignee",
            "priority",
            "duedate",
            "issuetype",
            "summary",
            "components",
            "labels",
            "attachment",
            "project",
        ];
        let all = all.map(String::from).into_iter();
        all.chain(self.flag.clone()).collect()
    }

    /// Only of work whose description changed. The history has both texts whole, so for every work
    /// item it is as much as all fields of [`Fields::second`] together, and one more is too many for
    /// that request.
    pub fn texts() -> Vec<String> {
        vec![DESCRIPTION.into()]
    }

    pub fn logged(&self, field: &str) -> Logged {
        match field {
            STATUS => Logged::Status,
            RESOLUTION => Logged::Resolution,
            ORIGINAL => Logged::OriginalTime,
            REMAINING => Logged::TimeLeft,
            SPENT => Logged::TimeSpent,
            FIX_VERSIONS => Logged::FixVersions,
            CHILD => Logged::Child,
            "assignee" => Logged::Assignee,
            "priority" => Logged::Priority,
            "duedate" => Logged::DueDate,
            "issuetype" => Logged::WorkType,
            "summary" => Logged::Summary,
            "components" => Logged::Components,
            "labels" => Logged::Labels,
            "attachment" => Logged::Attachment,
            "project" => Logged::Space,
            DESCRIPTION => Logged::Description,
            _ if self.sprint.as_deref() == Some(field) => Logged::Sprint,
            _ if self.flag.as_deref() == Some(field) => Logged::Flag,
            _ => Logged::Estimate(field.into()),
        }
    }

    /// `None` for a field that this site doesn't have.
    pub fn id<'a>(&'a self, field: &'a Logged) -> Option<&'a str> {
        Some(match field {
            Logged::Status => STATUS,
            Logged::Resolution => RESOLUTION,
            Logged::Sprint => self.sprint.as_deref()?,
            Logged::Estimate(id) => id,
            Logged::OriginalTime => ORIGINAL,
            Logged::TimeLeft => REMAINING,
            Logged::TimeSpent => SPENT,
            Logged::FixVersions => FIX_VERSIONS,
            Logged::Child => CHILD,
            Logged::Assignee => "assignee",
            Logged::Priority => "priority",
            Logged::Flag => self.flag.as_deref()?,
            Logged::DueDate => "duedate",
            Logged::WorkType => "issuetype",
            Logged::Summary => "summary",
            Logged::Components => "components",
            Logged::Labels => "labels",
            Logged::Attachment => "attachment",
            Logged::Space => "project",
            Logged::Description => DESCRIPTION,
        })
    }
}

/// An entry as it is stored: its id, time and the number of a person, and what it went from and to.
type Stored = (u64, i64, Option<i64>, Option<String>, Option<String>);

/// Which version of a work item its history belongs to.
struct State {
    /// When the work item was updated in the version that is here.
    updated: DateTime<Utc>,
    /// The same for its history. `None` without one, and -1 when it is old for another reason.
    log: Option<i64>,
    /// The ids of the fields that were asked for, as JSON.
    fields: String,
}

/// Which histories to fetch next.
#[derive(Default)]
pub(crate) struct Wanted<'a> {
    /// The ids of the fields it has to have.
    pub fields: &'a [String],
    /// These go before the ones that changed last.
    pub first: &'a [u64],
    /// Not these.
    pub without: &'a [u64],
    pub max: usize,
}

/// The first comparison is there because nearly all have the same fields.
const IS_MISSING: &str = "(log_state.item IS NULL OR log_state.updated < work_item.updated
    OR (log_state.fields <> ?1 AND EXISTS (SELECT 1 FROM json_each(?1)
        WHERE instr(log_state.fields, json_quote(value)) = 0)))";

impl Store {
    /// What changed on each of these work items, the oldest first. Empty for one whose history
    /// isn't here.
    pub fn history_of(&self, items: &[u64]) -> Result<Vec<(u64, Vec<Entry>)>, StoreError> {
        entries_of(&self.db, &Fields::load(self)?, items)
    }

    /// Replaces the entries of these fields. `fetched` are the field ids that were asked for.
    /// Skips work items that aren't here any more.
    pub fn save_log(&mut self, all: &[Fetched], fetched: &[String]) -> Result<(), StoreError> {
        let fields = Fields::load(self)?;
        let change = self.change()?;
        let asked = json!(fetched).to_string();
        let mut people: HashMap<&str, i64> = HashMap::new();
        for (item, updated, entries) in all {
            let (item, updated) = (*item as i64, updated.timestamp_millis());
            let sql = "SELECT 1 FROM work_item WHERE id = ?1";
            if !change.prepare_cached(sql)?.exists([item])? {
                continue;
            }
            let sql = "DELETE FROM log WHERE item = ?1
                       AND field IN (SELECT value FROM json_each(?2))";
            change.prepare_cached(sql)?.execute(params![item, asked])?;
            let mut lists: HashMap<&str, Vec<Stored>> = HashMap::new();
            for entry in entries {
                let Some(field) = fields.id(&entry.field) else {
                    continue;
                };
                let by = match &entry.by {
                    None => None,
                    Some(by) => Some(match people.get(&*by.id) {
                        Some(number) => *number,
                        None => {
                            let sql = "INSERT INTO person (id, name) VALUES (?1, ?2)
                                ON CONFLICT (id) DO UPDATE SET name = ?2 RETURNING number";
                            let mut query = change.prepare_cached(sql)?;
                            let number = query.query_row([&by.id, &by.name], |row| row.get(0))?;
                            people.insert(&by.id, number);
                            number
                        }
                    }),
                };
                let at = entry.at.timestamp_millis();
                let (from, to) = (entry.from.clone(), entry.to.clone());
                let list = lists.entry(field).or_default();
                list.push((entry.id, at, by, from, to));
            }
            for (field, list) in lists {
                let list = serde_json::to_string(&list).map_err(|_| StoreError::Damaged)?;
                let sql = "INSERT OR REPLACE INTO log (item, field, list) VALUES (?1, ?2, ?3)";
                let mut query = change.prepare_cached(sql)?;
                query.execute(params![item, field, list])?;
            }
            // The fields of an older version have to be asked again.
            let sql = "INSERT INTO log_state (item, updated, fields) VALUES (?1, ?2, ?3)
                ON CONFLICT (item) DO UPDATE SET updated = ?2, fields = iif(updated = ?2,
                    (SELECT json_group_array(value) FROM (SELECT value FROM json_each(fields)
                        UNION SELECT value FROM json_each(?3))), ?3)";
            let values = params![item, updated, asked];
            change.prepare_cached(sql)?.execute(values)?;
            if fetched.iter().any(|field| field == STATUS) {
                // One that never moved has the status it was made with.
                let sql = "UPDATE log_state SET status = ifnull(?2,
                        (SELECT json_extract(fields, '$.status.id') FROM work_item WHERE id = ?1))
                    WHERE item = ?1";
                let moves = entries.iter().filter(|it| it.field == Logged::Status);
                let last = moves.max_by_key(|it| (it.at, it.id));
                let values = params![item, last.and_then(|it| it.to.as_ref())];
                change.prepare_cached(sql)?.execute(values)?;
            }
        }
        on_history(&change, &fields, all.iter().map(|(item, ..)| *item))?;
        Ok(change.commit()?)
    }

    /// None yet, older than the work item, marked as old, or without one of these fields. The
    /// last changed first.
    pub fn history_missing(&self, fields: &[String], max: usize) -> Result<Vec<u64>, StoreError> {
        let wanted = Wanted {
            fields,
            max,
            ..Wanted::default()
        };
        let all = self.history_wanted(&wanted)?;
        Ok(all.into_iter().map(|(id, _)| id).collect())
    }

    /// The same, with when each was updated in the version that is here.
    pub(crate) fn history_wanted(
        &self,
        wanted: &Wanted,
    ) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
        let sql = format!(
            "SELECT id, work_item.updated FROM work_item LEFT JOIN log_state ON item = id
             WHERE id < {NOT_IN_JIRA} AND {IS_MISSING}
                 AND id NOT IN (SELECT value FROM json_each(?2))
             ORDER BY id IN (SELECT value FROM json_each(?3)) DESC, work_item.updated DESC, id
             LIMIT ?4"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let ids = |ids: &[u64]| json!(ids).to_string();
        let values = params![
            json!(wanted.fields).to_string(),
            ids(wanted.without),
            ids(wanted.first),
            wanted.max as i64
        ];
        let rows = query.query_map(values, |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.map(|row| dated(row?)).collect()
    }

    /// Those of these work items whose history isn't complete here: what reports need, and what
    /// else someone wants to know.
    pub fn without_history(&self, items: &[u64]) -> Result<Vec<u64>, StoreError> {
        let fields = Fields::load(self)?;
        let all: Vec<String> = fields.first().into_iter().chain(fields.second()).collect();
        let sql = format!(
            "SELECT id FROM work_item LEFT JOIN log_state ON item = id
             WHERE id < {NOT_IN_JIRA} AND {IS_MISSING}
                 AND id IN (SELECT value FROM json_each(?2)) ORDER BY id"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let values = params![json!(all).to_string(), json!(items).to_string()];
        let rows = query.query_map(values, |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How far the first set of history is.
    pub fn history_state(&self) -> Result<HistoryState, StoreError> {
        let fields = Fields::load(self)?.first();
        let sql = format!(
            "SELECT count(*), ifnull(sum({IS_MISSING}), 0) FROM work_item
             LEFT JOIN log_state ON item = id WHERE id < {NOT_IN_JIRA}"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let counts = query.query_row([json!(fields).to_string()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        });
        let (all, missing) = counts?;
        Ok(HistoryState {
            known: (all - missing) as usize,
            all: all as usize,
        })
    }

    /// The work items whose second set of history isn't fetched yet, with when each was updated.
    pub(crate) fn more_history_wanted(
        &self,
        max: usize,
        without: &[u64],
    ) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
        let sql = "SELECT id, updated FROM log_wanted JOIN work_item ON id = item
                   WHERE id NOT IN (SELECT value FROM json_each(?1))
                   ORDER BY updated DESC LIMIT ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let values = params![json!(without).to_string(), max as i64];
        let rows = query.query_map(values, |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.map(|row| dated(row?)).collect()
    }

    /// The work items whose description changed, and nobody knows yet by whom. With when each was
    /// updated.
    pub(crate) fn texts_wanted(
        &self,
        max: usize,
        without: &[u64],
    ) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
        let sql = format!(
            "SELECT id, work_item.updated FROM notice_state JOIN work_item ON id = notice_state.item
             LEFT JOIN log_state ON log_state.item = id
             WHERE has_new_text AND {IS_MISSING}
                 AND id NOT IN (SELECT value FROM json_each(?2))
             ORDER BY work_item.updated DESC LIMIT ?3"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let values = params![
            json!(Fields::texts()).to_string(),
            json!(without).to_string(),
            max as i64
        ];
        let rows = query.query_map(values, |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.map(|row| dated(row?)).collect()
    }

    /// Jira doesn't give who changed the description of these work items.
    pub(crate) fn without_texts(&mut self, items: &[u64]) -> Result<(), StoreError> {
        let fields = Fields::load(self)?;
        let change = self.change()?;
        let sql = "UPDATE notice_state SET has_new_text = 0
                   WHERE item IN (SELECT value FROM json_each(?1))";
        change.execute(sql, [json!(items).to_string()])?;
        on_history(&change, &fields, items.iter().copied())?;
        change.commit()?;
        Ok(())
    }

    /// Has sync fetch the second set of history of these work items too.
    pub(crate) fn want_more_history(&mut self, items: &[u64]) -> Result<(), StoreError> {
        let sql = "INSERT OR IGNORE INTO log_wanted (item) SELECT value FROM json_each(?1)";
        self.db.execute(sql, [json!(items).to_string()])?;
        Ok(())
    }

    pub(crate) fn more_history_came(&mut self, items: &[u64]) -> Result<(), StoreError> {
        let sql = "DELETE FROM log_wanted WHERE item IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [json!(items).to_string()])?;
        Ok(())
    }

    /// When these work items were updated, for those that are here.
    pub(crate) fn updated(&self, items: &[u64]) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
        let sql = "SELECT id, updated FROM work_item
                   WHERE id IN (SELECT value FROM json_each(?1))";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([json!(items).to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        rows.map(|row| dated(row?)).collect()
    }

    /// The fields that boards count their estimates in.
    pub(crate) fn estimate_fields(&self) -> Result<Vec<String>, StoreError> {
        let sql = "SELECT DISTINCT json_extract(settings, '$.estimate') AS field FROM board
                   WHERE json_valid(settings) AND field IS NOT NULL ORDER BY field";
        let mut query = self.db.prepare_cached(sql)?;
        let fields = query.query_map([], |row| row.get(0))?;
        Ok(fields.collect::<Result<_, _>>()?)
    }

    /// The closed sprints that a board lists, the oldest first.
    pub fn closed_sprints(&self, board: &str) -> Result<Vec<Sprint>, StoreError> {
        let sql = "SELECT id, name, json FROM board_sprint
                   JOIN reference ON kind = 'sprint' AND id = sprint WHERE board = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([board], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
        })?;
        let mut all = Vec::new();
        for row in rows {
            let (id, name, json) = row?;
            let json: serde_json::Value =
                serde_json::from_str(&json).map_err(|_| StoreError::Damaged)?;
            // Someone can have opened it again.
            if json["state"] == "closed" {
                all.extend(sprint(&Reference {
                    kind: RefKind::Sprint,
                    id,
                    name,
                    json,
                }));
            }
        }
        all.sort_by_key(|sprint| (sprint.completed.or(sprint.end), sprint.id));
        Ok(all)
    }

    /// Replaces the closed sprints of a board. Tells whether any sprint is new or changed.
    pub fn save_closed_sprints(
        &mut self,
        board: &str,
        all: &[Reference],
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let mut changed = save_references(&change, all)?;
        changed |=
            change.execute("DELETE FROM board_sprint WHERE board = ?1", [board])? != all.len();
        for sprint in all {
            let sql = "INSERT OR IGNORE INTO board_sprint (board, sprint) VALUES (?1, ?2)";
            change.prepare_cached(sql)?.execute([board, &sprint.id])?;
        }
        let now = Utc::now().timestamp_millis().to_string();
        set_setting(&change, &format!("{CLOSED_SPRINTS}{board}"), &now)?;
        change.commit()?;
        Ok(changed)
    }

    /// The status changes of every work item whose history is here, with the moves that wait.
    pub(crate) fn all_status_histories(&self) -> Result<HashMap<u64, History>, StoreError> {
        // Both from the same moment, as in `work_item`.
        let now = self.db.unchecked_transaction()?;
        let sql = "SELECT item, status FROM log_state WHERE status IS NOT NULL
                       OR instr(fields, '\"status\"')";
        let mut query = now.prepare_cached(sql)?;
        let rows = query.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))?;
        let mut all = HashMap::new();
        for row in rows {
            let (id, status) = row?;
            let changes = Vec::new();
            all.insert(id as u64, History { changes, status });
        }
        let sql = "SELECT item, list FROM log WHERE field = 'status'";
        let mut query = now.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(history) = all.get_mut(&(row.get::<_, i64>(0)? as u64)) {
                history.changes = status_changes(row, 1)?;
            }
        }
        for edit in all_edits(&now)? {
            if let Some(history) = all.get_mut(&edit.item) {
                history.add_move(&edit);
            }
        }
        Ok(all)
    }

    /// The same for one work item. `None` when they aren't here.
    pub(crate) fn status_history(&self, id: u64) -> Result<Option<History>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        let sql = "SELECT status FROM log_state WHERE item = ?1
                       AND (status IS NOT NULL OR instr(fields, '\"status\"'))";
        let status = now
            .prepare_cached(sql)?
            .query_row([id as i64], |row| row.get(0))
            .optional()?;
        let Some(status) = status else {
            return Ok(None);
        };
        let sql = "SELECT list FROM log WHERE item = ?1 AND field = 'status'";
        let mut query = now.prepare_cached(sql)?;
        let mut rows = query.query([id as i64])?;
        let changes = match rows.next()? {
            Some(row) => status_changes(row, 0)?,
            None => Vec::new(),
        };
        let mut history = History { changes, status };
        for edit in edits_of(&now, id)? {
            history.add_move(&edit);
        }
        Ok(Some(history))
    }

    /// Of these work items, also new ones. It can give more than those.
    fn log_states(&self, items: &[u64]) -> Result<HashMap<u64, State>, StoreError> {
        // Few are looked up one by one. For many, an index has it all together.
        let few = (items.len() < 1000).then(|| json!(items).to_string());
        let sql = match few {
            Some(_) => {
                "SELECT id, work_item.updated, log_state.updated, log_state.fields
                 FROM work_item LEFT JOIN log_state ON item = id
                 WHERE id IN (SELECT value FROM json_each(?1))"
            }
            None => {
                "SELECT id, work_item.updated, log_state.updated, log_state.fields
                 FROM work_item LEFT JOIN log_state ON item = id"
            }
        };
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query(params_from_iter(few))?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            let (id, updated) = dated((row.get(0)?, row.get(1)?))?;
            let state = State {
                updated,
                log: row.get(2)?,
                fields: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            };
            all.insert(id, state);
        }
        Ok(all)
    }
}

/// What [`Store::history_of`] gives.
pub(crate) fn entries_of(
    db: &Connection,
    fields: &Fields,
    items: &[u64],
) -> Result<Vec<(u64, Vec<Entry>)>, StoreError> {
    let mut query = db.prepare_cached("SELECT number, id, name FROM person")?;
    let people = query.query_map([], |row| {
        let person = Person {
            id: row.get(1)?,
            name: row.get(2)?,
            email: None,
        };
        Ok((row.get(0)?, Arc::new(person)))
    })?;
    let people: HashMap<i64, Arc<Person>> = people.collect::<Result<_, _>>()?;
    let sql = "SELECT item, field, list FROM log
               WHERE item IN (SELECT value FROM json_each(?1)) ORDER BY item, field";
    let mut query = db.prepare_cached(sql)?;
    let rows = query.query_map([json!(items).to_string()], |row| {
        Ok((row.get::<_, i64>(0)? as u64, row.get(1)?, row.get(2)?))
    })?;
    let rows: Vec<(u64, String, String)> = rows.collect::<Result<_, _>>()?;
    let lists: Vec<&[_]> = rows.chunk_by(|a, b| a.0 == b.0).collect();
    let read = |own: &[(u64, String, String)]| {
        let mut entries = Vec::new();
        for (_, field, list) in own {
            read_entries(list, &fields.logged(field), &people, &mut entries)?;
        }
        // Two in the same millisecond stay in the order of their ids, and one change with a
        // field twice in the order of Jira.
        entries.sort_by_key(|entry| (entry.at, entry.id));
        Ok((own[0].0, entries))
    };
    let mut all: HashMap<_, _> = side_by_side(lists, read)?.into_iter().collect();
    let all = items.iter().map(|item| {
        let entries = all.remove(item).unwrap_or_default();
        (*item, entries)
    });
    Ok(all.collect())
}

/// Does this for every one on four threads, and keeps the order. A big board has 100,000 entries,
/// and one thread takes twice as long as someone should wait.
pub(crate) fn side_by_side<T: Send, U: Send>(
    all: Vec<T>,
    each: impl Fn(T) -> Result<U, StoreError> + Sync,
) -> Result<Vec<U>, StoreError> {
    let part = all.len().div_ceil(4).max(500);
    let mut all = all.into_iter();
    let parts = std::iter::from_fn(|| {
        let part: Vec<T> = all.by_ref().take(part).collect();
        (!part.is_empty()).then_some(part)
    });
    let parts = std::thread::scope(|scope| {
        let parts = parts.map(|part| {
            let each = &each;
            scope.spawn(move || part.into_iter().map(each).collect::<Result<Vec<_>, _>>())
        });
        let parts: Vec<_> = parts.collect();
        let parts = parts.into_iter();
        let parts = parts.map(|part| part.join().unwrap_or_else(|it| resume_unwind(it)));
        parts.collect::<Result<Vec<_>, _>>()
    })?;
    Ok(parts.into_iter().flatten().collect())
}

fn stored(list: &str) -> Result<Vec<Stored>, StoreError> {
    serde_json::from_str(list).map_err(|_| StoreError::Damaged)
}

fn read_entries(
    list: &str,
    field: &Logged,
    people: &HashMap<i64, Arc<Person>>,
    entries: &mut Vec<Entry>,
) -> Result<(), StoreError> {
    for (id, at, by, from, to) in stored(list)? {
        entries.push(Entry {
            id,
            at: DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?,
            by: by.and_then(|by| people.get(&by).cloned()),
            field: field.clone(),
            from,
            to,
        });
    }
    Ok(())
}

/// From the list in this column, the oldest first.
fn status_changes(row: &rusqlite::Row, column: usize) -> Result<Vec<StatusChange>, StoreError> {
    let list = row.get_ref(column)?;
    let mut list = stored(list.as_str().map_err(|_| StoreError::Damaged)?)?;
    list.sort_by_key(|(id, at, ..)| (*at, *id));
    let mut changes = Vec::with_capacity(list.len());
    for (_, at, _, from, to) in list {
        let at = DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?;
        let both = Option::zip(from, to);
        changes.extend(both.map(|(from, to)| StatusChange { at, from, to }));
    }
    Ok(changes)
}

fn dated((id, updated): (i64, i64)) -> Result<(u64, DateTime<Utc>), StoreError> {
    let updated = DateTime::from_timestamp_millis(updated).ok_or(StoreError::Damaged)?;
    Ok((id as u64, updated))
}

/// Marks the history of these work items as old, although Jira doesn't mark them as changed. What
/// is known stays until the new one is here.
pub(crate) fn mark_old(change: &Transaction, items: &[u64]) -> Result<(), StoreError> {
    for item in items {
        let sql = "UPDATE log_state SET updated = -1 WHERE item = ?1";
        change.prepare_cached(sql)?.execute([*item as i64])?;
    }
    Ok(())
}
