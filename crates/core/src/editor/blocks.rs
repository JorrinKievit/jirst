//! Whole blocks: moving and copying them, and turning them into another kind.

use super::{
    Editor, Refused, Selection, Spot,
    act::{fit_whole, fits_in},
    comments::without_comments,
    layouts::column,
    line::Line,
    lists::{as_list, changed_name, same_list},
    paste::{Copied, depth, without_sources},
    tree::{self, DEEPEST, Holder, Node, Path, Place, TextKind, change, fit, has_macro, keeps_all},
};
use crate::adf;

/// Where blocks go.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum To {
    /// One place, among the blocks they are with.
    Up,
    Down,
    Before(u64),
    After(u64),
    /// In a column of their own next to another block. That makes a layout when there is none.
    LeftOf(u64),
    RightOf(u64),
}

/// What blocks can become.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Turn {
    Text(TextKind),
    /// A list, or blocks in a quote, panel or expand.
    Into(Holder),
}

/// A heading for a list of what is in the document.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Heading {
    /// The key of its block.
    pub text: u64,
    /// 1 to 6.
    pub level: u8,
    pub words: String,
    /// Its place among [`adf::anchors`] of headings, which also has those in blocks that can't be
    /// edited here.
    pub nth: usize,
}

/// How many headings with an address there are in a block.
fn count_headings(node: &serde_json::Value) -> usize {
    let document = serde_json::json!({"type": "doc", "version": 1, "content": [node]});
    let anchors = adf::anchors(&adf::read(&document)).into_iter();
    anchors.filter(|it| it.level.is_some()).count()
}

/// What is nested deeper couldn't be edited any more after opening the document again.
pub(super) fn check_depth(outer: usize, node: &Node) -> Result<(), Refused> {
    match outer + depth(node) > DEEPEST {
        true => Err(Refused::TooDeep),
        false => Ok(()),
    }
}

impl Editor {
    /// The blocks that the selection is in, from top to bottom. Only what stands on the page itself
    /// or in a column counts as a block here, so all of a list, table or panel is one.
    pub fn selected_blocks(&self) -> Vec<u64> {
        let Some([(from, _), (to, _)]) = self.ends() else {
            return Vec::new();
        };
        let (from, to) = (self.block_path(&from), self.block_path(&to));
        let (parent, range) = match from.split_last().zip(to.split_last()) {
            Some(((first, parent), (last, other))) if parent == other => (parent, *first..=*last),
            // Several columns, or a column and what is outside of it.
            _ => (&[][..], from[0]..=to[0]),
        };
        let nodes = self.children(parent).get(range).unwrap_or_default();
        nodes.iter().map(Node::key).collect()
    }

    /// Whether these are only empty lines.
    pub fn are_blank(&self, blocks: &[u64]) -> bool {
        let mut nodes = blocks.iter().filter_map(|key| self.node(&self.path(*key)?));
        nodes.all(Node::is_blank)
    }

    /// The one of those that something is in.
    pub fn block_of(&self, key: u64) -> Option<u64> {
        let path = self.block_path(&self.path(key)?);
        self.node(&path).map(Node::key)
    }

    fn block_path(&self, path: &[usize]) -> Path {
        let is_layout = self.node(&path[..1]).and_then(Node::kind) == Some(&Holder::Layout);
        // The layout, the column, and the block in it.
        let depth = if is_layout && path.len() > 2 { 3 } else { 1 };
        path[..depth].to_vec()
    }

    /// Selects everything from the first of these to the last.
    pub fn select_blocks(&mut self, blocks: &[u64]) {
        let mut paths: Vec<_> = blocks.iter().filter_map(|key| self.path(*key)).collect();
        paths.sort();
        let (Some(first), Some(last)) = (paths.first(), paths.last()) else {
            return;
        };
        let end = |path: &Path, is_end: bool| {
            let node = self.node(path)?;
            let leaf = tree::end_leaf(std::slice::from_ref(node), is_end)?;
            let leaf = tree::node_at(std::slice::from_ref(node), &leaf)?;
            Some(Spot {
                text: leaf.key(),
                at: if is_end { super::len(leaf) } else { 0 },
            })
        };
        if let (Some(anchor), Some(head)) = (end(first, false), end(last, true)) {
            self.select(Selection { anchor, head });
        }
    }

