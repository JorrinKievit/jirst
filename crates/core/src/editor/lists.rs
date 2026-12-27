//! Lists: making them, turning them into each other, and nesting.

use std::{ops::Range, sync::Arc};

use super::{
    Editor, TextNode,
    act::lists_in,
    line::Line,
    tree::{Holder, HolderNode, Node, Path, Place, TextKind, change, fit},
};

/// As deep as Jira's own editor goes.
pub(super) const MAX_DEPTH: usize = 6;

impl Editor {
    /// How many lists something is in.
    pub(super) fn lists_around(&self, path: &[usize]) -> usize {
        let parents = (1..path.len()).map(|depth| self.node(&path[..depth]));
        let lists = parents.filter(|node| {
            let kind = node.and_then(Node::kind);
            kind.is_some_and(Holder::is_list)
        });
        lists.count()
    }

    /// The innermost list that the whole selection is in, and which of its children.
    fn list(&self) -> Option<(Path, Range<usize>)> {
        let [(from, _), (to, _)] = self.ends()?;
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let depths = (1..=common.min(from.len() - 1)).rev();
        let is_list = |depth: &usize| {
            let kind = self.node(&from[..*depth]).and_then(Node::kind);
            kind.is_some_and(Holder::is_list)
        };
        let depth = depths.into_iter().find(is_list)?;
        Some((from[..depth].to_vec(), from[depth]..to[depth] + 1))
    }

    /// With the tasks that belong to the last one.
    fn with_nested(&self, list: &[usize], mut range: Range<usize>) -> Range<usize> {
        let children = self.children(list);
        let nested = |i: usize| matches!(children.get(i), Some(Node::Holder(it)) if it.kind == Holder::Tasks);
        while nested(range.end) {
            range.end += 1;
        }
        range
    }

    pub(super) fn indent_items(&mut self) {
        if self.indent_code(true) {
            return;
        }
        let (selection, marks) = (self.selection, self.next_marks.clone());
        for (i, key) in self.selected_items().into_iter().enumerate() {
            self.put_caret(key, 0);
            // When the first one can't, the others stay with it.
            if !self.indent_item() && i == 0 {
                break;
            }
        }
        (self.selection, self.next_marks) = (selection, marks);
    }

    pub(super) fn outdent(&mut self) {
        if self.indent_code(false) {
            return;
        }
        let (selection, marks) = (self.selection, self.next_marks.clone());
        for key in self.selected_items() {
            self.put_caret(key, 0);
            self.outdent_item();
        }
        (self.selection, self.next_marks) = (selection, marks);
    }

    /// A text in each selected item. Those below another selected one go along with it.
    fn selected_items(&self) -> Vec<u64> {
        let mut items: Vec<(Path, Range<usize>)> = Vec::new();
        let mut keys = Vec::new();
        for (path, _) in self.covered() {
            let is_list = |depth: &usize| {
                let kind = self.node(&path[..*depth]).and_then(Node::kind);
                kind.is_some_and(Holder::is_list)
            };
            let Some(depth) = (1..path.len()).rev().find(is_list) else {
                continue;
            };
            let below = items
                .iter()
                .any(|(list, range)| path.starts_with(list) && range.contains(&path[list.len()]));
            if below {
                continue;
            }
            let range = path[depth]..path[depth] + 1;
            items.push((
                path[..depth].to_vec(),
                self.with_nested(&path[..depth], range),
            ));
            keys.extend(self.node(&path).map(Node::key));
        }
        keys
    }

