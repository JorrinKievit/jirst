//! Action items that this person has or made. Those of others are asked when someone looks.

use rusqlite::params;

use super::{Store, content::is_here, from_json, layout::Feature, to_json};
use crate::{
    store::StoreError,
    wiki::{
        Task,
        edits::{TICK, WikiEdit},
    },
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

impl Store {
    /// The oldest first, open and done, with what this person ticked.
    pub fn tasks(&self) -> Result<Vec<Task>, StoreError> {
        let mut all = self.tasks_there()?;
        for edit in super::edits::around(&self.db)? {
            let is_it = |it: &&mut Task| it.page == edit.content && it.local == edit.about;
            let mut tasks = all.iter_mut();
            if edit.step == TICK
                && let Some(task) = tasks.find(is_it)
            {
                tick(task, &edit);
            }
        }
        Ok(all)
    }

    /// Confluence has this tick.
    pub(crate) fn tick(&mut self, edit: &WikiEdit) -> Result<(), StoreError> {
        let all = self.tasks_there()?;
        let is_it = |it: &Task| it.page == edit.content && it.local == edit.about;
        if let Some(mut task) = all.into_iter().find(is_it) {
            tick(&mut task, edit);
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

    /// Takes the place of all that are there, and tells whether that changed anything. One of a page
    /// that isn't in the copy is left out.
    pub fn replace_tasks(&mut self, tasks: &[Task]) -> Result<bool, StoreError> {
        let old = match self.tasks_there() {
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
        Ok(old != Some(self.tasks_there()?))
    }
}

fn tick(task: &mut Task, edit: &WikiEdit) {
    let done = edit.data["to"] == true;
    if task.done != done {
        task.done = done;
        task.done_at = done.then_some(edit.made);
        // Sync brings the name.
        task.done_by = None;
    }
}
