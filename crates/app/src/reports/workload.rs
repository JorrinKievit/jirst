//! How much time is left: of one person in every space, and of a version per person.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, Entity, IntoElement, WeakEntity};
use jirst_core::{
    jql::quote,
    reports::{
        Measure, Missing, Source,
        time::{Load, workload},
    },
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    frame::{Cell, Chart, Column, Frame, Look, ReportView, Row, Section, Title},
    known::{Known, Scope},
    over_time::missing,
    pie::{name_of, title_of},
    source::{Choice, pick},
    time_tracking::{items_in, time_cell, version_of, version_picker},
};
use crate::{
    charts::{ChartState, Unit},
    fields::choice::Look as Front,
};

/// The columns after the name.
fn columns(first: &'static str) -> Vec<Column> {
    vec![
        Column::new(first, None),
        Column::number("Work items", 104.),
        Column::number("Without estimate", 136.),
        Column::number("Time left", 112.),
    ]
}

/// `None` when nobody filled in how much time is left.
fn left<'a>(loads: impl IntoIterator<Item = &'a Load>) -> Option<f64> {
    let all = loads.into_iter().filter_map(|it| it.time.left);
    all.reduce(|one, other| one + other)
}

/// A row per value, and the total when there are several.
fn rows(loads: &[Load], field: &str, unit: Unit, opens: impl Fn(&Load) -> Opens) -> Vec<Row> {
    let cells = |name: Cell, items: usize, without: usize, left: Option<f64>| {
        vec![
            name,
            Cell::number(items as f64, Unit::Number),
            Cell::number(without as f64, Unit::Number),
            time_cell(left, unit),
        ]
    };
    let mut rows: Vec<Row> = loads
        .iter()
        .map(|load| Row {
            is_sum: false,
            cells: cells(
                Cell::new(name_of(&load.slice, field), Look::Link),
                load.slice.count(),
                load.without_estimate,
                left([load]),
            ),
            opens: opens(load),
            at: None,
        })
        .collect();
    if loads.len() > 1 {
        rows.push(Row {
            is_sum: true,
            cells: cells(
                Cell::text("Total"),
                loads.iter().map(|it| it.slice.count()).sum(),
                loads.iter().map(|it| it.without_estimate).sum(),
                left(loads),
            ),
            opens: Opens::Items(Vec::new()),
            at: None,
        });
    }
    rows
}

fn note<'a>(loads: impl Iterator<Item = &'a Load>) -> Vec<String> {
    let without = loads.map(|it| it.without_estimate).sum::<usize>();
    let note = || {
        let (count, verb) = super::counted(without);
        format!("{count} {verb} no time left filled in, so there is more to do than this")
    };
    (without > 0).then(note).into_iter().collect()
}

pub struct UserWorkload;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfPerson {
    /// The account id. `None` for whoever is signed in.
    person: Option<String>,
}

pub struct PersonNumbers {
    missing: Missing,
    /// The account id and name.
    person: (String, String),
    /// Per space.
    loads: Vec<Load>,
}

/// What the button says when Jirst has no name for who was chosen.
const NOBODY: &str = "Someone without work";

/// Everyone who has work, by name. Whoever is signed in is first.
fn people(known: &Known) -> Vec<(String, String)> {
    let me = known.names.account_id();
    let all = known.index.named_in("assignee");
    let mut all: Vec<_> = all
        .map(|it| (it.id.to_string(), it.name.to_string()))
        .collect();
    if !all.iter().any(|(id, _)| id == me) {
        all.push((me.into(), "Me".into()));
    }
    all.sort_by_cached_key(|(id, name)| (id != me, name.to_lowercase(), id.clone()));
    // One person can have had several names.
    let mut seen = HashSet::new();
    all.retain(|(id, _)| seen.insert(id.clone()));
    all
}

impl ReportView for UserWorkload {
    const REPORT: Report = Report::UserWorkload;
    const HAS_DAYS_OFF: bool = false;
    const HAS_CHART: bool = false;
    type Options = OfPerson;
    type Numbers = PersonNumbers;

    fn scope(options: &OfPerson) -> Scope {
        let who = options.person.as_deref().map(quote);
        let who = who.unwrap_or("currentUser()".into());
        let jql = format!("assignee = {who} AND resolution = Unresolved");
        Scope::Of(Source::Jql(jql))
    }

    fn compute(options: &OfPerson, known: &Known, now: DateTime<Utc>) -> PersonNumbers {
        let me = known.names.account_id();
        let id = options.person.as_deref().unwrap_or(me);
        let person = people(known).into_iter().find(|it| it.0 == id);
        let about = known.about(now).lookup();
        PersonNumbers {
            missing: missing(known, now, false),
            person: person.unwrap_or_else(|| (id.into(), NOBODY.into())),
            loads: workload(&known.items, &about, "project", false),
        }
    }

    fn missing(numbers: &PersonNumbers) -> Missing {
        numbers.missing
    }

