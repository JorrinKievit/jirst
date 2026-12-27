//! Puts two changes of the same text together. It works on the JSON, so what Jirst doesn't know
//! stays as it was.

mod browser;
pub(crate) mod marks;
pub(crate) mod tree;

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use serde_json::{Value, json};

pub(super) use self::browser::{is_still, old_blocks, take_along};
use self::{
    marks::{comments, deadline, has_once, with_comments, words_of},
    tree::{
        Node, Shape, at_place, copy_field, hashes, in_order, invert, leaves, norm, pair,
        pair_by_place,
    },
};
use super::Text;
use crate::adf::{content, kind};

/// Two changes of one text in one. `doc` never misses a text: where they don't go together it has
/// mine with theirs behind it, until someone chooses.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Merge {
    pub title: String,
    pub doc: Value,
    /// The places where both changed the same, or one changed what the other removed.
    pub both: Vec<Both>,
    /// The comments that came in with theirs.
    new: Vec<String>,
}

/// One question. A side without the block removed it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Both {
    pub place: Place,
    pub base: Option<Value>,
    pub mine: Option<Value>,
    pub theirs: Option<Value>,
    pub choice: Option<Choice>,
    /// What this person wrote in the place of both, for [`Choice::Own`]. Blocks, or for a title one
    /// string.
    pub own: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The texts are strings.
    Title,
    /// Where the block is in `doc`: its number in the text, then in that block, and so on.
    Block(Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Mine,
    Theirs,
    /// Mine with theirs behind it. For a title it's mine.
    Each,
    /// See [`Merge::write`].
    Own,
}

impl Both {
    /// What `doc` has at this place.
    fn shown(&self) -> impl Iterator<Item = &Value> {
        let is_own = self.choice == Some(Choice::Own);
        let has_mine = !is_own && self.choice != Some(Choice::Theirs);
        let has_theirs = !is_own && self.choice != Some(Choice::Mine);
        let mine = self.mine.iter().filter(move |_| has_mine);
        let theirs = self.theirs.iter().filter(move |_| has_theirs);
        let own = self.own.iter().filter(move |_| is_own);
        mine.chain(theirs).chain(own)
    }

    /// The same as a list.
    pub fn shown_now(&self) -> Vec<Value> {
        self.shown().cloned().collect()
    }

    /// The same question, seen from what holds the block `at`.
    fn below(mut self, at: usize) -> Both {
        if let Place::Block(place) = &mut self.place {
            place.insert(0, at);
        }
        self
    }

    /// Whether it asks the same as `other`, whatever the answers are and which comments came.
    pub(crate) fn asks_like(&self, other: &Both) -> bool {
        let sides = |it: &Both| [&it.base, &it.mine, &it.theirs].map(|it| it.as_ref().map(norm));
        sides(self) == sides(other)
    }
}

impl Merge {
    /// Answers a question. Another answer later replaces it.
    pub fn choose(&mut self, n: usize, choice: Choice) {
        let Some(both) = self.both.get_mut(n) else {
            return;
        };
        let old = both.shown().count();
        both.choice = Some(choice);
        let new: Vec<_> = both.shown().cloned().collect();
        let Place::Block(place) = both.place.clone() else {
            let title = match choice {
                Choice::Theirs => both.theirs.as_ref(),
                Choice::Own => both.own.first(),
                Choice::Mine | Choice::Each => both.mine.as_ref(),
            };
            if let Some(title) = title.and_then(Value::as_str) {
                self.title = title.into();
            }
            return;
        };
        let Some((last, holder)) = place.split_last() else {
            return;
        };
        let node = holder
            .iter()
            .try_fold(&mut self.doc, |node, at| node["content"].get_mut(at));
        let Some(Value::Array(blocks)) = node.map(|it| &mut it["content"]) else {
            return;
        };
        let count = new.len();
        blocks.splice(*last..last + old, new);
        // What stands behind it in the same block has another number now, and so has what is in it.
        for (other, both) in self.both.iter_mut().enumerate() {
            if let Place::Block(it) = &mut both.place
                && other != n
                && it.len() > holder.len()
                && it.starts_with(holder)
                && (it[holder.len()], other) > (*last, n)
            {
                it[holder.len()] = it[holder.len()] + count - old;
            }
        }
    }

