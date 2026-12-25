//! Work items divided by a field: by how many there are, or by their time.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, Entity, IntoElement, SharedString, WeakEntity};
use jirst_core::{
    dashboards::WhichTime,
    reports::{
        Measure, Missing, Source,
        count::{Slice, by_field, countable},
        time::{Time, workload},
    },
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section, Title, picker},
    known::{Known, Scope},
    over_time::{missing, scope, source_field, subject},
    source::{Choice, pick},
};
use crate::{
    charts::{self, ChartColour, ChartState, PieChart, Unit},
    filter_bar::empty_name,
};

/// In the order of the slices.
const COLOURS: [ChartColour; 8] = [
    ChartColour::One,
    ChartColour::Two,
    ChartColour::Three,
    ChartColour::Four,
    ChartColour::Five,
    ChartColour::Six,
    ChartColour::Seven,
    ChartColour::Eight,
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// `None` for the space of the board.
    pub source: Option<Source>,
    /// The id of a field.
    pub field: Option<String>,
    /// Which time of a workload.
    pub which: Option<WhichTime>,
}

/// The field to count by, or the first choice when nobody has a value in it any more.
pub fn field_of(chosen: &Option<String>, known: &Known) -> String {
    let all = countable(&known.names, &known.index);
    let chosen = chosen
        .as_ref()
        .filter(|id| all.iter().any(|it| it.id == **id));
    chosen.cloned().unwrap_or("assignee".into())
}

pub fn field_picker<R: ReportView>(
    now: &str,
    known: &Known,
    set: fn(&mut R::Options, String),
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let mut all = countable(&known.names, &known.index);
    all.sort_by_cached_key(|it| it.name.to_lowercase());
    let all = all.into_iter().map(|it| pick(it.id, it.name)).collect();
    let otherwise = known.names.field_name(now).to_string();
    let field = Choice::new(("field", "By"), all, now.into(), otherwise, set, frame);
    field.into_any_element()
}

/// What a value of a field is called, also when it is empty.
pub fn name_of(slice: &Slice, field: &str) -> SharedString {
    match &slice.value {
        Some(value) => value.name.clone().into(),
        None if field == "resolution" => "Unresolved".into(),
        None => empty_name(field).into(),
    }
}

pub fn title_of(slice: &Slice, field: &str) -> Title {
    let ids = slice.value.as_ref().map(|it| it.ids.join(","));
    Title {
        // Another field can have the same ids.
        id: format!("{field}:{}", ids.unwrap_or_default()),
        text: name_of(slice, field),
        detail: None,
    }
}

pub struct Part {
    name: SharedString,
    value: f64,
    items: Vec<u64>,
    opens: Opens,
}

pub struct Numbers {
    missing: Missing,
    subject: Option<String>,
    field: String,
    field_name: SharedString,
    /// The biggest first.
    parts: Vec<Part>,
    /// Each work item once.
    whole: f64,
    /// Without a time, because there is nothing to count then.
    without: usize,
}

impl Numbers {
    /// The parts with a colour of their own, and the ones that are "Other". A colour more would be
    /// too much like one of the others.
    fn drawn(&self) -> (&[Part], &[Part]) {
        let real = self.parts.partition_point(|it| it.value > 0.);
        let own = match real > COLOURS.len() {
            true => COLOURS.len() - 1,
            false => real,
        };
        (&self.parts[..own], &self.parts[own..real])
    }

    fn new(
        field: String,
        mut parts: Vec<Part>,
        whole: f64,
        known: &Known,
        now: DateTime<Utc>,
    ) -> Numbers {
        parts.sort_by(|one, other| other.value.total_cmp(&one.value));
        Numbers {
            missing: missing(known, now, false),
            subject: subject(known),
            field_name: known.names.field_name(&field).to_string().into(),
            field,
            parts,
            whole,
            without: 0,
        }
    }

