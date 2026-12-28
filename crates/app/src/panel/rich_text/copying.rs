//! What someone copies from a page, as text and as HTML. It goes through the blocks in the same
//! order as drawing, and counts the same lines, so it also has what isn't drawn.

use gpui_kit::App;
use jirst_core::adf::{Block, Cell, Inline};
use serde_json::Value;

use super::{
    Around, places,
    reader::{Place, letters_between},
    said,
    words::Words,
};

/// How many lines these blocks have, also in what is closed. Only words from the text itself count,
/// and not those that Jirst puts there.
pub(super) fn lines_in(blocks: &[Block]) -> usize {
    let mut lines = 0;
    each_line(blocks, &mut lines, &mut |_, _| ());
    lines
}

/// The expands in this block: the line that stands for each, and its title.
pub(super) fn expands_in(block: &Block) -> Vec<(usize, &str)> {
    let mut all = Vec::new();
    let mut expand = |line, passed| {
        if let Passed::Expand(title) = passed {
            all.push((line, title));
        }
    };
    each_line(std::slice::from_ref(block), &mut 0, &mut expand);
    all
}

/// What [`each_line`] comes by.
pub(super) enum Passed<'a> {
    /// A line of the text.
    Text(&'a [Inline]),
    /// The title of an expand.
    Expand(&'a str),
    /// Something that isn't shown and has no line.
    Unknown(&'a Value),
}

/// Counts the lines of these blocks, and gives those with their number.
pub(super) fn each_line<'a>(
    blocks: &'a [Block],
    lines: &mut usize,
    act: &mut dyn FnMut(usize, Passed<'a>),
) {
    let text = |lines: &mut usize, text, act: &mut dyn FnMut(usize, Passed<'a>)| {
        act(*lines, Passed::Text(text));
        *lines += 1;
    };
    for block in blocks {
        match block {
            Block::Paragraph { text: it, .. } | Block::Heading { text: it, .. } => {
                text(lines, it, act);
            }
            Block::Code { .. } => *lines += 1,
            Block::Card { url, .. } => *lines += usize::from(url.is_some()),
            Block::List { items, .. } => items.iter().for_each(|it| each_line(it, lines, act)),
            Block::Tasks(all) => all.iter().for_each(|it| text(lines, &it.text, act)),
            Block::Decisions(all) => all.iter().for_each(|it| text(lines, it, act)),
            Block::Quote(blocks) | Block::Panel { blocks, .. } => each_line(blocks, lines, act),
            // Its title is one, although it can't be selected.
            Block::Expand { blocks, title, .. } => {
                act(*lines, Passed::Expand(title));
                *lines += 1;
                each_line(blocks, lines, act);
            }
            Block::Table { rows, .. } => {
                let cells = rows.iter().flatten();
                cells.for_each(|cell| each_line(&cell.blocks, lines, act));
            }
            Block::Layout { columns, .. } => {
                columns
                    .iter()
                    .for_each(|it| each_line(&it.blocks, lines, act));
            }
            Block::Macro(it) | Block::Chart(it) => {
                *lines += usize::from(it.plain.is_some());
                it.bodies.iter().for_each(|it| each_line(it, lines, act));
            }
            Block::Synced { blocks, .. } => {
                each_line(blocks.as_deref().unwrap_or(&[]), lines, act);
            }
            Block::Unknown { raw, .. } => act(*lines, Passed::Unknown(raw)),
            Block::Media(_) | Block::Rule => {}
        }
    }
}

pub(super) struct Copying<'a> {
    range: (Place, Place),
    around: &'a Around,
    cx: &'a App,
    /// The block, and the next line in it.
    at: (usize, usize),
    plain: String,
    html: String,
    /// Every line it came by, also what isn't selected.
    lines: Option<Vec<(usize, String)>>,
}

impl<'a> Copying<'a> {
    pub fn new(range: (Place, Place), around: &'a Around, cx: &'a App) -> Copying<'a> {
        Copying {
            range,
            around,
            cx,
            at: (0, 0),
            plain: String::new(),
            html: String::new(),
            lines: None,
        }
    }

    /// The lines of a block that people see, with their number.
    pub fn lines(
        index: usize,
        block: &Block,
        around: &'a Around,
        is_open: &dyn Fn(usize) -> bool,
        cx: &'a App,
    ) -> Vec<(usize, String)> {
        let nowhere = Place {
            block: 0,
            line: 0,
            letter: 0,
        };
        let mut all = Copying::new((nowhere, nowhere), around, cx);
        all.lines = Some(Vec::new());
        all.block(index, block, is_open);
        all.lines.unwrap_or_default()
    }

    /// Takes what is selected of a block of the page. `is_open` says so of an expand, by the line
    /// that comes first in it.
    pub fn block(&mut self, index: usize, block: &Block, is_open: &dyn Fn(usize) -> bool) {
        self.at = (index, 0);
        self.blocks(std::slice::from_ref(block), is_open);
    }

    pub fn done(self) -> (String, String) {
        (self.plain, self.html)
    }

    fn line(&mut self, tag: &str, words: Words) {
        if let Some(lines) = &mut self.lines {
            lines.push((self.at.1, words.text().into()));
        }
        let letters = letters_between(self.range, self.at, words.text());
        self.at.1 += 1;
        let Some(letters) = letters.filter(|it| !it.is_empty()) else {
            return;
        };
        let (plain, html) = words.part(&letters);
        if !self.plain.is_empty() {
            self.plain.push('\n');
        }
        self.plain += &plain;
        let html = match tag {
            "pre" => html,
            _ => html.replace('\n', "<br>"),
        };
        self.html += &format!("<{tag}>{html}</{tag}>");
    }

    fn text(&mut self, tag: &str, text: &[Inline]) {
        self.line(tag, said(text, self.around, self.cx));
    }

    fn code(&mut self, text: &str) {
        self.line("pre", Words::plain(text));
    }

    /// Puts tags around what `inside` adds. Not when that is nothing.
    fn within(&mut self, open: &str, close: &str, inside: impl FnOnce(&mut Self)) {
        let before = std::mem::take(&mut self.html);
        inside(self);
        let inner = std::mem::replace(&mut self.html, before);
        if !inner.is_empty() {
            self.html += &format!("{open}{inner}{close}");
        }
    }

    fn blocks(&mut self, blocks: &[Block], is_open: &dyn Fn(usize) -> bool) {
        for block in blocks {
            match block {
                Block::Paragraph { text, .. } => self.text("p", text),
                Block::Heading { level, text, .. } => self.text(&format!("h{level}"), text),
                Block::Card { url: Some(url), .. } => {
                    self.text("p", &[Inline::Link { url: url.clone() }]);
                }
                Block::Code { text, .. } => self.code(text),
                Block::List { first, items } => {
                    let (open, close) = match first {
                        Some(first) => (format!("<ol start=\"{first}\">"), "</ol>"),
                        None => ("<ul>".into(), "</ul>"),
                    };
                    self.within(&open, close, |this| {
                        for item in items {
                            this.within("<li>", "</li>", |this| this.blocks(item, is_open));
                        }
                    });
                }
                Block::Tasks(all) => self.within("<ul>", "</ul>", |this| {
                    all.iter().for_each(|it| this.text("li", &it.text));
                }),
                Block::Decisions(all) => self.within("<ul>", "</ul>", |this| {
                    all.iter().for_each(|it| this.text("li", it));
                }),
                Block::Quote(blocks) => self.within("<blockquote>", "</blockquote>", |this| {
                    this.blocks(blocks, is_open);
                }),
                Block::Panel { blocks, .. } => self.blocks(blocks, is_open),
                Block::Expand { blocks, .. } => {
                    let is_open_now = is_open(self.at.1);
                    self.at.1 += 1;
                    match is_open_now {
                        true => self.blocks(blocks, is_open),
                        // As people see it.
                        false => self.at.1 += lines_in(blocks),
                    }
                }
                Block::Table { rows, .. } => self.table(rows, is_open),
                Block::Layout { columns, .. } => {
                    let mut columns = columns.iter();
                    columns
                        .by_ref()
                        .for_each(|it| self.blocks(&it.blocks, is_open));
                }
                Block::Macro(it) | Block::Chart(it) => {
                    it.plain.iter().for_each(|text| self.code(text));
                    it.bodies.iter().for_each(|body| self.blocks(body, is_open));
                }
                Block::Synced { blocks, .. } => {
                    self.blocks(blocks.as_deref().unwrap_or(&[]), is_open);
                }
                Block::Card { url: None, .. }
                | Block::Media(_)
                | Block::Rule
                | Block::Unknown { .. } => {}
            }
        }
    }

    /// The cells of a row that are in what is selected, with their column. `columns` says in which
    /// one each starts: another one than its number next to a cell that is high or wide.
    fn row(
        &mut self,
        row: &[Cell],
        columns: &[usize],
        is_open: &dyn Fn(usize) -> bool,
    ) -> Vec<(usize, String)> {
        let mut cells = Vec::new();
        let mut inner = String::new();
        // One without cells of its own counts too: high cells from above go through it.
        let mut is_in = row.is_empty() && self.touches(self.at.1);
        for (cell, column) in row.iter().zip(columns) {
            let start = self.at.1;
            let (plain, html) = (
                std::mem::take(&mut self.plain),
                std::mem::take(&mut self.html),
            );
            self.blocks(&cell.blocks, is_open);
            let text = std::mem::replace(&mut self.plain, plain).replace('\n', " ");
            let inside = std::mem::replace(&mut self.html, html);
            if self.touches(start) {
                is_in = true;
                let tag = if cell.header { "th" } else { "td" };
                let (wide, high) = (cell.columns, cell.rows);
                inner += &format!("<{tag} colspan=\"{wide}\" rowspan=\"{high}\">{inside}</{tag}>");
                cells.push((*column, text));
            }
        }
        if is_in {
            self.html += &format!("<tr>{inner}</tr>");
        }
        cells
    }

    /// A tab between the cells, so that it can be pasted in a spreadsheet.
    fn table(&mut self, rows: &[Vec<Cell>], is_open: &dyn Fn(usize) -> bool) {
        let mut columns = places(rows).0.into_iter().map(|it| it.column);
        let mut all = Vec::new();
        self.within("<table>", "</table>", |this| {
            for row in rows {
                let columns: Vec<_> = columns.by_ref().take(row.len()).collect();
                all.push(this.row(row, &columns, is_open));
            }
        });
        // What is selected can start in the middle of a row.
        let first = all.iter().flatten().map(|it| it.0).min().unwrap_or(0);
        for row in all.iter().filter(|row| !row.is_empty()) {
            if !self.plain.is_empty() {
                self.plain.push('\n');
            }
            let mut at = first;
            for (column, text) in row {
                self.plain += &"\t".repeat(column.saturating_sub(at));
                self.plain += text;
                at = *column;
            }
        }
    }

    /// Whether the lines from this one of the block to the next are in what is selected.
    fn touches(&self, first: usize) -> bool {
        let (from, to) = self.range;
        let (block, next) = self.at;
        let last = next.max(first + 1) - 1;
        (block, last) >= (from.block, from.line) && (block, first) <= (to.block, to.line)
    }
}
