//! Undo and redo. A step holds only the blocks it replaced.

use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    Act, Editor, Selection, Spot,
    tree::{self, Holder, HolderNode, Node},
};

const STEPS: usize = 1000;
/// Someone who stops typing for this long starts a new step.
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// Whether the last step can still grow.
    open: bool,
    /// Where typing would go on, and since when.
    typing: Option<(Spot, Instant)>,
}

struct Step {
    /// The first block of the document that changed.
    at: usize,
    old: Vec<Node>,
    new: Vec<Node>,
    before: Selection,
    after: Selection,
}

impl Step {
    fn undo(&self, nodes: &mut Vec<Node>) {
        nodes.splice(self.at..self.at + self.new.len(), self.old.iter().cloned());
    }
}

/// How many blocks at the start and at the end are the same.
pub(super) fn equal_ends(a: &[Node], b: &[Node]) -> (usize, usize) {
    let same = |(a, b): &(&Node, &Node)| a.is(b);
    let start = a.iter().zip(b).take_while(same).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(same).count();
    (start, end)
}

/// Whether nobody would see a difference.
pub(super) fn same_text(a: &[Node], b: &[Node]) -> bool {
    let same = |(a, b): (&Node, &Node)| match (a, b) {
        (Node::Text(a), Node::Text(b)) => a.is_same(b),
        (Node::Holder(a), Node::Holder(b)) => a.is_same(b) && same_text(&a.children, &b.children),
        _ => a.is(b),
    };
    a.len() == b.len() && a.iter().zip(b).all(same)
}

impl History {
    pub(super) fn typed(&mut self, spot: Spot, now: Instant) {
        self.typing = Some((spot, now));
    }

    pub(super) fn steps(&self) -> usize {
        self.undo.len()
    }
}

impl Editor {
    /// Whether this belongs to the same step as the letter before it.
    pub(super) fn goes_on_typing(&self, act: &Act, now: Instant) -> bool {
        let (Act::Type(text), Some((spot, last))) = (act, self.history.typing) else {
            return false;
        };
        let here = self.selection.anchor == spot && self.selection.head == spot;
        let before = self.text_with(spot.text);
        let before = before.and_then(|it| it.line.text.get(..spot.at)?.chars().next_back());
        let is_space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let new_word = is_space(before) && !is_space(text.chars().next());
        here && !new_word && now.saturating_duration_since(last) <= PAUSE
    }

    /// Remembers what changed since `before`. `merge`: as part of the last step.
    pub(super) fn record(&mut self, before: (Vec<Node>, Selection), merge: bool) {
        let (mut old, mut selection) = before;
        self.history.typing = None;
        let open = std::mem::take(&mut self.history.open);
        if merge
            && open
            && let Some(step) = self.history.undo.pop_back()
        {
            step.undo(&mut old);
            selection = step.before;
        }
        let (start, end) = equal_ends(&old, &self.nodes);
        if start == old.len() && start == self.nodes.len() {
            return;
        }
        let end_new = self.nodes.len() - end;
        if same_text(&old[start..old.len() - end], &self.nodes[start..end_new]) {
            // Nothing really changed, such as an input method that gave up.
            self.nodes = old;
            return;
        }
        self.history.undo.push_back(Step {
            at: start,
            old: old[start..old.len() - end].to_vec(),
            new: self.nodes[start..end_new].to_vec(),
            before: selection,
            after: self.selection,
        });
        if self.history.undo.len() > STEPS {
            self.history.undo.pop_front();
        }
        self.history.redo.clear();
        self.history.open = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// `false` when there was nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.history.undo.pop_back() else {
            return false;
        };
        let before = self.nodes.clone();
        step.undo(&mut self.nodes);
        self.note_comments(&before);
        self.after_step(step.before);
        self.history.redo.push(step);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.history.redo.pop() else {
            return false;
        };
        let before = self.nodes.clone();
        let old = step.at..step.at + step.old.len();
        self.nodes.splice(old, step.new.iter().cloned());
        self.note_comments(&before);
        self.after_step(step.after);
        self.history.undo.push_back(step);
        true
    }

    #[cfg(test)]
    pub(super) fn history_len(&self) -> usize {
        self.history.undo.len()
    }

    fn after_step(&mut self, selection: Selection) {
        self.selection = selection;
        self.composing = None;
        self.next_marks = None;
        self.history.typing = None;
        self.history.open = false;
    }

    /// Cleans up after an act, where something changed: what has nothing in it any more goes away,
    /// and there is always a place to type.
    pub(super) fn settle(&mut self, before: &[Node]) {
        let (start, end) = equal_ends(before, &self.nodes);
        let changed = start..self.nodes.len() - end;
        let changed: Vec<_> = self.nodes.splice(changed, []).collect();
        // Tasks that were nested in an odd way already stay like that.
        let mut odd = Vec::new();
        before[start..before.len() - end]
            .iter()
            .for_each(|node| add_odd(node, &mut odd));
        let settled: Vec<_> = changed
            .into_iter()
            .filter_map(|node| settled(node, &odd))
            .collect();
        self.nodes.splice(start..start, settled);
        if tree::end_leaf(&self.nodes, false).is_none() {
            self.nodes.push(Node::blank());
        }
        self.selection = Selection {
            anchor: self.fix(self.selection.anchor),
            head: self.fix(self.selection.head),
        };
        self.note_comments(before);
    }
}

