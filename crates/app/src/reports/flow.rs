//! Cumulative flow diagram: how many work items were in each column, day by day.

use chrono::{DateTime, Days, Utc};
use gpui_kit::{AnyElement, Entity, IntoElement, WeakEntity};
use jirst_core::reports::{About, Missing, Window as Time, flow, stages};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, ReportView, Row, Section},
    known::Known,
    refine::{self, Refine, Refined},
    sprint::seconds,
};
use crate::charts::{ChartColour, ChartState, Overview, Series, TimeChart, Unit};

/// For the columns before the last one, which is done. The fifth looks too much like that.
const COLOURS: [ChartColour; 7] = [
    ChartColour::One,
    ChartColour::Two,
    ChartColour::Three,
    ChartColour::Four,
    ChartColour::Six,
    ChartColour::Seven,
    ChartColour::Eight,
];

pub struct Flow;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub time: Time,
    pub refine: Refine,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            time: Time::Month,
            refine: Refine::default(),
        }
    }
}

struct Area {
    name: String,
    colour: ChartColour,
    /// Not in the first column or the last one.
    is_in_progress: bool,
}

pub struct Numbers {
    areas: Vec<Area>,
    /// Every day there is, for the overview.
    all: Vec<(DateTime<Utc>, Vec<usize>)>,
    /// The ones that someone chose, as places in it.
    shown: std::ops::Range<usize>,
    /// Now, or the time that the numbers are of.
    now: DateTime<Utc>,
    subject: String,
    refined: Refined,
    missing: Missing,
}

impl Numbers {
    fn days(&self) -> &[(DateTime<Utc>, Vec<usize>)] {
        &self.all[self.shown.clone()]
    }

    fn in_progress(&self, counts: &[usize]) -> usize {
        let all = self.areas.iter().zip(counts);
        all.filter(|(area, _)| area.is_in_progress)
            .map(|(_, count)| count)
            .sum()
    }
}

/// The days of a range, as places in all of them.
fn shown(
    all: &[(DateTime<Utc>, Vec<usize>)],
    time: Time,
    known: &Known,
    now: DateTime<Utc>,
) -> std::ops::Range<usize> {
    let range = time.range(&known.about(now));
    let from = all.partition_point(|(at, _)| *at < range.start);
    from..all.partition_point(|(at, _)| *at < range.end).max(from)
}

/// Where a day is in the chart: above its date, although it was counted at its end.
fn place(at: DateTime<Utc>, known: &Known) -> f64 {
    seconds(known.days.start(known.days.day(at)))
}

impl ReportView for Flow {
    const REPORT: Report = Report::Flow;
    const HAS_DAYS_OFF: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let refined = options.refine.apply(known, refine::all, now);
        let about = About {
            items: &refined.items,
            ..known.about(now)
        };
        // Everything at once, because the overview needs it too.
        let flow = flow::flow(&about, &refined.columns, Time::All.range(&about));
        let stages = stages(&known.settings);
        let real = |it: &&jirst_core::reports::Stage| !it.is_backlog && !it.statuses.is_empty();
        let first = stages.iter().position(|it| real(&it));
        let last = stages.iter().rposition(|it| real(&it));
        let areas = refined.columns.iter().map(|at| Area {
            name: stages[*at].name.clone(),
            colour: match Some(*at) == last {
                true => ChartColour::Done,
                // Not by what is chosen, so a column keeps its colour.
                false => COLOURS[at % COLOURS.len()],
            },
            is_in_progress: !stages[*at].is_backlog && Some(*at) != first && Some(*at) != last,
        });
        Numbers {
            areas: areas.collect(),
            shown: shown(&flow.days, options.time, known, now),
            all: flow.days,
            now,
            subject: refine::time_name(options.time),
            missing: flow.missing,
            refined,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.missing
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
        let set = |options: &mut Options, time| options.time = time;
        let mut all = refine::times(options.time, known, set, frame);
        all.push(refine::control(
            &options.refine,
            known,
            refine::all,
            |options| &mut options.refine,
            frame,
        ));
        all
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let why = match (numbers.areas.is_empty(), numbers.all.is_empty()) {
            (true, _) => "No column is on. Turn one on under Refine.",
            (_, true) => "There is no work in these columns.",
            _ => "There was no work in these columns in this time. Choose a longer one.",
        };
        let chart = TimeChart::new(state, Self::REPORT.name(), why, known.days.zone)
            .axis("Work items")
            .names_at_end()
            .daily();
        // The last column is at the bottom.
        let areas = numbers.areas.iter().enumerate().rev();
        let chart = areas.fold(chart, |chart, (at, area)| {
            let days = numbers.days().iter();
            let points = days.map(|(day, counts)| (place(*day, known), counts[at] as f64));
            chart.area(Series::new(area.name.clone(), area.colour, points))
        });
        let chart = match numbers.days() {
            // One day has the whole width, and only its own date.
            [(day, _)] => {
                let day = known.days.day(*day);
                let end = known.days.start(day + Days::new(1));
                chart.span(seconds(known.days.start(day)), seconds(end) - 1.)
            }
            _ => chart,
        };
        let days = numbers.days().iter();
        let busy = days.map(|(at, counts)| (place(*at, known), numbers.in_progress(counts) as f64));
        let has_several = numbers.areas.iter().filter(|it| it.is_in_progress).count() > 1;
        Chart::Time(match has_several {
            true => chart.also(Series::new("All in progress", ChartColour::Quiet, busy)),
            // Then the column itself says it.
            false => chart,
        })
    }

    fn below(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Option<AnyElement> {
        // At once, and not when the numbers are there.
        let shown = shown(&numbers.all, options.time, known, numbers.now);
        let days = numbers.all.iter();
        let days =
            days.map(|(at, counts)| (place(*at, known), counts.iter().sum::<usize>() as f64));
        let dates: Vec<_> = numbers.all.iter().map(|it| known.days.day(it.0)).collect();
        let chosen = match shown.is_empty() {
            // Before the first day, or after the last one.
            true => (shown.start, shown.start),
            false => (shown.start, shown.end - 1),
        };
        let frame = frame.clone();
        let zone = known.days.zone;
        let overview = Overview::new("overview", days.collect(), chosen, zone, {
            move |from, to, _, cx| {
                let time = Time::Own(dates[from], dates[to]);
                let _ = frame.update(cx, |frame, cx| {
                    frame.change(|options| options.time = time, cx);
                });
            }
        });
        Some(overview.into_any_element())
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let count = numbers.areas.len().max(1) as f32;
        let width = (720. / count).clamp(56., 104.);
        let mut columns = vec![Column::new("Day", Some(104.))];
        let names = numbers.areas.iter();
        columns.extend(names.map(|it| Column::number(it.name.clone(), width)));
        // What happened last matters most.
        let rows = numbers.days().iter().rev().map(|(at, counts)| {
            let day = known.days.day(*at);
            let mut cells = vec![Cell {
                value: Some(day.to_string()),
                ..Cell::text(day.format("%-d %b %Y").to_string())
            }];
            let counts = counts.iter();
            cells.extend(counts.map(|it| Cell::number(*it as f64, Unit::Number)));
            Row {
                is_sum: false,
                cells,
                opens: Opens::Items(Vec::new()),
                at: Some(place(*at, known)),
            }
        });
        vec![Section {
            title: None,
            columns,
            rows: rows.collect(),
        }]
    }

    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}
