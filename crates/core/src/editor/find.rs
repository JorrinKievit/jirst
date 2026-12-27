//! Finding words in all blocks, and replacing them.

use std::ops::Range;

use super::{
    Editor, Refused, Spot, TextNode,
    act::clean,
    line::{ATOM, Line},
    steps::letter_start,
    tree::{Node, Path},
};
use crate::adf;

/// What to look for.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Find {
    pub words: String,
    /// Upper and lower case count.
    pub case: bool,
    /// Not in the middle of a word.
    pub whole: bool,
}

/// Where the words are.
#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    /// The key of the block.
    pub text: u64,
    pub range: Range<usize>,
}

impl Editor {
    /// Every place with the words, in the order of the document. Also in closed expands, which
    /// the editor doesn't know about. Not in titles of expands and in blocks that are one piece.
    pub fn find(&self, find: &Find) -> Vec<Hit> {
        let mut texts = Vec::new();
        add_texts(&self.nodes, &mut Vec::new(), &mut texts);
        let hits = texts.into_iter().flat_map(|(_, text)| {
            let ranges = hits_in(&text.line.text, find).into_iter();
            ranges.map(|range| Hit {
                text: text.key,
                range,
            })
        });
        hits.collect()
    }

    /// Replaces one of them, if it is still there. The caret comes after it.
    pub fn replace(&mut self, hit: &Hit, find: &Find, with: &str) -> Result<(), Refused> {
        self.once(|it| {
            let path = it.path(hit.text).ok_or(Refused::Nothing)?;
            let text = it.text_at(&path).ok_or(Refused::Nothing)?;
            if !hits_in(&text.line.text, find).contains(&hit.range) {
                return Err(Refused::Nothing);
            }
            it.replace_in(&path, std::slice::from_ref(&hit.range), with);
            it.put_caret(hit.text, hit.range.start + clean(with).len());
            Ok(())
        })
    }

    /// Replaces all of them in one step, and says how many there were.
    pub fn replace_all(&mut self, find: &Find, with: &str) -> usize {
        let done = self.once(|it| {
            let mut texts = Vec::new();
            add_texts(&it.nodes, &mut Vec::new(), &mut texts);
            let found: Vec<_> = texts
                .into_iter()
                .map(|(path, text)| (path, hits_in(&text.line.text, find)))
                .filter(|(_, hits)| !hits.is_empty())
                .collect();
            for (path, hits) in &found {
                it.replace_in(path, hits, with);
            }
            Ok(found.iter().map(|(_, hits)| hits.len()).sum())
        });
        done.unwrap_or(0)
    }

    /// The new words look as the first letter they replace, and keep every comment.
    fn replace_in(&mut self, path: &[usize], hits: &[Range<usize>], with: &str) {
        let with = clean(with);
        let Some(text) = self.text_mut(path) else {
            return;
        };
        let (key, old) = (text.key, std::mem::take(&mut text.line));
        let mut line = Line::default();
        let mut from = 0;
        for hit in hits {
            line.push(old.slice(from..hit.start));
            let mut marks = Vec::clone(&old.marks_of_letter(hit.start));
            for (_, more) in old.segments(hit.clone()) {
                let comments = more.iter().filter(|mark| adf::kind(mark) == "annotation");
                for mark in comments {
                    if !marks.contains(mark) {
                        marks.push(mark.clone());
                    }
                }
            }
            line.push(Line::marked(&with, &marks.into()));
            from = hit.end;
        }
        line.push(old.slice(from..old.text.len()));
        text.line = line;
        let moved = |spot: Spot| {
            let mut at = spot.at;
            // From the back, so the places of the others stay right.
            for hit in hits.iter().rev().filter(|hit| hit.start < spot.at) {
                // In the middle of one: after the new words.
                at = at.max(hit.end) - hit.len() + with.len();
            }
            Spot { at, ..spot }
        };
        for spot in [&mut self.selection.anchor, &mut self.selection.head] {
            if spot.text == key {
                *spot = moved(*spot);
            }
        }
    }
}

fn add_texts<'a>(nodes: &'a [Node], path: &mut Path, out: &mut Vec<(Path, &'a TextNode)>) {
    for (i, node) in nodes.iter().enumerate() {
        path.push(i);
        match node {
            Node::Text(it) => out.push((path.clone(), it)),
            node => add_texts(node.children(), path, out),
        }
        path.pop();
    }
}

fn hits_in(text: &str, find: &Find) -> Vec<Range<usize>> {
    let folded = |text: &str| match find.case {
        true => text.to_owned(),
        false => text.chars().flat_map(char::to_lowercase).collect(),
    };
    let words = folded(&find.words);
    if words.is_empty() || words.contains(ATOM) {
        return Vec::new();
    }
    let there = folded(text);
    if !there.contains(&words) {
        return Vec::new();
    }
    // Where each byte of the folded text comes from. None in the middle of a letter.
    let mut from = vec![None; there.len() + 1];
    let mut at = 0;
    for (start, c) in text.char_indices() {
        from[at] = Some(start);
        at += match find.case {
            true => c.len_utf8(),
            false => c.to_lowercase().map(char::len_utf8).sum(),
        };
    }
    from[at] = Some(text.len());
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let is_hit = |range: &Range<usize>| {
        // Not the e of an é that is written as two.
        let is_letter = |at: usize| letter_start(text, at) == at;
        let around = || {
            let before = text[..range.start].chars().next_back();
            let after = text[range.end..].chars().next();
            let [first, last] = [
                text[range.clone()].chars().next(),
                text[range.clone()].chars().next_back(),
            ];
            !(is_word(before) && is_word(first)) && !(is_word(last) && is_word(after))
        };
        is_letter(range.start) && is_letter(range.end) && (!find.whole || around())
    };
    let mut hits = Vec::new();
    let mut next = 0;
    while let Some(found) = there[next..].find(&words) {
        let (start, end) = (next + found, next + found + words.len());
        let range = from[start].zip(from[end]).map(|(start, end)| start..end);
        match range.filter(is_hit) {
            Some(range) => {
                hits.push(range);
                next = end;
            }
            None => next = start + there[start..].chars().next().map_or(1, char::len_utf8),
        }
    }
    hits
}
