//! The sprint report, and what the burndown and burnup charts share with it.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Div, Entity, IntoElement, Role, SharedString, WeakEntity,
    base::TestSupportExt,
    component::{checkbox::Checkbox, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    board::Sprint,
    facts::Index,
    reports::{Measure, Missing, measures, sprint},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report, Subject,
    frame::{
        Cell, Chart, Column, Frame, Look, ReportView, Row, Section, Title, item_cells,
        item_columns, picker,
    },
    known::Known,
};
use crate::{
    board::card::{shown_key, summary},
    charts::{ChartState, Series, TimeChart, Unit},
    releases::work_items,
    theme::ActiveRoles,
};

pub const NEEDS: &str = "Needs a sprint that has started. Start one in the backlog.";

/// For the reports about one sprint.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// `None` for the active one, or otherwise the last that was completed.
    pub sprint: Option<u64>,
    /// `None` for what the board counts.
    pub by: Option<Measure>,
    pub hides_days_off: bool,
}

/// A sprint in numbers.
pub struct Numbers {
    /// `None` when none has started.
    pub sprint: Option<Sprint>,
    pub by: Measure,
    /// What the screen calls that.
    pub by_name: String,
    pub report: sprint::SprintReport,
}

/// What the chart and the list of a sprint are made from.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    /// `None` when none has started.
    pub sprint: Option<&'a Sprint>,
    pub report: &'a sprint::SprintReport,
    pub by_name: &'a str,
    pub unit: Unit,
    pub index: &'a Index,
    pub zone: Tz,
}

impl Numbers {
    pub fn seen<'a>(&'a self, known: &'a Known) -> Seen<'a> {
        Seen {
            sprint: self.sprint.as_ref(),
            report: &self.report,
            by_name: &self.by_name,
            unit: known.unit(&self.by),
            index: &known.index,
            zone: known.days.zone,
        }
    }
}

pub fn choose(options: &mut Options, subject: &Subject) {
    if let Subject::Sprint(id) = subject {
        options.sprint = Some(*id);
    }
}

/// The active ones, and then the completed ones with the last one first.
fn sprints(known: &Known, now: DateTime<Utc>) -> impl Iterator<Item = &Sprint> {
    let has_started = move |it: &&Sprint| it.start.is_some_and(|start| start <= now);
    let active = known.settings.active_sprints().filter(has_started);
    active.chain(known.closed.iter().rev().filter(has_started))
}

/// What someone chose to count, or what the board counts when that isn't there any more.
pub fn measure(by: Option<&Measure>, known: &Known) -> (Measure, String) {
    let mut all = measures(&known.settings, &known.index, &known.names);
    let chosen = by.and_then(|by| all.iter().position(|(it, _)| it == by));
    all.swap_remove(chosen.unwrap_or(0))
}

pub fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
    let chosen = |it: &&Sprint| Some(it.id) == options.sprint;
    let found = sprints(known, now).find(chosen);
    let found = found.or_else(|| sprints(known, now).next()).cloned();
    let (by, by_name) = measure(options.by.as_ref(), known);
    let report = found
        .as_ref()
        .map(|it| sprint::sprint(&known.about(now), it, &by));
    Numbers {
        sprint: found,
        by,
        by_name,
        report: report.unwrap_or_default(),
    }
}

/// Which of the measures of this board is chosen.
pub fn measure_picker<R: ReportView>(
    known: &Known,
    now: &Measure,
    set: fn(&mut R::Options, Measure),
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let all = measures(&known.settings, &known.index, &known.names);
    let all = all.into_iter().map(|(by, name)| (name.into(), by));
    picker("count-by", "Count by", all.collect(), now, set, frame)
}

