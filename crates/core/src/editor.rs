//! A document while you edit it: its blocks, the selection, changes and undo.
//! It knows nothing about the screen.

mod act;
mod blocks;
mod charts;
mod comments;
mod find;
mod history;
pub(crate) mod html;
mod layouts;
mod line;
mod links;
mod lists;
mod look;
mod macros;
mod media;
mod paste;
mod steps;
mod table;
mod take;
mod tree;
mod typing;

#[cfg(test)]
mod tests;

use std::{collections::HashMap, ops::Range, time::Instant};

use serde_json::{Value, json};

pub(crate) use self::html::attachments;
pub use self::paste::from_html;
pub(crate) use self::paste::{fit_page, from_html_file};
pub use self::{
    act::web_address,
    blocks::{Heading, To, Turn},
    comments::Lost,
    find::{Find, Hit},
    line::{ATOM, Atom, Line, Span},
    links::{LinkAs, PageAddress},
    media::{MediaAt, NewMedia, OnMedia, Stands},
    paste::{Copied, read_paste, with_new_pictures, without_sources},
    table::{Area, Grid, Lines},
    take::Snapshot,
    tree::{Holder, HolderNode, Node, TextKind, TextNode, Whole, WholeNode},
};
use self::{
    history::History,
    line::MarkList,
    tree::{Path, Place, Shell},
};
use crate::adf::{self, Inline, Marks, PanelKind};

pub struct Editor {
    nodes: Vec<Node>,
    selection: Selection,
    /// The document itself, without its content.
    shell: Shell,
    /// What it started with.
    start: Vec<Node>,
    /// The marks for what is typed next, when they aren't those of the text around it.
    next_marks: Option<MarkList>,
    /// What an input method is still working on.
    composing: Option<(u64, Range<usize>)>,
    history: History,
    /// How many letters with a comment were removed, by the id of the comment.
    missing: HashMap<String, usize>,
    /// The comments that lost their words, until somebody asks.
    lost: Vec<String>,
    /// One line without formatting.
    plain: bool,
    /// On a page of Confluence, where `[Title]` goes to a page.
    page_address: Option<PageAddress>,
}

/// A place for the caret: in a text, or before (0) or after (1) a block that is one piece.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    /// The key of the block.
    pub text: u64,
    /// In bytes, and always between two letters as people see them.
    pub at: usize,
}

/// `head` is where the caret is. The two are equal when nothing is selected.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Selection {
    pub anchor: Spot,
    pub head: Spot,
}

pub enum Act {
    /// Goes over the selection, or over what was being composed.
    Type(String),
    /// Text that an input method is still working on. It takes the place of its previous one,
    /// or of `replaces` in the text with the caret.
    Compose {
        text: String,
        replaces: Option<Range<usize>>,
    },
    Enter,
    LineBreak,
    Back(By),
    Forward(By),
    /// Turns a mark on, or off when the whole selection has it.
    Mark(Mark),
    /// Links the selection, or takes its link away.
    Link(Option<String>),
    Kind(TextKind),
    /// Puts the selected blocks in a list, quote, panel or expand, or takes them out of a list or
    /// quote of that kind. A panel or expand that is there already gets the new kind or title.
    /// `None` takes them out of the innermost one.
    Wrap(Option<Holder>),
    Indent,
    Outdent,
    ClearFormatting,
    Insert(Inline),
    /// Changes the date, status or link at a place. What else Jira wrote on it stays.
    Change(Spot, Inline),
    InsertBlock(NewBlock),
    Paste(Vec<Node>),
    PastePlain(String),
    /// Ticks a task, or the other way around.
    Check(u64),
    /// The title of an expand.
    Title(u64, String),
    Table(TableAct),
    /// Removes a whole block.
    Remove(u64),
    /// Puts normal text in the place of a copy of a synced block.
    Unsync {
        node: u64,
        content: Vec<Node>,
    },
    /// Goes to a paragraph below or above the outermost block, and makes one when there is none.
    Leave {
        below: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum By {
    Letter,
    Word,
    /// Up to a line break. The app knows where a line wraps.
    Line,
}

#[derive(Clone, PartialEq)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Sub,
    Sup,
    /// Such as `#ff5630`. `None` takes it away.
    Colour(Option<String>),
    Background(Option<String>),
}

pub enum NewBlock {
    /// With a header row.
    Table {
        rows: u16,
        columns: u16,
    },
    Panel(PanelKind),
    Expand,
    Rule,
    Code,
    /// A file of this work item. `media` is its id in Atlassian's media store.
    Picture {
        media: String,
        name: String,
        width: u32,
        height: u32,
    },
    /// Columns with these widths in percent, 2 to 5 of them.
    Layout(Vec<f32>),
    /// A macro, from its attributes as they are in the document.
    Macro {
        attrs: Value,
        /// Whether there is text in it.
        body: bool,
    },
    /// Another file of this work item, by the same two.
    File {
        media: String,
        name: String,
    },
}

/// Why nothing happened. The document is as it was.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Refused {
    /// What it was about isn't there, such as a table.
    Nothing,
    /// Jira and Confluence don't allow it in this place.
    NotAllowed,
    /// There is nothing further that way.
    Edge,
    /// A layout has 2 to 5 columns.
    Columns,
    /// A cell over several rows or columns is in the way.
    MergedCells,
    /// Too many blocks in each other.
    TooDeep,
    /// Something that isn't text would get lost.
    WouldLose,
}

