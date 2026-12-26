//! What all reports share. A report is a function that takes [`About`] and gives numbers.

pub mod control;
pub mod count;
pub mod cycle;
pub mod epic;
pub mod flow;
pub mod forecast;
pub mod insights;
#[cfg(test)]
pub(crate) mod made;
pub mod over_time;
pub mod sprint;
pub mod time;
pub mod velocity;
mod work;

pub use crate::board::{Refined, filtered, items_of, refine};

use std::{collections::HashMap, ops::Range};

use chrono::{DateTime, Months, NaiveDate, TimeDelta, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{
    board::{Backlog, BoardSettings},
    edits::fields::{ORIGINAL, REMAINING},
    facts::{Fact, Facts, Index},
    jql::Names,
    log::{Logged, Past},
};

/// What a report counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
    Items,
    /// The id of a field with a number.
    Number(String),
    OriginalTime,
    TimeLeft,
}

impl Measure {
    /// What tells how far work is. Finished work has no time left, so then it is the original
    /// estimate.
    fn of_progress(&self) -> &Measure {
        match self {
            Measure::TimeLeft => &Measure::OriginalTime,
            by => by,
        }
    }

    /// `None` when it counts work items.
    fn logged(&self) -> Option<Logged> {
        Some(match self {
            Measure::Items => return None,
            Measure::Number(field) => Logged::Estimate(field.clone()),
            Measure::OriginalTime => Logged::OriginalTime,
            Measure::TimeLeft => Logged::TimeLeft,
        })
    }
}

/// What a report about this board can count, with what the screen calls it. The one that the
/// board uses comes first.
pub fn measures(settings: &BoardSettings, index: &Index, names: &Names) -> Vec<(Measure, String)> {
    let named = |measure: fn(String) -> Measure, field: &str| {
        (measure(field.into()), names.field_name(field).to_string())
    };
    let time = [
        named(|_| Measure::OriginalTime, ORIGINAL),
        named(|_| Measure::TimeLeft, REMAINING),
    ];
    let own = settings.estimate.as_deref().map(|field| match field {
        ORIGINAL => time[0].clone(),
        REMAINING => time[1].clone(),
        field => named(Measure::Number, field),
    });
    let mut all: Vec<_> = own.into_iter().collect();
    all.push((Measure::Items, "Work items".into()));
    // Only when someone uses it.
    let points = names
        .story_points()
        .map(|id| (id, named(Measure::Number, id)));
    let time = [ORIGINAL, REMAINING].into_iter().zip(time);
    for (field, one) in points.chain(time) {
        if index.shared(field).is_some() && !all.contains(&one) {
            all.push(one);
        }
    }
    all
}

/// The days of an account.
#[derive(Clone, Debug, PartialEq)]
pub struct Days {
    pub zone: Tz,
    /// The ones without work.
    pub off: Vec<Weekday>,
}

impl Days {
    /// The day that a moment is on.
    pub fn day(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&self.zone).date_naive()
    }

    /// In some places midnight doesn't exist when the clock goes forward.
    pub fn start(&self, day: NaiveDate) -> DateTime<Utc> {
        let hours = (0..4).filter_map(|hour| day.and_hms_opt(hour, 0, 0));
        let mut starts = hours.filter_map(|time| self.zone.from_local_datetime(&time).earliest());
        let start = starts.next().map(|time| time.to_utc());
        start.unwrap_or_else(|| day.and_time(chrono::NaiveTime::MIN).and_utc())
    }

    /// The last moment of a day that a log can have.
    fn end(&self, day: NaiveDate) -> DateTime<Utc> {
        self.start(day + chrono::Days::new(1)) - TimeDelta::milliseconds(1)
    }

    /// When nobody works. Days next to each other are one range.
    pub fn off_in(&self, over: &Range<DateTime<Utc>>) -> Vec<Range<DateTime<Utc>>> {
        let mut all: Vec<Range<DateTime<Utc>>> = Vec::new();
        if self.off.is_empty() || over.is_empty() {
            return all;
        }
        let days = self.day(over.start).iter_days();
        for day in days.take_while(|day| self.start(*day) < over.end) {
            if !self.off.contains(&chrono::Datelike::weekday(&day)) {
                continue;
            }
            let next = self.start(day + chrono::Days::new(1)).min(over.end);
            let start = self.start(day).max(over.start);
            match all.last_mut() {
                Some(last) if last.end == start => last.end = next,
                _ => all.push(start..next),
            }
        }
        all
    }
}

