//! What happened in a sprint, for the burndown and burnup charts and the sprint report.

use std::ops::Range;

use chrono::{DateTime, SubsecRound, TimeDelta, Utc};

use super::{
    About, Measure, Missing,
    work::{Reader, clean, sum},
};
use crate::{
    board::Sprint,
    log::{Logged, ids_in},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SprintReport {
    /// The oldest first. Empty for a sprint that hasn't started.
    pub steps: Vec<Step>,
    /// Empty when nothing was left at the start.
    pub guideline: Vec<(DateTime<Utc>, f64)>,
    /// Days without work.
    pub off: Vec<Range<DateTime<Utc>>>,
    /// Everything in the sprint when it started, also what was done by then.
    pub committed: f64,
    pub completed: f64,
    /// With time left: the time that was logged since the start.
    pub spent: Option<Vec<(DateTime<Utc>, f64)>>,
    pub done: Vec<Row>,
    pub open: Vec<Row>,
    /// Finished before the sprint started, or before it came into the sprint.
    pub outside: Vec<Row>,
    pub removed: Vec<Row>,
    pub missing: Missing,
}

/// Something that changed. `left` is always `scope` less `done`.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub at: DateTime<Utc>,
    pub items: Vec<u64>,
    pub what: What,
    /// How much more or less is left than in the step before.
    pub change: f64,
    pub left: f64,
    pub scope: f64,
    pub done: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Started,
    Added,
    Removed,
    Done,
    Reopened,
    Estimate {
        from: Option<f64>,
        to: Option<f64>,
    },
    TimeLogged,
    /// The sprint ended. The items are the ones that weren't done.
    Completed,
    /// The same for a sprint that is still running.
    Now,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: u64,
    /// The id of its status at the end, or when it was removed. Empty when that isn't known.
    pub status: String,
    /// Its estimate at the start, or when it was added.
    pub before: Option<f64>,
    /// The same at the end, or when it was removed.
    pub after: Option<f64>,
    pub added_later: bool,
}

/// `sprint` is active or closed.
pub fn sprint(about: &About, sprint: &Sprint, by: &Measure) -> SprintReport {
    let reader = Reader::new(about, by);
    let items = candidates(&reader, &[sprint]).remove(0);
    let mut report = walk(&reader, sprint, &items);
    report.missing = reader.missing(Logged::Sprint);
    report
}

/// The work items that were ever in each of these sprints.
pub(super) fn candidates(reader: &Reader, sprints: &[&Sprint]) -> Vec<Vec<u64>> {
    let about = reader.about;
    let ids: Vec<String> = sprints.iter().map(|it| it.id.to_string()).collect();
    let mut all = vec![Vec::new(); ids.len()];
    let field = about.names.sprint_field().unwrap_or_default();
    for item in reader.items() {
        let changes = about.past.changes(item.id);
        let changes = changes.filter(|it| it.field == Logged::Sprint);
        let lists = changes.flat_map(|it| [it.from.as_deref(), it.to.as_deref()]);
        let now = item.items(field).iter().map(|it| &*it.id);
        for id in lists.flat_map(ids_in).chain(now) {
            for (own, all) in ids.iter().zip(&mut all) {
                if own == id && all.last() != Some(&item.id) {
                    all.push(item.id);
                }
            }
        }
    }
    all
}

/// The last moment that counts as before the start. Jira writes the start without milliseconds,
/// and puts the work into the sprint right after it.
pub(super) fn before(start: DateTime<Utc>) -> DateTime<Utc> {
    start.trunc_subsecs(0) + TimeDelta::milliseconds(999)
}

/// A work item in the sprint, or one of its sub-tasks.
struct Part {
    id: u64,
    value: Option<f64>,
    /// How much of it went away by logging time, which is work that is done.
    burned: f64,
    spent: f64,
    /// Only of a sub-task, as is `outside`.
    is_done: bool,
    outside: bool,
}

