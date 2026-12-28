//! The content tree of a space without a screen: its orders, what is open in it, and the search by
//! title. [`tree_view`](super::tree_view) draws it.

use std::collections::{BTreeSet, HashMap};

use jirst_core::{
    edits::is_new,
    search::fold,
    wiki::{
        self, Life, Node,
        cql::{CqlError, Join, Words, words},
    },
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Tree,
    /// What this person opened, the last one first.
    Visits,
    Changed,
    Title,
}

impl Order {
    pub const ALL: [Order; 4] = [Order::Tree, Order::Visits, Order::Changed, Order::Title];

    pub fn name(self) -> &'static str {
        match self {
            Order::Tree => "Tree",
            Order::Visits => "My visits",
            Order::Changed => "Last updated",
            Order::Title => "Title, A to Z",
        }
    }
}

/// How someone left the tree of a space.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub order: Order,
    pub open: BTreeSet<u64>,
    pub hides_other: bool,
    pub shows_archived: bool,
    pub hides_shortcuts: bool,
}

/// What a row is about. It stays the same when the list around it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Overview,
    Blog,
    Content(u64),
    /// "Other content", which Confluence doesn't show in the tree, or which is below something that
    /// this person can't see.
    Other,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    /// 0 at the top.
    pub level: usize,
    /// Its place among the rows with the same parent, from 1, and how many those are.
    pub place: (usize, usize),
    /// `None` without anything below it.
    pub is_open: Option<bool>,
    /// It is only there because something below it was found.
    pub is_on_the_way: bool,
}

/// Where something in the hand goes, and how the tree shows that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    /// `None` is next to the overview, where Confluence doesn't show it.
    pub parent: Option<u64>,
    /// At the end without one.
    pub before: Option<u64>,
    pub shows: Shows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Into(Key),
    /// A line above this row.
    Above(Key),
    /// A line below this row, on this level.
    Below(Key, usize),
}

/// One place with the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    /// Into what is above it on the same level.
    In,
    /// Behind what it is in.
    Out,
}

/// How much of a row is for the line above it, and for the one below it.
const EDGE: f32 = 0.25;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The page that is the overview. It has a row of its own, and what is below it starts at the top.
    Home,
    Tree,
    /// Next to the overview, or below something that this person can't see.
    Other,
    Archived,
}

/// The words in "Search by title".
pub struct Filter {
    typed: Words,
    /// The same with the last word as the start of one, because someone may still be typing it.
    started: Option<Words>,
}

impl Filter {
    /// `None` when there is nothing to look for.
    pub fn new(text: &str) -> Result<Option<Filter>, CqlError> {
        let typed = words(text, Join::Any)?;
        if typed.is_empty() {
            return Ok(None);
        }
        let last = text.split_whitespace().last().unwrap_or_default();
        let can_go_on = text.ends_with(char::is_alphanumeric)
            && !matches!(last, "AND" | "OR" | "NOT")
            // Inside a phrase a star is a sign like any other.
            && text.matches(['"', '“', '”', '„']).count().is_multiple_of(2);
        let started = can_go_on.then(|| words(&format!("{text}*"), Join::Any));
        let started = started.and_then(Result::ok);
        Ok(Some(Filter { typed, started }))
    }

    fn finds(&self, title: &str) -> bool {
        let started = self.started.as_ref();
        self.typed.matches(title) || started.is_some_and(|it| it.matches(title))
    }
}

/// The content of one space.
#[derive(Default)]
pub struct Tree {
    /// In the order of the tree, each part after the one before it.
    nodes: Vec<(Part, Node)>,
    at: HashMap<u64, usize>,
    home: Option<u64>,
    visits: Vec<u64>,
    /// The places in `nodes` in an order that isn't that of the tree.
    sorted: Option<(Order, Vec<usize>)>,
}

