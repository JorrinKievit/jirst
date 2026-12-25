//! How old open work is, and how long it takes to resolve work.

use chrono::{DateTime, Utc};
use jirst_core::reports::over_time;

use super::{
    Report,
    known::Known,
    over_time::{Line, Options, OverTime, Periods, Shape},
};
use crate::charts::ChartColour;

/// The average of nothing isn't 0.
fn average(count: usize, value: f64) -> f64 {
    if count == 0 { f64::NAN } else { value }
}

pub struct AverageAge;

impl OverTime for AverageAge {
    const REPORT: Report = Report::AverageAge;
    const NEEDS_PAST: bool = true;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let all = over_time::average_age(&known.items, &about, options.per, options.days());
        Periods {
            shape: Shape::Bars,
            axis: "Average age of open work items, in days".into(),
            at: all.iter().map(|it| it.0).collect(),
            lines: vec![
                Line {
                    name: "Open work items".into(),
                    colour: None,
                    values: all.iter().map(|it| it.1 as f64).collect(),
                },
                Line {
                    name: "Average age (days)".into(),
                    colour: Some(ChartColour::One),
                    values: all.iter().map(|it| average(it.1, it.2)).collect(),
                },
            ],
            // ponytail: the core only counts them. Have it list them if someone wants to open them.
            items: Vec::new(),
            marks: Vec::new(),
        }
    }
}

pub struct ResolutionTime;

impl OverTime for ResolutionTime {
    const REPORT: Report = Report::ResolutionTime;
    const WHY_EMPTY: &'static str = "Nothing was resolved in this period.";

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let all = over_time::resolution_time(&known.items, &about, options.per, options.days());
        Periods {
            shape: Shape::Bars,
            axis: "Average time to resolve, in days".into(),
            at: all.iter().map(|it| it.at).collect(),
            lines: vec![
                Line {
                    name: "Resolved".into(),
                    colour: None,
                    values: all.iter().map(|it| it.items.len() as f64).collect(),
                },
                Line {
                    name: "Average time (days)".into(),
                    colour: Some(ChartColour::One),
                    values: all
                        .iter()
                        .map(|it| average(it.items.len(), it.value))
                        .collect(),
                },
            ],
            items: all.into_iter().map(|it| it.items).collect(),
            marks: Vec::new(),
        }
    }
}
