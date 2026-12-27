//! Action items that this person has or made. Those of others are asked when someone looks.

use rusqlite::params;

use super::{Store, content::is_here, from_json, layout::Feature, to_json};
use crate::{store::StoreError, wiki::Task};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "tasks",
        "CREATE TABLE task (id INTEGER PRIMARY KEY, page INTEGER NOT NULL, data TEXT NOT NULL);
        CREATE INDEX task_page ON task (page);",
    )],
    forget: &["DELETE FROM task WHERE page IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

impl Store {
    /// The oldest first, open and done.
    pub fn tasks(&self) -> Result<Vec<Task>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT data FROM task ORDER BY id")?;
        let all = query.query_map([], |row| row.get::<_, String>(0))?;
        all.map(|data| from_json(&data?)).collect()
    }

    /// Takes the place of all that are there, and tells whether that changed anything. One of a page
    /// that isn't in the copy is left out.
    pub fn replace_tasks(&mut self, tasks: &[Task]) -> Result<bool, StoreError> {
        let old = match self.tasks() {
            // Whatever can't be read goes now.
            Err(StoreError::Damaged) => None,
            old => Some(old?),
        };
        let change = self.change()?;
        change.execute("DELETE FROM task", [])?;
        for it in tasks {
            if is_here(&change, it.page)? {
                let sql = "INSERT OR REPLACE INTO task (id, page, data) VALUES (?1, ?2, ?3)";
                let row = params![it.id as i64, it.page as i64, to_json(it)?];
                change.prepare_cached(sql)?.execute(row)?;
            }
        }
        change.commit()?;
        Ok(old != Some(self.tasks()?))
    }
}
