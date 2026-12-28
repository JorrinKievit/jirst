//! What each act does to the document.

use std::ops::Range;

use serde_json::{Value, json};

use super::{
    Act, By, Editor, Mark, NewBlock, Selection, Spot,
    comments::without_comments,
    line::{ATOM, Line, MarkList},
    lists::MAX_DEPTH,
    tree::{self, Holder, Node, Path, Place, TextKind, TextNode, fit, has_macro, keeps_all},
};
use crate::adf::{self, Inline, Marks};

impl Editor {
    pub(super) fn apply(&mut self, act: Act) {
        // Someone who clicks in columns and types wants to change a word, not lose them all. What
        // isn't a letter comes below them.
        if self.is_on_whole_text() {
            match act {
                Act::Type(_) | Act::Compose { .. } | Act::LineBreak => return,
                Act::Enter
                | Act::Paste(_)
                | Act::PastePlain(_)
                | Act::Insert(_)
                | Act::InsertBlock(_) => self.put_caret(self.selection.head.text, 1),
                _ => {}
            }
        }
        match act {
            Act::Type(text) => self.type_text(&text),
            Act::Compose { text, replaces } => self.compose(&text, replaces),
            Act::Enter => self.enter(),
            Act::LineBreak => {
                self.type_text("\n");
            }
            Act::Back(by) => self.delete_by(by, false),
            Act::Forward(by) => self.delete_by(by, true),
            Act::Mark(mark) => self.mark(&mark),
            Act::Link(url) => self.link(url.as_deref()),
            Act::Kind(kind) => self.set_kind(&kind),
            Act::Wrap(holder) => self.wrap(holder),
            Act::Indent => self.indent_items(),
            Act::Outdent => self.outdent(),
            Act::ClearFormatting => self.clear_formatting(),
            Act::Insert(inline) => self.insert(inline),
            Act::Change(at, inline) => self.change_inline(at, &inline),
            Act::InsertBlock(block) => self.insert_block(block),
            Act::Paste(nodes) => {
                let nodes = self.with_own_comments(&nodes);
                self.paste(nodes);
            }
            Act::PastePlain(text) => self.paste_plain(&text),
            Act::Check(key) => {
                if let Some(path) = self.path(key)
                    && let Some(TextKind::Task { done }) = self.text_at(&path).map(|it| &it.kind)
                {
                    let done = !done;
                    if let Some(task) = self.text_mut(&path) {
                        task.set_kind(TextKind::Task { done });
                    }
                }
            }
            Act::Title(key, title) => {
                if let Some(path) = self.path(key)
                    && let Some(Holder::Expand { .. }) = self.holder_at(&path).map(|it| &it.kind)
                    && let Some(expand) = self.holder_mut(&path)
                {
                    expand.set_kind(Holder::Expand { title });
                }
            }
            Act::Table(act) => {
                let before = (self.nodes.clone(), self.selection);
                if self.change_table(act).is_err() {
                    (self.nodes, self.selection) = before;
                }
            }
            Act::Unsync { node, content } => self.unsync(node, &content),
            Act::Remove(key) => {
                let path = self.path(key);
                // Rows and columns go with `TableAct` or `remove_column`, so what they are in keeps
                // its shape.
                if let Some(path) = path.filter(|path| {
                    let kind = self.node(path).and_then(Node::kind);
                    !matches!(
                        kind,
                        Some(Holder::Row | Holder::Cell { .. } | Holder::Column { .. })
                    )
                }) {
                    self.remove_block(&path);
                }
            }
            Act::Leave { below } => self.leave(below),
        }
    }

    /// One block is selected that is one piece, but has text in it.
    fn is_on_whole_text(&self) -> bool {
        let Some([(from, start), (to, end)]) = self.ends() else {
            return false;
        };
        from == to
            && start != end
            && matches!(self.node(&from), Some(Node::Whole(it)) if it.has_text())
    }

    // Typing and removing.

    /// Removes the selection. After this, the caret is where it started.
    pub(super) fn delete_selection(&mut self) {
        if let Some(cells) = self.selected_cells() {
            let cells = cells.cells();
            for path in &cells {
                if let Some(node) = tree::node_at_mut(&mut self.nodes, path) {
                    empty_cells(node);
                }
            }
            if let Some(first) = cells.first() {
                self.put_caret_at(&[&first[..], &[0]].concat(), false);
            }
            return;
        }
        let Some([(from, start), (to, end)]) = self.ends() else {
            return;
        };
        if from == to {
            if start == end {
                return;
            }
            let key = self.node(&from).map_or(0, Node::key);
            match self.text_mut(&from) {
                Some(text) => {
                    text.line.splice(start..end, Line::default());
                    self.put_caret(key, start);
                }
                None => self.replace_whole(&from),
            }
            return;
        }
        let keys = [&from, &to].map(|path| self.node(path).map_or(0, Node::key));
        let length = self.node(&to).map_or(0, super::len);
        // The ends stay for now, each with only what isn't selected.
        let is_text = [&from, &to].map(|path| self.text_at(path).is_some());
        if let Some(text) = self.text_mut(&from) {
            text.line = text.line.slice(0..start);
        }
        if let Some(text) = self.text_mut(&to) {
            text.line = text.line.slice(end..text.line.text.len());
        }
        let whole = end == length;
        let gone = whole.then(|| self.block_ending_at(&from, &to)).flatten();
        cut(&mut self.nodes, Some(&from), Some(&to));
        self.put_caret(keys[0], start);
        if let Some(path) = gone.and_then(|key| self.path(key)) {
            self.take(&path);
            if !is_text[0] && start == 0 {
                self.replace_whole(&from);
            }
            return;
        }
        if !is_text[1]
            && end == 1
            && let Some(path) = self.path(keys[1])
        {
            self.take(&path);
        }
        if !is_text[0] && start == 0 {
            if let (Some(a), Some(b)) = (self.path(keys[0]), self.path(keys[1])) {
                if is_text[1] && self.wall_around(&a) == self.wall_around(&b) {
                    self.take(&a);
                    self.put_caret(keys[1], 0);
                } else {
                    self.replace_whole(&a);
                }
            } else if let Some(path) = self.path(keys[0]) {
                self.replace_whole(&path);
            }
            return;
        }
        self.join(keys[0], keys[1]);
    }

