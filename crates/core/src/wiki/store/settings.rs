//! Settings, and how far sync is.

use rusqlite::OptionalExtension;

use super::{Store, layout::Feature};
use crate::store::StoreError;

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "settings",
        "CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )],
    forget: &[],
    forget_spaces: &[],
    mine: &[],
};

impl Store {
    pub fn setting(&self, name: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT value FROM setting WHERE name = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([name], |row| row.get(0)).optional()?)
    }

    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<(), StoreError> {
        let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)";
        self.db.execute(sql, [name, value])?;
        Ok(())
    }
}
