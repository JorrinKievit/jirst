//! Text as it is drawn. Sizes, boxes and colours come from the panel, so nothing moves when you
//! start to edit.

use std::ops::Range;

use gpui_kit::{App, HighlightStyle, Hsla, Pixels, SharedString, prelude::*, px};
use jirst_core::{
    adf::{self, Block, Inline},
    editor::{ATOM, Holder, Line, Node, TextKind, WholeNode},
};
use serde_json::json;

use crate::{
    panel::rich_text::{
        self, Around, ITEM_GAP, Look, Widths, link, marks, missing, raised_or_lowered, special,
    },
    theme::mono,
};

pub fn text_style<E: Styled>(kind: &TextKind, text: E, cx: &App) -> E {
    let kind = match kind {
        TextKind::Heading(level) => rich_text::TextKind::Heading(*level),
        TextKind::Code { .. } => rich_text::TextKind::Code,
        TextKind::Paragraph | TextKind::Task { .. } | TextKind::Decision => {
            rich_text::TextKind::Body
        }
    };
    rich_text::text_style(text, kind, cx)
}

/// A block that the editor can't change, as the panel shows it. `None` when the panel has nothing
/// for it either: then the editor only says what it is.
pub fn whole(node: &WholeNode) -> Option<Vec<Block>> {
    let blocks = read(node);
    can_show(&blocks).then_some(blocks)
}

/// The same on a page, which has something for macros and charts too.
pub fn whole_on_page(node: &WholeNode) -> Vec<Block> {
    read(node)
}

fn read(node: &WholeNode) -> Vec<Block> {
    adf::read(&json!({"type": "doc", "content": [node.raw]}))
}

/// How wide a block of a page is, when it isn't as wide as the text.
pub fn width(node: &Node, widths: Widths) -> Pixels {
    let look = match node {
        Node::Text(it) if it.is_code() => it.look(),
        Node::Holder(it) => it.look(),
        Node::Whole(it) => match read(it).first() {
            Some(block) => return widths.of(block),
            None => return widths.text,
        },
        Node::Text(_) => return widths.text,
    };
    let sized = Block::Table {
        rows: Vec::new(),
        numbered: false,
        widths: Vec::new(),
        id: None,
        look: look.clone(),
    };
    match node {
        // Only these say it in pixels.
        Node::Holder(it) if matches!(it.kind, Holder::Table | Holder::Layout) => widths.of(&sized),
        _ => widths.of_look(&look),
    }
}

fn can_show(blocks: &[Block]) -> bool {
    let mut each = blocks.iter().map(|block| match block {
        Block::Unknown { .. }
        | Block::Macro(_)
        | Block::Chart(_)
        | Block::Card { url: None, .. } => false,
        Block::Layout { columns, .. } => {
            let mut filled = columns.iter().filter(|it| !it.blocks.is_empty()).peekable();
            filled.peek().is_some() && filled.all(|it| can_show(&it.blocks))
        }
        _ => true,
    });
    !blocks.is_empty() && each.all(|it| it)
}

/// The same block for the panel, as far as it matters for the room around it. The panel can have
/// several for one of ours, such as a picture and its caption: `last` asks for the last one.
fn block(node: &Node, last: bool) -> Block {
    match node {
        Node::Text(it) => match it.kind {
            TextKind::Heading(level) => Block::Heading {
                level,
                text: Vec::new(),
                look: adf::Look::default(),
            },
            TextKind::Code { .. } => Block::Code {
                language: None,
                text: String::new(),
                wrap: false,
                numbered: false,
                look: adf::Look::default(),
            },
            _ => Block::Paragraph {
                text: Vec::new(),
                look: adf::Look::default(),
            },
        },
        Node::Holder(it) => match &it.kind {
            Holder::Bullets | Holder::Numbers { .. } => Block::List {
                first: None,
                items: Vec::new(),
            },
            Holder::Panel(kind) => Block::Panel {
                kind: kind.clone(),
                blocks: Vec::new(),
            },
            Holder::Decisions => Block::Decisions(Vec::new()),
            Holder::Macro(it) => Block::Macro(adf::Macro::clone(it)),
            // Nothing is drawn around columns, so the room is that of what is in them.
            Holder::Layout | Holder::Column { .. } => {
                let inside = match last {
                    true => it.children.last(),
                    false => it.children.first(),
                };
                inside.map_or(Block::Rule, |inside| block(inside, last))
            }
            _ => Block::Rule,
        },
        Node::Whole(it) => {
            let mut blocks = whole(it).into_iter().flatten();
            let block = if last { blocks.last() } else { blocks.next() };
            block.unwrap_or_else(|| Block::Unknown {
                kind: it.name.clone(),
                raw: it.raw.clone(),
            })
        }
    }
}

