//! Columns next to each other.

use std::sync::Arc;

use super::{
    Editor, Refused,
    act::{fit_whole, fits_in},
    blocks::check_depth,
    tree::{self, Holder, Node, Path, Place},
};

/// The most that Confluence takes. It gives layouts of one column too, but nobody can make those.
const MOST: usize = 5;

pub(super) fn new_layout(widths: &[f32]) -> Option<Node> {
    let column = |width: &f32| column(*width, vec![Node::blank()]);
    is_layout(widths).then(|| Node::holder(Holder::Layout, widths.iter().map(column).collect()))
}

fn is_layout(widths: &[f32]) -> bool {
    let fits = |width: &f32| *width > 0. && *width <= 100.;
    (2..=MOST).contains(&widths.len()) && widths.iter().all(fits)
}

pub(super) fn column(width: f32, children: Vec<Node>) -> Node {
    Node::holder(Holder::Column { width }, children)
}

/// Adds the blocks of a column to another one. Nobody misses its empty lines.
fn join(before: &mut Vec<Node>, after: Vec<Node>) {
    if before.iter().all(Node::is_blank) && !after.iter().all(Node::is_blank) {
        *before = after;
    } else if !after.iter().all(Node::is_blank) {
        before.extend(after);
    }
}

impl Editor {
    /// Gives the layout that the selection is in these columns, with widths in percent. When there
    /// are fewer than before, the last ones go into the one before them. Without a layout, the
    /// selected blocks become the first column of a new one.
    pub fn set_layout(&mut self, widths: &[f32]) -> Result<(), Refused> {
        self.once(|it| it.lay_out(widths))
    }

    pub fn can_have_layout(&mut self, widths: &[f32]) -> bool {
        self.would_change(|it| it.lay_out(widths))
    }

    /// The widths of the columns that the caret is in.
    pub fn columns_here(&self) -> Option<Vec<f32>> {
        let (path, _) = self.column_around().ok()?;
        let width = |node: &Node| match node.kind() {
            Some(Holder::Column { width }) => *width,
            _ => 0.,
        };
        Some(self.children(&path).iter().map(width).collect())
    }

    /// The layout that the caret is in.
    pub fn layout_here(&self) -> Option<u64> {
        let (path, _) = self.column_around().ok()?;
        self.node(&path).map(Node::key)
    }

    fn lay_out(&mut self, widths: &[f32]) -> Result<(), Refused> {
        if !is_layout(widths) {
            return Err(Refused::Columns);
        }
        let it = self;
        let [(from, _), (to, _)] = it.ends().ok_or(Refused::Nothing)?;
        if let Some(path) = it.layout_around(&from)
            && to.starts_with(&path)
        {
            let layout = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            while layout.children.len() > widths.len() {
                let last = layout.children.pop();
                let last = last.map_or(Vec::new(), |it| it.children().to_vec());
                if let Some(Node::Holder(column)) = layout.children.last_mut() {
                    join(&mut Arc::make_mut(column).children, last);
                }
            }
            while layout.children.len() < widths.len() {
                layout.children.push(column(0., vec![Node::blank()]));
            }
            it.set_columns(&path, widths);
            let last = [&path[..], &[widths.len() - 1]].concat();
            it.keep_caret_in(&last, true);
            return Ok(());
        }
        let range = from[0]..to[0] + 1;
        let nodes = it.nodes[range.clone()].to_vec();
        if !nodes.iter().all(|node| fits_in(node, Place::Column)) {
            return Err(Refused::NotAllowed);
        }
        let mut columns = vec![column(widths[0], nodes)];
        let others = widths[1..].iter();
        columns.extend(others.map(|width| column(*width, vec![Node::blank()])));
        let layout = fit_whole(Node::holder(Holder::Layout, columns), Place::Document);
        let layout = layout.ok_or(Refused::NotAllowed)?;
        check_depth(0, &layout)?;
        it.nodes.splice(range, [layout]);
        Ok(())
    }