    /// Answers a question with a text of its own, which can be empty: then nothing stays there.
    pub fn write(&mut self, n: usize, own: Vec<Value>) {
        if let Some(both) = self.both.get(n) {
            // What it has now has to go out first.
            if both.choice == Some(Choice::Own) {
                self.choose(n, Choice::Mine);
            }
            self.both[n].own = own;
            self.choose(n, Choice::Own);
        }
    }

    /// Gives the answers of `other`, which asks the same.
    pub(super) fn answer_as(&mut self, other: &Merge) {
        for (n, both) in other.both.iter().enumerate() {
            match both.choice {
                Some(Choice::Own) => self.write(n, both.own.clone()),
                Some(choice) => self.choose(n, choice),
                None => {}
            }
        }
    }

    pub fn is_answered(&self) -> bool {
        self.both.iter().all(|it| it.choice.is_some())
    }

    /// The new comments that lost their place, because their words aren't in the text any more.
    pub fn lost(&self) -> Vec<String> {
        let here = comments(&self.doc);
        let new = self.new.iter().filter(|id| !here.contains(&&***id));
        new.cloned().collect()
    }

    pub fn text(&self) -> Text {
        Text {
            title: self.title.clone(),
            doc: self.doc.clone(),
            version: None,
        }
    }
}

/// Puts what I and someone else made of `base` together, block by block. Which comments there are
/// follows theirs, because only Confluence makes and removes them.
pub fn merge(base: &Text, mine: &Text, theirs: &Text) -> Merge {
    let mut both = Vec::new();
    let title = if mine.title == base.title || mine.title == theirs.title {
        &theirs.title
    } else {
        if theirs.title != base.title {
            let text = |it: &Text| Some(json!(it.title));
            both.push(Both {
                place: Place::Title,
                base: text(base),
                mine: text(mine),
                theirs: text(theirs),
                choice: None,
                own: Vec::new(),
            });
        }
        &mine.title
    };

    let norms = [base, mine, theirs].map(|it| norm(&it.doc));
    let ids = |it: &Text| comments(&it.doc).into_iter().map(String::from).collect();
    let work = Work {
        mine: ids(mine),
        theirs: ids(theirs),
        until: deadline(),
    };
    let [base_doc, mine_doc, theirs_doc] =
        [(base, 0), (mine, 1), (theirs, 2)].map(|(it, n)| Node {
            raw: &it.doc,
            norm: &norms[n],
        });
    let known: HashSet<String> = ids(base);
    let new = comments(&theirs.doc).into_iter();
    let new: Vec<_> = new
        .filter(|id| !known.contains(*id))
        .map(String::from)
        .collect();

    let mut doc = if mine_doc == base_doc || mine_doc == theirs_doc {
        theirs.doc.clone()
    } else if theirs_doc == base_doc && work.has_same_comments(mine_doc, theirs_doc) {
        mine.doc.clone()
    } else {
        let blocks = [base_doc, mine_doc, theirs_doc].map(|it| it.children().unwrap_or_default());
        let list = work.list(&blocks, false);
        let mut doc = theirs.doc.clone();
        if !doc.is_object() {
            doc = json!({"type": "doc", "version": 1});
        }
        doc["content"] = list.nodes.into();
        both.extend(list.both);
        doc
    };
    let gone: Vec<_> = {
        let here = comments(&doc);
        new.iter()
            .filter(|id| !here.contains(&&***id))
            .cloned()
            .collect()
    };
    if !gone.is_empty() {
        place_in_new_blocks(&mut doc, base_doc, theirs_doc, &gone, work.until);
    }
    Merge {
        title: title.clone(),
        doc,
        both,
        new,
    }
}

