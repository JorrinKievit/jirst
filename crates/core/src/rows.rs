//! Work items as the rows of a list or timeline: in order, below their parent and in groups.

use std::{
    cmp::{Ordering, Reverse},
    collections::{HashMap, HashSet, hash_map},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{
    details::is_time,
    duration,
    facts::{Fact, Facts, Index, Named},
    jql::{Kind, Names, split_key},
    spans::SprintOrder,
};

/// How someone wants to see the rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RowsView {
    /// The id of a field.
    pub group: Option<String>,
    /// `None` is by rank.
    pub sort: Option<Sort>,
    /// Children below their parent. Otherwise it is one flat list.
    pub nested: bool,
    pub hide_done: bool,
    /// What [`closing`] gives for the rows that are closed.
    pub closed: Vec<String>,
}

impl Default for RowsView {
    fn default() -> RowsView {
        RowsView {
            group: None,
            sort: None,
            nested: true,
            hide_done: false,
            closed: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    /// The id of a field.
    pub field: String,
    pub down: bool,
}

/// The id of the column with the type, key and summary. Jira has no field with it.
pub const WORK: &str = "work";

/// A column of a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    /// The id of a field.
    pub field: String,
    pub width: Option<f32>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Row {
    Group {
        /// Different for every field and value.
        id: String,
        name: Arc<str>,
        /// `None` for the work items that have nothing in this field.
        value: Option<Named>,
        /// How many work items are in it, on every level, without the muted ones.
        count: usize,
        open: bool,
    },
    Item {
        id: u64,
        /// Below how many other work items it is. A group doesn't count.
        depth: u8,
        /// How many direct children are in scope. The filter can hide them.
        children: usize,
        open: bool,
        /// It doesn't match the filter, and is only here for something below it.
        muted: bool,
    },
    /// Above the work items that have no parent here and could have one. `count` is how many rows
    /// are directly below it, so a muted one counts too.
    Rest { count: usize, open: bool },
}

pub struct Rows {
    pub rows: Vec<Row>,
    /// Each work item once, also in a closed row. Without the muted ones.
    pub total: usize,
    /// How many finished ones match the filter and aren't here.
    pub done_hidden: usize,
}

/// What goes in [`RowsView::closed`] for this row. `under` is the id of the group it is in.
pub fn closing(row: &Row, under: Option<&str>) -> String {
    match row {
        Row::Group { id, .. } => id.clone(),
        Row::Item { id, .. } => closing_item(*id, under),
        Row::Rest { .. } => closing_rest(under),
    }
}

// The id of a group starts with that of a field, so these are never the same as one.
fn closing_item(id: u64, under: Option<&str>) -> String {
    format!("{id}/{}", under.unwrap_or_default())
}

fn closing_rest(under: Option<&str>) -> String {
    format!("/{}", under.unwrap_or_default())
}

/// Groups that aren't just the values of a field, in their order. An item in none of them comes
/// last.
#[derive(Clone, Default)]
pub struct Lanes {
    pub all: Vec<Named>,
    /// The places in `all` of each work item.
    pub of: HashMap<u64, Vec<usize>>,
}

/// What a plan has more than a list.
#[derive(Clone, Copy, Default)]
pub struct More<'a> {
    /// In place of the values of the field to group by.
    pub lanes: Option<&'a Lanes>,
    /// These don't match and show all the same, muted.
    pub also: Option<&'a HashSet<u64>>,
}

/// Puts work items in rows. `items` is everything in scope, and `matches` what the filter leaves.
/// Without a filter that is `None`. With `lone_last`, the ones that could have a parent and have
/// none here come last, under [`Row::Rest`].
pub fn rows(
    items: &[u64],
    matches: Option<&HashSet<u64>>,
    view: &RowsView,
    lone_last: bool,
    index: &Index,
    names: &Names,
) -> Rows {
    rows_with(
        items,
        matches,
        view,
        lone_last,
        More::default(),
        index,
        names,
    )
}

/// The same with what a plan has more.
pub fn rows_with(
    items: &[u64],
    matches: Option<&HashSet<u64>>,
    view: &RowsView,
    lone_last: bool,
    more: More,
    index: &Index,
    names: &Names,
) -> Rows {
    let values = Values {
        index,
        names,
        sprints: SprintOrder::new(names),
    };
    let mut entries = values.entries(items, matches, view, lone_last);
    if let Some(also) = more.also {
        for entry in &mut entries {
            entry.comes_along = !entry.matches && also.contains(&entry.id);
        }
    }
    let mut layout = Layout {
        closed: view.closed.iter().map(String::as_str).collect(),
        rows: Vec::new(),
        places: vec![None; entries.len()],
        shown: vec![false; entries.len()],
    };
    match &view.group {
        None => {
            let tree = layout.tree(&entries);
            layout.count(&tree);
            layout.add(&tree, None);
        }
        Some(field) => {
            let groups = match more.lanes {
                Some(lanes) => in_lanes(lanes, &entries),
                None => values.groups(field, &entries),
            };
            for (value, members) in groups {
                let tree = layout.tree(&members);
                let count = layout.count(&tree);
                if count == 0 {
                    continue;
                }
                let id = match &value {
                    Some(value) => format!("{field}:{}", value.id),
                    // Not the same as a value without a text.
                    None => field.clone(),
                };
                let open = !layout.closed.contains(&*id);
                let name = value.as_ref().map(|value| value.name.clone());
                layout.rows.push(Row::Group {
                    id: id.clone(),
                    name: name.unwrap_or_else(|| "None".into()),
                    value,
                    count,
                    open,
                });
                if open {
                    layout.add(&tree, Some(&id));
                }
            }
        }
    }
    let hidden = |it: &&Entry| it.matches && it.is_hidden && !layout.shown[it.at];
    Rows {
        total: layout.shown.iter().filter(|is_shown| **is_shown).count(),
        done_hidden: entries.iter().filter(hidden).count(),
        rows: layout.rows,
    }
}

/// The lanes with their work items, and then what is in none.
fn in_lanes<'e>(lanes: &Lanes, entries: &[Entry<'e>]) -> Vec<(Option<Named>, Vec<Entry<'e>>)> {
    let mut members = vec![Vec::new(); lanes.all.len()];
    let mut none = Vec::new();
    for entry in entries {
        let places = lanes.of.get(&entry.id).filter(|it| !it.is_empty());
        match places {
            Some(places) => places.iter().for_each(|at| members[*at].push(*entry)),
            None => none.push(*entry),
        }
    }
    let all = lanes.all.iter().cloned().map(Some).zip(members);
    all.chain([(None, none)]).collect()
}

