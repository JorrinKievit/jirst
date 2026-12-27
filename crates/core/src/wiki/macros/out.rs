//! What comes out of a macro, and the same as ordinary blocks and in words.

use std::{any::Any, sync::Arc};

use chrono::{DateTime, Utc};

use super::{Chart, Contents, SearchBox, WorkAsked, preview::text, written};
use crate::{
    adf::{Block, Cell as BlockCell, Inline, Look, Marks},
    wiki::{Kind, find::Filters},
};

/// What a macro shows.
#[derive(Clone)]
pub enum Out {
    /// A list of content.
    Pages(Pages),
    /// Ordinary text. Nothing at all for an anchor, which nobody sees.
    Doc(Vec<Block>),
    People(Vec<Person>),
    Labels(Vec<Label>),
    Table(Table),
    Contents(Contents),
    Search(SearchBox),
    Chart(Chart),
    /// About work items, which are in another copy: see [`WorkAsked::answer`].
    Work(WorkAsked),
    /// A gadget of before, by its name. Nothing can work these out any more.
    Gadget(String),
    /// For a macro that brings its own view, so that nobody has to add to this list.
    Own {
        name: &'static str,
        value: Arc<dyn Any + Send + Sync>,
        plain: Vec<Block>,
    },
    /// It can't be shown, with a sentence for the screen that says why.
    Problem(String),
    /// Only Confluence can work it out, see [`Converter`](super::Converter).
    Ask,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Pages {
    /// What stands above it.
    pub title: Option<String>,
    /// What this is a list of, such as "Content with the label vat".
    pub name: String,
    pub listing: Listing,
    pub rows: Vec<Row>,
    /// There is more than the macro may show.
    pub more: bool,
    /// What can be missing, as a sentence. `None` when the list is complete.
    pub gaps: Option<&'static str>,
    /// What to say when there are no rows.
    pub empty: &'static str,
}

/// How a list looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Listing {
    Bullets,
    /// The first level as headings of this size.
    Headings(u8),
    /// A tree that opens and closes.
    Tree {
        /// How many levels are open at first.
        open: usize,
        /// Has a box that searches below the same content.
        search: bool,
        /// Has "Expand all" and "Collapse all".
        all: bool,
    },
    /// Blog posts below each other, with their texts.
    Posts,
    /// What happened: title, who and when.
    Updates,
    /// The same, by person with their picture.
    ByPerson,
    /// The same in a narrow column, without who.
    Narrow,
    /// Boxes in a grid. Width and height in pixels.
    Grid {
        columns: usize,
        width: u32,
        height: u32,
    },
    /// By first letter, see [`Row::group`].
    Letters,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Row {
    /// The content that it goes to.
    pub id: u64,
    pub kind: Kind,
    pub live: bool,
    pub emoji: Option<String>,
    /// Of the content, or the name of a file.
    pub title: String,
    pub entry: Entry,
    /// 0 at the top.
    pub level: usize,
    pub address: String,
    /// The name of its space, when the list says it.
    pub space: Option<String>,
    /// Empty when the list doesn't say them.
    pub labels: Vec<String>,
    /// Who and when, for a list that says it.
    pub by: Option<Person>,
    pub at: Option<DateTime<Utc>>,
    pub happened: Option<Happened>,
    /// A part of its text, or all of it. Empty when it has none or the list doesn't show any.
    /// `None` when Jirst doesn't have the text yet, and at the end of a very long list, which says
    /// so in [`Pages::gaps`].
    pub preview: Option<Vec<Block>>,
    pub group: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Content,
    /// Someone commented on it.
    Comment,
    /// A file on it, by its id.
    File(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Happened {
    Created,
    Updated,
    Commented,
    Attached,
}

impl Happened {
    /// For "updated by Kim".
    pub fn words(self) -> &'static str {
        match self {
            Happened::Created => "created",
            Happened::Updated => "updated",
            Happened::Commented => "commented on",
            Happened::Attached => "attached",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    /// The account id.
    pub id: String,
    /// `None` when Jirst never saw it.
    pub name: Option<String>,
}

impl Person {
    pub fn words(&self) -> &str {
        self.name.as_deref().unwrap_or("Someone")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub name: String,
    /// How much content has it.
    pub count: Option<usize>,
}

#[derive(Clone)]
pub struct Table {
    /// Such as "Content with the label vat".
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<TableRow>,
    pub more: bool,
    /// What finds all of it on the page "Search".
    pub search: Filters,
    pub gaps: Option<&'static str>,
    pub empty: &'static str,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct TableRow {
    /// The content that it is about, and where that is.
    pub id: u64,
    pub address: String,
    pub cells: Vec<Cell>,
}

/// Typed, so that a column of numbers sorts as numbers.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub enum Cell {
    /// Goes to the content of its row.
    Title(String),
    Person(Option<Person>),
    When(Option<DateTime<Utc>>),
    Number(u64),
    /// Out of a table that someone wrote. `None` when that has no number there.
    Amount {
        value: Option<f64>,
        unit: Option<String>,
    },
    Text(Vec<Block>),
}

pub(super) fn paragraph(words: &str) -> Block {
    Block::paragraph(vec![text(words)])
}

pub(super) fn bold(words: &str) -> Inline {
    Inline::Text {
        text: words.into(),
        marks: Marks {
            bold: true,
            ..Marks::default()
        },
    }
}

fn linked(words: &str, address: &str) -> Inline {
    Inline::Text {
        text: words.into(),
        marks: Marks {
            link: (!address.is_empty()).then(|| address.into()),
            ..Marks::default()
        },
    }
}

pub(super) fn bullets(items: Vec<Vec<Block>>) -> Block {
    Block::List { first: None, items }
}

/// Deeper than this nobody can read it, and what draws or copies blocks calls itself per level.
const DEEPEST: usize = 30;

/// Items with their levels as lists in lists.
pub(super) fn nested(items: impl IntoIterator<Item = (usize, Vec<Block>)>) -> Vec<Block> {
    // What is still open, from the outside in: the level of its items and the items.
    let mut open: Vec<(usize, Vec<Vec<Block>>)> = Vec::new();
    let close = |open: &mut Vec<(usize, Vec<Vec<Block>>)>| {
        if open.len() > 1
            && let Some((_, items)) = open.pop()
            && let Some(item) = open.last_mut().and_then(|it| it.1.last_mut())
        {
            item.push(bullets(items));
        }
    };
    for (level, blocks) in items {
        let level = level.min(DEEPEST);
        while open.len() > 1 && open.last().is_some_and(|it| it.0 > level) {
            close(&mut open);
        }
        match open.last_mut() {
            Some((last, items)) if *last >= level => items.push(blocks),
            _ => open.push((level, vec![blocks])),
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().map(|it| bullets(it.1)).into_iter().collect()
}

fn day(at: DateTime<Utc>) -> String {
    at.format("%-d %b %Y").to_string()
}

impl Out {
    /// The same result as ordinary blocks: for an export, the clipboard, and what is in it for a
    /// screen reader. Empty for [`Out::Ask`], which has to be asked first, and for an anchor.
    pub fn plain(&self) -> Vec<Block> {
        match self {
            Out::Pages(it) => it.plain(),
            Out::Doc(blocks) => blocks.clone(),
            Out::People(all) if all.is_empty() => vec![paragraph("There is nobody to show.")],
            Out::People(all) => {
                let all = all.iter().map(|it| vec![paragraph(it.words())]);
                vec![bullets(all.collect())]
            }
            Out::Labels(all) if all.is_empty() => vec![paragraph("There are no labels.")],
            Out::Labels(all) => {
                let words = |it: &Label| match it.count {
                    Some(count) => format!("{} ({count})", it.name),
                    None => it.name.clone(),
                };
                let all = all.iter().map(|it| vec![paragraph(&words(it))]);
                vec![bullets(all.collect())]
            }
            Out::Table(it) => it.plain(),
            Out::Contents(it) => it.plain(),
            Out::Search(it) => vec![paragraph(&it.words())],
            Out::Chart(it) => it.table().plain(),
            Out::Work(it) => vec![it.plain()],
            Out::Gadget(name) => vec![paragraph(name)],
            Out::Own { plain, .. } => plain.clone(),
            Out::Problem(why) => vec![paragraph(why)],
            Out::Ask => Vec::new(),
        }
    }

    /// For a screen reader, before the result itself: "Content with the label vat, 12 items".
    /// `None` for a text, which speaks for itself.
    pub fn spoken(&self) -> Option<String> {
        let items = |name: &str, count: usize| match count {
            0 => format!("{name}, empty"),
            1 => format!("{name}, 1 item"),
            count => format!("{name}, {count} items"),
        };
        Some(match self {
            Out::Pages(it) => {
                let more = if it.more { ", and there are more" } else { "" };
                format!("{}{more}", items(&it.name, it.rows.len()))
            }
            Out::People(all) => items("People", all.len()),
            Out::Labels(all) => items("Labels", all.len()),
            Out::Table(it) => {
                let more = if it.more { ", and there are more" } else { "" };
                format!("{}{more}", items(&it.name, it.rows.len()))
            }
            Out::Contents(it) => items("Table of contents", it.headings.len()),
            Out::Search(it) => it.words(),
            Out::Chart(it) => it.name(),
            Out::Work(it) => it.name().into(),
            Out::Gadget(name) => name.clone(),
            Out::Own { name, .. } => (*name).into(),
            Out::Problem(why) => why.clone(),
            Out::Doc(_) | Out::Ask => return None,
        })
    }
}

impl Pages {
    fn plain(&self) -> Vec<Block> {
        let heading = |level, text| Block::Heading {
            level,
            text,
            look: Look::default(),
        };
        let title = self.title.iter().map(|it| heading(3, vec![text(it)]));
        let mut out: Vec<Block> = title.collect();
        if self.rows.is_empty() {
            out.push(paragraph(self.empty));
        }
        let link = |row: &Row| linked(&row.title, &row.address);
        let preview = |row: &Row| row.preview.clone().unwrap_or_default();
        match self.listing {
            Listing::Posts => {
                for row in &self.rows {
                    out.push(heading(3, vec![link(row)]));
                    out.push(paragraph(&row.about()));
                    out.extend(preview(row));
                }
            }
            Listing::Headings(level) => {
                let mut rows = self.rows.iter().peekable();
                while let Some(row) = rows.next() {
                    out.push(heading(level, vec![link(row)]));
                    out.extend(preview(row));
                    let mut below = Vec::new();
                    while let Some(row) = rows.next_if(|it| it.level > 0) {
                        below.push((row.level, row.item()));
                    }
                    out.extend(nested(below));
                }
            }
            Listing::Letters => {
                let mut rows = self.rows.iter().peekable();
                while let Some(row) = rows.next() {
                    out.push(heading(4, vec![text(row.group.unwrap_or_default())]));
                    let mut items = vec![row.item()];
                    while let Some(next) = rows.next_if(|it| it.group == row.group) {
                        items.push(next.item());
                    }
                    out.push(bullets(items));
                }
            }
            _ => out.extend(nested(self.rows.iter().map(|it| (it.level, it.item())))),
        }
        if self.more {
            out.push(paragraph("There are more."));
        }
        out.extend(self.gaps.map(paragraph));
        out
    }
}

impl Row {
    /// What the list says next to the title: "updated by Kim, 3 Dec 2026, Marble team".
    fn about(&self) -> String {
        let by = match (self.happened, &self.by) {
            (Some(what), Some(by)) => Some(format!("{} by {}", what.words(), by.words())),
            (Some(what), None) => Some(what.words().into()),
            (None, by) => by.as_ref().map(|by| by.words().into()),
        };
        let parts = [by, self.at.map(day), self.space.clone()];
        let labels = (!self.labels.is_empty()).then(|| self.labels.join(", "));
        let parts: Vec<String> = parts.into_iter().chain([labels]).flatten().collect();
        parts.join(", ")
    }

    fn item(&self) -> Vec<Block> {
        let mut line = vec![linked(&self.title, &self.address)];
        let about = self.about();
        if !about.is_empty() {
            line.push(text(&format!(" ({about})")));
        }
        let mut item = vec![Block::paragraph(line)];
        item.extend(self.preview.clone().unwrap_or_default());
        item
    }
}

#[cfg(test)]
impl std::fmt::Debug for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Table({}, {:?})", self.name, self.rows)
    }
}

impl Table {
    fn plain(&self) -> Vec<Block> {
        let cell = |header, blocks| BlockCell {
            header,
            columns: 1,
            rows: 1,
            colour: None,
            blocks,
        };
        let head = self
            .columns
            .iter()
            .map(|it| cell(true, vec![paragraph(it)]));
        let mut rows = vec![head.collect()];
        for row in &self.rows {
            let cells = row.cells.iter().map(|it| {
                let blocks = match it {
                    Cell::Title(title) => vec![Block::paragraph(vec![linked(title, &row.address)])],
                    Cell::Person(by) => {
                        vec![paragraph(by.as_ref().map_or("", |it| it.words()))]
                    }
                    Cell::When(at) => vec![paragraph(&at.map(day).unwrap_or_default())],
                    Cell::Number(number) => vec![paragraph(&number.to_string())],
                    Cell::Amount { value, unit } => {
                        let text = value.map(|it| written(it, unit.as_deref()));
                        vec![paragraph(&text.unwrap_or_default())]
                    }
                    Cell::Text(blocks) => blocks.clone(),
                };
                cell(false, blocks)
            });
            rows.push(cells.collect());
        }
        let mut out = vec![match self.rows.is_empty() {
            true => paragraph(self.empty),
            false => Block::Table {
                rows,
                numbered: false,
                widths: Vec::new(),
                id: None,
                look: Look::default(),
            },
        }];
        if self.more {
            out.push(paragraph("There are more."));
        }
        out.extend(self.gaps.map(paragraph));
        out
    }
}