    fn chart(&self, name: &'static str, unit: Unit, state: &Entity<ChartState>) -> Chart {
        let (own, other) = self.drawn();
        let slices = own.iter().zip(COLOURS).map(|(part, colour)| charts::Slice {
            name: part.name.clone(),
            colour,
            value: part.value,
        });
        let rest = other.iter().map(|it| it.value).sum::<f64>();
        let rest = (!other.is_empty()).then(|| charts::Slice {
            name: format!("Other ({})", other.len()).into(),
            colour: ChartColour::Quiet,
            value: rest,
        });
        let empty = match unit {
            Unit::Number | Unit::Days => "There are no work items to count here.",
            Unit::Time { .. } => "There is no time to show here.",
        };
        let slices = slices.chain(rest);
        let chart = PieChart::new(state, name, empty, slices);
        Chart::Pie(chart.unit(unit).of(self.whole))
    }

    fn sections(&self, value: &'static str, unit: Unit) -> Vec<Section> {
        let (own, other) = self.drawn();
        let (own, drawn) = (own.len(), own.len() + other.len());
        let rows = self.parts.iter().enumerate().map(|(at, part)| {
            let share = match self.whole > 0. {
                true => part.value / self.whole,
                false => 0.,
            };
            Row {
                cells: vec![
                    Cell::new(part.name.clone(), Look::Link),
                    Cell::number(part.items.len() as f64, Unit::Number),
                    Cell::number(part.value, unit),
                    Cell {
                        value: Some(format!("{:.1}%", share * 100.)),
                        ..Cell::text(charts::share(part.value, self.whole))
                    },
                ],
                opens: part.opens.clone(),
                // The ones in "Other" are one slice.
                at: (at < drawn).then(|| at.min(own) as f64),
            }
        });
        let mut sections = vec![Section {
            title: None,
            columns: vec![
                Column::new(self.field_name.clone(), None),
                Column::number("Work items", 104.),
                Column::number(value, 128.),
                Column::number("Share", 72.),
            ],
            rows: rows.collect(),
        }];
        if unit == Unit::Number {
            // It is the number of work items.
            for section in &mut sections {
                section.columns.remove(2);
                for row in &mut section.rows {
                    row.cells.remove(2);
                }
            }
        }
        sections
    }

    fn points(&self) -> Vec<(f64, Opens)> {
        let (own, other) = self.drawn();
        let all = own.iter().map(|it| it.opens.clone());
        let mut all: Vec<_> = all
            .zip(0..)
            .map(|(opens, at)| (f64::from(at), opens))
            .collect();
        if !other.is_empty() {
            let items = other.iter().flat_map(|it| it.items.iter().copied());
            all.push((all.len() as f64, Opens::Items(items.collect())));
        }
        all
    }

    /// When the shares together are more than everything.
    fn several(&self) -> Option<String> {
        let all: f64 = self.parts.iter().map(|it| it.value).sum();
        (all > self.whole + 0.5).then(|| {
            let name = &self.field_name;
            format!("A work item with several values in {name} is counted in each of them")
        })
    }
}

pub struct Pie;

impl ReportView for Pie {
    const REPORT: Report = Report::Pie;
    const HAS_DAYS_OFF: bool = false;
    type Options = Options;
    type Numbers = Numbers;

    fn scope(options: &Options) -> Scope {
        scope(&options.source)
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let field = field_of(&options.field, known);
        let slices = by_field(&known.items, &field, &known.about(now).lookup());
        let parts = slices.into_iter().map(|slice| Part {
            name: name_of(&slice, &field),
            value: slice.count() as f64,
            opens: known.search(&slice.jql, &slice.items),
            items: slice.items,
        });
        let parts = parts.collect();
        let here = known.items.iter();
        let whole = here.filter(|id| known.index.item(**id).is_some()).count();
        Numbers::new(field, parts, whole as f64, known, now)
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.missing
    }

