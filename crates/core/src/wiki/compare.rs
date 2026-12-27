//! What is different between two texts, block by block and word by word.

mod marked;
mod who;

use std::collections::HashMap;

use serde_json::{Value, json};
use similar::DiffTag;
use unicode_segmentation::UnicodeSegmentation;

pub use self::{
    marked::{Side, marked, settings, spoken},
    who::who,
};
use super::merge::{
    marks::{deadline, diff},
    tree::{Node, Shape, in_order, norm, pair},
};
use crate::adf::{
    content,
    same::{is_text, join},
};

/// One block of the newer text, or one that is gone from the older. Every node is as it is in its
/// text. A block that moved is removed at the one place and added at the other.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Change {
    /// Also when only its comments differ.
    Same(Value),
    Added(Value),
    Removed(Value),
    Changed {
        from: Value,
        to: Value,
        settings: Vec<Setting>,
        /// For a block with words.
        words: Vec<Words>,
        /// For a block with blocks in it, such as a table or a layout.
        inside: Vec<Change>,
    },
}

/// Something other than words, such as the width of a picture.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Setting {
    /// The attribute in ADF, or `marks` for what lies on the whole block, such as its alignment.
    pub name: String,
    /// `None` when it isn't set.
    pub from: Option<Value>,
    pub to: Option<Value>,
}

/// A stretch of a line, as nodes. Words with another look are removed and added.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Words {
    Same(Vec<Value>),
    Added(Vec<Value>),
    Removed(Vec<Value>),
}

pub fn compare(from: &Value, to: &Value) -> Vec<Change> {
    let norms = (norm(from), norm(to));
    let from = Node {
        raw: from,
        norm: &norms.0,
    };
    let to = Node {
        raw: to,
        norm: &norms.1,
    };
    list(
        &from.children().unwrap_or_default(),
        &to.children().unwrap_or_default(),
        false,
    )
}

/// The same for two titles.
pub fn compare_titles(from: &str, to: &str) -> Change {
    let line = |title: &str| match title {
        "" => json!({"type": "paragraph", "content": []}),
        _ => json!({"type": "paragraph", "content": [{"type": "text", "text": title}]}),
    };
    compare_blocks(&line(from), &line(to))
}

/// The same for two blocks that take each other's place, whatever they are.
pub fn compare_blocks(from: &Value, to: &Value) -> Change {
    let norms = (norm(from), norm(to));
    let nodes = [(from, &norms.0), (to, &norms.1)].map(|(raw, norm)| Node { raw, norm });
    let mut all = change(nodes[0], nodes[1]);
    match all.len() {
        1 => all.remove(0),
        // They have nothing in common.
        _ => Change::Added(to.clone()),
    }
}

fn list(from: &[Node], to: &[Node], by_place: bool) -> Vec<Change> {
    let pairs = pair(from, to, by_place);
    let stays = in_order(&pairs);
    let mut out = Vec::new();
    let mut next = 0;
    for (at, old) in from.iter().enumerate() {
        let Some(new) = pairs[at].filter(|_| stays[at]) else {
            out.push(Change::Removed(old.raw.clone()));
            continue;
        };
        out.extend(to[next..new].iter().map(|it| Change::Added(it.raw.clone())));
        out.extend(change(*old, to[new]));
        next = new + 1;
    }
    out.extend(to[next..].iter().map(|it| Change::Added(it.raw.clone())));
    out
}

fn change(from: Node, to: Node) -> Vec<Change> {
    if from == to {
        return vec![Change::Same(to.raw.clone())];
    }
    let (words, inside) = match (from.shape(), to.shape()) {
        _ if !from.is_like(to) => (Vec::new(), Vec::new()),
        (Shape::Line, Shape::Line) => (words(from.raw, to.raw), Vec::new()),
        (Shape::Holder(old), Shape::Holder(new)) => {
            let is_fixed = ["table", "tableRow", "layoutSection"].contains(&to.kind());
            (Vec::new(), list(&old, &new, is_fixed))
        }
        _ => (Vec::new(), Vec::new()),
    };
    let settings = other_settings(from, to);
    if !from.is_like(to) || words.is_empty() && inside.is_empty() && settings.is_empty() {
        return vec![
            Change::Removed(from.raw.clone()),
            Change::Added(to.raw.clone()),
        ];
    }
    let (from, to) = (from.raw.clone(), to.raw.clone());
    vec![Change::Changed {
        from,
        to,
        settings,
        words,
        inside,
    }]
}