    /// Takes whole blocks away, and these charts of what was in them.
    pub fn delete_blocks(&mut self, blocks: &[u64], charts: &[u64]) -> Result<(), Refused> {
        self.once(|it| {
            it.take_charts(charts);
            let (parent, places) = it.siblings(blocks)?;
            for at in places.iter().rev() {
                it.take(&[&parent[..], &[*at]].concat());
            }
            let children = it.children_mut(&parent).ok_or(Refused::Nothing)?;
            if children.is_empty() {
                children.push(Node::blank());
            }
            // To what comes after them, or otherwise to the end of what is before them.
            let is_last = places[0] >= children.len();
            let near = places[0].min(children.len() - 1);
            let near = [&parent[..], &[near]].concat();
            let node = it.node(&near).ok_or(Refused::Nothing)?;
            if let Some(leaf) = tree::end_leaf(std::slice::from_ref(node), is_last) {
                it.put_caret_at(&[&near[..], &leaf[1..]].concat(), is_last);
            }
            Ok(())
        })
    }

    /// Puts the caret in an empty line below a block, or in the block when it is one itself.
    pub fn add_line_below(&mut self, block: u64) -> Result<(), Refused> {
        self.once(|it| {
            let (parent, places) = it.siblings(&[block])?;
            let mut at = places[0];
            let children = it.children_mut(&parent).ok_or(Refused::Nothing)?;
            if !children[at].is_blank() {
                at += 1;
                children.insert(at, Node::blank());
            }
            it.put_caret_at(&[&parent[..], &[at]].concat(), false);
            Ok(())
        })
    }

    /// Whether moving them there works and changes something. Nothing happens.
    pub fn can_move(&mut self, blocks: &[u64], to: To) -> bool {
        self.would_change(|it| it.move_now(blocks, to))
    }

    pub fn can_turn(&mut self, blocks: &[u64], to: &Turn) -> bool {
        self.would_change(|it| it.turn_now(blocks, to.clone()))
    }

    /// Moves blocks that are in the same place, such as all in one column.
    pub fn move_block(&mut self, blocks: &[u64], to: To) -> Result<(), Refused> {
        self.once(|it| it.move_now(blocks, to))
    }

    fn move_now(&mut self, blocks: &[u64], to: To) -> Result<(), Refused> {
        let it = self;
        let (parent, places) = it.siblings(blocks)?;
        let siblings = it.children(&parent);
        let (first, last) = (places[0], places[places.len() - 1]);
        let to = match to {
            To::Up => To::Before(match first.checked_sub(1) {
                Some(above) => siblings[above].key(),
                None => return Err(Refused::Edge),
            }),
            To::Down => To::After(siblings.get(last + 1).ok_or(Refused::Edge)?.key()),
            to => to,
        };
        let (To::Before(near) | To::After(near) | To::LeftOf(near) | To::RightOf(near)) = to else {
            return Err(Refused::Edge);
        };
        // Next to itself.
        if places.iter().any(|at| siblings[*at].key() == near) {
            return Err(Refused::Edge);
        }
        let from = it.place(&parent);
        let was_in_macro = it.is_in_macro(&parent);
        let outer = it.node(&parent).map(Node::key);
        let mut nodes = Vec::new();
        for at in places.iter().rev() {
            nodes.extend(it.take(&[&parent[..], &[*at]].concat()));
        }
        nodes.reverse();
        // Gone when it is in one of the blocks themselves.
        let path = it.path(near).ok_or(Refused::NotAllowed)?;
        match to {
            To::Before(_) | To::After(_) => {
                let (at, outer) = path.split_last().ok_or(Refused::Nothing)?;
                let place = it.place(outer).ok_or(Refused::NotAllowed)?;
                if from != Some(place) {
                    nodes = fit_each(nodes, place)?;
                }
                if it.is_in_macro(outer) && !was_in_macro && nodes.iter().any(has_macro) {
                    return Err(Refused::NotAllowed);
                }
                for node in &nodes {
                    check_depth(outer.len(), node)?;
                }
                let at = at + usize::from(matches!(to, To::After(_)));
                let children = it.children_mut(outer).ok_or(Refused::Nothing)?;
                children.splice(at..at, nodes);
            }
            _ => it.put_beside(&path, nodes, matches!(to, To::RightOf(_)))?,
        }
        // What they were in stays, also without them.
        if let Some(path) = outer.and_then(|key| it.path(key))
            && it.place(&path) != Some(Place::Item)
            && let Some(holder) = it.holder_mut(&path)
            && holder.children.is_empty()
        {
            holder.children.push(Node::blank());
        }
        Ok(())
    }

