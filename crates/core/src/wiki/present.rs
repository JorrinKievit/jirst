//! What presenter mode shows: a page in parts, and a code with its address.

use std::ops::Range;

use qrcode::{Color, QrCode};

use crate::adf::{self, Block, Inline, Part as Piece};

/// The longest name of a part that has no heading.
const LONGEST: usize = 60;

/// What someone talks about at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Its heading, or else its first words.
    pub name: String,
    /// Which blocks of the page it is.
    pub blocks: Range<usize>,
}

/// As in Confluence, a part starts at a heading, a table and columns, and after a rule. A table or
/// columns right below their heading are in the part of that heading.
pub fn parts(blocks: &[Block]) -> Vec<Part> {
    let mut all: Vec<Range<usize>> = Vec::new();
    // Whether the next block goes on with the last part.
    let mut goes_on = false;
    for (at, block) in blocks.iter().enumerate() {
        if matches!(block, Block::Rule) {
            goes_on = false;
            continue;
        }
        if is_empty(block) {
            // Empty lines keep their place in a part, and don't make one.
            continue;
        }
        let stands_alone = matches!(block, Block::Table { .. } | Block::Layout { .. });
        let starts = match block {
            Block::Heading { .. } => true,
            _ if stands_alone => !all.last().is_some_and(|it| {
                let mut above = blocks[it.clone()].iter();
                above.all(|it| matches!(it, Block::Heading { .. }) || is_empty(it))
            }),
            _ => false,
        };
        match all.last_mut() {
            Some(last) if goes_on && !starts => last.end = at + 1,
            _ => all.push(at..at + 1),
        }
        goes_on = !stands_alone;
    }
    let name = |range: Range<usize>| Part {
        name: name(&blocks[range.clone()]),
        blocks: range,
    };
    all.into_iter().map(name).collect()
}

fn is_empty(block: &Block) -> bool {
    let is_blank = |it: &Inline| matches!(it, Inline::Text { text, .. } if text.trim().is_empty());
    match block {
        Block::Paragraph { text, .. } | Block::Heading { text, .. } => {
            text.iter().all(|it| is_blank(it) || *it == Inline::Break)
        }
        _ => false,
    }
}

fn name(blocks: &[Block]) -> String {
    let kind = match blocks.first() {
        Some(Block::Table { .. }) => Some("Table"),
        Some(Block::Layout { .. }) => Some("Columns"),
        _ => None,
    };
    let (mut heading, mut words) = (None, None);
    adf::each_part(blocks, &mut |piece| {
        if let Piece::Text(level, text) = piece {
            let said = adf::heading_words(text);
            if level.is_some() && heading.is_none() {
                heading.clone_from(&said);
            }
            words = words.take().or(said);
        }
    });
    let name = heading.or(kind.map(String::from)).or(words);
    let name = name.unwrap_or_else(|| "Without words".into());
    match name.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", name[..end].trim_end()),
        None => name,
    }
}

/// Where a part is after someone changed the page: the one with the same name, or else the one in
/// the same place. `None` when there are no parts any more.
pub fn same_part(old: &[Part], at: usize, new: &[Part]) -> Option<usize> {
    let last = new.len().checked_sub(1)?;
    let Some(part) = old.get(at) else {
        return Some(at.min(last));
    };
    let is_named = |it: &&Part| it.name == part.name;
    let before = old[..at].iter().filter(is_named).count();
    let mut same = new.iter().enumerate().filter(|it| is_named(&it.1));
    Some(same.nth(before).map_or(at.min(last), |it| it.0))
}

/// A square code that a phone reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// How many squares it is wide and high, without the empty edge that it needs.
    pub width: usize,
    /// The dark squares next to each other: their row, and the columns.
    pub dark: Vec<(usize, Range<usize>)>,
}

