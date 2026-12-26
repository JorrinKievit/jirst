//! An epic or a version over time, and when a version can be done.

use std::collections::HashSet;

use chrono::{DateTime, Datelike, NaiveDate, Utc};

use super::{
    About, Days, Measure, Missing,
    sprint::Row,
    work::{Reader, clean},
};
use crate::log::Logged;

/// What a report is about: the id of an epic or a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whole {
    Epic(u64),
    Version(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WholeReport {
    /// From the first work item, or the start date of a version, until everything is done or today.
    pub days: Vec<WholeDay>,
    /// What is in it now. `before` is the estimate it came in with.
    pub done: Vec<Row>,
    /// With an estimate.
    pub open: Vec<Row>,
    /// Open work without an estimate.
    pub without: Vec<Row>,
    /// When the last of it was finished. `None` while something is open.
    pub done_on: Option<NaiveDate>,
    /// `None` for an epic, a released version, and when nothing with an estimate is left.
    pub release: Option<Prediction>,
    pub missing: Missing,
}

/// The numbers at the end of a day.
#[derive(Clone, Debug, PartialEq)]
pub struct WholeDay {
    pub day: NaiveDate,
    pub total: f64,
    pub done: f64,
    pub items: usize,
    pub without_estimate: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prediction {
    Dates {
        early: NaiveDate,
        expected: NaiveDate,
        late: NaiveDate,
    },
    /// Less than 10% is done.
    TooEarly,
    /// Nothing was done since the start.
    Never,
}

/// What a work item was from this moment on.
#[derive(Clone, PartialEq)]
pub(super) struct Moment<'a> {
    pub at: DateTime<Utc>,
    pub is_in: bool,
    pub status: Option<&'a str>,
    pub value: Option<f64>,
}

/// A work item that was in the epic or version at some time.
pub(super) struct Story<'a> {
    pub id: u64,
    pub can_have_estimate: bool,
    /// Never empty.
    pub moments: Vec<Moment<'a>>,
}

impl<'a> Story<'a> {
    pub fn now(&self) -> &Moment<'a> {
        &self.moments[self.moments.len() - 1]
    }

    pub fn lacks_estimate(&self) -> bool {
        self.can_have_estimate && self.now().value.is_none()
    }
}

/// Everything on the board that was in it at some time. Sub-tasks aren't, also not one with a
/// version of its own.
pub(super) fn stories<'a>(reader: &Reader<'a>, of: &Whole) -> Vec<Story<'a>> {
    let about = reader.about;
    let past = about.past;
    let (field, holder) = match of {
        Whole::Epic(_) => (Logged::Child, None),
        Whole::Version(id) => (Logged::FixVersions, Some(id)),
    };
    // Who belonged to an epic is in the history of the epic.
    let (mut children, mut changed): (HashSet<u64>, Vec<_>) = Default::default();
    if let Whole::Epic(epic) = of {
        children.extend(about.index.children(*epic));
        for entry in past.changes(*epic).filter(|it| it.field == field) {
            let ids = [&entry.from, &entry.to].into_iter().flatten();
            for id in ids.filter_map(|id| id.parse().ok()) {
                children.insert(id);
                changed.push((id, entry.at));
            }
        }
    }
    let types = reader.estimated_types();
    let mut all = Vec::new();
    for item in reader.items() {
        let was_in = match holder {
            None => children.contains(&item.id),
            Some(version) => {
                let is = |id: &Option<String>| id.as_ref() == Some(version);
                let mut changes = past.changes(item.id).filter(|it| it.field == field);
                item.items("fixVersions")
                    .iter()
                    .any(|it| *it.id == **version)
                    || changes.any(|it| is(&it.from) || is(&it.to))
            }
        };
        if !was_in {
            continue;
        }
        let own = item.id.to_string();
        let is_in = |at| match of {
            // Without the history of the epic, only what is in it now is known.
            Whole::Epic(epic) if !past.knows(*epic, &field) => item.parent() == Some(*epic),
            Whole::Epic(epic) => past.has(*epic, &field, &own, at),
            Whole::Version(version) => past.has(item.id, &field, version, at),
        };
        let mut times = reader.moments(reader.parts(item.id));
        times.extend(changed.iter().filter(|it| it.0 == item.id).map(|it| it.1));
        times.sort_unstable();
        times.dedup();
        let mut moments: Vec<Moment> = Vec::new();
        for at in times.into_iter().filter(|at| *at <= about.now) {
            let next = Moment {
                at,
                is_in: is_in(at),
                status: past.status(item.id, at),
                value: reader.total(item.id, at),
            };
            let same = |last: &Moment| {
                (last.is_in, last.status, last.value) == (next.is_in, next.status, next.value)
            };
            if !moments.last().is_some_and(same) {
                moments.push(next);
            }
        }
        if moments.iter().any(|it| it.is_in) {
            let kind = item.first("issuetype").map_or("", |kind| &*kind.id);
            all.push(Story {
                id: item.id,
                can_have_estimate: reader.has_estimates()
                    && types.as_ref().is_none_or(|types| types.contains(kind)),
                moments,
            });
        }
    }
    all
}

