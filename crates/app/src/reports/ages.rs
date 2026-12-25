//! How old open work is, and how long it takes to resolve work.

use chrono::{DateTime, Utc};
use jirst_core::reports::over_time::{self, Bar};

use super::{
    Report,
    known::Known,
    over_time::{Behind, Line, Options, OverTime, Periods, Shape},
};
use crate::charts::ChartColour;

/// The average of nothing isn't 0.
fn average(count: usize, value: f64) -> f64 {
    if count == 0 { f64::NAN } else { value }
}

pub fn ages(all: &over_time::Ages) -> Periods {
    let periods = all.periods.iter();
    Periods {
        shape: Shape::Bars,
        axis: "Average age of open work items, in days".into(),
        at: periods.clone().map(|it| it.0).collect(),
        lines: vec![
            Line {
                name: "Open work items".into(),
                colour: None,
                values: periods.clone().map(|it| it.1 as f64).collect(),
            },
            Line {
                name: "Average age (days)".into(),
                colour: Some(ChartColour::One),
                values: periods.map(|it| average(it.1, it.2)).collect(),
            },
        ],
        behind: Behind::Open(all.clone()),
        marks: Vec::new(),
    }
}

/// How long something took. `names` are of the axis, of what is counted and of the average.
pub fn took(all: &[Bar], [axis, counted, name]: [&'static str; 3]) -> Periods {
    let count = |it: &Bar| it.items.len();
    Periods {
        shape: Shape::Bars,
        axis: axis.into(),
        at: all.iter().map(|it| it.at).collect(),
        lines: vec![
            Line {
                name: counted.into(),
                colour: None,
                values: all.iter().map(|it| count(it) as f64).collect(),
            },
            Line {
                name: name.into(),
                colour: Some(ChartColour::One),
                values: all.iter().map(|it| average(count(it), it.value)).collect(),
            },
        ],
        behind: Behind::Each(all.iter().map(|it| it.items.clone()).collect()),
        marks: Vec::new(),
    }
}

pub const TO_RESOLVE: [&str; 3] = [
    "Average time to resolve, in days",
    "Resolved",
    "Average time (days)",
];

pub struct AverageAge;

impl OverTime for AverageAge {
    const REPORT: Report = Report::AverageAge;
    const NEEDS_PAST: bool = true;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let (per, days) = (options.per, options.days());
        ages(&over_time::average_age(&known.items, &about, per, days))
    }
}

pub struct ResolutionTime;

impl OverTime for ResolutionTime {
    const REPORT: Report = Report::ResolutionTime;
    const WHY_EMPTY: &'static str = "Nothing was resolved in this period.";

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let (per, days) = (options.per, options.days());
        let all = over_time::resolution_time(&known.items, &about, per, days);
        took(&all, TO_RESOLVE)
    }
}