struct Item {
    parts: Vec<Part>,
    is_in: bool,
    is_done: bool,
    /// It was done when it came into the sprint, and nobody reopened it since.
    outside: bool,
    /// It was finished in this sprint. Leaving and coming back doesn't change that.
    done_here: bool,
}

impl Item {
    /// What is left of it, and its part of the scope.
    fn counts(&self) -> (f64, f64) {
        let (mut left, mut scope) = (0., 0.);
        if self.is_in && !self.outside {
            for part in self.parts.iter().filter(|part| !part.outside) {
                let value = part.value.unwrap_or_default();
                scope += value + part.burned;
                if !self.is_done && !part.is_done {
                    left += value;
                }
            }
        }
        (left, scope)
    }

    fn enter(&mut self) {
        self.is_in = true;
        if self.done_here {
            return;
        }
        self.outside = self.is_done;
        for part in &mut self.parts {
            (part.burned, part.outside) = (0., part.is_done);
        }
    }

    fn value(&self) -> Option<f64> {
        sum(self.parts.iter().map(|part| part.value))
    }
}

/// A step before it is known what the others add up to.
struct Change {
    at: DateTime<Utc>,
    item: u64,
    what: What,
    left: f64,
    scope: f64,
}

/// `items` are from [`candidates`]. Doesn't look at what is missing.
pub(super) fn walk(reader: &Reader, sprint: &Sprint, items: &[u64]) -> SprintReport {
    let about = reader.about;
    let (past, now) = (about.past, about.now);
    let Some(start) = sprint.start.filter(|start| *start <= now) else {
        return SprintReport::default();
    };
    let end = sprint.completed.unwrap_or(now).min(now).max(start);
    let first = before(start).min(end);
    let id = sprint.id.to_string();
    let is_in = |item, at| past.has(item, &Logged::Sprint, &id, at);
    let by_time = reader.by_time_left();
    let spent = |item, at| {
        let spent = by_time.then(|| past.number(item, &Logged::TimeSpent, at));
        spent.flatten().unwrap_or(0.)
    };

    let mut report = SprintReport::default();
    let (mut changes, mut logged) = (Vec::new(), Vec::new());
    let (mut at_start, mut left) = (Vec::new(), 0.);
    for &item in items {
        let mut one = Item {
            parts: reader
                .parts(item)
                .map(|id| Part {
                    id,
                    value: reader.value(id, first),
                    burned: 0.,
                    spent: spent(id, first),
                    is_done: id != item && reader.is_done(id, first),
                    outside: false,
                })
                .collect(),
            is_in: false,
            is_done: reader.is_done(item, first),
            outside: false,
            done_here: false,
        };
        let row = |one: &Item, at| Row {
            id: item,
            status: past.status(item, at).unwrap_or_default().into(),
            before: one.value(),
            after: one.value(),
            added_later: at > first,
        };
        let mut seen = None;
        if is_in(item, first) {
            one.enter();
            seen = Some(row(&one, first));
            report.committed += one.value().unwrap_or(0.);
            left += one.counts().0;
            if !one.is_done {
                at_start.push(item);
            }
        }
        let mut counted = one.counts();
        for at in reader.moments(reader.parts(item)) {
            if at <= first || at > end {
                continue;
            }
            let mut add = |one: &Item, item, what| {
                let counts = one.counts();
                let (left, scope) = (counts.0 - counted.0, counts.1 - counted.1);
                counted = counts;
                // Finished work isn't a step until someone reopens it.
                if one.outside {
                    return;
                }
                changes.push(Change {
                    at,
                    item,
                    what,
                    left,
                    scope,
                });
            };
            for n in 0..one.parts.len() {
                let part = &mut one.parts[n];
                let (id, from, to) = (part.id, part.value, reader.value(part.id, at));
                let more = spent(id, at) - part.spent;
                part.spent += more;
                part.value = to;
                if more != 0. && one.is_in {
                    logged.push((at, more));
                    let gone = from.unwrap_or(0.) - to.unwrap_or(0.);
                    let part = &mut one.parts[n];
                    part.burned = (part.burned + gone).max(0.);
                    add(&one, id, What::TimeLogged);
                } else if from != to && one.is_in {
                    let is_new = past.created(id) == Some(at);
                    let what = match is_new {
                        true => What::Added,
                        false => What::Estimate { from, to },
                    };
                    add(&one, id, what);
                }
                let part = &mut one.parts[n];
                let is_done = id != item && reader.is_done(id, at);
                if part.is_done != is_done {
                    part.is_done = is_done;
                    part.outside &= is_done;
                    if one.is_in && !one.is_done {
                        let what = if is_done { What::Done } else { What::Reopened };
                        add(&one, id, what);
                    }
                }
            }
            let is_done = reader.is_done(item, at);
            if one.is_done != is_done {
                one.is_done = is_done;
                one.outside &= is_done;
                one.done_here = is_done && one.is_in;
                if one.is_in {
                    let what = if is_done { What::Done } else { What::Reopened };
                    add(&one, item, what);
                }
            }
            match (one.is_in, is_in(item, at)) {
                (false, true) => {
                    one.enter();
                    seen.get_or_insert_with(|| row(&one, at));
                    add(&one, item, What::Added);
                }
                (true, false) => {
                    if let Some(seen) = &mut seen {
                        let last = row(&one, at);
                        (seen.status, seen.after) = (last.status, last.after);
                    }
                    one.is_in = false;
                    add(&one, item, What::Removed);
                }
                _ => {}
            }
        }
        let Some(mut seen) = seen else { continue };
        let list = if !one.is_in {
            &mut report.removed
        } else {
            let last = row(&one, end);
            (seen.status, seen.after) = (last.status, last.after);
            match one.is_done {
                _ if one.outside => &mut report.outside,
                true => &mut report.done,
                false => &mut report.open,
            }
        };
        list.push(seen);
    }

    // The ones of one work item at the same moment stay in their order.
    changes.sort_by_key(|it| (it.at, it.item));
    left = clean(left);
    report.steps.push(Step {
        at: start,
        items: at_start,
        what: What::Started,
        change: left,
        left,
        scope: left,
        done: 0.,
    });
    let mut scope = left;
    for change in changes {
        let before = left;
        left = clean(left + change.left);
        scope = clean(scope + change.scope);
        report.steps.push(Step {
            at: change.at,
            items: vec![change.item],
            what: change.what,
            change: clean(left - before),
            left,
            scope,
            done: clean(scope - left),
        });
    }
    report.steps.push(Step {
        at: end,
        items: report.open.iter().map(|row| row.id).collect(),
        what: match sprint.completed {
            Some(_) => What::Completed,
            None => What::Now,
        },
        change: 0.,
        left,
        scope,
        done: clean(scope - left),
    });
    report.committed = clean(report.committed);
    report.completed = clean(scope - left);
    if by_time {
        logged.sort_by_key(|(at, _)| *at);
        let mut total = 0.;
        let mut line = vec![(start, 0.)];
        for (at, more) in logged {
            total += more;
            line.push((at, total));
        }
        line.push((end, total));
        report.spent = Some(line);
    }
    let planned = sprint.end.unwrap_or(end).max(start);
    report.off = about.days.off_in(&(start..planned.max(end)));
    report.guideline = guideline(about, start..planned, end, report.steps[0].left);
    report
}