/// A work item in scope.
#[derive(Clone, Copy)]
struct Entry<'a> {
    id: u64,
    /// Its place among all of them.
    at: usize,
    /// The place of its parent. `None` in a flat list.
    parent: Option<usize>,
    children: usize,
    /// What is in the field to group by.
    group: Option<&'a Fact>,
    matches: bool,
    /// It doesn't match, and shows because of what it belongs to.
    comes_along: bool,
    /// It is finished, and those are hidden.
    is_hidden: bool,
    could_have_parent: bool,
}

/// The work items of one group, or all of them, with what shows of them.
struct Tree<'a> {
    entries: &'a [Entry<'a>],
    shown: Vec<bool>,
    /// In order.
    children: Vec<Vec<usize>>,
    tops: Vec<usize>,
}

impl<'a> Tree<'a> {
    /// `places` has the place in `entries` of each work item that is in there.
    fn new(entries: &'a [Entry<'a>], places: &[Option<usize>]) -> Tree<'a> {
        let parent = |it: &Entry| places[it.parent?];
        let mut parents: Vec<Option<usize>> = entries.iter().map(parent).collect();
        cut_circles(&mut parents);

        let shows = |it: &Entry| (it.matches || it.comes_along) && !it.is_hidden;
        let mut shown: Vec<bool> = entries.iter().map(shows).collect();
        for at in 0..entries.len() {
            if !shows(&entries[at]) {
                continue;
            }
            // What is above it comes along, also when it is finished or doesn't match.
            let mut above = parents[at];
            while let Some(at) = above.filter(|at| !shown[*at]) {
                shown[at] = true;
                above = parents[at];
            }
        }
        let mut children = vec![Vec::new(); entries.len()];
        let mut tops = Vec::new();
        for at in (0..entries.len()).filter(|at| shown[*at]) {
            match parents[at] {
                Some(parent) => children[parent].push(at),
                None => tops.push(at),
            }
        }
        Tree {
            entries,
            shown,
            children,
            tops,
        }
    }
}

/// In damaged data, work items can be above each other in a circle. The first of those becomes one
/// without a parent, so all of them still show.
fn cut_circles(parents: &mut [Option<usize>]) {
    // The walk in which each one was passed.
    let mut passed = vec![usize::MAX; parents.len()];
    for walk in 0..parents.len() {
        let mut next = Some(walk);
        while let Some(at) = next.filter(|at| passed[*at] == usize::MAX) {
            passed[at] = walk;
            next = parents[at];
        }
        let Some(start) = next.filter(|at| passed[*at] == walk) else {
            continue;
        };
        let (mut first, mut at) = (start, parents[start]);
        while let Some(member) = at.filter(|at| *at != start) {
            first = first.min(member);
            at = parents[member];
        }
        parents[first] = None;
    }
}

struct Layout<'a> {
    closed: HashSet<&'a str>,
    rows: Vec<Row>,
    /// Only for [`Layout::tree`], so not every group needs one of its own.
    places: Vec<Option<usize>>,
    /// Without the muted ones.
    shown: Vec<bool>,
}

impl Layout<'_> {
    fn tree<'e>(&mut self, entries: &'e [Entry<'e>]) -> Tree<'e> {
        for (at, entry) in entries.iter().enumerate() {
            self.places[entry.at] = Some(at);
        }
        let tree = Tree::new(entries, &self.places);
        for entry in entries {
            self.places[entry.at] = None;
        }
        tree
    }

    /// How many show in this one, without the muted ones.
    fn count(&mut self, tree: &Tree) -> usize {
        let mut count = 0;
        for (entry, is_shown) in tree.entries.iter().zip(&tree.shown) {
            if *is_shown && entry.matches {
                self.shown[entry.at] = true;
                count += 1;
            }
        }
        count
    }

    fn add(&mut self, tree: &Tree, under: Option<&str>) {
        let lone = |at: &usize| tree.entries[*at].could_have_parent;
        let (rest, tops): (Vec<usize>, Vec<usize>) = tree.tops.iter().partition(|at| lone(at));
        self.add_items(tree, &tops, under);
        if rest.is_empty() {
            return;
        }
        let open = !self.closed.contains(&*closing_rest(under));
        let count = rest.len();
        self.rows.push(Row::Rest { count, open });
        if open {
            self.add_items(tree, &rest, under);
        }
    }

    fn add_items(&mut self, tree: &Tree, tops: &[usize], under: Option<&str>) {
        let mut next: Vec<(usize, u8)> = tops.iter().rev().map(|at| (*at, 0)).collect();
        while let Some((at, depth)) = next.pop() {
            let entry = &tree.entries[at];
            let is_closed =
                !self.closed.is_empty() && self.closed.contains(&*closing_item(entry.id, under));
            self.rows.push(Row::Item {
                id: entry.id,
                depth,
                children: entry.children,
                open: !is_closed,
                muted: !entry.matches,
            });
            if !is_closed {
                let below = tree.children[at].iter().rev();
                next.extend(below.map(|at| (*at, depth.saturating_add(1))));
            }
        }
    }
}

/// The swimlanes of a board by any field, in order, and which of them each work item is in.
/// `None` is the one for an empty field. A work item is in one lane, so several values are one
/// together, such as "Android, iOS".
pub(crate) fn lanes_by<'a>(
    field: &str,
    items: impl Iterator<Item = &'a Facts>,
    index: &Index,
    names: &Names,
) -> (Vec<Named>, Vec<Option<usize>>) {
    let values = Values {
        index,
        names,
        sprints: SprintOrder::new(names),
    };
    let kind = names.kind_of(field);
    let (list, is_cascade) = (values.list(kind), values.is_cascade(field));
    let mut lanes: Vec<(Vec<Place>, Named)> = Vec::new();
    let mut known: HashMap<Arc<str>, usize> = HashMap::new();
    let lane_of = |item: &Facts| {
        let all = values.values(field, (kind, is_cascade), item.get(field));
        let all = all.into_iter().map(|it| values.placed(kind, &list, it));
        let mut all: Vec<(Named, Place)> = all.collect();
        all.sort_by(|(a, a_place), (b, b_place)| {
            a_place.compare(b_place).then_with(|| a.id.cmp(&b.id))
        });
        all.dedup_by(|(a, _), (b, _)| a.id == b.id);
        if all.is_empty() {
            return None;
        }
        let join = |part: fn(&Named) -> &str, by: &str| {
            let all: Vec<&str> = all.iter().map(|(it, _)| part(it)).collect();
            Arc::<str>::from(all.join(by))
        };
        // No id has a line end in it.
        let (id, name) = (join(|it| &it.id, "\n"), join(|it| &it.name, ", "));
        let at = *known.entry(id.clone()).or_insert(lanes.len());
        if at == lanes.len() {
            let places = all.into_iter().map(|(_, place)| place).collect();
            lanes.push((places, Named { id, name }));
        }
        Some(at)
    };
    let of_items: Vec<Option<usize>> = items.map(lane_of).collect();
    let mut order: Vec<usize> = (0..lanes.len()).collect();
    order.sort_by(|a, b| {
        let ((a_places, a), (b_places, b)) = (&lanes[*a], &lanes[*b]);
        let pairs = a_places.iter().zip(b_places);
        let by_place = pairs.map(|(a, b)| a.compare(b)).find(|it| it.is_ne());
        let by_place = by_place.unwrap_or(a_places.len().cmp(&b_places.len()));
        by_place.then_with(|| a.id.cmp(&b.id))
    });
    let mut place = vec![0; lanes.len()];
    for (now, was) in order.iter().enumerate() {
        place[*was] = now;
    }
    let of_items = of_items.into_iter().map(|it| it.map(|at| place[at]));
    let ordered = order.iter().map(|at| lanes[*at].1.clone());
    (ordered.collect(), of_items.collect())
}

