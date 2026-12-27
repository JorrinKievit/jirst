//! Where the caret can go.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::{
    By, Editor, Spot, len,
    line::ATOM,
    tree::{self, Node},
};

impl Editor {
    /// One step from a place. Up and down need the layout, so those are up to the app.
    pub fn step(&self, from: Spot, by: By, forward: bool) -> Spot {
        let from = self.fix(from);
        let Some(path) = self.path(from.text) else {
            return from;
        };
        if let Some(text) = self.text_at(&path) {
            let at = step_in(&text.line.text, from.at, by, forward);
            if at != from.at || by == By::Line {
                return Spot { at, ..from };
            }
        } else if by == By::Line {
            return from;
        }
        match tree::next_leaf(&self.nodes, &path, forward) {
            Some(next) => self.node(&next).map_or(from, |node| Spot {
                text: node.key(),
                at: if forward { 0 } else { len(node) },
            }),
            None => Spot {
                at: match self.node(&path) {
                    Some(node) if forward => len(node),
                    _ => 0,
                },
                ..from
            },
        }
    }

    /// The word at a place, or the spaces or sign there. For a double click.
    pub fn word(&self, spot: Spot) -> Range<usize> {
        let spot = self.fix(spot);
        let Some(text) = self.text_with(spot.text) else {
            return 0..1;
        };
        let text = &text.line.text;
        let mut last = 0..0;
        for (at, word) in text.split_word_bound_indices() {
            last = at..at + word.len();
            if spot.at < last.end {
                break;
            }
        }
        last
    }

    /// The nearest place that exists.
    pub(super) fn fix(&self, spot: Spot) -> Spot {
        let path = self.path(spot.text);
        match path.as_ref().and_then(|path| self.node(path)) {
            Some(Node::Text(it)) => Spot {
                at: letter_start(&it.line.text, spot.at),
                ..spot
            },
            Some(Node::Whole(_)) => Spot {
                at: spot.at.min(1),
                ..spot
            },
            _ => {
                let first = tree::end_leaf(&self.nodes, false);
                let first = first.and_then(|path| self.node(&path));
                Spot {
                    text: first.map_or(0, Node::key),
                    at: 0,
                }
            }
        }
    }
}

/// The part between two atoms that a place is in, and where that part starts.
/// Without this, an accent after an atom would be seen as part of it.
fn part(text: &str, at: usize) -> (usize, &str) {
    let start = text[..at].rfind(ATOM).map_or(0, |i| i + ATOM.len_utf8());
    let end = text[at..].find(ATOM).map_or(text.len(), |i| at + i);
    (start, &text[start..end])
}

/// The last place at or before `at` that isn't inside a letter.
pub(super) fn letter_start(text: &str, at: usize) -> usize {
    let at = text.floor_char_boundary(at.min(text.len()));
    if at == text.len() {
        return at;
    }
    let (start, part) = part(text, at);
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at - start, part.len(), true);
    match cursor.is_boundary(part, 0) {
        Ok(false) => start + cursor.prev_boundary(part, 0).ok().flatten().unwrap_or(0),
        _ => at,
    }
}

fn step_in(text: &str, at: usize, by: By, forward: bool) -> usize {
    let (before, after) = text.split_at(at);
    match (by, forward) {
        (By::Letter, true) => at + next_letter(after),
        (By::Letter, false) => at - last_letter(before),
        (By::Line, true) => at + after.find('\n').unwrap_or(after.len()),
        (By::Line, false) => before.rfind('\n').map_or(0, |i| i + 1),
        (By::Word, true) => {
            // To the start of the next word on Windows and Linux, to the end of this one on a Mac.
            let mut words = after.split_word_bounds().peekable();
            let mut end = at;
            let is_space = |word: &&str| word.trim().is_empty();
            if cfg!(target_os = "macos") {
                while let Some(space) = words.next_if(is_space) {
                    end += space.len();
                }
                return end + words.next().map_or(0, str::len);
            }
            end += words.next_if(|word| !is_space(word)).map_or(0, str::len);
            while let Some(space) = words.next_if(is_space) {
                end += space.len();
            }
            end
        }
        (By::Word, false) => {
            let mut start = at;
            for word in before.split_word_bounds().rev() {
                start -= word.len();
                if !word.trim().is_empty() {
                    break;
                }
            }
            start
        }
    }
}

fn next_letter(after: &str) -> usize {
    if after.starts_with(ATOM) {
        return ATOM.len_utf8();
    }
    let (_, part) = part(after, 0);
    part.graphemes(true).next().map_or(0, str::len)
}

fn last_letter(before: &str) -> usize {
    if before.ends_with(ATOM) {
        return ATOM.len_utf8();
    }
    let (_, part) = part(before, before.len());
    part.graphemes(true).next_back().map_or(0, str::len)
}
