//! Which letters of a page someone selected, counted as Confluence counts them for a comment. See
//! [`jirst_core::wiki::comments::letters`].

use std::ops::Range;

use gpui_kit::App;
use jirst_core::{
    adf::{Block, Inline},
    wiki::comments::letters,
};

use super::{
    Around,
    copying::{Passed, each_line},
    instead,
    reader::{Place, letters_between},
    said,
};

/// What a reader has of the text, to compare with the text itself.
pub struct Selected {
    /// All letters of the page. When they aren't those of the text, the places aren't right either.
    pub all: Vec<char>,
    /// `None` without letters in what is selected, such as only a picture or a name.
    pub range: Option<Range<usize>>,
}

pub(super) fn selected(
    blocks: &[Block],
    range: (Place, Place),
    around: &Around,
    cx: &App,
) -> Selected {
    let mut out = Selected {
        all: Vec::new(),
        range: None,
    };
    for (index, block) in blocks.iter().enumerate() {
        let mut act = |line, passed| match passed {
            Passed::Text(text) => out.line(
                text,
                |all| letters_between(range, (index, line), all),
                around,
                cx,
            ),
            // Its title doesn't count.
            Passed::Expand(_) => {}
            Passed::Unknown(raw) => out.all.extend(letters(raw)),
        };
        each_line(std::slice::from_ref(block), &mut 0, &mut act);
    }
    out
}

impl Selected {
    fn line(
        &mut self,
        text: &[Inline],
        chosen: impl FnOnce(&str) -> Option<Range<usize>>,
        around: &Around,
        cx: &App,
    ) {
        let words = said(text, around, cx);
        let chosen = chosen(words.text()).unwrap_or(0..0);
        let mut part = 0;
        for (inline, instead) in text.iter().zip(instead(text, around, cx)) {
            let first = part;
            part += instead.as_ref().map_or(1, Vec::len);
            let source = match inline {
                Inline::Text { text, .. } => text,
                Inline::Unknown { raw, .. } => {
                    self.all.extend(letters(raw));
                    continue;
                }
                _ => continue,
            };
            let drawn = words.start_of(first)..words.start_of(part);
            let here = chosen.start.max(drawn.start)..chosen.end.min(drawn.end);
            let found = match instead {
                _ if here.is_empty() => None,
                None => {
                    let here = here.start - drawn.start..here.end - drawn.start;
                    within(source, &words.text()[drawn], &here)
                }
                // The title of a page, in the place of its address.
                Some(_) => Some(0..source.chars().count()),
            };
            let before = self.all.len();
            if let Some(found) = found {
                let start = before + found.start;
                self.range.get_or_insert(start..start).end = before + found.end;
            }
            let hard = |it| if it == '\u{a0}' { ' ' } else { it };
            self.all.extend(source.chars().map(hard));
        }
    }
}

/// The letters of `source` that are drawn in these bytes of `drawn`.
fn within(source: &str, drawn: &str, bytes: &Range<usize>) -> Option<Range<usize>> {
    let mut found = None::<Range<usize>>;
    let mut ends = drawn.char_indices().map(|(at, it)| at + it.len_utf8());
    let mut letters = source.chars().enumerate().peekable();
    let mut start = 0;
    while let Some((at, letter)) = letters.next() {
        let is_break = letter == '\r' && letters.peek().is_some_and(|it| it.1 == '\n');
        let wide = match letter {
            '\t' => super::words::TAB.len(),
            _ if is_break => 0,
            _ => 1,
        };
        let end = ends.by_ref().take(wide).last().unwrap_or(start);
        if start < bytes.end && end > bytes.start {
            found.get_or_insert(at..at).end = at + 1;
        }
        start = end;
    }
    found
}
