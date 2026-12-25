//! How much work there is, in the unit of the plan.

use std::{collections::HashMap, sync::Arc};

use super::{Plan, scope::Found};
use crate::{
    board::{BoardKind, BoardSettings},
    edits::fields::{ORIGINAL, REMAINING},
    facts::{Fact, Index},
    jql::Names,
    model::RefKind,
    store::{Store, StoreError},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Estimate {
    /// The estimate of a board that doesn't count time.
    #[default]
    Points,
    /// The original estimate, as are the hours.
    Days,
    Hours,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estimated {
    pub own: Option<f64>,
    /// Of its open children together, each with its own or else that of its children. Shown when
    /// `own` is empty.
    pub children: Option<f64>,
}

/// Where the points of a work item are, for
/// [`Change::Estimate`](crate::edits::Change::Estimate).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointsIn {
    pub board: String,
    pub field: String,
}

/// The field for points of each work item. One that has none isn't in it.
pub(super) fn points(
    items: &[u64],
    found: &Found,
    store: &Store,
    index: &Index,
    names: &Names,
) -> Result<HashMap<u64, Arc<PointsIn>>, StoreError> {
    let mut boards: HashMap<String, Option<Arc<PointsIn>>> = HashMap::new();
    let mut of_board = |id: &str| -> Result<Option<Arc<PointsIn>>, StoreError> {
        if let Some(known) = boards.get(id) {
            return Ok(known.clone());
        }
        let settings = store.board_settings(id)?;
        let field = settings.and_then(|settings| points_of(&settings, names));
        let board = id.to_string();
        let points = field.map(|field| Arc::new(PointsIn { board, field }));
        boards.insert(id.into(), points.clone());
        Ok(points)
    };
    let found_by = |id: &u64| found.items[*found.places.get(id)?].1.as_deref();
    let mut spaces: HashMap<Arc<str>, Option<Arc<PointsIn>>> = HashMap::new();
    let mut all = HashMap::with_capacity(items.len());
    for item in items.iter().filter_map(|id| index.item(*id)) {
        let own = match found_by(&item.id) {
            Some(board) => of_board(board)?,
            None => None,
        };
        if let Some(own) = own {
            all.insert(item.id, own);
            continue;
        }
        let Some(space) = item.first("project") else {
            continue;
        };
        if !spaces.contains_key(&space.id) {
            let mut first = None;
            for (id, json) in names.things(RefKind::Board) {
                let is_its = json["location"]["projectId"].to_string();
                if first.is_none() && is_its.trim_matches('"') == &*space.id {
                    first = of_board(id)?;
                }
            }
            spaces.insert(space.id.clone(), first);
        }
        all.extend(spaces[&space.id].clone().map(|points| (item.id, points)));
    }
    Ok(all)
}

fn points_of(settings: &BoardSettings, names: &Names) -> Option<String> {
    match settings.kind {
        // Such a board doesn't tell.
        BoardKind::Team { .. } => names.field_of_type("jsw-story-points").map(String::from),
        _ => {
            let is_time = |field: &&String| [ORIGINAL, REMAINING].contains(&field.as_str());
            settings.estimate.clone().filter(|field| !is_time(&field))
        }
    }
}

pub(super) fn estimates(
    items: &[u64],
    plan: &Plan,
    points: &HashMap<u64, Arc<PointsIn>>,
    index: &Index,
    names: &Names,
) -> HashMap<u64, Estimated> {
    // Jira can't take an original estimate away, only make it nothing.
    let hours = |id: u64| match index.item(id)?.get(ORIGINAL)? {
        Fact::Number(seconds) if *seconds > 0.0 => Some(seconds / 3600.0),
        _ => None,
    };
    let own = |id: u64| match plan.estimate {
        Estimate::Points => match index.item(id)?.get(&points.get(&id)?.field)? {
            Fact::Number(points) => Some(*points),
            _ => None,
        },
        Estimate::Hours => hours(id),
        Estimate::Days => {
            let per_day = names.work_time().hours_per_day;
            hours(id).filter(|_| per_day > 0.0).map(|it| it / per_day)
        }
    };
    let parts = match plan.estimate {
        Estimate::Points => 10.0,
        _ => 100.0,
    };
    let round = |number: f64| (number * parts).round() / parts;

    // Read once, because each look at a work item takes time.
    struct Seen {
        parent: Option<usize>,
        own: Option<f64>,
        is_open: bool,
        /// How many children still have to be added.
        waits_for: usize,
        below: Option<f64>,
    }
    let places: HashMap<u64, usize> = items.iter().enumerate().map(|(at, id)| (*id, at)).collect();
    let see = |id: &u64| {
        let item = index.item(*id);
        let status = item.and_then(|item| item.first("status"));
        Seen {
            parent: item.and_then(|item| places.get(&item.parent()?).copied()),
            own: own(*id),
            is_open: !status.is_some_and(|status| names.is_done(&status.id)),
            waits_for: 0,
            below: None,
        }
    };
    let mut all: Vec<Seen> = items.iter().map(see).collect();
    for at in 0..all.len() {
        if let Some(parent) = all[at].parent {
            all[parent].waits_for += 1;
        }
    }
    // From the bottom up. In a circle nothing comes first, so those have only their own.
    let mut ready: Vec<usize> = (0..all.len())
        .filter(|at| all[*at].waits_for == 0)
        .collect();
    while let Some(at) = ready.pop() {
        let Some(parent) = all[at].parent else {
            continue;
        };
        let counts = all[at].own.or(all[at].below).filter(|_| all[at].is_open);
        if let Some(counts) = counts {
            *all[parent].below.get_or_insert_default() += counts;
        }
        all[parent].waits_for -= 1;
        if all[parent].waits_for == 0 {
            ready.push(parent);
        }
    }
    let estimated = items.iter().zip(all).map(|(id, seen)| {
        let children = seen.below.filter(|_| seen.waits_for == 0);
        let estimated = Estimated {
            own: seen.own.map(round),
            children: children.map(round),
        };
        (*id, estimated)
    });
    estimated.collect()
}