    fn notes(numbers: &PersonNumbers, _: &Known) -> Vec<String> {
        note(numbers.loads.iter())
    }

    fn subject(numbers: &PersonNumbers) -> Option<String> {
        Some(numbers.person.1.clone())
    }

    fn controls(
        _: &OfPerson,
        numbers: &PersonNumbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let all = people(known).into_iter().map(|(id, name)| {
            let mut person = pick(id, name);
            person.look = Front::Person;
            person
        });
        let (id, name) = numbers.person.clone();
        let set = |options: &mut OfPerson, id| options.person = Some(id);
        let field = Choice::new(("person", "Person"), all.collect(), id, name, set, frame);
        vec![field.into_any_element()]
    }

    fn head(numbers: &PersonNumbers, known: &Known, _: &gpui_kit::App) -> Option<AnyElement> {
        let (id, name) = &numbers.person;
        let who = match id == known.names.account_id() {
            true => "you",
            false if name == NOBODY => "this person",
            false => name,
        };
        numbers.loads.is_empty().then(|| {
            super::frame::nothing_here(
                "No open work",
                format!("Nothing that isn't resolved is assigned to {who}."),
                None,
            )
        })
    }

    fn chart(_: &OfPerson, _: &PersonNumbers, _: &Known, _: &Entity<ChartState>) -> Chart {
        Chart::Nothing
    }

    fn sections(numbers: &PersonNumbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&Measure::TimeLeft);
        let opens = |load: &Load| known.search(&load.slice.jql, &load.slice.items);
        vec![Section {
            title: None,
            columns: columns("Space"),
            rows: rows(&numbers.loads, "project", unit, opens),
        }]
    }

    fn points(_: &PersonNumbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}

pub struct VersionWorkload;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfVersion {
    version: Option<String>,
}

pub struct VersionNumbers {
    missing: Missing,
    version: (String, String),
    /// Each person with their work types.
    people: Vec<(Load, Vec<Load>)>,
    /// The work types of everyone together.
    all: Vec<Load>,
}

impl ReportView for VersionWorkload {
    const REPORT: Report = Report::VersionWorkload;
    const HAS_DAYS_OFF: bool = false;
    const HAS_CHART: bool = false;
    type Options = OfVersion;
    type Numbers = VersionNumbers;

    fn scope(_: &OfVersion) -> Scope {
        Scope::Space
    }

    fn compute(options: &OfVersion, known: &Known, now: DateTime<Utc>) -> VersionNumbers {
        let version = version_of(&options.version, known);
        let about = known.about(now).lookup();
        let items = items_in(&version.0, known);
        let people = workload(&items, &about, "assignee", false);
        let people = people.into_iter().map(|person| {
            let types = workload(&person.slice.items, &about, "issuetype", false);
            (person, types)
        });
        VersionNumbers {
            missing: missing(known, now, false),
            version,
            people: people.collect(),
            all: workload(&items, &about, "issuetype", false),
        }
    }

    fn missing(numbers: &VersionNumbers) -> Missing {
        numbers.missing
    }

    fn notes(numbers: &VersionNumbers, _: &Known) -> Vec<String> {
        note(numbers.people.iter().map(|it| &it.0))
    }

    fn subject(numbers: &VersionNumbers) -> Option<String> {
        Some(numbers.version.1.clone())
    }

    fn controls(
        _: &OfVersion,
        numbers: &VersionNumbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let set = |options: &mut OfVersion, version| options.version = Some(version);
        vec![version_picker(&numbers.version, known, set, frame)]
    }

    fn head(numbers: &VersionNumbers, _: &Known, _: &gpui_kit::App) -> Option<AnyElement> {
        numbers.people.is_empty().then(|| {
            super::frame::nothing_here(
                "No open work in this version",
                "Everything in it is resolved, or nothing is planned for it.".into(),
                None,
            )
        })
    }

    fn chart(_: &OfVersion, _: &VersionNumbers, _: &Known, _: &Entity<ChartState>) -> Chart {
        Chart::Nothing
    }

    fn sections(numbers: &VersionNumbers, known: &Known) -> Vec<Section> {
        let unit = known.unit(&Measure::TimeLeft);
        let opens = |load: &Load| Opens::Items(load.slice.items.clone());
        let section = |title: Title, types: &[Load]| Section {
            title: Some(Title {
                detail: Some(match left(types) {
                    Some(left) => format!("{} left", unit.write(left)),
                    None => "no estimates".into(),
                }),
                ..title
            }),
            columns: columns("Work type"),
            rows: rows(types, "issuetype", unit, opens),
        };
        let everyone = Title {
            id: "everyone".into(),
            text: "Everyone".into(),
            detail: None,
            progress: None,
        };
        // One person is everyone.
        let all = (numbers.people.len() > 1).then(|| section(everyone, &numbers.all));
        let people = numbers.people.iter();
        let people = people.map(|(it, types)| section(title_of(&it.slice, "assignee"), types));
        all.into_iter().chain(people).collect()
    }

    fn points(_: &VersionNumbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}
