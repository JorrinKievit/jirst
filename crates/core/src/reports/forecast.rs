//! The epic burndown and release burndown: the work per sprint, and how many more it takes.

use chrono::{DateTime, Utc};

use super::{
    About, Measure, Missing, average,
    epic::{Moment, Story, Whole, missing, stories},
    sprint::before,
    work::{Reader, clean},
};
use crate::board::Sprint;

/// How many finished sprints the speed goes by.
const RECENT: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    /// From the sprint in which the work started.
    pub bars: Vec<Bar>,
    /// How many sprints it still takes, with the current one.
    pub still: Option<u32>,
    /// How much gets done per sprint. `None` without a finished one.
    pub speed: Option<f64>,
    /// The share of the work items without an estimate, from 0 to 1.
    pub without_estimate: f64,
    /// Open work items in a status without a column. The rest leaves them out.
    pub off_board: usize,
    pub missing: Missing,
}

/// `left` and `added` are together what is left at the end of the sprint.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// `None` before the first sprint.
    pub sprint: Option<u64>,
    pub done: f64,
    /// How much of `done` came in during the same sprint.
    pub done_of_added: f64,
    /// Of the work that was there at the start of the sprint.
    pub left: f64,
    pub added: f64,
    /// Everything that came in, also what is done or gone again.
    pub came: f64,
    /// Already taken off `added` and `left`.
    pub removed: f64,
    pub items: Vec<u64>,
}

/// How one work item counts, as Jira looks back at it.
struct Course {
    id: u64,
    /// What it was worth at the start. `None` for work that came later.
    original: Option<f64>,
    /// What it added to the work, or took away.
    scope: Vec<(DateTime<Utc>, f64)>,
    /// When it was finished for good, and what it was worth then.
    done: Option<(DateTime<Utc>, f64)>,
    /// When it left without being done.
    left: Option<DateTime<Utc>>,
}

