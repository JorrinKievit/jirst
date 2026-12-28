//! What a list of action items shows: which page each is on, who gave it, and the day it is due.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, NaiveTime, TimeDelta, Utc};

use super::{
    Content, Of, Store, Task,
    edits::{TICK, WikiEdit},
};
use crate::{
    adf::{self, Inline, Part},
    store::StoreError,
};

/// The time zone that is the furthest from UTC.
const FURTHEST: TimeDelta = TimeDelta::hours(14);

/// Which action item: its page, and its id in the text of that.
pub type TaskKey = (u64, String);

impl Task {
    pub fn key(&self) -> TaskKey {
        (self.page, self.local.clone())
    }

    /// What it says, on one line.
    pub fn words(&self) -> String {
        let mut all = String::new();
        adf::each_part(&adf::read(&self.doc), &mut |part| {
            if let Part::Text(_, text) = part {
                all.push_str(&adf::words(text));
                all.push(' ');
            }
        });
        all.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The day that someone chose, wherever this computer is. [`Task::due`] is a moment: the start
    /// of that day where the account is, which is still the day before in UTC for half of the world.
    pub fn day(&self) -> Option<NaiveDate> {
        let due = self.due?;
        let mut days = Vec::new();
        adf::each_part(&adf::read(&self.doc), &mut |part| {
            if let Part::Text(_, text) = part {
                days.extend(text.iter().filter_map(|it| match it {
                    Inline::Date(day) => Some(*day),
                    _ => None,
                }));
            }
        });
        let is_it = |day: &NaiveDate| {
            let start = day.and_time(NaiveTime::MIN).and_utc();
            (start - due).abs() <= FURTHEST
        };
        // The nearest midnight, for a text without that day.
        let nearest = || (due + TimeDelta::hours(12)).date_naive();
        Some(days.into_iter().find(is_it).unwrap_or_else(nearest))
    }
}

/// An action item with what goes with its ids.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct TaskRow {
    pub task: Task,
    pub words: String,
    pub day: Option<NaiveDate>,
    /// `None` when the copy doesn't have its page, or not yet.
    pub on: Option<Content>,
    /// The name of the space of that.
    pub space: Option<String>,
    /// Names. `None` when nobody is there, and also when Jirst doesn't know who it is.
    pub assigned: Option<String>,
    pub by: Option<String>,
    pub done_by: Option<String>,
}

impl TaskRow {
    /// Whether it is one of those, as far as the copy knows.
    pub fn is_of(&self, of: &Of) -> bool {
        match of {
            Of::Space(id) => self.on.as_ref().is_some_and(|it| it.space == *id),
            Of::Page(id) => self.task.page == *id,
            Of::Person(id) | Of::Me(id) => self.task.assigned.as_ref() == Some(id),
        }
    }

    /// Its day has passed and it isn't done.
    pub fn is_late(&self, today: NaiveDate) -> bool {
        !self.task.done && self.day.is_some_and(|it| it < today)
    }
}

/// A tick that Confluence doesn't have yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tick {
    pub done: bool,
    /// Confluence refused it, or someone has to look at it. Then it doesn't show.
    pub is_stopped: bool,
}

impl Store {
    /// With their pages and the names of people. What this person ticked isn't in it, see
    /// [`Store::lay_ticks`].
    pub fn task_rows(&self, tasks: Vec<Task>) -> Result<Vec<TaskRow>, StoreError> {
        let people: HashMap<String, String> = self.people()?.into_iter().collect();
        let spaces = self.spaces()?.into_iter().map(|it| (it.id, it.name));
        let spaces: HashMap<u64, String> = spaces.collect();
        let mut pages = HashMap::new();
        for id in tasks.iter().map(|it| it.page).collect::<HashSet<_>>() {
            pages.extend(self.content(id)?.map(|it| (id, it)));
        }
        let name = |id: &Option<String>| people.get(id.as_ref()?).cloned();
        let rows = tasks.into_iter().map(|task| {
            let on = pages.get(&task.page).cloned();
            TaskRow {
                words: task.words(),
                day: task.day(),
                space: on.as_ref().and_then(|it| spaces.get(&it.space)).cloned(),
                on,
                assigned: name(&task.assigned),
                by: name(&task.by),
                done_by: name(&task.done_by),
                task,
            }
        });
        Ok(rows.collect())
    }

    /// Every tick that Confluence doesn't have yet. Of two on the same one, the last.
    pub fn ticks(&self) -> Result<HashMap<TaskKey, Tick>, StoreError> {
        let ticks = self.edits()?.into_iter().filter(|it| it.step == TICK);
        let tick = |it: WikiEdit| {
            let tick = Tick {
                done: it.is_on(),
                is_stopped: !it.is_going(),
            };
            ((it.content, it.about), tick)
        };
        Ok(ticks.map(tick).collect())
    }

    /// Shows what this person ticked on what Confluence said.
    pub fn lay_ticks(&self, on: &mut [Task]) -> Result<(), StoreError> {
        let edits = super::store::edits::around(&self.db)?;
        for edit in edits.iter().filter(|it| it.step == TICK) {
            let is_it = |it: &&mut Task| it.page == edit.content && it.local == edit.about;
            if let Some(task) = on.iter_mut().find(is_it) {
                task.set_done(edit.is_on(), edit.made);
            }
        }
        Ok(())
    }
}

impl Task {
    /// As this person ticked it. Sync brings the name of who did.
    pub fn set_done(&mut self, done: bool, now: DateTime<Utc>) {
        if self.done != done {
            self.done = done;
            self.done_at = done.then_some(now);
            self.done_by = None;
        }
    }
}

#[cfg(test)]
mod tests;
