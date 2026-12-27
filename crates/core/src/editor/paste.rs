//! Copying and pasting.

use std::ops::Range;

use super::{
    Act, Editor, TextNode,
    act::{empty_cells, is_part, web_address},
    comments::without_comments,
    html,
    line::Line,
    lists::same_list,
    tree::{self, Holder, Node, Path, Place, TextKind, fit, has_macro},
};
use crate::{
    adf::{self, synced},
    edits::{new_ids, picture_names},
};

/// Html that is larger than this isn't read. Its text still is.
pub(super) const LARGEST: usize = 8 << 20;

/// What goes to the clipboard. The app keeps `nodes` next to it for pasting in Jirst itself.
#[derive(Clone, Default)]
pub struct Copied {
    pub plain: String,
    pub html: String,
    pub nodes: Vec<Node>,
}

impl Copied {
    pub(super) fn of(nodes: Vec<Node>) -> Self {
        Self {
            plain: plain(&nodes),
            html: html::write(&nodes),
            nodes,
        }
    }

    /// As a text of its own. Pictures belong to their work item, so their names take their place.
    /// Comments belong to their page.
    pub fn document(&self) -> serde_json::Value {
        let nodes = with_new_pictures(self.nodes.clone(), &mut |_, _| None);
        let nodes = without_comments(&nodes, &|_| true);
        let content: Vec<_> = nodes.iter().map(Node::json).collect();
        serde_json::json!({"type": "doc", "version": 1, "content": content})
    }
}

/// What another program put on the clipboard: Markdown, or the html of a browser or office program.
pub fn read_paste(plain: &str, html: Option<&str>) -> Vec<Node> {
    if let Some(html) = html.filter(|html| html.len() <= LARGEST) {
        let nodes = in_document(html::read(html));
        // Code editors give html too, but only for the colours. Then the text says more.
        if nodes.iter().any(is_formatted) || plain.trim().is_empty() {
            return nodes;
        }
    }
    in_document(adf::from_pasted(plain))
}

/// A document of what is in html. Without scripts, and without pictures from elsewhere.
pub fn from_html(html: &str) -> serde_json::Value {
    let nodes = in_document(html::read(&html[..html.floor_char_boundary(LARGEST)]));
    let content: Vec<_> = nodes.iter().map(Node::json).collect();
    serde_json::json!({"type": "doc", "version": 1, "content": content})
}

/// A page from a html file. `None` when it is too large for one.
pub(crate) fn from_html_file(html: &str) -> Option<html::File> {
    let mut file = html::read_file(html)?;
    file.blocks = fit_page(file.blocks);
    Some(file)
}

/// Blocks as a page takes them.
pub(crate) fn fit_page(blocks: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    in_document(blocks).iter().map(Node::json).collect()
}

/// For a text that goes to another work item: Jira refuses its pictures there. `f` gets the id and
/// name of each, and gives the id of a new file for it. Otherwise the name takes its place.
/// The source of a synced block becomes normal text too.
pub fn with_new_pictures(
    nodes: Vec<Node>,
    f: &mut dyn FnMut(&str, &str) -> Option<String>,
) -> Vec<Node> {
    let nodes = without_sources(nodes);
    let mut content = nodes.iter().map(Node::json).collect();
    match new_ids(&mut content, f) {
        true => Node::read_all(content.as_array().map_or(&[], |it| it)),
        false => nodes,
    }
}

/// For a text that goes to another field. The source of a synced block becomes normal text: with two
/// of them, the copies could follow the wrong one.
pub fn without_sources(nodes: Vec<Node>) -> Vec<Node> {
    unsynced(nodes, &mut |_| true)
}

fn unsynced(nodes: Vec<Node>, f: &mut dyn FnMut(&str) -> bool) -> Vec<Node> {
    let mut content = nodes.iter().map(Node::json).collect();
    match synced::without_sources(&mut content, f) {
        true => Node::read_all(content.as_array().map_or(&[], |it| it)),
        false => nodes,
    }
}