    /// The item with the caret, one level deeper. Says whether that was possible.
    fn indent_item(&mut self) -> bool {
        let Some((list, range)) = self.list() else {
            return false;
        };
        let range = self.with_nested(&list, range);
        let Some(holder) = self.holder_at(&list) else {
            return false;
        };
        let kind = holder.kind.clone();
        if range.start == 0 || kind == Holder::Decisions {
            return false;
        }
        let moved = &holder.children[range.clone()];
        // In a list of tasks, a nested one is already a list of its own.
        let nested = moved.iter().map(lists_in).max().unwrap_or(0);
        if self.lists_around(&list) + 2 + nested > MAX_DEPTH {
            return false;
        }
        let mut new = holder.like(moved.to_vec());
        if let Holder::Numbers { .. } = kind {
            new.set_kind(Holder::Numbers { first: 1 });
        }
        let Some(items) = self.children_mut(&list) else {
            return false;
        };
        let moved: Vec<_> = items.drain(range.clone()).collect();
        if kind == Holder::Tasks {
            // Lists of nested tasks after each other become one when the act is done.
            items.insert(range.start, Node::Holder(new.into()));
            return true;
        }
        let Some(Node::Holder(item)) = items.get_mut(range.start - 1) else {
            return false;
        };
        let item = Arc::make_mut(item);
        match item.children.last_mut() {
            Some(Node::Holder(last)) if same_list(&last.kind, &kind) => {
                Arc::make_mut(last).children.extend(moved);
            }
            _ => item.children.push(Node::Holder(new.into())),
        }
        true
    }

    fn outdent_item(&mut self) {
        let Some((list, range)) = self.list() else {
            return;
        };
        let Some((index, parent)) = list.split_last() else {
            return;
        };
        let Some(holder) = self.holder_at(&list).cloned() else {
            return;
        };
        let around = self.node(parent).and_then(Node::kind).cloned();
        let is_text = matches!(holder.kind, Holder::Tasks | Holder::Decisions);
        let nested = if is_text { Holder::Tasks } else { Holder::Item };
        if around != Some(nested) {
            return self.leave_list(&list, range);
        }
        let range = if is_text {
            self.with_nested(&list, range)
        } else {
            range
        };
        let mut before = holder.clone();
        let after = before.children.split_off(range.end);
        let mut moved = before.children.split_off(range.start);
        if is_text {
            let mut nodes = vec![Node::Holder(before.into())];
            nodes.append(&mut moved);
            if !after.is_empty() {
                nodes.push(Node::Holder(holder.like(after).into()));
            }
            nodes.retain(|node| !is_empty(node));
            if let Some(children) = self.children_mut(parent) {
                children.splice(*index..=*index, nodes);
            }
            return;
        }
        // What comes after the moved items stays below them, so the order of the text is the same.
        let Some(item) = self.children_mut(parent) else {
            return;
        };
        let rest = item.split_off(index + 1);
        item.pop();
        if !before.children.is_empty() {
            item.push(Node::Holder(before.into()));
        }
        if let Some(Node::Holder(last)) = moved.last_mut() {
            let last = Arc::make_mut(last);
            if !after.is_empty() {
                let mut after = holder.like(after);
                after.count_on(&holder.kind, range.start);
                last.children.push(Node::Holder(after.into()));
            }
            last.children.extend(rest);
        }
        if let Some((item, outer)) = parent.split_last()
            && let Some(items) = self.children_mut(outer)
        {
            items.splice(item + 1..item + 1, moved);
        }
    }

    /// Takes items out of a list that isn't in another one.
    fn leave_list(&mut self, list: &[usize], range: Range<usize>) {
        let Some((index, parent)) = list.split_last() else {
            return;
        };
        let (Some(place), Some(holder)) = (self.place(parent), self.holder_at(list)) else {
            return;
        };
        let mut before = holder.clone();
        let after = before.children.split_off(range.end);
        let mut moved = Vec::new();
        for item in before.children.split_off(range.start) {
            match item {
                Node::Holder(it) if it.kind == Holder::Item => moved.extend(it.children.clone()),
                item => moved.push(item),
            }
        }
        let mut after = holder.like(after);
        after.count_on(&holder.kind, range.start);
        let mut left = Vec::new();
        let mut nodes = vec![Node::Holder(before.into())];
        nodes.extend(fit(moved, place, &mut left));
        nodes.push(Node::Holder(after.into()));
        nodes.retain(|node| !is_empty(node));
        if left.is_empty()
            && let Some(children) = self.children_mut(parent)
        {
            children.splice(*index..=*index, nodes);
        }
    }