    fn notes(numbers: &Numbers, _: &Known) -> Vec<String> {
        numbers.several().into_iter().collect()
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

    fn chart(_: &Options, numbers: &Numbers, _: &Known, state: &Entity<ChartState>) -> Chart {
        numbers.chart("Pie chart", Unit::Number, state)
    }

    fn sections(numbers: &Numbers, _: &Known) -> Vec<Section> {
        numbers.sections("Work items", Unit::Number)
    }

    fn points(numbers: &Numbers) -> Vec<(f64, Opens)> {
        numbers.points()
    }
}

/// The same for time.
pub struct WorkloadPie;

fn time_name(which: WhichTime) -> &'static str {
    match which {
        WhichTime::Left => "Time left",
        WhichTime::Spent => "Time logged",
        WhichTime::Original => "Original estimate",
    }
}

impl ReportView for WorkloadPie {
    const REPORT: Report = Report::WorkloadPie;
    const HAS_DAYS_OFF: bool = false;
    type Options = Options;
    /// With which time it is about.
    type Numbers = (WhichTime, Numbers);

    fn scope(options: &Options) -> Scope {
        scope(&options.source)
    }

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Self::Numbers {
        let field = field_of(&options.field, known);
        let which = options.which.unwrap_or(WhichTime::Left);
        let time = |time: &Time| match which {
            WhichTime::Left => time.left,
            WhichTime::Spent => time.spent,
            WhichTime::Original => time.original,
        };
        let about = known.about(now).lookup();
        let loads = workload(&known.items, &about, &field, true);
        let parts = loads.into_iter().map(|load| Part {
            name: name_of(&load.slice, &field),
            value: time(&load.time).unwrap_or(0.),
            opens: known.search(&load.slice.jql, &load.slice.items),
            items: load.slice.items,
        });
        let parts = parts.collect();
        let each = known.items.iter().filter_map(|id| known.index.item(*id));
        let each: Vec<_> = each.map(|item| time(&Time::of(item))).collect();
        let whole = each.iter().flatten().sum();
        let mut numbers = Numbers::new(field, parts, whole, known, now);
        numbers.without = each.iter().filter(|it| it.is_none()).count();
        (which, numbers)
    }

    fn missing((_, numbers): &Self::Numbers) -> Missing {
        numbers.missing
    }

    fn notes((which, numbers): &Self::Numbers, _: &Known) -> Vec<String> {
        let what = match which {
            WhichTime::Left => "no time left",
            WhichTime::Spent => "no logged time",
            WhichTime::Original => "no original estimate",
        };
        let without = (numbers.without > 0 && numbers.whole > 0.).then(|| {
            let (count, verb) = super::counted(numbers.without);
            format!("{count} {verb} {what} filled in")
        });
        numbers.several().into_iter().chain(without).collect()
    }

    fn subject((_, numbers): &Self::Numbers) -> Option<String> {
        numbers.subject.clone()
    }

    fn controls(
        options: &Options,
        (which, numbers): &Self::Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let mut all = source_field(&options.source, known, frame, |it, source| {
            it.source = Some(source);
        });
        let set = |options: &mut Options, field| options.field = Some(field);
        all.push(field_picker(&numbers.field, known, set, frame));
        let times = [WhichTime::Left, WhichTime::Spent, WhichTime::Original];
        let times = times.map(|it| (time_name(it).into(), it)).into();
        let set = |options: &mut Options, which| options.which = Some(which);
        all.push(picker("which-time", "Count", times, which, set, frame));
        all
    }

    fn chart(
        _: &Options,
        (_, numbers): &Self::Numbers,
        known: &Known,
        state: &Entity<ChartState>,
    ) -> Chart {
        let unit = known.unit(&Measure::TimeLeft);
        numbers.chart("Workload pie chart", unit, state)
    }

    fn sections((which, numbers): &Self::Numbers, known: &Known) -> Vec<Section> {
        numbers.sections(time_name(*which), known.unit(&Measure::TimeLeft))
    }

    fn points((_, numbers): &Self::Numbers) -> Vec<(f64, Opens)> {
        numbers.points()
    }
}