    /// The outer expand, macro or layout that is selected as a whole: from before it up to the end
    /// of its last text.
    fn block_ending_at(&self, from: &[usize], to: &[usize]) -> Option<u64> {
        let is_whole = |path: &&[usize]| {
            matches!(self.node(path), Some(Node::Holder(it))
                if matches!(it.kind, Holder::Expand { .. } | Holder::Macro(_) | Holder::Layout)
                    && !from.starts_with(path)
                    && tree::end_leaf(&it.children, true).as_deref() == Some(&to[path.len()..]))
        };
        let mut parents = (1..to.len()).map(|depth| &to[..depth]);
        parents
            .find(is_whole)
            .and_then(|path| self.node(path))
            .map(Node::key)
    }

    /// Puts a blank paragraph where something was that is one piece.
    fn replace_whole(&mut self, path: &[usize]) {
        let blank = Node::blank();
        let key = blank.key();
        if let Some(node) = tree::node_at_mut(&mut self.nodes, path) {
            *node = blank;
        }
        self.put_caret(key, 0);
    }

    /// Takes a node out. What is left empty goes away when the act is done.
    pub(super) fn take(&mut self, path: &[usize]) -> Option<Node> {
        let (last, parent) = path.split_last()?;
        let children = self.children_mut(parent)?;
        (*last < children.len()).then(|| children.remove(*last))
    }

    /// The path of the table cell, column or macro that something is in. Text doesn't join the
    /// text outside it.
    pub(super) fn wall_around(&self, path: &[usize]) -> Option<Path> {
        let parents = (1..path.len()).rev().map(|depth| &path[..depth]);
        let is_wall = |path: &&[usize]| {
            matches!(
                self.node(path).and_then(Node::kind),
                Some(Holder::Cell { .. } | Holder::Column { .. } | Holder::Macro(_))
            )
        };
        parents.into_iter().find(is_wall).map(<[usize]>::to_vec)
    }

    /// Adds the second text to the end of the first, unless there is a wall between them.
    /// Says whether it did.
    pub(super) fn join(&mut self, first: u64, second: u64) -> bool {
        let (Some(a), Some(b)) = (self.path(first), self.path(second)) else {
            return false;
        };
        if a == b || self.wall_around(&a) != self.wall_around(&b) {
            return false;
        }
        let (Some(to), Some(from)) = (self.text_at(&a), self.text_at(&b)) else {
            return false;
        };
        let line = if to.is_code() {
            match from.line.to_code() {
                Some(line) => line,
                None => return false,
            }
        } else {
            from.line.clone()
        };
        if let Some(to) = self.text_mut(&a) {
            to.line.push(line);
        }
        // What else is in the list item goes along, such as the list below it.
        let (item, rest) = (&b[..b.len() - 1], b[b.len() - 1] + 1);
        let is_item = self.node(item).and_then(Node::kind) == Some(&Holder::Item);
        if is_item && b[b.len() - 1] == 0 && self.children(item).len() > 1 {
            let parent = &a[..a.len() - 1];
            let below = self.children(item)[rest..].to_vec();
            let takes = self
                .place(parent)
                .is_some_and(|place| below.iter().all(|node| place.takes(node.name())));
            let depth = self.lists_around(&a) + below.iter().map(lists_in).max().unwrap_or(0);
            if !takes || depth > MAX_DEPTH {
                if let Some(text) = self.text_mut(&b) {
                    text.line = Line::default();
                }
                return true;
            }
            self.take(item);
            let at = a[a.len() - 1] + 1;
            if let Some(children) = self.children_mut(&a[..a.len() - 1]) {
                children.splice(at..at, below);
            }
            return true;
        }
        self.take(&b);
        true
    }

    fn delete_by(&mut self, by: By, forward: bool) {
        if self.selection.anchor != self.selection.head {
            return self.delete_selection();
        }
        let here = self.selection.head;
        let Some(path) = self.path(here.text) else {
            return;
        };
        let Some(text) = self.text_at(&path) else {
            // Next to a block that is one piece: the first press selects it, the next removes it.
            let inside = here.at == if forward { 0 } else { 1 };
            if inside {
                self.select_whole(here.text);
            } else {
                self.selection.head = self.step(here, By::Letter, forward);
                self.selection.anchor = self.selection.head;
            }
            return;
        };
        let edge = if forward { text.line.text.len() } else { 0 };
        if here.at != edge {
            let mut to = self.step(here, by, forward);
            if to == here {
                // At a line break.
                to = self.step(here, By::Letter, forward);
            }
            let range = here.at.min(to.at)..here.at.max(to.at);
            if let Some(text) = self.text_mut(&path) {
                text.line.splice(range.clone(), Line::default());
            }
            self.put_caret(here.text, range.start);
        } else if forward {
            self.delete_at_end(&path);
        } else {
            self.delete_at_start(&path);
        }
    }

    fn select_whole(&mut self, key: u64) {
        self.selection.anchor = Spot { text: key, at: 0 };
        self.selection.head = Spot { text: key, at: 1 };
    }

    /// Backspace at the start of a block.
    fn delete_at_start(&mut self, path: &[usize]) {
        let Some(text) = self.text_at(path) else {
            return;
        };
        let (key, blank) = (text.key, text.line.is_empty());
        match text.kind {
            TextKind::Heading(_) | TextKind::Code { .. } => {
                return self.change_kind(path, &TextKind::Paragraph);
            }
            TextKind::Task { .. } | TextKind::Decision => return self.outdent(),
            TextKind::Paragraph => {}
        }
        let (last, parent) = match path.split_last() {
            Some(it) => it,
            None => return,
        };
        if *last == 0 {
            match self.node(parent).and_then(Node::kind) {
                Some(Holder::Item) => self.outdent(),
                Some(Holder::Quote | Holder::Panel(_)) => self.lift(path),
                // An empty one goes away as a whole.
                Some(Holder::Expand { title })
                    if title.is_empty() && blank && self.children(parent).len() == 1 =>
                {
                    self.replace_whole(parent);
                }
                Some(Holder::Macro(_)) if blank && self.children(parent).len() == 1 => {
                    self.replace_whole(parent);
                }
                Some(Holder::Column { .. }) => {
                    let layout = &parent[..parent.len() - 1];
                    let columns = self.children(layout).iter();
                    if columns.flat_map(Node::children).all(Node::is_blank) {
                        self.replace_whole(layout);
                    }
                }
                _ => {}
            }
            return;
        }
        let Some(before) = tree::next_leaf(&self.nodes, path, false) else {
            return;
        };
        let Some(node) = self.node(&before) else {
            return;
        };
        let before_key = node.key();
        let Node::Text(before_text) = node else {
            return self.select_whole(before_key);
        };
        let end = before_text.line.text.len();
        let previous = [parent, &[last - 1]].concat();
        let closed = |kind: &Holder| {
            matches!(
                kind,
                Holder::Table | Holder::Expand { .. } | Holder::Layout | Holder::Macro(_)
            )
        };
        if self
            .node(&previous)
            .and_then(Node::kind)
            .is_some_and(closed)
        {
            // Into the last cell or column, without its text joining what is there.
            if blank {
                self.take(path);
            }
            self.put_caret(before_key, end);
        } else if self.join(before_key, key) {
            self.put_caret(before_key, end);
        }
    }