pub fn controls<R: ReportView<Options = Options>>(
    options: &Options,
    numbers: &Numbers,
    known: &Known,
    frame: &WeakEntity<Frame<R>>,
) -> Vec<AnyElement> {
    let Some(sprint) = &numbers.sprint else {
        return Vec::new();
    };
    let all = sprints(known, Utc::now());
    let all = all.map(|it| {
        let name = match it.active {
            true => format!("{} (active)", it.name),
            false => it.name.clone(),
        };
        (SharedString::from(name), Some(it.id))
    });
    let mut all: Vec<_> = all.collect();
    let mut now = Some(sprint.id);
    // The active one stays the active one when the next sprint starts.
    if let Some((_, first)) = all.first_mut()
        && sprints(known, Utc::now())
            .next()
            .is_some_and(|it| it.active)
    {
        now = now.filter(|_| now != *first);
        *first = None;
    }
    let set = |options: &mut Options, id| options.sprint = id;
    let set_by = |options: &mut Options, by| options.by = Some(by);
    let days_off = {
        let frame = frame.clone();
        Checkbox::new("days-off")
            .label("Show days off")
            .checked(!options.hides_days_off)
            .on_change(move |on: &bool, _, cx| {
                let hides = !*on;
                let _ = frame.update(cx, |frame, cx| {
                    frame.change(|options| options.hides_days_off = hides, cx);
                });
            })
    };
    vec![
        picker("sprint", "Sprint", all, &now, set, frame),
        measure_picker(known, &numbers.by, set_by, frame),
        days_off.into_any_element(),
    ]
}

pub fn seconds(at: DateTime<Utc>) -> f64 {
    at.timestamp_millis() as f64 / 1000.
}

/// An empty chart of this sprint, with its days.
pub fn time_chart(
    label: &'static str,
    hides_days_off: bool,
    seen: Seen,
    state: &Entity<ChartState>,
) -> TimeChart {
    let chart = TimeChart::new(state, label, NEEDS, seen.zone).unit(seen.unit);
    let steps = &seen.report.steps;
    let (Some(sprint), Some(first), Some(last)) = (seen.sprint, steps.first(), steps.last()) else {
        return chart;
    };
    let end = sprint.end.map_or(last.at, |end| end.max(last.at));
    let off = seen.report.off.iter();
    let off = off.filter(|_| !hides_days_off);
    chart
        .axis(seen.by_name.to_string())
        .span(seconds(first.at), seconds(end))
        .off(off.map(|it| (seconds(it.start), seconds(it.end))))
        .events(events(seen))
        .when(sprint.active, |chart| chart.mark(seconds(last.at), "Now"))
}

/// One of the numbers of each step.
pub fn line(report: &sprint::SprintReport, value: fn(&sprint::Step) -> f64) -> Vec<(f64, f64)> {
    let steps = report.steps.iter();
    steps.map(|step| (seconds(step.at), value(step))).collect()
}

pub fn points(report: &sprint::SprintReport) -> Vec<(f64, Opens)> {
    let steps = report.steps.iter();
    let steps = steps.map(|step| (seconds(step.at), Opens::Items(step.items.clone())));
    steps.collect()
}

/// What happened, for the lists below the charts.
fn happened(step: &sprint::Step, unit: Unit) -> String {
    use sprint::What;
    let text = |it: Option<f64>| it.map_or("nothing".into(), |it| unit.write(it));
    match step.what {
        What::Started => "Sprint started".into(),
        What::Added => "Added to the sprint".into(),
        What::Removed => "Removed from the sprint".into(),
        What::Done => "Completed".into(),
        What::Reopened => "Reopened".into(),
        What::Estimate { from, to } => {
            format!("Estimate changed from {} to {}", text(from), text(to))
        }
        What::TimeLogged => "Time logged".into(),
        What::Completed => "Sprint completed".into(),
        What::Now => "Now".into(),
    }
}

/// The same with its work item, for the tooltip of a point.
fn events(seen: Seen) -> Vec<(f64, SharedString)> {
    // The chart has a line for now.
    let steps = seen.report.steps.iter();
    let steps = steps.filter(|step| step.what != sprint::What::Now);
    let events = steps.map(|step| {
        let what = happened(step, seen.unit);
        let item = match step.items[..] {
            [item] => seen.index.item(item),
            _ => None,
        };
        let text = match (item, step.items.len()) {
            (Some(item), _) => format!("{}: {what}", shown_key(&item.key)),
            (None, 0) => what,
            (None, count) => format!("{what}: {}", work_items(count)),
        };
        (seconds(step.at), text.into())
    });
    events.collect()
}

