//! Any list of work items per hour, day, week and so on. A report without a board goes by the
//! resolution: work that was reopened isn't resolved.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::{Lookup, average, length, moment, stays};
use crate::{
    facts::{Fact, Facts},
    log::Logged,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Period {
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Period {
    pub const ALL: [Period; 6] = [
        Period::Hour,
        Period::Day,
        Period::Week,
        Period::Month,
        Period::Quarter,
        Period::Year,
    ];

    /// How many days back someone can look, as in Jira's gadgets.
    pub fn most_days(self) -> u16 {
        match self {
            Period::Hour => 10,
            Period::Day => 300,
            Period::Week => 1_750,
            Period::Month => 7_300,
            Period::Quarter => 22_500,
            Period::Year => 36_500,
        }
    }
}

/// The periods of a report. The first starts before the days that count when those begin halfway.
struct Periods {
    from: DateTime<Utc>,
    now: DateTime<Utc>,
    starts: Vec<DateTime<Utc>>,
}

impl Periods {
    /// From the start of the day that is this many days ago.
    fn new(about: &Lookup, per: Period, days: u16) -> Periods {
        let (now, today) = (about.now, about.days.day(about.now));
        let back = days.clamp(1, per.most_days());
        let first = today - Days::new(back.into());
        let from = about.days.start(first);
        let mut starts = Vec::new();
        if per == Period::Hour {
            let hours = (0..).map(|hour| from + TimeDelta::hours(hour));
            starts.extend(hours.take_while(|at| *at <= now));
        } else {
            let mut day = match per {
                Period::Hour | Period::Day => Some(first),
                Period::Week => Some(first.week(about.names.week_start()).first_day()),
                Period::Month => first.with_day(1),
                Period::Quarter => {
                    NaiveDate::from_ymd_opt(first.year(), first.month0() / 3 * 3 + 1, 1)
                }
                Period::Year => NaiveDate::from_ymd_opt(first.year(), 1, 1),
            };
            while let Some(start) = day.filter(|day| *day <= today) {
                starts.push(about.days.start(start));
                day = match per {
                    Period::Hour | Period::Day => start.succ_opt(),
                    Period::Week => start.checked_add_days(Days::new(7)),
                    Period::Month => start.checked_add_months(Months::new(1)),
                    Period::Quarter => start.checked_add_months(Months::new(3)),
                    Period::Year => start.checked_add_months(Months::new(12)),
                };
            }
        }
        Periods { from, now, starts }
    }

    fn at(&self, moment: DateTime<Utc>) -> Option<usize> {
        let is_in = (self.from..=self.now).contains(&moment);
        let next = self.starts.partition_point(|start| *start <= moment);
        next.checked_sub(1).filter(|_| is_in)
    }

    /// The last moment of each. Now for the one that is running.
    fn ends(&self) -> Vec<DateTime<Utc>> {
        let next = self.starts.iter().skip(1);
        let ends = next.map(|start| *start - TimeDelta::milliseconds(1));
        ends.chain([self.now]).collect()
    }

    /// The work items by the period that this moment of theirs is in.
    fn sort<'a>(
        &self,
        about: &Lookup<'a>,
        items: &[u64],
        moment: impl Fn(&'a Facts) -> Option<DateTime<Utc>>,
    ) -> Vec<Vec<&'a Facts>> {
        let mut all = vec![Vec::new(); self.starts.len()];
        for item in about.items(items) {
            if let Some(at) = moment(item).and_then(|at| self.at(at)) {
                all[at].push(item);
            }
        }
        all
    }

    /// Per period how many were open at its end, and how old they were on average, in days. And
    /// at the end of which periods each work item was open.
    fn open(&self, about: &Lookup, items: &[u64]) -> (Vec<(usize, f64)>, Open) {
        let ends = self.ends();
        // What came and went since the period before: how many, and when they were created.
        let mut steps = vec![(0i64, 0i64); ends.len() + 1];
        let mut open = Vec::new();
        for item in about.items(items) {
            let Some(created) = about.created(item) else {
                continue;
            };
            let created = (created - self.now).num_milliseconds();
            for (from, to) in open_times(about, item) {
                let first = ends.partition_point(|end| *end < from);
                let last = to.map_or(ends.len(), |to| ends.partition_point(|end| *end < to));
                if first < last {
                    open.push((item.id, first..last));
                }
                for (at, sign) in [(first, 1), (last, -1)] {
                    steps[at].0 += sign;
                    steps[at].1 += sign * created;
                }
            }
        }
        let (mut count, mut created) = (0, 0);
        let each = ends.iter().zip(steps).map(|(end, step)| {
            (count, created) = (count + step.0, created + step.1);
            let end = (*end - self.now).num_milliseconds();
            let age = (end * count - created) as f64 / super::DAY;
            (count as usize, average(age, count as usize))
        });
        (each.collect(), open)
    }
}

/// A work item that was reopened can be in it more than once.
type Open = Vec<(u64, Range<usize>)>;

fn ids(items: &[&Facts]) -> Vec<u64> {
    items.iter().map(|item| item.id).collect()
}

/// When a work item was open, the oldest first. The last has no end while it still is.
/// Imported work can be resolved before it was created. Then it was never open.
fn open_times(about: &Lookup, item: &Facts) -> Vec<(DateTime<Utc>, Option<DateTime<Utc>>)> {
    let Some(created) = about.created(item) else {
        return Vec::new();
    };
    let resolved = about.resolved(item);
    let changes = about.past.changes(item.id);
    let mut changes = changes
        .filter(|it| it.field == Logged::Resolution)
        .peekable();
    if changes.peek().is_none() {
        // Never changed, or its history isn't here.
        let was_open = resolved.is_none_or(|at| at > created);
        return was_open
            .then_some((created, resolved))
            .into_iter()
            .collect();
    }
    let mut open = changes
        .peek()
        .is_some_and(|it| it.from.is_none())
        .then_some(created);
    let (mut all, mut last) = (Vec::new(), created);
    let mut change = |at: DateTime<Utc>, is_open: bool| match (open, is_open) {
        (Some(from), false) => {
            all.push((from, Some(at)));
            open = None;
        }
        (None, true) => open = Some(at),
        _ => {}
    };
    for entry in changes {
        last = entry.at.max(created);
        change(last, entry.to.is_none());
    }
    // The log can be a moment behind.
    let now = resolved
        .or(moment(item, "updated"))
        .unwrap_or(last)
        .max(last);
    change(now, resolved.is_none());
    all.extend(open.map(|from| (from, None)));
    all.retain(|(from, to)| to.is_none_or(|to| to > *from));
    all
}

/// One period: the work items behind it, and a number about them.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// When the period starts.
    pub at: DateTime<Utc>,
    pub items: Vec<u64>,
    pub value: f64,
}

