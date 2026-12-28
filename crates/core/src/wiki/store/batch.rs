//! Changes that someone made to several things at once. Each is an edit of its own, and all of one
//! batch have the same moment in `made`, which is how they are found. They go out slowly, so that a
//! large batch doesn't use up the limits of the site, and edits outside a batch go in between.

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension};

use super::{Store, from_time, layout::Feature, time};
use crate::{
    store::StoreError,
    wiki::edits::{WikiEdit, WikiState},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "batches",
        "CREATE TABLE batch (made INTEGER PRIMARY KEY, what TEXT NOT NULL, count INTEGER NOT NULL);",
    )],
    forget: &[],
    forget_spaces: &[],
    mine: &[("batch", "1")],
};

/// Between two writes of batches: at most two per second.
const PACE: TimeDelta = TimeDelta::milliseconds(500);

/// How far a batch is. One with nothing left isn't there any more.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Batch {
    /// What tells it apart from the others.
    pub made: DateTime<Utc>,
    /// As the screen that made it calls it, such as `label`.
    pub what: String,
    /// How many things it is about.
    pub count: usize,
    /// How many still have to go.
    pub left: usize,
    /// How many wait for this person, because Confluence refused them or asks something.
    pub stopped: usize,
}

/// The `what` of the batch of this moment. `None` when that is no batch.
pub(crate) fn kind_of_batch(
    db: &Connection,
    made: DateTime<Utc>,
) -> Result<Option<String>, StoreError> {
    let mut query = db.prepare_cached("SELECT what FROM batch WHERE made = ?1")?;
    Ok(query.query_row([time(made)], |row| row.get(0)).optional()?)
}

impl Store {
    /// How many things an edit still has to do.
    fn weight(&self, edit: &WikiEdit) -> Result<usize, StoreError> {
        // Archiving is one edit for all of its pages.
        let done = self.archived(edit)?;
        Ok(edit.stayed().len().saturating_sub(done).max(1))
    }

    /// The edits that get exactly this `now` are one batch. Call it before making them. With `undo`
    /// as `what`, an edit that it cancels is gone at once, and "Stop" doesn't bring that one back.
    pub fn start_batch(
        &mut self,
        what: &str,
        count: usize,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        // Also those whose edits come back when a later batch stops.
        let busy: HashSet<i64> = self.edits()?.iter().flat_map(WikiEdit::moments).collect();
        let done = self.batched()?.into_iter().map(time);
        let done: Vec<i64> = done.filter(|it| !busy.contains(it)).collect();
        let change = self.change()?;
        for made in done {
            change.execute("DELETE FROM batch WHERE made = ?1", [made])?;
        }
        let sql = "INSERT OR REPLACE INTO batch VALUES (?1, ?2, ?3)";
        change.execute(sql, rusqlite::params![time(now), what, count as i64])?;
        Ok(change.commit()?)
    }

    /// The batches that aren't done, the oldest first.
    pub fn batches(&self) -> Result<Vec<Batch>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT made, what, count FROM batch ORDER BY made")?;
        let mut rows = query.query([])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(Batch {
                made: from_time(row.get(0)?)?,
                what: row.get(1)?,
                count: row.get::<_, i64>(2)? as usize,
                left: 0,
                stopped: 0,
            });
        }
        if all.is_empty() {
            return Ok(all);
        }
        for edit in self.edits()? {
            let Some(batch) = all.iter_mut().find(|it| it.made == edit.made) else {
                continue;
            };
            let weight = self.weight(&edit)?;
            match edit.state {
                WikiState::Waiting | WikiState::Sending => batch.left += weight,
                _ => batch.stopped += weight,
            }
        }
        all.retain(|it| it.left + it.stopped > 0);
        Ok(all)
    }

    /// Takes back what of a batch still waits. What is on its way, or needs an answer, stays. What
    /// someone changed before the batch, and waited, waits again. Gives how many didn't go.
    pub fn stop_batch(&mut self, made: DateTime<Utc>) -> Result<usize, StoreError> {
        let mut count = 0;
        // The last one first, as "Undo" does.
        for edit in self.edits()?.into_iter().rev() {
            if edit.made != made || edit.state != WikiState::Waiting {
                continue;
            }
            let weight = self.weight(&edit)?;
            if self.drop_edit(edit.id)?.is_ok() {
                count += weight;
            }
        }
        Ok(count)
    }

    pub(super) fn batched(&self) -> Result<HashSet<DateTime<Utc>>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT made FROM batch")?;
        let mut rows = query.query([])?;
        let mut all = HashSet::new();
        while let Some(row) = rows.next()? {
            all.insert(from_time(row.get(0)?)?);
        }
        Ok(all)
    }

    /// A request that changes something goes out for this edit.
    pub(crate) fn pace(&mut self, edit: &WikiEdit, now: DateTime<Utc>) -> Result<(), StoreError> {
        if self.batched()?.contains(&edit.made) {
            // A clock that went back doesn't make it wait.
            let from = self.batch_from.filter(|it| *it - now < PACE * 4);
            self.batch_from = Some(from.unwrap_or(now).max(now) + PACE);
        }
        Ok(())
    }
}