    /// Delete at the end of a block.
    fn delete_at_end(&mut self, path: &[usize]) {
        let (Some(text), Some(next)) =
            (self.text_at(path), tree::next_leaf(&self.nodes, path, true))
        else {
            return;
        };
        let (key, at) = (text.key, text.line.text.len());
        let blank = text.line.is_empty() && text.kind == TextKind::Paragraph;
        let alone = path
            .split_last()
            .is_some_and(|(_, parent)| self.children(parent).len() == 1);
        let Some(node) = self.node(&next) else {
            return;
        };
        let next_key = node.key();
        let is_text = matches!(node, Node::Text(_));
        if self.wall_around(path) != self.wall_around(&next) {
            // Out of a cell, or into a table. An empty line above a table can go.
            if blank && !alone && next.len() > path.len() {
                self.take(path);
                self.put_caret(next_key, 0);
            }
        } else if blank {
            self.take(path);
            self.put_caret(next_key, 0);
        } else if !is_text {
            self.select_whole(next_key);
        } else if self.join(key, next_key) {
            self.put_caret(key, at);
        }
    }

    fn remove_block(&mut self, path: &[usize]) {
        let Some((last, parent)) = path.split_last() else {
            return;
        };
        let siblings = self.children(parent).len();
        if siblings == 1 && self.place(parent).is_some() {
            return self.replace_whole(path);
        }
        let before = tree::next_leaf(&self.nodes, path, false);
        let near = match before.filter(|_| *last > 0) {
            Some(before) => Some((before, true)),
            None => tree::next_leaf(&self.nodes, path, true).map(|after| (after, false)),
        };
        if let Some((near, end)) = near {
            self.put_caret_at(&near, end);
        }
        self.take(path);
    }

    /// The path of the text with the caret. Next to a block that is one piece, a blank
    /// paragraph is made first.
    pub(super) fn caret_text(&mut self) -> Option<(Path, usize)> {
        let head = self.selection.head;
        let mut path = self.path(head.text)?;
        if self.text_at(&path).is_some() {
            return Some((path, head.at));
        }
        let blank = Node::blank();
        let key = blank.key();
        *path.last_mut()? += head.at;
        let (last, parent) = path.split_last()?;
        self.children_mut(parent)?.insert(*last, blank);
        self.put_caret(key, 0);
        Some((path, 0))
    }

    /// Puts a part of a line at the caret, over the selection.
    pub(super) fn put_line(&mut self, line: Line) {
        self.delete_selection();
        let Some((path, at)) = self.caret_text() else {
            return;
        };
        let Some(text) = self.text_mut(&path) else {
            return;
        };
        let line = if text.is_code() {
            Line::plain(line.words())
        } else {
            line
        };
        let end = at + line.text.len();
        text.line.splice(at..at, line);
        let key = text.key;
        self.put_caret(key, end);
    }

    fn type_text(&mut self, text: &str) {
        let line = Line::marked(&clean(text), &self.typing_marks());
        if let Some((key, range)) = self.composing.take() {
            self.selection.anchor = Spot {
                text: key,
                at: range.start,
            };
            self.selection.head = Spot {
                text: key,
                at: range.end,
            };
        }
        self.put_line(line);
    }

    fn compose(&mut self, text: &str, replaces: Option<Range<usize>>) {
        let head = self.selection.head;
        let marks = self.typing_marks();
        if let Some(range) = replaces {
            let path = self.path(head.text);
            let line = path.and_then(|path| Some(&self.text_at(&path)?.line.text));
            let spot = |at: usize| Spot {
                text: head.text,
                // Not the start of the letter: what is composed can have joined the one before it.
                at: line.map_or(at.min(1), |line| line.floor_char_boundary(at)),
            };
            let ends = [range.start.min(range.end), range.end].map(spot);
            [self.selection.anchor, self.selection.head] = ends;
        } else if let Some((key, range)) = self.composing.clone() {
            // As it is, also when its first letter joined the one before it.
            let spot = |at| Spot { text: key, at };
            self.selection.anchor = spot(range.start);
            self.selection.head = spot(range.end);
        }
        let text = clean(text);
        self.put_line(Line::marked(&text, &marks));
        let head = self.selection.head;
        self.composing = (!text.is_empty()).then(|| (head.text, head.at - text.len()..head.at));
        // The next version of this text looks the same.
        self.next_marks = Some(marks);
    }

    fn enter(&mut self) {
        self.delete_selection();
        let head = self.selection.head;
        let Some(path) = self.path(head.text) else {
            return;
        };
        let Some(text) = self.text_at(&path) else {
            let _ = self.caret_text();
            return;
        };
        if text.is_code() {
            return self.put_line(Line::plain("\n"));
        }
        let (kind, end) = (text.kind.clone(), text.line.text.len());
        self.convert_address(&path, head.at);
        self.convert_page(&path, head.at);
        // Without the brackets the line is shorter.
        let head = self.selection.head;
        let end = self.text_at(&path).map_or(end, |it| it.line.text.len());
        let Some((last, parent)) = path.split_last() else {
            return;
        };
        let count = self.children(parent).len();
        let holder = self.node(parent).and_then(Node::kind).cloned();
        if end == 0 {
            match (&kind, &holder) {
                (TextKind::Task { .. } | TextKind::Decision, _) => return self.outdent(),
                (TextKind::Paragraph, Some(Holder::Item)) if *last == 0 => return self.outdent(),
                (TextKind::Paragraph, Some(Holder::Quote)) => return self.lift(&path),
                (TextKind::Paragraph, Some(Holder::Panel(_))) if last + 1 == count && count > 1 => {
                    return self.lift(&path);
                }
                _ => {}
            }
        }
        let place = self.place(parent).unwrap_or(Place::Item);
        let Some(text) = self.text_mut(&path) else {
            return;
        };
        let mut after = text.split_off(head.at);
        match kind {
            TextKind::Heading(_) if head.at == end => after.turn(TextKind::Paragraph, place),
            TextKind::Heading(_) if head.at == 0 => text.turn(TextKind::Paragraph, place),
            TextKind::Task { .. } => after.set_kind(TextKind::Task { done: false }),
            _ => {}
        }
        let key = after.key;
        let after = Node::Text(after.into());
        if holder == Some(Holder::Item) {
            // A second paragraph that is still empty makes way for the new item.
            let stays = last + usize::from(end > 0 || *last == 0);
            let mut children = vec![after];
            if let Some(item) = self.children_mut(parent) {
                children.extend(item.drain(last + 1..));
                item.truncate(stays);
            }
            if let Some((item, list)) = parent.split_last()
                && let Some(items) = self.children_mut(list)
            {
                items.insert(item + 1, Node::holder(Holder::Item, children));
            }
        } else if let Some(children) = self.children_mut(parent) {
            children.insert(last + 1, after);
        }
        self.put_caret(key, 0);
    }