impl Tree {
    /// `home` is the page that is the overview of the space.
    pub fn new(tree: wiki::Tree, home: Option<u64>, visits: Vec<u64>) -> Tree {
        let mut nodes = Vec::with_capacity(tree.rows.len() + tree.other.len());
        let mut other = Vec::new();
        let (mut in_home, mut is_beside) = (false, false);
        for mut node in tree.rows {
            if node.level == 0 {
                in_home = Some(node.id) == home;
                if in_home {
                    nodes.insert(0, (Part::Home, node));
                    continue;
                }
                // Confluence hides what is next to the overview. A draft without a place goes below it.
                is_beside = home.is_some() && node.parent.is_none() && !is_draft(&node);
            }
            if is_beside && !in_home {
                other.push((Part::Other, node));
                continue;
            }
            node.level -= usize::from(in_home);
            nodes.push((Part::Tree, node));
        }
        // When this person can't see the overview itself, what is below it isn't lost.
        let mut is_below_home = false;
        for node in tree.other {
            if node.level == 0 {
                is_below_home = home.is_some() && node.parent == home;
            }
            match is_below_home {
                true => nodes.push((Part::Tree, node)),
                false => other.push((Part::Other, node)),
            }
        }
        nodes.append(&mut other);
        nodes.extend(tree.archived.into_iter().map(|it| (Part::Archived, it)));
        let at = nodes.iter().enumerate().map(|(at, (_, it))| (it.id, at));
        Tree {
            at: at.collect(),
            nodes,
            home,
            visits,
            sorted: None,
        }
    }

    pub fn node(&self, id: u64) -> Option<&Node> {
        self.at.get(&id).map(|at| &self.nodes[*at].1)
    }

    /// Whether this is the page that is the overview.
    pub fn is_home(&self, id: u64) -> bool {
        let at = self.at.get(&id);
        at.is_some_and(|at| self.nodes[*at].0 == Part::Home)
    }

    /// Something in the tree, with its place in the list.
    fn placed(&self, id: u64) -> Option<(usize, Part, &Node)> {
        let at = *self.at.get(&id)?;
        let (part, node) = &self.nodes[at];
        matches!(part, Part::Tree | Part::Other).then_some((at, *part, node))
    }

    /// What it is in, as Confluence has it.
    fn parent_of(&self, id: u64) -> Option<u64> {
        let (_, part, node) = self.placed(id)?;
        node.parent.or(self.home.filter(|_| part == Part::Tree))
    }

    /// The row that it is in.
    fn above(&self, id: u64) -> Option<u64> {
        let (at, part, node) = self.placed(id)?;
        let mut before = self.nodes[..at].iter().rev().take_while(|it| it.0 == part);
        let above = before.find(|it| it.1.level < node.level)?;
        Some(above.1.id)
    }

    /// Whether what is directly there has no order, or isn't in one place.
    fn is_loose(&self, id: u64) -> bool {
        let it = self.placed(id);
        it.is_some_and(|(_, part, node)| part == Part::Other && node.level == 0)
    }

    /// The next one in the same thing that Confluence has too, without `held`.
    fn next(&self, id: u64, held: &[u64]) -> Option<u64> {
        let (at, part, node) = self.placed(id)?;
        let after = self.nodes[at + 1..].iter();
        beside(after, (part, node.level), held)
    }

    fn previous(&self, id: u64, held: &[u64]) -> Option<u64> {
        let (at, part, node) = self.placed(id)?;
        let before = self.nodes[..at].iter().rev();
        beside(before, (part, node.level), held)
    }

    fn first_in(&self, id: u64, held: &[u64]) -> Option<u64> {
        let (at, part, node) = self.placed(id)?;
        beside(self.nodes[at + 1..].iter(), (part, node.level + 1), held)
    }

    fn is_in(&self, id: u64, held: &[u64]) -> bool {
        let mut up = Some(id);
        while let Some(id) = up {
            if held.contains(&id) {
                return true;
            }
            up = self.above(id);
        }
        false
    }

