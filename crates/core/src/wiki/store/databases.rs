//! What is in the databases that someone opened, as Confluence gave it.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::{Store, content::is_here, layout::Feature, pack, unpack};
use crate::{store::StoreError, wiki::databases::edits::same};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "databases",
        // `was` is the temporary id of an entry that was made here.
        "CREATE TABLE database_copy (content INTEGER PRIMARY KEY, fields BLOB NOT NULL,
            data BLOB NOT NULL);
        CREATE TABLE made_entry (was TEXT PRIMARY KEY, content INTEGER NOT NULL,
            id TEXT NOT NULL) WITHOUT ROWID;",
    )],
    forget: &[
        "DELETE FROM database_copy WHERE content IN (SELECT value FROM json_each(?1))",
        "DELETE FROM made_entry WHERE content IN (SELECT value FROM json_each(?1))",
    ],
    forget_spaces: &[],
    mine: &[("made_entry", "1")],
};

/// How long Confluence can still give what was there before a change. The documentation only says
/// that it can.
pub(crate) const BEHIND: TimeDelta = TimeDelta::minutes(5);

/// One database.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    /// `None` until Confluence gives them. In a column of their own, because a screen asks for these
    /// at every change, and there can be thousands of entries.
    #[serde(skip)]
    pub fields: Option<Vec<Json>>,
    pub views: Vec<Json>,
    /// `None` when nobody ever opened it in a browser.
    pub entries: Option<Vec<Json>>,
    /// Someone changed it while it was read, so an entry that is gone can still be here.
    pub is_torn: bool,
    pub at: DateTime<Utc>,
    /// What went out from here, for as long as Confluence can still give the old one.
    pub written: Vec<Written>,
}

/// A change that Confluence has.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Written {
    pub at: DateTime<Utc>,
    pub entry: String,
    /// `None` for a new entry. Then `to` is all of it.
    pub field: Option<String>,
    pub was: Vec<Json>,
    pub to: Json,
}

pub(crate) fn id_of(entry: &Json) -> &str {
    entry["id"].as_str().unwrap_or_default()
}

impl Kept {
    /// Puts what went out from here into an answer that is still behind. `is_all` when the answer
    /// has every entry.
    fn settle(&mut self, answer: &mut Vec<Json>, is_all: bool, now: DateTime<Utc>) {
        let ids = answer.iter().enumerate();
        let mut places: HashMap<String, usize> =
            ids.map(|(at, it)| (id_of(it).to_string(), at)).collect();
        self.written.retain(|it| {
            if (now - it.at).abs() > BEHIND {
                return false;
            }
            match (places.get(&it.entry), &it.field) {
                (Some(_), None) => false,
                (None, None) if is_all => {
                    places.insert(it.entry.clone(), answer.len());
                    answer.push(it.to.clone());
                    true
                }
                (None, _) => true,
                (Some(at), Some(field)) => {
                    // Indexing would bring back a field that is gone.
                    let values = answer[*at].get_mut("values");
                    let Some(cell) = values.and_then(|it| it.get_mut(field)) else {
                        return false;
                    };
                    // From here on it isn't behind, and someone may put the old value back.
                    let is_old = !same(cell, &it.to) && it.was.iter().any(|was| same(was, cell));
                    if is_old {
                        *cell = it.to.clone();
                    }
                    is_old
                }
            }
        });
    }

    pub fn put_all(&mut self, mut all: Vec<Json>, is_torn: bool, now: DateTime<Utc>) {
        self.settle(&mut all, true, now);
        (self.entries, self.is_torn, self.at) = (Some(all), is_torn, now);
    }

    /// Puts these in, and takes out those that are gone. Without the others these say nothing about
    /// the database, so then they stay out.
    fn put_some(&mut self, some: Vec<Json>, gone: &[String]) {
        let added = |id: &str| {
            let mut all = self.written.iter();
            all.any(|it| it.field.is_none() && it.entry == id)
        };
        let gone: HashSet<&str> = gone
            .iter()
            .map(|it| &**it)
            .filter(|it| !added(it))
            .collect();
        let Some(all) = &mut self.entries else {
            return;
        };
        all.retain(|it| !gone.contains(id_of(it)));
        for it in some {
            match all.iter_mut().find(|old| id_of(old) == id_of(&it)) {
                Some(old) => *old = it,
                None => all.push(it),
            }
        }
    }