#[derive(PartialEq)]
pub struct CreatedResolved {
    pub periods: Vec<CreatedResolvedIn>,
    /// Versions of the spaces of these work items that came out in this time: the day and name.
    pub versions: Vec<(NaiveDate, String)>,
}

#[derive(PartialEq)]
pub struct CreatedResolvedIn {
    pub at: DateTime<Utc>,
    pub created: Vec<u64>,
    pub resolved: Vec<u64>,
    /// How many to draw: of this period, or of all until now when they add up.
    pub created_count: usize,
    pub resolved_count: usize,
    /// How many work items were open at its end.
    pub open: usize,
}

pub fn created_resolved(
    items: &[u64],
    about: &Lookup,
    per: Period,
    days: u16,
    add_up: bool,
) -> CreatedResolved {
    let periods = Periods::new(about, per, days);
    let created = periods.sort(about, items, |item| about.created(item));
    let resolved = periods.sort(about, items, |item| about.resolved(item));
    let (open, _) = periods.open(about, items);
    let (mut all_created, mut all_resolved) = (0, 0);
    let each = periods.starts.iter().zip(created).zip(resolved).zip(open);
    let each = each.map(|(((at, created), resolved), (open, _))| {
        if !add_up {
            (all_created, all_resolved) = (0, 0);
        }
        all_created += created.len();
        all_resolved += resolved.len();
        CreatedResolvedIn {
            at: *at,
            created: ids(&created),
            resolved: ids(&resolved),
            created_count: all_created,
            resolved_count: all_resolved,
            open,
        }
    });
    let spaces = about.items(items).filter_map(|item| item.first("project"));
    let spaces: HashSet<&str> = spaces.map(|space| &*space.id).collect();
    let days = about.days.day(periods.from)..=about.days.day(about.now);
    let versions = about.names.released();
    let versions =
        versions.filter(|(_, day, space)| days.contains(day) && spaces.contains(&**space));
    let mut versions: Vec<_> = versions
        .map(|(name, day, _)| (day, name.to_string()))
        .collect();
    versions.sort();
    CreatedResolved {
        periods: each.collect(),
        versions,
    }
}