    /// An empty column next to the one with the caret. All of them get the same width.
    pub fn add_column(&mut self, right: bool) -> Result<(), Refused> {
        self.once(|it| {
            let (path, at) = it.column_around()?;
            let layout = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let count = layout.children.len() + 1;
            if count > MOST {
                return Err(Refused::Columns);
            }
            let at = at + usize::from(right);
            layout.children.insert(at, column(0., vec![Node::blank()]));
            it.set_columns(&path, &vec![100. / count as f32; count]);
            it.put_caret_in(&[&path[..], &[at]].concat(), false);
            Ok(())
        })
    }

    /// Takes the column with the caret away. Its blocks go to the one before it, or from the first
    /// one to the next. The last two columns become blocks of the page again.
    pub fn remove_column(&mut self) -> Result<(), Refused> {
        self.once(|it| {
            let (path, at) = it.column_around()?;
            let layout = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let gone = layout.children.remove(at).children().to_vec();
            let count = layout.children.len();
            let to = at.saturating_sub(1);
            if let Some(Node::Holder(column)) = layout.children.get_mut(to) {
                let children = &mut Arc::make_mut(column).children;
                if at == 0 {
                    let next = std::mem::replace(children, gone);
                    join(children, next);
                } else {
                    join(children, gone);
                }
                it.keep_caret_in(&[&path[..], &[to]].concat(), at > 0);
            } else {
                layout.children = vec![column(100., gone)];
            }
            match count {
                0 | 1 => it.open_layout(&path),
                _ => {
                    it.set_columns(&path, &vec![100. / count as f32; count]);
                    Ok(())
                }
            }
        })
    }

    /// Puts the blocks of a layout in its place.
    pub(super) fn open_layout(&mut self, path: &[usize]) -> Result<(), Refused> {
        let mut all = Vec::new();
        for column in self.children(path) {
            join(&mut all, column.children().to_vec());
        }
        if all.is_empty() {
            all.push(Node::blank());
        }
        let first = tree::end_leaf(&all, false).and_then(|path| tree::node_at(&all, &path));
        let first = first.map_or(0, Node::key);
        let (last, parent) = path.split_last().ok_or(Refused::Nothing)?;
        let place = self.place(parent).ok_or(Refused::NotAllowed)?;
        let mut left = Vec::new();
        let all = tree::fit(all, place, &mut left);
        if !left.is_empty() {
            return Err(Refused::NotAllowed);
        }
        if let Some(children) = self.children_mut(parent) {
            children.splice(*last..=*last, all);
        }
        if self.path(self.selection.head.text).is_none() {
            self.put_caret(first, 0);
        }
        Ok(())
    }

    pub(super) fn set_columns(&mut self, path: &[usize], widths: &[f32]) {
        if let Some(layout) = self.holder_mut(path) {
            for (node, width) in layout.children.iter_mut().zip(widths) {
                if let Node::Holder(column) = node {
                    Arc::make_mut(column).set_kind(Holder::Column { width: *width });
                }
            }
        }
    }

    pub(super) fn layout_around(&self, path: &[usize]) -> Option<Path> {
        let is_layout = |depth: &usize| {
            self.node(&path[..*depth]).and_then(Node::kind) == Some(&Holder::Layout)
        };
        let depth = (1..path.len()).rev().find(is_layout)?;
        Some(path[..depth].to_vec())
    }

    /// The layout with the caret, and which of its columns.
    fn column_around(&self) -> Result<(Path, usize), Refused> {
        let path = self.path(self.selection.head.text);
        let path = path.ok_or(Refused::Nothing)?;
        let layout = self.layout_around(&path).ok_or(Refused::Nothing)?;
        let at = path[layout.len()];
        Ok((layout, at))
    }

    fn put_caret_in(&mut self, path: &[usize], end: bool) {
        if let Some(leaf) = tree::end_leaf(self.children(path), end) {
            self.put_caret_at(&[path, &leaf].concat(), end);
        }
    }

    /// Puts the caret in a holder when the block it was in is gone.
    fn keep_caret_in(&mut self, path: &[usize], end: bool) {
        let is_gone = |spot: super::Spot| self.path(spot.text).is_none();
        if is_gone(self.selection.head) || is_gone(self.selection.anchor) {
            self.put_caret_in(path, end);
        }
    }
}