/// What is missing for a report about this.
pub(super) fn missing(reader: &Reader, of: &Whole) -> Missing {
    let field = match of {
        Whole::Epic(_) => Logged::Child,
        Whole::Version(_) => Logged::FixVersions,
    };
    let mut missing = reader.missing(field.clone());
    if let Whole::Epic(epic) = of {
        let past = reader.about.past;
        missing.history += match past.created(*epic) {
            None => 1,
            Some(_) if reader.about.items.contains(epic) => 0,
            // It isn't on the board.
            Some(_) => past.incomplete_among(&[*epic], &[field]),
        };
    }
    missing
}

/// For an epic, `about.past` has to have the epic too, also when it isn't on the board.
/// With time left as the measure, it counts the original estimates.
pub fn whole(about: &About, of: &Whole, by: &Measure) -> WholeReport {
    let reader = Reader::of_progress(about, by);
    let stories = stories(&reader, of);
    let mut report = WholeReport {
        days: Vec::new(),
        done: Vec::new(),
        open: Vec::new(),
        without: Vec::new(),
        done_on: None,
        release: None,
        missing: missing(&reader, of),
    };
    for story in stories.iter().filter(|story| story.now().is_in) {
        let now = story.now();
        let is_done = reader.is_done_in(now.status);
        let list = match is_done {
            true => &mut report.done,
            false if story.lacks_estimate() => &mut report.without,
            false => &mut report.open,
        };
        list.push(Row {
            id: story.id,
            status: now.status.unwrap_or_default().into(),
            before: story
                .moments
                .iter()
                .find(|it| it.is_in)
                .and_then(|it| it.value),
            after: now.value,
            added_later: false,
        });
    }

    let is_open = !report.open.is_empty() || !report.without.is_empty();
    if !is_open {
        let inside = stories.iter().filter(|story| story.now().is_in);
        let ends = inside.filter_map(|story| Some(story.done(&reader)?.at));
        report.done_on = ends.max().map(|at| about.days.day(at));
    }

    // What each change adds to the numbers of a day.
    let mut changes: Vec<(NaiveDate, f64, f64, isize, isize)> = Vec::new();
    for story in &stories {
        let mut last = (0., 0., 0, 0);
        for it in &story.moments {
            let next = if it.is_in {
                let value = it.value.unwrap_or(0.);
                let done = if reader.is_done_in(it.status) {
                    value
                } else {
                    0.
                };
                let without = story.can_have_estimate && it.value.is_none();
                (value, done, 1, isize::from(without))
            } else {
                (0., 0., 0, 0)
            };
            // Also when only the status changed, so the days go on until the last is done.
            if next != last || it.is_in {
                let day = about.days.day(it.at);
                let more = (next.0 - last.0, next.1 - last.1);
                changes.push((day, more.0, more.1, next.2 - last.2, next.3 - last.3));
            }
            last = next;
        }
    }
    changes.sort_by_key(|it| it.0);
    let (Some(first), Some(last)) = (changes.first(), changes.last()) else {
        return report;
    };
    let today = about.days.day(about.now);
    let end = if is_open { today } else { last.0 };
    let planned = match of {
        Whole::Epic(_) => None,
        Whole::Version(id) => about.names.version_dates(id).0,
    };
    let start = planned.unwrap_or(first.0).min(end);
    let mut changes = changes.into_iter().peekable();
    let (mut total, mut done, mut items, mut without) = (0., 0., 0, 0);
    let mut before_start = 0.;
    for day in start.iter_days().take_while(|day| *day <= end) {
        while let Some(it) = changes.next_if(|it| it.0 <= day) {
            (total, done) = (clean(total + it.1), clean(done + it.2));
            (items, without) = (items + it.3, without + it.4);
            if it.0 < start {
                before_start = done;
            }
        }
        report.days.push(WholeDay {
            day,
            total,
            done,
            items: items as usize,
            without_estimate: without as usize,
        });
    }
    if let Whole::Version(id) = of
        && total > done
        && !about.names.is_released(id)
    {
        let since = done - before_start;
        report.release = Some(predict(about.days, (start, today), total, done, since));
    }
    report
}