fn in_document(content: Vec<serde_json::Value>) -> Vec<Node> {
    let nodes = Node::read_all(&content).iter().map(Node::copy).collect();
    let mut left = Vec::new();
    let mut nodes = fit(nodes, Place::Document, &mut left);
    nodes.append(&mut left);
    nodes
}

pub(super) fn depth(node: &Node) -> usize {
    1 + node.children().iter().map(depth).max().unwrap_or(0)
}

fn is_formatted(node: &Node) -> bool {
    match node {
        Node::Text(it) => {
            it.kind != TextKind::Paragraph || !it.line.spans.is_empty() || !it.line.atoms.is_empty()
        }
        _ => true,
    }
}

impl Editor {
    pub fn copy(&self) -> Copied {
        Copied::of(self.selected())
    }

    /// The selected part of the document, with whole tables.
    pub(super) fn selected(&self) -> Vec<Node> {
        let Some([(from, start), (to, end)]) = self.ends() else {
            return Vec::new();
        };
        let all = [false, true].map(|last| tree::end_leaf(&self.nodes, last));
        let is_all = start == 0
            && all == [Some(from.clone()), Some(to.clone())]
            && self.node(&to).is_some_and(|node| end == super::len(node));
        if is_all && (start < end || from != to) {
            return self.nodes.clone();
        }
        if let Some(table) = self.copied_cells() {
            return vec![table];
        }
        if from == to {
            let node = self.node(&from).cloned();
            return match node {
                Some(Node::Text(it)) if start < end => {
                    let line = it.line.slice(start..end);
                    // A part of a title isn't a title.
                    let whole = line.text.len() == it.line.text.len();
                    let stays = matches!(it.kind, TextKind::Heading(_) | TextKind::Code { .. });
                    vec![if whole && stays {
                        Node::Text(it)
                    } else {
                        Node::text(TextKind::Paragraph, line)
                    }]
                }
                Some(Node::Whole(it)) if start < end => vec![Node::Whole(it)],
                _ => Vec::new(),
            };
        }
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let mut depth = common;
        // Not only the rows of a table, or the items of a list.
        while self.place(&from[..depth]).is_none() {
            depth -= 1;
        }
        keep(
            self.children(&from[..depth]),
            Some((&from[depth..], start)),
            Some((&to[depth..], end)),
        )
    }

