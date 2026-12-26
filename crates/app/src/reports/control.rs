//! Control chart: how long each work item was in the chosen columns, with the rolling average.

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Entity, Role, SharedString, WeakEntity,
    assets::IconName,
    base::TestSupportExt,
    component::{button::Button, h_flex},
    div,
    prelude::*,
};
use jirst_core::reports::{About, Days, Missing, Window as Time, control};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, ReportView, Row, Section, item_cells, item_columns},
    known::Known,
    refine::{self, Refine, Refined},
    source::switch,
    sprint::seconds,
};
use crate::{
    board::card::shown_key,
    charts::{Band, ChartColour, ChartState, Dot, DotChart, Place, Series, Unit},
    releases::work_items,
    theme::ActiveRoles,
};

/// Dots that are drawn this close are one, in pixels.
const CLOSE: f32 = 6.;

pub struct ControlChart;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub time: Time,
    /// What that was before someone zoomed in.
    pub before: Option<Time>,
    pub refine: Refine,
    pub counts_days_off: bool,
}

pub struct Numbers {
    control: control::Control,
    /// From when until when, in seconds.
    span: (f64, f64),
    subject: String,
    refined: Refined,
}

#[cfg(test)]
impl Numbers {
    pub fn items(&self) -> Vec<(u64, f64)> {
        let dots = self.control.dots.iter();
        dots.map(|dot| (dot.items[0], dot.days)).collect()
    }
}

/// "1 day" or "2.5 days".
pub fn write_days(days: f64) -> String {
    match &*Unit::Days.write(days) {
        "1" => "1 day".into(),
        text => format!("{text} days"),
    }
}

/// The time of a dot for several is the one in the middle of them.
fn together(items: &[u64]) -> SharedString {
    format!("{}, average", work_items(items.len())).into()
}

/// A chart of how long things took. Dots that are close to each other are one.
pub fn dots(
    label: &'static str,
    why_empty: &'static str,
    dots: &[control::Dot],
    known: &Known,
    state: &Entity<ChartState>,
) -> DotChart {
    let name = |items: &[u64]| -> SharedString {
        match items {
            [item] => {
                let item = known.index.item(*item);
                item.map(|it| shown_key(&it.key)).unwrap_or_default()
            }
            _ => together(items),
        }
    };
    let dot = |dot: &control::Dot, name: SharedString| Dot {
        x: seconds(dot.at),
        y: dot.days,
        name,
        items: dot.items.clone(),
    };
    let drawn: Vec<_> = dots.iter().map(|it| dot(it, name(&it.items))).collect();
    let (all, names) = (dots.to_vec(), drawn.clone());
    DotChart::new(state, label, why_empty, known.days.zone, "Work item", drawn)
        .axis("Elapsed time, in days")
        .unit(Unit::Days)
        .group(move |place: Place| {
            let close = |one: &control::Dot, other: &control::Dot| {
                let (one, other) = (
                    place(seconds(one.at), one.days),
                    place(seconds(other.at), other.days),
                );
                (one.0 - other.0).hypot(one.1 - other.1) <= CLOSE
            };
            let found = control::cluster(&all, close).into_iter();
            let found = found.map(|it| {
                let name = match &it.items[..] {
                    [item] => names.iter().find(|dot| dot.items == [*item]),
                    _ => None,
                };
                let name = name.map(|dot| dot.name.clone());
                dot(&it, name.unwrap_or_else(|| together(&it.items)))
            });
            found.collect()
        })
}

/// A work item in the table, with when it was done and how long it took.
pub fn row(item: u64, at: DateTime<Utc>, days: f64, known: &Known) -> Row {
    let mut cells = item_cells(item, None, known);
    cells.push(Cell::moment(at, known.days.zone));
    cells.push(Cell {
        value: Some(((days * 100.).round() / 100.).to_string()),
        ..Cell::text(write_days(days))
    });
    Row {
        is_sum: false,
        cells,
        opens: Opens::Items(vec![item]),
        at: Some(seconds(at)),
    }
}

pub fn columns(at: &'static str) -> Vec<Column> {
    let mut columns = item_columns();
    columns.push(Column::new(at, Some(160.)).extra());
    columns.push(Column::number("Elapsed time", 128.));
    columns
}

