//! What needs this person today: comments that wait for an answer, work that is due, and what they
//! worked on.

#[cfg(test)]
mod tests;

use std::{cmp::Reverse, collections::HashMap, fmt};

use chrono::{DateTime, Days, NaiveDate, TimeDelta, Utc};
use rusqlite::{OptionalExtension, Transaction, params};

use crate::{
    agents::{Session, State},
    edits::Person,
    facts::{Fact, Facts, Index, time},
    jql::{Names, quote},
    model::WorkItem,
    notices::{comments, mentions, start_of},
    store::{MY_ID, Store, StoreError, read_setting},
};

/// How long ago something can be and still be on the page.
pub const LATELY: TimeDelta = TimeDelta::days(30);
/// How far ahead [`due_soon`] looks.
const DAYS_AHEAD: Days = Days::new(7);

/// A comment by someone else that this person hasn't answered. It mentions them, or it is on work
/// that is assigned to them.
#[derive(Clone, PartialEq)]
pub struct Talk {
    pub item: u64,
    /// Its id.
    pub comment: String,
    pub at: DateTime<Utc>,
    /// `None` when Jira doesn't say who it was.
    pub by: Option<Person>,
    pub mentions_me: bool,
    /// The start of it.
    pub words: String,
}

/// Without names and words, so Jira content can't end up in a log.
impl fmt::Debug for Talk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Talk({} on {})", self.comment, self.item)
    }
}

/// Every [`Talk`] of after `since`, the newest first. The local copy belongs to one account, so it
/// knows who "me" is.
pub fn unanswered(store: &Store, since: DateTime<Utc>) -> Result<Vec<Talk>, StoreError> {
    let sql = "SELECT item, comment, at, person, mentions, words FROM talk WHERE at > ?1
               ORDER BY at DESC, item, comment";
    let mut query = store.db.prepare_cached(sql)?;
    let rows = query.query_map([since.timestamp_millis()], |row| {
        let by: Option<String> = row.get(3)?;
        let talk = Talk {
            item: row.get::<_, i64>(0)? as u64,
            comment: row.get(1)?,
            at: DateTime::UNIX_EPOCH,
            by: by.and_then(|by| serde_json::from_str(&by).ok()),
            mentions_me: row.get(4)?,
            words: row.get(5)?,
        };
        Ok((talk, row.get(2)?))
    })?;
    rows.map(|row| {
        let (talk, at) = row?;
        let at = DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?;
        Ok(Talk { at, ..talk })
    })
    .collect()
}

fn is_mine(item: &Facts, me: &str) -> bool {
    item.has("assignee", me)
}

fn is_open(item: &Facts, names: &Names) -> bool {
    let status = item.first("status");
    status.is_none_or(|status| !names.is_done(&status.id))
}

/// Open work of this person that is overdue or due in the next 7 days, the first due first. `today`
/// is in the time zone of the account.
pub fn due_soon(index: &Index, names: &Names, me: &str, today: NaiveDate) -> Vec<u64> {
    let last = today + DAYS_AHEAD;
    let due = index.iter().filter_map(|item| match item.get("duedate") {
        Some(Fact::Date(date)) if *date <= last => Some((*date, item)),
        _ => None,
    });
    let due = due.filter(|(_, item)| is_mine(item, me) && is_open(item, names));
    let mut due: Vec<_> = due.map(|(date, item)| (date, item.id)).collect();
    due.sort_unstable();
    due.into_iter().map(|(_, id)| id).collect()
}

/// The open work of this person, in progress and to do. The last changed first.
pub fn assigned(index: &Index, names: &Names, me: &str) -> [Vec<u64>; 2] {
    let mine = index.iter().filter(|item| is_mine(item, me));
    let mut mine: Vec<_> = mine.filter(|item| is_open(item, names)).collect();
    mine.sort_by_key(|item| (Reverse(updated(item)), item.id));
    let is_started = |item: &&Facts| {
        let status = item.first("status");
        status.and_then(|it| names.status_category(&it.id)) == Some("indeterminate")
    };
    let (started, to_do): (Vec<_>, Vec<_>) = mine.into_iter().partition(is_started);
    [started, to_do].map(|all| all.into_iter().map(|item| item.id).collect())
}

/// How long ago an agent can have started.
const AGENTS_FOR: TimeDelta = TimeDelta::days(28);

/// What agents did for this person, with the work item: first what needs them, then what goes on,
/// and then the rest. The last change first.
pub fn my_agents(
    index: &Index,
    names: &Names,
    me: &str,
    now: DateTime<Utc>,
) -> Vec<(u64, Session)> {
    let Some(field) = names.sessions_field() else {
        return Vec::new();
    };
    let all = index.iter().filter_map(|item| match item.get(field)? {
        Fact::Agents(all) => Some(all.iter().map(|it| (item.id, it))),
        _ => None,
    });
    let is_mine = |it: &Session| it.by.as_deref() == Some(me) && now - it.started < AGENTS_FOR;
    let mut mine: Vec<_> = all.flatten().filter(|(_, it)| is_mine(it)).collect();
    mine.sort_by_key(|(id, it)| {
        let place = match it.state {
            State::NeedsInput => 0,
            State::Working => 1,
            State::Finished | State::Failed => 2,
        };
        (place, Reverse(it.changed), *id)
    });
    mine.into_iter().map(|(id, it)| (id, it.clone())).collect()
}

