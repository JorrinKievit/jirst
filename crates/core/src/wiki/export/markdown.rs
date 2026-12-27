//! Pages as Markdown. The blocks become a document with only what Markdown has signs for, and
//! [`adf::to_file`] writes that.

use std::io;

use serde_json::{Value, json};

use super::{
    DEEPEST_RESULT, Goes, Pack, Put, Report, SYNCED, Saver, Set, address, card_name, emoji,
    in_one_line, macro_name,
};
use crate::adf::{self, Block, Cell, Inline, Macro, Marks, Media, Task};

/// A damaged table can say that it has millions of columns.
const MOST_COLUMNS: usize = 1000;

/// A file per page, with their pictures in a folder. Several pages also get an `index.md`.
pub fn markdown(pack: &Pack, put: &mut Put) -> io::Result<Report> {
    let set = Set::new(pack, "md");
    let mut saver = Saver::new(Some(put));
    if pack.pages.len() > 1 && pack.options.contents {
        // The levels of the pages that this one is below. Not all of a tree has to be here, and an
        // item can only be one step deeper than the one above it.
        let mut above: Vec<usize> = Vec::new();
        let line = |(at, page): (usize, &super::ExportPage)| {
            let to = address(&set.places[at].file);
            let mark = json!({"type": "link", "attrs": {"href": to}});
            let text = json!({"type": "text", "text": page.title, "marks": [mark]});
            let item = json!({"type": "listItem", "content": [paragraph(vec![text])]});
            above.retain(|it| *it < page.level);
            let level = above.len().min(20);
            above.push(page.level);
            let line = write(vec![json!({"type": "bulletList", "content": [item]})]);
            format!("{}{line}", "  ".repeat(level))
        };
        let list: String = pack.pages.iter().enumerate().map(line).collect();
        saver.write("index.md", &format!("# Contents\n\n{list}"))?;
    }
    for (at, page) in pack.pages.iter().enumerate() {
        let mut writer = Writer {
            set: &set,
            saver: &mut saver,
            at,
            in_result: 0,
            in_cell: false,
        };
        let title = vec![json!({"type": "text", "text": page.title})];
        let mut all = vec![json!({"type": "heading", "attrs": {"level": 1}, "content": title})];
        writer.blocks(&adf::read(&page.doc), &mut all);
        if pack.options.comments && !page.comments.is_empty() {
            all.push(json!({"type": "rule"}));
            all.push(bold("Comments"));
            for it in &page.comments {
                let mut about = format!("{}, {}", it.by, it.at);
                if let Some(words) = &it.about {
                    about += &format!(", about “{words}”");
                }
                if it.resolved {
                    about += ", resolved";
                }
                let mut comment = vec![bold(&about)];
                writer.blocks(&adf::read(&it.doc), &mut comment);
                // One that answers another is in it.
                for _ in 0..it.level.min(10) {
                    comment = vec![json!({"type": "blockquote", "content": comment})];
                }
                all.extend(comment);
            }
        }
        saver.write(&set.places[at].file, &write(all))?;
    }
    Ok(set.report.into_inner())
}

fn write(blocks: Vec<Value>) -> String {
    let document = json!({"type": "doc", "version": 1, "content": blocks});
    // `None` only when there is no thread for it.
    let mut text = adf::to_file(&document).unwrap_or_else(|| adf::plain(&document));
    text.push('\n');
    text
}

fn paragraph(line: Vec<Value>) -> Value {
    json!({"type": "paragraph", "content": line})
}

fn bold(words: &str) -> Value {
    paragraph(vec![
        json!({"type": "text", "text": words, "marks": [{"type": "strong"}]}),
    ])
}

struct Writer<'a, 's, 'p> {
    set: &'a Set<'a>,
    saver: &'a mut Saver<'s, 'p>,
    at: usize,
    in_result: usize,
    /// A cell has only lines.
    in_cell: bool,
}

