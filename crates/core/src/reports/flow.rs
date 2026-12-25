//! Cumulative flow: how many work items were in each column, day by day.

use std::ops::Range;

use chrono::{DateTime, Utc};

use super::{About, Missing, chosen, stages, stays};
use crate::log::Logged;

pub struct Flow {
    /// The names of the chosen columns.
    pub columns: Vec<String>,
    /// The moment that each day was counted, which is its end, or now for today. With the number
    /// per column.
    pub days: Vec<(DateTime<Utc>, Vec<usize>)>,
    pub missing: Missing,
}

/// `columns` are places in [`stages`]. A work item in a status without a column doesn't count.
/// Starts no earlier than the first work item, and has no days when nothing was there yet.
pub fn flow(about: &About, columns: &[usize], over: Range<DateTime<Utc>>) -> Flow {
    let stages = stages(about.settings);
    let places = chosen(&stages, columns);
    let names = columns.iter().filter_map(|at| stages.get(*at));
    let names: Vec<String> = names.map(|stage| stage.name.clone()).collect();

    let today = about.days.day(about.now);
    let lookup = about.lookup();
    let created = lookup
        .items(about.items)
        .filter_map(|it| lookup.created(it));
    // A typo in a year would otherwise give a day for every one since.
    let first = created.min().unwrap_or(about.now).max(over.start);
    let mut moments = Vec::new();
    if !over.is_empty() {
        let days = about.days.day(first).iter_days();
        let days = days.take_while(|day| *day <= today && about.days.start(*day) < over.end);
        moments.extend(days.map(|day| about.days.end(day).min(about.now)));
    }

    // Per day and column how many came and went since the day before.
    let mut steps = vec![vec![0i64; names.len()]; moments.len() + 1];
    for item in lookup.items(about.items) {
        for stay in stays(&lookup, item, about.now) {
            let Some(column) = places.get(stay.status) else {
                continue;
            };
            let first = moments.partition_point(|at| *at < stay.from);
            let left = stay.to.map(|to| moments.partition_point(|at| *at < to));
            steps[first][*column] += 1;
            steps[left.unwrap_or(moments.len())][*column] -= 1;
        }
    }
    let mut now = vec![0i64; names.len()];
    let mut days = Vec::with_capacity(moments.len());
    for (at, step) in moments.into_iter().zip(steps) {
        now.iter_mut()
            .zip(step)
            .for_each(|(now, step)| *now += step);
        days.push((at, now.iter().map(|count| *count as usize).collect()));
    }
    if days
        .iter()
        .all(|(_, counts): &(_, Vec<usize>)| counts.iter().all(|it| *it == 0))
    {
        days.clear();
    }
    Flow {
        columns: names,
        days,
        missing: Missing::of(about, &[Logged::Status]),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        board::{Backlog, refine},
        reports::{
            Window,
            made::{Made, at, date, per_day, subtask},
        },
    };

    fn show(flow: &Flow) -> String {
        let days = flow.days.iter().map(|(at, counts)| {
            let counts: Vec<_> = counts.iter().map(usize::to_string).collect();
            (*at, counts.join("-"))
        });
        per_day(days)
    }

    fn week(made: &Made) -> String {
        let about = made.about();
        show(&flow(&about, &[0, 1, 2], Window::Week.range(&about)))
    }

    #[test]
    fn flow_day_by_day() {
        let none = || json!({});
        // The last one is just after midnight in Amsterdam, and still the day before in UTC.
        let made = Made::new(&[
            ("1@12-18T09", none()),
            ("1@12-18T09 3@12-19T09", none()),
            ("1@12-18T09 3@12-19T10 2@12-20T10 1@12-21T10", none()),
            ("1@12-18T09", none()),
            ("1@12-18T09 3@12-22T23:30", none()),
        ]);
        let expected = "12-18:5-0-0 12-19:3-2-0 12-20:3-1-1 12-21:4-1-0 12-22:4-1-0 12-23:3-2-0 \
            12-24:3-2-0";
        assert_eq!(week(&made), expected);
        let about = made.about();
        let all = flow(&about, &[0, 1, 2], Window::Week.range(&about));
        assert!(
            all.days
                .iter()
                .all(|(_, counts)| counts.iter().sum::<usize>() == 5)
        );
        // Today is counted now, and the other days at their end.
        assert_eq!(all.days[6].0, made.now);
        assert_eq!(made.days.day(all.days[5].0), date("2026-12-23"));
        assert_eq!(all.missing, Missing::default());
    }

    #[test]
    fn flow_follows_the_board_of_now() {
        let mut made = Made::new(&[
            ("1@12-01T09 4@12-20T09", json!({})),
            ("6@12-01T09 1@12-21T09", json!({})),
        ]);
        let before = "12-18:1-0-0 12-19:1-0-0 12-20:0-1-0 12-21:1-1-0 12-22:1-1-0 12-23:1-1-0 \
            12-24:1-1-0";
        // "Ideas" has no column.
        assert_eq!(week(&made), before);
        made.settings.columns[1].statuses.pop();
        made.settings.columns[2].statuses.push("4".into());
        assert_eq!(
            week(&made),
            before.replace("1-1-0", "1-0-1").replace("0-1-0", "0-0-1")
        );

        made.settings.backlog = Backlog::Statuses(vec!["6".into()]);
        let stages = stages(&made.settings);
        assert!(stages[0].is_backlog && stages[1..].iter().all(|it| !it.is_backlog));
        let about = made.about();
        let all = flow(&about, &[0, 1, 2, 3], Window::Week.range(&about));
        assert_eq!(all.columns, ["Backlog", "To Do", "In Progress", "Done"]);
        assert_eq!(all.days[0].1, [1, 1, 0, 0]);
        assert_eq!(all.days[6].1, [0, 1, 0, 1]);
    }

    #[test]
    fn flow_with_filters() {
        let labels = json!({"labels": ["a"]});
        let mut made = Made::new(&[
            ("1@12-01T09", labels),
            ("3@12-01T09", subtask(1)),
            ("3@12-01T09", json!({})),
        ]);
        let last = |made: &Made, columns: &[usize]| {
            let about = made.about();
            let all = flow(&about, columns, Window::Week.range(&about));
            all.days.last().map(|(_, counts)| counts.clone())
        };
        assert_eq!(last(&made, &[0, 1, 2]), Some(vec![1, 2, 0]));
        assert_eq!(last(&made, &[1]), Some(vec![2]));
        assert_eq!(last(&made, &[2]), None);
        let refine = |made: &Made, filters: &[&str], lanes: &[&str], off: &[&str]| {
            let (index, names) = (&made.index, &made.names);
            let off: Vec<_> = off.iter().map(|it| it.to_string()).collect();
            let (answers, now) = (Default::default(), made.now);
            refine(
                &made.items,
                filters,
                (lanes, &off),
                index,
                names,
                &answers,
                now,
            )
        };
        let story = ["type = Story"];
        assert_eq!(refine(&made, &[], &[], &[]).items, [1, 2, 3]);
        assert_eq!(refine(&made, &story, &[], &[]).items, [1, 3]);
        // One that isn't copied stays, so the report can say that it misses one.
        made.items.push(99);
        assert_eq!(refine(&made, &story, &[], &[]).items, [1, 3, 99]);
        made.items.pop();
        let part = "labels in membersOf(x)";
        let found = refine(&made, &["type = Story", part], &[], &[]);
        let asked = (found.items, found.asks, found.unanswered);
        assert_eq!(asked, (vec![1, 3], vec![part.into()], vec![part.into()]));

        // 1 is in the first lane that finds it, and the sub-task is in the one for the rest.
        let lanes = ["labels = a", "type = Story"];
        let lanes = |off: &[&str]| refine(&made, &[], &lanes, off).items;
        assert_eq!(lanes(&["type = Story"]), [1, 2]);
        assert_eq!(lanes(&["labels = a"]), [2, 3]);
        assert_eq!(lanes(&[""]), [1, 3]);
        // What is in a lane without an answer can't be told from the rest, so that stays.
        let open = refine(&made, &[], &["labels = a", part], &[""]);
        assert_eq!(open.items, [1, 2, 3]);
        let off = refine(&made, &[], &["labels = a", part], &["", part]);
        assert_eq!(off.items, [1]);
        // The board has other lanes now.
        assert_eq!(lanes(&["labels = b"]), [1, 2, 3]);

        made.items = refine(&made, &["type = Story", "labels = a"], &[], &[]).items;
        assert_eq!(last(&made, &[0, 1, 2]), Some(vec![1, 0, 0]));
    }

    #[test]
    fn flow_ranges() {
        let made = Made::new(&[("1@2025-11-03T09 3@12-20T09", json!({}))]);
        let about = made.about();
        let own = |from, to| Window::Own(date(from), date(to));
        for (window, days, first) in [
            (Window::Week, 7, "12-17T23"),
            (Window::TwoWeeks, 14, "12-10T23"),
            (Window::Month, 30, "11-24T23"),
            (Window::ThreeMonths, 91, "09-24T22"),
            (Window::SixMonths, 183, "06-24T22"),
            (Window::Year, 365, "2025-12-24T23"),
            (Window::All, 417, "2025-11-02T23"),
            (own("2026-12-19", "2026-12-21"), 3, "12-18T23"),
            // Not after now, and nothing when it is upside down or before the first work item.
            (own("2026-12-23", "2027-02-01"), 2, "12-22T23"),
            (own("2026-12-21", "2026-12-19"), 0, "12-20T23"),
            (own("1980-01-01", "2025-11-04"), 2, "1979-12-31T23"),
            (own("2025-01-01", "2025-02-01"), 0, "2024-12-31T23"),
            (own("2027-01-01", "2027-02-01"), 0, "2026-12-31T23"),
        ] {
            let range = window.range(&about);
            let all = flow(&about, &[0, 1, 2], range.clone());
            assert_eq!(
                (all.days.len(), range.start),
                (days, at(first)),
                "{window:?}"
            );
        }
        let nothing = Made::new(&[]);
        let about = nothing.about();
        assert!(
            flow(&about, &[0], Window::All.range(&about))
                .days
                .is_empty()
        );
    }

    #[test]
    fn without_a_history() {
        let all = [("1@12-01T09 3@12-20T09", json!({}))];
        let made = Made::with(&all, &[1]);
        // What it was before its last update isn't known, so it isn't in the chart.
        let expected = "12-18:0-0-0 12-19:0-0-0 12-20:0-1-0 12-21:0-1-0 12-22:0-1-0 12-23:0-1-0 \
            12-24:0-1-0";
        assert_eq!(week(&made), expected);
        let about = made.about();
        assert_eq!(
            flow(&about, &[0], Window::Week.range(&about))
                .missing
                .history,
            1
        );
    }
}
