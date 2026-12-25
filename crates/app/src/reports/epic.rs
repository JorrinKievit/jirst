//! How far an epic is, and what all reports about an epic or a version share.

use std::marker::PhantomData;

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, IntoElement, Role, WeakEntity,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::reports::{
    Measure, Missing,
    epic::{Whole, WholeDay, WholeReport, whole},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report, Subject,
    frame::{Chart, Frame, ReportView, Section},
    known::Known,
    source::{Choice, pick, switch},
    sprint::{item_sections, measure, measure_picker},
};
use crate::{
    charts::{ChartColour, ChartState, Series, TimeChart, Unit, day_start},
    releases::work_items,
    theme::ActiveRoles,
};

/// The field with the original estimate.
const ORIGINAL: &str = "timeoriginalestimate";

/// When everything was taken out.
pub const NOTHING_LEFT: &str = "Nothing is in it any more";

/// An epic or a version that a report can be about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thing {
    pub id: String,
    pub name: String,
    /// Done or released.
    pub is_over: bool,
    /// Tells it apart from another one with the same name.
    pub detail: Option<String>,
}

/// What only epics or only versions have.
pub trait Kind: 'static {
    const PROGRESS: Report;
    const BURNDOWN: Report;
    /// The name of the choice.
    const NAME: &'static str;
    /// What one is that is over.
    const OVER: &'static str;
    /// The switch that leaves out the ones that are over.
    const HIDES: Option<&'static str> = None;
    /// Why there is nothing to choose.
    const NONE: &'static str;
    /// Why the one that is chosen shows nothing.
    const EMPTY: &'static str;

    /// The ones that aren't over first.
    fn all(known: &Known) -> Vec<Thing>;
    fn whole(id: &str) -> Option<Whole>;
    /// Its id, when this is about one.
    fn of(subject: &Subject) -> Option<String>;
    /// What to say first above the chart of its progress.
    fn lead(_: &Numbers, _: &Known) -> Vec<Said> {
        Vec::new()
    }
    fn draw(chart: TimeChart, _: &Numbers, _: &Known) -> TimeChart {
        chart
    }
    /// What was planned.
    fn planned(_: &Thing, _: &Known) -> Vec<Said> {
        Vec::new()
    }
}

/// A sentence above a chart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub is_bad: bool,
}

impl Said {
    pub fn new(text: impl Into<String>) -> Said {
        Said {
            text: text.into(),
            is_bad: false,
        }
    }
}

pub struct Epics;

impl Kind for Epics {
    const PROGRESS: Report = Report::Epic;
    const BURNDOWN: Report = Report::EpicBurndown;
    const NAME: &'static str = "Epic";
    const OVER: &'static str = "done";
    const HIDES: Option<&'static str> = Some("Hide done epics");
    const NONE: &'static str = "There are no epics on this board yet.";
    const EMPTY: &'static str =
        "Nothing on this board is in this epic yet. Make it the parent of some work.";

    fn all(known: &Known) -> Vec<Thing> {
        let all = known.epics.iter().map(|epic| Thing {
            id: epic.id.to_string(),
            name: epic.name.clone(),
            is_over: epic.is_done,
            detail: Some(epic.key.clone()),
        });
        all.collect()
    }

    fn whole(id: &str) -> Option<Whole> {
        Some(Whole::Epic(id.parse().ok()?))
    }

    fn of(subject: &Subject) -> Option<String> {
        match subject {
            Subject::Epic(id) => Some(id.to_string()),
            _ => None,
        }
    }
}

/// For the reports about an epic or a version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// The id. `None` for the first one that isn't over.
    pub chosen: Option<String>,
    /// `None` for what the board counts.
    pub by: Option<Measure>,
    pub hides_over: bool,
}

pub fn choose<K: Kind>(options: &mut Options, subject: &Subject) {
    if let Some(id) = K::of(subject) {
        options.chosen = Some(id);
    }
}

/// What someone chose, or the first when that isn't there any more.
pub fn chosen<K: Kind>(options: &Options, known: &Known) -> Option<Thing> {
    let mut all = K::all(known);
    let own = options.chosen.as_ref();
    let at = own.and_then(|id| all.iter().position(|it| it.id == *id));
    (!all.is_empty()).then(|| all.swap_remove(at.unwrap_or(0)))
}

