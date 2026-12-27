//! Action items that this person has or made. Those of others are asked when someone looks.

use rusqlite::params;

use super::{Store, content::is_here, from_json, layout::Feature, to_json};
use crate::{
    store::StoreError,
    wiki::{Task, edits::WikiEdit},
};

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

/// They came in once, so none means none.
const DONE: &str = "sync.tasks_done";

impl Store {
    /// Whether [`Store::tasks`] has what this person has and made. Before that it can be empty
    /// because nobody asked.
    pub fn knows_tasks(&self) -> Result<bool, StoreError> {
        Ok(self.setting(DONE)?.is_some())
    }

    /// The oldest first, open and done, with what this person ticked.
    pub fn tasks(&self) -> Result<Vec<Task>, StoreError> {
        let mut all = self.tasks_there()?;
        self.lay_ticks(&mut all)?;
        Ok(all)
    }

    /// Confluence has this tick.
    pub(crate) fn tick(&mut self, edit: &WikiEdit) -> Result<(), StoreError> {
        let all = self.tasks_there()?;
        let is_it = |it: &Task| it.page == edit.content && it.local == edit.about;
        if let Some(mut task) = all.into_iter().find(is_it) {
            task.set_done(edit.is_on(), edit.made);
            let sql = "UPDATE task SET data = ?2 WHERE id = ?1";
            self.db
                .execute(sql, params![task.id as i64, to_json(&task)?])?;
        }
        Ok(())
    }

    /// As Confluence has them.
    fn tasks_there(&self) -> Result<Vec<Task>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT data FROM task ORDER BY id")?;
        let all = query.query_map([], |row| row.get::<_, String>(0))?;
        all.map(|data| from_json(&data?)).collect()
    }

    /// Takes the place of all that are there, and tells whether that changed anything or
    /// these are the first. One of a page
    /// that isn't in the copy is left out.
    pub fn replace_tasks(&mut self, tasks: &[Task]) -> Result<bool, StoreError> {
        let old = match self.tasks_there() {
            // Whatever can't be read goes now.
            Err(StoreError::Damaged) => None,
            old => Some(old?),
        };
        let is_first = !self.knows_tasks()?;
        let change = self.change()?;
        change.execute("DELETE FROM task", [])?;
        for it in tasks {
            if is_here(&change, it.page)? {
                let sql = "INSERT OR REPLACE INTO task (id, page, data) VALUES (?1, ?2, ?3)";
                let row = params![it.id as i64, it.page as i64, to_json(it)?];
                change.prepare_cached(sql)?.execute(row)?;
            }
        }
        let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, 'yes')";
        change.execute(sql, [DONE])?;
        change.commit()?;
        Ok(is_first || old != Some(self.tasks_there()?))
    }
}