    /// These in the order of the tree, without what is in one of the others.
    pub fn tops(&self, ids: &[u64]) -> Vec<u64> {
        let mut all: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|it| self.at.contains_key(it))
            .collect();
        all.sort_by_key(|it| self.at[it]);
        let is_top = |id: &u64| !self.above(*id).is_some_and(|it| self.is_in(it, ids));
        all.into_iter().filter(is_top).collect()
    }

    /// Where `held` goes from a height in this row, 0 at its top and 1 at its bottom. Below the last
    /// one of a branch, `level` says out of how much of it. `None` where it can't go, or is already.
    pub fn spot(&self, row: &Row, height: f32, level: usize, held: &[u64]) -> Option<Spot> {
        let into = |parent, key| Spot {
            parent,
            before: None,
            shows: Shows::Into(key),
        };
        let spot = match row.key {
            Key::Overview => into(self.home, row.key),
            Key::Other => into(None, row.key),
            Key::Blog | Key::Archived => return None,
            Key::Content(id) => {
                let (_, _, node) = self.placed(id)?;
                if self.is_in(id, held) {
                    return None;
                }
                let is_edge = !(EDGE..=1. - EDGE).contains(&height);
                let has_draft = held.iter().any(|it| self.is_draft(*it));
                match is_edge && !has_draft {
                    false => into(Some(id), row.key),
                    true if self.is_loose(id) && node.parent.is_none() => into(None, Key::Other),
                    true if self.is_loose(id) => into(Some(id), row.key),
                    true if height > EDGE => self.below(id, row, level, held),
                    true if self.is_draft(id) => return None,
                    true => Spot {
                        parent: self.parent_of(id),
                        before: Some(id),
                        shows: Shows::Above(row.key),
                    },
                }
            }
        };
        let is_there = |id: u64| {
            let is_same = self.parent_of(id) == spot.parent;
            is_same && (self.is_loose(id) || self.next(id, &[]) == spot.before)
        };
        let stays = matches!(held, [id] if is_there(*id));
        (!stays).then_some(spot)
    }

    fn below(&self, id: u64, row: &Row, level: usize, held: &[u64]) -> Spot {
        if row.is_open == Some(true) {
            return Spot {
                parent: Some(id),
                before: self.first_in(id, held),
                shows: Shows::Below(row.key, row.level + 1),
            };
        }
        let (mut behind, mut at) = (id, row.level);
        while at > level
            && self.next(behind, &[]).is_none()
            && let Some(above) = self.above(behind).filter(|it| !self.is_loose(*it))
        {
            (behind, at) = (above, at - 1);
        }
        Spot {
            parent: self.parent_of(behind),
            before: self.next(behind, held),
            shows: Shows::Below(row.key, at),
        }
    }

    /// Where these go with a key: the parent, and what it goes in front of. Or why not.
    pub fn step(
        &self,
        held: &[u64],
        step: Step,
    ) -> Result<(Option<u64>, Option<u64>), &'static str> {
        let (Some(first), Some(last)) = (held.first(), held.last()) else {
            return Err("This isn't in the tree");
        };
        let is_loose = self.is_loose(*first);
        if step != Step::In && is_loose {
            return Err("Other content has no order. Use Move… to give it a place");
        }
        if matches!(step, Step::Up | Step::Down) && held.iter().any(|it| self.is_draft(*it)) {
            return Err("A draft gets its place in the order when it is published");
        }
        match step {
            Step::Up => {
                let before = self.previous(*first, held).ok_or("This is the first one")?;
                Ok((self.parent_of(*first), Some(before)))
            }
            Step::Down => {
                let after = self.next(*last, held).ok_or("This is the last one")?;
                Ok((self.parent_of(*last), self.next(after, held)))
            }
            Step::In => {
                let into = self.previous(*first, held);
                let into = into.ok_or("There is nothing above it on this level to go into")?;
                Ok((Some(into), None))
            }
            Step::Out => match self.above(*first) {
                Some(above) if !self.is_loose(above) => {
                    Ok((self.parent_of(above), self.next(above, held)))
                }
                _ => Err("This is at the top already"),
            },
        }
    }

    /// Something that nobody published has no place among the others yet.
    fn is_draft(&self, id: u64) -> bool {
        self.node(id).is_some_and(is_draft)
    }

    pub fn visits(&self) -> &[u64] {
        &self.visits
    }

    pub fn set_visits(&mut self, visits: Vec<u64>) {
        self.visits = visits;
        self.sorted = None;
    }

    /// Someone opened this. What they opened before stays in its place, because the list is on the
    /// screen.
    pub fn visited(&mut self, id: u64) {
        if !self.visits.contains(&id) {
            self.visits.insert(0, id);
            self.sorted = None;
        }
    }

    /// Opens everything above this content.
    pub fn reveal(&self, id: u64, look: &mut Look) {
        let Some(at) = self.at.get(&id) else { return };
        match self.nodes[*at].0 {
            Part::Archived => return look.shows_archived = true,
            Part::Other => look.hides_other = false,
            Part::Tree | Part::Home => {}
        }
        // By the levels and not the parents, because two pages can be each other's parent.
        let mut level = self.nodes[*at].1.level;
        for (_, node) in self.nodes[..*at].iter().rev() {
            if level == 0 {
                break;
            }
            if node.level < level {
                look.open.insert(node.id);
                level = node.level;
            }
        }
    }

    /// What shows, from top to bottom.
    pub fn rows(&mut self, look: &Look, filter: Option<&Filter>) -> Vec<Row> {
        if look.order != Order::Tree {
            self.sort(look.order);
        }
        let row = |key, level, is_open| Row {
            key,
            level,
            place: (0, 0),
            is_open,
            is_on_the_way: false,
        };
        let mut rows = Vec::new();
        if filter.is_none() {
            rows.extend([Key::Overview, Key::Blog].map(|key| row(key, 0, None)));
        }
        let part = |part| {
            let start = self.nodes.partition_point(|it| rank(it.0) < rank(part));
            let end = self.nodes.partition_point(|it| rank(it.0) <= rank(part));
            start..end
        };
        match look.order {
            Order::Tree => {
                if filter.is_some() {
                    self.add(part(Part::Home), 0, look, filter, &mut rows);
                }
                self.add(part(Part::Tree), 0, look, filter, &mut rows);
                let mut other = Vec::new();
                self.add(part(Part::Other), 1, look, filter, &mut other);
                if !other.is_empty() {
                    let is_open = filter.is_some() || !look.hides_other;
                    rows.push(row(Key::Other, 0, Some(is_open)));
                    rows.extend(other.into_iter().filter(|_| is_open));
                }
            }
            order => {
                let sorted = self.sorted.as_ref().filter(|it| it.0 == order);
                let nodes = sorted.into_iter().flat_map(|it| &it.1);
                let nodes = nodes.map(|at| &self.nodes[*at].1);
                let found = nodes.filter(|it| filter.is_none_or(|by| by.finds(title(it))));
                rows.extend(found.map(|it| row(Key::Content(it.id), 0, None)));
            }
        }
        let archived = self.nodes[part(Part::Archived)].iter().map(|it| &it.1);
        let archived = archived.filter(|it| filter.is_none_or(|by| by.finds(title(it))));
        let archived: Vec<Row> = archived
            .map(|it| row(Key::Content(it.id), 1, None))
            .collect();
        if !archived.is_empty() {
            let is_open = filter.is_some() || look.shows_archived;
            rows.push(row(Key::Archived, 0, Some(is_open)));
            rows.extend(archived.into_iter().filter(|_| is_open));
        }
        count(&mut rows);
        rows
    }

    /// Adds the rows of a part of the tree, this many levels deeper.
    fn add(
        &self,
        part: std::ops::Range<usize>,
        deeper: usize,
        look: &Look,
        filter: Option<&Filter>,
        rows: &mut Vec<Row>,
    ) {
        let nodes = &self.nodes[part];
        let found = filter.map(|filter| found(nodes, filter));
        // Everything below this level is in something closed.
        let mut closed = None;
        for (at, (_, node)) in nodes.iter().enumerate() {
            if closed.is_some_and(|level| node.level > level) {
                continue;
            }
            closed = None;
            // While searching only what was found counts, and all of that shows.
            let (is_hit, has_more) = match &found {
                Some(found) => found[at],
                None => (
                    true,
                    nodes.get(at + 1).is_some_and(|it| it.1.level > node.level),
                ),
            };
            if !is_hit && !has_more {
                continue;
            }
            let is_open = filter.is_some() || look.open.contains(&node.id);
            if !is_open {
                closed = Some(node.level);
            }
            rows.push(Row {
                key: Key::Content(node.id),
                level: node.level + deeper,
                place: (0, 0),
                is_open: has_more.then_some(is_open),
                is_on_the_way: !is_hit,
            });
        }
    }

    fn sort(&mut self, order: Order) {
        if self.sorted.as_ref().is_some_and(|it| it.0 == order) {
            return;
        }
        let nodes = self.nodes.iter().enumerate();
        let nodes = nodes.filter(|(_, (part, _))| *part != Part::Archived);
        let mut all: Vec<usize> = nodes.map(|(at, _)| at).collect();
        let node = |at: usize| &self.nodes[at].1;
        match order {
            Order::Tree => {}
            Order::Visits => {
                let there = self.visits.iter().filter_map(|id| self.at.get(id));
                let there = there.filter(|at| self.nodes[**at].0 != Part::Archived);
                all = there.copied().collect();
            }
            Order::Changed => {
                all.sort_by_key(|at| (std::cmp::Reverse(node(*at).changed), node(*at).id));
            }
            Order::Title => all.sort_by_cached_key(|at| {
                let title = fold(title(node(*at)));
                // Numbers and signs come first, as in Confluence.
                let is_word = title.starts_with(char::is_alphabetic);
                (is_word, title, node(*at).id)
            }),
        }
        self.sorted = Some((order, all));
    }
}

