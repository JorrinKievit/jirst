//! What the reports per day, week and so on have in common. Each of them only says what it counts.

use std::marker::PhantomData;

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{AnyElement, Entity, IntoElement, SharedString, WeakEntity};
use jirst_core::{
    dashboards::MarkedVersions,
    log::Logged,
    reports::{Missing, Source, over_time::Period},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section, picker},
    known::{Known, Scope},
    source::{DaysField, SourceField, name_of},
    sprint::seconds,
};
use crate::charts::{BarChart, ChartColour, ChartState, Series, TimeChart, Unit, day_start};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// `None` for the space of the board.
    pub source: Option<Source>,
    pub per: Period,
    pub days: u16,
    pub add_up: bool,
    /// Whether the open work is in the chart.
    pub trend: bool,
    pub versions: MarkedVersions,
    /// The id of a field with a date.
    pub field: Option<String>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            source: None,
            per: Period::Day,
            days: 30,
            add_up: false,
            trend: false,
            versions: MarkedVersions::default(),
            field: None,
        }
    }
}

impl Options {
    /// Never more than the period allows.
    pub fn days(&self) -> u16 {
        self.days.clamp(1, self.per.most_days())
    }
}

pub fn scope(source: &Option<Source>) -> Scope {
    source.clone().map_or(Scope::Space, Scope::Of)
}

/// Which work items are missing. Only with `past` does their history matter.
pub fn missing(known: &Known, now: DateTime<Utc>, past: bool) -> Missing {
    let about = known.about(now);
    let missing = Missing::of(&about, &[Logged::Resolution]);
    Missing {
        history: if past { missing.history } else { 0 },
        ..missing
    }
}

/// The name of the source, for the picture and the file.
pub fn subject(known: &Known) -> Option<String> {
    name_of(known.source.as_ref()?, &known.names)
}

/// One number per period.
pub struct Line {
    pub name: SharedString,
    /// `None` when it is only in the table.
    pub colour: Option<ChartColour>,
    /// `NAN` where there is nothing to say.
    pub values: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Lines,
    /// On top of each other.
    Bars,
}

pub struct Periods {
    pub shape: Shape,
    /// What the numbers in the chart are.
    pub axis: SharedString,
    pub at: Vec<DateTime<Utc>>,
    pub lines: Vec<Line>,
    /// The work items behind each period.
    pub items: Vec<Vec<u64>>,
    /// Moments with a name.
    pub marks: Vec<(NaiveDate, String)>,
}

pub struct Numbers {
    per: Period,
    missing: Missing,
    subject: Option<String>,
    periods: Periods,
}

#[cfg(test)]
impl Numbers {
    pub fn marks(&self) -> Vec<&str> {
        self.periods.marks.iter().map(|it| &*it.1).collect()
    }

    /// The names of what is in the chart.
    pub fn drawn(&self) -> Vec<&str> {
        let lines = self.periods.lines.iter();
        lines
            .filter(|it| it.colour.is_some())
            .map(|it| &*it.name)
            .collect()
    }
}

/// What a report per period adds to [`Over`].
pub trait OverTime: Sized + 'static {
    const REPORT: Report;
    const WHY_EMPTY: &'static str = "There are no work items to count here.";
    /// Whether the numbers come from the history of the work items.
    const NEEDS_PAST: bool = false;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods;
    /// The choices that the others don't have.
    fn controls(_: &Options, _: &Known, _: &WeakEntity<Frame<Over<Self>>>) -> Vec<AnyElement> {
        Vec::new()
    }
}

pub struct Over<T>(PhantomData<T>);

pub fn per_name(per: Period) -> &'static str {
    match per {
        Period::Hour => "Hour",
        Period::Day => "Day",
        Period::Week => "Week",
        Period::Month => "Month",
        Period::Quarter => "Quarter",
        Period::Year => "Year",
    }
}

/// How a period is written, and the same for a spreadsheet.
fn name(at: DateTime<Utc>, per: Period, known: &Known) -> (String, String) {
    let at = at.with_timezone(&known.days.zone);
    let short = match per {
        Period::Hour => at.format("%-d %b, %H:%M").to_string(),
        Period::Day | Period::Week => at.format("%-d %b %Y").to_string(),
        Period::Month => at.format("%b %Y").to_string(),
        Period::Quarter => {
            let quarter = chrono::Datelike::month0(&at) / 3 + 1;
            format!("Q{quarter} {}", at.format("%Y"))
        }
        Period::Year => at.format("%Y").to_string(),
    };
    let pattern = match per {
        Period::Hour => "%Y-%m-%d %H:%M",
        _ => "%Y-%m-%d",
    };
    (short, at.format(pattern).to_string())
}

