//! How much work a team planned and completed in its last sprints.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, Entity, WeakEntity};
use jirst_core::reports::{Measure, Missing, velocity};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section},
    known::Known,
    sprint::{measure, measure_picker},
};
use crate::charts::{BarChart, ChartColour, ChartState, Series};

const NEEDS: &str =
    "Needs a completed sprint. Then you see what was planned next to what was completed.";

pub struct Velocity;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// `None` for what the board counts.
    by: Option<Measure>,
}

pub struct Numbers {
    by: Measure,
    by_name: String,
    velocity: velocity::Velocity,
    /// Of its sprints.
    names: Vec<String>,
}

#[cfg(test)]
impl Numbers {
    pub fn average(&self) -> Option<f64> {
        self.velocity.average
    }
}

impl ReportView for Velocity {
    const REPORT: Report = Report::Velocity;
    type Options = Options;
    type Numbers = Numbers;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let (by, by_name) = measure(options.by.as_ref(), known);
        let velocity = velocity::velocity(&known.about(now), &known.closed, &by);
        let name = |id: u64| {
            let found = known.closed.iter().find(|sprint| sprint.id == id);
            found.map(|sprint| sprint.name.clone()).unwrap_or_default()
        };
        let names = velocity.sprints.iter().map(|it| name(it.0)).collect();
        Numbers {
            by,
            by_name,
            velocity,
            names,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.velocity.missing
    }

    fn controls(
        _: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let set = |options: &mut Options, by| options.by = Some(by);
        vec![measure_picker(known, &numbers.by, set, frame)]
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let bars = |name, colour, value: fn(&(u64, f64, f64)) -> f64| {
            let all = numbers.velocity.sprints.iter().enumerate();
            Series::new(name, colour, all.map(|(at, it)| (at as f64, value(it))))
        };
        let names = numbers.names.iter().cloned();
        let chart = BarChart::new(state, "Velocity chart", NEEDS, names)
            .unit(known.unit(&numbers.by))
            .axis(numbers.by_name.clone())
            .bars(bars("Commitment", ChartColour::Quiet, |it| it.1))
            .bars(bars("Completed", ChartColour::Done, |it| it.2));
        Chart::Bars(match numbers.velocity.average {
            Some(average) => chart.across(average, "Average completed"),
            None => chart,
        })
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&numbers.by);
        let all = numbers.velocity.sprints.iter().zip(&numbers.names);
        let rows = all
            .enumerate()
            .map(|(at, ((id, committed, completed), name))| Row {
                is_sum: false,
                cells: vec![
                    Cell::new(name.clone(), Look::Link),
                    Cell::number(*committed, unit),
                    Cell::number(*completed, unit),
                ],
                opens: Opens::Sprint(*id),
                at: Some(at as f64),
            });
        vec![Section {
            title: None,
            columns: vec![
                // The numbers stay close to the name in a wide window.
                Column::new("Sprint", Some(280.)),
                Column::number("Commitment", 104.),
                Column::number("Completed", 104.),
            ],
            rows: rows.collect(),
        }]
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        let sprints = numbers.velocity.sprints.iter().enumerate();
        let sprints = sprints.map(|(at, (id, ..))| (at as f64, Opens::Sprint(*id)));
        sprints.collect()
    }
}