/// `sprints` are the closed and active ones of the board. As for [`super::epic::whole`],
/// `about.past` has to have the epic, and time left counts the original estimates.
pub fn burndown(about: &About, of: &Whole, sprints: &[Sprint], by: &Measure) -> Forecast {
    let reader = Reader::of_progress(about, by);
    let mut stories = stories(&reader, of);
    let columns = &about.settings.columns;
    let all = stories.iter().filter(|it| is_open(it, &reader)).count();
    stories.retain(|story| {
        let status = story.moments[story.end()].status;
        // Not known is something else than not on the board.
        status.is_none_or(|own| {
            let mut statuses = columns.iter().flat_map(|column| &column.statuses);
            statuses.any(|it| it == own)
        })
    });
    let inside = stories
        .iter()
        .filter(|it| it.now().is_in && it.can_have_estimate);
    let lacks = inside.clone().filter(|it| it.lacks_estimate()).count();
    let open = stories.iter().filter(|it| is_open(it, &reader)).count();
    let mut forecast = Forecast {
        bars: Vec::new(),
        still: None,
        speed: None,
        without_estimate: average(lacks as f64, inside.count()),
        off_board: all - open,
        missing: missing(&reader, of),
    };

    // A status without a column says nothing, so only the columns after the first one count.
    let after_to_do = columns.iter().filter(|column| !column.statuses.is_empty());
    let after_to_do = after_to_do.skip(1).flat_map(|column| &column.statuses);
    let has_started = |it: &Moment| {
        let mut statuses = after_to_do.clone();
        it.status.is_some_and(|own| statuses.any(|it| it == own))
    };
    let began = |story: &Story| {
        let done = story.done(&reader);
        let mut all = story.moments.iter();
        let is_in = |it: &&Moment| done.is_some_and(|done| done.always) || it.is_in;
        Some(all.find(|it| is_in(it) && has_started(it))?.at)
    };
    let Some(began) = stories.iter().filter_map(began).min() else {
        return forecast;
    };
    let mut sprints: Vec<(DateTime<Utc>, &Sprint)> = sprints
        .iter()
        .filter_map(|it| Some((before(it.start?), it)))
        .filter(|(start, _)| *start <= about.now)
        .collect();
    sprints.sort_by_key(|(start, sprint)| (*start, sprint.id));
    // The sprint that was running then, or that started last before it.
    let first = sprints.iter().rposition(|(start, _)| *start < began);
    let mut starts: Vec<DateTime<Utc>> = Vec::new();
    match first {
        Some(first) => drop(sprints.drain(..first)),
        None => starts.push(began),
    }
    let ids = first.is_none().then_some(None).into_iter();
    let ids = ids.chain(sprints.iter().map(|(_, sprint)| Some(sprint.id)));
    let mut bars: Vec<Bar> = ids
        .map(|sprint| Bar {
            sprint,
            done: 0.,
            done_of_added: 0.,
            left: 0.,
            added: 0.,
            came: 0.,
            removed: 0.,
            items: Vec::new(),
        })
        .collect();
    starts.extend(sprints.iter().map(|(start, _)| *start));

    let bar_at = |at: DateTime<Utc>| starts.partition_point(|start| *start < at).max(1) - 1;
    let mut left_open = 0.;
    for course in stories.iter().map(|it| course(it, &reader, starts[0])) {
        left_open += course.original.unwrap_or(0.);
        let done = course.done.map(|(at, value)| (bar_at(at), value));
        let mut came = 0.;
        for (at, more) in &course.scope {
            let at = bar_at(*at);
            if *more < 0. {
                bars[at].removed -= more;
                continue;
            }
            bars[at].added += more;
            if done.is_some_and(|(last, _)| last == at) {
                came += more;
            }
        }
        if let Some((at, value)) = done {
            bars[at].done += value;
            bars[at].done_of_added += value.min(came);
        }
        let first = match course.original {
            Some(_) => Some(0),
            None => course.scope.first().map(|(at, _)| bar_at(*at)),
        };
        let last = done.map(|(at, _)| at).or(course.left.map(bar_at));
        if let Some(first) = first {
            let last = last.unwrap_or(bars.len() - 1);
            for bar in bars.iter_mut().take(last + 1).skip(first) {
                bar.items.push(course.id);
            }
        }
    }
    for bar in &mut bars {
        // Until here `added` has everything that came in, also what is done or gone again.
        let end = left_open + bar.added - bar.removed - bar.done;
        bar.came = clean(bar.added);
        let still_new = bar.added - bar.done_of_added;
        bar.added = clean((still_new - bar.removed).max(0.));
        bar.left = clean(end - bar.added).max(0.);
        (bar.done, bar.removed) = (clean(bar.done), clean(bar.removed));
        bar.done_of_added = clean(bar.done_of_added);
        left_open = clean(end);
    }
    // After everything is done.
    while bars.len() > 1 && bars.last().is_some_and(|bar| bar.items.is_empty()) {
        bars.pop();
    }

    let is_closed = |bar: &&Bar| {
        let mut all = sprints.iter().map(|(_, sprint)| sprint);
        let sprint = all.find(|it| Some(it.id) == bar.sprint);
        sprint.is_some_and(|it| it.completed.is_some())
    };
    let mut recent: Vec<f64> = bars.iter().filter(is_closed).map(|bar| bar.done).collect();
    let current = bars
        .last()
        .filter(|bar| bar.sprint.is_some() && !is_closed(bar));
    let speed = |all: &[f64]| {
        let last = &all[all.len().saturating_sub(RECENT)..];
        average(last.iter().sum(), last.len()).round()
    };
    if !recent.is_empty() {
        let mut predicted = speed(&recent);
        if let Some(current) = current.filter(|bar| bar.done > predicted) {
            recent.push(current.done);
            predicted = speed(&recent);
        }
        forecast.speed = Some(predicted);
    }
    // The current sprint still has to do what was left when it started.
    let left = left_open + current.map_or(0., |bar| bar.done);
    forecast.still = match forecast.speed {
        _ if open == 0 => Some(0),
        Some(speed) if speed > 0. && left > 0. => Some((left / speed).ceil() as u32),
        _ => None,
    };
    forecast.bars = bars;
    forecast
}

fn is_open(story: &Story, reader: &Reader) -> bool {
    story.now().is_in && !reader.is_done_in(story.now().status)
}

#[derive(Clone, Copy)]
pub(super) struct Finished {
    pub at: DateTime<Utc>,
    /// It was done before it came in. Then it looks as if it was always there.
    always: bool,
}

