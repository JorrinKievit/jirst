//! What was estimated for each work item, next to what was logged and what is left.

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Entity, Hsla, IntoElement, Role, SharedString, WeakEntity,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    relative,
};
use jirst_core::reports::{
    Measure, Missing,
    time::{Order, SubTasks, Time, Tracking, tracking},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{
        Cell, Chart, Column, Frame, Look, ReportView, Row, Section, item_cells, item_columns,
        picker,
    },
    known::{Known, Scope},
    over_time::missing,
    source::{Choice, pick, switch},
};
use crate::{
    board::card::shown_key,
    charts::{ChartState, Unit},
    shell::thousands,
    theme::ActiveRoles,
};

/// The id of the choice for work without a version.
const NONE: &str = "none";

/// The versions of the space of the board that someone can choose. The ones to come are first.
fn versions(known: &Known) -> Vec<(String, String)> {
    let space = known.space.as_deref().unwrap_or_default();
    let all = known.names.versions_of(space);
    let mut all: Vec<_> = all.filter(|(_, it)| it["archived"] != true).collect();
    all.sort_by_key(|(_, it)| it["released"] == true);
    let named = all.into_iter().map(|(id, it)| {
        let name = it["name"].as_str().unwrap_or_default();
        (id.to_string(), name.to_string())
    });
    named.chain([(NONE.into(), "No version".into())]).collect()
}

/// What someone chose, or the next version when that isn't there any more.
pub fn version_of(chosen: &Option<String>, known: &Known) -> (String, String) {
    let mut all = versions(known);
    let at = chosen
        .as_ref()
        .and_then(|id| all.iter().position(|it| it.0 == *id));
    all.swap_remove(at.unwrap_or(0))
}

/// The work items of the space in this version.
pub fn items_in(version: &str, known: &Known) -> Vec<u64> {
    let items = known.items.iter().copied();
    let is_in = |id: &u64| {
        // One that isn't copied is in `missing`.
        let item = known.index.item(*id);
        item.is_some_and(|item| match version {
            NONE => item.items("fixVersions").is_empty(),
            version => item.has("fixVersions", version),
        })
    };
    items.filter(is_in).collect()
}

pub fn version_picker<R: ReportView>(
    now: &(String, String),
    known: &Known,
    set: fn(&mut R::Options, String),
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let all = versions(known).into_iter().map(|(id, name)| pick(id, name));
    let (id, name) = now.clone();
    let field = Choice::new(("version", "Version"), all.collect(), id, name, set, frame);
    field.into_any_element()
}

pub struct TimeTracking;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Its id, or [`NONE`].
    version: Option<String>,
    order: Order,
    sub_tasks: SubTasks,
    only_open: bool,
}

pub struct Numbers {
    missing: Missing,
    version: (String, String),
    only_open: bool,
    tracking: Tracking,
}

pub fn time_cell(time: Option<f64>, unit: Unit) -> Cell {
    time.map_or_else(|| Cell::text("–"), |time| Cell::number(time, unit))
}

/// "2h ahead", "1d behind" or "On track".
fn accuracy(time: &Time, unit: Unit) -> Option<(Look, String)> {
    let ahead = time.accuracy()?;
    let text = unit.write(ahead.abs());
    Some(match ahead {
        0. => (Look::Plain, "On track".into()),
        0.0.. => (Look::Good, format!("{text} ahead")),
        _ => (Look::Bad, format!("{text} behind")),
    })
}

/// A bar with parts that have a colour, and what it says in words.
fn bar(name: &'static str, text: String, parts: &[(f64, Hsla)], cx: &App) -> AnyElement {
    let roles = cx.roles();
    let whole: f64 = parts.iter().map(|it| it.0).sum();
    let filled = parts.iter().filter(|_| whole > 0.).map(|(part, colour)| {
        let width = relative((part / whole) as f32);
        div().h_full().w(width).bg(*colour)
    });
    let line = v_flex()
        .id(name)
        .role(Role::Group)
        .aria_label(format!("{name}: {text}"))
        .test_support();
    line.flex_1()
        .min_w(gpui_kit::px(260.))
        .gap_1p5()
        .child(
            h_flex().justify_between().gap_2().child(name).child(
                div()
                    .text_color(roles.text_muted)
                    .child(SharedString::from(text)),
            ),
        )
        .child(
            h_flex()
                .h_2()
                .w_full()
                .rounded_full()
                .overflow_hidden()
                .bg(roles.line)
                .children(filled),
        )
        .into_any_element()
}