/// The time that a report is about, as someone chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Window {
    Week,
    #[default]
    TwoWeeks,
    Month,
    ThreeMonths,
    SixMonths,
    Year,
    All,
    /// With both days in it.
    Own(NaiveDate, NaiveDate),
}

impl Window {
    /// Whole days, and today is the last one.
    pub fn range(self, about: &About) -> Range<DateTime<Utc>> {
        let days = about.days;
        let today = days.day(about.now);
        let since = |start: NaiveDate| days.start(start)..days.start(today + chrono::Days::new(1));
        let back = |count: u64| since(today - chrono::Days::new(count - 1));
        let months = |count| since(today - Months::new(count) + chrono::Days::new(1));
        match self {
            Window::Week => back(7),
            Window::TwoWeeks => back(14),
            Window::Month => months(1),
            Window::ThreeMonths => months(3),
            Window::SixMonths => months(6),
            Window::Year => months(12),
            Window::All => {
                let created = about.items.iter().filter_map(|id| about.past.created(*id));
                since(created.min().map_or(today, |first| days.day(first)))
            }
            Window::Own(from, to) => {
                days.start(from)
                    ..days
                        .start(to.succ_opt().unwrap_or(to))
                        .max(days.start(from))
            }
        }
    }
}

/// What a report about any list of work items is about. It can be stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// The id of a space.
    Space(String),
    /// The id of a filter.
    Filter(String),
    /// The id of a board.
    Board(String),
    Jql(String),
}

/// What a report without a board looks at.
#[derive(Clone, Copy)]
pub struct Lookup<'a> {
    pub past: &'a Past,
    pub index: &'a Index,
    pub names: &'a Names,
    pub days: &'a Days,
    pub now: DateTime<Utc>,
}

impl<'a> Lookup<'a> {
    fn items(&self, ids: &[u64]) -> impl Iterator<Item = &'a Facts> {
        ids.iter().filter_map(|id| self.index.item(*id))
    }

    fn created(&self, item: &Facts) -> Option<DateTime<Utc>> {
        let past = self.past.created(item.id);
        past.or_else(|| moment(item, "created"))
    }

    /// `None` for open work, also when it was resolved before.
    fn resolved(&self, item: &Facts) -> Option<DateTime<Utc>> {
        item.get("resolution")?;
        moment(item, "resolutiondate").or_else(|| moment(item, "updated"))
    }
}

fn moment(item: &Facts, field: &str) -> Option<DateTime<Utc>> {
    match item.get(field)? {
        Fact::Time(time) => Some(*time),
        _ => None,
    }
}

/// What a report looks at.
pub struct About<'a> {
    pub settings: &'a BoardSettings,
    /// From [`items_of`].
    pub items: &'a [u64],
    pub past: &'a Past,
    pub index: &'a Index,
    pub names: &'a Names,
    pub days: &'a Days,
    pub now: DateTime<Utc>,
}

impl<'a> About<'a> {
    pub fn lookup(&self) -> Lookup<'a> {
        Lookup {
            past: self.past,
            index: self.index,
            names: self.names,
            days: self.days,
            now: self.now,
        }
    }
}

/// A column that a report can count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    pub name: String,
    /// Their ids.
    pub statuses: Vec<String>,
    /// Of a kanban board. It is off until someone turns it on.
    pub is_backlog: bool,
}