/// Someone can split a paragraph while another person comments on what goes into the new half. So
/// a comment without a place goes on its words when these are in exactly one block that is new.
fn place_in_new_blocks(doc: &mut Value, base: Node, theirs: Node, ids: &[String], until: Instant) {
    let old: HashSet<&Value> = leaves(base).into_iter().map(|(_, it)| it.norm).collect();
    let theirs = leaves(theirs);
    for id in ids {
        let mut on = theirs
            .iter()
            .filter(|(_, it)| comments(it.raw).contains(&&**id));
        let (Some((_, from)), None) = (on.next(), on.next()) else {
            continue;
        };
        // Words that are in that line twice could be about something else.
        let words = words_of(from.raw, id).filter(|words| has_once(from.raw, words));
        let Some(words) = words else {
            continue;
        };
        let (place, with) = {
            let norm = norm(doc);
            let mut fitting = leaves(Node {
                raw: doc,
                norm: &norm,
            });
            fitting.retain(|(_, line)| !old.contains(line.norm) && has_once(line.raw, &words));
            let [(place, line)] = &fitting[..] else {
                continue;
            };
            let from = Some(from.raw);
            let with = with_comments(line.raw, &|_| true, from, &|it| it == id, until);
            (place.clone(), with)
        };
        if let Some(node) = at_place(doc, &place) {
            *node = with;
        }
    }
}

/// What became of some blocks that belong together.
#[derive(Default)]
struct List {
    nodes: Vec<Value>,
    /// The places are from here.
    both: Vec<Both>,
    /// Where a question is itself one of `nodes`: the first one, and its number in `both`.
    asked: Vec<(usize, usize)>,
}

enum Outcome {
    One(Value, Vec<Both>),
    Asks(Box<Both>),
}

/// A block in the result, by its number in one of the lists.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Entry {
    Base(usize),
    Mine(usize),
    Theirs(usize),
}

struct Work {
    /// The comments of the whole texts.
    mine: HashSet<String>,
    theirs: HashSet<String>,
    until: Instant,
}

impl Work {
    /// Whether no comment has to come or go.
    fn has_same_comments(&self, mine: Node, theirs: Node) -> bool {
        let stays = comments(mine.raw)
            .into_iter()
            .all(|id| self.theirs.contains(id));
        stays
            && comments(theirs.raw)
                .into_iter()
                .all(|id| self.mine.contains(id))
    }

    /// A block as I have it, with the comments as they are now.
    fn mine(&self, mine: Node, theirs: Option<Node>) -> Value {
        let stays = |id: &str| self.theirs.contains(id);
        // One that is on other words of mine moved with them.
        let comes = |id: &str| !self.mine.contains(id);
        with_comments(
            mine.raw,
            &stays,
            theirs.map(|it| it.raw),
            &comes,
            self.until,
        )
    }

    fn asks(&self, base: Node, mine: Option<Node>, theirs: Option<Node>) -> Outcome {
        Outcome::Asks(Box::new(Both {
            place: Place::Block(vec![0]),
            base: Some(base.raw.clone()),
            mine: mine.map(|it| self.mine(it, theirs)),
            theirs: theirs.map(|it| it.raw.clone()),
            choice: None,
            own: Vec::new(),
        }))
    }

    /// A block that all three have.
    fn node(&self, base: Node, mine: Node, theirs: Node) -> Outcome {
        if mine == base || mine == theirs {
            return Outcome::One(theirs.raw.clone(), Vec::new());
        }
        if theirs == base && self.has_same_comments(mine, theirs) {
            return Outcome::One(mine.raw.clone(), Vec::new());
        }
        match self.inside(base, mine, theirs) {
            Some((node, both)) => Outcome::One(node, both),
            None if theirs == base => Outcome::One(self.mine(mine, Some(theirs)), Vec::new()),
            None => self.asks(base, Some(mine), Some(theirs)),
        }
    }