    fn leave(&mut self, below: bool) {
        let Some(path) = self.path(self.selection.head.text) else {
            return;
        };
        let at = path[0] + usize::from(below);
        let next = if below {
            self.nodes.get(at)
        } else {
            path[0].checked_sub(1).and_then(|i| self.nodes.get(i))
        };
        if let Some(Node::Text(it)) = next
            && it.kind == TextKind::Paragraph
        {
            let (key, end) = (it.key, it.line.text.len());
            return self.put_caret(key, if below { 0 } else { end });
        }
        let blank = Node::blank();
        let key = blank.key();
        self.nodes.insert(at, blank);
        self.put_caret(key, 0);
    }

    // Marks.

    fn mark(&mut self, mark: &Mark) {
        if self.selection.anchor == self.selection.head {
            let head = self.selection.head;
            if self
                .text_with(head.text)
                .is_none_or(super::TextNode::is_code)
            {
                return;
            }
            let marks = self.typing_marks();
            let on = !has(&adf::marks_of(&marks), mark);
            self.next_marks = Some(MarkList::new(with_mark(&marks, mark, on)));
            return;
        }
        let covered = self.covered();
        let mut on = false;
        for (path, range) in &covered {
            let Some(text) = self.text_at(path).filter(|text| !text.is_code()) else {
                continue;
            };
            for (part, marks) in text.line.segments(range.clone()) {
                let marks = adf::marks_of(&marks);
                let skipped = text.line.atom_at(part.start).is_some()
                    || &text.line.text[part] == "\n"
                    || marks.code && *mark != Mark::Code;
                on |= !skipped && !has(&marks, mark);
            }
        }
        self.change_marks(covered, |marks| with_mark(marks, mark, on));
    }

    fn change_marks(
        &mut self,
        parts: Vec<(Path, Range<usize>)>,
        change: impl Fn(&[Value]) -> Vec<Value>,
    ) {
        for (path, range) in parts {
            let Some(text) = self.text_at(&path) else {
                continue;
            };
            let mut line = text.line.clone();
            line.change_marks(range, &change);
            if !text.is_code()
                && line != text.line
                && let Some(text) = self.text_mut(&path)
            {
                text.line = line;
            }
        }
    }

    fn link(&mut self, typed: Option<&str>) {
        let url = match typed.map(web_address) {
            // Not a link that anyone may open.
            Some(None) => return,
            Some(url) => url,
            None => None,
        };
        let change = |marks: &[Value]| linked(marks, url.as_deref());
        if self.selection.anchor != self.selection.head {
            return self.change_marks(self.covered(), change);
        }
        if let Some((path, range, _)) = self.link_around() {
            return self.change_marks(vec![(path, range)], change);
        }
        if let Some(typed) = typed {
            let marks = change(&self.typing_marks());
            self.put_line(Line::marked(&clean(typed), &MarkList::new(marks)));
        }
    }

    /// Everything that is selected goes there, also when it is more than one block.
    pub(super) fn link_selection(&mut self, url: &str) {
        self.change_marks(self.covered(), |marks| linked(marks, Some(url)));
    }

    fn clear_formatting(&mut self) {
        let covered = self.covered();
        for (path, _) in &covered {
            if let Some(TextKind::Heading(_)) = self.text_at(path).map(|it| &it.kind) {
                self.change_kind(path, &TextKind::Paragraph);
            }
        }
        if self.selection.anchor == self.selection.head {
            self.next_marks = Some(MarkList::default());
            return;
        }
        self.change_marks(covered, |marks| {
            let stays = |mark: &&Value| matches!(adf::kind(mark), "link" | "annotation");
            marks.iter().filter(stays).cloned().collect()
        });
    }

    // Kinds of blocks.

    fn set_kind(&mut self, kind: &TextKind) {
        match kind {
            TextKind::Task { .. } => return self.wrap(Some(Holder::Tasks)),
            TextKind::Decision => return self.wrap(Some(Holder::Decisions)),
            _ => {}
        }
        let selection = self.selection;
        let keys = |editor: &Editor| -> Vec<u64> {
            let texts = editor.covered().into_iter();
            texts
                .filter_map(|(path, _)| Some(editor.node(&path)?.key()))
                .collect()
        };
        // Tasks and decisions first have to leave their list.
        for key in keys(self) {
            self.put_caret(key, 0);
            for _ in 0..=MAX_DEPTH {
                match self.text_with(key).map(|it| &it.kind) {
                    Some(TextKind::Task { .. } | TextKind::Decision) => self.outdent(),
                    _ => break,
                }
            }
        }
        self.selection = selection;
        let keys = keys(self);
        let was_code = |key: &u64| self.text_with(*key).is_some_and(TextNode::is_code);
        let were_code: Vec<u64> = keys.iter().copied().filter(was_code).collect();
        for key in &keys {
            if let Some(path) = self.path(*key) {
                self.change_kind(&path, kind);
            }
        }
        if !matches!(kind, TextKind::Code { .. }) || keys.len() < 2 {
            return;
        }
        // Lines of code after each other are one block, but not with code from before.
        for pair in keys.windows(2).rev() {
            if pair.iter().any(|key| were_code.contains(key)) {
                continue;
            }
            let [Some(a), Some(b)] = [pair[0], pair[1]].map(|key| self.path(key)) else {
                continue;
            };
            let together =
                a[..a.len() - 1] == b[..b.len() - 1] && a[a.len() - 1] + 1 == b[b.len() - 1];
            let code = |path: &Path| self.text_at(path).filter(|it| it.is_code());
            let (Some(first), Some(second)) = (code(&a), code(&b)) else {
                continue;
            };
            if !together {
                continue;
            }
            let base = first.line.text.len() + 1;
            let mut line = first.line.clone();
            line.push(Line::plain("\n"));
            line.push(second.line.clone());
            if let Some(text) = self.text_mut(&a) {
                text.line = line;
            }
            self.take(&b);
            for spot in [&mut self.selection.anchor, &mut self.selection.head] {
                if spot.text == pair[1] {
                    *spot = Spot {
                        text: pair[0],
                        at: base + spot.at,
                    };
                }
            }
        }
    }