fn is_draft(node: &Node) -> bool {
    is_new(node.id) && node.status == Life::Draft
}

/// The first on this level, before the branch ends.
fn beside<'a>(
    nodes: impl Iterator<Item = &'a (Part, Node)>,
    (part, level): (Part, usize),
    held: &[u64],
) -> Option<u64> {
    let mut branch = nodes.take_while(|(of, it)| *of == part && it.level >= level);
    let found = branch.find(|(_, it)| it.level == level && !held.contains(&it.id) && !is_draft(it));
    found.map(|it| it.1.id)
}

fn rank(part: Part) -> usize {
    part as usize
}

/// How a title shows. Only something that was never published can be without one.
pub fn title(node: &Node) -> &str {
    match node.title.trim() {
        "" => "Untitled",
        _ => &node.title,
    }
}

/// Per node whether it was found, and whether something below it was.
fn found(nodes: &[(Part, Node)], filter: &Filter) -> Vec<(bool, bool)> {
    let mut all = vec![(false, false); nodes.len()];
    // Per level, whether something was found below the next node up from here on that level.
    let mut wanted: Vec<bool> = Vec::new();
    for (at, (_, node)) in nodes.iter().enumerate().rev() {
        let is_hit = filter.finds(title(node));
        let is_above = wanted.get(node.level) == Some(&true);
        all[at] = (is_hit, is_above);
        wanted.resize(node.level, false);
        if let Some(parent) = wanted.last_mut() {
            *parent |= is_hit || is_above;
        }
    }
    all
}

