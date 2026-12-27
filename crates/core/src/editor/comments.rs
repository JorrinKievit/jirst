//! The marks of comments on words. They stay on their words, and belong to one page.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{
    Editor,
    history::equal_ends,
    line::Line,
    tree::{Node, WholeNode, change, put},
};
use crate::adf::{self, Inline};

/// The comments that have no words left. In the page they are Confluence's `inlineMarkerRef`.
#[derive(Clone, PartialEq, Debug)]
pub struct Lost(pub Vec<String>);

/// How many letters each comment is on.
type Letters = BTreeMap<String, usize>;

impl Editor {
    /// The comments that lost all their words since the last time this was asked, and didn't get
    /// them back with undo or by pasting.
    pub fn take_lost(&mut self) -> Option<Lost> {
        let lost = std::mem::take(&mut self.lost);
        (!lost.is_empty()).then_some(Lost(lost))
    }

    /// Remembers which words with a comment went away or came back since `before`.
    pub(super) fn note_comments(&mut self, before: &[Node]) {
        let (mut old, mut new) = (before, &self.nodes[..]);
        // Only what changed, or typing in a large table would count all of it.
        loop {
            let (start, end) = equal_ends(old, new);
            (old, new) = (&old[start..old.len() - end], &new[start..new.len() - end]);
            match (old, new) {
                ([Node::Holder(a)], [Node::Holder(b)]) => (old, new) = (&a.children, &b.children),
                _ => break,
            }
        }
        let [old, new] = [old, new].map(|nodes| {
            let mut letters = Letters::new();
            count(nodes, &mut letters);
            letters
        });
        for (id, had) in &old {
            let has = new.get(id).copied().unwrap_or(0);
            if has < *had {
                *self.missing.entry(id.clone()).or_default() += had - has;
            }
            if has == 0 && !self.lost.contains(id) && !is_on(&self.nodes, id) {
                self.lost.push(id.clone());
            }
        }
        for (id, has) in new {
            let had = old.get(&id).copied().unwrap_or(0);
            if let Some(missing) = self.missing.get_mut(&id) {
                *missing = missing.saturating_sub(has.saturating_sub(had));
            }
            self.lost.retain(|lost| *lost != id);
        }
    }

    /// What is pasted, without the comments of other pages and of words that are still here. Words
    /// that were cut from this page keep theirs.
    pub(super) fn with_own_comments(&self, nodes: &[Node]) -> Vec<Node> {
        let mut pasted = Letters::new();
        count(nodes, &mut pasted);
        if pasted.is_empty() {
            return nodes.to_vec();
        }
        // What is selected makes way.
        let mut room = Letters::new();
        count(&self.selected(), &mut room);
        let comes_back = |id: &str| {
            let missing = self.missing.get(id).copied().unwrap_or(0);
            let room = room.get(id).copied().unwrap_or(0);
            pasted.get(id).is_some_and(|all| *all <= missing + room)
        };
        without_comments(nodes, &|id| !comes_back(id))
    }
}

pub(super) fn is_on(nodes: &[Node], id: &str) -> bool {
    let on_line = |line: &Line| {
        let mut ids = line.spans.iter().flat_map(|span| &span.marks.comments);
        let mut media = line.atoms.iter().filter_map(|atom| match &atom.inline {
            Inline::Media(it) => Some(&it.comments),
            _ => None,
        });
        ids.any(|it| it == id) || media.any(|ids| ids.iter().any(|it| it == id))
    };
    nodes.iter().any(|node| match node {
        Node::Text(it) => on_line(&it.line),
        Node::Holder(it) => is_on(&it.children, id),
        Node::Whole(it) => {
            let mut letters = Letters::new();
            count_raw(&it.raw, &mut letters);
            letters.contains_key(id)
        }
    })
}

fn count(nodes: &[Node], out: &mut Letters) {
    for node in nodes {
        match node {
            Node::Text(it) => {
                for span in &it.line.spans {
                    for id in &span.marks.comments {
                        *out.entry(id.clone()).or_default() += span.range.len();
                    }
                }
                for atom in &it.line.atoms {
                    if let Inline::Media(media) = &atom.inline {
                        for id in &media.comments {
                            *out.entry(id.clone()).or_default() += 1;
                        }
                    }
                }
            }
            Node::Holder(it) => count(&it.children, out),
            Node::Whole(it) => count_raw(&it.raw, out),
        }
    }
}

fn count_raw(node: &Value, out: &mut Letters) {
    let marks = node["marks"].as_array().map_or(&[][..], Vec::as_slice);
    for id in adf::marks_of(marks).comments {
        *out.entry(id).or_default() += node["text"].as_str().map_or(1, str::len);
    }
    for child in adf::content(node) {
        count_raw(child, out);
    }
}

/// Blocks without the marks of some comments. What has none stays shared.
pub(super) fn without_comments(nodes: &[Node], gone: &dyn Fn(&str) -> bool) -> Vec<Node> {
    let without = |node: &Node| match node {
        Node::Text(it) => match it.line.without_comments(gone) {
            Some(line) => {
                let mut it = it.clone();
                change(&mut it).line = line;
                Node::Text(it)
            }
            None => node.clone(),
        },
        Node::Holder(it) => {
            let mut it = it.clone();
            let children = without_comments(&it.children, gone);
            put(&mut it, children);
            Node::Holder(it)
        }
        Node::Whole(it) => {
            let mut raw = it.raw.clone();
            match clean(&mut raw, gone) {
                true => Node::Whole(
                    WholeNode {
                        raw,
                        ..WholeNode::clone(it)
                    }
                    .into(),
                ),
                false => node.clone(),
            }
        }
    };
    nodes.iter().map(without).collect()
}

/// Takes marks off a node and what is in it. Says whether there were any.
pub(super) fn clean(node: &mut Value, gone: &dyn Fn(&str) -> bool) -> bool {
    let mut found = false;
    if let Some(marks) = node.get_mut("marks").and_then(Value::as_array_mut) {
        let all = marks.len();
        marks.retain(|mark| !is_gone(mark, gone));
        found = marks.len() < all;
        if found && marks.is_empty() {
            node.as_object_mut().map(|node| node.remove("marks"));
        }
    }
    if let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in content {
            found |= clean(child, gone);
        }
    }
    found
}

/// Whether this is the mark of one of those comments.
pub(super) fn is_gone(mark: &Value, gone: &dyn Fn(&str) -> bool) -> bool {
    adf::kind(mark) == "annotation" && gone(mark["attrs"]["id"].as_str().unwrap_or_default())
}
