//! How much work a team planned and finished in its last sprints.

use super::{
    About, Measure, Missing,
    sprint::{candidates, walk},
    work::{Reader, clean},
};
use crate::{board::Sprint, log::Logged};

/// How many sprints the chart shows.
const MOST: usize = 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Velocity {
    /// The id of each sprint, its commitment and what was completed. The oldest first.
    pub sprints: Vec<(u64, f64, f64)>,
    /// Of what was completed. A sprint in which nothing was doesn't count.
    pub average: Option<f64>,
    pub missing: Missing,
}

/// `closed` has the oldest first.
pub fn velocity(about: &About, closed: &[Sprint], by: &Measure) -> Velocity {
    let reader = Reader::new(about, by);
    let last = last(closed, MOST);
    let each = last.iter().zip(candidates(&reader, &last));
    let sprints: Vec<_> = each
        .map(|(sprint, items)| {
            let report = walk(&reader, sprint, &items);
            (sprint.id, report.committed, report.completed)
        })
        .collect();
    let done: Vec<f64> = sprints
        .iter()
        .map(|it| it.2)
        .filter(|it| *it > 0.)
        .collect();
    Velocity {
        average: (!done.is_empty()).then(|| clean(super::average(done.iter().sum(), done.len()))),
        sprints,
        missing: reader.missing(Logged::Sprint),
    }
}

/// The last closed sprints, at most this many.
pub(super) fn last(closed: &[Sprint], most: usize) -> Vec<&Sprint> {
    let closed = closed.iter().filter(|it| it.completed.is_some());
    let closed: Vec<&Sprint> = closed.collect();
    closed[closed.len().saturating_sub(most)..].to_vec()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::reports::made::{Made, POINTS, a_sprint};

    fn points() -> Measure {
        Measure::Number(POINTS.into())
    }

    /// Closed sprints of a day each, from 1 December.
    fn days(count: u64) -> Vec<Sprint> {
        let day = |day: u64| format!("12-{day:02}T09");
        let each = (1..=count).map(|id| {
            let end = day(id + 1);
            a_sprint(id, &day(id), &end, Some(&end))
        });
        each.collect()
    }

    fn of(moves: &[&str]) -> Made {
        let items: Vec<_> = moves.iter().map(|it| (*it, json!({}))).collect();
        Made::new(&items)
    }

    #[test]
    fn velocity_from_the_help() {
        let done = [99., 17.5, 13.5, 38.5, 18., 0., 33., 28.];
        let moves = done.iter().zip(1..).map(|(points, id)| {
            let end = if *points > 0. { "2" } else { "3" };
            let points = if *points > 0. { *points } else { 6. };
            format!("1@11-20T09 points={points}@11-20T09 sprint={id}@11-21T09 {end}@12-{id:02}T15")
        });
        let moves: Vec<String> = moves.collect();
        let made = of(&moves.iter().map(|it| &**it).collect::<Vec<_>>());
        let found = velocity(&made.about(), &days(8), &points());
        assert_eq!(found.average, Some(24.75));
        let sprints: Vec<_> = found.sprints.iter().map(|it| (it.0, it.2)).collect();
        assert_eq!(
            sprints,
            (2..).zip(done[1..].to_vec()).collect::<Vec<_>>()[..7]
        );
        assert_eq!(found.sprints[4], (6, 6., 0.));
    }

    #[test]
    fn velocity_counts_late_work() {
        let made = of(&[
            // Added later, estimated again, and reopened a week after.
            "1@11-20T09 points=2@11-20T09 sprint=1@12-01T10 points=5@12-01T11 2@12-01T12 \
             1@12-09T09",
            "1@11-20T09 points=3@11-20T09 sprint=1@11-21T09",
            // Finished before it was added.
            "1@11-20T09 points=8@11-20T09 2@12-01T10 sprint=1@12-01T11",
        ]);
        let found = velocity(&made.about(), &days(2), &points());
        assert_eq!(found.sprints, [(1, 3., 5.), (2, 0., 0.)]);
        assert_eq!(found.average, Some(5.));
        let none = velocity(&made.about(), &[], &points());
        assert_eq!((none.sprints.len(), none.average), (0, None));
    }
}
