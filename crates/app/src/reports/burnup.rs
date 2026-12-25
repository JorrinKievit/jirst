//! The completed work in a sprint next to all the work in it.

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

pub struct Burnup;

impl ReportView for Burnup {
    const REPORT: Report = Report::Burnup;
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
        let scope = sprint::line(&numbers.report, |step| step.scope);
        let done = sprint::line(&numbers.report, |step| step.done);
        // The other way up: from nothing to all the work there was at the start.
        let mut guide = sprint::guideline(&numbers.report);
        let all = guide.points.first().map_or(0., |first| first.1);
        guide
            .points
            .iter_mut()
            .for_each(|point| point.1 = all - point.1);
        let chart = sprint::time_chart(
            "Burnup chart",
            options.hides_days_off,
            numbers.seen(known),
            state,
        )
        .steps(Series::new("Work scope", ChartColour::Scope, scope))
        .steps(Series::new("Completed work", ChartColour::Done, done))
        .guide(guide);
        Chart::Time(chart)
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        sprint::changes(
            numbers.seen(known),
            &["Completed", "Scope"],
            |step, unit| {
                vec![
                    Cell::number(step.done, unit),
                    Cell::number(step.scope, unit),
                ]
            },
        )
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        sprint::points(&numbers.report)
    }
}
