//! The names of people. Everything else has their account ids.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};

use super::{Store, layout::Feature};
use crate::{
    store::StoreError,
    wiki::{Content, calls::people::Account},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[
        (
            "people",
            "CREATE TABLE person (id TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;",
        ),
        // `NULL` until Confluence said it.
        (
            "people_apps",
            "ALTER TABLE person ADD COLUMN is_app INTEGER;",
        ),
    ],
    forget: &[],
    forget_spaces: &[],
    mine: &[],
};

pub(super) fn person(db: &Connection, id: &str) -> Result<Option<String>, StoreError> {
    let sql = "SELECT name FROM person WHERE id = ?1";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([id], |row| row.get(0)).optional()?)
}

impl Store {
    /// The name that goes with an account id. `None` when Jirst never saw it.
    pub fn person(&self, id: &str) -> Result<Option<String>, StoreError> {
        person(&self.db, id)
    }

    /// What to call these accounts, by id. One that Confluence left out has the name from the copy.
    pub fn names_of(&self, accounts: &[Account]) -> Result<Vec<(String, String)>, StoreError> {
        let name = |it: &Account| {
            let known = match it.is_missing {
                true => self.person(&it.id)?,
                false => None,
            };
            Ok((it.id.clone(), known.unwrap_or_else(|| it.name.clone())))
        };
        accounts.iter().map(name).collect()
    }

    /// Everyone that Jirst saw, as account ids with their names.
    pub fn people(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT id, name FROM person")?;
        let all = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// The accounts that are an app.
    pub fn apps(&self) -> Result<HashSet<String>, StoreError> {
        self.ids_of_people("SELECT id FROM person WHERE is_app = 1")
    }

    /// Those of whom Jirst doesn't know yet whether they are an app.
    pub fn half_known_people(&self) -> Result<HashSet<String>, StoreError> {
        self.ids_of_people("SELECT id FROM person WHERE is_app IS NULL")
    }

    fn ids_of_people(&self, sql: &str) -> Result<HashSet<String>, StoreError> {
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([], |row| row.get(0))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    /// What someone made, the newest first.
    pub fn made_by(&self, person: &str, most: usize) -> Result<Vec<Content>, StoreError> {
        let sql = "SELECT id FROM content
                   WHERE status = 'current' AND json_extract(data, '$.made_by') = ?1
                   ORDER BY made DESC, id DESC LIMIT ?2";
        self.of_person(sql, person, most)
    }

    /// What someone changed after it was made, and nobody else since. The last change first.
    pub fn changed_last_by(&self, person: &str, most: usize) -> Result<Vec<Content>, StoreError> {
        let sql = "SELECT id FROM content
                   WHERE status = 'current' AND json_extract(data, '$.changed_by') = ?1
                       AND version > 1
                   ORDER BY version_at DESC, id DESC LIMIT ?2";
        self.of_person(sql, person, most)
    }

    fn of_person(&self, sql: &str, id: &str, most: usize) -> Result<Vec<Content>, StoreError> {
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map((id, most as i64), |row| row.get::<_, i64>(0))?;
        let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut all = Vec::new();
        for id in ids {
            all.extend(self.content(id as u64)?);
        }
        Ok(all)
    }

    /// Account ids with their names.
    pub fn put_people(&mut self, people: &[(String, String)]) -> Result<(), StoreError> {
        let change = self.change()?;
        for (id, name) in people {
            let sql = "INSERT INTO person (id, name) VALUES (?1, ?2)
                       ON CONFLICT (id) DO UPDATE SET name = ?2 WHERE name <> ?2";
            change.prepare_cached(sql)?.execute([id, name])?;
        }
        Ok(change.commit()?)
    }

    /// What Confluence said about accounts. One that it left out keeps the name we know.
    pub fn put_accounts(&mut self, accounts: &[Account]) -> Result<(), StoreError> {
        let change = self.change()?;
        for it in accounts {
            let sql = "INSERT INTO person (id, name, is_app) VALUES (?1, ?2, ?3)
                       ON CONFLICT (id) DO UPDATE SET
                           name = iif(?4, name, ?2),
                           is_app = iif(?4, coalesce(is_app, 0), ?3)";
            let row = (&it.id, &it.name, it.is_app, it.is_missing);
            change.prepare_cached(sql)?.execute(row)?;
        }
        Ok(change.commit()?)
    }
}
