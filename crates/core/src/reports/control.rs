//! Control chart: how long each work item was in the chosen columns.

use std::ops::Range;

use chrono::{DateTime, TimeDelta, Utc};

use super::{About, DAY, Missing, average, chosen, median, stages, stays};
use crate::log::Logged;

/// From this many days on, the axis of the chart has cube roots.
const LONG: f64 = 30.;
/// The fewest work items in a rolling average.
const LEAST: usize = 5;

pub struct Control {
    /// One per work item, in the order of time. See [`cluster`].
    pub dots: Vec<Dot>,
    /// For each dot the average and the deviation of the ones around it.
    pub line: Vec<(DateTime<Utc>, f64, f64)>,
    pub average: Option<f64>,
    pub median: Option<f64>,
    /// Whether the axis needs cube roots, because something took 30 days or longer.
    pub cube_root: bool,
    pub missing: Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dot {
    /// When it last left the chosen columns.
    pub at: DateTime<Utc>,
    pub days: f64,
    /// Several in a cluster, which is at their average.
    pub items: Vec<u64>,
}

/// `columns` are places in [`stages`]. Days in `about.days.off` don't count, so leave that empty to
/// count every day.
pub fn control(about: &About, columns: &[usize], over: Range<DateTime<Utc>>) -> Control {
    let stages = stages(about.settings);
    let places = chosen(&stages, columns);
    let lookup = about.lookup();
    let created = lookup
        .items(about.items)
        .filter_map(|it| lookup.created(it));
    let off = Off::new(about, created.min().unwrap_or(about.now));

    let mut dots = Vec::new();
    for item in lookup.items(about.items) {
        let (mut spent, mut left) = (TimeDelta::zero(), None);
        for stay in stays(&lookup, item, about.now) {
            if !places.contains_key(stay.status) {
                continue;
            }
            left = stay.to;
            spent += off.between(stay.from, stay.to.unwrap_or(about.now));
        }
        // Without a time it was never there, or still is.
        if let Some(at) = left.filter(|at| over.contains(at)) {
            let days = spent.num_milliseconds() as f64 / DAY;
            let items = vec![item.id];
            dots.push(Dot { at, days, items });
        }
    }
    dots.sort_by_key(|dot| (dot.at, dot.items[0]));

    let mut all: Vec<f64> = dots.iter().map(|dot| dot.days).collect();
    Control {
        line: rolling(&dots),
        average: (!all.is_empty()).then(|| average(all.iter().sum(), all.len())),
        median: median(&mut all),
        cube_root: all.last().is_some_and(|longest| *longest >= LONG),
        dots,
        missing: Missing::of(about, &[Logged::Status]),
    }
}

/// Over 20% of the work items, with as many before a dot as after it. At both ends it takes what
/// is there.
fn rolling(dots: &[Dot]) -> Vec<(DateTime<Utc>, f64, f64)> {
    // Odd, so the dot itself is in the middle.
    let half = ((dots.len() / 5) | 1).max(LEAST) / 2;
    let mut sums = vec![(0., 0.)];
    for dot in dots {
        let (sum, squares) = sums[sums.len() - 1];
        sums.push((sum + dot.days, squares + dot.days * dot.days));
    }
    let line = dots.iter().enumerate().map(|(at, dot)| {
        let (from, to) = (at.saturating_sub(half), (at + half + 1).min(dots.len()));
        let mean = |low: f64, high: f64| average(high - low, to - from);
        let middle = mean(sums[from].0, sums[to].0);
        let spread = mean(sums[from].1, sums[to].1) - middle * middle;
        (dot.at, middle, spread.max(0.).sqrt())
    });
    line.collect()
}

/// Puts dots together that are `close`, at their average. The screen knows how close two are
/// drawn. `dots` are in the order of time.
// ponytail: a cluster moves as it grows, so two of them can end up just within reach, and a later
// dot can miss one that moved past its neighbours. Merge again until nothing changes if that shows.
pub fn cluster(dots: &[Dot], close: impl Fn(&Dot, &Dot) -> bool) -> Vec<Dot> {
    let mut all: Vec<Dot> = Vec::new();
    for dot in dots {
        // Once even the time alone is too far away, everything before it is too.
        let near = all.iter_mut().rev().take_while(|one| {
            let days = dot.days;
            close(
                &Dot {
                    days,
                    at: one.at,
                    items: Vec::new(),
                },
                dot,
            )
        });
        let mut near = near.filter(|one| close(one, dot));
        let Some(one) = near.next() else {
            all.push(dot.clone());
            continue;
        };
        let (old, new) = (one.items.len() as f64, dot.items.len() as f64);
        let share = new / (old + new);
        let apart = (dot.at - one.at).num_milliseconds() as f64;
        one.at += TimeDelta::milliseconds((apart * share) as i64);
        one.days += (dot.days - one.days) * share;
        one.items.extend(&dot.items);
    }
    all
}

/// The days off, to leave them out of any stretch of time without going over them each time.
struct Off {
    /// With how much of them came before.
    all: Vec<(Range<DateTime<Utc>>, TimeDelta)>,
}

impl Off {
    fn new(about: &About, since: DateTime<Utc>) -> Off {
        let mut before = TimeDelta::zero();
        let ranges = about.days.off_in(&(since..about.now)).into_iter();
        let all = ranges.map(|range| {
            let length = range.end - range.start;
            before += length;
            (range, before - length)
        });
        Off { all: all.collect() }
    }