    /// Changes the kind of one text, when that is possible where it is and nothing gets lost.
    pub(super) fn change_kind(&mut self, path: &[usize], kind: &TextKind) {
        let name = match kind {
            TextKind::Heading(_) => "heading",
            TextKind::Code { .. } => "codeBlock",
            _ => "paragraph",
        };
        let place = path.split_last().and_then(|(_, parent)| self.place(parent));
        let Some(place) = place.filter(|place| place.takes(name)) else {
            return;
        };
        let Some(text) = self.text_at(path).filter(|text| text.kind != *kind) else {
            return;
        };
        let mut code = None;
        if matches!(kind, TextKind::Code { .. }) && !text.is_code() {
            code = text.line.to_code();
            if code.is_none() {
                return;
            }
            // The caret stays at the same letter.
            let mut selection = self.selection;
            for spot in [&mut selection.anchor, &mut selection.head] {
                if spot.text == text.key {
                    spot.at = text.line.slice(0..spot.at).words().len();
                }
            }
            self.selection = selection;
        }
        if let Some(text) = self.text_mut(path) {
            text.line = code.unwrap_or_else(|| std::mem::take(&mut text.line));
            text.turn(kind.clone(), place);
        }
    }

    /// Takes one block out of the holder it is in, which splits that in two.
    pub(super) fn lift(&mut self, path: &[usize]) {
        let Some((last, parent)) = path.split_last() else {
            return;
        };
        let Some((index, outer)) = parent.split_last() else {
            return;
        };
        let (Some(place), Some(holder)) = (self.place(outer), self.holder_at(parent)) else {
            return;
        };
        let mut before = holder.clone();
        let after = before.children.split_off(last + 1);
        let lifted = before.children.split_off(*last);
        let after = holder.like(after);
        let mut left = Vec::new();
        let mut nodes = vec![Node::Holder(before.into())];
        nodes.extend(fit(lifted, place, &mut left));
        nodes.push(Node::Holder(after.into()));
        nodes.retain(|node| !matches!(node, Node::Holder(it) if it.children.is_empty()));
        if left.is_empty()
            && let Some(children) = self.children_mut(outer)
        {
            children.splice(*index..=*index, nodes);
        }
    }

    /// The blocks that the selection is in, and the holder around them:
    /// the innermost one that takes any kind of block.
    pub(super) fn blocks(&self) -> Option<(Path, Range<usize>)> {
        let [(from, _), (to, _)] = self.ends()?;
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let mut depth = common.min(from.len() - 1).min(to.len() - 1);
        while self.place(&from[..depth]).is_none() {
            depth -= 1;
        }
        Some((from[..depth].to_vec(), from[depth]..to[depth] + 1))
    }

    fn wrap(&mut self, holder: Option<Holder>) {
        // Each cell by itself: together they have only the table around them.
        // ponytail: cells that are a list already become text while the others become one.
        if let Some(selected) = self.selected_cells() {
            let before = self.selection;
            for cell in selected.cells() {
                let leaves = self.leaves(cell);
                let spot = |path: Option<&Path>, is_end: bool| {
                    let node = self.node(path?)?;
                    let at = if is_end { super::len(node) } else { 0 };
                    Some(Spot {
                        text: node.key(),
                        at,
                    })
                };
                let ends = (spot(leaves.first(), false), spot(leaves.last(), true));
                if let (Some(anchor), Some(head)) = ends {
                    self.selection = Selection { anchor, head };
                    self.wrap(holder.clone());
                }
            }
            self.selection = before;
            return;
        }
        let Some(holder) = holder else {
            return self.unwrap_around();
        };
        match &holder {
            kind if kind.is_list() => return self.make_list(&holder),
            Holder::Quote | Holder::Panel(_) | Holder::Expand { .. } => {}
            _ => return,
        }
        let Some((mut parent, mut range)) = self.blocks() else {
            return;
        };
        // In one of these already?
        let same = |kind: &Holder| std::mem::discriminant(kind) == std::mem::discriminant(&holder);
        let around = (1..=parent.len()).rev().find(|depth| {
            self.node(&parent[..*depth])
                .and_then(Node::kind)
                .is_some_and(same)
        });
        if let Some(depth) = around {
            if holder == Holder::Quote {
                self.unwrap_at(&parent[..depth]);
            } else if let Some(node) = self.holder_mut(&parent[..depth]) {
                node.set_kind(holder);
            }
            return;
        }
        let name = match holder {
            Holder::Quote => "blockquote",
            Holder::Panel(_) => "panel",
            _ => "expand",
        };
        while !self.place(&parent).is_some_and(|place| place.takes(name)) {
            // Not out of a table cell or a column.
            if self.place(&parent).is_some_and(Place::is_closed) {
                return;
            }
            let Some(last) = parent.pop() else {
                return;
            };
            range = last..last + 1;
        }
        let Some(place) = self.place(&parent) else {
            return;
        };
        let Some(inside) = holder.inside(place) else {
            return;
        };
        let nodes = self.children(&parent)[range.clone()].to_vec();
        if nodes.iter().all(|node| fits_in(node, inside))
            && let Some(wrapped) = fit_whole(Node::holder(holder, nodes), place)
            && let Some(children) = self.children_mut(&parent)
        {
            children.splice(range, [wrapped]);
        }
    }

    /// Takes the selected blocks out of the innermost holder that isn't a table.
    fn unwrap_around(&mut self) {
        let Some((mut path, _)) = self.blocks() else {
            return;
        };
        while !path.is_empty() {
            match self.node(&path).and_then(Node::kind) {
                Some(Holder::Item) => return self.outdent(),
                Some(Holder::Quote | Holder::Panel(_) | Holder::Expand { .. }) => {
                    return self.unwrap_at(&path);
                }
                Some(Holder::Cell { .. } | Holder::Column { .. } | Holder::Macro(_)) => return,
                _ => path.pop(),
            };
        }
    }

