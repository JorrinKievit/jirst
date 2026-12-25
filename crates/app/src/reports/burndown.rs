//! The work that is left in a sprint, step by step.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, Entity, WeakEntity};
use jirst_core::reports::Missing;

use super::{
    Opens, Report, Subject,
    frame::{Cell, Chart, Frame, ReportView, Section},
    known::Known,
    sprint::{self, Numbers, Options},
};
use crate::charts::{ChartColour, ChartState, Series};

pub struct Burndown;

/// The sprint report has it too.
pub fn chart(
    options: &Options,
    numbers: &Numbers,
    known: &Known,
    state: &Entity<ChartState>,
) -> Chart {
    let left = sprint::line(numbers, |step| step.left);
    let chart = sprint::time_chart("Burndown chart", options, numbers, known, state)
        .steps(Series::new("Remaining work", ChartColour::Remaining, left))
        .guide(sprint::guideline(numbers));
    Chart::Time(match &numbers.report.spent {
        Some(spent) => {
            let spent = spent.iter().map(|(at, time)| (sprint::seconds(*at), *time));
            chart.steps(Series::new("Time logged", ChartColour::Eight, spent))
        }
        None => chart,
    })
}

impl ReportView for Burndown {
    const REPORT: Report = Report::Burndown;
    type Options = Options;
    type Numbers = Numbers;

    fn choose(options: &mut Options, subject: &Subject) {
        sprint::choose(options, subject);
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        sprint::compute(options, known, now)
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.report.missing
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        sprint::notes(numbers)
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        Some(numbers.sprint.as_ref()?.name.clone())
    }

    fn controls(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        sprint::controls(options, numbers, known, frame)
    }

    fn chart(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        state: &Entity<ChartState>,
    ) -> Chart {
        chart(options, numbers, known, state)
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        sprint::changes(numbers, known, &["Up", "Down", "Left"], |step, unit| {
            let only = |it: f64| match it > 0. {
                true => Cell::number(it, unit),
                false => Cell::text(""),
            };
            vec![
                only(step.change),
                only(-step.change),
                Cell::number(step.left, unit),
            ]
        })
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        sprint::points(numbers)
    }
}
