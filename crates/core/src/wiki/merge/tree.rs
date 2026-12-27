//! The nodes of a text next to how they compare, and which nodes of two texts belong together.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::Value;
use similar::{Algorithm, DiffOp, capture_diff_slices};

use super::marks::without_comments;
use crate::adf::{content, kind, same::normal};

/// More pairs than this in one gap aren't compared by their words. The blocks then count as removed
/// and added, which can ask a question too many and never loses one.
const MOST_COMPARED: usize = 40_000;

/// How a text compares: without comments, and without what Confluence changes by itself.
pub(crate) fn norm(doc: &Value) -> Value {
    normal(&without_comments(doc))
}

/// Two are equal when nobody changed anything but comments. What depends on what is around it, such
/// as the widths in a table, is right too, because the whole text was made comparable at once.
#[derive(Clone, Copy)]
pub(crate) struct Node<'a> {
    pub raw: &'a Value,
    pub norm: &'a Value,
}

impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.norm == other.norm
    }
}

pub(crate) enum Shape<'a> {
    /// Has words in it.
    Line,
    /// Has nodes in it that stand on their own.
    Holder(Vec<Node<'a>>),
    /// Only makes sense as a whole.
    Atom,
}

/// Whether a node has words in it, and not blocks.
pub(crate) fn is_line(node: &Value) -> bool {
    const LINES: [&str; 6] = [
        "paragraph",
        "heading",
        "codeBlock",
        "taskItem",
        "decisionItem",
        "caption",
    ];
    LINES.contains(&kind(node))
}

impl<'a> Node<'a> {
    pub fn kind(self) -> &'a str {
        kind(self.raw)
    }

    pub fn shape(self) -> Shape<'a> {
        if is_line(self.raw) {
            return Shape::Line;
        }
        let raw = content(self.raw);
        if !self.raw["content"].is_array() || raw.iter().any(|it| kind(it) == "text") {
            return Shape::Atom;
        }
        match self.children() {
            Some(children) => Shape::Holder(children),
            None => Shape::Atom,
        }
    }

    pub fn children(self) -> Option<Vec<Node<'a>>> {
        let (raw, norm) = (content(self.raw), content(self.norm));
        let pairs = raw.iter().zip(norm);
        (raw.len() == norm.len()).then(|| pairs.map(|(raw, norm)| Node { raw, norm }).collect())
    }

    /// Whether changes inside the two can be compared.
    pub fn is_like(self, other: Node) -> bool {
        self.kind() == other.kind()
            && self.norm["attrs"]["extensionKey"] == other.norm["attrs"]["extensionKey"]
    }

    /// Everything but its kind and what is in it: each attribute, and all marks as one.
    pub fn fields(self) -> HashMap<(bool, &'a str), &'a Value> {
        let mut all = HashMap::new();
        for (name, value) in self.norm.as_object().into_iter().flatten() {
            match &**name {
                "type" | "content" => {}
                "attrs" => {
                    let attrs = value.as_object().into_iter().flatten();
                    all.extend(attrs.map(|(name, value)| ((true, &**name), value)));
                }
                _ => drop(all.insert((false, name), value)),
            }
        }
        all
    }

    fn id(self) -> Option<&'a str> {
        let id = self.raw["attrs"]["localId"].as_str()?;
        (!id.is_empty()).then_some(id)
    }
}

/// The nodes that nothing stands in on its own, such as lines and pictures, with their places.
pub(crate) fn leaves(node: Node<'_>) -> Vec<(Vec<usize>, Node<'_>)> {
    fn add<'a>(node: Node<'a>, place: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, Node<'a>)>) {
        let Shape::Holder(children) = node.shape() else {
            out.push((place.clone(), node));
            return;
        };
        for (at, child) in children.into_iter().enumerate() {
            place.push(at);
            add(child, place, out);
            place.pop();
        }
    }
    let mut out = Vec::new();
    add(node, &mut Vec::new(), &mut out);
    out
}

/// The node at a place, by the numbers in each `content`.
pub(crate) fn at_place<'a>(node: &'a mut Value, place: &[usize]) -> Option<&'a mut Value> {
    let mut place = place.iter();
    place.try_fold(node, |node, at| node["content"].get_mut(at))
}

/// Gives `node` the field of `from`, also when that doesn't have it.
pub(crate) fn copy_field(node: &mut Value, (is_attr, name): (bool, &str), from: &Value) {
    let (from, node) = match is_attr {
        true => (&from["attrs"], &mut node["attrs"]),
        false => (from, node),
    };
    // A width alone says nothing: it can be pixels or a percentage.
    let names: &[&str] = match name {
        "width" | "widthType" => &["width", "widthType"],
        _ => &[name],
    };
    for name in names {
        match from.get(name) {
            Some(value) => node[*name] = value.clone(),
            None => drop(node.as_object_mut().map(|it| it.remove(*name))),
        }
    }
    // An attribute that isn't there made this `null`, and that isn't in the text.
    if is_attr && node.is_null() {
        *node = Value::Object(Default::default());
    }
}