    pub(super) fn paste(&mut self, nodes: Vec<Node>) {
        let nodes: Vec<_> = nodes.iter().map(Node::copy).collect();
        if nodes.is_empty() {
            return;
        }
        // An address over a selected text makes that a link.
        if let [Node::Text(it)] = &nodes[..]
            && it.line.atoms.is_empty()
            && self.selection.anchor.text == self.selection.head.text
            && self.selection.anchor.at != self.selection.head.at
            && self
                .text_with(self.selection.head.text)
                .is_some_and(|it| !it.is_code())
            && let Some(url) = web_address(&it.line.text)
        {
            return self.apply(Act::Link(Some(url)));
        }
        self.delete_selection();
        // A source that is still here stays the only one. One that was cut goes back as it was.
        let mut here = None;
        let mut nodes = unsynced(nodes, &mut |id| {
            let read = || synced::sources(&self.nodes.iter().map(Node::json).collect());
            !here.get_or_insert_with(read).insert(id.into())
        });
        // Cells go into the cells that are there. One alone is only what is in it.
        let is_code = self
            .text_with(self.selection.head.text)
            .is_some_and(TextNode::is_code);
        let mut into_cells = false;
        let mut filled = nodes.iter().filter(|it| !it.is_blank());
        if let (Some(Node::Holder(table)), None) = (filled.next(), filled.next())
            && table.kind == Holder::Table
            && !is_code
            && self.table().is_some()
        {
            // The table around them stays behind, so a chart in them goes on with the one it has.
            let mut table = table.clone();
            std::sync::Arc::make_mut(&mut table).children =
                self.renew_links(table.children.clone());
            match &table.children[..] {
                // An empty cell takes it whole, also a macro that can't come in at a caret.
                [row]
                    if row.children().len() == 1
                        && !(has_macro(row) && self.is_in_empty_cell()) =>
                {
                    nodes = row.children()[0].children().to_vec();
                    into_cells = true;
                }
                _ if self.paste_cells(&table) => return,
                _ => {}
            }
        }
        if !into_cells {
            nodes = self.renew_links(nodes);
        }
        let Some((path, at)) = self.caret_text() else {
            return;
        };
        let Some(text) = self.text_at(&path) else {
            return;
        };
        if text.is_code() {
            return self.put_line(Line::plain(plain(&nodes)));
        }
        // Lists can be pasted in each other again and again.
        if path.len() + nodes.iter().map(depth).max().unwrap_or(0) > tree::DEEPEST {
            return self.put_line(Line::plain(plain(&nodes)));
        }
        let (key, blank, end) = (text.key, text.line.is_empty(), text.line.text.len());
        let is_paragraph = text.kind == TextKind::Paragraph;
        if let [Node::Text(it)] = &nodes[..]
            && !(blank && is_paragraph)
        {
            return self.put_line(it.line.clone());
        }
        if self.paste_items(&path, at, &nodes) {
            return;
        }
        // The first and last paragraph go on in the text that is there.
        if at > 0
            && let Some(Node::Text(it)) = nodes.first()
            && it.kind == TextKind::Paragraph
        {
            let line = it.line.clone();
            nodes.remove(0);
            self.put_line(line);
        }
        let Some(last) = tree::end_leaf(&nodes, true) else {
            return;
        };
        let last = tree::node_at(&nodes, &last).map_or(0, Node::key);
        let tail = (at < end).then_some(key);
        let tail = self.insert_blocks(nodes).filter(|_| tail.is_some());
        self.end_paste(last, tail);
    }

    /// Puts the caret after what was pasted, and the text that came after it right behind.
    fn end_paste(&mut self, last: u64, tail: Option<u64>) {
        let Some(path) = self.path(last) else {
            return;
        };
        self.put_caret_at(&path, true);
        let selection = self.selection;
        if let Some(tail) = tail
            && self.text_at(&path).is_some_and(|it| !it.is_code())
            && self.join(last, tail)
        {
            self.selection = selection;
        }
    }

    /// Items of a list that are pasted in a list belong to that one.
    fn paste_items(&mut self, path: &Path, at: usize, nodes: &[Node]) -> bool {
        let [Node::Holder(pasted)] = nodes else {
            return false;
        };
        let depth = match self.node(&path[..path.len() - 1]).and_then(Node::kind) {
            Some(Holder::Item) if path[path.len() - 1] == 0 => path.len() - 2,
            Some(Holder::Tasks | Holder::Decisions) => path.len() - 1,
            _ => return false,
        };
        let is_text = |kind: &Holder| matches!(kind, Holder::Tasks | Holder::Decisions);
        let Some(list) = self.holder_at(&path[..depth]) else {
            return false;
        };
        let fits = same_list(&list.kind, &pasted.kind)
            || pasted.kind.is_list() && !is_text(&list.kind) && !is_text(&pasted.kind);
        let Some(text) = self.text_at(path).filter(|_| fits) else {
            return false;
        };
        let (blank, end) = (text.line.is_empty(), text.line.text.len());
        let last = tree::end_leaf(&pasted.children, true);
        let last = last.and_then(|path| tree::node_at(&pasted.children, &path));
        let last = last.map_or(0, Node::key);
        let alone = depth + 1 == path.len() || self.children(&path[..path.len() - 1]).len() == 1;
        let mut tail = None;
        if at < end {
            self.apply(Act::Enter);
            tail = Some(self.selection.head.text);
        }
        // An item with nothing in it makes way, also the first half of one that was split.
        let index = path[depth];
        let from = index + usize::from(at > 0 || !(blank || at < end) || !alone && blank);
        if let Some(items) = self.children_mut(&path[..depth]) {
            items.splice(from..index + 1, pasted.children.iter().cloned());
        }
        self.end_paste(last, tail);
        true
    }

