//! The sprint report, and what the burndown and burnup charts share with it.

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Div, Entity, IntoElement, Role, SharedString, WeakEntity,
    base::TestSupportExt,
    component::{checkbox::Checkbox, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    board::Sprint,
    facts::Facts,
    reports::{Measure, Missing, measures, sprint},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report, Subject,
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section, picker},
    known::Known,
};
use crate::{
    board::card::{shown_key, summary, work_type},
    charts::{ChartState, Series, TimeChart, Unit},
    releases::work_items,
    theme::ActiveRoles,
    ui::{Priority, StatusCategory},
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

pub fn choose(options: &mut Options, subject: &Subject) {
    let Subject::Sprint(id) = subject;
    options.sprint = Some(*id);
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
    options: &Options,
    numbers: &Numbers,
    known: &Known,
    state: &Entity<ChartState>,
) -> TimeChart {
    let chart = TimeChart::new(state, label, NEEDS, known.days.zone).unit(known.unit(&numbers.by));
    let steps = &numbers.report.steps;
    let (Some(sprint), Some(first), Some(last)) = (&numbers.sprint, steps.first(), steps.last())
    else {
        return chart;
    };
    let end = sprint.end.map_or(last.at, |end| end.max(last.at));
    let off = numbers.report.off.iter();
    let off = off.filter(|_| !options.hides_days_off);
    chart
        .axis(numbers.by_name.clone())
        .span(seconds(first.at), seconds(end))
        .off(off.map(|it| (seconds(it.start), seconds(it.end))))
        .events(events(numbers, known))
        .when(sprint.active, |chart| chart.mark(seconds(last.at), "Now"))
}

/// One of the numbers of each step.
pub fn line(numbers: &Numbers, value: fn(&sprint::Step) -> f64) -> Vec<(f64, f64)> {
    let steps = numbers.report.steps.iter();
    steps.map(|step| (seconds(step.at), value(step))).collect()
}

pub fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
    let steps = numbers.report.steps.iter();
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
fn events(numbers: &Numbers, known: &Known) -> Vec<(f64, SharedString)> {
    let unit = known.unit(&numbers.by);
    // The chart has a line for now.
    let steps = numbers.report.steps.iter();
    let steps = steps.filter(|step| step.what != sprint::What::Now);
    let events = steps.map(|step| {
        let what = happened(step, unit);
        let item = match step.items[..] {
            [item] => known.index.item(item),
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
    numbers: &Numbers,
    known: &Known,
    columns: &[&'static str],
    cells: impl Fn(&sprint::Step, Unit) -> Vec<Cell>,
) -> Vec<Section> {
    let unit = known.unit(&numbers.by);
    let rows = numbers.report.steps.iter().map(|step| {
        let one = match step.items[..] {
            [item] => known.index.item(item),
            _ => None,
        };
        let name = match (one, step.items.len()) {
            (Some(item), _) => shown_key(&item.key),
            (None, 0) => SharedString::default(),
            (None, count) => work_items(count).into(),
        };
        let mut own = vec![
            Cell::moment(step.at, known.days.zone),
            Cell::new(name, Look::Link),
            Cell::text(happened(step, unit)),
            Cell::text(one.map(summary).unwrap_or_default()),
        ];
        own.extend(cells(step, unit));
        Row {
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
            Unit::Number => 52.,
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
pub fn notes(numbers: &Numbers) -> Vec<String> {
    let report = &numbers.report;
    let is_empty = report.steps.first().is_some_and(|step| step.left <= 0.);
    let no_guide = "No guideline, because the work added up to 0 when the sprint started";
    let no_guide = is_empty.then(|| no_guide.to_string());
    if numbers.by == Measure::Items {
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

impl SprintReport {
    fn row(row: &sprint::Row, known: &Known, unit: Unit, has_estimate: bool) -> Row {
        let item: Option<&Facts> = known.index.item(row.id);
        let names = &known.names;
        let kind = item.map(|item| {
            let name = item.first("issuetype").and_then(|it| {
                let now = names.work_type(&it.id).map(|it| it.name.to_string());
                now.or_else(|| Some(it.name.to_string()))
            });
            Cell::new(name.unwrap_or_default(), Look::Type(work_type(item, names)))
        });
        let priority = item.and_then(|item| item.first("priority")).map(|it| {
            let look = names.priority_level(&it.id);
            let look = look.map_or(Look::Plain, |at| Look::Priority(Priority::ALL[at]));
            Cell::new(it.name.to_string(), look)
        });
        let status = names.status_name(&row.status).map(|name| {
            let category = StatusCategory::of(names.status_category(&row.status));
            Cell::new(name.to_string(), Look::Status(category))
        });
        let key = item.map(|item| shown_key(&item.key)).unwrap_or_default();
        let mut cells = vec![
            Cell {
                star: row.added_later.then_some("Added after the sprint started"),
                ..Cell::new(key, Look::Link)
            },
            Cell::text(item.map(summary).unwrap_or_default()),
            kind.unwrap_or_else(|| Cell::text("")),
            priority.unwrap_or_else(|| Cell::text("")),
            status.unwrap_or_else(|| Cell::text("")),
        ];
        if has_estimate {
            let write = |it: Option<f64>| it.map_or("–".into(), |it| unit.write(it));
            cells.push(match (row.before == row.after, row.after) {
                (true, Some(after)) => Cell::number(after, unit),
                (true, None) => Cell::text("–"),
                _ => Cell::text(format!("{} → {}", write(row.before), write(row.after))),
            });
        }
        Row {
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
        let mut notes = notes(numbers);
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
        let state = if sprint.active { "Active" } else { "Completed" };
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
        super::burndown::chart(options, numbers, known, state)
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&numbers.by);
        let has_estimate = numbers.by != Measure::Items;
        let mut columns = vec![
            Column::new("Key", Some(112.)),
            Column::new("Summary", None),
            Column::new("Work type", Some(112.)).extra(),
            Column::new("Priority", Some(96.)).extra(),
            Column::new("Status", Some(120.)),
        ];
        if has_estimate {
            // Such as "2w 3d 4h → 2w 1d".
            let width = match unit {
                Unit::Time { .. } => 168.,
                Unit::Number => 128.,
            };
            columns.push(Column::number(numbers.by_name.clone(), width));
        }
        let report = &numbers.report;
        let lists = [
            ("Completed work items", &report.done),
            ("Work items not completed", &report.open),
            ("Completed outside of this sprint", &report.outside),
            ("Removed from this sprint", &report.removed),
        ];
        let lists = lists.into_iter().map(|(title, rows)| Section {
            title: Some(title),
            columns: columns.clone(),
            rows: rows
                .iter()
                .map(|row| SprintReport::row(row, known, unit, has_estimate))
                .collect(),
        });
        lists.collect()
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        points(numbers)
    }
}

/// What was planned, from the start to the end.
pub fn guideline(numbers: &Numbers) -> Series {
    let points = numbers.report.guideline.iter();
    let points = points.map(|(at, left)| (seconds(*at), *left));
    Series::new("Guideline", crate::charts::ChartColour::Quiet, points)
}