    /// Merges what is in a block that both changed. `None` when that isn't clear, or gives
    /// something that Confluence doesn't take. Then the block is one piece.
    fn inside(&self, base: Node, mine: Node, theirs: Node) -> Option<(Value, Vec<Both>)> {
        if !base.is_like(mine) || !base.is_like(theirs) {
            return None;
        }
        let mut out = theirs.raw.clone();
        let (old, new, other) = (base.fields(), mine.fields(), theirs.fields());
        let names: HashSet<_> = old.keys().chain(new.keys()).chain(other.keys()).collect();
        for name in names {
            let [old, new, other] = [&old, &new, &other].map(|it| it.get(name));
            if new != old && new != other {
                if other != old {
                    return None;
                }
                copy_field(&mut out, *name, mine.raw);
            }
        }
        match (base.shape(), mine.shape(), theirs.shape()) {
            (Shape::Line, Shape::Line, Shape::Line) => {
                let [old, new, other] = [base, mine, theirs].map(|it| it.norm.get("content"));
                if new != old && new != other {
                    if other != old {
                        return None;
                    }
                    copy_field(&mut out, (false, "content"), mine.raw);
                    out = self.mine(
                        Node {
                            raw: &out,
                            norm: &out,
                        },
                        Some(theirs),
                    );
                }
                Some((out, Vec::new()))
            }
            (Shape::Holder(old), Shape::Holder(new), Shape::Holder(other)) => {
                if base.kind() == "tableRow" {
                    let (cells, both) = self.cells(&old, &new, &other)?;
                    out["content"] = cells.into();
                    return Some((out, both));
                }
                // Each row alone can't tell which of its equal cells went.
                if base.kind() == "table"
                    && (moves_columns(&old, &new) || moves_columns(&old, &other))
                {
                    return None;
                }
                let blocks = [old, new, other];
                // A question can't stand between the cells of a row or the columns of a layout.
                const FIXED: [&str; 3] = ["layoutSection", "multiBodiedExtension", "mediaSingle"];
                let kind = base.kind();
                let is_fixed = FIXED.contains(&kind);
                let list = self.list(&blocks, is_fixed || kind == "table");
                if is_fixed && !list.asked.is_empty() || !fits(kind, &list, &blocks) {
                    return None;
                }
                out["content"] = list.nodes.into();
                Some((out, list.both))
            }
            _ => None,
        }
    }

    /// Merges the cells of a row by their place. `None` when they don't belong together like that,
    /// or a cell itself is a question.
    fn cells(&self, old: &[Node], new: &[Node], other: &[Node]) -> Option<(Vec<Value>, Vec<Both>)> {
        if old.len() != new.len() || old.len() != other.len() {
            return None;
        }
        let (mut cells, mut all) = (Vec::new(), Vec::new());
        for (at, old) in old.iter().enumerate() {
            let Outcome::One(cell, both) = self.node(*old, new[at], other[at]) else {
                return None;
            };
            cells.push(cell);
            all.extend(both.into_iter().map(|both| both.below(at)));
        }
        Some((cells, all))
    }

