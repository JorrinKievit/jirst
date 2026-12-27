//! The names of people. Everything else has their account ids.

use rusqlite::OptionalExtension;

use super::{Store, layout::Feature};
use crate::store::StoreError;

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "people",
        "CREATE TABLE person (id TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;",
    )],
    forget: &[],
    forget_spaces: &[],
    mine: &[],
};

impl Store {
    /// The name that goes with an account id. `None` when Jirst never saw it.
    pub fn person(&self, id: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT name FROM person WHERE id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([id], |row| row.get(0)).optional()?)
    }

    /// Everyone that Jirst saw, as account ids with their names.
    pub fn people(&self) -> Result<Vec<(String, String)>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT id, name FROM person")?;
        let all = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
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
}
