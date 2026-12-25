//! Dependencies as tiles: what blocks something is left of it.

use std::{collections::HashMap, sync::Arc};

use super::{
    Opened,
    capacity::{above, open_of},
    schedule::walk,
};
use crate::{jql::Names, timeline::Dependency};

/// What tiles can be grouped by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupBy {
    Team,
    Sprint,
    Space,
    Parent,
}

/// A work item with a place of its own. The first column and row are 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub item: u64,
    pub column: usize,
    pub row: usize,
    /// The id of its team, sprint, space or parent. Those of one group are below each other.
    pub group: Option<Arc<str>>,
}

/// What one tile has to wait for in another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lifted {
    pub from: u64,
    pub to: u64,
    pub late: bool,
    /// Not when every link has a type with one name for both sides.
    pub arrow: bool,
    pub links: Vec<Dependency>,
}

impl Lifted {
    /// Whether it stands for other links than one between these two.
    pub fn is_sum(&self) -> bool {
        let is_own = |it: &Dependency| it.from == self.from && it.to == self.to;
        self.links.len() > 1 || !self.links.iter().all(is_own)
    }
}

/// Puts the ends of these links in a drawing, each as its parent at `level`. One without a parent
/// there stands for itself. Links inside one tile are left out.
pub fn tiles(
    dependencies: &[Dependency],
    level: u8,
    group: Option<GroupBy>,
    opened: &Opened,
    names: &Names,
) -> (Vec<Tile>, Vec<Lifted>) {
    let levels = names.levels();
    let level_of = |id: u64| {
        let kind = opened.index.item(id)?.first("issuetype")?;
        levels.get(&*kind.id).copied()
    };
    let lift = |mut id: u64| {
        // Every one above it has a higher level, so this ends.
        while level_of(id).unwrap_or_default() < i64::from(level)
            && let Some(up) = above(id, &opened.index, &levels)
            && level_of(up).unwrap_or_default() <= i64::from(level)
        {
            id = up;
        }
        id
    };
    let mut lifted: Vec<Lifted> = Vec::new();
    let mut seen: HashMap<(u64, u64), usize> = HashMap::new();
    for link in dependencies {
        let (from, to) = (lift(link.from), lift(link.to));
        if from == to {
            continue;
        }
        let at = *seen.entry((from, to)).or_insert_with(|| {
            lifted.push(Lifted {
                from,
                to,
                late: false,
                arrow: false,
                links: Vec::new(),
            });
            lifted.len() - 1
        });
        lifted[at].late |= link.late;
        lifted[at].arrow |= link.arrow;
        lifted[at].links.push(link.clone());
    }

    // In the order of the plan, and what is outside it last.
    let order: HashMap<u64, usize> = opened.items.iter().copied().zip(0..).collect();
    let mut nodes: Vec<u64> = lifted.iter().flat_map(|it| [it.from, it.to]).collect();
    nodes.sort_unstable_by_key(|id| (order.get(id).copied().unwrap_or(usize::MAX), *id));
    nodes.dedup();
    let places: HashMap<u64, usize> = nodes.iter().copied().zip(0..).collect();
    let count = nodes.len();
    let (mut next, mut back) = (vec![Vec::new(); count], vec![Vec::new(); count]);
    for it in &lifted {
        let (from, to) = (places[&it.from], places[&it.to]);
        next[from].push(to);
        back[to].push(from);
    }
    let columns = columns(&next, &back);

    let groups: Vec<Option<Arc<str>>> = nodes
        .iter()
        .map(|id| of_group(*id, group?, opened, names))
        .collect();
    let mut lanes: Vec<Option<Arc<str>>> = Vec::new();
    let mut lane_of: HashMap<Option<Arc<str>>, usize> = HashMap::new();
    let mut first: Vec<&Option<Arc<str>>> = groups.iter().collect();
    let sprints: HashMap<String, usize> = match group {
        Some(GroupBy::Sprint) => {
            let all = names.sprints().into_iter();
            all.map(|(it, _)| it.id.to_string()).zip(0..).collect()
        }
        _ => HashMap::new(),
    };
    // Sprints as Jira orders them, the others as they come, and what is in none last.
    first.sort_by_key(|it| {
        let place = it.as_deref().and_then(|id| sprints.get(id)).copied();
        (it.is_none(), place)
    });
    for group in first {
        lane_of.entry(group.clone()).or_insert_with(|| {
            lanes.push(group.clone());
            lanes.len() - 1
        });
    }

    // What hangs together gets rows of its own, so a chain is easy to follow.
    let both: Vec<Vec<usize>> = next
        .iter()
        .zip(&back)
        .map(|(next, back)| next.iter().chain(back).copied().collect())
        .collect();
    let mut seen = vec![false; count];
    let mut blocks: Vec<Vec<Vec<usize>>> = vec![Vec::new(); lanes.len()];
    for at in 0..count {
        let mut parts: HashMap<usize, Vec<usize>> = HashMap::new();
        for it in walk(&[at], &both, &mut seen) {
            parts.entry(lane_of[&groups[it]]).or_default().push(it);
        }
        for (lane, part) in parts {
            blocks[lane].push(part);
        }
    }
    let mut rows: Vec<Option<usize>> = vec![None; count];
    let mut top = 0;
    for mut block in blocks.into_iter().flatten() {
        block.sort_unstable_by_key(|at| (columns[*at], *at));
        let mut height = 0;
        for column in block.chunk_by_mut(|a, b| columns[*a] == columns[*b]) {
            // Beside what it waits for, so lines cross less.
            column.sort_by_key(|at| {
                let before = back[*at].iter().filter_map(|it| rows[*it]);
                (before.min().unwrap_or(usize::MAX), *at)
            });
            for (row, at) in column.iter().enumerate() {
                rows[*at] = Some(top + row);
            }
            height = height.max(column.len());
        }
        top += height;
    }
    let tiles = nodes.iter().enumerate().map(|(at, item)| Tile {
        item: *item,
        column: columns[at],
        row: rows[at].unwrap_or_default(),
        group: groups[at].clone(),
    });
    (tiles.collect(), lifted)
}

/// The column of each: after everything that leads to it. In a circle it goes by their order.
fn columns(next: &[Vec<usize>], back: &[Vec<usize>]) -> Vec<usize> {
    let count = next.len();
    let all: Vec<usize> = (0..count).collect();
    let order = walk(&all, next, &mut vec![false; count]);
    // What can reach each other both ways has the same number, and what comes first a lower one.
    let (mut circle, mut seen) = (vec![0; count], vec![false; count]);
    for (number, at) in order.iter().rev().enumerate() {
        for it in walk(&[*at], back, &mut seen) {
            circle[it] = number;
        }
    }
    let mut sorted = all;
    sorted.sort_unstable_by_key(|at| (circle[*at], *at));
    let mut columns = vec![0; count];
    for from in sorted {
        for to in &next[from] {
            if (circle[from], from) < (circle[*to], *to) {
                columns[*to] = columns[*to].max(columns[from] + 1);
            }
        }
    }
    columns
}

fn of_group(id: u64, group: GroupBy, opened: &Opened, names: &Names) -> Option<Arc<str>> {
    let item = opened.index.item(id)?;
    let named = match group {
        GroupBy::Team => {
            if let Some(team) = opened.own_teams.get(&id) {
                return Some(team.as_str().into());
            }
            item.first(names.field_of_type("atlassian-team")?)
        }
        GroupBy::Sprint => open_of(item.items(names.sprint_field()?), names),
        GroupBy::Space => item.first("project"),
        GroupBy::Parent => item.first("parent"),
    };
    Some(named?.id.clone())
}