/// Goes by the work that was done per working day since the start. `since` is how much that was.
fn predict(
    days: &Days,
    (start, today): (NaiveDate, NaiveDate),
    total: f64,
    done: f64,
    since: f64,
) -> Prediction {
    if done < total * 0.1 || done <= 0. {
        return Prediction::TooEarly;
    }
    let works = |day: &NaiveDate| !days.off.contains(&day.weekday());
    let all = start.iter_days().take_while(|day| *day <= today);
    let speed = since / all.filter(works).count().max(1) as f64;
    if speed <= 0. {
        return Prediction::Never;
    }
    let date = |speed: f64| {
        let needed = (clean((total - done) / speed)).ceil();
        // Forty years is as good as never. That also ends when every day is off.
        let ahead = today.iter_days().skip(1).take(14_600).filter(works);
        match needed as usize {
            0 => Some(today),
            needed => ahead.into_iter().nth(needed - 1),
        }
    };
    match (date(speed * 1.1), date(speed), date(speed * 0.9)) {
        (Some(early), Some(expected), Some(late)) => Prediction::Dates {
            early,
            expected,
            late,
        },
        _ => Prediction::Never,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Weekday;
    use serde_json::{Value, json};

    use super::*;
    use crate::reports::made::{Made, POINTS, child, date, subtask};

    fn points() -> Measure {
        Measure::Number(POINTS.into())
    }

    fn of(made: &Made, version: &str) -> WholeReport {
        whole(&made.about(), &Whole::Version(version.into()), &points())
    }

    /// Such as `12-02 3 0 1 0`: total, done, work items and those without an estimate.
    fn days(report: &WholeReport) -> Vec<String> {
        let show = |it: &WholeDay| {
            let day = it.day.format("%m-%d");
            let (total, done, items, without) = (it.total, it.done, it.items, it.without_estimate);
            format!("{day} {total} {done} {items} {without}")
        };
        report.days.iter().map(show).collect()
    }

    #[test]
    fn epic_over_time() {
        let items = [
            (
                "1@11-01T09 children=4,5@12-05T09 children=4@12-06T09",
                json!({}),
            ),
            ("1@12-02T09 points=3@12-02T09 2@12-04T09", child(1)),
            ("1@12-03T09 points=5@12-03T09 2@12-07T09", child(1)),
            ("1@12-01T09 2@12-06T09", child(1)),
            // It left again.
            ("1@12-01T09 points=1@12-01T09", json!({})),
        ];
        let mut made = Made::new(&items);
        let report = whole(&made.about(), &Whole::Epic(1), &points());
        let expected = [
            "12-02 3 0 1 0",
            "12-03 8 0 2 0",
            "12-04 8 3 2 0",
            "12-05 9 3 4 1",
            "12-06 8 3 3 1",
            "12-07 8 8 3 1",
        ];
        assert_eq!(days(&report), expected);
        let done: Vec<_> = report.done.iter().map(|it| it.id).collect();
        assert_eq!((done, report.release), (vec![2, 3, 4], None));
        assert_eq!(report.done_on, Some(date("2026-12-07")));
        assert_eq!(report.missing, Missing::default());
        // The epic is here, and its history isn't yet.
        let mut epic = items.clone();
        epic[0].0 = "1@11-01T09 3@12-20T09";
        let mut late = Made::with(&epic, &[1]);
        let report = whole(&late.about(), &Whole::Epic(1), &points());
        assert_eq!((report.missing.history, report.done.len()), (1, 3));
        assert_eq!(days(&report)[0], "12-01 0 0 1 1");
        // The same for one outside the board.
        late.items.remove(0);
        let report = whole(&late.about(), &Whole::Epic(1), &points());
        assert_eq!(report.missing.history, 1);
        // The epic isn't in the local copy.
        made.items.remove(0);
        made.past = crate::log::Past::load(&made.store, &made.index, &made.items).unwrap();
        let report = whole(&made.about(), &Whole::Epic(1), &points());
        assert_eq!((report.missing.history, report.done.len()), (1, 3));
    }

    #[test]
    fn when_everything_was_done() {
        // Changes after that don't count, and neither does work that comes in done.
        let items = [
            (
                "1@11-01T09 children=2@12-01T09 children=2,3@12-15T09",
                json!({}),
            ),
            (
                "1@12-01T09 points=3@12-01T09 2@12-02T09 points=5@12-18T09",
                child(1),
            ),
            ("1@12-01T09 points=1@12-01T09 2@12-01T12", child(1)),
        ];
        let made = Made::new(&items);
        let report = whole(&made.about(), &Whole::Epic(1), &points());
        assert_eq!(report.done_on, Some(date("2026-12-02")));
        assert_eq!(report.days.last().unwrap().day, date("2026-12-18"));
        let open = Made::new(&[items[0].clone(), ("1@12-01T09", child(1))]);
        let report = whole(&open.about(), &Whole::Epic(1), &points());
        assert_eq!(report.done_on, None);
    }

    #[test]
    fn version_starts_at_its_date() {
        let made = Made::new(&[
            (
                "1@12-01T09 points=3@12-01T09 version=74@12-10T09",
                json!({}),
            ),
            ("1@12-01T09 version=72@12-20T09", json!({})),
            // A sub-task with a version of its own.
            (
                "1@12-01T09 points=9@12-01T09 version=74@12-10T09",
                subtask(1),
            ),
        ]);
        let report = of(&made, "74");
        assert_eq!(days(&report)[0], "12-14 3 0 1 0");
        assert_eq!(days(&report).last().unwrap(), "12-24 3 0 1 0");
        let report = of(&made, "72");
        assert_eq!(days(&report)[0], "12-20 0 0 1 1");
        assert_eq!((report.open.len(), report.without[0].id), (0, 2));
        assert_eq!(days(&of(&made, "70")), [""; 0]);
    }

    #[test]
    fn prediction() {
        let release = |version: &str, all: &[(f64, &str)]| {
            let moves = all.iter().map(|(points, end)| {
                format!("1@12-01T09 points={points}@12-01T09 version={version}@12-02T09 {end}")
            });
            let moves: Vec<(String, Value)> = moves.map(|it| (it, json!({}))).collect();
            let items: Vec<_> = moves.iter().map(|(a, b)| (&**a, b.clone())).collect();
            let mut made = Made::new(&items);
            made.days.off = vec![Weekday::Sat, Weekday::Sun];
            of(&made, version).release
        };
        // 9 points in 9 working days since the 14th, and 11 to go.
        let nine = [(9., "2@12-16T09"), (11., "3@12-16T09")];
        let dates = Prediction::Dates {
            early: date("2027-01-07"),
            expected: date("2027-01-08"),
            late: date("2027-01-12"),
        };
        assert_eq!(release("74", &nine), Some(dates));
        assert_eq!(release("70", &nine), None);
        let early = [(1., "2@12-16T09"), (19., "3@12-16T09")];
        assert_eq!(release("74", &early), Some(Prediction::TooEarly));
        // All of it was done before the start.
        let never = [(9., "2@12-10T09"), (11., "3@12-16T09")];
        assert_eq!(release("74", &never), Some(Prediction::Never));
        let all = [(9., "2@12-16T09")];
        assert_eq!(release("74", &all), None);
        // Nobody knows how much the rest is.
        let made = Made::new(&[
            (
                "1@12-01T09 points=9@12-01T09 version=74@12-02T09 2@12-16T09",
                json!({}),
            ),
            ("1@12-01T09 version=74@12-02T09", json!({})),
        ]);
        let report = of(&made, "74");
        assert_eq!((report.without.len(), report.release), (1, None));
    }

    #[test]
    fn time_left_goes_by_the_original() {
        let moves = "1@12-01T09 original=4@12-01T09 left=4@12-01T09 left=0@12-03T09 \
                     spent=4@12-03T09 2@12-04T09";
        let made = Made::new(&[("1@11-01T09", json!({})), (moves, child(1))]);
        let report = whole(&made.about(), &Whole::Epic(1), &Measure::TimeLeft);
        let last = report.days.last().unwrap();
        assert_eq!((last.total, last.done), (4. * 3600., 4. * 3600.));
        // Only the sub-task has an estimate.
        let made = Made::new(&[
            ("1@11-01T09", json!({})),
            ("1@12-01T09", child(1)),
            ("1@12-01T09 original=4@12-01T09 left=4@12-01T09", subtask(2)),
            ("1@12-01T09 original=1@12-01T09 left=1@12-01T09", child(1)),
        ]);
        let report = whole(&made.about(), &Whole::Epic(1), &Measure::TimeLeft);
        assert_eq!(report.days.last().unwrap().total, 5. * 3600.);
        assert_eq!((report.open.len(), report.without.len()), (2, 0));
    }
}