impl ReportView for ControlChart {
    const REPORT: Report = Report::Control;
    const CAN_ZOOM: bool = true;
    type Options = Options;
    type Numbers = Numbers;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let refined = options.refine.apply(known, refine::in_progress, now);
        let every_day = Days {
            zone: known.days.zone,
            off: Vec::new(),
        };
        let about = known.about(now);
        let about = About {
            items: &refined.items,
            days: match options.counts_days_off {
                true => &every_day,
                false => about.days,
            },
            ..about
        };
        let range = options.time.range(&about);
        let span = (seconds(range.start), seconds(range.end));
        Numbers {
            control: control::control(&about, &refined.columns, range),
            span,
            subject: refine::time_name(options.time),
            refined,
        }
    }

    fn zoom(options: &mut Options, (from, to): (NaiveDate, NaiveDate)) {
        // Further in goes back to the start too.
        options.before.get_or_insert(options.time);
        options.time = Time::Own(from, to);
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.control.missing
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        numbers.refined.notes.clone()
    }

    fn asks(numbers: &Numbers) -> &[String] {
        &numbers.refined.asks
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        Some(numbers.subject.clone())
    }

    fn controls(
        options: &Options,
        _: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let set = |options: &mut Options, time| (options.time, options.before) = (time, None);
        let mut all = refine::times(options.time, known, set, frame);
        if options.before.is_some() {
            let frame = frame.clone();
            let out = Button::new("zoom-out")
                .icon(IconName::ZoomOut)
                .label("Zoom out");
            // First, so the other choices stay in their place.
            let out = out.on_click(move |_, window, cx| {
                let _ = frame.update(cx, |frame, cx| {
                    let out = |options: &mut Options| {
                        options.time = options.before.take().unwrap_or(options.time);
                    };
                    frame.change(out, cx);
                    frame.focus_chart(window, cx);
                });
            });
            all.insert(0, out.into_any_element());
        }
        all.push(refine::control(
            &options.refine,
            known,
            refine::in_progress,
            |options| &mut options.refine,
            frame,
        ));
        all.push(switch(
            "days-off",
            "Days off count too",
            options.counts_days_off,
            |options: &mut Options, on| options.counts_days_off = on,
            frame,
        ));
        all
    }

    fn head(numbers: &Numbers, _: &Known, cx: &App) -> Option<AnyElement> {
        let control = &numbers.control;
        let (average, median) = (control.average?, control.median?);
        let facts = [
            ("Average", write_days(average)),
            ("Median", write_days(median)),
            ("Counted", work_items(control.dots.len())),
        ];
        let label = facts
            .each_ref()
            .map(|(name, value)| format!("{name} {value}"));
        let facts = facts.map(|(name, value)| {
            h_flex()
                .gap_1p5()
                .child(div().text_color(cx.roles().text_muted).child(name))
                .child(value)
        });
        let head = h_flex()
            .id("control-facts")
            .role(Role::Group)
            .aria_label(label.join(", "))
            .test_support();
        let head = head.flex_wrap().gap_x_4().gap_y_1().text_sm();
        Some(head.children(facts).into_any_element())
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let control = &numbers.control;
        let why = match numbers.refined.columns.is_empty() {
            true => "No column is on. Turn one on under Refine.",
            false => {
                "No work item left the chosen columns in this time. Choose a longer time, or \
                 other columns under Refine."
            }
        };
        let line = control.line.iter().map(|it| (seconds(it.0), it.1));
        let band = control.line.iter();
        let band = band.map(|(at, middle, spread)| {
            let low = (middle - spread).max(0.);
            (seconds(*at), low, middle + spread)
        });
        let chart = dots(Self::REPORT.name(), why, &control.dots, known, state)
            .span(numbers.span.0, numbers.span.1);
        let chart = match control.line.len() {
            // It would only lie over the dot.
            0 | 1 => chart,
            _ => chart
                .band(Band {
                    name: "Standard deviation".into(),
                    colour: ChartColour::Three,
                    points: band.collect(),
                })
                .line(Series::new("Rolling average", ChartColour::Three, line)),
        };
        let chart = match control.average {
            Some(average) => chart.across(average, "Average"),
            None => chart,
        };
        Chart::Dots(match control.cube_root {
            true => chart.cube_root(),
            false => chart,
        })
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let mut dots: Vec<_> = numbers.control.dots.iter().collect();
        // What took long is what someone looks for.
        dots.sort_by(|a, b| b.days.total_cmp(&a.days));
        let rows = dots
            .into_iter()
            .map(|dot| row(dot.items[0], dot.at, dot.days, known));
        vec![Section {
            title: None,
            columns: columns("Left the chosen columns"),
            rows: rows.collect(),
        }]
    }

    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}