    fn unsync(&mut self, key: u64, content: &[Node]) {
        let content = without_comments(content, &|_| true);
        let Some(path) = self.path(key) else { return };
        let Some((last, outer)) = path.split_last() else {
            return;
        };
        let is_copy = matches!(self.node(&path), Some(Node::Whole(it)) if it.name == "syncBlock");
        let Some(place) = self.place(outer).filter(|_| is_copy) else {
            return;
        };
        let mut left = Vec::new();
        let mut nodes = fit(content.iter().map(Node::copy).collect(), place, &mut left);
        if outer.is_empty() {
            nodes.append(&mut left);
        }
        if tree::end_leaf(&nodes, false).is_none() {
            nodes.push(Node::blank());
        }
        let first = tree::end_leaf(&nodes, false).and_then(|path| tree::node_at(&nodes, &path));
        let first = first.map_or(0, Node::key);
        if let Some(children) = self.children_mut(outer) {
            children.splice(*last..=*last, nodes);
        }
        // What can't be there comes below, as in `insert_blocks`.
        let below = path[0] + 1;
        self.nodes.splice(below..below, left);
        self.put_caret(first, 0);
    }

    pub(super) fn unwrap_at(&mut self, path: &[usize]) {
        let Some((last, outer)) = path.split_last() else {
            return;
        };
        let (Some(place), Some(holder)) = (self.place(outer), self.holder_at(path)) else {
            return;
        };
        if !holder.children.iter().all(|node| fits_in(node, place)) {
            return;
        }
        let mut nodes = Vec::new();
        if let Holder::Expand { title } = &holder.kind
            && !title.is_empty()
        {
            nodes.push(Node::text(TextKind::Paragraph, Line::plain(title)));
        }
        let mut left = Vec::new();
        nodes.extend(fit(holder.children.clone(), place, &mut left));
        if left.is_empty()
            && let Some(children) = self.children_mut(outer)
        {
            children.splice(*last..=*last, nodes);
        }
    }

    // Putting things in.

    fn insert(&mut self, inline: Inline) {
        let raw = match inline {
            Inline::Text { text, marks } => {
                let marks = mark_list(&marks);
                return self.put_line(Line::marked(&clean(&text), &MarkList::new(marks)));
            }
            Inline::Break => return self.put_line(Line::plain("\n")),
            Inline::Mention { id, name } if !id.is_empty() => {
                let attrs = json!({"id": id, "text": name, "accessLevel": ""});
                self.put_line(Line::atom(json!({"type": "mention", "attrs": attrs})));
                // As in Jira, so you can type on.
                let next = self
                    .caret_text()
                    .and_then(|(path, at)| self.text_at(&path)?.line.text[at..].chars().next());
                if !next.is_some_and(char::is_whitespace) {
                    self.put_line(Line::plain(" "));
                }
                return;
            }
            Inline::Emoji(text) => match emojis::get(&text) {
                Some(emoji) => emoji_json(emoji),
                None => return self.put_line(Line::plain(clean(&text))),
            },
            Inline::Macro(it) => json!({"type": "inlineExtension", "attrs": {
                "extensionType": it.app, "extensionKey": it.key, "parameters": it.params.raw}}),
            Inline::Media(media) => match media.media_id {
                Some(id) => json!({"type": "mediaInline", "attrs": {
                    "type": "file", "id": id, "collection": "",
                    "alt": media.name.unwrap_or_default(),
                }}),
                None => return,
            },
            inline => match changeable(&inline) {
                Some(raw) => raw,
                None => return,
            },
        };
        self.put_line(Line::atom(raw));
    }

    fn change_inline(&mut self, at: Spot, inline: &Inline) {
        if let Some(new) = changeable(inline)
            && let Some(path) = self.path(at.text)
            && let Some(text) = self.text_mut(&path)
        {
            text.line.change_atom(at.at, &new);
        }
    }

    /// Whether a new block can come where the caret is.
    pub fn can_insert(&self, block: NewBlock) -> bool {
        new_block(block).is_some_and(|node| self.can_put(node.name()))
    }

    fn insert_block(&mut self, block: NewBlock) {
        let Some(node) = new_block(block) else {
            return;
        };
        if !self.can_put(node.name()) {
            return;
        }
        self.delete_selection();
        self.put_block(node);
    }

    /// Whether there is a place for a block here, by Atlassian's name for it. Out of a table cell,
    /// column or macro doesn't count: Jira has no tables in tables, and nobody expects a new one
    /// somewhere else.
    pub fn can_put(&self, name: &str) -> bool {
        // A selection is deleted first, and then the caret is where it started.
        let Some([(path, _), _]) = self.ends() else {
            return false;
        };
        for depth in (0..path.len()).rev() {
            match self.place(&path[..depth]) {
                Some(place) if place.takes(name) => return true,
                Some(place) if place.is_closed() => return false,
                _ => {}
            }
        }
        false
    }

    /// Puts a new block at the caret, and the caret in it. After one that is one piece there is
    /// always a line to go on.
    pub(super) fn put_block(&mut self, node: Node) {
        let key = node.key();
        self.insert_blocks(vec![node]);
        let Some(path) = self.path(key) else {
            return;
        };
        if let Some(Node::Holder(it)) = self.node(&path) {
            if let Some(first) = tree::end_leaf(&it.children, false) {
                self.put_caret_at(&[path, first].concat(), false);
            }
            return;
        }
        if self.text_at(&path).is_some() {
            return self.put_caret(key, 0);
        }
        let (last, parent) = (path[path.len() - 1], &path[..path.len() - 1]);
        if self.children(parent).len() == last + 1
            && let Some(children) = self.children_mut(parent)
        {
            children.push(Node::blank());
        }
        if let Some(next) = tree::next_leaf(&self.nodes, &path, true) {
            self.put_caret_at(&next, false);
        }
    }

    /// Puts blocks at the caret. A list or panel that doesn't take them is split in two.
    /// Gives the key of the text after them, if the caret was in the middle or at the start of it.
    pub(super) fn insert_blocks(&mut self, nodes: Vec<Node>) -> Option<u64> {
        let head = self.selection.head;
        let path = self.path(head.text)?;
        let mut depth = path.len() - 1;
        loop {
            if let Some(place) = self.place(&path[..depth])
                && (place.is_closed() || nodes.iter().all(|node| place.takes(node.name())))
            {
                break;
            }
            depth = depth.checked_sub(1)?;
        }
        let place = self.place(&path[..depth])?;
        // A table can have a macro in a cell.
        let in_macro = self.is_in_macro(&path[..depth]);
        let (mut left, nodes): (Vec<_>, _) = nodes
            .into_iter()
            .partition(|node| in_macro && has_macro(node));
        let nodes = fit(nodes, place, &mut left);
        let children = self.children_mut(&path[..depth])?;
        let (after, tail) = split(children, &path[depth..], head.at);
        children.extend(nodes);
        children.extend(after);
        // A table cell or column doesn't take everything. The rest comes below the whole block.
        if !left.is_empty() {
            let mut rest = Vec::new();
            let mut left = fit(left, Place::Document, &mut rest);
            left.append(&mut rest);
            self.nodes.splice(path[0] + 1..path[0] + 1, left);
        }
        tail
    }
}