    /// Merges blocks that stand next to each other: of the base, mine and theirs.
    fn list(&self, blocks: &[Vec<Node>; 3], by_place: bool) -> List {
        let [base, mine, theirs] = blocks;
        let (mut to_mine, mut to_theirs) =
            (pair(base, mine, by_place), pair(base, theirs, by_place));
        part_added(&mut to_theirs, blocks, theirs, (mine, &to_mine));
        part_added(&mut to_mine, blocks, mine, (theirs, &to_theirs));
        // What one changed and the other wrote anew is a question with both texts.
        let changed = |to: &[Option<usize>], nodes: &[Node]| -> HashSet<usize> {
            let all = to.iter().enumerate();
            let all = all.filter(|(at, to)| to.is_some_and(|it| nodes[it] != base[*at]));
            all.map(|(at, _)| at).collect()
        };
        let new = |to: &[Option<usize>], nodes: &[Node]| -> HashSet<u64> {
            let all = hashes(nodes).into_iter().zip(invert(to, nodes.len()));
            all.filter(|it| it.1.is_none()).map(|it| it.0).collect()
        };
        let by = [changed(&to_mine, mine), changed(&to_theirs, theirs)];
        let added = [new(&to_mine, mine), new(&to_theirs, theirs)];
        let mut guessed = HashSet::new();
        for (to, nodes, other) in [(&mut to_theirs, theirs, 0), (&mut to_mine, mine, 1)] {
            let hashes = hashes(nodes);
            let is_new = |it: usize| !added[other].contains(&hashes[it]);
            let asks = |at: usize| by[other].contains(&at);
            guessed.extend(pair_by_place(base, nodes, to, asks, is_new));
        }
        let (from_mine, from_theirs) = (
            invert(&to_mine, mine.len()),
            invert(&to_theirs, theirs.len()),
        );

        let mut outcomes: Vec<Option<Outcome>> = Vec::new();
        for (at, base) in base.iter().enumerate() {
            let (mine, theirs) = (
                to_mine[at].map(|it| mine[it]),
                to_theirs[at].map(|it| theirs[it]),
            );
            outcomes.push(match (mine, theirs) {
                // What is in them has nothing to do with each other.
                (mine, theirs) if guessed.contains(&at) => Some(self.asks(*base, mine, theirs)),
                (Some(mine), Some(theirs)) => Some(self.node(*base, mine, theirs)),
                (None, None) => None,
                (Some(it), None) | (None, Some(it)) if it == *base => None,
                (mine, theirs) => Some(self.asks(*base, mine, theirs)),
            });
        }

        // The order is theirs, without what I moved.
        let is_clear = in_order(&to_mine);
        let moved = |at: usize| to_mine[at].is_some() && !is_clear[at];
        let mut order = Vec::new();
        for (at, from) in from_theirs.iter().enumerate() {
            match from {
                Some(from) if outcomes[*from].is_none() || moved(*from) => {}
                Some(from) => order.push(Entry::Base(*from)),
                None => order.push(Entry::Theirs(at)),
            }
        }
        // Then mine, each behind what is before it in my text. So mine comes first.
        let same = added_twice(blocks, [&from_mine, &from_theirs], [&to_mine, &to_theirs]);
        let mut behind: HashMap<Option<Entry>, Vec<Entry>> = HashMap::new();
        let mut last = None;
        for (at, from) in from_mine.iter().enumerate() {
            let entry = match (from, same.get(&at)) {
                (Some(from), _) if outcomes[*from].is_none() => continue,
                (Some(from), _) => Entry::Base(*from),
                (None, Some(theirs)) => Entry::Theirs(*theirs),
                (None, None) => Entry::Mine(at),
            };
            // What they changed and I removed stood before it.
            if let Entry::Base(from) = entry
                && !moved(from)
            {
                let mut before = (0..from).rev().take_while(|it| to_mine[*it].is_none());
                let before = before.find(|it| outcomes[*it].is_some());
                last = before.map(Entry::Base).or(last);
            }
            let is_there = match entry {
                Entry::Base(from) => to_theirs[from].is_some() && !moved(from),
                Entry::Mine(_) => false,
                Entry::Theirs(_) => true,
            };
            if !is_there {
                behind.entry(last).or_default().push(entry);
            }
            last = Some(entry);
        }

        let mut out = List::default();
        let mut next: Vec<_> = order.into_iter().rev().collect();
        next.extend(behind.remove(&None).into_iter().flatten().rev());
        while let Some(entry) = next.pop() {
            next.extend(behind.remove(&Some(entry)).into_iter().flatten().rev());
            let at = out.nodes.len();
            match entry {
                Entry::Mine(it) => out.nodes.push(self.mine(mine[it], None)),
                Entry::Theirs(it) => out.nodes.push(theirs[it].raw.clone()),
                Entry::Base(it) => match outcomes[it].take() {
                    Some(Outcome::One(node, both)) => {
                        out.nodes.push(node);
                        out.both.extend(both.into_iter().map(|both| both.below(at)));
                    }
                    Some(Outcome::Asks(mut both)) => {
                        both.place = Place::Block(vec![at]);
                        out.asked.push((at, out.both.len()));
                        out.nodes.extend(both.shown().cloned());
                        out.both.push(*both);
                    }
                    None => {}
                },
            }
        }
        out
    }
}