/// What a row is sorted by. Numbers come before texts.
#[derive(Clone, PartialEq)]
enum Place {
    Number(f64),
    Key(Arc<str>, u64),
    Text(String),
}

impl Place {
    fn compare(&self, other: &Place) -> Ordering {
        let kind = |place: &Place| match place {
            Place::Number(_) => 0,
            Place::Key(..) => 1,
            Place::Text(_) => 2,
        };
        match (self, other) {
            (Place::Number(a), Place::Number(b)) => a.total_cmp(b),
            (Place::Key(a, a_number), Place::Key(b, b_number)) => (a, a_number).cmp(&(b, b_number)),
            (Place::Text(a), Place::Text(b)) => a.cmp(b),
            _ => kind(self).cmp(&kind(other)),
        }
    }
}

/// Empty comes last.
fn compare(a: Option<&Place>, b: Option<&Place>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.compare(b),
        _ => a.is_none().cmp(&b.is_none()),
    }
}

/// A rank that compares fast: most differ in their first 16 letters. None comes last.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Ranked<'a>(bool, u128, Option<&'a str>);

impl<'a> Ranked<'a> {
    fn new(rank: Option<&'a str>) -> Ranked<'a> {
        let mut start = [0; 16];
        for (to, from) in start.iter_mut().zip(rank.unwrap_or_default().bytes()) {
            *to = from;
        }
        Ranked(rank.is_none(), u128::from_be_bytes(start), rank)
    }
}

/// All that this needs of a work item. Reading each one once is several times faster than looking
/// things up at every step.
struct Read<'a> {
    item: &'a Facts,
    level: i64,
    rank: Option<&'a str>,
    parent: Option<u64>,
    is_done: bool,
    sort: Option<&'a Fact>,
    group: Option<&'a Fact>,
}

fn first(fact: Option<&Fact>) -> Option<&Named> {
    match fact? {
        Fact::Items(items) => items.first(),
        _ => None,
    }
}

fn text(fact: Option<&Fact>) -> Option<&str> {
    match fact? {
        Fact::Text(text) => Some(text),
        _ => None,
    }
}

/// The place in Jira's list and the name now, by id.
type List<'a> = HashMap<&'a str, (f64, &'a str)>;

/// Reads the fields that people sort and group by.
struct Values<'a> {
    index: &'a Index,
    names: &'a Names,
    sprints: SprintOrder,
}