/// About the cells that the selection is in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TableAct {
    RowAbove,
    RowBelow,
    ColumnLeft,
    ColumnRight,
    DeleteRow,
    DeleteColumn,
    /// Turns the header row on or off.
    HeaderRow,
    HeaderColumn,
    DeleteTable,
    /// Puts a copy of the rows or columns after them.
    CopyRow,
    CopyColumn,
    /// Past the next one.
    RowUp,
    RowDown,
    ColumnBack,
    ColumnOn,
    Merge,
    Split,
    /// The rows, by the column with the caret.
    Sort {
        descending: bool,
    },
    /// Behind the cells, such as `#deebff`.
    Colour(Option<&'static str>),
    /// Turns the numbers in front of the rows on or off.
    Numbered,
    /// Whether the columns keep their widths on a narrow screen.
    Fixed,
}

impl Editor {
    pub fn new(document: Option<&Value>) -> Editor {
        let document = document.filter(|document| adf::kind(document) == "doc");
        let empty =
            || Shell::from_iter([("type".into(), json!("doc")), ("version".into(), json!(1))]);
        let shell = document.and_then(tree::shell).unwrap_or_else(empty);
        let mut nodes = Node::read_all(document.map_or(&[], adf::content));
        if tree::end_leaf(&nodes, false).is_none() {
            nodes.push(Node::blank());
        }
        let first = tree::end_leaf(&nodes, false).and_then(|path| tree::node_at(&nodes, &path));
        let spot = Spot {
            text: first.map_or(0, Node::key),
            at: 0,
        };
        Editor {
            start: nodes.clone(),
            nodes,
            selection: Selection {
                anchor: spot,
                head: spot,
            },
            shell,
            next_marks: None,
            composing: None,
            history: History::default(),
            missing: HashMap::new(),
            lost: Vec::new(),
            plain: false,
            page_address: None,
        }
    }

    /// For a text that can't have formatting, such as a summary. It stays one line, Markdown stays
    /// as it was typed, and acts for anything else do nothing.
    pub fn plain(text: &str) -> Editor {
        let line = Line::plain(act::clean(text).replace('\n', " "));
        let mut editor = Editor::new(None);
        editor.nodes = vec![Node::text(TextKind::Paragraph, line)];
        editor.start = editor.nodes.clone();
        editor.plain = true;
        editor.put_caret(editor.nodes[0].key(), 0);
        editor
    }

    /// `None` when there is nothing in it.
    pub fn document(&self) -> Option<Value> {
        (!is_nothing(&self.nodes)).then(|| self.as_document(&self.nodes))
    }

    /// Whether nobody wrote anything. Spaces, and lists, quotes and headings without words, count
    /// as nothing too.
    pub fn is_empty(&self) -> bool {
        self.nodes.iter().all(has_no_words)
    }