impl Writer<'_, '_, '_> {
    fn list(&mut self, blocks: &[Block]) -> Vec<Value> {
        let mut out = Vec::new();
        self.blocks(blocks, &mut out);
        out
    }

    fn blocks(&mut self, blocks: &[Block], out: &mut Vec<Value>) {
        blocks.iter().for_each(|it| self.block(it, out));
    }

    fn block(&mut self, block: &Block, out: &mut Vec<Value>) {
        match block {
            Block::Paragraph { text, .. } => out.push(paragraph(self.line(text))),
            Block::Heading { text, .. } if self.in_cell => {
                let mut line = self.line(text);
                line.iter_mut().for_each(make_bold);
                out.push(paragraph(line));
            }
            Block::Heading { level, text, .. } => {
                let line = self.line(text);
                out.push(json!({"type": "heading", "attrs": {"level": level}, "content": line}));
            }
            Block::List { first, items } => {
                let item = |it: &Vec<Block>| {
                    let blocks = self.list(it);
                    json!({"type": "listItem", "content": blocks})
                };
                let items: Vec<_> = items.iter().map(item).collect();
                out.push(match first {
                    Some(first) => {
                        json!({"type": "orderedList", "attrs": {"order": first}, "content": items})
                    }
                    None => json!({"type": "bulletList", "content": items}),
                });
            }
            Block::Tasks(tasks) => {
                let tasks: Vec<_> = tasks.iter().map(|it| self.task(it)).collect();
                out.push(json!({"type": "taskList", "content": tasks}));
            }
            Block::Decisions(all) => {
                let item = |it: &Vec<Inline>| {
                    let line = self.line(it);
                    json!({"type": "listItem", "content": [paragraph(line)]})
                };
                let items: Vec<_> = all.iter().map(item).collect();
                out.push(json!({"type": "bulletList", "content": items}));
            }
            Block::Code { text, .. } if self.in_cell => {
                let code = json!([{"type": "code"}]);
                let lines = text.lines().filter(|it| !it.trim().is_empty());
                out.extend(
                    lines.map(|it| {
                        paragraph(vec![json!({"type": "text", "text": it, "marks": code})])
                    }),
                );
            }
            Block::Code { language, text, .. } => {
                let text = json!([{"type": "text", "text": text}]);
                // More than one word would be something else than a language.
                let language = language.as_deref().unwrap_or_default();
                let language: String = language
                    .chars()
                    .filter(|c| c.is_alphanumeric() || "+-#._".contains(*c))
                    .collect();
                out.push(
                    json!({"type": "codeBlock", "attrs": {"language": language}, "content": text}),
                );
            }
            Block::Quote(blocks) | Block::Panel { blocks, .. } => {
                let blocks = self.list(blocks);
                match self.in_cell {
                    true => out.extend(blocks),
                    false => out.push(json!({"type": "blockquote", "content": blocks})),
                }
            }
            Block::Expand { title, blocks, .. } => {
                out.extend((!title.is_empty()).then(|| bold(title)));
                self.blocks(blocks, out);
            }
            Block::Table { rows, .. } if self.in_cell => {
                for cell in rows.iter().flatten() {
                    self.blocks(&cell.blocks, out);
                }
            }
            Block::Table { rows, .. } => out.push(self.table(rows)),
            Block::Layout { columns, .. } => {
                columns.iter().for_each(|it| self.blocks(&it.blocks, out));
            }
            Block::Media(all) => out.extend(all.iter().map(|it| self.media(it))),
            Block::Card { url: Some(url), .. } => out.push(paragraph(vec![self.card(url)])),
            Block::Card { source, .. } => out.push(self.missing(card_name(source.as_ref()))),
            Block::Macro(it) | Block::Chart(it) => {
                if it.anchor().is_some() {
                    return;
                }
                let result = self.set.result(it, self.at);
                if let Some(result) = result.filter(|_| self.in_result < DEEPEST_RESULT) {
                    self.in_result += 1;
                    self.blocks(result, out);
                    self.in_result -= 1;
                } else if !it.bodies.is_empty() {
                    it.bodies.iter().for_each(|body| self.blocks(body, out));
                } else if let Some(text) = &it.plain {
                    out.push(paragraph(vec![json!({"type": "text", "text": text})]));
                } else {
                    out.push(self.missing(&macro_name(it)));
                }
            }
            Block::Rule if self.in_cell => {}
            Block::Rule => out.push(json!({"type": "rule"})),
            Block::Synced { blocks, .. } => match blocks {
                Some(blocks) => self.blocks(blocks, out),
                None => out.push(self.missing(SYNCED)),
            },
            Block::Unknown { kind, raw } => out.push(match adf::plain(raw) {
                words if words.is_empty() => self.missing(kind),
                words => paragraph(vec![text(&words)]),
            }),
        }
    }

    fn missing(&mut self, what: &str) -> Value {
        paragraph(vec![self.missing_in_line(what)])
    }

    fn missing_in_line(&mut self, what: &str) -> Value {
        self.set.left_out(self.at, what);
        text(&format!("[{what} isn't in this export]"))
    }

    fn task(&mut self, task: &Task) -> Value {
        let state = if task.done { "DONE" } else { "TODO" };
        let line = self.line(&task.text);
        let mut out = json!({"type": "taskItem", "attrs": {"state": state}, "content": line});
        for _ in 0..task.depth.min(20) {
            out = json!({"type": "taskList", "content": [out]});
        }
        out
    }

    /// Markdown has no merged cells, so the others that one covers are empty.
    fn table(&mut self, rows: &[Vec<Cell>]) -> Value {
        self.in_cell = true;
        let mut grid: Vec<Vec<Vec<Value>>> = Vec::new();
        // How many rows each column is still covered from above.
        let mut covered: Vec<u16> = Vec::new();
        for row in rows {
            let mut line: Vec<Vec<Value>> = Vec::new();
            let mut cells = row.iter();
            loop {
                if let Some(left) = covered.get_mut(line.len()).filter(|it| **it > 0) {
                    *left -= 1;
                    line.push(Vec::new());
                    continue;
                }
                let Some(cell) = cells.next().filter(|_| line.len() < MOST_COLUMNS) else {
                    break;
                };
                for at in 0..usize::from(cell.columns).min(MOST_COLUMNS) {
                    let column = line.len();
                    if covered.len() <= column {
                        covered.resize(column + 1, 0);
                    }
                    covered[column] = cell.rows - 1;
                    line.push(match at {
                        0 => self.list(&cell.blocks),
                        _ => Vec::new(),
                    });
                }
            }
            // What is covered to the right of the last cell.
            while let Some(left) = covered.get_mut(line.len()) {
                *left = left.saturating_sub(1);
                line.push(Vec::new());
            }
            grid.push(line);
        }
        self.in_cell = false;
        let is_head = |row: &Vec<Cell>| row.iter().all(|it| it.header);
        if !rows.first().is_some_and(is_head) {
            grid.insert(0, Vec::new());
        }
        let columns = grid.iter().map(Vec::len).max().unwrap_or(0);
        let rows = grid.into_iter().map(|mut row| {
            row.resize(columns, Vec::new());
            let cells = row.into_iter();
            let cells = cells.map(|it| json!({"type": "tableCell", "content": it}));
            json!({"type": "tableRow", "content": cells.collect::<Vec<_>>()})
        });
        json!({"type": "table", "content": rows.collect::<Vec<_>>()})
    }

    fn line(&mut self, line: &[Inline]) -> Vec<Value> {
        let mut out = Vec::new();
        line.iter().for_each(|it| self.inline(it, &mut out));
        out
    }

    fn inline(&mut self, inline: &Inline, out: &mut Vec<Value>) {
        match inline {
            Inline::Text { text: words, marks } => {
                let marks = self.marks(marks);
                for (at, words) in words.split('\n').enumerate() {
                    if at > 0 {
                        out.push(json!({"type": "hardBreak"}));
                    }
                    if !words.is_empty() {
                        out.push(json!({"type": "text", "text": words, "marks": marks}));
                    }
                }
            }
            Inline::Break => out.push(json!({"type": "hardBreak"})),
            Inline::Link { url } => out.push(self.card(url)),
            Inline::Emoji(it) => out.push(text(emoji(it))),
            Inline::Mention { name, .. } if name.is_empty() => out.push(text("@Someone")),
            Inline::Mention { .. }
            | Inline::Date(_)
            | Inline::Status { .. }
            | Inline::Placeholder(_) => out.push(text(&adf::words(std::slice::from_ref(inline)))),
            Inline::Media(media) => {
                let block = self.media(media);
                // A picture in a line isn't something that the document has.
                match block["type"] == "mediaSingle" {
                    true => out.push(block),
                    false => out.extend(adf::content(&block).iter().cloned()),
                }
            }
            Inline::Macro(it) => self.macro_in_line(it, out),
            Inline::Unknown { kind, raw } => out.push(match adf::plain(raw) {
                words if words.is_empty() => self.missing_in_line(kind),
                words => text(&words),
            }),
        }
    }

    fn macro_in_line(&mut self, it: &Macro, out: &mut Vec<Value>) {
        if it.anchor().is_some() {
            return;
        }
        let result = self.set.result(it, self.at);
        if let Some(result) = result.filter(|_| self.in_result < DEEPEST_RESULT) {
            self.in_result += 1;
            for it in in_one_line(result) {
                self.inline(&it, out);
            }
            self.in_result -= 1;
        } else if !it.bodies.is_empty() {
            for it in in_one_line(&it.bodies.concat()) {
                self.inline(&it, out);
            }
        } else if let Some(words) = &it.plain {
            out.push(text(words));
        } else {
            out.push(self.missing_in_line(&macro_name(it)));
        }
    }

    fn marks(&self, marks: &Marks) -> Value {
        let mut out = Vec::new();
        for (on, mark) in [
            (marks.bold, json!({"type": "strong"})),
            (marks.italic, json!({"type": "em"})),
            (marks.strike, json!({"type": "strike"})),
            (marks.underline, json!({"type": "underline"})),
            (marks.code, json!({"type": "code"})),
            (
                marks.sub,
                json!({"type": "subsup", "attrs": {"type": "sub"}}),
            ),
            (
                marks.sup,
                json!({"type": "subsup", "attrs": {"type": "sup"}}),
            ),
        ] {
            out.extend(on.then_some(mark));
        }
        let link = marks.link.as_ref().and_then(|it| self.href(it));
        out.extend(link.map(|to| json!({"type": "link", "attrs": {"href": to}})));
        out.into()
    }

    fn href(&self, to: &str) -> Option<String> {
        let (page, anchor) = match self.set.goes(to, self.at)? {
            Goes::Out(address) => return Some(address),
            Goes::Inside { page, anchor } => (page, anchor),
        };
        let place = &self.set.places[page];
        let slug = anchor.and_then(|it| place.anchors.get(&it)?.slug.clone());
        let slug = slug.map(|it| format!("#{it}")).unwrap_or_default();
        match page == self.at {
            true => (!slug.is_empty()).then_some(slug),
            false => Some(address(&place.file) + &slug),
        }
    }

    fn card(&mut self, url: &str) -> Value {
        let goes = self.set.goes(url, self.at);
        let name = goes.map_or(url, |goes| self.set.name(url, &goes));
        match self.href(url) {
            Some(to) => linked(name, &to),
            None => text(name),
        }
    }

    /// A picture as `mediaSingle`, and anything else as a paragraph.
    fn media(&mut self, media: &Media) -> Value {
        let Some(key) = media.media_id.as_deref().or(media.url.as_deref()) else {
            return self.missing("Picture");
        };
        let name = self.set.page(self.at).files.get(key);
        let name = name.or(media.name.as_ref()).map_or("Picture", |it| it);
        match (self.saver.save(key, name, self.at, self.set), &media.url) {
            (Some(it), _) if it.picture.is_some() => {
                let alt = media.name.as_deref().unwrap_or(name);
                let attrs = json!({"url": address(&it.path), "alt": alt});
                let mut picture = json!({"type": "media", "attrs": attrs});
                if let Some(to) = media.link.as_ref().and_then(|it| self.href(it)) {
                    picture["marks"] = json!([{"type": "link", "attrs": {"href": to}}]);
                }
                json!({"type": "mediaSingle", "content": [picture]})
            }
            (Some(it), _) => paragraph(vec![linked(name, &address(&it.path))]),
            (None, Some(url)) => {
                self.set.left_out(self.at, name);
                match self.href(url) {
                    Some(to) => paragraph(vec![linked(name, &to)]),
                    None => paragraph(vec![text(name)]),
                }
            }
            (None, None) => self.missing(name),
        }
    }
}

fn text(words: &str) -> Value {
    json!({"type": "text", "text": words})
}

fn linked(words: &str, to: &str) -> Value {
    let mark = json!({"type": "link", "attrs": {"href": to}});
    json!({"type": "text", "text": words, "marks": [mark]})
}

fn make_bold(node: &mut Value) {
    if node["type"] != "text" {
        return;
    }
    let bold = json!({"type": "strong"});
    match node["marks"].as_array_mut() {
        Some(marks) if marks.contains(&bold) => {}
        Some(marks) => marks.push(bold),
        None => node["marks"] = json!([bold]),
    }
}