/// A block can stand in the place of one that is gone without being it. That shows when the other
/// person has exactly the same one as a new block: then both added it, and it isn't there twice.
fn part_added(
    to: &mut [Option<usize>],
    [base, ..]: &[Vec<Node>; 3],
    nodes: &[Node],
    (other, to_other): (&[Node], &[Option<usize>]),
) {
    let from_other = invert(to_other, other.len());
    let new = other
        .iter()
        .zip(&from_other)
        .filter(|(_, from)| from.is_none());
    let new: Vec<_> = new.map(|(node, _)| *node).collect();
    if new.is_empty() {
        return;
    }
    let new: HashSet<_> = hashes(&new).into_iter().collect();
    let hashes = hashes(nodes);
    for (base, to) in base.iter().zip(to) {
        if to.is_some_and(|at| nodes[at] != *base && new.contains(&hashes[at])) {
            *to = None;
        }
    }
}

/// What we both added at the same place, from mine to theirs.
fn added_twice(
    [_, mine, theirs]: &[Vec<Node>; 3],
    [from_mine, from_theirs]: [&[Option<usize>]; 2],
    [to_mine, to_theirs]: [&[Option<usize>]; 2],
) -> HashMap<usize, usize> {
    // Behind which block that all three have.
    let added = |nodes: &[Node], from: &[Option<usize>]| {
        let mut last = None;
        let mut all = Vec::new();
        for (at, (from, hash)) in from.iter().zip(hashes(nodes)).enumerate() {
            match from {
                Some(it) if to_mine[*it].is_some() && to_theirs[*it].is_some() => last = *from,
                Some(_) => {}
                None => all.push(((last, hash), at)),
            }
        }
        all
    };
    let mut there: HashMap<_, Vec<usize>> = HashMap::new();
    for (what, at) in added(theirs, from_theirs).into_iter().rev() {
        there.entry(what).or_default().push(at);
    }
    let mine = added(mine, from_mine).into_iter();
    mine.filter_map(|(what, at)| Some((at, there.get_mut(&what)?.pop()?)))
        .collect()
}

/// Whether Confluence takes these blocks in a node of this kind, whatever the answers are.
fn fits(holder: &str, list: &List, blocks: &[Vec<Node>; 3]) -> bool {
    let raw = |nodes: &[Node]| nodes.iter().map(|it| it.raw.clone()).collect::<Vec<_>>();
    let was = |fits: fn(&[Value]) -> bool| blocks.iter().all(|it| fits(&raw(it)));
    // Mine and theirs of one question, where one of them can be gone.
    let is_asked = |at: usize| {
        let mut asked = list.asked.iter();
        asked.any(|(first, both)| (*first..first + list.both[*both].shown().count()).contains(&at))
    };
    // A block that is there after each answer: one without a question, or a side of one that both
    // sides have.
    let stays = |at: usize| {
        let of = list
            .asked
            .iter()
            .find(|(first, both)| (*first..first + list.both[*both].shown().count()).contains(&at));
        of.is_none_or(|(_, both)| {
            let both = &list.both[*both];
            both.mine.is_some() && both.theirs.is_some()
        })
    };
    let Some(first) = (0..list.nodes.len()).find(|at| stays(*at)) else {
        return false;
    };
    match holder {
        "listItem" | "taskList" => {
            const LISTS: [&str; 3] = ["bulletList", "orderedList", "taskList"];
            // With a question at the start, its other side can be the first too.
            let last = if is_asked(first) { first + 1 } else { first };
            let mut start = list.nodes[..=last.min(list.nodes.len() - 1)].iter();
            !start.any(|it| LISTS.contains(&kind(it)))
        }
        "table" => {
            if !was(is_even) {
                return true;
            }
            let has_tall = list.nodes.iter().flat_map(content);
            let has_tall = has_tall.clone().any(|cell| span(cell, "rowspan") > 1);
            // Any one row can be in it or not without another getting other columns.
            match has_tall {
                true => list.asked.is_empty() && is_even(&list.nodes),
                false => is_even(&list.nodes),
            }
        }
        "layoutSection" => {
            let is_full = |all: &[Value]| {
                let widths = all.iter().filter_map(|it| it["attrs"]["width"].as_f64());
                (widths.sum::<f64>() - 100.).abs() < 1.
            };
            list.nodes.len() <= 5 && (!was(is_full) || is_full(&list.nodes))
        }
        _ => true,
    }
}