    /// Confluence took this.
    pub fn wrote(&mut self, it: Written) {
        if let Some(all) = &mut self.entries {
            let place = all.iter_mut().find(|old| id_of(old) == it.entry);
            match (place, &it.field) {
                (Some(entry), Some(field)) => entry["values"][field] = it.to.clone(),
                (None, None) => all.push(it.to.clone()),
                _ => {}
            }
        }
        self.written.push(it);
    }
}

/// `None` when it was never asked for. One that can't be read is as good as that: Confluence can
/// give it again.
pub(crate) fn kept(db: &Connection, id: u64) -> Result<Option<Kept>, StoreError> {
    let mut query = db.prepare_cached("SELECT data FROM database_copy WHERE content = ?1")?;
    let data = query.query_row([id as i64], |row| row.get::<_, Vec<u8>>(0));
    let Some(mut it): Option<Kept> = data.optional()?.and_then(|it| unpack(&it).ok()) else {
        return Ok(None);
    };
    it.fields = fields(db, id)?;
    Ok(Some(it))
}

/// Only the fields. `None` when Confluence didn't give them.
pub(crate) fn fields(db: &Connection, id: u64) -> Result<Option<Vec<Json>>, StoreError> {
    let mut query = db.prepare_cached("SELECT fields FROM database_copy WHERE content = ?1")?;
    let data = query.query_row([id as i64], |row| row.get::<_, Vec<u8>>(0));
    Ok(data.optional()?.and_then(|it| unpack(&it).ok()).flatten())
}

/// Stores nothing for a database that isn't in the copy, because this person may have lost it.
pub(crate) fn change_kept(
    change: &Transaction,
    id: u64,
    f: impl FnOnce(&mut Kept),
) -> Result<(), StoreError> {
    if !is_here(change, id)? {
        return Ok(());
    }
    let mut it = kept(change, id)?.unwrap_or_default();
    f(&mut it);
    let sql = "INSERT OR REPLACE INTO database_copy (content, fields, data) VALUES (?1, ?2, ?3)";
    change
        .prepare_cached(sql)?
        .execute(params![id as i64, pack(&it.fields)?, pack(&it)?])?;
    Ok(())
}

/// The id that Confluence gave a new entry. `None` while it is only here.
pub(crate) fn made_entry(db: &Connection, was: &str) -> Result<Option<String>, StoreError> {
    let mut query = db.prepare_cached("SELECT id FROM made_entry WHERE was = ?1")?;
    Ok(query.query_row([was], |row| row.get(0)).optional()?)
}

pub(crate) fn put_made_entry(
    change: &Transaction,
    database: u64,
    was: &str,
    id: &str,
) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO made_entry (was, content, id) VALUES (?1, ?2, ?3)";
    change
        .prepare_cached(sql)?
        .execute(params![was, database as i64, id])?;
    Ok(())
}

impl Store {
    pub(crate) fn kept(&self, id: u64) -> Result<Option<Kept>, StoreError> {
        kept(&self.db, id)
    }

    pub(crate) fn change_kept(
        &mut self,
        id: u64,
        f: impl FnOnce(&mut Kept),
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        change_kept(&change, id, f)?;
        Ok(change.commit()?)
    }

    /// Puts in what Confluence gave: the fields, the entries and its own views. `None` for what it
    /// doesn't give.
    pub fn put_database(
        &mut self,
        id: u64,
        fields: Option<Vec<Json>>,
        entries: Option<Vec<Json>>,
        views: Vec<Json>,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.change_kept(id, |kept| {
            (kept.fields, kept.entries, kept.views) = (fields, entries, views);
            (kept.is_torn, kept.at) = (false, now);
        })
    }

    /// Stores what was asked one by one, and gives all of these as they are now.
    pub(crate) fn take_some(
        &mut self,
        id: u64,
        mut some: Vec<Json>,
        gone: &[String],
        wanted: &[String],
        now: DateTime<Utc>,
    ) -> Result<HashMap<String, Json>, StoreError> {
        let mut found = HashMap::new();
        self.change_kept(id, |kept| {
            kept.settle(&mut some, false, now);
            kept.put_some(some.clone(), gone);
            let wanted: HashSet<&String> = wanted.iter().collect();
            for it in kept.entries.iter().flatten().chain(&some) {
                let id = id_of(it).to_string();
                if wanted.contains(&id) {
                    found.insert(id, it.clone());
                }
            }
        })?;
        Ok(found)
    }

    /// The name of a file by its media id.
    pub(crate) fn file_name(&self, media: &str) -> Result<Option<String>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT name FROM file WHERE media = ?1 LIMIT 1")?;
        Ok(query.query_row([media], |row| row.get(0)).optional()?)
    }
}