/// What someone chose to count, with its name. Time left is only for work that is going on.
pub fn counted_by(options: &Options, known: &Known) -> (Measure, String) {
    let (by, name) = measure(options.by.as_ref(), known);
    match by {
        Measure::TimeLeft => (by, known.names.field_name(ORIGINAL).to_string()),
        by => (by, name),
    }
}

pub fn notes(by: &Measure) -> Vec<String> {
    let text = "Finished work has no time left, so this counts the original estimates";
    let is_left = *by == Measure::TimeLeft;
    is_left.then(|| text.to_string()).into_iter().collect()
}

pub fn controls<K: Kind, R: ReportView<Options = Options>>(
    options: &Options,
    thing: Option<&Thing>,
    by: &Measure,
    known: &Known,
    frame: &WeakEntity<Frame<R>>,
) -> Vec<AnyElement> {
    let Some(now) = thing else {
        return Vec::new();
    };
    let all = K::all(known).into_iter();
    let has_over = K::HIDES.filter(|_| K::all(known).iter().any(|it| it.is_over));
    let hides = has_over.is_some() && options.hides_over;
    let all = all.filter(|it| !hides || !it.is_over || it.id == now.id);
    let all = all.map(|it| {
        let mut pick = pick(it.id, it.name);
        let over = it.is_over.then(|| K::OVER.to_string());
        let detail: Vec<_> = it.detail.into_iter().chain(over).collect();
        pick.detail = (!detail.is_empty()).then(|| detail.join(", ").into());
        pick
    });
    let set = |options: &mut Options, id| options.chosen = Some(id);
    let set_by = |options: &mut Options, by| options.by = Some(by);
    let hide = |options: &mut Options, on| options.hides_over = on;
    let (id, name) = (now.id.clone(), now.name.clone());
    let field = Choice::new(("about", K::NAME), all.collect(), id, name, set, frame);
    let mut controls = vec![
        field.into_any_element(),
        measure_picker(known, by, set_by, frame),
    ];
    controls.extend(has_over.map(|label| switch("hide-over", label, hides, hide, frame)));
    controls
}

/// "8 points", "3 work items" or "2w 3d". A field that doesn't count points gives only the number.
pub fn amount(value: f64, (by, name): (&Measure, &str), unit: Unit) -> String {
    match by {
        Measure::Items => work_items(value as usize),
        Measure::Number(_) if !name.to_lowercase().contains("point") => unit.write(value),
        Measure::Number(_) if value == 1. => "1 point".into(),
        Measure::Number(_) => format!("{} points", unit.write(value)),
        _ => unit.write(value),
    }
}

pub fn day(day: NaiveDate) -> String {
    day.format("%-d %b %Y").to_string()
}

/// The first is what someone came for.
pub fn head(said: Vec<Said>, cx: &App) -> Option<AnyElement> {
    let (first, more) = said.split_first()?;
    let roles = cx.roles();
    let label: Vec<_> = said.iter().map(|it| it.text.as_str()).collect();
    let line = |it: &Said, colour| {
        let colour = if it.is_bad { roles.danger } else { colour };
        div().text_color(colour).child(it.text.clone())
    };
    let more = more.iter().map(|it| line(it, roles.text_muted));
    let head = v_flex()
        .id("facts")
        .role(Role::Group)
        .aria_label(label.join(". "))
        .test_support()
        .gap_1()
        .text_sm()
        .child(line(first, roles.text).font_weight(FontWeight::SEMIBOLD))
        .child(h_flex().flex_wrap().gap_x_4().gap_y_1().children(more));
    Some(head.into_any_element())
}

pub struct Numbers {
    pub thing: Option<Thing>,
    pub by: Measure,
    /// What the screen calls that.
    pub by_name: String,
    /// `None` when there is nothing to choose.
    pub report: Option<WholeReport>,
}

impl Numbers {
    pub fn last(&self) -> Option<&WholeDay> {
        self.report.as_ref()?.days.last()
    }