fn new_block(block: NewBlock) -> Option<Node> {
    let paragraph = || vec![Node::blank()];
    Some(match block {
        NewBlock::Table { rows, columns } => {
            let row = |header| {
                let cell = Holder::Cell {
                    header,
                    columns: 1,
                    rows: 1,
                };
                let cells =
                    (0..columns.clamp(1, 100)).map(|_| Node::holder(cell.clone(), paragraph()));
                Node::holder(Holder::Row, cells.collect())
            };
            let rows = (0..rows.clamp(1, 1000)).map(|i| row(i == 0));
            Node::holder(Holder::Table, rows.collect())
        }
        NewBlock::Panel(kind) => Node::holder(Holder::Panel(kind), paragraph()),
        NewBlock::Expand => {
            let title = String::new();
            Node::holder(Holder::Expand { title }, paragraph())
        }
        NewBlock::Rule => Node::whole(json!({"type": "rule"})),
        NewBlock::Code => Node::text(TextKind::Code { language: None }, Line::default()),
        NewBlock::Picture {
            media,
            name,
            width,
            height,
        } => {
            let mut attrs = json!({"type": "file", "id": media, "collection": ""});
            if !name.is_empty() {
                attrs["alt"] = name.into();
            }
            if width > 0 && height > 0 {
                attrs["width"] = width.into();
                attrs["height"] = height.into();
            }
            picture(attrs)
        }
        NewBlock::File { media, name } => {
            let attrs = json!({"type": "file", "id": media, "collection": "", "alt": name});
            let media = json!({"type": "media", "attrs": attrs});
            Node::whole(json!({"type": "mediaGroup", "content": [media]}))
        }
        NewBlock::Layout(widths) => super::layouts::new_layout(&widths)?,
        NewBlock::Macro { attrs, body } => match body {
            true => Node::Holder(super::HolderNode::of_macro(attrs, paragraph()).into()),
            false => Node::whole(json!({"type": "extension", "attrs": attrs})),
        },
    })
}

/// Removes everything between two leaves, but not the leaves themselves. Of a table or layout that
/// one of them is in, only the text of the cells and columns goes.
fn cut(nodes: &mut Vec<Node>, from: Option<&[usize]>, to: Option<&[usize]>) {
    let first = from.map(|path| path[0]);
    let last = to.map(|path| path[0]);
    let rest = |path: Option<&[usize]>| path.map(|path| path[1..].to_vec());
    let mut inside = |i: usize, from: Option<Vec<usize>>, to: Option<Vec<usize>>| {
        let from = from.filter(|path| !path.is_empty());
        let to = to.filter(|path| !path.is_empty());
        if let Some(Node::Holder(it)) = nodes.get_mut(i)
            && (from.is_some() || to.is_some())
        {
            let it = std::sync::Arc::make_mut(it);
            cut(&mut it.children, from.as_deref(), to.as_deref());
        }
    };
    if first == last {
        if let Some(i) = first {
            inside(i, rest(from), rest(to));
        }
        return;
    }
    if let Some(i) = first {
        inside(i, rest(from), None);
    }
    if let Some(i) = last {
        inside(i, None, rest(to));
    }
    let start = first.map_or(0, |i| i + 1);
    let end = last.unwrap_or(nodes.len());
    if nodes[start..end].iter().any(is_part) {
        nodes[start..end].iter_mut().for_each(empty_cells);
    } else {
        nodes.drain(start..end);
    }
}

/// Part of a table or layout, which keeps its shape without it.
pub(super) fn is_part(node: &Node) -> bool {
    matches!(
        node.kind(),
        Some(Holder::Row | Holder::Cell { .. } | Holder::Column { .. })
    )
}

pub(super) fn empty_cells(node: &mut Node) {
    if let Node::Holder(it) = node {
        let it = std::sync::Arc::make_mut(it);
        if let Holder::Cell { .. } | Holder::Column { .. } = it.kind {
            it.children = vec![Node::blank()];
        } else {
            it.children.iter_mut().for_each(empty_cells);
        }
    }
}

/// Splits blocks at a place and gives what comes after it, with the key of the text that was
/// split or moved. Halves with nothing in them are left out.
fn split(nodes: &mut Vec<Node>, path: &[usize], at: usize) -> (Vec<Node>, Option<u64>) {
    let mut after = nodes.split_off((path[0] + 1).min(nodes.len()));
    let mut tail = None;
    match nodes.pop() {
        Some(Node::Text(mut it)) => {
            if at > 0 && at < it.line.text.len() {
                let rest = tree::change(&mut it).split_off(at);
                tail = Some(rest.key);
                after.insert(0, Node::Text(rest.into()));
                nodes.push(Node::Text(it));
            } else if at > 0 {
                nodes.push(Node::Text(it));
            } else if !it.line.is_empty() {
                tail = Some(it.key);
                after.insert(0, Node::Text(it));
            }
        }
        Some(Node::Holder(it)) if path.len() > 1 => {
            let mut children = it.children.clone();
            let (rest, key) = split(&mut children, &path[1..], at);
            tail = key;
            let with = |children| {
                let mut holder = super::HolderNode::clone(&it);
                holder.children = children;
                holder
            };
            let stays = matches!(
                it.kind,
                Holder::Quote | Holder::Panel(_) | Holder::Expand { .. }
            );
            if children.is_empty() && rest.is_empty() && stays {
                // An empty panel is still a panel, and an expand has a title.
                nodes.push(Node::Holder(it));
            } else if children.is_empty() && !rest.is_empty() {
                after.insert(0, Node::Holder(with(rest).into()));
            } else {
                if !rest.is_empty() {
                    let mut second = it.like(rest);
                    second.count_on(&it.kind, children.len());
                    if let Holder::Expand { .. } = it.kind {
                        // Its title is there already.
                        let title = String::new();
                        second.set_kind(Holder::Expand { title });
                    }
                    after.insert(0, Node::Holder(second.into()));
                }
                if !children.is_empty() {
                    nodes.push(Node::Holder(with(children).into()));
                }
            }
        }
        Some(node) if at == 0 => after.insert(0, node),
        node => nodes.extend(node),
    }
    (after, tail)
}

/// Whether a block can go in a holder with all that is in it. Text becomes a paragraph there if
/// it has to.
pub(super) fn fits_in(node: &Node, inside: Place) -> bool {
    matches!(node, Node::Text(_)) || inside.takes(node.name()) && keeps_all(node, inside)
}