    fn as_document(&self, nodes: &[Node]) -> Value {
        let mut document = self.shell.clone();
        let content = nodes.iter().map(Node::json).collect();
        document.insert("content".into(), Value::Array(content));
        document.into()
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Whether it differs from what it started with, apart from what Jira changes by itself.
    pub fn changed(&self) -> bool {
        if is_nothing(&self.nodes) || is_nothing(&self.start) {
            return is_nothing(&self.nodes) != is_nothing(&self.start);
        }
        let (before, after) = history::equal_ends(&self.start, &self.nodes);
        let middle = |nodes: &[Node]| self.as_document(&nodes[before..nodes.len() - after]);
        !adf::same(&middle(&self.start), &middle(&self.nodes))
    }

    pub fn act(&mut self, act: Act, now: Instant) {
        let act = if self.plain {
            match act::in_one_line(act) {
                Some(act) => act,
                None => return,
            }
        } else {
            act
        };
        let is_typing = matches!(act, Act::Type(_));
        let is_composing = matches!(act, Act::Compose { .. });
        let before = (self.nodes.clone(), self.selection);
        let merge = if self.composing.is_some() {
            is_composing || is_typing
        } else {
            is_typing && self.goes_on_typing(&act, now)
        };
        if !is_composing && !is_typing {
            self.composing = None;
        }
        self.apply(act);
        self.settle(&before.0);
        self.record(before, merge);
        if is_typing {
            self.history.typed(self.selection.head, now);
            let before = (self.nodes.clone(), self.selection);
            if !self.plain && self.convert() {
                self.settle(&before.0);
                self.record(before, false);
            }
        }
    }

    /// An act that was chosen from a menu: what was typed for it, from a place up to the caret,
    /// goes away in the same step.
    pub fn act_over(&mut self, from: Spot, act: Act) {
        if self.plain {
            return;
        }
        let before = (self.nodes.clone(), self.selection);
        self.composing = None;
        self.selection.anchor = self.fix(from);
        self.delete_selection();
        self.apply(act);
        self.settle(&before.0);
        self.record(before, false);
    }

    /// Something that is one step of undo, or that is refused and then changes nothing.
    fn once<T>(
        &mut self,
        change: impl FnOnce(&mut Editor) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        self.once_with(false, change)
    }

    /// The same. `merge`: as part of the last step.
    fn once_with<T>(
        &mut self,
        merge: bool,
        change: impl FnOnce(&mut Editor) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        if self.plain {
            return Err(Refused::NotAllowed);
        }
        let before = (self.nodes.clone(), self.selection);
        let typing = (self.next_marks.clone(), self.composing.take());
        let done = change(self);
        if done.is_err() {
            (self.nodes, self.selection) = before;
            (self.next_marks, self.composing) = typing;
            return done;
        }
        self.settle(&before.0);
        self.record(before, merge);
        done
    }

    /// Whether a change works and leaves something different. Nothing happens.
    fn would_change(&mut self, change: impl FnOnce(&mut Editor) -> Result<(), Refused>) -> bool {
        if self.plain {
            return false;
        }
        let nodes = self.nodes.clone();
        let (selection, typing) = (self.selection, self.next_marks.clone());
        let composing = self.composing.clone();
        let is_done = change(self).is_ok();
        let new = std::mem::replace(&mut self.nodes, nodes);
        (self.selection, self.next_marks, self.composing) = (selection, typing, composing);
        let (start, end) = history::equal_ends(&self.nodes, &new);
        let middle = |nodes: &[Node]| nodes[start..nodes.len() - end].to_vec();
        is_done && !history::same_text(&middle(&self.nodes), &middle(&new))
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn select(&mut self, selection: Selection) {
        let selection = Selection {
            anchor: self.fix(selection.anchor),
            head: self.fix(selection.head),
        };
        if selection == self.selection {
            return;
        }
        if let Some((key, range)) = &self.composing {
            let inside =
                |spot: Spot| spot.text == *key && (range.start..=range.end).contains(&spot.at);
            if !inside(selection.anchor) || !inside(selection.head) {
                self.composing = None;
            }
        }
        self.selection = selection;
        if self.composing.is_none() {
            self.next_marks = None;
        }
    }

    /// What an input method is still working on: the key of its text, and where it is.
    pub fn composing(&self) -> Option<(u64, Range<usize>)> {
        self.composing.clone()
    }

    /// The input method is done, and its text stays as it is.
    pub fn stop_composing(&mut self) {
        self.composing = None;
    }

    /// What is on for the whole selection, or for what is typed next.
    pub fn marks(&self) -> Marks {
        if self.selection.anchor == self.selection.head {
            let marks = self.typing_marks();
            let mut marks = adf::marks_of(&marks);
            if let Some((_, _, url)) = self.link_around() {
                marks.link = Some(url);
            }
            return marks;
        }
        let mut all: Option<Marks> = None;
        for (path, range) in self.covered() {
            let Some(text) = self.text_at(&path) else {
                continue;
            };
            for (part, marks) in text.line.segments(range) {
                if text.line.atom_at(part.start).is_some() || &text.line.text[part] == "\n" {
                    continue;
                }
                let marks = adf::marks_of(&marks);
                all = Some(match all {
                    None => marks,
                    Some(all) => in_both(all, marks),
                });
            }
        }
        all.unwrap_or_default()
    }

    /// The `/ta`, `@ki` or `:smi` right before the caret, for a menu: where the sign is, and what
    /// comes after it.
    pub fn typed_before(&self, sign: char) -> Option<(Spot, String)> {
        self.typed_after(sign.encode_utf8(&mut [0; 4]))
    }

    /// The same for a sign of several letters, such as `//`.
    pub fn typed_after(&self, sign: &str) -> Option<(Spot, String)> {
        let head = self.selection.head;
        let text = self.text_with(head.text)?;
        if self.selection.anchor != head || text.is_code() {
            return None;
        }
        let before = &text.line.text[..head.at];
        let at = before.rfind(sign)?;
        let word = &before[at + sign.len()..];
        let previous = before[..at].chars().next_back();
        let starts = previous.is_none_or(|c| c.is_whitespace() || c == ATOM || "([{".contains(c));
        // A name can have spaces in it.
        let fits = |c: char| match sign {
            ":" => c.is_alphanumeric() || "_+-".contains(c),
            _ => c != ATOM && c != '\n',
        };
        let one_name = !word.starts_with(' ') && !word.contains("  ") && word.len() <= 60;
        let code = adf::marks_of(&text.line.marks_of_letter(at)).code;
        let spot = Spot {
            text: head.text,
            at,
        };
        (starts && one_name && !code && word.chars().all(fits)).then(|| (spot, word.into()))
    }

    // For the other files.

    fn path(&self, key: u64) -> Option<Path> {
        tree::find(&self.nodes, key)
    }

    fn node(&self, path: &[usize]) -> Option<&Node> {
        tree::node_at(&self.nodes, path)
    }

    fn text_at(&self, path: &[usize]) -> Option<&TextNode> {
        match self.node(path) {
            Some(Node::Text(it)) => Some(it),
            _ => None,
        }
    }

    fn text_with(&self, key: u64) -> Option<&TextNode> {
        self.text_at(&self.path(key)?)
    }

    fn text_mut(&mut self, path: &[usize]) -> Option<&mut TextNode> {
        match tree::node_at_mut(&mut self.nodes, path) {
            Some(Node::Text(it)) => Some(tree::change(it)),
            _ => None,
        }
    }

    fn holder_at(&self, path: &[usize]) -> Option<&HolderNode> {
        match self.node(path) {
            Some(Node::Holder(it)) => Some(it),
            _ => None,
        }
    }

    fn holder_mut(&mut self, path: &[usize]) -> Option<&mut HolderNode> {
        match tree::node_at_mut(&mut self.nodes, path) {
            Some(Node::Holder(it)) => Some(std::sync::Arc::make_mut(it)),
            _ => None,
        }
    }

    /// What is in a holder, or in the document itself.
    fn children(&self, path: &[usize]) -> &[Node] {
        match path {
            [] => &self.nodes,
            _ => self.node(path).map_or(&[], Node::children),
        }
    }

    fn children_mut(&mut self, path: &[usize]) -> Option<&mut Vec<Node>> {
        match path {
            [] => Some(&mut self.nodes),
            _ => self.holder_mut(path).map(|holder| &mut holder.children),
        }
    }

    /// What kind of place a holder is, if any block can be in it.
    fn place(&self, path: &[usize]) -> Option<Place> {
        let mut place = Some(Place::Document);
        let mut nodes = &self.nodes[..];
        let mut outer = Place::Document;
        for i in path {
            let Some(Node::Holder(it)) = nodes.get(*i) else {
                return None;
            };
            place = it.kind.inside(outer);
            outer = place.unwrap_or(outer);
            nodes = &it.children;
        }
        place
    }

    fn put_caret(&mut self, text: u64, at: usize) {
        let spot = Spot { text, at };
        self.selection = Selection {
            anchor: spot,
            head: spot,
        };
        self.next_marks = None;
    }

    /// At the start or end of a leaf.
    fn put_caret_at(&mut self, path: &[usize], end: bool) {
        if let Some(node) = self.node(path) {
            self.put_caret(node.key(), if end { len(node) } else { 0 });
        }
    }

    /// The selection in the order of the document, with the paths of its two leaves.
    fn ends(&self) -> Option<[(Path, usize); 2]> {
        let Selection { anchor, head } = self.selection;
        let mut ends = [anchor, head].map(|spot| Some((self.path(spot.text)?, spot.at)));
        ends.sort();
        let [from, to] = ends;
        Some([from?, to?])
    }

    /// The texts in the selection, each with the part that is selected.
    fn covered(&self) -> Vec<(Path, Range<usize>)> {
        if let Some(cells) = self.selected_cells() {
            let leaves = cells.cells().into_iter().flat_map(|cell| self.leaves(cell));
            let whole = leaves.filter_map(|path| {
                let end = self.text_at(&path)?.line.text.len();
                Some((path, 0..end))
            });
            return whole.collect();
        }
        let Some([from, to]) = self.ends() else {
            return Vec::new();
        };
        let mut covered = Vec::new();
        let mut next = Some(from.0.clone());
        while let Some(path) = next.filter(|path| *path <= to.0) {
            if let Some(text) = self.text_at(&path) {
                let start = if path == from.0 { from.1 } else { 0 };
                let end = if path == to.0 {
                    to.1
                } else {
                    text.line.text.len()
                };
                covered.push((path.clone(), start..end));
            }
            next = tree::next_leaf(&self.nodes, &path, true);
        }
        covered
    }

    /// The marks that a letter gets when it's typed now.
    fn typing_marks(&self) -> MarkList {
        if let Some(marks) = &self.next_marks {
            return marks.clone();
        }
        let from = self.ends().map(|[from, _]| from);
        let marks = from.and_then(|(path, at)| {
            let line = &self.text_at(&path)?.line;
            if self.selection.anchor == self.selection.head {
                return Some(line.marks_at(at));
            }
            // Over a selection it looks like the first letter of it.
            (at < line.text.len()).then(|| line.marks_of_letter(at))
        });
        marks.unwrap_or_default()
    }

    /// The link that the caret is in: the path of its text, where it is, and its address.
    fn link_around(&self) -> Option<(Path, Range<usize>, String)> {
        let head = self.selection.head;
        let path = self.path(head.text)?;
        let spans = &self.text_at(&path)?.line.spans;
        let touches = |span: &&Span| {
            span.marks.link.is_some() && (span.range.start..=span.range.end).contains(&head.at)
        };
        let url = spans.iter().find(touches)?.marks.link.clone()?;
        let same = spans
            .iter()
            .filter(|span| span.marks.link.as_ref() == Some(&url));
        // One link can have a bold word in the middle.
        let mut range: Option<Range<usize>> = None;
        for span in same {
            match &mut range {
                Some(range) if range.end == span.range.start => range.end = span.range.end,
                Some(range) if range.end >= head.at => break,
                _ => range = Some(span.range.clone()),
            }
        }
        Some((path, range?, url))
    }
}

/// How long a leaf is. A block that is one piece has a place before and one after it.
fn len(node: &Node) -> usize {
    match node {
        Node::Text(it) => it.line.text.len(),
        _ => 1,
    }
}

fn is_nothing(nodes: &[Node]) -> bool {
    nodes.iter().all(Node::is_blank)
}

fn in_both(a: Marks, b: Marks) -> Marks {
    let both = |a: Option<String>, b: Option<String>| a.filter(|a| Some(a) == b.as_ref());
    Marks {
        bold: a.bold && b.bold,
        italic: a.italic && b.italic,
        underline: a.underline && b.underline,
        strike: a.strike && b.strike,
        code: a.code && b.code,
        sub: a.sub && b.sub,
        sup: a.sup && b.sup,
        colour: both(a.colour, b.colour),
        background: both(a.background, b.background),
        link: both(a.link, b.link),
        comments: a
            .comments
            .into_iter()
            .filter(|it| b.comments.contains(it))
            .collect(),
        change: None,
    }
}

fn has_no_words(node: &Node) -> bool {
    match node {
        Node::Text(it) => it.line.atoms.is_empty() && it.line.text.trim().is_empty(),
        Node::Holder(it) => {
            let is_plain = matches!(
                it.kind,
                Holder::Bullets
                    | Holder::Numbers { .. }
                    | Holder::Item
                    | Holder::Tasks
                    | Holder::Quote
            );
            is_plain && node.children().iter().all(has_no_words)
        }
        _ => false,
    }
}