/// The columns of a board as reports count them: the ones of now, in their order, with the
/// backlog of a kanban board first. `flow` and `control` take places in this list.
pub fn stages(settings: &BoardSettings) -> Vec<Stage> {
    let backlog = match &settings.backlog {
        Backlog::Statuses(statuses) if !statuses.is_empty() => Some(Stage {
            name: "Backlog".into(),
            statuses: statuses.clone(),
            is_backlog: true,
        }),
        _ => None,
    };
    let columns = settings.columns.iter().map(|column| Stage {
        name: column.name.clone(),
        statuses: column.statuses.clone(),
        is_backlog: false,
    });
    backlog.into_iter().chain(columns).collect()
}

/// For each status in the chosen columns, which one of the chosen it is in.
fn chosen<'s>(stages: &'s [Stage], columns: &[usize]) -> HashMap<&'s str, usize> {
    let stages = columns.iter().filter_map(|at| stages.get(*at)).enumerate();
    let each = |(at, stage): (usize, &'s Stage)| stage.statuses.iter().map(move |it| (&**it, at));
    stages.flat_map(each).collect()
}

/// A time in one status.
struct Stay<'a> {
    status: &'a str,
    from: DateTime<Utc>,
    /// `None` when it is still there.
    to: Option<DateTime<Utc>>,
}

/// Where a work item was until this moment, the oldest first. Starts at its last update when its
/// history isn't here.
fn stays<'a>(about: &Lookup<'a>, item: &Facts, until: DateTime<Utc>) -> Vec<Stay<'a>> {
    let (past, mut all) = (about.past, Vec::new());
    let known = |at: Option<DateTime<Utc>>| {
        let at = at.filter(|at| *at <= until)?;
        Some((at, past.status(item.id, at)?))
    };
    let start = known(past.created(item.id)).or_else(|| known(moment(item, "updated")));
    let Some((mut from, mut status)) = start else {
        return all;
    };
    let (start, changes) = (from, past.changes(item.id));
    for entry in changes.filter(|it| it.field == Logged::Status && it.at > start) {
        if entry.at > until {
            break;
        }
        // The same entry can come twice, and a loop in the workflow isn't a move.
        let Some(next) = entry.to.as_deref().filter(|next| *next != status) else {
            continue;
        };
        let to = Some(entry.at);
        all.push(Stay { status, from, to });
        (from, status) = (entry.at, next);
    }
    let to = None;
    all.push(Stay { status, from, to });
    all
}

const DAY: f64 = 24. * 3600. * 1000.;

/// In days of 24 hours.
fn length(from: DateTime<Utc>, to: DateTime<Utc>) -> f64 {
    (to - from).num_milliseconds().max(0) as f64 / DAY
}

fn average(sum: f64, count: usize) -> f64 {
    if count == 0 { 0. } else { sum / count as f64 }
}

fn median(all: &mut [f64]) -> Option<f64> {
    all.sort_by(f64::total_cmp);
    let half = all.len() / 2;
    Some(match all.len() {
        0 => return None,
        count if count % 2 == 0 => (all[half - 1] + all[half]) / 2.,
        _ => all[half],
    })
}

/// How many work items a report can't be sure about. Every report has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// Their history isn't complete.
    pub history: usize,
    /// They are on the board, and not in the local copy.
    pub not_copied: usize,
}

impl Missing {
    /// `needs` are the fields whose history the report uses.
    pub fn of(about: &About, needs: &[Logged]) -> Missing {
        Missing::among(&about.lookup(), about.items, needs)
    }

    /// The same for a report without a board. `Past` can be of more work items than these.
    pub fn among(about: &Lookup, items: &[u64], needs: &[Logged]) -> Missing {
        Missing {
            history: about.past.incomplete_among(items, needs),
            not_copied: items
                .iter()
                .filter(|id| about.index.item(**id).is_none())
                .count(),
        }
    }
}

#[cfg(test)]
mod tests;