/// How much lower the marker of a list is, next to this block.
pub fn marker_top(first: Option<&Node>) -> Pixels {
    rich_text::marker_top(first.map(|first| block(first, false)).as_ref())
}

/// The room between a block and the one above it.
pub fn gap(above: Option<&Node>, node: &Node) -> Pixels {
    match above {
        None => px(0.),
        Some(_) if is_item(node) => ITEM_GAP,
        Some(above) => rich_text::gap(Some(&block(above, true)), &block(node, false)),
    }
}

/// Items of a list sit closer to each other than paragraphs.
fn is_item(node: &Node) -> bool {
    match node {
        Node::Text(it) => matches!(it.kind, TextKind::Task { .. } | TextKind::Decision),
        // Nested tasks come after the task they belong to.
        Node::Holder(it) => matches!(it.kind, Holder::Item),
        Node::Whole(_) => false,
    }
}

/// Something that takes other letters on screen than in the document.
struct Swap {
    /// In the document.
    there: Range<usize>,
    /// On screen.
    here: Range<usize>,
    /// A date, mention and so on, and not a letter.
    is_atom: bool,
    /// A click opens something.
    opens: bool,
}

/// A line as it is drawn. A date is one [`ATOM`] in the document, and a few words here.
#[derive(Default)]
pub struct Shown {
    pub text: SharedString,
    looks: Vec<(Range<usize>, Look)>,
    swaps: Vec<Swap>,
}

impl Shown {
    /// `around` is there on a page, which knows about its links.
    pub fn new(line: &Line, around: Option<&Around>, cx: &App) -> Shown {
        let mut out = Out {
            around,
            ..Out::default()
        };
        let mut at = 0;
        for span in &line.spans {
            out.plain(line, at..span.range.start, &Look::default(), None, cx);
            let mut look = marks(&span.marks, cx);
            if let (Some(around), Some(url)) = (around, &span.marks.link) {
                if url.starts_with('#') {
                    link(&mut look, cx);
                }
                if (around.is_missing)(url) {
                    missing(&mut look, cx);
                }
            }
            let small = raised_or_lowered(&line.text[span.range.clone()], &span.marks);
            out.plain(line, span.range.clone(), &look, small, cx);
            at = span.range.end;
        }
        out.plain(line, at..line.text.len(), &Look::default(), None, cx);
        Shown {
            text: out.text.into(),
            looks: out.looks,
            swaps: out.swaps,
        }
    }

    /// A place in the document, on screen.
    pub fn shown_at(&self, at: usize) -> usize {
        let after = self.swaps.partition_point(|swap| swap.there.end <= at);
        let last = after.checked_sub(1).map(|index| &self.swaps[index]);
        last.map_or(at, |swap| swap.here.end + (at - swap.there.end))
    }

    /// A place on screen, in the document. Inside a date it's the nearest side.
    pub fn document_at(&self, at: usize) -> usize {
        let after = self.swaps.partition_point(|swap| swap.here.end <= at);
        if let Some(swap) = self.swaps.get(after)
            && swap.here.start < at
        {
            let first_half = at - swap.here.start < swap.here.len().div_ceil(2);
            return if first_half {
                swap.there.start
            } else {
                swap.there.end
            };
        }
        let last = after.checked_sub(1).map(|index| &self.swaps[index]);
        last.map_or(at, |swap| swap.there.end + (at - swap.here.end))
    }

