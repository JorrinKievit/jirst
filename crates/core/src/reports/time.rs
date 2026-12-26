//! Time tracking and workload: estimated, left and logged. All in seconds.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{
    Lookup,
    count::{Slice, by_field},
};
use crate::{
    edits::fields::{ORIGINAL, REMAINING},
    facts::{Fact, Facts},
    log::SPENT,
};

/// How many work items a time tracking report has.
const MOST: usize = 1000;

/// `None` where nobody filled in anything.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Time {
    pub original: Option<f64>,
    pub left: Option<f64>,
    pub spent: Option<f64>,
}

impl Time {
    pub fn of(item: &Facts) -> Time {
        let number = |field| match item.get(field)? {
            Fact::Number(number) => Some(*number),
            _ => None,
        };
        Time {
            original: number(ORIGINAL),
            left: number(REMAINING),
            spent: number(SPENT),
        }
    }

    fn sum(all: impl Iterator<Item = Time>) -> Time {
        let add = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => Some(a + b),
            _ => a.or(b),
        };
        all.fold(Time::default(), |sum, it| Time {
            original: add(sum.original, it.original),
            left: add(sum.left, it.left),
            spent: add(sum.spent, it.spent),
        })
    }

    /// The original estimate less what is logged and left. Below 0 it takes longer than planned.
    /// `None` without an estimate.
    pub fn accuracy(&self) -> Option<f64> {
        Some(self.original? - self.spent.unwrap_or(0.) - self.left.unwrap_or(0.))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubTasks {
    None,
    /// The ones that are in the list themselves.
    #[default]
    OfThisVersion,
    /// Also the others of the work items in the list.
    All,
}

pub struct Tracking {
    /// In the order that was asked for, with sub-tasks right after their parent. Each has only its own
    /// time.
    pub rows: Vec<Tracked>,
    /// Of the rows together.
    pub total: Time,
    /// How many work items didn't fit, because a report has at most 1,000.
    pub left_out: usize,
    /// How many rows have no original estimate.
    pub without_estimate: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tracked {
    pub id: u64,
    pub is_subtask: bool,
    pub time: Time,
    /// Only on the last sub-task of a work item that is here too: that one, and the time of it and
    /// its sub-tasks that are here.
    pub together: Option<(u64, Time)>,
}

/// Which work items come first. Sub-tasks stay with their parent, and their time counts for it here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    /// As they are in the list.
    #[default]
    List,
    LeastLeft,
    MostLeft,
}

/// Without `finished`, resolved work and resolved sub-tasks don't count.
pub fn tracking(
    items: &[u64],
    about: &Lookup,
    sub_tasks: SubTasks,
    finished: bool,
    order: Order,
) -> Tracking {
    let is_subtask = |item: &Facts| {
        let kind = item.first("issuetype").map(|kind| &*kind.id);
        let kind = kind.and_then(|kind| about.names.work_type(kind));
        kind.is_some_and(|kind| kind.is_subtask)
    };
    let counts = |item: &&Facts| finished || item.get("resolution").is_none();
    let listed: HashSet<u64> = items.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut row = |item: &Facts, is_subtask: bool| {
        let (id, time) = (item.id, Time::of(item));
        let row = Tracked {
            id,
            is_subtask,
            time,
            together: None,
        };
        seen.insert(id).then_some(row)
    };
    // Each with its sub-tasks.
    let mut groups: Vec<Vec<Tracked>> = Vec::new();
    for item in about.items(items).filter(|item| !is_subtask(item)) {
        // A finished one can still have open sub-tasks.
        let own = counts(&item).then(|| row(item, false)).flatten();
        let mut group: Vec<Tracked> = own.into_iter().collect();
        let below = about.items(about.index.children(item.id)).filter(counts);
        for child in below.filter(|child| is_subtask(child)) {
            let is_in = match sub_tasks {
                SubTasks::None => false,
                SubTasks::OfThisVersion => listed.contains(&child.id),
                SubTasks::All => true,
            };
            if is_in {
                group.extend(row(child, true));
            }
        }
        let time = Time::sum(group.iter().map(|it| it.time));
        if let [first, .., last] = &mut group[..]
            && first.id == item.id
            && time != Time::default()
        {
            last.together = Some((item.id, time));
        }
        groups.push(group);
    }
    if sub_tasks != SubTasks::None {
        // Their parent isn't in the list.
        let lone = about.items(items).filter(counts);
        let lone = lone.filter(|item| is_subtask(item));
        groups.extend(lone.map(|item| row(item, true).into_iter().collect()));
    }
    let left = |group: &Vec<Tracked>| -> f64 { group.iter().filter_map(|it| it.time.left).sum() };
    match order {
        Order::List => {}
        Order::LeastLeft => groups.sort_by(|a, b| left(a).total_cmp(&left(b))),
        Order::MostLeft => groups.sort_by(|a, b| left(b).total_cmp(&left(a))),
    }
    let mut rows: Vec<Tracked> = groups.into_iter().flatten().collect();
    let left_out = rows.len().saturating_sub(MOST);
    rows.truncate(MOST);
    Tracking {
        total: Time::sum(rows.iter().map(|row| row.time)),
        without_estimate: rows.iter().filter(|it| it.time.original.is_none()).count(),
        rows,
        left_out,
    }
}

/// What work with the same value in a field comes to.
#[derive(PartialEq)]
pub struct Load {
    pub slice: Slice,
    pub time: Time,
    /// How many of them don't say how much time is left.
    pub without_estimate: usize,
}

/// By `assignee`, `project`, `issuetype`, `fixVersions` or any other field that can be counted by.
/// Finished work isn't work any more, so that only counts when `finished` is on.
pub fn workload(items: &[u64], about: &Lookup, field: &str, finished: bool) -> Vec<Load> {
    let items = about.items(items);
    let items = items.filter(|item| finished || item.get("resolution").is_none());
    let items: Vec<u64> = items.map(|item| item.id).collect();
    let slices = by_field(&items, field, about).into_iter();
    let loads = slices.map(|slice| {
        let times = || about.items(&slice.items).map(Time::of);
        Load {
            time: Time::sum(times()),
            without_estimate: times().filter(|time| time.left.is_none()).count(),
            slice,
        }
    });
    loads.collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::reports::made::{Made, subtask};

    fn with(mut fields: Value, original: u64, left: u64, spent: u64) -> Value {
        for (field, time) in [(ORIGINAL, original), (REMAINING, left), (SPENT, spent)] {
            if time > 0 {
                fields[field] = json!(time);
            }
        }
        fields
    }

    #[test]
    fn time_reports() {
        let made = Made::new(&[
            ("1@12-01T09", with(json!({}), 100, 30, 50)),
            ("1@12-01T09", json!({})),
            ("1@12-01T09", with(subtask(1), 10, 0, 25)),
            ("1@12-01T09", with(subtask(1), 0, 7, 0)),
            ("1@12-01T09", with(subtask(9), 5, 5, 0)),
        ]);
        let look = |items: &[u64], sub_tasks| {
            let all = tracking(items, &made.lookup(), sub_tasks, true, Order::List);
            (all.rows.iter().map(|it| it.id).collect::<Vec<_>>(), all)
        };
        let version = [2, 3, 1, 5];
        let (ids, none) = look(&version, SubTasks::None);
        assert_eq!(ids, [2, 1]);
        let time = Time {
            original: Some(100.),
            left: Some(30.),
            spent: Some(50.),
        };
        assert_eq!((none.total, none.total.accuracy()), (time, Some(20.)));
        assert_eq!((none.without_estimate, none.left_out), (1, 0));
        assert_eq!(none.rows[0].time.accuracy(), None);
        let (ids, own) = look(&version, SubTasks::OfThisVersion);
        assert_eq!(ids, [2, 1, 3, 5]);
        // It took longer than planned.
        assert_eq!(own.rows[2].time.accuracy(), Some(-15.));
        assert!(own.rows[2].is_subtask);
        let (ids, all) = look(&version, SubTasks::All);
        assert_eq!(ids, [2, 1, 3, 4, 5]);
        // After the last sub-task, and not after the one whose parent isn't in the list.
        let together: Vec<_> = all.rows.iter().map(|it| it.together).collect();
        let time = Time {
            original: Some(110.),
            left: Some(37.),
            spent: Some(75.),
        };
        assert_eq!(together, [None, None, None, Some((1, time)), None]);
        assert!(none.rows.iter().all(|it| it.together.is_none()));
        let time = Time {
            original: Some(115.),
            left: Some(42.),
            spent: Some(75.),
        };
        assert_eq!(all.total, time);

        let many: Vec<(&str, Value)> = (0..1003).map(|_| ("1@12-01T09", json!({}))).collect();
        let many = Made::new(&many);
        let all = tracking(
            &many.items,
            &many.lookup(),
            SubTasks::All,
            true,
            Order::List,
        );
        assert_eq!((all.rows.len(), all.left_out), (1000, 3));
    }

    #[test]
    fn only_open_work_in_order() {
        let mut many: Vec<(&str, Value)> = (0..1001).map(|_| ("1@12-01T09", json!({}))).collect();
        many[4].1 = with(json!({}), 0, 5, 0);
        many[1000].1 = with(json!({}), 0, 9, 0);
        many.push(("2@12-01T09", with(subtask(5), 0, 100, 0)));
        many.push(("1@12-01T09", with(subtask(5), 0, 50, 0)));
        let made = Made::new(&many);
        let look = |finished, order| {
            let all = tracking(&made.items, &made.lookup(), SubTasks::All, finished, order);
            let ids: Vec<u64> = all.rows.iter().take(4).map(|it| it.id).collect();
            (ids, all.total.left)
        };
        // Sorted before the rest is left out, and a sub-task stays with its parent.
        assert_eq!(
            look(false, Order::MostLeft),
            (vec![5, 1003, 1001, 1], Some(64.))
        );
        assert_eq!(look(true, Order::MostLeft).0, [5, 1002, 1003, 1001]);
        assert_eq!(look(false, Order::LeastLeft).0, [1, 2, 3, 4]);

        let made = Made::new(&[
            ("2@12-01T09", json!({})),
            ("1@12-01T09", with(subtask(1), 0, 100, 0)),
        ]);
        let all = tracking(&[1], &made.lookup(), SubTasks::All, false, Order::List);
        assert_eq!(all.rows.iter().map(|it| it.id).collect::<Vec<_>>(), [2]);
        // Only a part of it.
        assert_eq!(all.rows[0].together, None);
    }

    #[test]
    fn workloads() {
        let of = |person: &str, version: &str, space: &str| {
            json!({"assignee": {"accountId": person, "displayName": person},
                "fixVersions": [{"id": version, "name": "x"}],
                "project": {"id": space, "key": space, "name": space}})
        };
        let made = Made::new(&[
            ("1@12-01T09", with(of("kim", "70", "1"), 0, 10, 0)),
            ("3@12-01T09", with(of("kim", "72", "2"), 0, 5, 3)),
            ("1@12-01T09", json!({})),
            ("2@12-01T09", with(of("kim", "70", "1"), 0, 100, 100)),
        ]);
        let look =
            |field: &str, finished: bool| -> Vec<(Option<String>, usize, Option<f64>, usize)> {
                let all = workload(&made.items, &made.lookup(), field, finished);
                let each = all.into_iter().map(|it| {
                    let name = it.slice.value.as_ref().map(|value| value.name.clone());
                    (name, it.slice.count(), it.time.left, it.without_estimate)
                });
                each.collect()
            };
        let named = |name: &str| Some(name.to_string());
        let unassigned = (None, 1, None, 1);
        let kim = (named("kim"), 2, Some(15.), 0);
        assert_eq!(look("assignee", false), [kim, unassigned.clone()]);
        let kim = (named("kim"), 3, Some(115.), 0);
        assert_eq!(look("assignee", true), [kim, unassigned.clone()]);
        let versions = [
            (named("1.0 (AB)"), 1, Some(10.), 0),
            (named("2.0"), 1, Some(5.), 0),
            unassigned,
        ];
        assert_eq!(look("fixVersions", false), versions);
        let spaces = [
            (named("AB"), 2, Some(10.), 1),
            (named("CD"), 1, Some(5.), 0),
        ];
        assert_eq!(look("project", false), spaces);
        assert_eq!(
            look("issuetype", false),
            [(named("Story"), 3, Some(15.), 1)]
        );
    }
}
