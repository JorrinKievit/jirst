//! The work that is left in a sprint, step by step.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, Entity, WeakEntity};
use jirst_core::reports::Missing;

use super::{
    Opens, Report, Subject,
    frame::{Cell, Chart, Frame, ReportView, Section},
    known::Known,
    sprint::{self, Numbers, Options, Seen},
};
use crate::charts::{ChartColour, ChartState, Series};

pub struct Burndown;

/// The sprint report has it too, and a gadget.
pub fn chart(hides_days_off: bool, seen: Seen, state: &Entity<ChartState>) -> Chart {
    let left = sprint::line(seen.report, |step| step.left);
    let chart = sprint::time_chart("Burndown chart", hides_days_off, seen, state)
        .steps(Series::new("Remaining work", ChartColour::Remaining, left))
        .guide(sprint::guideline(seen.report));
    Chart::Time(match &seen.report.spent {
        Some(spent) => {
            let spent = spent.iter().map(|(at, time)| (sprint::seconds(*at), *time));
            chart.steps(Series::new("Time logged", ChartColour::Eight, spent))
        }
        None => chart,
    })
}

/// What happened, step by step.
pub fn sections(seen: Seen) -> Vec<Section> {
    sprint::changes(seen, &["Up", "Down", "Left"], |step, unit| {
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
        sprint::notes(&numbers.report, &numbers.by)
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
        chart(options.hides_days_off, numbers.seen(known), state)
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        sections(numbers.seen(known))
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        sprint::points(&numbers.report)
    }
}
