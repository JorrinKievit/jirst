//! The comments of a page as talks, and where in the text they are.
//!
//! Confluence takes a comment on words by how often the page has those words. For that it puts all
//! text of the page behind each other, with nothing between two blocks and nothing for a mention or
//! a line break. Text in a code block doesn't count. This is what "letters" means here.

#[cfg(test)]
mod tests;
mod threads;

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) use self::threads::like;
pub use self::threads::{Shown, Stand, Thread, with_waiting};
use super::merge::marks::marks;
use crate::adf::{content, kind, same::is_text};

/// How many letters around the words are kept, to find them back.
const AROUND: usize = 200;
/// How many of those have to be the same for it to be the same place.
const ENOUGH: usize = 20;

/// Where the mark of a comment is in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Counted in letters, see the top of this file. Empty when only a picture has the mark.
    Here(Range<usize>),
    Lost,
}

/// The first and last place in one, when something without the mark is in between.
pub fn place(doc: &Value, mark: &str) -> Place {
    let (mut at, mut found) = (0, None::<Range<usize>>);
    each(doc, &mut |node| {
        let end = at + text_of(node).chars().count();
        let has = |it: &Value| kind(it) == "annotation" && it["attrs"]["id"] == mark;
        if marks(node).iter().any(has) {
            found.get_or_insert(at..end).end = end;
        }
        at = end;
    });
    found.map_or(Place::Lost, Place::Here)
}

/// Everything that has letters or can have a mark.
fn each<'a>(node: &'a Value, act: &mut impl FnMut(&'a Value)) {
    if kind(node) == "codeBlock" {
        return;
    }
    act(node);
    content(node).iter().for_each(|it| each(it, act));
}

fn text_of(node: &Value) -> &str {
    let text = is_text(node).then(|| node["text"].as_str());
    text.flatten().unwrap_or_default()
}

/// The text of a page as Confluence looks for words in it. It reads a hard space as a normal one,
/// and refuses it in the words themselves.
pub fn letters(doc: &Value) -> Vec<char> {
    let mut out = Vec::new();
    each(doc, &mut |node| {
        let all = text_of(node).chars();
        out.extend(all.map(|it| if it == '\u{a0}' { ' ' } else { it }));
    });
    out
}

/// What someone selected for a comment, with enough around it to find it back in a later version.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Words {
    pub words: String,
    before: String,
    after: String,
    /// Which one it is of all places with these words.
    at: usize,
    /// The text that it was selected in.
    text: u64,
    /// No other place looked like it nearby, or as far as `before` and `after` go. When one did,
    /// what is left of them later can be the wrong one.
    is_only: bool,
    is_only_far: bool,
}

/// Where words are, as Confluence wants to hear it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub index: usize,
    pub count: usize,
    pub letters: Range<usize>,
}

impl Words {
    /// `None` when there is nothing in it but spaces.
    pub fn select(doc: &Value, range: Range<usize>) -> Option<Words> {
        let all = letters(doc);
        let range = range.start..range.end.min(all.len());
        let words = all.get(range.clone())?;
        let start = range.start + words.iter().position(|it| !it.is_whitespace())?;
        let end = range.start + words.iter().rposition(|it| !it.is_whitespace())? + 1;
        let words = &all[start..end];
        let text = |all: &[char]| all.iter().collect::<String>();
        let mut out = Words {
            words: text(words),
            before: text(&all[start.saturating_sub(AROUND)..start]),
            after: text(&all[end..all.len().min(end + AROUND)]),
            at: 0,
            text: hash(&all),
            is_only: false,
            is_only_far: false,
        };
        let places = places(&all, words);
        out.at = places.iter().position(|it| *it == start)?;
        let near = out.near(&all, &places);
        out.is_only = near.iter().filter(|it| it.1).count() == 1;
        out.is_only_far = near.iter().filter(|it| it.2).count() == 1;
        Some(out)
    }

