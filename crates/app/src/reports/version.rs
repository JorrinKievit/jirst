//! How far a version is, and when it can go out.

use std::collections::HashSet;

use chrono::{Days, NaiveDate, Utc};
use jirst_core::reports::epic::{Prediction, Whole, WholeReport};

use super::{
    Report, Subject,
    epic::{Kind, Numbers, Said, Thing, day},
    known::Known,
};
use crate::charts::{TimeChart, day_start};

pub struct Versions;

/// The chart shows this many days after today, or twice what was before it. A date after that
/// would leave no room for what happened.
const AHEAD: u64 = 90;

fn furthest(report: &WholeReport) -> Option<NaiveDate> {
    let ahead = AHEAD.max(report.days.len() as u64 * 2);
    Some(report.days.last()?.day + Days::new(ahead))
}

/// "3 days", "5 weeks" or "14 months".
fn how_long(days: i64) -> String {
    let (count, one) = match days {
        ..14 => (days, "day"),
        14..60 => (days / 7, "week"),
        _ => (days / 30, "month"),
    };
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

impl Kind for Versions {
    const PROGRESS: Report = Report::Version;
    const BURNDOWN: Report = Report::ReleaseBurndown;
    const NAME: &'static str = "Version";
    const OVER: &'static str = "released";
    const NONE: &'static str = "The spaces of this board have no versions yet.";
    const EMPTY: &'static str =
        "Nothing on this board is in this version yet. Make it the fix version of some work.";

    /// Those of every space with work on the board, without the archive.
    fn all(known: &Known) -> Vec<Thing> {
        let items = known.items.iter().filter_map(|id| known.index.item(*id));
        let spaces = items.filter_map(|item| Some(item.first("project")?.id.to_string()));
        let (mut seen, mut all) = (HashSet::new(), Vec::new());
        let spaces = known.space.iter().cloned().chain(spaces);
        for space in spaces.filter(|space| seen.insert(space.clone())) {
            let name = known.names.space(&space).map(|it| it.name.to_string());
            let here = known.names.versions_of(&space);
            let here = here.filter(|(_, it)| it["archived"] != true);
            all.extend(here.map(|(id, it)| Thing {
                id: id.into(),
                name: it["name"].as_str().unwrap_or_default().into(),
                is_over: it["released"] == true,
                detail: name.clone(),
            }));
        }
        if seen.len() < 2 {
            all.iter_mut().for_each(|it| it.detail = None);
        }
        all.sort_by_key(|it| it.is_over);
        all
    }

    fn whole(id: &str) -> Option<Whole> {
        Some(Whole::Version(id.into()))
    }

    fn of(subject: &Subject) -> Option<String> {
        match subject {
            Subject::Version(id) => Some(id.clone()),
            _ => None,
        }
    }

    fn lead(numbers: &Numbers, known: &Known) -> Vec<Said> {
        let (Some(thing), Some(report)) = (&numbers.thing, &numbers.report) else {
            return Vec::new();
        };
        let is_open = !report.open.is_empty() || !report.without.is_empty();
        if thing.is_over || !is_open {
            return Vec::new();
        }
        let why = match report.release {
            Some(Prediction::Dates {
                early,
                expected,
                late,
            }) => {
                let planned = known.names.version_dates(&thing.id).1;
                let behind = planned.map(|it| (expected - it).num_days());
                let behind = behind.filter(|days| *days > 0);
                let than =
                    behind.map(|days| format!(", {} after the release date", how_long(days)));
                let first = Said {
                    text: format!("Expected on {}{}", day(expected), than.unwrap_or_default()),
                    is_bad: behind.is_some(),
                };
                let is_far = furthest(report).is_some_and(|it| expected > it);
                let where_to = if is_far {
                    ". The chart ends before that"
                } else {
                    ""
                };
                let (early, late) = (day(early), day(late));
                let ends =
                    format!("At the earliest on {early} and at the latest on {late}{where_to}");
                return vec![first, Said::new(ends)];
            }
            Some(Prediction::TooEarly) => "No expected date yet. At least 10% has to be done first",
            Some(Prediction::Never) => {
                "No expected date, because too little was completed since the start"
            }
            None => "No expected date, because the open work has no estimate above 0",
        };
        vec![Said::new(why)]
    }

    fn draw(chart: TimeChart, numbers: &Numbers, known: &Known) -> TimeChart {
        let (Some(thing), Some(report)) = (&numbers.thing, &numbers.report) else {
            return chart;
        };
        let (Some(first), Some(last)) = (report.days.first(), report.days.last()) else {
            return chart;
        };
        let zone = known.days.zone;
        let at = |day: NaiveDate| day_start(day, zone);
        let planned = known.names.version_dates(&thing.id).1;
        let furthest = furthest(report).unwrap_or(last.day);
        let mut end = planned.map_or(last.day, |day| day.clamp(last.day, furthest));
        let mut chart = chart;
        if let Some(Prediction::Dates {
            early,
            expected,
            late,
        }) = report.release
        {
            // Until the last day is over.
            let until = late.succ_opt().unwrap_or(late);
            // The words have a date that is too far away to draw.
            if expected <= furthest {
                end = end.max(until.min(furthest));
                chart = chart.mark(at(expected), "Expected");
                chart = chart.range(at(early), at(until), "From the earliest to the latest date");
            }
        }
        if let Some(planned) = planned {
            chart = chart.mark(at(planned), "Release date");
        }
        if last.day == known.days.day(Utc::now()) {
            chart = chart.mark(at(last.day), "Today");
        }
        chart.span(at(first.day), at(end))
    }

    fn planned(thing: &Thing, known: &Known) -> Vec<Said> {
        let release = if thing.is_over {
            "Released on"
        } else {
            "Release date"
        };
        let (start, end) = known.names.version_dates(&thing.id);
        let dates = [("Start date", start), (release, end)].into_iter();
        let dates = dates.filter_map(|(name, date)| Some(format!("{name} {}", day(date?))));
        dates.map(Said::new).collect()
    }
}