/// Every step, with these columns with numbers at the end.
pub fn changes(
    seen: Seen,
    columns: &[&'static str],
    cells: impl Fn(&sprint::Step, Unit) -> Vec<Cell>,
) -> Vec<Section> {
    let unit = seen.unit;
    let rows = seen.report.steps.iter().map(|step| {
        let one = match step.items[..] {
            [item] => seen.index.item(item),
            _ => None,
        };
        let name = match (one, step.items.len()) {
            (Some(item), _) => shown_key(&item.key),
            (None, 0) => SharedString::default(),
            (None, count) => work_items(count).into(),
        };
        let mut own = vec![
            Cell::moment(step.at, seen.zone),
            Cell::new(name, Look::Link),
            Cell::text(happened(step, unit)),
            Cell::text(one.map(summary).unwrap_or_default()),
        ];
        own.extend(cells(step, unit));
        Row {
            is_sum: false,
            cells: own,
            opens: Opens::Items(step.items.clone()),
            at: Some(seconds(step.at)),
        }
    });
    let mut all = vec![
        Column::new("Date", Some(132.)),
        Column::new("Work item", Some(96.)),
        Column::new("What happened", None),
        Column::new("Summary", None).extra(),
    ];
    all.extend(columns.iter().map(|name| {
        // "Up", "Down" and "Left" leave more room for what happened.
        let width = match unit {
            Unit::Time { .. } => 96.,
            Unit::Number if name.len() > 5 => 72.,
            Unit::Number | Unit::Days => 52.,
        };
        Column::number(*name, width)
    }));
    vec![Section {
        title: None,
        columns: all,
        rows: rows.collect(),
    }]
}

/// Work that a chart counts as nothing, and why there is no guideline.
pub fn notes(report: &sprint::SprintReport, by: &Measure) -> Vec<String> {
    let is_empty = report.steps.first().is_some_and(|step| step.left <= 0.);
    let no_guide = "No guideline, because the work added up to 0 when the sprint started";
    let no_guide = is_empty.then(|| no_guide.to_string());
    if *by == Measure::Items {
        return no_guide.into_iter().collect();
    }
    let here = report.done.iter().chain(&report.open);
    let count = here.filter(|row| row.after.is_none()).count();
    let note = || match count {
        1 => "1 work item has no estimate and counts as 0".into(),
        _ => format!("{} have no estimate and count as 0", work_items(count)),
    };
    let mut notes: Vec<_> = (count > 0).then(note).into_iter().collect();
    notes.extend(no_guide);
    notes
}

fn day(at: DateTime<Utc>, known: &Known) -> String {
    let day = known.days.day(at);
    day.format("%-d %b %Y").to_string()
}

pub struct SprintReport;

/// Lists of work items with their estimate. `by_name` is what the screen calls that.
pub fn item_sections<const N: usize>(
    lists: [(&'static str, &Vec<sprint::Row>); N],
    (by, by_name): (&Measure, &str),
    known: &Known,
) -> Vec<Section> {
    let unit = known.unit(by);
    let has_estimate = *by != Measure::Items;
    let mut columns = item_columns();
    if has_estimate {
        // Such as "2w 3d 4h → 2w 1d".
        let width = match unit {
            Unit::Time { .. } => 168.,
            Unit::Number | Unit::Days => 128.,
        };
        columns.push(Column::number(by_name.to_string(), width));
    }
    let lists = lists.into_iter().map(|(title, rows)| Section {
        title: Some(Title {
            id: title.into(),
            text: title.into(),
            detail: None,
            progress: None,
        }),
        columns: columns.clone(),
        rows: rows
            .iter()
            .map(|row| SprintReport::row(row, known, unit, has_estimate))
            .collect(),
    });
    lists.collect()
}

impl SprintReport {
    fn row(row: &sprint::Row, known: &Known, unit: Unit, has_estimate: bool) -> Row {
        let mut cells = item_cells(row.id, Some(&row.status), known);
        cells[0].star = row.added_later.then_some("Added after the sprint started");
        if has_estimate {
            let write = |it: Option<f64>| it.map_or("–".into(), |it| unit.write(it));
            cells.push(match (row.before == row.after, row.after) {
                (true, Some(after)) => Cell::number(after, unit),
                (true, None) => Cell::text("–"),
                _ => Cell::text(format!("{} → {}", write(row.before), write(row.after))),
            });
        }
        Row {
            is_sum: false,
            cells,
            opens: Opens::Items(vec![row.id]),
            at: None,
        }
    }
}

impl ReportView for SprintReport {
    const REPORT: Report = Report::Sprint;
    type Options = Options;
    type Numbers = Numbers;

    fn choose(options: &mut Options, subject: &Subject) {
        choose(options, subject);
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        compute(options, known, now)
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.report.missing
    }

    fn notes(numbers: &Numbers, known: &Known) -> Vec<String> {
        let mut notes = notes(&numbers.report, &numbers.by);
        let left = numbers.report.steps.first().map_or(0., |step| step.left);
        let before = numbers.report.committed - left;
        if before > 0.001 {
            let unit = known.unit(&numbers.by);
            notes.push(format!(
                "{} of the commitment was done before the sprint started, so it isn't in the chart",
                unit.write(before)
            ));
        }
        notes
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
        controls(options, numbers, known, frame)
    }

    fn head(numbers: &Numbers, known: &Known, cx: &App) -> Option<AnyElement> {
        let sprint = numbers.sprint.as_ref()?;
        let roles = cx.roles();
        let state = if sprint.active { "Active" } else { "Closed" };
        let planned = [sprint.start, sprint.end].into_iter().flatten();
        let planned: Vec<_> = planned.map(|at| day(at, known)).collect();
        let completed = sprint.completed.map(|at| day(at, known));
        let completed = completed.map(|day| format!("Completed on {day}"));
        let unit = known.unit(&numbers.by);
        let fact = |name: &'static str, text: String| -> Div {
            h_flex()
                .gap_1p5()
                .child(div().text_color(roles.text_muted).child(name))
                .child(div().min_w_0().child(text))
        };
        let goal = sprint.goal.clone().filter(|goal| !goal.trim().is_empty());
        let state = completed.unwrap_or_else(|| state.into());
        let planned = planned.join(" – ");
        let committed = unit.write(numbers.report.committed);
        let done = unit.write(numbers.report.completed);
        let label =
            format!("{state}, Planned {planned}, Commitment {committed}, Completed work {done}");
        let label = match &goal {
            Some(goal) => format!("{goal}, {label}"),
            None => label,
        };
        let head = v_flex()
            .id("sprint-facts")
            .role(Role::Group)
            .aria_label(label)
            .test_support();
        let head = head.gap_1().text_sm().children(goal).child(
            h_flex()
                .flex_wrap()
                .gap_x_4()
                .gap_y_1()
                .child(state)
                .child(fact("Planned", planned))
                .child(fact("Commitment", committed))
                .child(fact("Completed work", done)),
        );
        Some(head.into_any_element())
    }

    fn chart(
        options: &Options,
        numbers: &Numbers,
        known: &Known,
        state: &Entity<ChartState>,
    ) -> Chart {
        super::burndown::chart(options.hides_days_off, numbers.seen(known), state)
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let report = &numbers.report;
        let lists = [
            ("Completed work items", &report.done),
            ("Work items not completed", &report.open),
            ("Completed outside of this sprint", &report.outside),
            ("Removed from this sprint", &report.removed),
        ];
        item_sections(lists, (&numbers.by, &numbers.by_name), known)
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        points(&numbers.report)
    }
}

/// What was planned, from the start to the end.
pub fn guideline(report: &sprint::SprintReport) -> Series {
    let points = report.guideline.iter();
    let points = points.map(|(at, left)| (seconds(*at), *left));
    Series::new("Guideline", crate::charts::ChartColour::Quiet, points)
}
