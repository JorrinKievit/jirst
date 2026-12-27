//! The spaces.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, from_json, layout::Feature, to_json};
use crate::{
    store::StoreError,
    wiki::{Space, edits::lay_space},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "spaces",
        "CREATE TABLE space (id INTEGER PRIMARY KEY, data TEXT NOT NULL);",
    )],
    forget: &[],
    forget_spaces: &["DELETE FROM space WHERE id IN (SELECT value FROM json_each(?1))"],
    mine: &[],
};

/// As Confluence has it, without what waits.
pub(crate) fn read_space(db: &Connection, id: u64) -> Result<Option<Space>, StoreError> {
    let mut query = db.prepare_cached("SELECT data FROM space WHERE id = ?1")?;
    let data = query.query_row([id as i64], |row| row.get::<_, String>(0));
    data.optional()?.map(|data| from_json(&data)).transpose()
}

impl Store {
    pub fn space(&self, id: u64) -> Result<Option<Space>, StoreError> {
        let mut space = read_space(&self.db, id)?;
        if let Some(space) = &mut space {
            lay_space(&self.db, space)?;
        }
        Ok(space)
    }

    /// Without an order that means something.
    pub fn spaces(&self) -> Result<Vec<Space>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT data FROM space ORDER BY id")?;
        let all = query.query_map([], |row| row.get::<_, String>(0))?;
        let mut all: Vec<Space> = all
            .map(|data| from_json(&data?))
            .collect::<Result<_, StoreError>>()?;
        for space in &mut all {
            lay_space(&self.db, space)?;
        }
        Ok(all)
    }

    /// Adds or changes spaces, and gives the ids of those that differ from what was there.
    pub fn put_spaces(&mut self, spaces: &[Space]) -> Result<Vec<u64>, StoreError> {
        let change = self.change()?;
        let mut changed = Vec::new();
        for space in spaces {
            let mut query = change.prepare_cached("SELECT data FROM space WHERE id = ?1")?;
            let old = query.query_row([space.id as i64], |row| row.get::<_, String>(0));
            let old: Option<Space> = old.optional()?.and_then(|old| from_json(&old).ok());
            let mut new = space.clone();
            if let Some(old) = &old {
                new.categories = new.categories.or(old.categories.clone());
                new.starred = new.starred.or(old.starred);
                new.operations = new.operations.or(old.operations.clone());
            }
            if old.as_ref() == Some(&new) {
                continue;
            }
            let sql = "INSERT OR REPLACE INTO space (id, data) VALUES (?1, ?2)";
            let data = to_json(&new)?;
            change
                .prepare_cached(sql)?
                .execute(params![new.id as i64, data])?;
            changed.push(new.id);
        }
        change.commit()?;
        Ok(changed)
    }
}
