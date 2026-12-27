//! The words of a text one by one, and the comments that lie on them.

use std::{
    collections::{BTreeMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    time::{Duration, Instant},
};

use serde_json::Value;
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use super::tree::{Node, Shape, at_place, invert, is_line, leaves, norm, pair};
use crate::adf::{content, kind, same::is_text, same::join, same::normal};

pub(crate) fn is_comment(mark: &Value) -> bool {
    kind(mark) == "annotation"
}

pub(crate) fn marks(node: &Value) -> &[Value] {
    node["marks"].as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn without_comments(node: &Value) -> Value {
    let mut out = node.clone();
    fn remove(node: &mut Value) {
        if let Some(all) = node.get_mut("marks").and_then(Value::as_array_mut) {
            all.retain(|it| !is_comment(it));
        }
        let children = node.get_mut("content").and_then(Value::as_array_mut);
        children.into_iter().flatten().for_each(remove);
    }
    remove(&mut out);
    out
}

fn comment_id(mark: &Value) -> Option<&str> {
    mark["attrs"]["id"].as_str().filter(|_| is_comment(mark))
}

/// The ids of the comments on a text, in order and once each.
pub(crate) fn comments(node: &Value) -> Vec<&str> {
    fn add<'a>(node: &'a Value, seen: &mut HashSet<&'a str>, out: &mut Vec<&'a str>) {
        let ids = marks(node).iter().filter_map(comment_id);
        out.extend(ids.filter(|id| seen.insert(id)));
        content(node).iter().for_each(|it| add(it, seen, out));
    }
    let mut out = Vec::new();
    add(node, &mut HashSet::new(), &mut out);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Key {
    /// Where a node with something in it starts or ends.
    Edge,
    Char(char),
    /// A picture, a mention and so on.
    Node(u64),
}

/// One letter, or a node without anything in it.
pub(crate) struct Unit<'a> {
    pub key: Key,
    pub node: &'a Value,
}

pub(crate) fn units(node: &Value) -> Vec<Unit<'_>> {
    fn add<'a>(node: &'a Value, out: &mut Vec<Unit<'a>>) {
        let unit = |key| Unit { key, node };
        if is_text(node) {
            let text = node["text"].as_str().unwrap_or_default();
            out.extend(text.chars().map(|it| unit(Key::Char(it))));
        } else if node["content"].is_array() {
            out.push(unit(Key::Edge));
            content(node).iter().for_each(|it| add(it, out));
            out.push(unit(Key::Edge));
        } else {
            let mut hash = DefaultHasher::new();
            let mut bare = normal(node);
            bare.as_object_mut().map(|it| it.remove("marks"));
            bare.hash(&mut hash);
            out.push(unit(Key::Node(hash.finish())));
        }
    }
    let mut out = Vec::new();
    add(node, &mut out);
    out
}

pub(crate) fn keys(units: &[Unit]) -> Vec<Key> {
    units.iter().map(|it| it.key).collect()
}

/// How long all comparisons of one merge that are long can take: the layers are locked meanwhile.
/// What isn't compared then counts as different.
const LONGEST: Duration = Duration::from_millis(500);

/// Below so many pairs of units a comparison always runs to its end, so the clock changes nothing.
const SHORT: usize = 1_000_000;

pub(crate) fn deadline() -> Instant {
    Instant::now() + LONGEST
}

pub(crate) fn diff<T: Eq + Hash + Ord>(a: &[T], b: &[T], until: Instant) -> Vec<DiffOp> {
    let is_long = a.len() * b.len() > SHORT;
    capture_diff_slices_deadline(Algorithm::Myers, a, b, is_long.then_some(until))
}

/// For each of `a` the same one in `b`.
pub(crate) fn align(a: &[Key], b: &[Key], until: Instant) -> Vec<Option<usize>> {
    let mut to = vec![None; a.len()];
    for op in diff(a, b, until) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            (0..len).for_each(|n| to[old_index + n] = Some(new_index + n));
        }
    }
    to
}

/// The words under each comment: the mark, and every stretch of units without an edge in it.
type Stretches<'a> = BTreeMap<&'a str, (&'a Value, Vec<std::ops::Range<usize>>)>;

fn stretches<'a>(units: &[Unit<'a>], wanted: &dyn Fn(&str) -> bool) -> Stretches<'a> {
    let mut out: Stretches = BTreeMap::new();
    for (at, unit) in units.iter().enumerate() {
        if unit.key == Key::Edge {
            continue;
        }
        for mark in marks(unit.node) {
            let Some(id) = comment_id(mark).filter(|id| wanted(id)) else {
                continue;
            };
            let all = &mut out.entry(id).or_insert((mark, Vec::new())).1;
            match all.last_mut() {
                Some(last) if last.end == at => last.end += 1,
                _ => all.push(at..at + 1),
            }
        }
    }
    out
}

/// The only place where these units are, if there is one.
fn only_place(of: &[Key], within: &[Key]) -> Option<usize> {
    let mut all = within.windows(of.len().max(1)).enumerate();
    let mut all = all.by_ref().filter(|(_, it)| *it == of).map(|(at, _)| at);
    let first = all.next()?;
    all.next().is_none().then_some(first)
}