    /// Which places have the same around them: enough of it, and all of it.
    fn near(&self, all: &[char], places: &[usize]) -> Vec<(usize, bool, bool)> {
        let chars = |text: &str| text.chars().collect::<Vec<_>>();
        let (before, after) = (chars(&self.before), chars(&self.after));
        let length = self.words.chars().count();
        let most = before.len() + after.len();
        let near = |at: usize| {
            let back = all[..at].iter().rev().zip(before.iter().rev());
            let on = all[at + length..].iter().zip(&after);
            back.take_while(|(a, b)| a == b).count() + on.take_while(|(a, b)| a == b).count()
        };
        let near = places.iter().map(|at| {
            let near = near(*at);
            // In a short text all of it has to be the same.
            let is_whole = near == most && near + length >= ENOUGH / 2;
            (*at, near >= ENOUGH || is_whole, is_whole)
        });
        near.collect()
    }

    /// Where these words are now. `None` when they are gone, or when nobody can tell which of
    /// several it was: a comment may never land on another place.
    pub fn letters(&self, doc: &Value) -> Option<Range<usize>> {
        self.find(doc).map(|it| it.letters)
    }

    /// The same, with what Confluence wants to hear.
    pub(super) fn find(&self, doc: &Value) -> Option<Found> {
        let all = letters(doc);
        let words: Vec<char> = self.words.chars().collect();
        let places = places(&all, &words);
        let index = match hash(&all) == self.text {
            true => self.at,
            false => {
                let near = self.near(&all, &places);
                let only = |fits: &dyn Fn(&(usize, bool, bool)) -> bool| {
                    let mut all = near.iter().enumerate().filter(|(_, it)| fits(it));
                    let first = all.next().map(|(index, _)| index);
                    first.filter(|_| all.next().is_none())
                };
                let near = self.is_only.then(|| only(&|it| it.1)).flatten();
                near.or_else(|| self.is_only_far.then(|| only(&|it| it.2)).flatten())?
            }
        };
        let start = *places.get(index)?;
        Some(Found {
            index,
            count: places.len(),
            letters: start..start + words.len(),
        })
    }
}

fn hash(all: &[char]) -> u64 {
    let mut hash = DefaultHasher::new();
    all.hash(&mut hash);
    hash.finish()
}

/// Every place where these words start. They can overlap: "aaaa" has "aa" three times.
fn places(all: &[char], words: &[char]) -> Vec<usize> {
    let windows = all.windows(words.len().max(1)).enumerate();
    windows
        .filter(|(_, it)| *it == words)
        .map(|(at, _)| at)
        .collect()
}

/// The text with the mark of a comment that someone is writing. Only to look at.
pub fn with_mark(doc: &Value, letters: &Range<usize>, mark: &str) -> Value {
    let mut out = doc.clone();
    mark_letters(&mut out, letters, mark);
    out
}

/// The text with the mark of a comment on these letters.
fn mark_letters(doc: &mut Value, letters: &Range<usize>, mark: &str) {
    fn put(node: &mut Value, at: &mut usize, letters: &Range<usize>, mark: &Value) {
        if kind(node) == "codeBlock" {
            return;
        }
        let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) else {
            return;
        };
        for mut child in std::mem::take(children) {
            if !is_text(&child) {
                put(&mut child, at, letters, mark);
                children.push(child);
                continue;
            }
            let all: Vec<char> = text_of(&child).chars().collect();
            let cut = |to: usize| to.clamp(*at, *at + all.len()) - *at;
            let cuts = [0, cut(letters.start), cut(letters.end), all.len()];
            for (n, cut) in cuts.windows(2).enumerate().filter(|(_, it)| it[0] < it[1]) {
                let mut part = child.clone();
                part["text"] = all[cut[0]..cut[1]].iter().collect::<String>().into();
                if n == 1 {
                    let old = marks(&child).iter().cloned();
                    part["marks"] = std::iter::once(mark.clone()).chain(old).collect();
                }
                children.push(part);
            }
            *at += all.len();
        }
    }
    let mark = json!({"type": "annotation",
        "attrs": {"annotationType": "inlineComment", "id": mark}});
    put(doc, &mut 0, letters, &mark);
}

/// Whether there is nothing in a comment that someone could read.
pub(super) fn is_empty(node: &Value) -> bool {
    match kind(node) {
        "text" => text_of(node).trim().is_empty(),
        "hardBreak" => true,
        // A picture, a mention and so on have nothing in them. An empty paragraph hasn't either.
        kind => match content(node) {
            [] => matches!(
                kind,
                "" | "doc" | "paragraph" | "heading" | "codeBlock" | "taskItem" | "decisionItem"
            ),
            all => all.iter().all(is_empty),
        },
    }
}