fn span(cell: &Value, name: &str) -> usize {
    cell["attrs"][name]
        .as_f64()
        .map_or(1, |it| it.clamp(1., 1000.) as usize)
}

/// Whether columns of a table came, went or moved. The first row usually says so. Without that, it
/// is every row where it shows.
fn moves_columns(old: &[Node], new: &[Node]) -> bool {
    let count = |rows: &[Node]| {
        let first = rows.first().map(|it| content(it.raw));
        first.map(|it| it.iter().map(|cell| span(cell, "colspan")).sum::<usize>())
    };
    let columns = count(old);
    if columns != count(new) {
        return true;
    }
    // Below a title over all columns.
    let header = old
        .iter()
        .position(|it| Some(content(it.raw).len()) == columns);
    let to = pair(old, new, true);
    let row = |at: usize| Some((old[at].children()?, new[to[at]?].children()?));
    let rows = (0..old.len()).filter_map(|at| Some((at, row(at)?)));
    let rows: Vec<_> = rows
        .filter(|(_, (was, now))| was.len() == now.len())
        .collect();

    let headers = rows.iter().find(|(at, _)| Some(*at) == header);
    let mut moves = Vec::new();
    for (at, (was, now)) in &rows {
        let to = pair(was, now, true);
        let to = to.into_iter().enumerate();
        let moved: Vec<_> = to.filter_map(|(at, to)| Some((at, to?))).collect();
        let is_moved = moved.iter().any(|(at, to)| at != to);
        if is_moved && Some(*at) == header {
            return true;
        }
        // Another column in its place. With only another header it's the same one.
        if let Some((_, (old, new))) = headers.filter(|it| it.0 != *at)
            && (0..was.len().min(old.len())).any(|it| old[it] != new[it] && was[it] != now[it])
        {
            return true;
        }
        moves.extend(is_moved.then_some(moved));
    }
    // Without a header that says so, a row that would look different after the move speaks
    // against it.
    moves.iter().any(|moved| {
        !rows.iter().any(|(_, (was, now))| {
            let mut differs = moved
                .iter()
                .filter(|(at, to)| at != to && *at < was.len() && *to < now.len());
            was == now && differs.any(|(at, to)| was[*at] != now[*to])
        })
    })
}

/// Whether every row of a table has as many columns, with its merged cells.
fn is_even(rows: &[Value]) -> bool {
    // For each column, how many rows the cell in it still goes down.
    let mut down: Vec<usize> = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        let mut at = 0;
        for cell in content(row) {
            while down.get(at).is_some_and(|it| *it > 0) {
                at += 1;
            }
            for _ in 0..span(cell, "colspan") {
                match down.get_mut(at) {
                    Some(0) => down[at] = span(cell, "rowspan"),
                    None if n == 0 => down.push(span(cell, "rowspan")),
                    _ => return false,
                }
                at += 1;
            }
        }
        if down.contains(&0) {
            return false;
        }
        down.iter_mut().for_each(|it| *it -= 1);
    }
    down.iter().all(|it| *it == 0)
}

#[cfg(test)]
pub(crate) mod tests;