    /// Makes a list of the selected blocks, changes the list they are in, or takes them out of it
    /// when it's this kind already.
    pub(super) fn make_list(&mut self, kind: &Holder) {
        if let Some((list, _)) = self.list() {
            let Some(holder) = self.holder_at(&list) else {
                return;
            };
            if same_list(&holder.kind, kind) {
                return self.leave_lists();
            }
            let place = list.split_last().and_then(|(_, parent)| self.place(parent));
            // Nested tasks are in a list, and change with the one around them.
            let mut list = list;
            let mut place = place;
            while place.is_none() && list.len() > 1 {
                list.pop();
                place = self.place(&list[..list.len() - 1]);
            }
            let Some(changed) = self.holder_at(&list).and_then(|it| list_into(it, kind)) else {
                return;
            };
            if place.is_some_and(|place| place.takes(changed_name(kind)))
                && let Some((last, parent)) = list.split_last()
                && let Some(children) = self.children_mut(parent)
            {
                children[*last] = Node::Holder(changed.into());
            }
            return;
        }
        let Some((parent, range)) = self.blocks() else {
            return;
        };
        if !self
            .place(&parent)
            .is_some_and(|place| place.takes(changed_name(kind)))
        {
            return;
        }
        let nodes = self.children(&parent)[range.clone()].to_vec();
        // The list right before it goes on.
        let before = range.start.checked_sub(1);
        let before = before.and_then(|i| self.children(&parent).get(i));
        let before = before.filter(|node| node.kind().is_some_and(|it| goes_on(it, node, kind)));
        let start = range.start - usize::from(before.is_some());
        let out = as_list(before.cloned(), nodes, kind);
        if let Some(children) = self.children_mut(&parent) {
            children.splice(start..range.end, out);
        }
    }

    /// Takes the selected items out of every list they are in.
    pub(super) fn leave_lists(&mut self) {
        let (selection, marks) = (self.selection, self.next_marks.clone());
        let texts = self.covered().into_iter();
        let keys: Vec<_> = texts
            .filter_map(|(path, _)| self.node(&path).map(Node::key))
            .collect();
        for key in keys {
            self.put_caret(key, 0);
            // Far more than the levels in any list that people make.
            for _ in 0..64 {
                if self.list().is_none() {
                    break;
                }
                self.outdent_item();
            }
        }
        (self.selection, self.next_marks) = (selection, marks);
    }

    /// Two spaces at the start of each selected line of code. `false` when this isn't code.
    fn indent_code(&mut self, more: bool) -> bool {
        const TAB: &str = "  ";
        let [anchor, head] = [self.selection.anchor, self.selection.head];
        let Some(path) = self.path(head.text) else {
            return false;
        };
        let Some(code) = self.text_at(&path).filter(|it| it.is_code()) else {
            return false;
        };
        if anchor.text != head.text {
            return false;
        }
        let text = code.line.text.clone();
        let (from, to) = (anchor.at.min(head.at), anchor.at.max(head.at));
        if more && from == to {
            self.put_line(Line::plain(TAB));
            return true;
        }
        let first = text[..from].rfind('\n').map_or(0, |i| i + 1);
        let mut out = text[..first].to_owned();
        let mut spots = [anchor, head];
        let mut start = first;
        for line in text[first..].split_inclusive('\n') {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let selected = start == first || start < to;
            let less = if more || !selected {
                0
            } else {
                spaces.min(TAB.len())
            };
            for (spot, old) in spots.iter_mut().zip([anchor, head]) {
                if selected && more && old.at > start {
                    spot.at += TAB.len();
                } else if old.at > start {
                    spot.at -= less.min(old.at - start);
                }
            }
            if selected && more {
                out.push_str(TAB);
            }
            out.push_str(&line[less..]);
            start += line.len();
        }
        if let Some(code) = self.text_mut(&path) {
            code.line = Line::plain(out);
        }
        [self.selection.anchor, self.selection.head] = spots;
        true
    }
}

fn is_empty(node: &Node) -> bool {
    matches!(node, Node::Holder(it) if it.children.is_empty())
}