impl<'a> Values<'a> {
    /// Everything in scope, in the order that someone chose.
    fn entries(
        &self,
        items: &[u64],
        matches: Option<&HashSet<u64>>,
        view: &RowsView,
        lone_last: bool,
    ) -> Vec<Entry<'a>> {
        let (all, known) = self.read(items, view);
        let order = self.order(&all, &known, view.sort.as_ref());
        let mut places = vec![0; all.len()];
        for (place, at) in order.iter().enumerate() {
            places[*at] = place;
        }
        let highest = all.iter().map(|it| it.level).max();
        let lone_last = lone_last && view.nested;
        let mut entries: Vec<Entry> = Vec::with_capacity(all.len());
        for (at, it) in order.iter().map(|at| &all[*at]).enumerate() {
            let parent = it.parent.and_then(|id| known.get(&id));
            entries.push(Entry {
                id: it.item.id,
                at,
                parent: parent.map(|at| places[*at]),
                children: 0,
                group: it.group,
                matches: matches.is_none_or(|matches| matches.contains(&it.item.id)),
                comes_along: false,
                is_hidden: view.hide_done && it.is_done,
                could_have_parent: lone_last && parent.is_none() && Some(it.level) < highest,
            });
        }
        for at in 0..entries.len() {
            if let Some(parent) = entries[at].parent {
                entries[parent].children += 1;
            }
        }
        if !view.nested {
            entries.iter_mut().for_each(|it| it.parent = None);
        }
        entries
    }

    /// Each work item once, and the place of each id.
    fn read(&self, items: &[u64], view: &RowsView) -> (Vec<Read<'a>>, HashMap<u64, usize>) {
        let fields = [
            "issuetype",
            self.rank_field(),
            "parent",
            "status",
            view.sort.as_ref().map_or("", |sort| &sort.field),
            view.group.as_deref().unwrap_or_default(),
        ];
        let fields = fields.map(|field| self.index.shared(field));
        let levels = self.names.levels();
        let done: HashSet<&str> = self.names.done_statuses().collect();
        let mut known = HashMap::with_capacity(items.len());
        let mut all = Vec::with_capacity(items.len());
        for item in items.iter().filter_map(|id| self.index.item(*id)) {
            let hash_map::Entry::Vacant(place) = known.entry(item.id) else {
                continue;
            };
            place.insert(all.len());
            let [kind, rank, parent, status, sort, group] = item.look_up(&fields);
            let level = first(kind).and_then(|kind| levels.get(&*kind.id));
            all.push(Read {
                item,
                level: level.copied().unwrap_or_default(),
                rank: text(rank),
                parent: first(parent).and_then(|it| it.id.parse().ok()),
                is_done: first(status).is_some_and(|it| done.contains(&*it.id)),
                sort,
                group,
            });
        }
        (all, known)
    }

    fn rank_field(&self) -> &'a str {
        self.names.field_of_type("gh-lexo-rank").unwrap_or_default()
    }

    /// The places in `all`, in the order to show them.
    fn order(&self, all: &[Read], known: &HashMap<u64, usize>, by: Option<&Sort>) -> Vec<usize> {
        let rank_field = self.rank_field();
        // As `ORDER BY Rank` in JQL: a sub-task comes after its parent, also when that isn't in
        // scope, and equal ones go from the highest key to the lowest.
        let by_rank = all.iter().map(|it| {
            let card = it.parent.filter(|_| it.level < 0);
            let card = card.and_then(|id| match known.get(&id) {
                Some(at) => Some(all[*at].rank),
                None => Some(text(self.index.item(id)?.get(rank_field))),
            });
            let is_below = card.is_some();
            let last = Reverse(split_key(&it.item.key));
            match card.unwrap_or(it.rank) {
                None => (Ranked::new(None), false, Ranked::new(None), last),
                card => (Ranked::new(card), is_below, Ranked::new(it.rank), last),
            }
        });
        let mut sorted: Vec<_> = by_rank.zip(0..).collect();
        sorted.sort_unstable();
        let order = sorted.into_iter().map(|(_, at)| at);
        let Some(Sort { field, down }) = by else {
            return order.collect();
        };
        // Equal ones stay in the order of their ranks.
        let kind = self.names.kind_of(field);
        let list = self.list(kind);
        let place = |it: &Read| match &**field {
            "issuekey" => {
                let (space, number) = split_key(&it.item.key);
                Some(Place::Key(space.into(), number))
            }
            _ => self.place(kind, it.sort, &list),
        };
        let mut sorted: Vec<_> = order.map(|at| (place(&all[at]), at)).collect();
        sorted.sort_by(|(a, _), (b, _)| {
            let order = compare(a.as_ref(), b.as_ref());
            if *down { order.reverse() } else { order }
        });
        sorted.into_iter().map(|(_, at)| at).collect()
    }

    /// What to sort by.
    fn place(&self, kind: Option<Kind>, fact: Option<&Fact>, list: &List) -> Option<Place> {
        let value = match fact? {
            Fact::Items(items) if kind == Some(Kind::Sprint) => self.sprints.current(items)?,
            Fact::Items(items) => items.first()?,
            fact => return place_of(fact),
        };
        // JQL sorts priorities from low to high, and work types by name.
        Some(match (kind, list.get(&*value.id)) {
            (Some(Kind::Priority), Some((place, _))) => Place::Number(-*place),
            (Some(Kind::WorkType), Some((_, name))) => Place::Text(name.to_lowercase()),
            (_, Some((place, _))) => Place::Number(*place),
            (_, None) => by_name(kind, value),
        })
    }

    /// A value with the name that it has now, and its place among the others.
    fn placed(
        &self,
        kind: Option<Kind>,
        list: &List,
        (mut value, place): (Named, Option<Place>),
    ) -> (Named, Place) {
        let listed = list.get(&*value.id);
        let place = place.or(listed.map(|(place, _)| Place::Number(*place)));
        let place = place.unwrap_or_else(|| by_name(kind, &value));
        // Work items can still have an older name.
        if let Some((_, name)) = listed {
            value.name = (*name).into();
        }
        (value, place)
    }

    /// The groups in order, each with its work items in the order they are in now.
    fn groups<'e>(
        &self,
        field: &str,
        entries: &[Entry<'e>],
    ) -> Vec<(Option<Named>, Vec<Entry<'e>>)> {
        struct Group<'e> {
            place: Option<Place>,
            value: Option<Named>,
            members: Vec<Entry<'e>>,
        }
        let kind = self.names.kind_of(field);
        let list = self.list(kind);
        let is_cascade = self.is_cascade(field);
        let mut groups: Vec<Group> = Vec::new();
        let mut known: HashMap<Option<Arc<str>>, usize> = HashMap::new();
        for entry in entries {
            let values = self
                .values(field, (kind, is_cascade), entry.group)
                .into_iter();
            let mut values: Vec<_> = values.map(Some).collect();
            if values.is_empty() {
                values.push(None);
            }
            for value in values {
                let id = value.as_ref().map(|(value, _)| value.id.clone());
                let at = *known.entry(id).or_insert(groups.len());
                if at == groups.len() {
                    let value = value.map(|it| self.placed(kind, &list, it));
                    let (value, place) = value.unzip();
                    groups.push(Group {
                        place,
                        value,
                        members: Vec::new(),
                    });
                }
                let members = &mut groups[at].members;
                // The same label can be there twice in damaged data.
                if members.last().map(|it| it.id) != Some(entry.id) {
                    members.push(*entry);
                }
            }
        }
        groups.sort_by(|a, b| {
            let id = |it: &Group| it.value.as_ref().map(|value| value.id.clone());
            compare(a.place.as_ref(), b.place.as_ref()).then_with(|| id(a).cmp(&id(b)))
        });
        let groups = groups.into_iter();
        groups.map(|group| (group.value, group.members)).collect()
    }

    /// What is in a field, with its place when that follows from the value itself.
    fn values(
        &self,
        field: &str,
        (kind, is_cascade): (Option<Kind>, bool),
        fact: Option<&Fact>,
    ) -> Vec<(Named, Option<Place>)> {
        let Some(fact) = fact else {
            return Vec::new();
        };
        let text = match fact {
            Fact::Items(items) if kind == Some(Kind::Sprint) => {
                let now = self.sprints.current(items);
                return now.map(|it| (it.clone(), None)).into_iter().collect();
            }
            Fact::Items(items) if is_cascade => {
                // The group is about the first choice, and the second one differs in it.
                // ponytail: a first choice with " - " in it is cut there. The facts need both
                // names apart to fix that.
                let first = items.iter().map(|it| {
                    let name = it.name.split(" - ").next().unwrap_or_default();
                    let (id, name) = (it.id.clone(), name.into());
                    (Named { id, name }, None)
                });
                return first.collect();
            }
            Fact::Items(items) => return items.iter().map(|it| (it.clone(), None)).collect(),
            Fact::Number(number) => number.to_string(),
            Fact::Date(day) => day.to_string(),
            Fact::Time(at) => {
                let day = at.with_timezone(&self.names.zone()).date_naive();
                day.to_string()
            }
            Fact::Text(text) => text.to_string(),
            Fact::Long(_) | Fact::Development(_) | Fact::Agents(_) => return Vec::new(),
        };
        let id: Arc<str> = text.into();
        let name = match fact {
            Fact::Number(seconds) if is_time(field) => {
                duration::write(*seconds as i64, &self.names.work_time()).into()
            }
            _ => id.clone(),
        };
        vec![(Named { id, name }, place_of(fact))]
    }

    fn is_cascade(&self, field: &str) -> bool {
        let field = self.names.known_fields().find(|(id, ..)| *id == field);
        field.is_some_and(|(_, _, json)| json["schema"]["type"] == "option-with-child")
    }

    /// Empty for what has no list.
    fn list(&self, kind: Option<Kind>) -> List<'a> {
        let mut entries = kind
            .map(|kind| self.names.entries(kind))
            .unwrap_or_default();
        if kind == Some(Kind::Sprint) {
            let order = self.names.sprints().into_iter().zip(0..);
            let order = order.map(|((it, _), at)| (it.id.to_string(), at));
            let order: HashMap<String, usize> = order.collect();
            entries.sort_by_key(|it| order.get(it.id));
        }
        if matches!(kind, Some(Kind::Goal | Kind::AtlassianProject)) {
            // Their list is in the order in which Jirst came across them.
            entries.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id));
        }
        let entries = entries.into_iter().zip(0u32..);
        entries
            .map(|(it, at)| (it.id, (at.into(), it.name)))
            .collect()
    }
}

