//! How the reports about sprints, epics and versions read work items.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};

use super::{About, Measure, Missing, moment};
use crate::{
    edits::fields::{ORIGINAL, REMAINING},
    facts::Facts,
    log::Logged,
};

pub(super) struct Reader<'a> {
    pub about: &'a About<'a>,
    /// `None` counts work items.
    by: Option<Logged>,
    /// The statuses of the last column.
    done: &'a [String],
    /// By parent. Only with time left, because the other measures leave them out.
    subtasks: HashMap<u64, Vec<u64>>,
}

impl<'a> Reader<'a> {
    pub fn new(about: &'a About<'a>, by: &Measure) -> Reader<'a> {
        let mut subtasks: HashMap<u64, Vec<u64>> = HashMap::new();
        if *by == Measure::TimeLeft {
            let all = about.items.iter().filter_map(|id| about.index.item(*id));
            for item in all.filter(|item| is_subtask(about, item)) {
                if let Some(parent) = item.parent() {
                    subtasks.entry(parent).or_default().push(item.id);
                }
            }
        }
        let done = about.settings.last_column();
        Reader {
            about,
            by: by.logged(),
            done: done.map_or(&[], |column| &column.statuses),
            subtasks,
        }
    }

    /// For how far work is. With time left it reads the original estimates, and those of sub-tasks
    /// count for their parent too.
    pub fn of_progress(about: &'a About<'a>, by: &Measure) -> Reader<'a> {
        Reader {
            by: by.of_progress().logged(),
            ..Reader::new(about, by)
        }
    }

    /// The work items of the board without sub-tasks.
    pub fn items(&self) -> impl Iterator<Item = &'a Facts> {
        let about = self.about;
        let all = about.items.iter().filter_map(|id| about.index.item(*id));
        all.filter(|item| !is_subtask(about, item))
    }

    /// The work item itself, and then the sub-tasks whose time counts for it.
    pub fn parts(&self, item: u64) -> impl Iterator<Item = u64> {
        let below = self.subtasks.get(&item).into_iter().flatten().copied();
        std::iter::once(item).chain(below)
    }

    pub fn is_done_in(&self, status: Option<&str>) -> bool {
        status.is_some_and(|status| self.done.iter().any(|it| it == status))
    }

    pub fn is_done(&self, item: u64, at: DateTime<Utc>) -> bool {
        self.is_done_in(self.about.past.status(item, at))
    }

    pub fn by_time_left(&self) -> bool {
        self.by == Some(Logged::TimeLeft)
    }

    pub fn has_estimates(&self) -> bool {
        self.by.is_some()
    }

    /// Without its sub-tasks. `None` without an estimate.
    pub fn value(&self, item: u64, at: DateTime<Utc>) -> Option<f64> {
        match &self.by {
            None => Some(1.),
            Some(field) => self.about.past.number(item, field, at),
        }
    }

    pub fn total(&self, item: u64, at: DateTime<Utc>) -> Option<f64> {
        sum(self.parts(item).map(|part| self.value(part, at)))
    }

    /// When something can have changed on these, the oldest first. A work item without a history
    /// is known from its last update.
    pub fn moments(&self, items: impl Iterator<Item = u64>) -> Vec<DateTime<Utc>> {
        let (past, index) = (self.about.past, self.about.index);
        let mut all = Vec::new();
        for id in items {
            all.extend(past.created(id));
            all.extend(index.item(id).and_then(|item| moment(item, "updated")));
            all.extend(past.changes(id).map(|entry| entry.at));
        }
        all.retain(|at| *at <= self.about.now);
        all.sort_unstable();
        all.dedup();
        all
    }

    pub fn missing(&self, more: Logged) -> Missing {
        let mut needs = vec![Logged::Status, more];
        if self.by_time_left() {
            needs.push(Logged::TimeSpent);
        }
        needs.extend(self.by.clone());
        Missing::of(self.about, &needs)
    }

    /// The work types that can have an estimate. `None` for all of them.
    // ponytail: goes by what work items have, because the forms of each work type are only here
    // once someone opened them. A type that nobody ever estimated looks like one without the field.
    pub fn estimated_types(&self) -> Option<HashSet<&'a str>> {
        let field = match self.by.as_ref()? {
            Logged::Estimate(field) => &**field,
            Logged::OriginalTime => ORIGINAL,
            _ => REMAINING,
        };
        let all = self.about.index.iter();
        let with = all.filter(|item| item.get(field).is_some());
        let types: HashSet<&str> = with
            .filter_map(|item| Some(&*item.first("issuetype")?.id))
            .collect();
        (!types.is_empty()).then_some(types)
    }
}

pub(super) fn is_subtask(about: &About, item: &Facts) -> bool {
    let kind = item.first("issuetype");
    let kind = kind.and_then(|kind| about.names.work_type(&kind.id));
    kind.is_some_and(|kind| kind.is_subtask)
}

/// `None` when none of them has a number.
pub(super) fn sum(all: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    all.flatten().reduce(|a, b| a + b)
}

/// Adding and taking away 0.1 leaves crumbs, and work that is all done has to be 0.
pub(super) fn clean(number: f64) -> f64 {
    (number * 1e6).round() / 1e6 + 0.
}