/// Fills in the place of every row among its neighbours.
pub(super) fn count(rows: &mut [Row]) {
    // The rows so far with the same parent, per level.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut done = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        while groups.len() > row.level + 1 {
            done.extend(groups.pop());
        }
        groups.resize_with(row.level + 1, Vec::new);
        groups[row.level].push(at);
    }
    for group in done.into_iter().chain(groups) {
        for (place, at) in group.iter().enumerate() {
            rows[*at].place = (place + 1, group.len());
        }
    }
}

/// What a screen reader says about a content, next to its place.
pub fn about(node: &Node, kind: &str) -> String {
    let mut words = vec![title(node).to_string(), kind.to_lowercase()];
    if node.status == Life::Draft {
        words.push("draft".into());
    }
    words.extend(lock(node.lock).map(String::from));
    words.join(", ")
}

/// Why there is a lock on it.
pub fn lock(lock: wiki::Lock) -> Option<&'static str> {
    match lock {
        wiki::Lock::Unknown | wiki::Lock::Open => None,
        wiki::Lock::ForEditing => Some("Only some people can edit this"),
        wiki::Lock::ForSeeing => Some("Only some people can see this"),
    }
}

/// The emoji of a page. Confluence writes it as code points, such as `1f600`.
pub fn letters(stored: &str) -> Option<String> {
    let letter = |code: &str| char::from_u32(u32::from_str_radix(code, 16).ok()?);
    let letters: Option<String> = stored.split('-').map(letter).collect();
    letters.filter(|it| !it.chars().any(|it| it.is_ascii()))
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use jirst_core::wiki::{Kind, Lock};

    use super::*;

    fn node(id: u64, parent: Option<u64>, level: usize, title: &str) -> Node {
        Node {
            id,
            kind: Kind::Page,
            parent,
            level,
            title: title.into(),
            status: Life::Current,
            live: false,
            emoji: None,
            lock: Lock::Open,
            changed: DateTime::from_timestamp(id as i64 * 60, 0),
        }
    }

    /// Home (1) with Quotes (2, with Rounding 3 and Exceptions 4) and Lunch (5). Beside it 6 with 7.
    fn tree() -> Tree {
        let rows = vec![
            node(1, None, 0, "Home"),
            node(2, Some(1), 1, "Quotes"),
            node(3, Some(2), 2, "Rounding"),
            node(4, Some(2), 2, "Exceptions"),
            node(5, Some(1), 1, "Lunch"),
            node(6, None, 0, "2027 plans"),
            node(7, Some(6), 1, "Étage"),
        ];
        let other = vec![node(8, Some(99), 0, "Lost quote"), node(9, Some(8), 1, "x")];
        let archived = vec![node(10, None, 0, "Old quotes")];
        let tree = wiki::Tree {
            rows,
            other,
            archived,
        };
        Tree::new(tree, Some(1), vec![5, 10, 3, 77])
    }

    fn keys(rows: &[Row]) -> Vec<Key> {
        rows.iter().map(|it| it.key).collect()
    }

    fn ids(rows: &[Row]) -> Vec<u64> {
        let ids = rows.iter().filter_map(|it| match it.key {
            Key::Content(id) => Some(id),
            _ => None,
        });
        ids.collect()
    }

    #[test]
    fn opens_and_closes() {
        let (mut tree, mut look) = (tree(), Look::default());
        let rows = tree.rows(&look, None);
        // What is below the overview starts at the top.
        let closed = [
            Key::Overview,
            Key::Blog,
            Key::Content(2),
            Key::Content(5),
            Key::Other,
            // Next to the overview, where Confluence doesn't show it.
            Key::Content(6),
            Key::Content(8),
            Key::Archived,
        ];
        assert_eq!(keys(&rows), closed);
        assert_eq!((rows[2].is_open, rows[3].is_open), (Some(false), None));
        assert_eq!((rows[2].place, rows[7].place), ((3, 6), (6, 6)));
        assert_eq!((rows[6].level, rows[6].place), (1, (2, 2)));

        look.open.extend([2, 6]);
        look.hides_other = true;
        look.shows_archived = true;
        let rows = tree.rows(&look, None);
        assert_eq!(ids(&rows), [2, 3, 4, 5, 10]);
        assert_eq!((rows[4].level, rows[4].place), (1, (2, 2)));
    }

    #[test]
    fn reveals() {
        let (mut tree, mut look) = (tree(), Look::default());
        look.hides_other = true;
        tree.reveal(4, &mut look);
        assert_eq!(look.open.iter().copied().collect::<Vec<_>>(), [2]);
        tree.reveal(9, &mut look);
        tree.reveal(10, &mut look);
        assert_eq!(ids(&tree.rows(&look, None)), [2, 3, 4, 5, 6, 8, 9, 10]);
        // Not in this space.
        let before = look.clone();
        tree.reveal(77, &mut look);
        assert_eq!(look, before);
    }

    #[test]
    fn flat_orders() {
        let mut tree = tree();
        let mut in_order = |order| {
            let look = Look {
                order,
                ..Look::default()
            };
            ids(&tree.rows(&look, None))
        };
        assert_eq!(in_order(Order::Title), [6, 7, 4, 1, 8, 5, 2, 3, 9]);
        assert_eq!(in_order(Order::Changed), [9, 8, 7, 6, 5, 4, 3, 2, 1]);
        // Without what is archived, or in another space.
        assert_eq!(in_order(Order::Visits), [5, 3]);
        tree.visited(3);
        tree.visited(2);
        let look = Look {
            order: Order::Visits,
            ..Look::default()
        };
        assert_eq!(ids(&tree.rows(&look, None)), [2, 5, 3]);
    }

    #[test]
    fn searches_titles() {
        let mut tree = tree();
        let mut find = |text: &str| {
            let filter = Filter::new(text).ok().unwrap().unwrap();
            let rows = tree.rows(&Look::default(), Some(&filter));
            let on_the_way = rows.iter().filter(|it| it.is_on_the_way);
            let on_the_way = on_the_way.map(|it| it.key).collect::<Vec<_>>();
            (ids(&rows), ids_of(&on_the_way))
        };
        // The parent of a hit is only on the way.
        assert_eq!(find("rounding"), (vec![2, 3], vec![2]));
        assert_eq!(find("rounding lunch"), (vec![2, 3, 5], vec![2]));
        assert_eq!(find("exc"), (vec![2, 4], vec![2]));
        assert_eq!(find("etage"), (vec![6, 7], vec![6]));
        assert_eq!(find("quotes"), (vec![2, 8, 10], vec![]));
        assert_eq!(find("quotes NOT old"), (vec![2, 8], vec![]));
        assert_eq!(find("\"old quotes\""), (vec![10], vec![]));
        assert_eq!(find("home"), (vec![1], vec![]));
        assert_eq!(find("nothing"), (vec![], vec![]));
        assert!(Filter::new("  ").ok().unwrap().is_none());
        assert!(Filter::new("*a").is_err());
    }

    fn ids_of(keys: &[Key]) -> Vec<u64> {
        let ids = keys.iter().map(|it| match it {
            Key::Content(id) => *id,
            _ => 0,
        });
        ids.collect()
    }

    /// The overview can be restricted, and what is below it not.
    #[test]
    fn hidden_overview() {
        let lost = wiki::Tree {
            other: vec![node(2, Some(1), 0, "a"), node(3, Some(9), 0, "b")],
            ..wiki::Tree::default()
        };
        let mut tree = Tree::new(lost, Some(1), Vec::new());
        let rows = keys(&tree.rows(&Look::default(), None));
        let wanted = [Key::Content(2), Key::Other, Key::Content(3)];
        assert_eq!(rows[2..], wanted);
    }

    #[test]
    fn emoji() {
        assert_eq!(letters("1f680").as_deref(), Some("🚀"));
        assert_eq!(letters("1f468-200d-1f4bb").as_deref(), Some("👨‍💻"));
        assert_eq!((letters("41"), letters("rocket")), (None, None));
    }
}