    fn until(&self, at: DateTime<Utc>) -> TimeDelta {
        let next = self.all.partition_point(|(range, _)| range.start < at);
        let last = next.checked_sub(1).map(|last| &self.all[last]);
        last.map_or(TimeDelta::zero(), |(range, before)| {
            *before + (at.min(range.end) - range.start)
        })
    }

    fn between(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> TimeDelta {
        (to - from) - (self.until(to) - self.until(from))
    }
}

#[cfg(test)]
mod tests {
    use chrono::Weekday;
    use serde_json::json;

    use super::*;
    use crate::reports::{
        Window,
        flow::flow,
        made::{Made, at, date},
    };

    fn control_of(made: &Made, columns: &[usize]) -> Control {
        let about = made.about();
        control(&about, columns, Window::Month.range(&about))
    }

    #[test]
    fn control_time() {
        let none = || json!({});
        let mut made = Made::new(&[
            // Two days, back to "To Do", and one more after reopening.
            (
                "1@12-01T09 3@12-02T09 1@12-04T09 4@12-07T09 2@12-08T09",
                none(),
            ),
            ("1@12-01T09 3@12-02T09", none()),
            ("1@12-01T09 2@12-02T09", none()),
            // Before the range.
            ("3@11-01T09 2@11-05T09", none()),
            // From one column to another without a stop.
            ("3@12-01T09 4@12-02T09 2@12-03T21", none()),
        ]);
        let all = control_of(&made, &[1]);
        let dot = |time, days, item| Dot {
            at: at(time),
            days,
            items: vec![item],
        };
        assert_eq!(all.dots, [dot("12-03T21", 2.5, 5), dot("12-08T09", 3., 1)]);
        assert_eq!((all.average, all.median), (Some(2.75), Some(2.75)));
        let first_two = control_of(&made, &[0, 1]);
        let three = dot("12-02T09", 1., 3);
        assert_eq!(
            first_two.dots,
            [three, dot("12-03T21", 2.5, 5), dot("12-08T09", 7., 1)]
        );
        assert_eq!(first_two.median, Some(2.5));
        let nothing = control_of(&made, &[]);
        assert!(nothing.dots.is_empty() && nothing.average.is_none() && nothing.line.is_empty());

        // 5 and 6 December are a weekend.
        made.days.off = vec![Weekday::Sat, Weekday::Sun];
        let working = control_of(&made, &[0, 1]);
        assert_eq!(working.dots[2], dot("12-08T09", 5., 1));
    }