impl ReportView for TimeTracking {
    const REPORT: Report = Report::TimeTracking;
    const HAS_DAYS_OFF: bool = false;
    const HAS_CHART: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn scope(_: &Options) -> Scope {
        Scope::Space
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let version = version_of(&options.version, known);
        let items = items_in(&version.0, known);
        let about = known.about(now).lookup();
        let finished = !options.only_open;
        Numbers {
            missing: missing(known, now, false),
            tracking: tracking(&items, &about, options.sub_tasks, finished, options.order),
            version,
            only_open: options.only_open,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.missing
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        let tracking = &numbers.tracking;
        let left_out = (tracking.left_out > 0).then(|| {
            let shown = thousands(tracking.rows.len() as u64);
            let all = thousands((tracking.rows.len() + tracking.left_out) as u64);
            format!("Only the first {shown} of {all} work items are here and in the totals")
        });
        let without = (tracking.without_estimate > 0).then(|| {
            let (count, verb) = super::counted(tracking.without_estimate);
            format!("{count} {verb} no original estimate")
        });
        left_out.into_iter().chain(without).collect()
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        Some(numbers.version.1.clone())
    }

    fn controls(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let orders = [
            ("Newest first", Order::List),
            ("Least time left", Order::LeastLeft),
            ("Most time left", Order::MostLeft),
        ];
        let orders = orders.map(|(name, it)| (name.into(), it)).into();
        let sub_tasks = [
            ("In this version", SubTasks::OfThisVersion),
            ("All", SubTasks::All),
            ("None", SubTasks::None),
        ];
        let sub_tasks = sub_tasks.map(|(name, it)| (name.into(), it)).into();
        let set = |options: &mut Options, version| options.version = Some(version);
        let set_order = |options: &mut Options, order| options.order = order;
        let set_sub = |options: &mut Options, sub_tasks| options.sub_tasks = sub_tasks;
        vec![
            version_picker(&numbers.version, known, set, frame),
            picker("order", "Order", orders, &options.order, set_order, frame),
            picker(
                "sub-tasks",
                "Sub-tasks",
                sub_tasks,
                &options.sub_tasks,
                set_sub,
                frame,
            ),
            switch(
                "only-open",
                "Only open work",
                options.only_open,
                |it, on| it.only_open = on,
                frame,
            ),
        ]
    }

    fn head(numbers: &Numbers, known: &Known, cx: &App) -> Option<AnyElement> {
        if numbers.tracking.rows.is_empty() {
            let title = match numbers.version.0 == NONE {
                true => "No work items without a version",
                false => "No work items in this version",
            };
            let text = match numbers.only_open {
                true => "Choose another version, or turn \"Only open work\" off.",
                false => "Choose another version.",
            };
            return Some(super::frame::nothing_here(title, text.into(), None));
        }
        let roles = cx.roles();
        let unit = known.unit(&Measure::TimeLeft);
        let total = &numbers.tracking.total;
        let (spent, left) = (total.spent.unwrap_or(0.), total.left.unwrap_or(0.));
        let progress = match spent + left > 0. {
            true => format!(
                "{} logged, {} left ({})",
                unit.write(spent),
                unit.write(left),
                crate::charts::share(spent, spent + left)
            ),
            false => "Nobody logged or estimated time".into(),
        };
        let progress = bar(
            "Progress",
            progress,
            &[(spent, roles.done), (left, roles.line_input)],
            cx,
        );
        let original = total.original.unwrap_or(0.);
        let needed = spent + left;
        let words = accuracy(total, unit).map(|it| it.1);
        let (text, parts) = match words {
            None => ("No original estimates".into(), Vec::new()),
            Some(words) => {
                let text = format!("{words}, of {} estimated", unit.write(original));
                // The end of the bar is what differs.
                let differs = match needed > original {
                    true => (needed - original, roles.danger),
                    false => (original - needed, roles.success),
                };
                (
                    text,
                    vec![(needed.min(original), roles.line_input), differs],
                )
            }
        };
        let accuracy = bar("Accuracy", text, &parts, cx);
        Some(
            h_flex()
                .flex_wrap()
                .gap_x_8()
                .gap_y_3()
                .text_sm()
                .child(progress)
                .child(accuracy)
                .into_any_element(),
        )
    }

    fn chart(_: &Options, _: &Numbers, _: &Known, _: &Entity<ChartState>) -> Chart {
        Chart::Nothing
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&Measure::TimeLeft);
        let times = |time: &Time| {
            let accuracy = accuracy(time, unit).map(|(look, text)| Cell {
                value: Some(time.accuracy().map_or(String::new(), hours)),
                ..Cell::new(text, look)
            });
            vec![
                time_cell(time.original, unit),
                time_cell(time.left, unit),
                time_cell(time.spent, unit),
                accuracy.unwrap_or_else(|| Cell::text("–")),
            ]
        };
        let sum = |name: &'static str, about: String, time: &Time| {
            let mut cells: Vec<Cell> = item_columns().iter().map(|_| Cell::text("")).collect();
            (cells[0], cells[1]) = (Cell::text(name), Cell::text(about));
            cells.extend(times(time));
            Row {
                is_sum: true,
                cells,
                opens: Opens::Items(Vec::new()),
                at: None,
            }
        };
        let mut rows: Vec<Row> = Vec::new();
        for row in &numbers.tracking.rows {
            let mut cells = item_cells(row.id, None, known);
            cells.extend(times(&row.time));
            rows.push(Row {
                is_sum: false,
                cells,
                opens: Opens::Items(vec![row.id]),
                at: None,
            });
            if let Some((parent, time)) = &row.together
                && let Some(parent) = known.index.item(*parent)
            {
                let about = format!("{} and the sub-tasks above", shown_key(&parent.key));
                rows.push(sum("Together", about, time));
            }
        }
        if rows.len() > 1 {
            rows.push(sum("Total", String::new(), &numbers.tracking.total));
        }
        let mut columns = item_columns();
        // The status: four numbers leave the summary too little room beside it.
        columns[4].is_extra = true;
        columns.extend([
            Column::number("Estimate", 88.),
            Column::number("Left", 72.),
            Column::number("Logged", 72.),
            Column::number("Accuracy", 112.),
        ]);
        vec![Section {
            title: None,
            columns,
            rows,
        }]
    }

    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}

/// As other times go to a spreadsheet.
fn hours(seconds: f64) -> String {
    ((seconds / 36.).round() / 100.).to_string()
}