/// What was created in each period: the ones that are open now, and the resolved ones.
pub fn recently_created(
    items: &[u64],
    about: &Lookup,
    per: Period,
    days: u16,
) -> Vec<(DateTime<Utc>, Vec<u64>, Vec<u64>)> {
    let periods = Periods::new(about, per, days);
    let created = periods.sort(about, items, |item| about.created(item));
    let each = periods.starts.iter().zip(created).map(|(at, created)| {
        let is_open = |item: &&Facts| about.resolved(item).is_none();
        let (open, resolved): (Vec<_>, Vec<_>) = created.into_iter().partition(is_open);
        (*at, ids(&open), ids(&resolved))
    });
    each.collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ages {
    /// How many work items were open at the end of each period, and their average age in days.
    pub periods: Vec<(DateTime<Utc>, usize, f64)>,
    open: Open,
}

impl Ages {
    /// The work items that were open at the end of this period.
    pub fn open_in(&self, period: usize) -> Vec<u64> {
        let open = self.open.iter().filter(|(_, when)| when.contains(&period));
        open.map(|(item, _)| *item).collect()
    }
}

pub fn average_age(items: &[u64], about: &Lookup, per: Period, days: u16) -> Ages {
    let periods = Periods::new(about, per, days);
    let (counts, open) = periods.open(about, items);
    let each = periods.starts.iter().zip(counts);
    Ages {
        periods: each.map(|(at, (count, age))| (*at, count, age)).collect(),
        open,
    }
}

/// What was resolved in each period, with how many days that took on average.
pub fn resolution_time(items: &[u64], about: &Lookup, per: Period, days: u16) -> Vec<Bar> {
    let resolved = |item: &Facts| about.resolved(item);
    let took = |item: &Facts| Some(length(about.created(item)?, about.resolved(item)?));
    averages(
        items,
        about,
        &Periods::new(about, per, days),
        resolved,
        took,
    )
}

/// What was created in each period and has an answer, with how many hours that took on average.
/// `responses` are from [`crate::store::Store::first_responses`].
pub fn first_response(
    items: &[u64],
    responses: &HashMap<u64, DateTime<Utc>>,
    about: &Lookup,
    per: Period,
    days: u16,
) -> Vec<Bar> {
    let answered = |item: &Facts| {
        about
            .created(item)
            .filter(|_| responses.contains_key(&item.id))
    };
    let took = |item: &Facts| Some(length(about.created(item)?, *responses.get(&item.id)?) * 24.);
    averages(
        items,
        about,
        &Periods::new(about, per, days),
        answered,
        took,
    )
}

fn averages(
    items: &[u64],
    about: &Lookup,
    periods: &Periods,
    moment: impl Fn(&Facts) -> Option<DateTime<Utc>>,
    took: impl Fn(&Facts) -> Option<f64>,
) -> Vec<Bar> {
    let sorted = periods.sort(about, items, moment);
    let each = periods.starts.iter().zip(sorted).map(|(at, items)| Bar {
        at: *at,
        value: average(items.iter().filter_map(|it| took(it)).sum(), items.len()),
        items: ids(&items),
    });
    each.collect()
}

/// How many work items have the date in this field in each period. With `add_up` the number is of
/// all periods until then.
pub fn time_since(
    items: &[u64],
    field: &str,
    about: &Lookup,
    per: Period,
    days: u16,
    add_up: bool,
) -> Vec<Bar> {
    let periods = Periods::new(about, per, days);
    let sorted = periods.sort(about, items, |item| match item.get(field)? {
        Fact::Time(at) => Some(*at),
        Fact::Date(day) => Some(about.days.start(*day)),
        _ => None,
    });
    let mut count = 0;
    let each = periods.starts.iter().zip(sorted).map(|(at, items)| {
        count = items.len() + if add_up { count } else { 0 };
        Bar {
            at: *at,
            items: ids(&items),
            value: count as f64,
        }
    });
    each.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InStatus {
    /// In days.
    Time,
    /// How many times it came there, being created there too.
    Times,
}

/// For the work items that were resolved in each period, the average per status in `statuses`, which
/// are ids. One that was never in a status counts as 0 there. What happened after it was resolved
/// doesn't count, and neither does work whose history isn't here. Each period has the work items that
/// it is about.
pub fn in_status(
    items: &[u64],
    about: &Lookup,
    per: Period,
    days: u16,
    what: InStatus,
    statuses: &[String],
) -> Vec<(DateTime<Utc>, Vec<u64>, Vec<f64>)> {
    let periods = Periods::new(about, per, days);
    let resolved = periods.sort(about, items, |item| about.resolved(item));
    let places: HashMap<&str, usize> = statuses
        .iter()
        .zip(0..)
        .map(|(it, at)| (&**it, at))
        .collect();
    let each = periods.starts.iter().zip(resolved).map(|(at, items)| {
        let mut sums = vec![0.; statuses.len()];
        let is_known = |item: &&&Facts| {
            let created = about.created(item);
            created.is_some_and(|at| about.past.status(item.id, at).is_some())
        };
        let mut known = Vec::new();
        for item in items.iter().filter(is_known) {
            known.push(item.id);
            // The log can have the move a few milliseconds after the date in the work item. Both
            // are one change, so the resolution has the same moment as the status there.
            let changes = about.past.changes(item.id);
            let resolved = changes.filter(|it| it.field == Logged::Resolution && it.to.is_some());
            let end = about.resolved(item).unwrap_or(about.now);
            let is_same = |at: &DateTime<Utc>| (0..1000).contains(&(*at - end).num_milliseconds());
            let until = resolved
                .map(|it| it.at)
                .filter(is_same)
                .last()
                .unwrap_or(end);
            for stay in stays(about, item, until) {
                if let Some(at) = places.get(stay.status) {
                    sums[*at] += match what {
                        InStatus::Time => length(stay.from, stay.to.unwrap_or(until)),
                        InStatus::Times => 1.,
                    };
                }
            }
        }
        let averages = sums.into_iter().map(|sum| average(sum, known.len()));
        let averages = averages.collect();
        (*at, known, averages)
    });
    each.collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::reports::made::{DATE, DONE, Made, TODO, at, per_day};

    fn starts(made: &Made, per: Period, days: u16) -> Vec<DateTime<Utc>> {
        Periods::new(&made.lookup(), per, days).starts
    }

    #[test]
    fn periods() {
        let made = Made::new(&[]);
        for (per, days, count, first) in [
            // 23 December has 24 hours, and today the 14th starts now.
            (Period::Hour, 1, 38, "12-22T23"),
            (Period::Day, 30, 31, "11-23T23"),
            // Monday before 17 December.
            (Period::Week, 7, 2, "12-13T23"),
            (Period::Month, 30, 2, "10-31T23"),
            (Period::Quarter, 90, 2, "06-30T22"),
            (Period::Year, 365, 2, "2024-12-31T23"),
        ] {
            let starts = starts(&made, per, days);
            assert_eq!((starts.len(), starts[0]), (count, at(first)), "{per:?}");
        }
        for (per, most, count) in [
            (Period::Hour, 10, 254),
            (Period::Day, 300, 301),
            (Period::Week, 1_750, 251),
            (Period::Month, 7_300, 241),
            (Period::Quarter, 22_500, 247),
            (Period::Year, 36_500, 100),
        ] {
            assert_eq!(per.most_days(), most);
            let all = starts(&made, per, u16::MAX);
            assert_eq!(all, starts(&made, per, most));
            assert_eq!(all.len(), count, "{per:?}");
        }
    }

    #[test]
    fn created_and_resolved() {
        let none = || json!({});
        let made = Made::new(&[
            ("1@12-01T09 2@12-21T09", none()),
            ("1@12-20T09 2@12-21T10", none()),
            // Reopened.
            ("1@12-21T09 2@12-22T09 1@12-23T09", none()),
            ("1@12-22T23:30", none()),
        ]);
        let look = |add_up| created_resolved(&made.items, &made.lookup(), Period::Day, 4, add_up);
        let show = |all: &CreatedResolved| {
            per_day(all.periods.iter().map(|it| {
                let counts = (it.created_count, it.resolved_count, it.open);
                (it.at, format!("{}-{}-{}", counts.0, counts.1, counts.2))
            }))
        };
        let each = look(false);
        assert_eq!(
            show(&each),
            "12-20:1-0-2 12-21:1-2-1 12-22:0-0-0 12-23:1-0-2 12-24:0-0-2"
        );
        assert_eq!(
            (&*each.periods[1].created, &*each.periods[1].resolved),
            (&[3][..], &[1, 2][..])
        );
        let sum = look(true);
        assert_eq!(
            show(&sum),
            "12-20:1-0-2 12-21:2-2-1 12-22:2-2-0 12-23:3-2-2 12-24:3-2-2"
        );
        assert_eq!(sum.periods[4].created, [] as [u64; 0]);
        assert!(each.versions.is_empty());
        // Out in this time, and of a space that these work items are in.
        let month = created_resolved(&made.items, &made.lookup(), Period::Week, 30, false);
        assert_eq!(
            month.versions,
            [("2026-12-10".parse().unwrap(), "1.0".to_string())]
        );

        let recent = recently_created(&made.items, &made.lookup(), Period::Day, 4);
        let recent = recent
            .iter()
            .map(|(at, open, done)| (*at, format!("{open:?}{done:?}")));
        assert_eq!(
            per_day(recent),
            "12-20:[][2] 12-21:[3][] 12-22:[][] 12-23:[4][] 12-24:[][]"
        );
    }

    #[test]
    fn ages() {
        let made = Made::new(&[
            // Resolved now, and open back then.
            ("1@12-19T23 2@12-22T12", json!({})),
            ("1@12-20T23", json!({})),
        ]);
        let all = average_age(&made.items, &made.lookup(), Period::Day, 4);
        let near = |age: f64| (age * 100.).round() / 100.;
        let shown = all
            .periods
            .iter()
            .map(|(at, count, age)| (*at, format!("{count}x{}", near(*age))));
        // At the end of a day, which is 23:00 in UTC.
        assert_eq!(
            per_day(shown),
            "12-20:1x1 12-21:2x1.5 12-22:1x2 12-23:1x3 12-24:1x3.54"
        );
        let open: Vec<_> = (0..5).map(|at| all.open_in(at)).collect();
        assert_eq!(open, [vec![1], vec![1, 2], vec![2], vec![2], vec![2]]);
        // Without its history, the date in the work item says when it was resolved.
        let all = [("1@12-19T23 2@12-22T12", json!({}))];
        let made = Made::with(&all, &[1]);
        let all = average_age(&made.items, &made.lookup(), Period::Day, 4);
        assert_eq!(
            per_day(all.periods.iter().map(|it| (it.0, it.1))),
            "12-20:1 12-21:1 12-22:0 12-23:0 12-24:0"
        );
    }

    #[test]
    fn resolution_and_dates() {
        let made = Made::new(&[
            ("1@12-20T09 2@12-21T09", json!({DATE: "2026-12-23"})),
            ("1@12-18T09 2@12-21T09", json!({DATE: "2026-12-23"})),
            (
                "1@12-20T09 2@12-21T09 1@12-22T09",
                json!({DATE: "2027-01-23"}),
            ),
        ]);
        let show = |all: Vec<Bar>| per_day(all.into_iter().map(|it| (it.at, it.value)));
        let took = resolution_time(&made.items, &made.lookup(), Period::Day, 4);
        assert_eq!(took[1].items, [1, 2]);
        assert_eq!(show(took), "12-20:0 12-21:2 12-22:0 12-23:0 12-24:0");
        let since = |field, add_up| {
            show(time_since(
                &made.items,
                field,
                &made.lookup(),
                Period::Day,
                4,
                add_up,
            ))
        };
        assert_eq!(
            since(DATE, false),
            "12-20:0 12-21:0 12-22:0 12-23:2 12-24:0"
        );
        assert_eq!(since(DATE, true), "12-20:0 12-21:0 12-22:0 12-23:2 12-24:2");
        assert_eq!(
            since("created", false),
            "12-20:2 12-21:0 12-22:0 12-23:0 12-24:0"
        );
    }

    #[test]
    fn first_response_from_comments() {
        let comment = |by: &str, time: &str| json!({"author": {"accountId": by}, "created": format!("2026-12-{time}:00.000+0000")});
        let of = |comments: Vec<serde_json::Value>| {
            json!({"reporter": {"accountId": "sam", "displayName": "Sam"},
                "comment": {"comments": comments}})
        };
        let made = Made::new(&[
            (
                "1@12-20T09",
                of(vec![
                    comment("sam", "20T10:00"),
                    comment("kim", "20T19:00"),
                    comment("kim", "20T12:00"),
                ]),
            ),
            ("1@12-20T09", of(vec![comment("kim", "21T10:00")])),
            ("1@12-21T09", of(vec![comment("sam", "21T10:00")])),
            ("1@12-21T09", json!({})),
        ]);
        let responses = made.store.first_responses(&made.items).unwrap();
        assert_eq!(
            responses,
            HashMap::from([(1, at("12-20T12")), (2, at("12-21T10"))])
        );
        let all = first_response(&made.items, &responses, &made.lookup(), Period::Day, 4);
        assert_eq!((&*all[0].items, all[0].value), (&[1, 2][..], 14.));
        assert!(all[1..].iter().all(|it| it.items.is_empty()));
    }

    #[test]
    fn status_times() {
        let made = Made::new(&[
            (
                "1@12-18T09 3@12-19T09 1@12-20T09 3@12-21T09 2@12-22T09",
                json!({}),
            ),
            ("1@12-20T09 2@12-22T09", json!({})),
            ("1@12-20T09 3@12-22T09", json!({})),
        ]);
        let statuses = [TODO, "3", DONE].map(String::from);
        let look = |what| in_status(&made.items, &made.lookup(), Period::Day, 4, what, &statuses);
        let time = look(InStatus::Time);
        assert_eq!(time[2], (at("12-21T23"), vec![1, 2], vec![2., 1., 0.]));
        assert_eq!(time[1].2, [0., 0., 0.]);
        assert_eq!(look(InStatus::Times)[2].2, [1.5, 1., 1.]);
    }

    #[test]
    fn resolved_before_it_was_created() {
        let early = "2026-12-20T09:00:00.000+0000";
        let made = Made::new(&[
            ("2@12-22T09", json!({"resolutiondate": early})),
            ("1@12-19T09", json!({})),
        ]);
        let all = average_age(&made.items, &made.lookup(), Period::Day, 4);
        let counts = all.periods.iter().map(|it| (it.0, it.1));
        assert_eq!(per_day(counts), "12-20:1 12-21:1 12-22:1 12-23:1 12-24:1");
    }

    #[test]
    fn status_times_of_what_is_known() {
        let moves = "3@12-18T09 2@12-22T09";
        // The date of the first is a moment before its move in the log.
        let made = Made::with(
            &[
                (
                    moves,
                    json!({"resolutiondate": "2026-12-22T08:59:59.976+0000"}),
                ),
                (moves, json!({"updated": "2026-12-23T09:00:00.000+0000"})),
            ],
            &[2],
        );
        let statuses = ["3", DONE].map(String::from);
        let look = |what| in_status(&made.items, &made.lookup(), Period::Day, 4, what, &statuses);
        assert_eq!(look(InStatus::Time)[2].2, [4., 0.]);
        assert_eq!(look(InStatus::Times)[2].2, [1., 1.]);

        // Imported, with a date that is days before its move.
        let early = json!({"resolutiondate": "2026-12-20T09:00:00.000+0000"});
        let made = Made::new(&[("3@12-18T09 2@12-24T09", early)]);
        let time = InStatus::Time;
        let all = in_status(&made.items, &made.lookup(), Period::Day, 4, time, &statuses);
        assert_eq!(all[0].2, [2., 0.]);
    }
}
