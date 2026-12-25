//! A list of work items per value of a field.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, App, Entity, WeakEntity};
use jirst_core::reports::{
    Missing, Source,
    count::{Slice, by_field},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Chart, Frame, ReportView, Row, Section, item_cells, item_columns, nothing_here},
    known::{Known, MOST, Scope},
    over_time::{missing, scope, source_field, subject},
    pie::{field_of, field_picker, title_of},
};
use crate::{charts::ChartState, shell::thousands};

pub struct GroupBy;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// `None` for the space of the board.
    source: Option<Source>,
    /// The id of a field.
    field: Option<String>,
}

pub struct Numbers {
    missing: Missing,
    subject: Option<String>,
    field: String,
    groups: Vec<Slice>,
    /// How many didn't fit.
    left_out: usize,
}

impl ReportView for GroupBy {
    const REPORT: Report = Report::GroupBy;
    const HAS_DAYS_OFF: bool = false;
    const HAS_CHART: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn scope(options: &Options) -> Scope {
        scope(&options.source)
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let field = field_of(&options.field, known);
        let shown = &known.items[..known.items.len().min(MOST)];
        Numbers {
            missing: missing(known, now, false),
            subject: subject(known),
            groups: by_field(shown, &field, &known.about(now).lookup()),
            left_out: known.items.len() - shown.len(),
            field,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.missing
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        let note = || {
            let (most, all) = (MOST as u64, (MOST + numbers.left_out) as u64);
            format!(
                "Only the first {} of {} work items are here",
                thousands(most),
                thousands(all)
            )
        };
        (numbers.left_out > 0).then(note).into_iter().collect()
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        numbers.subject.clone()
    }

    fn controls(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let mut all = source_field(&options.source, known, frame, |it, source| {
            it.source = Some(source);
        });
        let set = |options: &mut Options, field| options.field = Some(field);
        all.push(field_picker(&numbers.field, known, set, frame));
        all
    }

    fn head(numbers: &Numbers, _: &Known, _: &App) -> Option<AnyElement> {
        let is_empty = numbers.groups.is_empty();
        is_empty.then(|| nothing_here("No work items", "Nothing matches this choice.".into(), None))
    }

    fn chart(_: &Options, _: &Numbers, _: &Known, _: &Entity<ChartState>) -> Chart {
        Chart::Nothing
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let groups = numbers.groups.iter().map(|group| Section {
            title: Some(title_of(group, &numbers.field)),
            columns: item_columns(),
            rows: group
                .items
                .iter()
                .map(|id| Row {
                    cells: item_cells(*id, None, known),
                    opens: Opens::Items(vec![*id]),
                    at: None,
                })
                .collect(),
        });
        groups.collect()
    }

    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}