    #[test]
    fn control_window() {
        let dots = |count: usize| -> Vec<Dot> {
            let dot = |n: usize| Dot {
                at: at("12-01T00") + TimeDelta::hours(n as i64),
                days: n as f64,
                items: vec![n as u64],
            };
            (0..count).map(dot).collect()
        };
        let averages = |count: usize| -> Vec<f64> {
            rolling(&dots(count))
                .into_iter()
                .map(|(_, average, _)| average)
                .collect()
        };
        // 0 to 2, 0 to 3, all of them, 1 to 4 and 2 to 4.
        assert_eq!(averages(5), [1., 1.5, 2., 2.5, 3.]);
        assert_eq!(averages(3), [1., 1., 1.]);
        assert!(averages(0).is_empty());
        // 20% of 50 is 10, and that becomes 11: five on each side.
        let fifty = averages(50);
        assert_eq!((fifty[0], fifty[20], fifty[49]), (2.5, 20., 46.5));
        // The deviation of 0 to 4.
        assert!((rolling(&dots(5))[2].2 - 2f64.sqrt()).abs() < 1e-9);
        assert_eq!(rolling(&dots(1))[0].2, 0.);
        // An outlier only counts where it is in the window.
        let mut some = dots(9);
        some[8].days = 1000.;
        let line = rolling(&some);
        assert_eq!((line[5].1, line[5].2), (5., 2f64.sqrt()));
        assert!(line[6].1 > 200.);
    }

    #[test]
    fn control_clusters() {
        let dot = |time, days: f64, item: u64| Dot {
            at: at(time),
            days,
            items: vec![item],
        };
        let dots = [
            dot("12-01T10", 1., 1),
            dot("12-01T11", 9., 2),
            dot("12-01T12", 2., 3),
            dot("12-01T14", 3., 4),
            dot("12-05T10", 2., 5),
        ];
        let close = |a: &Dot, b: &Dot| {
            (a.at - b.at).num_minutes().abs() <= 180 && (a.days - b.days).abs() <= 2.
        };
        let all = cluster(&dots, close);
        let together = Dot {
            at: at("12-01T12"),
            days: 2.,
            items: vec![1, 3, 4],
        };
        assert_eq!(all, [together, dots[1].clone(), dots[4].clone()]);
        assert_eq!(cluster(&dots, |_, _| false), dots);
        assert!(cluster(&[], |_, _| true).is_empty());
    }

    #[test]
    fn control_scale() {
        let took = |last: &str| {
            let moves = format!("3@11-10T09 2@{last}");
            control_of(&Made::new(&[(&moves, json!({}))]), &[1]).cube_root
        };
        assert!(!took("12-10T08:59"));
        assert!(took("12-10T09"));
    }

    #[test]
    fn clock_changes() {
        // The clock goes back on 25 October, and forward on 29 March.
        let made = Made::new(&[("3@03-01T09 2@10-29T09", json!({}))]);
        let about = made.about();
        for (from, to, hours) in [
            ("2026-10-19", "2026-10-25", 169),
            ("2026-03-23", "2026-03-29", 167),
            ("2026-06-01", "2026-06-07", 168),
        ] {
            let range = Window::Own(date(from), date(to)).range(&about);
            assert_eq!((range.end - range.start).num_hours(), hours);
            assert_eq!(flow(&about, &[1], range.clone()).days.len(), 7);
            let mut days = made.days.clone();
            days.off = vec![Weekday::Sat, Weekday::Sun];
            let weekend = days.off_in(&range);
            // Next to each other, so one.
            assert_eq!(weekend.len(), 1);
            let length = weekend[0].end - weekend[0].start;
            assert_eq!(length.num_hours(), hours - 5 * 24);
        }
    }
}
