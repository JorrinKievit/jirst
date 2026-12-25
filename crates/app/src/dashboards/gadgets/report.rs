//! The report about the same thing as a gadget.

use jirst_core::{
    dashboards::{Filled, GadgetKind, Setup},
    reports::{Source, over_time::Period},
};
use serde::Serialize;

use crate::{
    reports::{Report, Subject, over_time, pie, sprint},
    screens::Screen,
};

/// With the same choices as the gadget. A report is always on a board: `board` when the gadget
/// isn't about one. `None` without a report about this.
pub fn report(
    kind: &GadgetKind,
    setup: &Setup,
    filled: &Filled,
    board: Option<String>,
) -> Option<Screen> {
    let source = setup.source.clone();
    let over_time = |report, add_up| {
        let options = over_time::Options {
            source: source.clone(),
            per: setup.period.unwrap_or(Period::Day),
            days: setup.days.unwrap_or(30),
            add_up: setup.add_up.unwrap_or(add_up),
            trend: setup.trend.unwrap_or(false),
            versions: setup.versions.unwrap_or_default(),
            field: setup.date_field.clone(),
        };
        (report, stored(&options))
    };
    let shares = |report| {
        let options = pie::Options {
            source: source.clone(),
            field: setup.field.clone(),
            which: setup.which_time,
        };
        (report, stored(&options))
    };
    let (report, about) = match kind.id {
        "pie-chart-gadget" => shares(Report::Pie),
        "workloadpie-gadget" => shares(Report::WorkloadPie),
        "created-vs-resolved-issues-chart-gadget" => over_time(Report::CreatedResolved, true),
        "recently-created-chart-gadget" => over_time(Report::RecentlyCreated, false),
        "resolution-time-gadget" => over_time(Report::ResolutionTime, false),
        "average-age-chart-gadget" => over_time(Report::AverageAge, false),
        "time-since-chart-gadget" => over_time(Report::TimeSince, false),
        "greenhopper-gadget-sprint-burndown" => {
            let options = sprint::Options {
                sprint: match filled {
                    Filled::Burndown { sprint, .. } => Some(sprint.id),
                    _ => None,
                },
                ..sprint::Options::default()
            };
            (Report::Burndown, stored(&options))
        }
        _ => return None,
    };
    let own = match &setup.source {
        Some(Source::Board(id)) => Some(id.clone()),
        _ => setup.board.clone(),
    };
    Some(Screen::Reports {
        board: own.or(board)?,
        report: Some(report),
        about: Some(Subject::Choices(about?)),
    })
}

fn stored(options: &impl Serialize) -> Option<String> {
    serde_json::to_string(options).ok()
}
