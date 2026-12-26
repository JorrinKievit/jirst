//! Numbers per day, week and so on.

use std::rc::Rc;

use gpui_kit::{Entity, SharedString};
use jirst_core::{
    dashboards::Filled,
    reports::over_time::{Bar, InStatus, Period},
};

use Numbers::{Averages, Counts};

use super::{Around, chart::Shown};
use crate::{
    charts::{ChartColour, ChartState, Marked},
    reports::{
        ages,
        created::{created_and_resolved, recent, since},
        over_time::{Behind, Line, Periods, Shape},
        pie::COLOURS,
    },
};

/// What the numbers in the chart are.
#[derive(PartialEq)]
enum Numbers {
    Counts,
    /// Of nothing, there is no average. And 0 is a real one.
    Averages,
}

fn shown(
    periods: Periods,
    numbers: Numbers,
    name: &'static str,
    why_empty: &'static str,
    around: &Around,
) -> Shown {
    let per = around.setup.period.unwrap_or(Period::Day);
    let zone = around.known.names.zone();
    let mut drawn = periods.lines.iter().filter(|it| it.colour.is_some());
    let is_nothing = |it: &f64| it.is_nan() || numbers == Numbers::Counts && *it == 0.;
    let is_empty = drawn.all(|line| line.values.iter().all(is_nothing));
    let periods = Rc::new(periods);
    let (drawn, listed, opened) = (periods.clone(), periods.clone(), periods);
    Shown::new(
        move |state: &Entity<ChartState>| {
            drawn.chart((name, why_empty), per, zone, is_empty, state)
        },
        move || listed.section(per, zone, Periods::later),
        move |marked: Marked| opened.at(marked.x),
    )
}

pub fn created_resolved(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::CreatedResolved { chart, trend } = filled else {
        return None;
    };
    let add_up = around.setup.add_up.unwrap_or(true);
    let periods = created_and_resolved(chart, *trend, add_up);
    let why = "Nothing was created or resolved in this time.";
    Some(shown(periods, Counts, "Created vs. resolved", why, around))
}

pub fn recently_created(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::RecentlyCreated(all) = filled else {
        return None;
    };
    let why = "Nothing was created in this time.";
    Some(shown(recent(all), Counts, "Recently created", why, around))
}

pub fn average_age(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::Ages(all) = filled else {
        return None;
    };
    let why = "Nothing was open in this time.";
    Some(shown(ages::ages(all), Averages, "Average age", why, around))
}

fn bars(filled: &Filled) -> Option<&[Bar]> {
    match filled {
        Filled::Bars(all) => Some(all),
        _ => None,
    }
}

pub fn resolution_time(filled: &Filled, around: &Around) -> Option<Shown> {
    let periods = ages::took(bars(filled)?, ages::TO_RESOLVE);
    let why = "Nothing was resolved in this time.";
    Some(shown(periods, Averages, "Resolution time", why, around))
}

pub fn first_response(filled: &Filled, around: &Around) -> Option<Shown> {
    let names = [
        "Average time to first response, in hours",
        "Answered",
        "Average time (hours)",
    ];
    let periods = ages::took(bars(filled)?, names);
    let why = "Nothing that was created in this time has a response.";
    Some(shown(
        periods,
        Averages,
        "Time to first response",
        why,
        around,
    ))
}

pub fn time_since(filled: &Filled, around: &Around) -> Option<Shown> {
    let field = around.setup.date_field.as_deref().unwrap_or("created");
    let add_up = around.setup.add_up.unwrap_or(false);
    let periods = since(bars(filled)?, field, &around.known.names, add_up);
    let why = "There are no work items with a date in this time.";
    Some(shown(periods, Counts, "Time since", why, around))
}

/// One status, or more with the same name: every space of a team has its own "Done".
struct Named {
    name: SharedString,
    /// Its place in the order of the site.
    place: usize,
    /// Per period.
    values: Vec<f64>,
}

pub fn in_status(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::InStatus {
        what,
        statuses,
        periods,
    } = filled
    else {
        return None;
    };
    let names = &around.known.names;
    let mut all: Vec<Named> = Vec::new();
    for (at, id) in statuses.iter().enumerate() {
        let name = names.status_name(id).unwrap_or(id).to_string().into();
        // An average of nothing isn't 0.
        let values = periods
            .iter()
            .map(|(_, items, each)| match items.is_empty() {
                true => f64::NAN,
                false => each[at],
            });
        match all.iter_mut().find(|it| it.name == name) {
            Some(same) => same
                .values
                .iter_mut()
                .zip(values)
                .for_each(|it| *it.0 += it.1),
            None => all.push(Named {
                name,
                place: at,
                values: values.collect(),
            }),
        }
    }
    let total = |it: &Named| it.values.iter().filter(|it| !it.is_nan()).sum::<f64>();
    all.sort_by(|one, other| total(other).total_cmp(&total(one)));
    let own = match all.len() > COLOURS.len() {
        true => COLOURS.len() - 1,
        false => all.len(),
    };
    let rest = all.split_off(own);
    // So they have the same colours in both gadgets, as long as the same ones have their own.
    all.sort_by_key(|it| it.place);
    let mut lines: Vec<Line> = all
        .into_iter()
        .zip(COLOURS)
        .map(|(it, colour)| Line {
            name: it.name,
            colour: Some(colour),
            values: it.values,
        })
        .collect();
    if !rest.is_empty() {
        let sum = |at: usize| rest.iter().map(|it| it.values[at]).sum();
        lines.push(Line {
            name: format!("Other ({})", rest.len()).into(),
            colour: Some(ChartColour::Quiet),
            values: (0..periods.len()).map(sum).collect(),
        });
    }
    // The table has all of them.
    lines.extend(rest.into_iter().map(|it| Line {
        name: it.name,
        colour: None,
        values: it.values,
    }));
    let (axis, name) = match what {
        InStatus::Time => ("Average days in each status", "Average time in status"),
        InStatus::Times => (
            "Average number of times in each status",
            "Average number of times in status",
        ),
    };
    let periods = Periods {
        shape: Shape::Bars,
        axis: axis.into(),
        at: periods.iter().map(|it| it.0).collect(),
        lines,
        behind: Behind::Each(periods.iter().map(|it| it.1.clone()).collect()),
        marks: Vec::new(),
    };
    let why = "Nothing was resolved in this time.";
    Some(shown(periods, Averages, name, why, around))
}