pub(super) fn same_list(a: &Holder, b: &Holder) -> bool {
    a.is_list() && std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Whether a new list belongs to the one before it.
fn goes_on(before: &Holder, node: &Node, new: &Holder) -> bool {
    match (before, new) {
        (Holder::Numbers { first }, Holder::Numbers { first: next }) => {
            *next == first.saturating_add(node.children().len() as u64)
        }
        _ => same_list(before, new),
    }
}

pub(super) fn changed_name(kind: &Holder) -> &'static str {
    match kind {
        Holder::Bullets => "bulletList",
        Holder::Numbers { .. } => "orderedList",
        Holder::Tasks => "taskList",
        _ => "decisionList",
    }
}

/// Blocks as items of lists, behind a list that goes on. What can't be an item stays between them.
pub(super) fn as_list(before: Option<Node>, nodes: Vec<Node>, kind: &Holder) -> Vec<Node> {
    let mut out: Vec<Node> = before.into_iter().collect();
    for node in nodes {
        let items = match &node {
            Node::Text(_) => to_items(&node, kind),
            Node::Holder(it) if it.kind.is_list() => list_into(it, kind).map(|list| list.children),
            _ => None,
        };
        let Some(items) = items else {
            out.push(node);
            continue;
        };
        match out.last_mut() {
            Some(Node::Holder(last)) if same_list(&last.kind, kind) => {
                Arc::make_mut(last).children.extend(items);
            }
            _ => out.push(Node::holder(kind.clone(), items)),
        }
    }
    out
}

/// A block of text as items of a list.
fn to_items(node: &Node, kind: &Holder) -> Option<Vec<Node>> {
    if let Holder::Tasks | Holder::Decisions = kind {
        let Node::Text(it) = node else {
            return None;
        };
        return Some(vec![to_text(it.clone(), kind)]);
    }
    let mut left = Vec::new();
    let blocks = fit(vec![node.clone()], Place::Item, &mut left);
    left.is_empty()
        .then(|| vec![Node::holder(Holder::Item, blocks)])
}

fn to_text(mut text: Arc<TextNode>, list: &Holder) -> Node {
    change(&mut text).set_kind(match list {
        Holder::Tasks => TextKind::Task { done: false },
        _ => TextKind::Decision,
    });
    Node::Text(text)
}

/// A list as one of another kind, or `None` when something would get lost.
pub(super) fn list_into(list: &HolderNode, kind: &Holder) -> Option<HolderNode> {
    let is_text = |kind: &Holder| matches!(kind, Holder::Tasks | Holder::Decisions);
    let mut out = list.clone();
    if !is_text(&list.kind) && !is_text(kind) {
        out.set_kind(kind.clone());
        return Some(out);
    }
    let mut items: Vec<Node> = Vec::new();
    for child in &list.children {
        match child {
            // Tasks have the nested ones after them, and other lists have them inside the item.
            Node::Holder(it) if it.kind == Holder::Tasks => {
                let nested = list_into(it, kind)?;
                match items.last_mut() {
                    _ if *kind == Holder::Decisions => items.extend(nested.children),
                    Some(Node::Holder(item)) => {
                        let nested = Node::Holder(nested.into());
                        Arc::make_mut(item).children.push(nested);
                    }
                    _ => items.extend(nested.children),
                }
            }
            Node::Holder(item) => {
                let mut nested = false;
                // Lines after each other are one task. One below a nested list is the next task.
                let mut text: Option<Arc<TextNode>> = None;
                for block in &item.children {
                    match block {
                        Node::Text(it) => match &mut text {
                            Some(text) if !nested => {
                                let line = &mut change(text).line;
                                line.push(Line::plain("\n"));
                                line.push(it.line.clone());
                            }
                            text => {
                                items.extend(text.take().map(|it| to_text(it, kind)));
                                *text = Some(it.clone());
                                nested = false;
                            }
                        },
                        Node::Holder(it) => {
                            items.extend(text.take().map(|it| to_text(it, kind)));
                            let list = list_into(it, kind)?;
                            if *kind == Holder::Tasks && !items.is_empty() {
                                items.push(Node::Holder(list.into()));
                            } else {
                                items.extend(list.children);
                            }
                            nested = true;
                        }
                        Node::Whole(_) => return None,
                    }
                }
                items.extend(text.map(|it| to_text(it, kind)));
            }
            node => items.extend(to_items(node, kind)?),
        }
    }
    out.children = items;
    out.set_kind(kind.clone());
    Some(out)
}