    /// As it was typed, without Markdown.
    pub(super) fn paste_plain(&mut self, text: &str) {
        let text = super::act::clean(text);
        let caret = self.selection.head.text;
        self.delete_selection();
        let is_code = self.text_with(caret).is_some_and(TextNode::is_code);
        let marks = self.typing_marks();
        if is_code {
            return self.put_line(Line::plain(text));
        }
        let paragraph = |text: &str| {
            let line = Line::marked(text.trim_matches('\n'), &marks);
            Node::text(TextKind::Paragraph, line)
        };
        let paragraphs = text
            .split("\n\n")
            .filter(|it| !it.trim_matches('\n').is_empty());
        let nodes: Vec<_> = paragraphs.map(paragraph).collect();
        self.paste(nodes);
    }
}

type End<'a> = Option<(&'a [usize], usize)>;

/// The part of some blocks between two places.
fn keep(nodes: &[Node], from: End, to: End) -> Vec<Node> {
    let first = from.map_or(0, |(path, _)| path[0]);
    let last = to.map_or(nodes.len(), |(path, _)| path[0] + 1);
    let mut out = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        if !(first..last).contains(&i) {
            // A table or layout keeps its shape.
            if is_part(node) {
                let mut node = node.clone();
                empty_cells(&mut node);
                out.push(node);
            }
            continue;
        }
        let from = from.filter(|(path, _)| path[0] == i);
        let to = to.filter(|(path, _)| path[0] == i);
        match node {
            _ if from.is_none() && to.is_none() => out.push(node.clone()),
            Node::Text(it) => {
                let all = it.line.text.len();
                let range: Range<usize> = from.map_or(0, |it| it.1)..to.map_or(all, |it| it.1);
                if range.is_empty() && all > 0 {
                    continue;
                }
                let mut it = it.clone();
                if range != (0..all) {
                    let text = tree::change(&mut it);
                    text.line = text.line.slice(range);
                }
                out.push(Node::Text(it));
            }
            Node::Whole(_) => {
                if from.is_none_or(|it| it.1 == 0) && to.is_none_or(|it| it.1 == 1) {
                    out.push(node.clone());
                }
            }
            Node::Holder(it) => {
                let inside = |end: End<'_>| end.map(|(path, at)| (path[1..].to_vec(), at));
                let (from, to) = (inside(from), inside(to));
                let from = from.as_ref().map(|(path, at)| (&path[..], *at));
                let to = to.as_ref().map(|(path, at)| (&path[..], *at));
                let mut children = keep(&it.children, from, to);
                if children.is_empty() {
                    if !matches!(it.kind, Holder::Cell { .. } | Holder::Column { .. }) {
                        continue;
                    }
                    children.push(Node::blank());
                }
                let mut it = it.clone();
                std::sync::Arc::make_mut(&mut it).children = children;
                out.push(Node::Holder(it));
            }
        }
    }
    out
}

/// Only the words, a line per block.
pub(super) fn plain(nodes: &[Node]) -> String {
    let mut lines = Vec::new();
    for node in nodes {
        match node {
            Node::Text(it) => lines.push(if it.is_code() {
                it.line.text.clone()
            } else {
                it.line.words()
            }),
            Node::Holder(it) if it.kind == Holder::Row => {
                let cells = it.children.iter().map(|cell| plain(cell.children()));
                lines.push(cells.collect::<Vec<_>>().join("\t"));
            }
            Node::Holder(it) => {
                if let Holder::Expand { title } = &it.kind
                    && !title.is_empty()
                {
                    lines.push(title.clone());
                }
                lines.push(plain(&it.children));
            }
            Node::Whole(it) => {
                let words = adf::plain(&it.raw);
                // Without its name, nothing would be on the clipboard for a picture alone.
                match words.is_empty() {
                    true => lines.extend(picture_names(&serde_json::json!([it.raw]))),
                    false => lines.push(words),
                }
            }
        }
    }
    lines.join("\n")
}