impl Story<'_> {
    /// The last moment that it was in.
    fn end(&self) -> usize {
        let last = self.moments.iter().rposition(|it| it.is_in);
        last.unwrap_or_default()
    }

    /// Work that was reopened isn't done, and work that left after it was done still is.
    pub fn done(&self, reader: &Reader) -> Option<Finished> {
        let end = self.end();
        let until = &self.moments[..=end];
        if !reader.is_done_in(until[end].status) {
            return None;
        }
        // Back to where a run of moments started.
        let since = |is: &dyn Fn(&Moment) -> bool| {
            let before = until.iter().rposition(|it| !is(it));
            until[before.map_or(0, |at| at + 1)].at
        };
        let at = since(&|it| reader.is_done_in(it.status));
        let came = since(&|it| it.is_in);
        Some(Finished {
            at,
            always: at <= came,
        })
    }
}

fn course(story: &Story, reader: &Reader, start: DateTime<Utc>) -> Course {
    let done = story.done(reader);
    let end = story.end();
    let value = |it: &Moment| it.value.unwrap_or(0.);
    let worth = value(&story.moments[end]);
    // Once it is done, leaving changes nothing.
    let counted = match done {
        Some(_) => &story.moments[..=end],
        None => &story.moments[..],
    };
    let at_start = counted.iter().rfind(|it| it.at <= start);
    let mut course = Course {
        id: story.id,
        original: at_start.filter(|it| it.is_in).map(value),
        scope: Vec::new(),
        done: done.map(|it| (it.at, worth)),
        left: match done {
            None if !story.now().is_in => Some(story.moments[end + 1].at),
            _ => None,
        },
    };
    if done.is_some_and(|it| it.always) {
        course.original = Some(worth);
        return course;
    }
    let is_original = course.original.is_some();
    let mut last = course.original.unwrap_or(0.);
    let mut was_in = is_original;
    for it in counted.iter().filter(|it| it.at > start) {
        let next = match it.is_in {
            false => 0.,
            true if is_original => value(it),
            // An estimate counts from the sprint in which the work came.
            true => worth,
        };
        if next != last || it.is_in != was_in {
            let at = done.map_or(it.at, |done| done.at.min(it.at));
            course.scope.push((at, next - last));
        }
        (last, was_in) = (next, it.is_in);
    }
    course
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::reports::made::{Made, POINTS, a_sprint, child, subtask};

    /// Four days each from 1 December: 1 to 3 are closed, and 4 is active from the 13th.
    fn sprints() -> Vec<Sprint> {
        let day = |day: u64| format!("12-{day:02}T08");
        let each = (1..=4u64).map(|id| {
            let end = day(id * 4 + 1);
            a_sprint(id, &day(id * 4 - 3), &end, (id < 4).then_some(&*end))
        });
        each.collect()
    }

    /// Of an epic, which is work item 1, with these as its children since they were made.
    fn forecast(moves: &[&str]) -> Forecast {
        let mut items = vec![("1@11-01T09", json!({}))];
        items.extend(moves.iter().map(|it| (*it, child(1))));
        run(&items, &sprints())
    }

    fn run(items: &[(&str, Value)], sprints: &[Sprint]) -> Forecast {
        let made = Made::new(items);
        let by = Measure::Number(POINTS.into());
        burndown(&made.about(), &Whole::Epic(1), sprints, &by)
    }

    /// Such as `1: 5 done, 8 left, 0 added, 0 removed`.
    fn bars(forecast: &Forecast) -> Vec<String> {
        let show = |bar: &Bar| {
            let id = bar.sprint.map_or("-".into(), |id| id.to_string());
            let (done, left) = (bar.done, bar.left);
            let (added, removed) = (bar.added, bar.removed);
            format!("{id}: {done} done, {left} left, {added} added, {removed} removed")
        };
        forecast.bars.iter().map(show).collect()
    }

    #[test]
    fn first_and_last_sprint() {
        // Nobody touched it in the first sprint, and the first one ended before the second.
        let mut all = sprints();
        all[1].completed = Some("2026-12-08T08:00:00Z".parse().unwrap());
        let epic = ("1@11-01T09", json!({}));
        let two = "1@11-02T09 points=3@11-02T09 3@12-06T09 2@12-08T12";
        let late = "1@12-08T13 points=2@12-08T13";
        let found = run(&[epic, (two, child(1)), (late, child(1))], &all);
        let expected = [
            // Both happened between two sprints.
            "2: 3 done, 0 left, 2 added, 0 removed",
            "3: 0 done, 2 left, 0 added, 0 removed",
            "4: 0 done, 2 left, 0 added, 0 removed",
        ];
        assert_eq!(bars(&found), expected);
        assert_eq!(found.bars[0].items, [2, 3]);
        assert_eq!(found.bars[1].items, [3]);

        let found = forecast(&["1@11-02T09 points=3@11-02T09 3@11-03T09 2@12-02T09"]);
        let expected = [
            "-: 0 done, 3 left, 0 added, 0 removed",
            "1: 3 done, 0 left, 0 added, 0 removed",
        ];
        assert_eq!(bars(&found), expected);
        assert_eq!(found.still, Some(0));
        assert_eq!(forecast(&["1@11-02T09 points=3@11-02T09"]).bars, []);
    }

    #[test]
    fn bars_from_the_help() {
        let found = forecast(&[
            "1@11-20T09 points=5@11-20T09 3@12-02T09 2@12-03T09",
            "1@11-20T09 points=8@11-20T09 2@12-06T09",
            "1@12-06T09 points=3@12-06T09",
            "1@12-10T09 points=2@12-10T09 2@12-11T09",
        ]);
        let expected = [
            "1: 5 done, 8 left, 0 added, 0 removed",
            "2: 8 done, 0 left, 3 added, 0 removed",
            "3: 2 done, 3 left, 0 added, 0 removed",
            "4: 0 done, 3 left, 0 added, 0 removed",
        ];
        assert_eq!(bars(&found), expected);
        assert_eq!((found.bars[2].done_of_added, found.bars[2].came), (2., 2.));
        assert_eq!((found.speed, found.still), (Some(5.), Some(1)));
    }

    #[test]
    fn removed_work_in_a_bar() {
        let started = "1@11-20T09 points=5@11-20T09 3@12-02T09";
        let leaves = "1@11-20T09 points=4@11-20T09";
        let added = "1@12-06T09 points=3@12-06T09";
        let epic = json!({});
        let items = [
            (
                "1@11-01T09 children=2,3,4@11-21T09 children=2,4@12-07T09",
                epic,
            ),
            (started, child(1)),
            (leaves, json!({})),
            (added, child(1)),
        ];
        let found = run(&items, &sprints());
        let expected = [
            "1: 0 done, 9 left, 0 added, 0 removed",
            "2: 0 done, 8 left, 0 added, 4 removed",
        ];
        assert_eq!(bars(&found)[..2], expected);
        assert_eq!(found.bars[2].items, [2, 4]);
    }

    #[test]
    fn which_work_counts() {
        let items = [
            ("1@11-01T09", json!({})),
            ("1@11-20T09 points=5@11-20T09 3@12-02T09", child(1)),
            ("1@11-20T09 points=9@11-20T09 3@12-02T09", subtask(2)),
            ("1@11-20T09 points=7@11-20T09 3@12-02T09", child(1)),
        ];
        let mut made = Made::new(&items);
        // The last one isn't in the filter of the board.
        made.items.pop();
        let by = Measure::Number(POINTS.into());
        let found = burndown(&made.about(), &Whole::Epic(1), &sprints(), &by);
        assert_eq!(bars(&found)[0], "1: 0 done, 5 left, 0 added, 0 removed");
    }

    #[test]
    fn estimates_in_a_forecast() {
        let starts = "1@11-20T09 points=1@11-20T09 3@12-01T12";
        let first = |other: &str| bars(&forecast(&[starts, other]));

        // Before the start, and then again after it.
        let found = first("1@11-20T09 points=2@11-25T09 points=5@12-06T09 points=4@12-10T09");
        let expected = [
            "1: 0 done, 3 left, 0 added, 0 removed",
            "2: 0 done, 3 left, 3 added, 0 removed",
            "3: 0 done, 5 left, 0 added, 1 removed",
        ];
        assert_eq!(found[..3], expected);
        // Work that came later counts with its last estimate from the start.
        let found = first("1@12-06T09 points=2@12-06T09 points=6@12-10T09");
        let expected = [
            "2: 0 done, 1 left, 6 added, 0 removed",
            "3: 0 done, 7 left, 0 added, 0 removed",
        ];
        assert_eq!(found[1..3], expected);
        // Reopened.
        let found = first("1@11-20T09 points=4@11-20T09 2@12-02T09 3@12-06T09 2@12-10T09");
        let expected = [
            "1: 0 done, 5 left, 0 added, 0 removed",
            "2: 0 done, 5 left, 0 added, 0 removed",
            "3: 4 done, 1 left, 0 added, 0 removed",
        ];
        assert_eq!(found[..3], expected);

        // Taken out after it was done, and done before it came.
        let item = |moves| (moves, json!({}));
        let items = [
            item("1@11-01T09 children=2,3@11-21T09 children=2@12-10T09 children=2,4@12-11T09"),
            (starts, child(1)),
            item("1@11-20T09 points=4@11-20T09 2@12-02T09"),
            ("1@11-20T09 points=6@11-20T09 2@12-06T09", child(1)),
        ];
        let expected = [
            "1: 4 done, 7 left, 0 added, 0 removed",
            "2: 6 done, 1 left, 0 added, 0 removed",
            "3: 0 done, 1 left, 0 added, 0 removed",
            "4: 0 done, 1 left, 0 added, 0 removed",
        ];
        assert_eq!(bars(&run(&items, &sprints())), expected);
    }

    #[test]
    fn sprints_still_needed() {
        let look = |done: [f64; 4], left: f64| {
            let each = done.iter().zip([2, 6, 10, 14]).filter(|(it, _)| **it > 0.);
            let each = each.map(|(points, day)| {
                format!("1@11-20T09 points={points}@11-20T09 3@12-01T12 2@12-{day:02}T09")
            });
            let mut all: Vec<String> = each.collect();
            all.push(format!("1@11-20T09 points={left}@11-20T09 3@12-01T12"));
            let found = forecast(&all.iter().map(|it| &**it).collect::<Vec<_>>());
            (found.speed, found.still)
        };
        assert_eq!(look([10., 9., 9., 0.], 10.), (Some(9.), Some(2)));
        // Less than predicted in the current sprint doesn't count, and more does.
        assert_eq!(look([10., 9., 9., 4.], 6.), (Some(9.), Some(2)));
        assert_eq!(look([1., 9., 9., 21.], 10.), (Some(13.), Some(3)));
        assert_eq!(look([0., 0., 0., 0.], 10.), (Some(0.), None));
        // Without a finished sprint there is nothing to go by.
        let items = [
            ("1@11-01T09", json!({})),
            ("1@11-20T09 points=5@11-20T09 3@12-14T09", child(1)),
        ];
        let found = run(&items, &sprints());
        assert_eq!(
            (found.speed, found.still, found.bars.len()),
            (None, None, 1)
        );
    }

    #[test]
    fn unmapped_status() {
        let found = forecast(&[
            "1@11-20T09 points=5@11-20T09 3@12-02T09",
            "1@11-20T09 points=8@11-20T09 6@12-02T09",
            "1@11-20T09 6@12-02T09",
        ]);
        assert_eq!(bars(&found)[0], "1: 0 done, 5 left, 0 added, 0 removed");
        assert_eq!((found.without_estimate, found.off_board), (0., 2));
        // It was in one before the work started.
        let found = forecast(&["6@11-20T09 points=5@11-20T09 1@11-21T09 3@12-10T09"]);
        let sprints: Vec<_> = found.bars.iter().map(|bar| bar.sprint).collect();
        assert_eq!(sprints, [Some(3), Some(4)]);
    }

    #[test]
    fn without_estimates() {
        let mut items = vec![("1@11-01T09", json!({}))];
        let with = ("1@11-20T09 points=5@11-20T09", child(1));
        let without = ("1@11-20T09", child(1));
        items.extend(vec![with; 6]);
        items.extend(vec![without.clone(); 4]);
        // Nobody estimates this work type.
        let mut other = without;
        other.1["issuetype"] = json!({"id": "13", "name": "x"});
        items.push(other);
        assert_eq!(run(&items, &sprints()).without_estimate, 0.4);
    }
}
