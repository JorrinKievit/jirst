//! Open work items by how long they are open and how much is said about them.

use std::collections::BTreeMap;

use gpui_kit::Entity;
use jirst_core::dashboards::{Bubble, BubbleSize, Filled, Scale};

use super::{Around, chart::Shown};
use crate::{
    board::card::{shown_key, summary},
    charts::{self, Bend, BubbleChart, ChartState, Marked, Unit},
    releases::work_items,
    reports::{
        Opens,
        frame::{Cell, Chart, Column, Look, Row, Section},
    },
};

/// From this many on, those in the same place are one bubble. With fewer, each can be reached.
const CROWD: usize = 200;
/// How many places there are from left to right then.
const PLACES: f64 = 100.;

/// The bubbles that show, each with the places in `all` of those that it stands for. They have as
/// many comments and the same size.
fn placed(all: &[Bubble], value: impl Fn(&Bubble) -> usize, bend: Bend) -> Vec<Vec<usize>> {
    if all.len() < CROWD {
        return (0..all.len()).map(|at| vec![at]).collect();
    }
    let most = all.iter().map(|it| it.days).fold(0., f64::max);
    let mut places: BTreeMap<(u64, usize, usize), Vec<usize>> = BTreeMap::new();
    for (at, it) in all.iter().enumerate() {
        let share = bend.of(it.days) / bend.of(most).max(f64::MIN_POSITIVE);
        let across = (share * PLACES).round() as u64;
        let place = (across, it.comments, value(it));
        places.entry(place).or_default().push(at);
    }
    places.into_values().collect()
}

pub fn bubbles(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::Bubbles { all, size, scale } = filled else {
        return None;
    };
    let size_name = match size {
        BubbleSize::People => "People who commented",
        BubbleSize::Votes => "Votes",
    };
    let bend = match scale {
        Scale::Straight => Bend::Straight,
        Scale::Logarithmic => Bend::Log,
    };
    let value = |it: &Bubble| match size {
        BubbleSize::People => it.people,
        BubbleSize::Votes => it.votes,
    };
    let index = &around.known.index;
    let places = placed(all, value, bend);
    let bubbles = places.iter().map(|here| {
        let first = &all[here[0]];
        let days: f64 = here.iter().map(|at| all[*at].days).sum();
        charts::Bubble {
            x: days / here.len() as f64,
            y: first.comments as f64,
            size: value(first) as f64,
            name: match (here.len(), index.item(first.item)) {
                (1, Some(item)) => format!("{} {}", shown_key(&item.key), summary(item)).into(),
                (count, _) => work_items(count).into(),
            },
        }
    });
    let bubbles: Vec<_> = bubbles.collect();
    let items = places.into_iter();
    let items: Vec<Vec<u64>> = items
        .map(|here| here.into_iter().map(|at| all[at].item).collect())
        .collect();
    let known = around.known.clone();
    let mut listed = all.clone();
    let table = move || {
        // What is open longest matters most.
        listed.sort_by(|one, other| other.days.total_cmp(&one.days));
        let rows = listed.iter().filter_map(|it| {
            let item = known.index.item(it.item)?;
            let count = |count: usize| Cell::number(count as f64, Unit::Number);
            Some(Row {
                is_sum: false,
                cells: vec![
                    Cell::new(shown_key(&item.key), Look::Link),
                    Cell::text(summary(item)),
                    Cell::number((it.days * 10.).round() / 10., Unit::Number),
                    count(it.comments),
                    count(it.people),
                    count(it.votes),
                ],
                opens: Opens::Items(vec![it.item]),
                at: None,
            })
        });
        Section {
            title: None,
            columns: vec![
                Column::new("Key", Some(96.)),
                Column::new("Summary", None),
                Column::number("Days open", 80.),
                Column::number("Comments", 80.),
                Column::number("People", 64.),
                Column::number("Votes", 56.),
            ],
            rows: rows.collect(),
        }
    };
    let chart = move |state: &Entity<ChartState>| {
        let names = ["Days open", "Comments", size_name].map(Into::into);
        let empty = "There are no open work items here.";
        let chart = BubbleChart::new(state, "Bubble chart", empty, names, bubbles.clone());
        Chart::Bubbles(chart.bend(bend))
    };
    let open =
        move |marked: Marked| Opens::Items(items.get(marked.index).cloned().unwrap_or_default());
    Some(Shown::new(chart, table, open))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_in_the_same_place() {
        let bubble = |item: u64| Bubble {
            item,
            days: (item % 2) as f64 * 100. + (item % 5) as f64 / 100.,
            comments: item.is_multiple_of(3) as usize,
            people: 0,
            votes: 0,
        };
        let few: Vec<_> = (0..50).map(bubble).collect();
        assert_eq!(placed(&few, |it| it.votes, Bend::Straight).len(), 50);
        let many: Vec<_> = (0..600).map(bubble).collect();
        for bend in [Bend::Straight, Bend::Log] {
            let places = placed(&many, |it| it.votes, bend);
            // Two ages, each with and without a comment. Close to 0, a logarithm keeps more apart.
            assert!(places.len() < 30, "{}", places.len());
            assert_eq!(places.iter().map(Vec::len).sum::<usize>(), 600);
        }
        assert_eq!(placed(&many, |it| it.votes, Bend::Straight).len(), 4);
    }
}