    fn put_beside(&mut self, near: &Path, nodes: Vec<Node>, right: bool) -> Result<(), Refused> {
        let nodes = fit_each(nodes, Place::Column)?;
        let new = column(0., nodes);
        let layout = match self.layout_around(near) {
            Some(path) => {
                let at = near[path.len()] + usize::from(right);
                let layout = self.holder_mut(&path).ok_or(Refused::Nothing)?;
                layout.children.insert(at, new);
                path
            }
            None => {
                let path = vec![near[0]];
                let other = fit_each(vec![self.nodes[near[0]].clone()], Place::Column)?;
                let mut columns = vec![column(0., other)];
                columns.insert(usize::from(right), new);
                self.nodes[near[0]] = Node::holder(Holder::Layout, columns);
                path
            }
        };
        let count = self.children(&layout).len();
        if count > 5 {
            return Err(Refused::Columns);
        }
        self.set_columns(&layout, &vec![100. / count as f32; count]);
        self.node(&layout)
            .map_or(Err(Refused::Nothing), |node| check_depth(0, node))
    }

    /// Blocks for the clipboard, with what holds them together, such as a panel or an expand.
    pub fn copy_blocks(&self, blocks: &[u64]) -> Copied {
        let Ok((parent, places)) = self.siblings(blocks) else {
            return Copied::default();
        };
        let siblings = self.children(&parent);
        Copied::of(places.iter().map(|at| siblings[*at].clone()).collect())
    }

    /// Puts a copy of blocks below them, with the caret in it. Comments stay with the first ones.
    pub fn copy_block(&mut self, blocks: &[u64]) -> Result<(), Refused> {
        self.once(|it| {
            let (parent, places) = it.siblings(blocks)?;
            let siblings = it.children(&parent);
            let nodes: Vec<_> = places.iter().map(|at| siblings[*at].clone()).collect();
            let nodes = without_comments(&without_sources(nodes), &|_| true);
            let nodes: Vec<_> = nodes.iter().map(Node::copy).collect();
            let nodes = it.renew_links(nodes);
            let below = places[places.len() - 1] + 1;
            if let Some(children) = it.children_mut(&parent) {
                children.splice(below..below, nodes);
            }
            if let Some(leaf) = tree::end_leaf(&it.children(&parent)[below..], false) {
                let path = [&parent[..], &[below + leaf[0]], &leaf[1..]].concat();
                it.put_caret_at(&path, false);
            }
            Ok(())
        })
    }

    /// Turns blocks that follow each other into another kind. What has no words for that, such as
    /// a table between paragraphs, stays as it is.
    pub fn turn_into(&mut self, blocks: &[u64], to: Turn) -> Result<(), Refused> {
        self.once(|it| it.turn_now(blocks, to))
    }