fn hash(node: Node) -> u64 {
    let mut out = DefaultHasher::new();
    node.norm.hash(&mut out);
    out.finish()
}

pub(crate) fn hashes(nodes: &[Node]) -> Vec<u64> {
    nodes.iter().map(|node| hash(*node)).collect()
}

/// For each of `a` the one of `b` that it is or became: first by `localId`, then the same ones in
/// the same order, then the same one elsewhere, then by their words. `by_place`: when as many are
/// left on both sides they belong together, as in a row.
pub(crate) fn pair(a: &[Node], b: &[Node], by_place: bool) -> Vec<Option<usize>> {
    let mut to = vec![None; a.len()];
    let mut taken = vec![false; b.len()];
    let mut join = |from: usize, other: usize, to: &mut Vec<Option<usize>>| {
        if to[from].is_none() && !taken[other] {
            to[from] = Some(other);
            taken[other] = true;
        }
    };

    let (ids_a, ids_b) = (
        only_once(a.iter().map(|it| it.id())),
        only_once(b.iter().map(|it| it.id())),
    );
    for (id, from) in ids_a {
        if let Some(other) = ids_b.get(id) {
            join(from, *other, &mut to);
        }
    }

    let (hash_a, hash_b) = (hashes(a), hashes(b));
    for op in capture_diff_slices(Algorithm::Myers, &hash_a, &hash_b) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            (0..len).for_each(|n| join(old_index + n, new_index + n, &mut to));
        }
    }

    // An empty line is everywhere, so it didn't move.
    let with_words = |(node, hash): (&Node, u64)| (!words(*node).is_empty()).then_some(hash);
    let once_a = only_once(a.iter().zip(hash_a).map(with_words));
    let once_b = only_once(b.iter().zip(hash_b).map(with_words));
    for (hash, from) in once_a {
        if let Some(other) = once_b.get(&hash) {
            join(from, *other, &mut to);
        }
    }

    let in_order = in_order(&to);
    let mut taken = vec![false; b.len()];
    to.iter().flatten().for_each(|other| taken[*other] = true);
    let mut from = (0, 0);
    // The clear pairs, and the end of both.
    let clear = to.iter().zip(&in_order).enumerate();
    let clear = clear.filter_map(|(at, (other, stays))| Some((at, other.filter(|_| *stays)?)));
    let clear: Vec<_> = clear.chain([(a.len(), b.len())]).collect();
    for (at, end) in clear {
        let left: Vec<_> = (from.0..at).filter(|it| to[*it].is_none()).collect();
        let right: Vec<_> = (from.1..end).filter(|it| !taken[*it]).collect();
        for (one, other) in pair_gap(a, b, &left, &right, by_place) {
            to[one] = Some(other);
        }
        from = (at + 1, end + 1);
    }
    to
}

/// Pairs what is left by its place alone: a block that `asks` with the first new one of its kind
/// there, and gives those of `a`. That is only a guess, so each has to become a question, where the
/// person sees both.
pub(crate) fn pair_by_place(
    a: &[Node],
    b: &[Node],
    to: &mut [Option<usize>],
    asks: impl Fn(usize) -> bool,
    is_new: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let from = invert(to, b.len());
    let stays = in_order(to);
    // Where the next clear pair is, for each block.
    let mut ends = vec![b.len(); a.len()];
    for at in (1..a.len()).rev() {
        ends[at - 1] = to[at].filter(|_| stays[at]).unwrap_or(ends[at]);
    }
    let (mut next, mut guessed) = (0, Vec::new());
    for at in 0..a.len() {
        if let Some(other) = to[at] {
            next = if stays[at] { other + 1 } else { next };
            continue;
        }
        let fits = |it: &usize| {
            let is_free = from[*it].is_none() && b[*it].kind() == a[at].kind();
            is_free && !words(b[*it]).is_empty() && is_new(*it)
        };
        if asks(at)
            && let Some(other) = (next..ends[at]).find(fits)
        {
            to[at] = Some(other);
            next = other + 1;
            guessed.push(at);
        }
    }
    guessed
}

/// The places of what is in it exactly once.
fn only_once<T: Hash + Eq>(all: impl Iterator<Item = Option<T>>) -> HashMap<T, usize> {
    let mut places: HashMap<T, Option<usize>> = HashMap::new();
    for (at, it) in all.enumerate() {
        if let Some(it) = it {
            places
                .entry(it)
                .and_modify(|it| *it = None)
                .or_insert(Some(at));
        }
    }
    let places = places.into_iter();
    places.filter_map(|(it, at)| Some((it, at?))).collect()
}