/// The place that follows from the value itself.
fn place_of(fact: &Fact) -> Option<Place> {
    Some(match fact {
        Fact::Number(number) => Place::Number(*number),
        Fact::Date(day) => Place::Number(day.to_epoch_days().into()),
        Fact::Time(at) => Place::Number(at.timestamp_millis() as f64),
        Fact::Text(text) => Place::Text(text.to_lowercase()),
        Fact::Items(_) | Fact::Long(_) | Fact::Development(_) | Fact::Agents(_) => return None,
    })
}

fn by_name(kind: Option<Kind>, value: &Named) -> Place {
    match kind {
        Some(Kind::Parent) => {
            let (space, number) = split_key(&value.name);
            Place::Key(space.into(), number)
        }
        _ => Place::Text(value.name.to_lowercase()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;
    use crate::{
        model::{RefKind, Reference, WorkItem},
        store::{DbKey, Store, TIME_ZONE},
    };

    pub(crate) const FEATURE: u64 = 13;
    pub(crate) const EPIC: u64 = 10;
    pub(crate) const STORY: u64 = 11;
    pub(crate) const SUBTASK: u64 = 12;
    pub(crate) const RANK: &str = "customfield_1";
    pub(crate) const SPRINT: &str = "customfield_2";
    pub(crate) const START: &str = "customfield_3";
    pub(crate) const END: &str = "duedate";
    pub(crate) const SQUAD: &str = "customfield_4";
    pub(crate) const POINTS: &str = "customfield_5";

    pub(crate) struct Site {
        pub index: Index,
        pub names: Names,
        pub store: Store,
        items: Vec<WorkItem>,
        _dir: TempDir,
    }

    pub(crate) const BLOCKS: &str = "10000";
    pub(crate) const RELATES: &str = "10003";

    /// A link as Jira has it on one of its two work items. Outward means that this one "blocks".
    pub(crate) fn link(id: &str, kind: &str, outward: bool, other: u64) -> Value {
        let side = if outward {
            "outwardIssue"
        } else {
            "inwardIssue"
        };
        json!({"id": id, "type": {"id": kind}, side: {"id": other.to_string()}})
    }

    /// Ranked by its id, and to do.
    pub(crate) fn item(id: u64, kind: u64, fields: Value) -> WorkItem {
        let all = json!({
            "summary": format!("Work item {id}"),
            "status": {"id": "1", "name": "x"},
            "issuetype": {"id": kind.to_string(), "name": "x"},
            RANK: format!("0|{id:06}"),
        });
        WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated: "2026-12-24T10:00:00Z".parse().unwrap(),
            fields: and(all, fields),
        }
    }

    pub(crate) fn parent(id: u64) -> Value {
        json!({"parent": {"id": id.to_string(), "key": format!("AB-{id}")}})
    }

    pub(crate) fn and(mut a: Value, b: Value) -> Value {
        let more = b.as_object().unwrap().clone();
        a.as_object_mut().unwrap().extend(more);
        a
    }

    pub(crate) fn status(id: u64) -> Value {
        json!({"status": {"id": id.to_string(), "name": "Old name"}})
    }

    impl Site {
        pub fn new(items: Vec<WorkItem>) -> Site {
            let dir = tempfile::tempdir().unwrap();
            let key = DbKey::random().unwrap();
            let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
            store.set_setting(TIME_ZONE, "Europe/Amsterdam").unwrap();
            store.save_work_items(&items).unwrap();
            let system = "com.atlassian.jira.plugin.system.customfieldtypes";
            let field = |id: &str, custom: &str| json!({"id": id, "name": id, "clauseNames": [id], "schema": {"custom": custom}});
            let status = |id: &str, name: &str, category: &str| json!({"id": id, "name": name, "statusCategory": {"key": category}});
            let kind = |id: u64, name: &str, level: i64| {
                json!({"id": id.to_string(), "name": name, "subtask": level < 0,
                    "hierarchyLevel": level})
            };
            let sprint = |id: u64, state: &str, start: &str, end: &str| {
                let time = |day: &str| match day {
                    "" => Value::Null,
                    day => json!(format!("{day}T09:00:00.000Z")),
                };
                json!({"id": id.to_string(), "name": format!("Sprint {id}"), "state": state,
                    "originBoardId": 3, "startDate": time(start), "endDate": time(end)})
            };
            let version = |id: &str, dates: Value| {
                and(
                    json!({"id": id, "name": id, "projectId": 1, "released": false}),
                    dates,
                )
            };
            let lists = [
                (
                    RefKind::Field,
                    vec![
                        field(RANK, "com.pyxis.greenhopper.jira:gh-lexo-rank"),
                        field(SPRINT, "com.pyxis.greenhopper.jira:gh-sprint"),
                        and(
                            field(START, &format!("{system}:datepicker")),
                            json!({"untranslatedName": "Start date"}),
                        ),
                        field(SQUAD, &format!("{system}:select")),
                        field(POINTS, &format!("{system}:float")),
                        json!({"id": "cascade", "name": "cascade", "clauseNames": ["cascade"],
                            "schema": {"type": "option-with-child"}}),
                    ],
                ),
                (
                    RefKind::Status,
                    vec![
                        status("1", "To Do", "new"),
                        status("3", "Doing", "indeterminate"),
                        status("2", "Done", "done"),
                    ],
                ),
                (
                    RefKind::WorkType,
                    vec![
                        kind(STORY, "Story", 0),
                        kind(EPIC, "Epic", 1),
                        kind(SUBTASK, "Sub-task", -1),
                        kind(FEATURE, "Feature", 2),
                    ],
                ),
                (
                    RefKind::Priority,
                    vec![
                        json!({"id": "9", "name": "High"}),
                        json!({"id": "5", "name": "Low"}),
                    ],
                ),
                (
                    RefKind::LinkType,
                    vec![
                        json!({"id": BLOCKS, "name": "Blocks", "inward": "is blocked by",
                            "outward": "blocks"}),
                        json!({"id": RELATES, "name": "Relates", "inward": "relates to",
                            "outward": "relates to"}),
                    ],
                ),
                (
                    RefKind::Sprint,
                    vec![
                        sprint(5, "closed", "2026-12-01", "2026-12-15"),
                        sprint(9, "closed", "2026-12-20", "2027-01-04"),
                        sprint(6, "active", "2027-01-04", "2027-01-17"),
                        sprint(7, "future", "2027-01-17", "2027-01-31"),
                        sprint(8, "future", "", ""),
                    ],
                ),
                (
                    RefKind::Version,
                    vec![
                        version(
                            "70",
                            json!({"startDate": "2027-03-01", "releaseDate": "2027-03-20"}),
                        ),
                        version("71", json!({"releaseDate": "2027-03-10"})),
                        version("72", json!({})),
                        version("73", json!({"startDate": "2027-03-05"})),
                    ],
                ),
            ];
            for (kind, all) in lists {
                let all = all.into_iter().map(|json| Reference {
                    kind,
                    id: json["id"].as_str().unwrap().into(),
                    name: json["name"].as_str().unwrap().into(),
                    json,
                });
                let all: Vec<_> = all.collect();
                store.replace_references(kind, &all).unwrap();
            }
            Site {
                index: Index::load(&store).unwrap(),
                names: Names::load(&store, "me").unwrap(),
                store,
                items,
                _dir: dir,
            }
        }

        /// 10,000 work items: an epic with 8 stories, one of which has a sub-task, and so on. About
        /// 300 of them block the next one.
        pub fn large() -> Site {
            let items = (1..=10_000u64).map(|id| {
                let mix = id * 7919 % 10_007;
                let (kind, above) = match id % 10 {
                    0 => (EPIC, None),
                    9 => (SUBTASK, Some(id - 1)),
                    at => (STORY, Some(id - at).filter(|id| *id > 0)),
                };
                let day = 1 + mix % 28;
                let fields = json!({
                    "status": {"id": (mix % 3 + 1).to_string(), "name": "x"},
                    "labels": (0..mix % 4).map(|at| format!("label {at}")).collect::<Vec<_>>(),
                    "assignee": {"accountId": format!("p{}", mix % 12), "displayName": "Kim"},
                    SPRINT: [{"id": 5 + mix % 5, "name": "Sprint"}],
                    START: format!("2027-02-{day:02}"),
                    RANK: format!("0|{mix:06}"),
                    "issuelinks": match id % 33 {
                        0 => vec![link(&id.to_string(), BLOCKS, true, id + 1)],
                        1 if id > 1 => vec![link(&(id - 1).to_string(), BLOCKS, false, id - 1)],
                        _ => vec![],
                    },
                });
                item(id, kind, and(fields, above.map_or(json!({}), parent)))
            });
            Site::new(items.collect())
        }

        fn ids(&self) -> Vec<u64> {
            self.items.iter().map(|it| it.id).collect()
        }

        fn rows(&self, view: &RowsView) -> Rows {
            rows(&self.ids(), None, view, false, &self.index, &self.names)
        }

        fn show(&self, view: &RowsView) -> String {
            show(&self.rows(view))
        }

        fn grouped(&self, field: &str) -> String {
            self.show(&by(field))
        }
    }

    fn by(field: &str) -> RowsView {
        RowsView {
            group: Some(field.into()),
            ..RowsView::default()
        }
    }

    fn sorted(field: &str, down: bool) -> RowsView {
        let field = field.into();
        RowsView {
            sort: Some(Sort { field, down }),
            ..RowsView::default()
        }
    }

    /// Such as `1 .2 ..3 | To Do(2): 4 5+`: a dot per level, `+` for a closed row and `~` for a
    /// muted one.
    fn show(rows: &Rows) -> String {
        let mut text = String::new();
        for row in &rows.rows {
            let closed = |open: &bool| if *open { "" } else { "+" };
            text += &match row {
                Row::Group {
                    name, count, open, ..
                } => format!("| {name}({count}){}: ", closed(open)),
                Row::Rest { count, open } => format!("| rest({count}){}: ", closed(open)),
                Row::Item {
                    id,
                    depth,
                    open,
                    muted,
                    ..
                } => {
                    let muted = if *muted { "~" } else { "" };
                    let dots = ".".repeat((*depth).into());
                    format!("{dots}{id}{muted}{} ", closed(open))
                }
            };
        }
        text.trim().into()
    }

    fn family() -> Vec<WorkItem> {
        vec![
            item(1, EPIC, json!({"duedate": "2027-01-09"})),
            item(5, STORY, and(parent(1), json!({"duedate": "2027-01-03"}))),
            item(3, STORY, and(parent(1), json!({"duedate": "2027-01-04"}))),
            item(6, SUBTASK, parent(3)),
            item(4, SUBTASK, and(parent(3), json!({"duedate": "2027-01-01"}))),
            item(2, EPIC, json!({"duedate": "2027-01-02"})),
        ]
    }

    #[test]
    fn children_under_their_parent() {
        let site = Site::new(family());
        let mut view = RowsView::default();
        assert_eq!(site.show(&view), "1 .3 ..4 ..6 .5 2");
        let children = |view: &RowsView, wanted: u64| {
            let rows = site.rows(view).rows;
            rows.iter().find_map(|row| match row {
                Row::Item { id, children, .. } if *id == wanted => Some(*children),
                _ => None,
            })
        };
        assert_eq!(children(&view, 1), Some(2));
        assert_eq!(children(&view, 3), Some(2));
        assert_eq!(children(&view, 6), Some(0));
        let some = [1, 5, 6];
        let found = rows(&some, None, &view, false, &site.index, &site.names);
        assert!(matches!(found.rows[0], Row::Item { children: 1, .. }));

        let close = |id: u64| {
            let all = site.rows(&RowsView::default()).rows;
            let row = all
                .iter()
                .find(|row| matches!(row, Row::Item { id: it, .. } if *it == id));
            closing(row.unwrap(), None)
        };
        view.closed = vec![close(3)];
        assert_eq!(site.show(&view), "1 .3+ .5 2");
        view.closed = vec![close(1)];
        assert_eq!(site.show(&view), "1+ 2");
        assert_eq!(site.rows(&view).total, 6);
        assert_eq!(children(&view, 1), Some(2));
    }

    #[test]
    fn parent_that_isnt_there() {
        let site = Site::new(vec![
            item(1, STORY, parent(99)),
            item(2, EPIC, json!({})),
            item(3, STORY, parent(2)),
            item(4, STORY, json!({})),
            item(5, SUBTASK, parent(4)),
            item(6, EPIC, json!({})),
        ]);
        let mut view = RowsView::default();
        assert_eq!(site.show(&view), "1 2 .3 4 .5 6");
        let last = |view: &RowsView| {
            let ids = site.ids();
            show(&rows(&ids, None, view, true, &site.index, &site.names))
        };
        assert_eq!(last(&view), "2 .3 6 | rest(2): 1 4 .5");
        let rest = Row::Rest {
            count: 2,
            open: true,
        };
        view.closed = vec![closing(&rest, None)];
        assert_eq!(last(&view), "2 .3 6 | rest(2)+:");
        view = by("status");
        assert_eq!(last(&view), "| To Do(6): 2 .3 6 | rest(2): 1 4 .5");
        // Its parent is in another group, so it does have one.
        let site = Site::new(vec![item(1, EPIC, status(3)), item(2, STORY, parent(1))]);
        let ids = site.ids();
        let found = rows(&ids, None, &view, true, &site.index, &site.names);
        assert_eq!(show(&found), "| To Do(1): 2 | Doing(1): 1");
    }

    #[test]
    fn parent_loop() {
        let site = Site::new(vec![
            item(1, STORY, parent(3)),
            item(2, STORY, parent(1)),
            item(3, STORY, parent(2)),
            item(4, STORY, parent(4)),
            // It hangs below the circle, and comes before it.
            item(0, SUBTASK, parent(2)),
        ]);
        assert_eq!(site.show(&RowsView::default()), "1 .2 ..0 ..3 4");
        assert_eq!(site.rows(&RowsView::default()).total, 5);
        let only = HashSet::from([3]);
        let view = RowsView::default();
        let found = rows(
            &site.ids(),
            Some(&only),
            &view,
            false,
            &site.index,
            &site.names,
        );
        assert_eq!(show(&found), "1~ .2~ ..3");
    }

    #[test]
    fn sorts_and_keeps_families() {
        let mut items = family();
        items.push(item(7, EPIC, json!({})));
        items.push(item(8, EPIC, json!({})));
        items.push(item(9, EPIC, json!({"duedate": "2027-01-09"})));
        let site = Site::new(items);
        let up = site.show(&sorted("duedate", false));
        assert_eq!(up, "2 1 .5 .3 ..4 ..6 9 7 8");
        // As in JQL, empty comes first going down. Equal ones stay in the order of their ranks.
        let down = site.show(&sorted("duedate", true));
        assert_eq!(down, "7 8 1 .3 ..6 ..4 .5 9 2");
    }

    #[test]
    fn sorts_by_any_field() {
        let site = Site::new(vec![
            item(
                1,
                STORY,
                json!({POINTS: 10, "priority": {"id": "9", "name": "High"}}),
            ),
            item(
                2,
                EPIC,
                json!({POINTS: 2.5, "priority": {"id": "5", "name": "Low"},
                "assignee": {"accountId": "b", "displayName": "sam"}}),
            ),
            item(
                10,
                STORY,
                json!({"assignee": {"accountId": "a", "displayName": "Kim"}}),
            ),
        ]);
        let sort = |field: &str| site.show(&sorted(field, false));
        assert_eq!(sort(POINTS), "2 1 10");
        assert_eq!(sort("priority"), "2 1 10");
        assert_eq!(sort("assignee"), "10 2 1");
        assert_eq!(sort("issuetype"), "2 1 10");
        assert_eq!(site.show(&sorted("issuekey", true)), "10 2 1");
        assert_eq!(sort("nothing"), "1 2 10");
    }

    #[test]
    fn by_rank() {
        let ranked = |id, rank: &str| item(id, STORY, json!({RANK: rank}));
        let below =
            |id, above, rank: &str| item(id, SUBTASK, and(parent(above), json!({RANK: rank})));
        let site = Site::new(vec![
            ranked(1, "0|c"),
            ranked(2, "0|a"),
            ranked(3, "0|b"),
            ranked(4, "0|a"),
            // The same in the first 16 letters.
            ranked(5, "0|the same first letters b"),
            ranked(6, "0|the same first letters a"),
            // Below one that is here, one that isn't in scope and one that isn't copied.
            below(7, 3, "0|z"),
            below(8, 9, "0|z"),
            ranked(9, "0|ab"),
            below(10, 99, "0|aa"),
            item(11, STORY, json!({RANK: null})),
            below(12, 11, "0|a"),
        ]);
        let query = crate::jql::parse(&format!("ORDER BY {RANK}")).unwrap();
        let bound = query.bind(&site.names, &site.index, chrono::Utc::now());
        let mut found: Vec<&Facts> = site.index.iter().filter(|it| it.id != 9).collect();
        bound.unwrap().sort(&mut found, &site.index);
        let found: Vec<String> = found.iter().map(|it| it.id.to_string()).collect();
        let ids: Vec<u64> = site.ids().into_iter().filter(|id| *id != 9).collect();
        let view = RowsView {
            nested: false,
            ..RowsView::default()
        };
        let ours = rows(&ids, None, &view, false, &site.index, &site.names);
        assert_eq!(show(&ours), found.join(" "));
    }

    #[test]
    fn groups() {
        let person = |id: &str, name: &str| json!({"accountId": id, "displayName": name});
        let named = |id: &str, name: &str| json!({"id": id, "name": name});
        let site = Site::new(vec![
            item(
                1,
                STORY,
                and(
                    status(2),
                    json!({
                "labels": ["b", "a"], "assignee": person("1", "sam"), POINTS: 10,
                SPRINT: [named("5", "Old"), named("7", "Old")],
                "fixVersions": [named("71", "x"), named("70", "x")],
                "team": named("t1", "Z"), "people": [person("1", "sam"), person("2", "Kim")],
                "timeoriginalestimate": 5400,
                "cascade": {"id": "1", "value": "Green", "child": {"id": "2", "value": "Dark"}},
                SQUAD: {"id": "1", "value": "Red"}}),
                ),
            ),
            item(
                2,
                EPIC,
                and(
                    status(3),
                    json!({
                "labels": ["a", "a"], "assignee": person("2", "Kim"), POINTS: 2,
                "priority": named("5", "x"), SPRINT: [named("6", "Old")], "team": named("t2", "A"),
                "cascade": {"id": "1", "value": "Green", "child": {"id": "3", "value": "Light"}},
                SQUAD: {"id": "2", "value": "Blue"}}),
                ),
            ),
            item(
                3,
                SUBTASK,
                json!({
                "priority": named("9", "x"), SPRINT: [named("5", "Old"), named("9", "Old")]}),
            ),
        ]);
        // The names are the ones that Jira uses now.
        let expected = "| To Do(1): 3 | Doing(1): 2 | Done(1): 1";
        assert_eq!(site.grouped("status"), expected);
        assert_eq!(
            site.grouped("assignee"),
            "| Kim(1): 2 | sam(1): 1 | None(1): 3"
        );
        assert_eq!(
            site.grouped("priority"),
            "| High(1): 3 | Low(1): 2 | None(1): 1"
        );
        let expected = "| Sprint 9(1): 3 | Sprint 6(1): 2 | Sprint 7(1): 1";
        assert_eq!(site.grouped(SPRINT), expected);
        let expected = "| Story(1): 1 | Epic(1): 2 | Sub-task(1): 3";
        assert_eq!(site.grouped("issuetype"), expected);
        assert_eq!(site.grouped("labels"), "| a(2): 1 2 | b(1): 1 | None(1): 3");
        assert_eq!(site.rows(&by("labels")).total, 3);
        assert_eq!(site.grouped(SQUAD), "| Blue(1): 2 | Red(1): 1 | None(1): 3");
        let expected = "| 70(1): 1 | 71(1): 1 | None(2): 2 3";
        assert_eq!(site.grouped("fixVersions"), expected);
        assert_eq!(site.grouped(POINTS), "| 2(1): 2 | 10(1): 1 | None(1): 3");
        // Fields that nobody can filter on.
        assert_eq!(site.grouped("team"), "| A(1): 2 | Z(1): 1 | None(1): 3");
        assert_eq!(
            site.grouped("people"),
            "| Kim(1): 1 | sam(1): 1 | None(2): 2 3"
        );
        let expected = "| Green(2): 1 2 | None(1): 3";
        assert_eq!(site.grouped("cascade"), expected);
        let expected = "| 1h 30m(1): 1 | None(2): 2 3";
        assert_eq!(site.grouped("timeoriginalestimate"), expected);

        // One that is closed says nothing about the same work items in another group.
        let mut view = by("labels");
        let first = site.rows(&view).rows.swap_remove(0);
        view.closed = vec![closing(&first, None)];
        assert_eq!(site.show(&view), "| a(2)+: | b(1): 1 | None(1): 3");
        assert_eq!(site.rows(&view).total, 3);
        let Row::Group { value, .. } = first else {
            panic!("no group");
        };
        assert_eq!(value.unwrap().id, "a".into());
    }

    /// Sync adds each sprint when a work item brings it, so the list has them in any order.
    #[test]
    fn sprints_in_order() {
        let sprint = |id: u64, state: &str, start: &str| {
            json!({SPRINT: [{"id": id, "name": format!("Sprint {id}"), "state": state,
                "boardId": 3, "startDate": start, "endDate": start}]})
        };
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        let field = Reference {
            kind: RefKind::Field,
            id: SPRINT.into(),
            name: "Sprint".into(),
            json: json!({"id": SPRINT, "clauseNames": ["Sprint"],
                "schema": {"custom": "com.pyxis.greenhopper.jira:gh-sprint"}}),
        };
        store.replace_references(RefKind::Field, &[field]).unwrap();
        let items = [
            item(1, STORY, sprint(14, "future", "2027-02-01T09:00:00.000Z")),
            item(2, STORY, sprint(12, "active", "2027-01-04T09:00:00.000Z")),
            item(3, STORY, sprint(11, "closed", "2026-12-20T09:00:00.000Z")),
            item(4, STORY, sprint(13, "future", "2027-01-18T09:00:00.000Z")),
        ];
        store.save_work_items(&items).unwrap();
        let index = Index::load(&store).unwrap();
        let names = Names::load(&store, "me").unwrap();
        let show_by = |view| show(&rows(&[1, 2, 3, 4], None, &view, false, &index, &names));
        let expected = "| Sprint 11(1): 3 | Sprint 12(1): 2 | Sprint 13(1): 4 | Sprint 14(1): 1";
        assert_eq!(show_by(by(SPRINT)), expected);
        assert_eq!(show_by(sorted(SPRINT, false)), "3 2 4 1");
    }

    #[test]
    fn group_and_parent() {
        let site = Site::new(vec![
            item(1, EPIC, json!({"labels": ["a", "b"]})),
            item(2, STORY, and(parent(1), json!({"labels": ["a", "c"]}))),
            item(3, SUBTASK, and(parent(2), json!({"labels": ["c"]}))),
        ]);
        assert_eq!(
            site.grouped("labels"),
            "| a(2): 1 .2 | b(1): 1 | c(2): 2 .3"
        );
        // Closed in one group is still open in the other.
        let mut view = by("labels");
        let rows = site.rows(&view).rows;
        let Row::Group { id, .. } = &rows[0] else {
            panic!("no group");
        };
        view.closed = vec![closing(&rows[2], Some(id))];
        assert_eq!(site.show(&view), "| a(2): 1 .2+ | b(1): 1 | c(2): 2 .3");
    }

    #[test]
    fn hide_done() {
        let site = Site::new(vec![
            item(1, EPIC, status(2)),
            item(2, STORY, and(parent(1), status(2))),
            item(3, STORY, parent(1)),
            item(4, EPIC, status(2)),
            item(5, STORY, and(parent(4), status(2))),
        ]);
        let view = RowsView {
            hide_done: true,
            ..RowsView::default()
        };
        let found = site.rows(&view);
        assert_eq!(show(&found), "1 .3");
        assert_eq!((found.total, found.done_hidden), (2, 3));
        // Nothing is below anything in a flat list, so nothing has to come along.
        let flat = RowsView {
            nested: false,
            ..view
        };
        assert_eq!(site.show(&flat), "3");
    }

    #[test]
    fn filtered() {
        let site = Site::new(family());
        let only = HashSet::from([4, 2]);
        let show_only = |view: &RowsView| {
            let found = rows(
                &site.ids(),
                Some(&only),
                view,
                false,
                &site.index,
                &site.names,
            );
            (show(&found), found.total)
        };
        let mut view = RowsView::default();
        assert_eq!(show_only(&view), ("1~ .3~ ..4 2".into(), 2));
        view.nested = false;
        assert_eq!(show_only(&view), ("2 4".into(), 2));
        assert_eq!(
            show_only(&by("status")),
            ("| To Do(2): 1~ .3~ ..4 2".into(), 2)
        );
    }

    #[test]
    fn flat() {
        let site = Site::new(family());
        let view = RowsView {
            nested: false,
            ..RowsView::default()
        };
        // A sub-task stays next to its parent, as in JQL.
        assert_eq!(site.show(&view), "1 2 3 4 6 5");
        // Something that is there twice, or not at all.
        let ids = [2, 2, 77, 1];
        let found = rows(&ids, None, &view, false, &site.index, &site.names);
        assert_eq!((show(&found), found.total), ("1 2".into(), 2));
    }

    #[test]
    fn a_view_of_another_version() {
        let view: RowsView = serde_json::from_str("{}").unwrap();
        assert!(view == RowsView::default() && view.nested);
    }

    /// Other builds can run at the same time.
    pub(crate) fn best_of_ten(act: impl Fn()) -> std::time::Duration {
        let time = |_| {
            let started = std::time::Instant::now();
            act();
            started.elapsed()
        };
        (0..10).map(time).min().unwrap()
    }

    #[test]
    #[ignore = "run in release"]
    fn ten_thousand_rows_in_time() {
        let site = Site::large();
        let ids = site.ids();
        let mut slowest = std::time::Duration::ZERO;
        for field in ["labels", SPRINT, "assignee"] {
            let mut view = by(field);
            view.sort = sorted(START, false).sort;
            let took = best_of_ten(|| {
                let found = rows(&ids, None, &view, false, &site.index, &site.names);
                assert_eq!(found.total, 10_000);
            });
            println!("{field}: {took:?}");
            slowest = slowest.max(took);
        }
        assert!(slowest.as_millis() < 20, "{slowest:?}");
    }
}