/// `node` with the comments that `stays` keeps, and those of `from` that `comes` wants wherever
/// their words are still the same.
pub(crate) fn with_comments(
    node: &Value,
    stays: &dyn Fn(&str) -> bool,
    from: Option<&Value>,
    comes: &dyn Fn(&str) -> bool,
    until: Instant,
) -> Value {
    let has: HashSet<_> = comments(node).into_iter().collect();
    let comes = |id: &str| comes(id) && !has.contains(id);
    let from = from.filter(|it| comments(it).into_iter().any(comes));
    if from.is_none() && has.iter().all(|id| stays(id)) {
        return node.clone();
    }
    let norms = (norm(node), from.map(norm));
    let whole = Node {
        raw: node,
        norm: &norms.0,
    };
    if let Shape::Holder(_) = whole.shape() {
        let from = from.zip(norms.1.as_ref());
        let from = from.map(|(raw, norm)| leaves(Node { raw, norm }));
        let from: Vec<_> = from.into_iter().flatten().map(|(_, leaf)| leaf).collect();
        let (places, to): (Vec<_>, Vec<_>) = leaves(whole).into_iter().unzip();
        let mut out = node.clone();
        for ((place, leaf), at) in places
            .iter()
            .zip(&to)
            .zip(invert(&pair(&from, &to, false), to.len()))
        {
            // With one more or less of the same, nobody knows which one it was about.
            let count = |all: &[Node]| all.iter().filter(|it| *it == leaf).count();
            let was = at.map(|at| from[at]);
            let was = was.filter(|it| it != leaf || count(&from) == count(&to));
            let with = with_comments(leaf.raw, stays, was.map(|it| it.raw), &comes, until);
            if let Some(node) = at_place(&mut out, place) {
                *node = with;
            }
        }
        return out;
    }
    let to = units(node);
    let mut on: Vec<Vec<&Value>> = to
        .iter()
        .map(|unit| {
            let marks = marks(unit.node).iter().filter(|it| is_comment(it));
            marks
                .filter(|it| comment_id(it).is_none_or(stays))
                .collect()
        })
        .collect();
    if let Some(from) = from {
        let from = units(from);
        let (old, new) = (keys(&from), keys(&to));
        let moved = align(&old, &new, until);
        for (mark, all) in stretches(&from, &comes).into_values() {
            for stretch in all {
                let first = moved[stretch.start];
                let mut places = moved[stretch.clone()].iter().enumerate();
                let is_whole = places.all(|(n, it)| *it == first.map(|first| first + n));
                let first = first.filter(|_| is_whole);
                // The same words in another block are about something else.
                let words = &old[stretch.clone()];
                let elsewhere = || {
                    only_place(words, &old)?;
                    only_place(words, &new).filter(|_| is_line(node))
                };
                let Some(first) = first.or_else(elsewhere) else {
                    continue;
                };
                (first..first + stretch.len()).for_each(|at| on[at].push(mark));
            }
        }
    }
    let mut out = Vec::new();
    put(node, &mut on.iter(), &mut out);
    out.pop().unwrap_or_else(|| node.clone())
}

/// Copies a node with other comments on its units.
fn put<'a>(node: &Value, on: &mut impl Iterator<Item = &'a Vec<&'a Value>>, out: &mut Vec<Value>) {
    let marked = |on: &[&Value]| {
        let mut out = node.clone();
        let old = marks(node);
        if !old
            .iter()
            .filter(|it| is_comment(it))
            .eq(on.iter().copied())
        {
            let others = old.iter().filter(|it| !is_comment(it));
            let all: Vec<_> = others.chain(on.iter().copied()).cloned().collect();
            match all.is_empty() {
                true => drop(out.as_object_mut().map(|it| it.remove("marks"))),
                false => out["marks"] = all.into(),
            }
        }
        out
    };
    if is_text(node) {
        let text = node["text"].as_str().unwrap_or_default();
        let mut parts: Vec<(String, &Vec<&Value>)> = Vec::new();
        for (letter, on) in text.chars().zip(on) {
            match parts.last_mut() {
                Some((part, last)) if *last == on => part.push(letter),
                _ => parts.push((letter.into(), on)),
            }
        }
        for (text, on) in parts {
            let mut part = marked(on);
            part["text"] = text.into();
            out.push(part);
        }
    } else if node["content"].is_array() {
        let mut children = Vec::new();
        on.next();
        for child in content(node) {
            put(child, on, &mut children);
        }
        on.next();
        let mut whole = node.clone();
        whole["content"] = join(children).into();
        out.push(whole);
    } else {
        out.push(marked(on.next().map_or(&[], Vec::as_slice)));
    }
}

/// The words under one comment, when they are in one piece.
pub(crate) fn words_of(doc: &Value, id: &str) -> Option<Vec<Key>> {
    let units = units(doc);
    let (_, all) = stretches(&units, &|it| it == id).remove(id)?;
    let [one] = &all[..] else {
        return None;
    };
    Some(keys(&units[one.clone()]))
}

pub(crate) fn has_once(node: &Value, words: &[Key]) -> bool {
    only_place(words, &keys(&units(node))).is_some()
}
