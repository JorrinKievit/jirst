//! The work of an epic or version per sprint, and how many sprints it still takes.

use std::marker::PhantomData;

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, App, Entity, SharedString, WeakEntity};
use jirst_core::reports::{
    Measure, Missing,
    epic::Whole,
    forecast::{Forecast, burndown},
};

use super::{
    Opens, Report, Subject,
    epic::{
        Kind, NOTHING_LEFT, Options, Said, Thing, amount, choose, chosen, controls, counted_by,
        head, notes,
    },
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section},
    known::Known,
};
use crate::{
    charts::{BarChart, ChartColour, ChartState, Series, Unit},
    releases::work_items,
};

/// More bars than this for what is still to come say nothing new. The words have the number.
const MOST: u32 = 10;
/// With more work than this without an estimate, the forecast says little. As in Jira.
const UNSURE: f64 = 0.3;

pub struct Numbers {
    thing: Option<Thing>,
    pub(super) by: Measure,
    by_name: String,
    /// `None` when there is nothing to choose.
    forecast: Option<Forecast>,
    /// Of the sprints of its bars.
    names: Vec<String>,
    /// The last bar is of a sprint that is running.
    is_running: bool,
    /// Whether anything on the board is in it.
    has_work: bool,
}

impl Numbers {
    /// How much is left at the start of each sprint that still has to come.
    pub(super) fn to_come(&self) -> Vec<f64> {
        let Some((forecast, last)) = self.forecast.as_ref().and_then(|it| {
            let last = it.bars.last()?;
            Some((it, last))
        }) else {
            return Vec::new();
        };
        let (Some(still), Some(speed)) = (forecast.still, forecast.speed) else {
            return Vec::new();
        };
        let open = last.left + last.added;
        // The one that is running still has to do what was there at its start.
        let (left, first) = match self.is_running {
            true => (open + last.done, 1),
            false => (open, 0),
        };
        let sprints = (first..still).take(MOST as usize);
        let sprints = sprints.map(|at| (left - speed * f64::from(at)).min(open));
        sprints.filter(|left| *left > 0.).collect()
    }

    pub(super) fn said(&self, unit: Unit) -> Vec<Said> {
        let Some(forecast) = self.forecast.as_ref().filter(|it| !it.bars.is_empty()) else {
            return Vec::new();
        };
        let amount = |value| amount(value, (&self.by, &self.by_name), unit);
        let off_board = forecast.off_board;
        // As many as the speed goes by.
        let recent = forecast.bars.iter().rev();
        let mut recent = recent.take(3 + usize::from(self.is_running));
        let sprints = match (forecast.still, forecast.speed) {
            _ if !self.has_work => NOTHING_LEFT.into(),
            (Some(0), _) if off_board > 0 => {
                "Everything in the columns of the board is done".into()
            }
            (Some(0), _) => "Everything is done".into(),
            (Some(still), Some(speed)) => {
                let more = if still == 1 { "sprint" } else { "sprints" };
                let running = match self.is_running {
                    true => ", including the one that is running",
                    false => "",
                };
                let speed = amount(speed);
                format!("About {still} more {more} at {speed} per sprint{running}")
            }
            (_, None) => "Needs a completed sprint to say how many more it takes".into(),
            // Jira rounds the speed.
            (_, Some(speed)) if speed <= 0. && recent.any(|bar| bar.done > 0.) => {
                let one = amount(1.);
                format!("No forecast, because less than {one} per sprint was completed")
            }
            (_, Some(speed)) if speed <= 0. => {
                // Also when only work without an estimate was completed.
                let none = amount(0.);
                format!("No forecast, because the last sprints completed {none}")
            }
            _ => "No forecast, because the open work has no estimate above 0".into(),
        };
        let mut said = vec![Said::new(sprints)];
        let left = forecast.bars.last().map_or(0., |it| it.left + it.added);
        if left > 0. {
            said.push(Said::new(format!("{} left", amount(left))));
        }
        let to_come = forecast.still.unwrap_or(0);
        let to_come = to_come.saturating_sub(u32::from(self.is_running));
        if to_come > MOST {
            let text = format!("The chart shows the first {MOST} of {to_come} sprints to come");
            said.push(Said::new(text));
        }
        if off_board > 0 {
            let items = work_items(off_board);
            said.push(Said::new(format!(
                "{items} open in a status without a column"
            )));
        }
        let without = forecast.without_estimate;
        if without > 0. {
            let is_bad = without > UNSURE;
            // Never "0%" when there is some.
            let share = (without * 100.).round().max(1.);
            let why = if is_bad { ", so this says little" } else { "" };
            said.push(Said {
                text: format!("{share}% of the work has no estimate{why}"),
                is_bad,
            });
        }
        said
    }
}

/// Whether any of these work items is in it now.
fn has_work(of: &Whole, known: &Known) -> bool {
    match of {
        Whole::Epic(epic) => {
            let mut inside = known.index.children(*epic).iter();
            inside.any(|id| known.items.contains(id))
        }
        Whole::Version(version) => {
            let mut items = known.items.iter().filter_map(|id| known.index.item(*id));
            items.any(|item| item.has("fixVersions", version))
        }
    }
}

pub struct Burndown<K>(PhantomData<K>);