/// What is odd about a list of tasks: whether it starts with tasks that don't belong to one, and
/// whether it has two lists of nested tasks after each other.
type Odd = [bool; 2];

fn odd_in(node: &HolderNode) -> Odd {
    let tasks = |node: &Node| node.kind() == Some(&Holder::Tasks);
    let (is_list, all) = (node.kind == Holder::Tasks, &node.children);
    [
        is_list && all.first().is_some_and(tasks),
        is_list && all.windows(2).any(|two| two.iter().all(tasks)),
    ]
}

/// What was odd about a list before the act.
fn odd_before(node: &HolderNode, odd: &[(u64, Odd)]) -> Odd {
    let it = odd.iter().find(|(key, _)| *key == node.key);
    it.map_or([false; 2], |(_, odd)| *odd)
}

fn add_odd(node: &Node, out: &mut Vec<(u64, Odd)>) {
    if let Node::Holder(it) = node {
        let odd = odd_in(it);
        out.extend((odd != [false; 2]).then_some((it.key, odd)));
        it.children.iter().for_each(|child| add_odd(child, out));
    }
}

/// Whether nothing has to be done about a block, so it can stay shared with older versions.
fn is_settled(node: &Node, odd: &[(u64, Odd)]) -> bool {
    let Node::Holder(it) = node else {
        return true;
    };
    let filled = match it.kind {
        Holder::Row => true,
        Holder::Table => it.children.iter().any(|row| !row.children().is_empty()),
        _ => !it.children.is_empty(),
    };
    filled
        && (odd_in(it).iter().zip(odd_before(it, odd))).all(|(now, before)| !now || before)
        && it.children.iter().all(|child| is_settled(child, odd))
}

fn settled(node: Node, odd: &[(u64, Odd)]) -> Option<Node> {
    if is_settled(&node, odd) {
        return Some(node);
    }
    let Node::Holder(mut it) = node else {
        return Some(node);
    };
    let holder = Arc::make_mut(&mut it);
    let children = std::mem::take(&mut holder.children);
    holder.children = children
        .into_iter()
        .filter_map(|child| settled(child, odd))
        .collect();
    match &holder.kind {
        Holder::Cell { .. } | Holder::Column { .. } | Holder::Macro(_)
            if holder.children.is_empty() =>
        {
            holder.children.push(Node::blank());
        }
        // Someone wrote that title.
        Holder::Expand { title } if holder.children.is_empty() && !title.is_empty() => {
            holder.children.push(Node::blank());
        }
        Holder::Table if holder.children.iter().all(|row| row.children().is_empty()) => {
            return None;
        }
        Holder::Tasks => {
            let [starts, twice] = odd_before(holder, odd);
            // Tasks that lost the one they belonged to move up.
            while !starts && let Some(Node::Holder(first)) = holder.children.first() {
                let first = first.children.clone();
                holder.children.splice(0..1, first);
            }
            if !twice {
                holder.children = join_tasks(std::mem::take(&mut holder.children));
            }
        }
        _ => {}
    }
    let filled = !holder.children.is_empty() || holder.kind == Holder::Row;
    filled.then_some(Node::Holder(it))
}

/// Two lists of nested tasks after each other are one.
fn join_tasks(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for node in nodes {
        match (out.last_mut(), node) {
            (Some(Node::Holder(last)), Node::Holder(it)) => {
                Arc::make_mut(last).children.extend(it.children.clone());
            }
            (_, node) => out.push(node),
        }
    }
    out
}