fn updated(item: &Facts) -> Option<DateTime<Utc>> {
    match item.get("updated")? {
        Fact::Time(at) => Some(*at),
        _ => None,
    }
}

/// The query with which Jira gives what this person changed in the last 30 days, also outside
/// Jirst. It only takes the id of the account, because JQL has no function inside a function.
pub fn changed_by(me: &str) -> String {
    let me = quote(me);
    format!("issuekey in updatedBy({me}, \"-30d\") ORDER BY updated DESC")
}

/// What this person made, commented on, logged time on or changed, and when they last did, the
/// last first. `in_jira` is what [`changed_by`] found, which can be some days ago. Its days began at
/// `jira_since`.
pub fn worked_on(
    store: &Store,
    index: &Index,
    me: &str,
    in_jira: &[u64],
    (jira_since, since): (DateTime<Utc>, DateTime<Utc>),
) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
    let mut query = store.db.prepare_cached("SELECT item, at FROM worked")?;
    let rows = query.query_map([], |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?)))?;
    let mut all: HashMap<u64, DateTime<Utc>> = HashMap::new();
    for row in rows {
        let (item, at) = row?;
        let at = DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?;
        all.insert(item, at);
    }
    for (item, entries) in store.history_of(in_jira)? {
        let mine = entries.iter().filter(|entry| {
            let by = entry.by.as_ref();
            by.is_some_and(|by| by.id == me)
        });
        // Jira doesn't say when it was, only that it was in these days. Without a moment in them
        // of our own, this is the latest it can be. The page has sync fetch what is missing.
        let known = mine.map(|entry| entry.at).max();
        let known = known.max(all.get(&item).copied());
        let at = known.filter(|at| *at > jira_since);
        if let Some(at) = at.or_else(|| updated(index.item(item)?)) {
            all.insert(item, at);
        }
    }
    let found = all.into_iter();
    let found = found.filter(|(id, at)| *at > since && index.item(*id).is_some());
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|(id, at)| (Reverse(*at), *id));
    Ok(found)
}

/// Remembers when this person last did something with a work item.
pub(crate) fn save_worked(
    change: &Transaction,
    item: u64,
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    let sql = "INSERT INTO worked (item, at) VALUES (?1, ?2)
               ON CONFLICT (item) DO UPDATE SET at = max(at, ?2)";
    let values = params![item as i64, at.timestamp_millis()];
    change.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

/// Stores what the texts of a work item with its pending edits say about this person.
pub(crate) fn save_talk(change: &Transaction, item: &WorkItem) -> Result<(), StoreError> {
    let id = item.id as i64;
    for sql in [
        "DELETE FROM talk WHERE item = ?1",
        "DELETE FROM talk_left WHERE item = ?1",
    ] {
        change.prepare_cached(sql)?.execute([id])?;
    }
    let Some(me) = read_setting(change, MY_ID)? else {
        // Sync looks at it once it is known whose copy this is.
        let sql = "INSERT INTO talk_left (item) VALUES (?1)";
        change.prepare_cached(sql)?.execute([id])?;
        return Ok(());
    };
    let moment = |of: &serde_json::Value, field: &str| of[field].as_str().and_then(time);
    let is_me = |of: &serde_json::Value, field: &str| of[field]["accountId"] == *me;
    let fields = &item.fields;
    let answered = comments(item).filter(|it| is_me(it, "author"));
    let answered = answered.filter_map(|it| moment(it, "created")).max();

    let is_mine = is_me(fields, "assignee");
    let sql = "INSERT OR REPLACE INTO talk (item, comment, at, person, mentions, words)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    for comment in comments(item).filter(|it| !is_me(it, "author")) {
        let (Some(comment_id), Some(at)) = (comment["id"].as_str(), moment(comment, "created"))
        else {
            continue;
        };
        let mentions_me = mentions(&comment["body"], &me);
        // Someone can add a mention to an old comment. Jira only says that the comment changed, so
        // the notice of it says when. Without notices about mentions it counts as an old one.
        let added = "SELECT max(at, ?2) FROM notice WHERE id = 'mention:' || ?1";
        let mut query = change.prepare_cached(added)?;
        let values = params![comment_id, at.timestamp_millis()];
        let added: Option<i64> = query.query_row(values, |row| row.get(0)).optional()?;
        let added = added.and_then(DateTime::from_timestamp_millis);
        let at = added.filter(|_| mentions_me).unwrap_or(at);
        if !(mentions_me || is_mine) || Some(at) <= answered {
            continue;
        }
        let by = Person::of(&comment["author"]).and_then(|by| serde_json::to_string(&by).ok());
        let words = start_of(&comment["body"]);
        let at = at.timestamp_millis();
        let values = params![id, comment_id, at, by, mentions_me, words];
        change.prepare_cached(sql)?.execute(values)?;
    }

    let made = moment(fields, "created").filter(|_| is_me(fields, "creator"));
    let changed = comments(item).filter(|it| is_me(it, "updateAuthor"));
    let changed = changed.filter_map(|it| moment(it, "updated"));
    let logged = fields["worklog"]["worklogs"]
        .as_array()
        .into_iter()
        .flatten();
    let logged = logged.filter(|it| is_me(it, "author"));
    let logged = logged.filter_map(|it| moment(it, "created"));
    match made
        .into_iter()
        .chain(answered)
        .chain(changed)
        .chain(logged)
        .max()
    {
        Some(at) => save_worked(change, item.id, at),
        None => Ok(()),
    }
}