/// From all the work to none on the last day, and flat on days off.
fn guideline(
    about: &About,
    over: Range<DateTime<Utc>>,
    end: DateTime<Utc>,
    from: f64,
) -> Vec<(DateTime<Utc>, f64)> {
    if from <= 0. || over.is_empty() {
        return Vec::new();
    }
    let length = |it: &Range<DateTime<Utc>>| (it.end - it.start).num_milliseconds() as f64;
    let mut off = about.days.off_in(&over);
    let mut work = length(&over) - off.iter().map(length).sum::<f64>();
    if work <= 0. {
        // Nobody works in this sprint, so there is nothing to be flat next to.
        (off, work) = (Vec::new(), length(&over));
    }
    let mut line = vec![(over.start, from)];
    let (mut since, mut left) = (over.start, from);
    for day in off {
        left -= length(&(since..day.start)) / work * from;
        line.extend([(day.start, clean(left)), (day.end, clean(left))]);
        since = day.end;
    }
    line.push((over.end, 0.));
    if end > over.end {
        line.push((end, 0.));
    }
    line.dedup();
    line
}

#[cfg(test)]
mod tests {
    use chrono::Weekday;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        board::Column,
        facts::Index,
        jql::Names,
        log::{Past, tests::brpa},
        reports::{
            Days,
            made::{Made, POINTS, a_sprint, at, subtask},
        },
    };

    const START: &str = "12-07T09";
    const END: &str = "12-21T09";

    fn points() -> Measure {
        Measure::Number(POINTS.into())
    }

    fn closed() -> Sprint {
        a_sprint(21, START, END, Some(END))
    }

    fn of(moves: &[&str]) -> Made {
        let items: Vec<_> = moves.iter().map(|it| (*it, json!({}))).collect();
        Made::new(&items)
    }

    /// Such as `12-08T10:00 1 Done -3 = 5 of 8`, without the first and the last step.
    fn middle(report: &SprintReport) -> Vec<String> {
        let steps = &report.steps[1..report.steps.len() - 1];
        steps.iter().map(show).collect()
    }

    fn show(step: &Step) -> String {
        let what = match step.what {
            What::Estimate { from, to } => {
                let text = |it: Option<f64>| it.map_or("None".into(), |it| it.to_string());
                format!("{} to {}", text(from), text(to))
            }
            what => format!("{what:?}"),
        };
        let (at, items) = (step.at.format("%m-%dT%H:%M"), &step.items);
        let items: Vec<_> = items.iter().map(u64::to_string).collect();
        let (change, left, scope) = (step.change, step.left, step.scope);
        format!(
            "{at} {} {what} {change} = {left} of {scope}",
            items.join(",")
        )
    }

    fn ids(rows: &[Row]) -> Vec<u64> {
        rows.iter().map(|row| row.id).collect()
    }

    /// The ids of what is done, open, outside and removed.
    fn lists(report: &SprintReport) -> [Vec<u64>; 4] {
        [&report.done, &report.open, &report.outside, &report.removed].map(|it| ids(it))
    }

    #[test]
    fn sprint_21() {
        let site = brpa();
        let index = Index::load(&site.store).unwrap();
        let items: Vec<u64> = (10239..=10246).collect();
        let made = of(&["1@12-01T09"]);
        let mut settings = made.settings.clone();
        let columns = settings.columns.iter_mut();
        for (column, status) in columns.zip(["10006", "3", "10004"]) {
            column.statuses = vec![status.into()];
        }
        let time = |text: &str| Some(text.parse().unwrap());
        let sprint_21 = Sprint {
            start: time("2026-12-24T21:39:06Z"),
            end: time("2027-01-07T21:39:06Z"),
            completed: time("2026-12-24T21:39:18.144Z"),
            ..closed()
        };
        let about = About {
            settings: &settings,
            items: &items,
            past: &Past::load(&site.store, &index, &items).unwrap(),
            index: &index,
            names: &Names::load(&site.store, "me").unwrap(),
            days: &made.days,
            now: "2026-12-25T12:00:00Z".parse().unwrap(),
        };
        let measure = Measure::Number("customfield_10041".into());
        let report = sprint(&about, &sprint_21, &measure);
        assert_eq!((report.committed, report.completed), (10., 3.));
        assert_eq!(report.missing, Missing::default());
        let row = |id, status: &str, before, after, added_later| Row {
            id,
            status: status.into(),
            before,
            after,
            added_later,
        };
        assert_eq!(
            report.done,
            [row(10240, "10004", Some(3.), Some(3.), false)]
        );
        let open = [
            row(10243, "3", None, None, false),
            // Jira hides the estimate of this bug, and its sprint report leaves it out.
            row(10244, "10006", None, None, true),
        ];
        assert_eq!(report.open, open);
        let removed = [
            row(10241, "10006", Some(5.), Some(8.), false),
            row(10242, "10006", Some(2.), Some(2.), false),
        ];
        assert_eq!(report.removed, removed);
        assert_eq!(report.outside, []);
        let steps: Vec<_> = report.steps.iter().map(show).collect();
        let minute = "12-24T21:39";
        let expected = [
            "10240,10241,10242,10243 Started 10 = 10 of 10",
            "10240 Done -3 = 7 of 10",
            "10241 5 to 8 3 = 10 of 13",
            "10242 Removed -2 = 8 of 11",
            "10244 Added 0 = 8 of 11",
            "10243 Done 0 = 8 of 11",
            "10243 Reopened 0 = 8 of 11",
            "10241 Removed -8 = 0 of 3",
            "10243,10244 Completed 0 = 0 of 3",
        ];
        assert_eq!(steps, expected.map(|it| format!("{minute} {it}")));
    }

    #[test]
    fn steps_add_up() {
        // A small generator, so a failure comes back.
        let mut seed = 7u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        let mut all: Vec<String> = Vec::new();
        for id in 1..=1_000u64 {
            for _ in 0..4 {
                let mut day = 1 + next(12);
                let mut moves = format!("1@12-{day:02}T{:02}", 8 + next(4));
                for _ in 0..next(9) {
                    day = (day + next(5)).min(23);
                    let time = format!("12-{day:02}T{:02}:{:02}", 12 + next(11), next(60));
                    let what = match next(6) {
                        0 | 1 => format!("sprint={id}"),
                        2 => "sprint=".into(),
                        3 => format!("points={}", next(80) as f64 / 10.),
                        4 => "2".into(),
                        _ => ["1", "3", "6"][next(3) as usize].into(),
                    };
                    moves += &format!(" {what}@{time}");
                }
                all.push(moves);
            }
        }
        let all: Vec<&str> = all.iter().map(|it| &**it).collect();
        let made = of(&all);
        let sprints: Vec<Sprint> = (1..=1_000)
            .map(|id| a_sprint(id, START, END, Some(END)))
            .collect();
        let about = made.about();
        let reader = Reader::new(&about, &points());
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let mut seen = 0;
        let all: Vec<&Sprint> = sprints.iter().collect();
        for (sprint, items) in all.iter().zip(candidates(&reader, &all)) {
            let report = walk(&reader, sprint, &items);
            let id = sprint.id;
            let mut before = 0.;
            for step in &report.steps {
                assert!(
                    near(step.left, before + step.change),
                    "{id}: {}",
                    show(step)
                );
                assert!(
                    near(step.left, step.scope - step.done),
                    "{id}: {}",
                    show(step)
                );
                before = step.left;
            }
            let sum = |rows: &[Row]| rows.iter().filter_map(|row| row.after).sum::<f64>();
            assert!(near(sum(&report.open), before), "{id}");
            assert!(near(sum(&report.done), report.completed), "{id}");
            assert!(report.steps.is_sorted_by_key(|step| step.at));
            seen += report.steps.len() - 2;
        }
        assert!(seen > 2_000, "{seen}");
    }

    #[test]
    fn starts_as_one_step() {
        let made = of(&[
            "1@12-01T09 points=3@12-01T09 sprint=21@12-02T09",
            "1@12-01T09 points=2@12-01T09 sprint=21@12-07T09",
            "1@12-01T09 points=8@12-01T09 sprint=21@12-07T09:01",
            "1@12-01T09 points=1@12-01T09",
        ]);
        let report = sprint(&made.about(), &closed(), &points());
        assert_eq!(show(&report.steps[0]), "12-07T09:00 1,2 Started 5 = 5 of 5");
        assert_eq!(report.committed, 5.);
        assert_eq!(middle(&report), ["12-07T09:01 3 Added 8 = 13 of 13"]);
        // One that nobody started.
        let future = Sprint {
            start: None,
            ..closed()
        };
        let report = sprint(&made.about(), &future, &points());
        assert_eq!((report.steps.len(), report.guideline.len()), (0, 0));
    }

    #[test]
    fn finished_outside() {
        let made = of(&[
            "1@12-01T09 points=3@12-01T09 sprint=21@12-02T09 2@12-03T09",
            "1@12-01T09 points=5@12-01T09 2@12-08T09 sprint=21@12-09T09",
            "1@12-01T09 points=2@12-01T09 sprint=21@12-02T09 2@12-03T09 3@12-10T09",
            "1@12-01T09 points=1@12-01T09 sprint=21@12-02T09",
        ]);
        let report = sprint(&made.about(), &closed(), &points());
        assert_eq!(lists(&report), [vec![], vec![3, 4], vec![1, 2], vec![]]);
        assert_eq!((report.committed, report.completed), (6., 0.));
        assert_eq!(show(&report.steps[0]), "12-07T09:00 4 Started 1 = 1 of 1");
        assert_eq!(middle(&report), ["12-10T09:00 3 Reopened 2 = 3 of 3"]);
        let star: Vec<_> = report.outside.iter().map(|it| it.added_later).collect();
        assert_eq!(star, [false, true]);
    }

    #[test]
    fn ends_at_completion() {
        let moves = [
            "1@12-01T09 points=3@12-01T09 sprint=21@12-02T09 sprint=21,22@12-22T09 2@12-23T09",
            "1@12-01T09 points=2@12-01T09 sprint=21@12-02T09 sprint=22@12-21T08:59",
            "1@12-01T09 points=1@12-01T09 sprint=21@12-02T09 2@12-08T09 1@12-22T09 points=9@12-23T09",
        ];
        let report = sprint(&of(&moves).about(), &closed(), &points());
        assert_eq!(lists(&report), [vec![3], vec![1], vec![], vec![2]]);
        let steps = [
            "12-08T09:00 3 Done -1 = 5 of 6",
            "12-21T08:59 2 Removed -2 = 3 of 4",
        ];
        assert_eq!(middle(&report), steps);
        let last = show(report.steps.last().unwrap());
        assert_eq!(last, "12-21T09:00 1 Completed 0 = 3 of 4");
        assert_eq!((report.done[0].after, report.completed), (Some(1.), 1.));
    }

    #[test]
    fn created_in_the_sprint() {
        let made = of(&["1@12-09T10 points=3@12-09T10 sprint=21@12-09T10"]);
        let report = sprint(&made.about(), &closed(), &points());
        assert_eq!(middle(&report), ["12-09T10:00 1 Added 3 = 3 of 3"]);
        assert!(report.open[0].added_later && report.committed == 0.);
        assert_eq!(report.guideline, []);
    }

    #[test]
    fn out_and_in_again() {
        let made = of(&[
            "1@12-01T09 points=3@12-01T09 sprint=21@12-02T09 sprint=@12-08T09 points=5@12-09T09 \
             sprint=21@12-10T09 2@12-11T09",
        ]);
        let report = sprint(&made.about(), &closed(), &points());
        let steps = [
            "12-08T09:00 1 Removed -3 = 0 of 0",
            "12-10T09:00 1 Added 5 = 5 of 5",
            "12-11T09:00 1 Done -5 = 0 of 5",
        ];
        assert_eq!(middle(&report), steps);
        assert_eq!(lists(&report), [vec![1], vec![], vec![], vec![]]);
        let row = &report.done[0];
        assert_eq!((row.before, row.after), (Some(3.), Some(5.)));
        assert!(!row.added_later);

        // Finished in the sprint before it left.
        let made = of(&[
            "1@12-01T09 points=3@12-01T09 sprint=21@12-02T09 2@12-08T09 sprint=@12-09T09 \
             sprint=21@12-10T09",
        ]);
        let report = sprint(&made.about(), &closed(), &points());
        assert_eq!(lists(&report), [vec![1], vec![], vec![], vec![]]);
        assert_eq!(report.completed, 3.);
        assert_eq!(middle(&report)[2], "12-10T09:00 1 Added 0 = 0 of 3");
        // By time left it is worth what it was before it left.
        let made = Made::new(&[
            (
                "1@12-01T09 left=4@12-01T09 sprint=21@12-02T09 left=0@12-08T09 spent=4@12-08T09 \
                 2@12-08T10 sprint=@12-09T09 sprint=21@12-10T09",
                json!({}),
            ),
            ("1@12-01T09 left=2@12-01T09 2@12-08T09", subtask(1)),
        ]);
        let report = sprint(&made.about(), &closed(), &Measure::TimeLeft);
        assert_eq!(lists(&report), [vec![1], vec![], vec![], vec![]]);
        assert_eq!(report.completed, 6. * 3600.);
    }

    #[test]
    fn last_column_is_done() {
        // "Done", "Released", a done status in another column, and one without a column.
        let done = |status: &str| format!("1@12-01T09 sprint=21@12-02T09 {status}@12-08T09");
        let moves = ["2", "4", "5", "6"].map(done);
        let mut made = of(&moves.each_ref().map(|it| &**it));
        let column = |statuses: &[&str]| Column {
            name: "x".into(),
            statuses: statuses.iter().map(|it| it.to_string()).collect(),
            min: None,
            max: None,
        };
        made.settings.columns = vec![column(&["1", "5"]), column(&["2", "4"]), column(&[])];
        let report = sprint(&made.about(), &closed(), &Measure::Items);
        assert_eq!(lists(&report), [vec![1, 2], vec![3, 4], vec![], vec![]]);
        assert_eq!((report.committed, report.completed), (4., 2.));
    }

    #[test]
    fn sub_tasks() {
        let none = || json!({});
        let items: [(&str, Value); 4] = [
            (
                "1@12-01T09 points=3@12-01T09 left=4@12-01T09 sprint=21@12-02T09 \
                 left=3@12-08T09 spent=1@12-08T09 2@12-12T09",
                none(),
            ),
            (
                "1@12-01T09 points=9@12-01T09 left=2@12-01T09 left=1@12-09T09 2@12-10T09",
                subtask(1),
            ),
            ("1@12-11T09 left=5@12-11T09", subtask(1)),
            ("1@12-01T09 left=7@12-01T09", none()),
        ];
        let made = Made::new(&items);
        let about = made.about();
        for (by, all) in [(points(), 3.), (Measure::Items, 1.)] {
            let report = sprint(&about, &closed(), &by);
            assert_eq!((report.committed, report.completed), (all, all));
            assert_eq!(lists(&report), [vec![1], vec![], vec![], vec![]]);
            assert_eq!((middle(&report).len(), report.spent), (1, None));
        }
        let report = sprint(&about, &closed(), &Measure::TimeLeft);
        let hours = |number: f64| (number * 3600.) as i64;
        let steps: Vec<_> = report
            .steps
            .iter()
            .map(|it| (&*it.items, it.left, it.scope))
            .collect();
        let expected: [(&[u64], i64, i64); 7] = [
            (&[1], hours(6.), hours(6.)),
            // Logging time is work that is done, and another estimate is less work.
            (&[1], hours(5.), hours(6.)),
            (&[2], hours(4.), hours(5.)),
            (&[2], hours(3.), hours(5.)),
            (&[3], hours(8.), hours(10.)),
            (&[1], hours(0.), hours(10.)),
            (&[], hours(0.), hours(10.)),
        ];
        let steps: Vec<_> = steps
            .into_iter()
            .map(|(items, left, scope)| (items, left as i64, scope as i64))
            .collect();
        assert_eq!(steps, expected);
        assert_eq!(report.steps[1].what, What::TimeLogged);
        assert_eq!(report.steps[4].what, What::Added);
        let spent = [(at(START), 0.), (at("12-08T09"), 3600.), (at(END), 3600.)];
        assert_eq!(report.spent, Some(spent.into()));
    }

    #[test]
    fn guideline() {
        let mut made = of(&["1@12-01T09 points=10@12-01T09 sprint=21@12-02T09"]);
        let line =
            |made: &Made, sprint_21: &Sprint| sprint(&made.about(), sprint_21, &points()).guideline;
        assert_eq!(line(&made, &closed()), [(at(START), 10.), (at(END), 0.)]);
        // Ten days of work, and a weekend in the middle and at the end. The account is in Amsterdam.
        made.days = Days {
            zone: chrono_tz::Europe::Amsterdam,
            off: vec![Weekday::Sat, Weekday::Sun],
        };
        let report = sprint(&made.about(), &closed(), &points());
        assert_eq!(report.off.len(), 2);
        let line_in_days = line(&made, &closed());
        let (first, next) = (line_in_days[1], line_in_days[2]);
        assert_eq!((first.0, next.0), (at("12-11T23"), at("12-13T23")));
        assert_eq!((first.1, next.1), (5.416667, 5.416667));
        assert_eq!((line_in_days.len(), line_in_days[5]), (6, (at(END), 0.)));
        // Only a weekend.
        let short = a_sprint(21, "12-12T09", "12-13T09", Some("12-13T09"));
        let both = [(at("12-12T09"), 10.), (at("12-13T09"), 0.)];
        assert_eq!(line(&made, &short), both);
    }

    #[test]
    fn no_estimate() {
        let made = of(&[
            "1@12-01T09 sprint=21@12-02T09",
            "1@12-01T09 sprint=21@12-02T09 points=3@12-08T09 points=@12-09T09",
        ]);
        let report = sprint(&made.about(), &closed(), &points());
        let steps = [
            "12-08T09:00 2 None to 3 3 = 3 of 3",
            "12-09T09:00 2 3 to None -3 = 0 of 0",
        ];
        assert_eq!(middle(&report), steps);
        assert_eq!((report.open[0].before, report.open[0].after), (None, None));
        assert_eq!(report.guideline, []);
    }

    #[test]
    fn still_running() {
        let made = of(&["1@12-01T09 points=3@12-01T09 sprint=21@12-02T09"]);
        let late = a_sprint(21, START, "12-14T09", None);
        let report = sprint(&made.about(), &late, &points());
        assert_eq!(
            show(report.steps.last().unwrap()),
            "12-24T12:00 1 Now 0 = 3 of 3"
        );
        let line = [(at(START), 3.), (at("12-14T09"), 0.), (made.now, 0.)];
        assert_eq!(report.guideline, line);
    }

    #[test]
    fn two_sprints_at_once() {
        let made = of(&["1@12-01T09 points=3@12-01T09 sprint=21@12-02T09 sprint=22@12-10T09"]);
        let other = Sprint { id: 22, ..closed() };
        let one = sprint(&made.about(), &closed(), &points());
        assert_eq!(middle(&one), ["12-10T09:00 1 Removed -3 = 0 of 0"]);
        let other = sprint(&made.about(), &other, &points());
        assert_eq!(middle(&other), ["12-10T09:00 1 Added 3 = 3 of 3"]);
    }

    #[test]
    fn without_a_history() {
        // It is in the sprint now, and nobody knows since when.
        let items = [("1@12-01T09 sprint=21@12-08T09 3@12-09T09", json!({}))];
        let made = Made::with(&items, &[1]);
        let report = sprint(&made.about(), &closed(), &Measure::Items);
        assert_eq!(report.missing.history, 1);
        assert_eq!(middle(&report), ["12-09T09:00 1 Added 1 = 1 of 1"]);
        assert_eq!(lists(&report), [vec![], vec![1], vec![], vec![]]);
    }
}
