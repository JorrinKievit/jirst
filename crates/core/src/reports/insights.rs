//! What stands out in a sprint or on a board.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};

use super::{
    About, Measure, Missing, Stay, average, length,
    sprint::{candidates, walk},
    stays, velocity,
    work::{Reader, clean},
};
use crate::{
    board::Sprint,
    facts::{Fact, Facts, Named},
    log::Logged,
};

/// How many sprints the range goes by.
const LAST: usize = 5;
/// Work is stuck when this share of the work before it was faster.
const FASTER: f64 = 0.85;
/// Fewer than this don't say what is normal.
const LEAST: usize = 10;
const RECENT: TimeDelta = TimeDelta::days(90);
const STATUSES: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Commitment {
    pub planned: f64,
    /// What fits this team: the average of the last sprints, less and plus their standard
    /// deviation. `None` with fewer than two of them.
    pub range: Option<(f64, f64)>,
    /// The oldest first.
    pub last: Vec<LastSprint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastSprint {
    pub sprint: u64,
    pub completed: f64,
    /// What wasn't done at the end.
    pub open: f64,
}

/// What the insights of a board can't know yet.
pub fn missing(about: &About, by: &Measure) -> Missing {
    Reader::new(about, by).missing(Logged::Sprint)
}

/// The ones of `items` that are in this sprint now. A sub-task is in the one of its parent.
pub fn in_sprint(about: &About, items: &[u64], sprint: u64) -> Vec<u64> {
    let (field, sprint) = (
        about.names.sprint_field().unwrap_or_default(),
        sprint.to_string(),
    );
    let items = items.iter().filter_map(|id| about.index.item(*id));
    let items = items.filter(|item| {
        let above = super::work::is_subtask(about, item).then(|| item.parent());
        let above = above.flatten().and_then(|id| about.index.item(id));
        let holder = above.unwrap_or(item);
        holder.items(field).iter().any(|it| *it.id == *sprint)
    });
    items.map(|item| item.id).collect()
}

/// `closed` has the oldest first.
pub fn commitment(about: &About, sprint: &Sprint, closed: &[Sprint], by: &Measure) -> Commitment {
    let reader = Reader::new(about, by);
    let (id, now) = (sprint.id.to_string(), about.now);
    let closed = velocity::last(closed, LAST);
    let sprints: Vec<&Sprint> = [sprint].into_iter().chain(closed).collect();
    // All of them at once, because that goes over every work item.
    let mut items = candidates(&reader, &sprints);
    let mut own = items.remove(0);
    own.retain(|item| about.past.has(*item, &Logged::Sprint, &id, now));
    let planned = own.iter().filter_map(|item| reader.total(*item, now)).sum();
    let last = sprints[1..].iter().zip(items);
    let last: Vec<LastSprint> = last
        .map(|(sprint, items)| {
            let report = walk(&reader, sprint, &items);
            LastSprint {
                sprint: sprint.id,
                completed: report.completed,
                open: report.steps.last().map_or(0., |step| step.left),
            }
        })
        .collect();
    let range = (last.len() > 1).then(|| {
        let mean = |of: &dyn Fn(f64) -> f64| {
            average(last.iter().map(|it| of(it.completed)).sum(), last.len())
        };
        let middle = mean(&|it| it);
        let spread = mean(&|it| (it - middle).powi(2)).sqrt();
        (clean((middle - spread).max(0.)), clean(middle + spread))
    });
    Commitment {
        planned: clean(planned),
        range,
        last,
    }
}

/// The one that is used most first. Sub-tasks are part of the work above them.
pub fn work_types(about: &About, items: &[u64]) -> Vec<(Named, usize)> {
    // By name, because every team-managed space has its own "Task".
    let mut all: HashMap<&str, (Named, usize)> = HashMap::new();
    for item in items.iter().filter_map(|id| about.index.item(*id)) {
        let Some(kind) = item.first("issuetype") else {
            continue;
        };
        if super::work::is_subtask(about, item) {
            continue;
        }
        let known = about.names.work_type(&kind.id);
        let name = known.map_or(&*kind.name, |known| known.name);
        let first = || {
            let (id, name) = (kind.id.clone(), name.into());
            (Named { id, name }, 0)
        };
        all.entry(name).or_insert_with(first).1 += 1;
    }
    let mut all: Vec<_> = all.into_values().collect();
    all.sort_by(|(a, more), (b, less)| less.cmp(more).then_with(|| a.name.cmp(&b.name)));
    all
}

/// To do, in progress and done, by what Jira calls the category of a status.
pub fn progress(about: &About, items: &[u64], by: &Measure) -> [f64; 3] {
    let all = by_category(about, items, by);
    all.into_iter()
        .fold([0.; 3], |sum, (_, at, value)| add(sum, at, value))
}

/// The same per epic, the biggest first. `None` is the work without one, which comes last.
pub fn epics(about: &About, items: &[u64], by: &Measure) -> Vec<(Option<u64>, [f64; 3])> {
    let mut all: HashMap<Option<u64>, [f64; 3]> = HashMap::new();
    for (epic, at, value) in by_category(about, items, by) {
        let sums = all.entry(epic).or_default();
        *sums = add(*sums, at, value);
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by(|(a, one), (b, other)| {
        let size = |all: &[f64; 3]| all.iter().sum::<f64>();
        let bigger = size(other).total_cmp(&size(one));
        a.is_none().cmp(&b.is_none()).then(bigger).then(a.cmp(b))
    });
    all
}

fn add(mut sums: [f64; 3], at: usize, value: f64) -> [f64; 3] {
    sums[at] = clean(sums[at] + value);
    sums
}

/// Without sub-tasks: the parent of each, its category and what it is worth.
fn by_category(about: &About, items: &[u64], by: &Measure) -> Vec<(Option<u64>, usize, f64)> {
    let reader = Reader::of_progress(about, by);
    let each = items.iter().filter_map(|id| about.index.item(*id));
    let each = each.filter(|item| !super::work::is_subtask(about, item));
    let each = each.map(|item| {
        let status = about.past.status(item.id, about.now);
        let place = match status.and_then(|it| about.names.status_category(it)) {
            Some("done") => 2,
            Some("indeterminate") => 1,
            _ => 0,
        };
        (
            item.parent(),
            place,
            reader.total(item.id, about.now).unwrap_or(0.),
        )
    });
    each.collect()
}

/// A work item that needs someone.
#[derive(Clone, Debug, PartialEq)]
pub struct Attention {
    pub item: u64,
    /// How many days it is in its status, when that is long for this board.
    pub stuck: Option<f64>,
    /// The work items it waits for. They can be on another board.
    pub blocked_by: Vec<u64>,
    /// The ones that aren't in the local copy, so they can be done.
    pub blocked_by_unknown: Vec<u64>,
    pub flagged: bool,
}

/// `items` are some of the board, such as those of a sprint. The highest priority first, and then
/// what is due first. Finished work needs nobody.
pub fn attention(about: &About, items: &[u64]) -> Vec<Attention> {
    let (lookup, names) = (about.lookup(), about.names);
    // How long work was in each status before it went on.
    let mut normal: HashMap<&str, Vec<f64>> = HashMap::new();
    let mut stays_now: HashMap<u64, Stay> = HashMap::new();
    let wanted: HashSet<u64> = items.iter().copied().collect();
    for item in lookup.items(about.items) {
        let mut all = stays(&lookup, item, about.now);
        let last = all.pop();
        for Stay { status, from, to } in all {
            if let Some(to) = to.filter(|to| *to > about.now - RECENT) {
                normal.entry(status).or_default().push(length(from, to));
            }
        }
        // It is still in the last one.
        let last = last.filter(|now| wanted.contains(&item.id) && !names.is_done(now.status));
        stays_now.extend(last.map(|last| (item.id, last)));
    }
    let limits: HashMap<&str, f64> = normal
        .into_iter()
        .filter(|(_, all)| all.len() >= LEAST)
        .map(|(status, mut all)| {
            let place = (all.len() as f64 * FASTER).ceil() as usize;
            let (_, limit, _) = all.select_nth_unstable_by(place.max(1) - 1, f64::total_cmp);
            (status, *limit)
        })
        .collect();

    let is_open = |item: &Facts| {
        let status = about.past.status(item.id, about.now);
        let status = status.or_else(|| Some(&*item.first("status")?.id));
        status.is_some_and(|status| !names.is_done(status))
    };
    let mut found = Vec::new();
    for item in lookup.items(items) {
        let Some(now) = stays_now.get(&item.id) else {
            continue;
        };
        let days = length(now.from, about.now);
        let limit = limits.get(now.status);
        let stuck = limit.is_some_and(|limit| days > *limit).then_some(days);
        let blocks = item.links().iter();
        let blocks = blocks.filter(|link| !link.outward && names.is_blocks(&link.kind));
        let (mut blocked_by, mut blocked_by_unknown) = (Vec::new(), Vec::new());
        for link in blocks {
            match about.index.item(link.other) {
                Some(other) if is_open(other) => blocked_by.push(link.other),
                Some(_) => {}
                None => blocked_by_unknown.push(link.other),
            }
        }
        let one = Attention {
            item: item.id,
            stuck,
            blocked_by,
            blocked_by_unknown,
            flagged: names
                .flag_field()
                .is_some_and(|flag| item.get(flag).is_some()),
        };
        let is_blocked = !one.blocked_by.is_empty() || !one.blocked_by_unknown.is_empty();
        if one.stuck.is_some() || is_blocked || one.flagged {
            let priority = item.first("priority");
            let priority = priority.and_then(|it| names.priority_place(&it.id));
            let due = match item.get("duedate") {
                Some(Fact::Date(due)) => *due,
                _ => NaiveDate::MAX,
            };
            found.push((priority.unwrap_or(usize::MAX), due, one));
        }
    }
    found.sort_by_key(|(priority, due, one)| (*priority, *due, one.item));
    found.into_iter().map(|(.., one)| one).collect()
}

/// The five statuses that work stays in longest, with the average in days of the work items that
/// were there. All stays of one work item count together, until now. Finished work stays where it
/// is, so those statuses aren't in it.
pub fn time_in_status(about: &About, items: &[u64]) -> Vec<(String, f64)> {
    let lookup = about.lookup();
    let mut all: HashMap<&str, (f64, usize)> = HashMap::new();
    for item in lookup.items(items) {
        let mut own: HashMap<&str, f64> = HashMap::new();
        for stay in stays(&lookup, item, about.now) {
            if !about.names.is_done(stay.status) {
                let name = about.names.status_name(stay.status).unwrap_or(stay.status);
                let to: DateTime<Utc> = stay.to.unwrap_or(about.now);
                *own.entry(name).or_default() += length(stay.from, to);
            }
        }
        for (name, days) in own {
            let (sum, count) = all.entry(name).or_default();
            (*sum, *count) = (*sum + days, *count + 1);
        }
    }
    let each = all.into_iter();
    let each = each.map(|(name, (sum, count))| (name.to_string(), average(sum, count)));
    let mut all: Vec<_> = each.collect();
    all.sort_by(|(a, short), (b, long)| long.total_cmp(short).then_with(|| a.cmp(b)));
    all.truncate(STATUSES);
    all
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::board::{Answers, BoardView, Filters, Subtasks};
    use crate::reports::filtered;
    use crate::reports::made::{FLAG, Made, POINTS, a_sprint, at, child, subtask};

    fn points() -> Measure {
        Measure::Number(POINTS.into())
    }

    #[test]
    fn insight_numbers() {
        // One work item is done in each of five sprints: 2, 4, 4, 4 and 6 points.
        let day = |day: u64| format!("12-{day:02}T09");
        let sprints: Vec<Sprint> = (1..=5)
            .map(|id| a_sprint(id, &day(id), &day(id + 1), Some(&day(id + 1))))
            .collect();
        let moves = [2, 4, 4, 4, 6].iter().zip(1..).map(|(points, id)| {
            format!("1@11-20T09 points={points}@11-20T09 sprint={id}@11-21T09 2@12-{id:02}T15")
        });
        let mut all: Vec<String> = moves.collect();
        all.push("1@11-20T09 points=3@11-20T09 sprint=5@11-21T09 sprint=5,9@12-07T09".into());
        all.push("1@11-20T09 points=4@11-20T09 sprint=9@12-08T09".into());
        let items: Vec<_> = all.iter().map(|it| (&**it, json!({}))).collect();
        let made = Made::new(&items);
        let next = Sprint {
            start: None,
            active: false,
            ..a_sprint(9, "12-25T09", "12-30T09", None)
        };
        let look = |closed: &[Sprint]| commitment(&made.about(), &next, closed, &points());
        let found = look(&sprints);
        assert_eq!(found.planned, 7.);
        // The deviation of 2, 4, 4, 4 and 6 is the root of 8 / 5.
        assert_eq!(found.range, Some((2.735089, 5.264911)));
        let last = LastSprint {
            sprint: 5,
            completed: 6.,
            open: 3.,
        };
        assert_eq!((found.last.len(), found.last[4]), (5, last));
        assert_eq!((look(&sprints[..1]).range, look(&[]).range), (None, None));
        assert_eq!(look(&sprints[..2]).range, Some((2., 4.)));
        // Only the last five count.
        let mut six = sprints.clone();
        six.insert(0, a_sprint(30, "11-01T09", "11-02T09", Some("11-02T09")));
        assert_eq!(look(&six), found);
    }

    #[test]
    fn attention_first_things_first() {
        // Ten were in "Doing" for 1 to 10 days. 85% of them took at most 9.
        let mut items: Vec<(String, Value)> = (1..=10)
            .map(|days| (format!("3@12-01T09 2@12-{:02}T09", days + 1), json!({})))
            .collect();
        let low = json!({"priority": {"id": "4", "name": "x"}});
        items.push(("1@12-01T09 3@12-15T09".into(), low.clone()));
        items.push(("1@12-01T09 3@12-15T12:01".into(), low));
        let high = |due: &str, more: Value| {
            let mut all = json!({"priority": {"id": "3", "name": "x"}, "duedate": due});
            all.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            all
        };
        let link = |kind: &str, end: &str, other: u64| json!({"id": "1", "type": {"id": kind}, end: {"id": other.to_string()}});
        let links = [
            link("1", "inwardIssue", 11),
            // Done, the other way around, and only related.
            link("1", "inwardIssue", 1),
            link("1", "outwardIssue", 12),
            link("2", "inwardIssue", 12),
            // Done in a status that isn't in the last column, and one that isn't here.
            link("1", "inwardIssue", 16),
            link("1", "inwardIssue", 999),
        ];
        items.push((
            "1@12-20T09".into(),
            high("2026-12-31", json!({"issuelinks": links})),
        ));
        let flag = json!({FLAG: [{"id": "1", "value": "Impediment"}]});
        items.push(("1@12-20T09".into(), high("2026-12-30", flag.clone())));
        items.push(("1@12-20T09 2@12-21T09".into(), high("2026-12-29", flag)));
        items.push(("5@12-01T09".into(), json!({})));
        // Too long ago to say what is normal.
        items.extend(vec![("3@07-01T09 2@08-20T09".into(), json!({})); 10]);
        let items: Vec<_> = items.iter().map(|(a, b)| (&**a, b.clone())).collect();
        let made = Made::new(&items);
        let found = attention(&made.about(), &made.items);
        let order: Vec<u64> = found.iter().map(|it| it.item).collect();
        assert_eq!(order, [14, 13, 11]);
        assert!(found[0].flagged && found[0].stuck.is_none());
        assert_eq!(found[1].blocked_by, [11]);
        assert_eq!(found[1].blocked_by_unknown, [999]);
        assert_eq!(found[2].stuck, Some(9.125));

        // Nine don't say what is normal.
        let nine = Made::new(&items[1..12]);
        assert_eq!(attention(&nine.about(), &nine.items), []);
    }

    #[test]
    fn sprint_and_filters() {
        let label = |of: Option<u64>, name: &str| {
            let mut fields = of.map_or(json!({}), subtask);
            fields["labels"] = json!([name]);
            fields
        };
        let made = Made::new(&[
            ("1@12-01T09 sprint=21@12-02T09", label(None, "a")),
            // The sprint of its parent counts.
            ("1@12-01T09", label(Some(1), "b")),
            ("1@12-01T09 sprint=20,21@12-02T09", label(None, "b")),
            ("1@12-01T09 sprint=20@12-02T09", label(None, "c")),
            ("1@12-01T09", label(Some(4), "a")),
        ]);
        let about = made.about();
        assert_eq!(in_sprint(&about, &made.items, 21), [1, 2, 3]);
        assert_eq!(in_sprint(&about, &[2, 4], 21), [2]);
        let left = |labels: &[&str], subtasks| {
            let labels = labels.iter().map(|it| Some(it.to_string())).collect();
            let filters = Filters {
                labels,
                // It says which sprint, and not which work.
                sprints: vec![20],
                ..Filters::default()
            };
            let view = BoardView {
                filters,
                subtasks,
                ..BoardView::default()
            };
            let answers = Answers::default();
            let (index, names) = (&made.index, &made.names);
            let items = [1, 2, 3, 4, 5, 999];
            filtered(
                &items,
                &made.settings,
                &view,
                index,
                names,
                &answers,
                made.now,
            )
        };
        assert_eq!(left(&[], None), [1, 2, 3, 4, 5, 999]);
        assert_eq!(left(&["a"], None), [1, 2, 4, 5, 999]);
        assert_eq!(left(&["b"], None), [1, 2, 3, 999]);
        assert_eq!(left(&["b"], Some(Subtasks::AsCards)), [2, 3, 999]);
    }

    #[test]
    fn by_category_type_and_time() {
        let mut bug = child(1);
        bug["issuetype"] = json!({"id": SUB, "name": "Bug"});
        let made = Made::new(&[
            ("1@12-01T09", json!({})),
            (
                "1@12-01T09 points=1@12-01T09 3@12-03T09 1@12-04T09",
                child(1),
            ),
            ("3@12-22T12 points=2@12-22T12", bug),
            // Done in a status without a column.
            ("5@12-01T09 points=4@12-01T09", child(1)),
            ("1@12-01T09 points=9@12-01T09", subtask(2)),
            ("6@12-24T12 points=8@12-24T12", json!({})),
        ]);
        let about = made.about();
        assert_eq!(progress(&about, &made.items, &points()), [9., 2., 4.]);
        assert_eq!(progress(&about, &made.items, &Measure::Items), [3., 1., 1.]);
        let expected = [(Some(1), [1., 2., 4.]), (None, [8., 0., 0.])];
        assert_eq!(epics(&about, &made.items, &points()), expected);

        // The time of a sub-task counts for its story.
        let timed = Made::new(&[
            ("3@12-01T09 original=1@12-01T09", child(9)),
            ("1@12-01T09 original=4@12-01T09", subtask(1)),
        ]);
        let about_time = timed.about();
        let hours = [0., 5. * 3600., 0.];
        let by = Measure::TimeLeft;
        assert_eq!(progress(&about_time, &timed.items, &by), hours);
        assert_eq!(epics(&about_time, &timed.items, &by), [(Some(9), hours)]);

        let types = work_types(&about, &made.items);
        let types: Vec<_> = types
            .iter()
            .map(|(it, count)| (&*it.name, *count))
            .collect();
        assert_eq!(types, [("Story", 4), ("Bug", 1)]);

        // "To Do": 23.125, 2 + 20.125 and 23.125 days. "Doing": 1 and 2 days.
        let days = time_in_status(&about, &made.items);
        assert_eq!(days[0].0, "To Do");
        assert!((days[0].1 - 68.375 / 3.).abs() < 1e-9);
        assert_eq!(days[1..], [("Doing".into(), 1.5), ("Ideas".into(), 0.)]);
        assert_eq!(made.now, at("12-24T12"));
    }

    /// A work type that isn't in the list of the site any more.
    const SUB: &str = "99";
}