impl<K: Kind> ReportView for Burndown<K> {
    const REPORT: Report = K::BURNDOWN;
    const HAS_DAYS_OFF: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn choose(options: &mut Options, subject: &Subject) {
        choose::<K>(options, subject);
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let (by, by_name) = counted_by(options, known);
        let thing = chosen::<K>(options, known);
        let of = thing.as_ref().and_then(|it| K::whole(&it.id));
        let mut sprints = known.closed.clone();
        // One that was just completed can still be in the settings.
        let active = known.settings.active_sprints();
        let active = active.filter(|it| known.closed.iter().all(|closed| closed.id != it.id));
        sprints.extend(active.cloned());
        let forecast = of
            .as_ref()
            .map(|of| burndown(&known.about(now), of, &sprints, &by));
        let bars = forecast.iter().flat_map(|it| &it.bars);
        let sprint_of = |id: Option<u64>| sprints.iter().find(|it| Some(it.id) == id);
        let names = bars.clone().map(|bar| match sprint_of(bar.sprint) {
            Some(sprint) => sprint.name.clone(),
            None => "Before the first sprint".into(),
        });
        let last = bars.clone().last().and_then(|bar| sprint_of(bar.sprint));
        Numbers {
            names: names.collect(),
            is_running: last.is_some_and(|it| it.completed.is_none()),
            has_work: of.is_some_and(|of| has_work(&of, known)),
            thing,
            by,
            by_name,
            forecast,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        let forecast = numbers.forecast.as_ref();
        forecast.map(|it| it.missing).unwrap_or_default()
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        notes(&numbers.by)
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        Some(numbers.thing.as_ref()?.name.clone())
    }

    fn controls(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        controls::<K, _>(options, numbers.thing.as_ref(), &numbers.by, known, frame)
    }

    fn head(numbers: &Numbers, known: &Known, cx: &App) -> Option<AnyElement> {
        let mut said = numbers.said(known.unit(&numbers.by));
        let planned: Vec<_> = (numbers.thing.iter())
            .flat_map(|it| K::planned(it, known))
            .collect();
        if said.is_empty() && !planned.is_empty() {
            said.push(Said::new("No forecast yet"));
        }
        said.extend(planned);
        head(said, cx)
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let unit = known.unit(&numbers.by);
        let why_empty = match (&numbers.thing, numbers.has_work) {
            (None, _) => K::NONE,
            (_, false) => K::EMPTY,
            _ if numbers.forecast.as_ref().is_some_and(|it| it.off_board > 0) => {
                "The open work in it has a status without a column, or hasn't started yet."
            }
            _ => "No work in it has started. The first sprint here is the one in which it does.",
        };
        let bars = numbers.forecast.iter().flat_map(|it| &it.bars);
        let count = bars.clone().count();
        let to_come = numbers.to_come();
        let names = numbers.names.iter().cloned();
        let names = names.chain((1..=to_come.len()).map(|at| format!("+{at}")));
        let series = |name, colour, value: fn(&jirst_core::reports::forecast::Bar) -> f64| {
            let bars = bars.clone().enumerate();
            Series::new(name, colour, bars.map(|(at, bar)| (at as f64, value(bar))))
        };
        let mut events: Vec<(usize, SharedString)> = Vec::new();
        for (at, bar) in bars.clone().enumerate() {
            let mut say = |value: f64, what: &str| {
                if value > 0. {
                    let value = amount(value, (&numbers.by, &numbers.by_name), unit);
                    events.push((at, format!("{value} {what}").into()));
                }
            };
            say(bar.done_of_added, "added and completed in this sprint");
            say(bar.removed, "removed");
            if bar.added > 0. {
                say(bar.left + bar.added, "left in all");
            }
        }
        let chart = BarChart::new(state, K::BURNDOWN.name(), why_empty, names)
            .unit(unit)
            .axis(numbers.by_name.clone())
            .bars(series("Left from before", ChartColour::Remaining, |it| {
                it.left
            }))
            .bars(series("Added and left", ChartColour::Scope, |it| it.added))
            .bars(series("Completed", ChartColour::Done, |it| it.done))
            .events(events)
            .stacked();
        Chart::Bars(match to_come.is_empty() {
            true => chart,
            false => {
                let points = to_come.iter().enumerate();
                let points = points.map(|(at, left)| ((count + at) as f64, *left));
                chart.bars(Series::new("Forecast", ChartColour::Quiet, points))
            }
        })
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&numbers.by);
        let bars = numbers.forecast.iter().flat_map(|it| &it.bars);
        let rows = bars.zip(&numbers.names).enumerate();
        let rows = rows.map(|(at, (bar, name))| Row {
            is_sum: false,
            cells: vec![
                Cell::new(name.clone(), Look::Link),
                Cell::number(bar.done, unit),
                Cell::number(bar.left + bar.added, unit),
                Cell::number(bar.came, unit),
                Cell::number(bar.removed, unit),
            ],
            opens: Opens::Items(bar.items.clone()),
            at: Some(at as f64),
        });
        vec![Section {
            title: None,
            columns: vec![
                // The numbers stay close to the name in a wide window.
                Column::new("Sprint", Some(280.)),
                Column::number("Completed", 88.),
                Column::number("Left", 88.),
                Column::number("Added", 88.),
                Column::number("Removed", 88.),
            ],
            rows: rows.collect(),
        }]
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        let bars = numbers.forecast.iter().flat_map(|it| &it.bars).enumerate();
        let bars = bars.map(|(at, bar)| (at as f64, Opens::Items(bar.items.clone())));
        bars.collect()
    }
}