    fn turn_now(&mut self, blocks: &[u64], to: Turn) -> Result<(), Refused> {
        let to = match to {
            Turn::Text(TextKind::Task { .. }) => Turn::Into(Holder::Tasks),
            Turn::Text(TextKind::Decision) => Turn::Into(Holder::Decisions),
            to => to,
        };
        let it = self;
        let (parent, places) = it.siblings(blocks)?;
        let range = places[0]..places[places.len() - 1] + 1;
        if range.len() != places.len() {
            return Err(Refused::NotAllowed);
        }
        let place = it.place(&parent).ok_or(Refused::NotAllowed)?;
        let nodes = it.children(&parent)[range.clone()].to_vec();
        let new = match &to {
            Turn::Text(kind) => into_text(nodes, kind, place)?,
            Turn::Into(kind) if kind.is_list() => into_list(nodes, kind, place)?,
            Turn::Into(kind) => into_holder(nodes, kind, place)?,
        };
        let mut left = Vec::new();
        let new = fit(new, place, &mut left);
        if !left.is_empty() {
            return Err(Refused::WouldLose);
        }
        for node in &new {
            check_depth(parent.len(), node)?;
        }
        if let Some(children) = it.children_mut(&parent) {
            children.splice(range.clone(), new);
        }
        let spots = [it.selection.anchor, it.selection.head];
        if spots.iter().any(|spot| it.path(spot.text).is_none())
            && let Some(leaf) = tree::end_leaf(&it.children(&parent)[range.start..], false)
        {
            let path = [&parent[..], &[range.start + leaf[0]], &leaf[1..]].concat();
            it.put_caret_at(&path, false);
        }
        Ok(())
    }

    /// The headings in it, also those in columns, macros and cells.
    pub fn headings(&self) -> Vec<Heading> {
        fn add(nodes: &[Node], nth: &mut usize, out: &mut Vec<Heading>) {
            for node in nodes {
                match node {
                    Node::Text(it) => {
                        if let TextKind::Heading(level) = it.kind
                            && count_headings(&node.json()) > 0
                        {
                            let words = it.line.words().trim().replace('\n', " ");
                            out.push(Heading {
                                text: it.key,
                                level,
                                words,
                                nth: *nth,
                            });
                            *nth += 1;
                        }
                    }
                    Node::Whole(it) => *nth += count_headings(&it.raw),
                    node => add(node.children(), nth, out),
                }
            }
        }
        let mut out = Vec::new();
        add(&self.nodes, &mut 0, &mut out);
        out
    }

    /// What blocks are in, and which children of that they are, in order. A block in another one
    /// of them goes along with it.
    fn siblings(&self, blocks: &[u64]) -> Result<(Path, Vec<usize>), Refused> {
        let paths = blocks.iter().map(|key| self.path(*key));
        let mut paths = paths.collect::<Option<Vec<_>>>().ok_or(Refused::Nothing)?;
        paths.sort();
        paths.dedup();
        let all = paths.clone();
        let is_inside = |path: &Path| {
            all.iter()
                .any(|other| other != path && path.starts_with(other))
        };
        paths.retain(|path| !is_inside(path));
        let first = paths.first().ok_or(Refused::Nothing)?;
        let parent = first[..first.len() - 1].to_vec();
        let together = |path: &Path| path[..path.len() - 1] == parent;
        // Parts of a list, table or layout aren't blocks.
        if !paths.iter().all(together) || self.place(&parent).is_none() {
            return Err(Refused::NotAllowed);
        }
        let places = paths.iter().map(|path| path[path.len() - 1]).collect();
        Ok((parent, places))
    }
}

/// Blocks for another place, when all of them can be there as they are.
fn fit_each(nodes: Vec<Node>, place: Place) -> Result<Vec<Node>, Refused> {
    let fits = |node: Node| {
        let stays = place.takes(node.name()) && keeps_all(&node, place);
        let node = stays.then_some(node);
        node.and_then(|node| fit_whole(node, place))
    };
    let nodes: Option<_> = nodes.into_iter().map(fits).collect();
    nodes.ok_or(Refused::NotAllowed)
}