/// `None` for an address that is too long for one.
pub fn code(address: &str) -> Option<Code> {
    let code = QrCode::new(address).ok()?;
    let width = code.width();
    let mut dark: Vec<(usize, Range<usize>)> = Vec::new();
    for (at, color) in code.to_colors().into_iter().enumerate() {
        if color != Color::Dark {
            continue;
        }
        let (row, column) = (at / width, at % width);
        match dark.last_mut() {
            Some((last, columns)) if *last == row && columns.end == column => columns.end += 1,
            _ => dark.push((row, column..column + 1)),
        }
    }
    Some(Code { width, dark })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn line(words: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
    }

    fn heading(words: &str) -> Value {
        json!({"type": "heading", "attrs": {"level": 2},
            "content": [{"type": "text", "text": words}]})
    }

    fn table() -> Value {
        json!({"type": "table", "content": [{"type": "tableRow", "content": [
            {"type": "tableCell", "content": [line("A cell")]}]}]})
    }

    fn columns() -> Value {
        json!({"type": "layoutSection", "content": [
            {"type": "layoutColumn", "attrs": {"width": 50}, "content": [heading("Left")]},
            {"type": "layoutColumn", "attrs": {"width": 50}, "content": [line("Right")]}]})
    }

    fn parts_of(content: Vec<Value>) -> Vec<Part> {
        parts(&adf::read(
            &json!({"type": "doc", "version": 1, "content": content}),
        ))
    }

    fn short(parts: &[Part]) -> Vec<(&str, Range<usize>)> {
        let parts = parts.iter();
        parts
            .map(|it| (it.name.as_str(), it.blocks.clone()))
            .collect()
    }

    #[test]
    fn parts_of_a_page() {
        let empty = json!({"type": "paragraph"});
        let rule = json!({"type": "rule"});
        let all = parts_of(vec![
            line("Before"),
            line("More"),
            heading("Plan"),
            empty.clone(),
            table(),
            line("After the table"),
            rule.clone(),
            line("After the rule"),
            columns(),
            table(),
            rule,
            empty,
        ]);
        let wanted = [
            ("Before", 0..2),
            ("Plan", 2..5),
            ("After the table", 5..6),
            ("After the rule", 7..8),
            ("Left", 8..9),
            ("Table", 9..10),
        ];
        assert_eq!(short(&all), wanted);
    }

    #[test]
    fn without_headings() {
        let all = parts_of(vec![line("One"), line("Two"), line("Three")]);
        assert_eq!(short(&all), [("One", 0..3)]);
        assert_eq!(parts_of(vec![]), []);
        assert_eq!(parts_of(vec![json!({"type": "paragraph"})]), []);
        let long = "word ".repeat(40);
        let name = &parts_of(vec![line(&long)])[0].name;
        assert!(name.ends_with("word…") && name.chars().count() <= LONGEST + 1);
    }

    #[test]
    fn page_changes() {
        let old = parts_of(vec![heading("A"), heading("Same"), heading("Same")]);
        let more = parts_of(vec![
            heading("New"),
            heading("A"),
            heading("Same"),
            heading("Same"),
        ]);
        assert_eq!(same_part(&old, 0, &more), Some(1));
        assert_eq!(same_part(&old, 2, &more), Some(3));
        // It has another name, or is gone.
        let fewer = parts_of(vec![heading("A"), heading("Other")]);
        assert_eq!(same_part(&old, 1, &fewer), Some(1));
        assert_eq!(same_part(&old, 2, &fewer), Some(1));
        assert_eq!(same_part(&old, 2, &[]), None);
    }

    #[test]
    fn code_of_an_address() {
        let it = code("https://example.atlassian.net/wiki/pages/viewpage.action?pageId=1").unwrap();
        // A corner of every code: seven dark ones, and one light one after the first below it.
        assert_eq!(it.dark[0], (0, 0..7));
        assert!(it.dark.contains(&(1, 0..1)) && it.dark.contains(&(2, 2..5)));
        let is_inside = |(row, columns): &(usize, Range<usize>)| {
            *row < it.width && columns.start < columns.end && columns.end <= it.width
        };
        assert!(it.dark.iter().all(is_inside));
        assert_eq!(code(&"x".repeat(5000)), None);
    }
}