    /// How far it is, in words.
    fn said(&self, unit: Unit) -> Vec<Said> {
        let (Some(report), Some(last)) = (&self.report, self.last()) else {
            return Vec::new();
        };
        let (done, without) = (report.done.len(), report.without.len());
        let all = done + report.open.len() + without;
        if all == 0 {
            return vec![Said::new(NOTHING_LEFT)];
        }
        // Not 100% while something is left.
        let share = |part: f64, all: f64| format!("{}%", (part * 100. / all).floor());
        let of_items = format!("{done} of {} done", work_items(all));
        let mut said = Vec::new();
        if self.by == Measure::Items {
            let share = share(done as f64, all as f64);
            said.push(Said::new(format!("{of_items} ({share})")));
        } else {
            said.push(Said::new(match last.total > 0. {
                true => format!(
                    "{} of {} done ({})",
                    unit.write(last.done),
                    amount(last.total, (&self.by, &self.by_name), unit),
                    share(last.done, last.total)
                ),
                false => "Nothing in it has an estimate".into(),
            }));
            said.push(Said::new(of_items));
        }
        if without > 0 {
            let items = if without == 1 { "item" } else { "items" };
            said.push(Said::new(format!(
                "{without} open work {items} without an estimate"
            )));
        }
        if let Some(at) = report.done_on {
            said.push(Said::new(format!("Everything was done on {}", day(at))));
        }
        said
    }
}

/// How an epic or version grew, and how much of it is done.
pub struct Progress<K>(PhantomData<K>);

impl<K: Kind> ReportView for Progress<K> {
    const REPORT: Report = K::PROGRESS;
    type Options = Options;
    type Numbers = Numbers;

    fn choose(options: &mut Options, subject: &Subject) {
        choose::<K>(options, subject);
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let (by, by_name) = counted_by(options, known);
        let thing = chosen::<K>(options, known);
        let of = thing.as_ref().and_then(|it| K::whole(&it.id));
        let report = of.map(|of| whole(&known.about(now), &of, &by));
        Numbers {
            thing,
            by,
            by_name,
            report,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        let report = numbers.report.as_ref();
        report.map(|it| it.missing).unwrap_or_default()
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
        let mut said = K::lead(numbers, known);
        said.extend(numbers.said(known.unit(&numbers.by)));
        said.extend(numbers.thing.iter().flat_map(|it| K::planned(it, known)));
        head(said, cx)
    }

    fn chart(_: &Options, numbers: &Numbers, known: &Known, state: &Entity<ChartState>) -> Chart {
        let zone = known.days.zone;
        let why_empty = match numbers.thing {
            Some(_) => K::EMPTY,
            None => K::NONE,
        };
        let days = numbers.report.iter().flat_map(|it| &it.days);
        let series = |name, colour, value: fn(&WholeDay) -> f64| {
            let days = days.clone();
            Series::new(
                name,
                colour,
                days.map(|it| (day_start(it.day, zone), value(it))),
            )
        };
        let chart = TimeChart::new(state, K::PROGRESS.name(), why_empty, zone)
            .unit(known.unit(&numbers.by))
            .area(series("Total", ChartColour::Scope, |it| it.total))
            .area(series("Completed", ChartColour::Done, |it| it.done))
            .overlapping();
        // Next to time they would have another scale, and next to a count they are the same.
        let chart = match numbers.by {
            Measure::Number(_) => {
                let without = |it: &WholeDay| it.without_estimate as f64;
                let has_without = days.clone().any(|it| it.without_estimate > 0);
                chart
                    .axis(format!("{}, and work items", numbers.by_name))
                    .line(series("Number of work items", ChartColour::One, |it| {
                        it.items as f64
                    }))
                    .when(has_without, |chart| {
                        chart.line(series("Without an estimate", ChartColour::Two, without))
                    })
            }
            _ => chart.axis(numbers.by_name.clone()),
        };
        Chart::Time(K::draw(chart, numbers, known))
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let Some(report) = &numbers.report else {
            return Vec::new();
        };
        let lists = [
            ("Completed work items", &report.done),
            ("Work items not completed", &report.open),
            ("Open work items without an estimate", &report.without),
        ];
        item_sections(lists, (&numbers.by, &numbers.by_name), known)
    }

    /// A day has only numbers. The work items are in the lists.
    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}