/// The blocks in quotes, panels and expands.
fn open(nodes: Vec<Node>, out: &mut Vec<Node>) {
    for node in nodes {
        match node.kind() {
            Some(Holder::Quote | Holder::Panel(_)) => open(node.children().to_vec(), out),
            Some(Holder::Expand { title }) => {
                if !title.is_empty() {
                    out.push(Node::text(TextKind::Paragraph, Line::plain(title)));
                }
                open(node.children().to_vec(), out);
            }
            _ => out.push(node),
        }
    }
}

/// Also the blocks in lists.
fn flat(nodes: Vec<Node>, out: &mut Vec<Node>) {
    let mut opened = Vec::new();
    open(nodes, &mut opened);
    for node in opened {
        match node.kind() {
            Some(kind) if kind.is_list() || *kind == Holder::Item => {
                flat(node.children().to_vec(), out);
            }
            _ => out.push(node),
        }
    }
}

fn into_text(nodes: Vec<Node>, kind: &TextKind, place: Place) -> Result<Vec<Node>, Refused> {
    let is_code = matches!(kind, TextKind::Code { .. });
    let name = match kind {
        TextKind::Heading(_) => "heading",
        TextKind::Code { .. } => "codeBlock",
        _ => "paragraph",
    };
    if !place.takes(name) {
        return Err(Refused::NotAllowed);
    }
    let mut all = Vec::new();
    flat(nodes, &mut all);
    let mut out: Vec<Node> = Vec::new();
    let mut found = false;
    // The lines of code after each other are one block, but not with code from before.
    let mut goes_on = false;
    for node in all {
        let Node::Text(mut it) = node else {
            goes_on = false;
            out.push(node);
            continue;
        };
        found = true;
        if it.kind == *kind {
            goes_on = false;
            out.push(Node::Text(it));
            continue;
        }
        let text = change(&mut it);
        let was_code = text.is_code();
        if is_code && !was_code {
            text.line = text.line.to_code().ok_or(Refused::WouldLose)?;
        }
        if goes_on
            && !was_code
            && let Some(Node::Text(last)) = out.last_mut()
        {
            let line = &mut change(last).line;
            line.push(Line::plain("\n"));
            line.push(text.line.clone());
            continue;
        }
        text.set_kind(kind.clone());
        goes_on = is_code && !was_code;
        out.push(Node::Text(it));
    }
    match found {
        true => Ok(out),
        false => Err(Refused::NotAllowed),
    }
}

fn into_list(nodes: Vec<Node>, kind: &Holder, place: Place) -> Result<Vec<Node>, Refused> {
    if !place.takes(changed_name(kind)) {
        return Err(Refused::NotAllowed);
    }
    let is_one = |node: &Node| node.kind().is_some_and(|it| same_list(it, kind));
    if nodes.iter().all(is_one) {
        return Ok(nodes);
    }
    let mut opened = Vec::new();
    open(nodes, &mut opened);
    let out = as_list(None, opened, kind);
    match out.iter().any(is_one) {
        true => Ok(out),
        false => Err(Refused::NotAllowed),
    }
}

fn into_holder(nodes: Vec<Node>, kind: &Holder, place: Place) -> Result<Vec<Node>, Refused> {
    let name = match kind {
        Holder::Quote => "blockquote",
        Holder::Panel(_) => "panel",
        Holder::Expand { .. } => "expand",
        _ => return Err(Refused::NotAllowed),
    };
    let inside = kind.inside(place).filter(|_| place.takes(name));
    let inside = inside.ok_or(Refused::NotAllowed)?;
    // Another kind of panel, or another title.
    if let [Node::Holder(it)] = &nodes[..]
        && std::mem::discriminant(&it.kind) == std::mem::discriminant(kind)
    {
        let mut it = it.clone();
        std::sync::Arc::make_mut(&mut it).set_kind(kind.clone());
        return Ok(vec![Node::Holder(it)]);
    }
    let mut opened = Vec::new();
    open(nodes, &mut opened);
    if !opened.iter().all(|node| fits_in(node, inside)) {
        return Err(Refused::NotAllowed);
    }
    let holder = fit_whole(Node::holder(kind.clone(), opened), place);
    Ok(vec![holder.ok_or(Refused::NotAllowed)?])
}
