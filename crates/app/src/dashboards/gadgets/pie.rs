//! Shares of work items, or of their time.

use std::rc::Rc;

use gpui_kit::Entity;
use jirst_core::dashboards::Filled;

use super::{Around, behind, chart::Shown};
use crate::{
    charts::{ChartState, Marked, Unit},
    reports::{
        Opens,
        pie::{Part, Parts, name_of, time_name, time_notes},
    },
};

fn field(around: &Around) -> &str {
    around.setup.field.as_deref().unwrap_or_default()
}

/// `value` is what the table calls the numbers.
fn shown(parts: Parts, name: &'static str, value: &'static str, unit: Unit) -> Shown {
    let parts = Rc::new(parts);
    let (drawn, listed, opened) = (parts.clone(), parts.clone(), parts);
    Shown::new(
        move |state: &Entity<ChartState>| drawn.chart(name, unit, state),
        move || listed.sections(value, unit).remove(0),
        move |marked: Marked| {
            let points = opened.points().into_iter();
            let mut points = points.filter(|(x, _)| *x == marked.x);
            points.next().map_or(Opens::Items(Vec::new()), |it| it.1)
        },
    )
}

pub fn items(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::Slices { slices, total } = filled else {
        return None;
    };
    let field = field(around);
    let parts = slices.iter().map(|slice| Part {
        name: name_of(slice, field),
        value: slice.count() as f64,
        opens: behind(around, &slice.jql, &slice.items),
        items: slice.items.clone(),
    });
    let field = around.known.names.field_name(field);
    let parts = Parts::new(field, parts.collect(), *total as f64);
    let notes = parts.several().into_iter().collect();
    let shown = shown(parts, "Pie chart", "Work items", Unit::Number);
    Some(Shown { notes, ..shown })
}

pub fn time(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::Loads {
        loads,
        which,
        whole,
        without,
    } = filled
    else {
        return None;
    };
    let field = field(around);
    let parts = loads.iter().map(|load| Part {
        name: name_of(&load.slice, field),
        value: which.of(&load.time).unwrap_or(0.),
        opens: behind(around, &load.slice.jql, &load.slice.items),
        items: load.slice.items.clone(),
    });
    let field = around.known.names.field_name(field);
    let parts = Parts::new(field, parts.collect(), *whole);
    let notes = time_notes(&parts, *which, *without);
    let unit = around.time();
    let shown = shown(parts, "Workload pie chart", time_name(*which), unit);
    Some(Shown { notes, ..shown })
}