/// A block as one that a place takes, when nothing of it has to stay behind.
pub(super) fn fit_whole(node: Node, place: Place) -> Option<Node> {
    let mut left = Vec::new();
    let mut nodes = fit(vec![node], place, &mut left);
    (left.is_empty() && nodes.len() == 1)
        .then(|| nodes.pop())
        .flatten()
}

/// How deep the lists in a node go.
pub(super) fn lists_in(node: &Node) -> usize {
    let own = usize::from(node.kind().is_some_and(Holder::is_list));
    own + node.children().iter().map(lists_in).max().unwrap_or(0)
}

/// An act as one on a single line without formatting, if it has a meaning there.
pub(super) fn in_one_line(act: Act) -> Option<Act> {
    let line = |text: String| clean(&text).replace('\n', " ");
    Some(match act {
        Act::Type(text) => Act::Type(line(text)),
        Act::Compose { text, replaces } => Act::Compose {
            text: line(text),
            replaces,
        },
        Act::Paste(nodes) => Act::PastePlain(line(super::paste::plain(&nodes))),
        Act::PastePlain(text) => Act::PastePlain(line(text)),
        Act::Insert(Inline::Text { text, .. } | Inline::Emoji(text)) => Act::PastePlain(line(text)),
        Act::Back(_) | Act::Forward(_) => act,
        _ => return None,
    })
}

/// The JSON of what a small window can change later.
fn changeable(inline: &Inline) -> Option<Value> {
    Some(match inline {
        Inline::Date(date) => {
            let time = date.and_time(chrono::NaiveTime::MIN).and_utc();
            let time = time.timestamp_millis().to_string();
            json!({"type": "date", "attrs": {"timestamp": time}})
        }
        Inline::Status { text, colour } if !text.trim().is_empty() => {
            json!({"type": "status", "attrs": {"text": text, "color": colour}})
        }
        Inline::Link { url } if adf::is_safe_link(url) => {
            json!({"type": "inlineCard", "attrs": {"url": url}})
        }
        // An instruction in a template.
        Inline::Placeholder(text) if !text.trim().is_empty() => {
            json!({"type": "placeholder", "attrs": {"text": text}})
        }
        _ => return None,
    })
}

/// Text that someone typed, without what can't be in a document.
pub(super) fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let keep = |c: &char| *c != ATOM && (!c.is_control() || matches!(c, '\n' | '\t'));
    text.chars().filter(keep).collect()
}

/// A picture of its own, from the attributes of its file.
pub(super) fn picture(attrs: Value) -> Node {
    Node::whole(json!({
        "type": "mediaSingle",
        "attrs": {"layout": "center"},
        "content": [{"type": "media", "attrs": attrs}],
    }))
}

pub(super) fn emoji_json(emoji: &emojis::Emoji) -> Value {
    let name = emoji.shortcode().unwrap_or_else(|| emoji.name());
    json!({"type": "emoji", "attrs": {"shortName": format!(":{name}:"), "text": emoji.as_str()}})
}

/// The address of a link that may be opened. `www.` at the start is enough.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let url = if url
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("www."))
    {
        format!("http://{url}")
    } else {
        url.into()
    };
    (adf::is_safe_link(&url) && !url.contains(char::is_whitespace)).then_some(url)
}

pub(super) fn link_mark(url: &str) -> Value {
    json!({"type": "link", "attrs": {"href": url}})
}

/// Marks with this link, in the place of the one they had.
pub(super) fn linked(marks: &[Value], url: Option<&str>) -> Vec<Value> {
    let mut marks = marks.to_vec();
    marks.retain(|mark| adf::kind(mark) != "link");
    marks.extend(url.map(link_mark));
    marks
}

/// Marks as Jira writes them.
pub(super) fn mark_list(marks: &Marks) -> Vec<Value> {
    let mut list = Vec::new();
    let mut add = |on: bool, mark: Mark| {
        if on {
            list = with_mark(&list, &mark, true);
        }
    };
    add(marks.bold, Mark::Bold);
    add(marks.italic, Mark::Italic);
    add(marks.underline, Mark::Underline);
    add(marks.strike, Mark::Strike);
    add(marks.sub, Mark::Sub);
    add(marks.sup, Mark::Sup);
    add(marks.colour.is_some(), Mark::Colour(marks.colour.clone()));
    let background = Mark::Background(marks.background.clone());
    add(marks.background.is_some(), background);
    add(marks.code, Mark::Code);
    list.extend(
        marks
            .link
            .as_deref()
            .and_then(web_address)
            .as_deref()
            .map(link_mark),
    );
    list
}

fn has(marks: &Marks, mark: &Mark) -> bool {
    match mark {
        Mark::Bold => marks.bold,
        Mark::Italic => marks.italic,
        Mark::Underline => marks.underline,
        Mark::Strike => marks.strike,
        Mark::Code => marks.code,
        Mark::Sub => marks.sub,
        Mark::Sup => marks.sup,
        // A colour is chosen, not turned on and off.
        Mark::Colour(_) | Mark::Background(_) => false,
    }
}

pub(super) fn with_mark(marks: &[Value], mark: &Mark, on: bool) -> Vec<Value> {
    let (name, attrs) = match mark {
        Mark::Bold => ("strong", None),
        Mark::Italic => ("em", None),
        Mark::Underline => ("underline", None),
        Mark::Strike => ("strike", None),
        Mark::Code => ("code", None),
        Mark::Sub => ("subsup", Some(json!({"type": "sub"}))),
        Mark::Sup => ("subsup", Some(json!({"type": "sup"}))),
        Mark::Colour(colour) => ("textColor", colour.as_ref().map(|it| json!({"color": it}))),
        Mark::Background(colour) => (
            "backgroundColor",
            colour.as_ref().map(|it| json!({"color": it})),
        ),
    };
    let on = on && !matches!(mark, Mark::Colour(None) | Mark::Background(None));
    let is_code = marks.iter().any(|mark| adf::kind(mark) == "code");
    if is_code && *mark != Mark::Code {
        return marks.to_vec();
    }
    let stays = |it: &&Value| {
        let it = adf::kind(it);
        // Jira allows only these two on code.
        it != name && !(on && *mark == Mark::Code && !matches!(it, "link" | "annotation"))
    };
    let mut marks: Vec<_> = marks.iter().filter(stays).cloned().collect();
    if on {
        let mut new = json!({"type": name});
        if let Some(attrs) = attrs {
            new["attrs"] = attrs;
        }
        marks.push(new);
    }
    marks
}