impl<T: OverTime> ReportView for Over<T> {
    const REPORT: Report = T::REPORT;
    const HAS_DAYS_OFF: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn scope(options: &Options) -> Scope {
        scope(&options.source)
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let periods = T::compute(options, known, now);
        Numbers {
            per: options.per,
            missing: missing(known, now, T::NEEDS_PAST),
            subject: subject(known),
            periods,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.missing
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        numbers.subject.clone()
    }

    fn controls(
        options: &Options,
        _: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let mut all: Vec<AnyElement> = source_field(&options.source, known, frame, |it, source| {
            it.source = Some(source);
        });
        let periods = Period::ALL.map(|per| (per_name(per).into(), per)).into();
        let set = |options: &mut Options, per: Period| {
            options.per = per;
            options.days = options.days();
        };
        all.push(picker("per", "Per", periods, &options.per, set, frame));
        let days = DaysField {
            now: options.days(),
            most: options.per.most_days(),
            set: |options: &mut Options, days| options.days = days,
            frame: frame.clone(),
        };
        all.push(days.into_any_element());
        all.extend(T::controls(options, known, frame));
        all
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let periods = &numbers.periods;
        let name_of = T::REPORT.name();
        let is_empty = known.items.is_empty();
        let drawn = periods.lines.iter();
        let drawn = drawn.filter_map(|line| Some((line, line.colour?)));
        let drawn = drawn.filter(|_| !is_empty);
        match periods.shape {
            Shape::Lines => {
                let zone = known.days.zone;
                let chart = TimeChart::new(state, name_of, T::WHY_EMPTY, zone);
                let chart = chart.axis(periods.axis.clone());
                let chart = drawn.fold(chart, |chart, (line, colour)| {
                    let points = periods.at.iter().zip(&line.values);
                    let points = points.map(|(at, value)| (seconds(*at), *value));
                    chart.line(Series::new(line.name.clone(), colour, points))
                });
                let marks = periods.marks.iter().filter(|_| !is_empty);
                Chart::Time(marks.fold(chart, |chart, (day, name)| {
                    chart.mark(day_start(*day, zone), name.clone())
                }))
            }
            Shape::Bars => {
                let days = periods.at.last().zip(periods.at.first());
                let is_long = days.is_some_and(|(last, first)| (*last - *first).num_days() > 365);
                let places = periods.at.iter().map(|at| match numbers.per {
                    // The year would only be cut off.
                    Period::Day | Period::Week if !is_long => {
                        let at = at.with_timezone(&known.days.zone);
                        at.format("%-d %b").to_string()
                    }
                    per => name(*at, per, known).0,
                });
                let chart = BarChart::new(state, name_of, T::WHY_EMPTY, places);
                let chart = chart.axis(periods.axis.clone());
                let chart = drawn.fold(chart, |chart, (line, colour)| {
                    let points = line.values.iter().enumerate();
                    let points = points.filter(|(_, value)| !value.is_nan());
                    let points = points.map(|(at, value)| (at as f64, *value));
                    chart.bars(Series::new(line.name.clone(), colour, points))
                });
                let several = periods.lines.iter().filter(|it| it.colour.is_some());
                Chart::Bars(match several.count() {
                    0 | 1 => chart,
                    _ => chart.stacked(),
                })
            }
        }
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        if known.items.is_empty() {
            return Vec::new();
        }
        let periods = &numbers.periods;
        let first = match numbers.per {
            Period::Week => "Week of",
            per => per_name(per),
        };
        let mut columns = vec![Column::new(first, None)];
        let numbered = periods.lines.iter();
        columns.extend(numbered.map(|line| Column::number(line.name.clone(), 136.)));
        let points = Self::points(numbers).into_iter();
        let rows = points.enumerate().map(|(at, (x, opens))| {
            let (name, value) = name(periods.at[at], numbers.per, known);
            let mut cells = vec![Cell {
                value: Some(value),
                ..Cell::new(name, Look::Link)
            }];
            let numbers = periods.lines.iter().map(|line| line.values[at]);
            cells.extend(numbers.map(|it| match it.is_nan() {
                true => Cell::text("–"),
                false if it < 1. => Cell::number(it, Unit::Number),
                false => Cell::number((it * 10.).round() / 10., Unit::Number),
            }));
            Row {
                cells,
                opens,
                at: Some(x),
            }
        });
        vec![Section {
            title: None,
            columns,
            // What happened last matters most, and there can be 300.
            rows: rows.rev().collect(),
        }]
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        let periods = &numbers.periods;
        let all = periods.at.iter().enumerate().map(|(place, at)| {
            let x = match periods.shape {
                Shape::Lines => seconds(*at),
                Shape::Bars => place as f64,
            };
            let items = periods.items.get(place).cloned().unwrap_or_default();
            (x, Opens::Items(items))
        });
        all.collect()
    }
}

/// The first choice of nearly every report about work items.
pub fn source_field<R: ReportView>(
    chosen: &Option<Source>,
    known: &Known,
    frame: &WeakEntity<Frame<R>>,
    set: fn(&mut R::Options, Source),
) -> Vec<AnyElement> {
    // What was chosen just now can still be on its way.
    let now = chosen.clone().or_else(|| known.source.clone());
    let field = now.map(|now| SourceField::new(now, set, frame).into_any_element());
    field.into_iter().collect()
}
