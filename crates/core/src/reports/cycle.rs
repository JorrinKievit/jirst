//! Cycle time: from the first move into "In progress" to the last one to "Done". These are the
//! categories of the statuses, whatever the columns of the board are.

use chrono::{DateTime, Days, NaiveDate, Utc};

use super::{About, Missing, length, median, stays};
use crate::log::Logged;

/// The chosen week and the 12 before it.
const WEEKS: u64 = 13;
/// In days. Work that took this long says nothing about how a team works.
const TOO_LONG: f64 = 365.;

pub struct Cycle {
    /// The first day of each week with the median of what was finished in it, in days.
    pub weeks: Vec<(NaiveDate, Option<f64>)>,
    /// The median of everything in the 12 weeks before the last one.
    pub before: Option<f64>,
    /// What was finished in the last of those weeks, the longest first.
    pub items: Vec<Finished>,
    pub missing: Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub item: u64,
    pub at: DateTime<Utc>,
    pub days: f64,
}

/// `week` is any day in the last week.
pub fn cycle(about: &About, week: NaiveDate) -> Cycle {
    let first_day = about.names.week_start();
    let start = |day: NaiveDate| day.week(first_day).first_day();
    let last = start(week);
    let weeks = (0..WEEKS).rev().map(|back| last - Days::new(back * 7));
    let mut weeks: Vec<(NaiveDate, Vec<Finished>)> = weeks.map(|day| (day, vec![])).collect();

    let lookup = about.lookup();
    for item in lookup.items(about.items) {
        let (mut began, mut done) = (None, None);
        for stay in stays(&lookup, item, about.now) {
            match about.names.status_category(stay.status) {
                // From one finished status to another isn't a new end.
                Some("done") => done = done.or(Some(stay.from)),
                category => {
                    done = None;
                    if category == Some("indeterminate") {
                        began = began.or(Some(stay.from));
                    }
                }
            }
        }
        let Some((began, done)) = began.zip(done) else {
            continue;
        };
        let (days, week) = (length(began, done), start(about.days.day(done)));
        let at = weeks.iter_mut().find(|(day, _)| *day == week);
        if let Some((_, items)) = at.filter(|_| days < TOO_LONG) {
            items.push(Finished {
                item: item.id,
                at: done,
                days,
            });
        }
    }
    let before = weeks
        .iter()
        .take(weeks.len() - 1)
        .flat_map(|(_, items)| items);
    let before = median(&mut before.map(|it| it.days).collect::<Vec<_>>());
    let mut items = weeks.last().map_or(vec![], |(_, items)| items.clone());
    items.sort_by(|a, b| b.days.total_cmp(&a.days));
    let middle =
        |items: Vec<Finished>| median(&mut items.into_iter().map(|it| it.days).collect::<Vec<_>>());
    Cycle {
        weeks: weeks
            .into_iter()
            .map(|(day, items)| (day, middle(items)))
            .collect(),
        before,
        items,
        missing: Missing::of(about, &[Logged::Status]),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Weekday;
    use serde_json::json;

    use super::*;
    use crate::{
        jql::Names,
        reports::made::{Made, at, date},
        store::WEEK_START,
    };

    fn times(all: &Cycle) -> Vec<(u64, f64)> {
        all.items.iter().map(|it| (it.item, it.days)).collect()
    }

    #[test]
    fn cycle_weeks() {
        let none = || json!({});
        let mut made = Made::new(&[
            // From the first move into progress to the last one to done, in the week of the 21st.
            (
                "1@12-01T09 3@12-02T09 2@12-05T09 4@12-20T09 2@12-22T09",
                none(),
            ),
            ("3@12-20T09 2@12-21T09", none()),
            ("3@12-20T09 5@12-23T09", none()),
            // Not finished, never in progress, and longer than a year.
            ("3@12-20T09 2@12-21T09 3@12-22T09", none()),
            ("1@12-20T09 2@12-21T09", none()),
            ("3@2025-12-01T09 2@12-22T09", none()),
            // From one finished status to another.
            ("3@12-08T09 2@12-10T09 5@12-22T09", none()),
            // Sunday the 20th.
            ("3@12-16T09 2@12-20T09", none()),
        ]);
        let all = cycle(&made.about(), date("2026-12-24"));
        assert_eq!(times(&all), [(1, 20.), (3, 3.), (2, 1.)]);
        assert_eq!(all.items[0].at, at("12-22T09"));
        // Of 2 and 4 days.
        assert_eq!((all.weeks.len(), all.before), (13, Some(3.)));
        assert_eq!(all.weeks[12], (date("2026-12-21"), Some(3.)));
        assert_eq!(all.weeks[11], (date("2026-12-14"), Some(4.)));
        assert_eq!(all.weeks[10], (date("2026-12-07"), Some(2.)));
        assert_eq!(all.weeks[0], (date("2026-09-28"), None));

        // Another week, and one that starts on Sunday.
        let all = cycle(&made.about(), date("2026-12-20"));
        assert_eq!(
            (all.weeks[12].0, &*times(&all)),
            (date("2026-12-14"), &[(8, 4.)][..])
        );
        made.store.set_setting(WEEK_START, "Sun").unwrap();
        made.names = Names::load(&made.store, "me").unwrap();
        assert_eq!(made.names.week_start(), Weekday::Sun);
        let all = cycle(&made.about(), date("2026-12-24"));
        assert_eq!(all.weeks[12].0, date("2026-12-20"));
        assert_eq!(times(&all), [(1, 20.), (8, 4.), (3, 3.), (2, 1.)]);
    }
}