    /// Every date, status and so on, as its place in the document.
    pub fn atoms(&self) -> impl Iterator<Item = usize> {
        let atoms = self.swaps.iter().filter(|swap| swap.is_atom);
        atoms.map(|swap| swap.there.start)
    }

    /// The dates, statuses and links that open something, on screen.
    pub fn opens(&self) -> impl Iterator<Item = &Range<usize>> {
        let opens = self.swaps.iter().filter(|swap| swap.opens);
        opens.map(|swap| &swap.here)
    }

    pub fn styles(&self) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
        self.looks
            .iter()
            .map(|(words, look)| (words.clone(), look.style))
    }

    pub fn fonts(&self, cx: &App) -> Vec<(Range<usize>, SharedString)> {
        let code = self.looks.iter().filter(|(_, look)| look.mono);
        code.map(|(words, _)| (words.clone(), mono(cx))).collect()
    }

    pub fn backgrounds(&self) -> impl Iterator<Item = (&Range<usize>, Hsla)> {
        self.looks
            .iter()
            .filter_map(|(words, look)| Some((words, look.background?)))
    }
}

#[derive(Default)]
struct Out<'a> {
    around: Option<&'a Around>,
    text: String,
    looks: Vec<(Range<usize>, Look)>,
    swaps: Vec<Swap>,
}

impl Out<'_> {
    fn push(&mut self, text: &str, look: &Look) {
        let start = self.text.len();
        self.text.push_str(text);
        if !text.is_empty() {
            self.looks.push((start..self.text.len(), look.clone()));
        }
    }

    fn swap(&mut self, there: Range<usize>, text: &str, look: &Look, atom: Option<&Inline>) {
        let start = self.text.len();
        // As in the panel: two labels without anything in between would read as one.
        let last = self.looks.last();
        let touches = last
            .is_some_and(|(it, look)| look.background.is_some() && !look.mono && it.end == start);
        if atom.is_some() && touches && look.background.is_some() {
            self.text.push_str("  ");
        }
        self.push(text, look);
        let here = start..self.text.len();
        self.swaps.push(Swap {
            there,
            here,
            is_atom: atom.is_some(),
            opens: matches!(
                atom,
                Some(Inline::Date(_) | Inline::Status { .. } | Inline::Link { .. })
            ),
        });
    }

    /// Text with one look, with the atoms in it. `small` has other letters for the same text.
    fn plain(
        &mut self,
        line: &Line,
        range: Range<usize>,
        look: &Look,
        small: Option<String>,
        cx: &App,
    ) {
        if let Some(small) = small {
            let letters = line.text[range.clone()].char_indices();
            for ((at, letter), small) in letters.zip(small.chars()) {
                let at = range.start + at;
                let there = at..at + letter.len_utf8();
                self.swap(there, small.encode_utf8(&mut [0; 4]), look, None);
            }
            return;
        }
        let text = &line.text[range.clone()];
        let mut done = 0;
        for (at, letter) in text.match_indices([ATOM, '\t']) {
            self.push(&text[done..at], look);
            done = at + letter.len();
            let there = range.start + at..range.start + done;
            if letter == "\t" {
                // It has no letter in the font.
                self.swap(there, "    ", look, None);
                continue;
            }
            let found = line
                .atoms
                .binary_search_by_key(&there.start, |atom| atom.at);
            let inline = found.ok().map(|i| &line.atoms[i].inline);
            let special = inline.and_then(|inline| special(inline, cx));
            let (mut words, mut look) = special.unwrap_or_default();
            if let (Some(around), Some(Inline::Link { url })) = (self.around, inline) {
                if let Some(title) = (around.title)(url) {
                    words = title.text;
                }
                if (around.is_missing)(url) {
                    missing(&mut look, cx);
                }
            }
            // Nothing to see would be nothing to click on.
            let words = if words.is_empty() { "…" } else { &words };
            self.swap(there, words, &look, Some(inline.unwrap_or(&Inline::Break)));
        }
        self.push(&text[done..], look);
    }
}
