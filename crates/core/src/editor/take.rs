//! Another version of the document in the open editor. What is the same stays the same block, so the
//! caret stays on its words and nothing on the screen has to be drawn again.

use std::{collections::HashMap, sync::Arc};

use serde_json::{Value, json};
use similar::{Algorithm, DiffOp, capture_diff_slices};

use super::{
    Editor, Selection, Spot, comments,
    history::History,
    is_nothing,
    tree::{Node, Shell},
};
use crate::wiki::merge::tree::{self, norm, pair};

/// More letters than this in the part that changed aren't compared one by one.
const MOST_LETTERS: usize = 5_000;

/// The document as it is now. It shares its blocks with the editor, so taking one costs nothing,
/// and another thread can write it down.
pub struct Snapshot {
    shell: Shell,
    nodes: Vec<Node>,
}

impl Snapshot {
    /// Without anything in it when nobody wrote anything.
    pub fn document(&self) -> Value {
        let mut document = self.shell.clone();
        let content = match is_nothing(&self.nodes) {
            true => Vec::new(),
            false => self.nodes.iter().map(Node::json).collect(),
        };
        document.insert("content".into(), content.into());
        document.into()
    }
}

impl Editor {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            shell: self.shell.clone(),
            nodes: self.nodes.clone(),
        }
    }

    /// How many steps back there are. It tells whether something was done since a step.
    pub fn steps(&self) -> usize {
        self.history.steps()
    }

    /// Whether some words or a picture have this comment.
    pub fn has_comment(&self, id: &str) -> bool {
        comments::is_on(&self.nodes, id)
    }

    /// Goes on with another version of the document. The caret and what is selected stay on their
    /// words. Undo starts again, because the steps before it would take out what came in.
    pub fn go_on_with(&mut self, document: &Value) {
        let new = Editor::new(Some(document));
        let (old_json, new_json) = (as_json(&self.nodes), as_json(&new.nodes));
        let (old_norm, new_norm) = (norm(&old_json), norm(&new_json));
        let all = |raw, norm| tree::Node { raw, norm }.children().unwrap_or_default();
        let (from, to) = (all(&old_json, &old_norm), all(&new_json, &new_norm));
        let nodes = carry(&self.nodes, new.nodes, &from, &to, false);
        let selection = Selection {
            anchor: moved(&self.nodes, &nodes, self.selection.anchor),
            head: moved(&self.nodes, &nodes, self.selection.head),
        };
        (self.nodes, self.shell) = (nodes, new.shell);
        self.selection = Selection {
            anchor: self.fix(selection.anchor),
            head: self.fix(selection.head),
        };
        self.history = History::default();
        self.composing = None;
        self.next_marks = None;
        let nodes = &self.nodes;
        self.lost.retain(|id| !comments::is_on(nodes, id));
    }
}

fn as_json(nodes: &[Node]) -> Value {
    let content: Vec<_> = nodes.iter().map(Node::json).collect();
    json!({"type": "doc", "version": 1, "content": content})
}

/// The new blocks, each with the key of the old one that it is. `from` and `to` are their JSON.
fn carry(
    old: &[Node],
    new: Vec<Node>,
    from: &[tree::Node],
    to: &[tree::Node],
    by_place: bool,
) -> Vec<Node> {
    // What a list of tasks has in it can be read in another way than it was written.
    if old.len() != from.len() || new.len() != to.len() {
        return new;
    }
    let mut was = vec![None; new.len()];
    for (at, it) in pair(from, to, by_place).into_iter().enumerate() {
        if let Some(it) = it {
            was[it] = Some(at);
        }
    }
    let carried = new.into_iter().enumerate().map(|(at, node)| {
        let Some(before) = was[at] else { return node };
        if from[before].raw == to[at].raw {
            return old[before].clone();
        }
        match (&old[before], node) {
            (Node::Text(old), Node::Text(mut it)) => {
                Arc::make_mut(&mut it).key = old.key;
                Node::Text(it)
            }
            (Node::Whole(old), Node::Whole(mut it)) => {
                Arc::make_mut(&mut it).key = old.key;
                Node::Whole(it)
            }
            (Node::Holder(old), Node::Holder(mut it)) => {
                let holder = Arc::make_mut(&mut it);
                holder.key = old.key;
                let by_place = matches!(to[at].kind(), "tableRow" | "layoutSection");
                let children = std::mem::take(&mut holder.children);
                holder.children = match (from[before].children(), to[at].children()) {
                    (Some(from), Some(to)) => carry(&old.children, children, &from, &to, by_place),
                    _ => children,
                };
                Node::Holder(it)
            }
            (_, node) => node,
        }
    });
    carried.collect()
}

fn leaves<'a>(nodes: &'a [Node], out: &mut Vec<&'a Node>) {
    for node in nodes {
        match node {
            Node::Holder(it) => leaves(&it.children, out),
            node => out.push(node),
        }
    }
}

/// Where a place in the old document is in the new one.
fn moved(old: &[Node], new: &[Node], spot: Spot) -> Spot {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    leaves(old, &mut before);
    leaves(new, &mut after);
    let now: HashMap<u64, &Node> = after.iter().map(|it| (it.key(), *it)).collect();
    let Some(at) = before.iter().position(|it| it.key() == spot.text) else {
        return spot;
    };
    if let Some(here) = now.get(&spot.text) {
        return match (before[at], here) {
            (Node::Text(old), Node::Text(new)) => Spot {
                at: letter(&old.line.text, &new.line.text, spot.at),
                ..spot
            },
            _ => spot,
        };
    }
    // Someone removed it: where the text goes on.
    let next = before[at..].iter().find(|it| now.contains_key(&it.key()));
    if let Some(next) = next {
        return Spot {
            text: next.key(),
            at: 0,
        };
    }
    let last = before[..at].iter().rev();
    let last = last.filter_map(|it| now.get(&it.key())).next();
    match last {
        Some(Node::Text(it)) => Spot {
            text: it.key,
            at: it.line.text.len(),
        },
        Some(it) => Spot {
            text: it.key(),
            at: 1,
        },
        None => spot,
    }
}

/// The same place in a text that changed.
fn letter(old: &str, new: &str, at: usize) -> usize {
    let same = |(a, b): &(char, char)| a == b;
    let len = |all: Vec<(char, char)>| all.iter().map(|it| it.0.len_utf8()).sum::<usize>();
    let start = len(old.chars().zip(new.chars()).take_while(same).collect());
    if at <= start {
        return at;
    }
    let ends = old[start..].chars().rev().zip(new[start..].chars().rev());
    let end = len(ends.take_while(same).collect());
    if at >= old.len() - end {
        return new.len() - (old.len() - at);
    }
    let middle = |text: &str| text[start..text.len() - end].chars().collect::<Vec<_>>();
    let (a, b) = (middle(old), middle(new));
    if a.len().max(b.len()) > MOST_LETTERS {
        return start;
    }
    let bytes = |letters: &[char]| letters.iter().map(|it| it.len_utf8()).sum::<usize>();
    let mut to = 0;
    for op in capture_diff_slices(Algorithm::Myers, &a, &b) {
        let (from, there) = (op.old_range(), op.new_range());
        if start + bytes(&a[..from.end]) < at {
            to = there.end;
            continue;
        }
        let inside = a[from.clone()].iter();
        let mut here = start + bytes(&a[..from.start]);
        let letters = inside.take_while(|it| {
            here += it.len_utf8();
            here <= at
        });
        to = match op {
            DiffOp::Equal { .. } => there.start + letters.count(),
            _ => there.start,
        };
        break;
    }
    start + bytes(&b[..to])
}