/// Pairs what is between two pairs that are already clear.
fn pair_gap(
    a: &[Node],
    b: &[Node],
    left: &[usize],
    right: &[usize],
    by_place: bool,
) -> Vec<(usize, usize)> {
    if left.is_empty() || right.is_empty() {
        return Vec::new();
    }
    if by_place && left.len() == right.len() {
        return left.iter().copied().zip(right.iter().copied()).collect();
    }
    if left.len() * right.len() > MOST_COMPARED {
        return Vec::new();
    }
    let words_a: Vec<_> = left.iter().map(|it| words(a[*it])).collect();
    let words_b: Vec<_> = right.iter().map(|it| words(b[*it])).collect();
    if let ([one], [other]) = (left, right) {
        // Written anew at the same place.
        let has_words = !words_a[0].is_empty() && !words_b[0].is_empty();
        let is_one = has_words && a[*one].kind() == b[*other].kind();
        return is_one.then_some((*one, *other)).into_iter().collect();
    }
    let score = |one: usize, other: usize| {
        let likeness = likeness(&words_a[one], &words_b[other]);
        if likeness >= 0.5 { likeness } else { 0. }
    };
    // The best sum of likeness from here to the end, without crossing pairs.
    let (rows, columns) = (left.len(), right.len());
    let mut best = vec![vec![0f64; columns + 1]; rows + 1];
    let mut scores = vec![vec![0f64; columns]; rows];
    for one in (0..rows).rev() {
        for other in (0..columns).rev() {
            let here = score(one, other);
            scores[one][other] = here;
            let without = best[one + 1][other].max(best[one][other + 1]);
            best[one][other] = match here > 0. {
                true => without.max(here + best[one + 1][other + 1]),
                false => without,
            };
        }
    }
    let (mut one, mut other, mut pairs) = (0, 0, Vec::new());
    while one < rows && other < columns {
        let here = scores[one][other];
        if here > 0. && best[one][other] == here + best[one + 1][other + 1] {
            pairs.push((left[one], right[other]));
            (one, other) = (one + 1, other + 1);
        } else if best[one][other] == best[one + 1][other] {
            one += 1;
        } else {
            other += 1;
        }
    }
    pairs
}

/// The words of a node in alphabetical order. For a picture, a card or a macro what it is about.
fn words(node: Node) -> Vec<String> {
    fn add(node: &Value, out: &mut Vec<String>) {
        if let Some(text) = node["text"].as_str() {
            out.extend(text.split_whitespace().map(String::from));
        }
        const NAMES: [&str; 6] = [
            "id",
            "url",
            "extensionKey",
            "resourceId",
            "timestamp",
            "text",
        ];
        let about = NAMES.iter().find_map(|name| {
            let value = node["attrs"][name].as_str()?;
            Some(format!("{name} {value}"))
        });
        out.extend(about);
        content(node).iter().for_each(|child| add(child, out));
    }
    let mut out = Vec::new();
    add(node.norm, &mut out);
    out.sort_unstable();
    out
}

/// How many of their words they share, from 0 to 1.
fn likeness(a: &[String], b: &[String]) -> f64 {
    let (mut one, mut other, mut shared) = (0, 0, 0);
    while one < a.len() && other < b.len() {
        match a[one].cmp(&b[other]) {
            std::cmp::Ordering::Less => one += 1,
            std::cmp::Ordering::Greater => other += 1,
            std::cmp::Ordering::Equal => (one, other, shared) = (one + 1, other + 1, shared + 1),
        }
    }
    match a.len() + b.len() {
        0 => 0.,
        all => 2. * shared as f64 / all as f64,
    }
}

/// Which pairs stay when as few as possible count as moved.
pub(crate) fn in_order(to: &[Option<usize>]) -> Vec<bool> {
    // The last pair of the best row of each length, and for each pair the one before it.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; to.len()];
    for (at, other) in to.iter().enumerate() {
        if other.is_none() {
            continue;
        }
        let length = ends.partition_point(|end| to[*end] < *other);
        before[at] = length.checked_sub(1).map(|it| ends[it]);
        match ends.get_mut(length) {
            Some(end) => *end = at,
            None => ends.push(at),
        }
    }
    let mut stays = vec![false; to.len()];
    let mut next = ends.last().copied();
    while let Some(at) = next {
        stays[at] = true;
        next = before[at];
    }
    stays
}

/// The same pairs, looked up from the other side.
pub(crate) fn invert(to: &[Option<usize>], count: usize) -> Vec<Option<usize>> {
    let mut from = vec![None; count];
    for (at, to) in to.iter().enumerate() {
        if let Some(to) = to {
            from[*to] = Some(at);
        }
    }
    from
}