fn other_settings(from: Node, to: Node) -> Vec<Setting> {
    let (old, new) = (from.fields(), to.fields());
    let mut names: Vec<_> = old.keys().chain(new.keys()).copied().collect();
    names.sort_unstable();
    names.dedup();
    names.retain(|name| old.get(name) != new.get(name));
    let names = names.into_iter();
    let settings = names.map(|name| Setting {
        name: name.1.into(),
        from: old.get(&name).map(|it| (*it).clone()),
        to: new.get(&name).map(|it| (*it).clone()),
    });
    settings.collect()
}

fn words(from: &Value, to: &Value) -> Vec<Words> {
    let (old, new) = (pieces(from), pieces(to));
    let norms: Vec<_> = old.iter().chain(&new).map(norm).collect();
    // A number for each different piece, because JSON has no order.
    let mut numbers = HashMap::new();
    let all = norms.iter().map(|it| {
        let next = numbers.len();
        *numbers.entry(it).or_insert(next)
    });
    let all: Vec<_> = all.collect();
    let mut out = Vec::new();
    for op in diff(&all[..old.len()], &all[old.len()..], deadline()) {
        let (tag, old_range, new_range) = op.as_tag_tuple();
        // Pieces next to each other with the same look are one text again.
        let (gone, here) = (join(old[old_range].to_vec()), join(new[new_range].to_vec()));
        if tag == DiffTag::Equal {
            out.push(Words::Same(here));
            continue;
        }
        out.extend((!gone.is_empty()).then_some(Words::Removed(gone)));
        out.extend((!here.is_empty()).then_some(Words::Added(here)));
    }
    out
}

/// Whether everything that `mine` changed in a line of `base` is in `made`, whatever others typed
/// next to it. A stretch of mine counts only in one piece.
pub(super) fn has_changes(base: &Value, mine: &Value, made: &Value) -> bool {
    let norms = [base, mine, made].map(norm);
    let [base, mine, made] = [(base, 0), (mine, 1), (made, 2)].map(|(raw, n)| Node {
        raw,
        norm: &norms[n],
    });
    let is_line = |it: &Node| matches!(it.shape(), Shape::Line);
    if ![base, mine, made].iter().all(is_line) || !base.is_like(mine) || !mine.is_like(made) {
        return false;
    }
    let [old, new, now] = [base, mine, made].map(Node::fields);
    let mut names = old.keys().chain(new.keys());
    if names.any(|it| old.get(it) != new.get(it) && new.get(it) != now.get(it)) {
        return false;
    }
    let mut numbers = HashMap::new();
    let [old, new, now] = [base, mine, made].map(|it| {
        let all = pieces(it.raw).into_iter().map(|it| {
            let next = numbers.len();
            *numbers.entry(norm(&it)).or_insert(next)
        });
        all.collect::<Vec<_>>()
    });
    let (to_made, stays) = (places(&new, &now), places(&old, &now));
    diff(&old, &new, deadline()).iter().all(|op| {
        let (tag, was, is) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            return true;
        }
        let is_gone = was.into_iter().all(|it| stays[it].is_none());
        let first = is.clone().next().and_then(|it| to_made[it]);
        let mut there = is.enumerate();
        is_gone
            && there.all(|(n, it)| to_made[it].is_some() && to_made[it] == first.map(|it| it + n))
    })
}

/// For each of `a` the same one in `b`.
fn places(a: &[usize], b: &[usize]) -> Vec<Option<usize>> {
    let mut to = vec![None; a.len()];
    for op in diff(a, b, deadline()) {
        let (tag, old, new) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            old.zip(new).for_each(|(old, new)| to[old] = Some(new));
        }
    }
    to
}

/// A line in its words, the spaces between them, and whole nodes.
fn pieces(line: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for node in content(line) {
        if !is_text(node) {
            out.push(node.clone());
            continue;
        }
        let text = node["text"].as_str().unwrap_or_default();
        for word in text.split_word_bounds() {
            let mut piece = node.clone();
            piece["text"] = word.into();
            out.push(piece);
        }
    }
    out
}

#[cfg(test)]
mod tests;
