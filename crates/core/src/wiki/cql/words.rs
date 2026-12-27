//! The syntax of the search box, which `~` in CQL has too: words, `"a phrase"`, `AND`, `OR`,
//! `NOT`, brackets, `?` and `*`.
//!
//! The two don't find the same. The search box follows its help page and is generous, as someone
//! who looks for something wants. `~` has to give what Confluence gives, or say that it can't.

use std::{collections::HashSet, ops::Range};

use unicode_segmentation::UnicodeSegmentation;

use super::{CqlError, Hit};
use crate::{jql::DEEPEST, search::fold};

/// How words without anything in between belong together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    All,
    Any,
}

/// What someone looks for.
#[derive(Clone, PartialEq)]
pub struct Words {
    part: Option<Part>,
    /// `~` in Confluence does something with it that nobody can predict, such as `a OR b AND c`,
    /// or that Jirst doesn't do, such as `roam~`.
    odd: bool,
}

#[derive(Clone, PartialEq)]
enum Part {
    All(Vec<Part>),
    Any(Vec<Part>),
    Not(Box<Part>),
    /// As typed, with `?` and `*`.
    Word(String),
    Phrase(String),
}

/// Whether something is found. `Maybe` is for Confluence to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Sure {
    No,
    Maybe,
    Yes,
}

impl Sure {
    pub fn not(self) -> Sure {
        match self {
            Sure::No => Sure::Yes,
            Sure::Maybe => Sure::Maybe,
            Sure::Yes => Sure::No,
        }
    }
}

impl From<bool> for Sure {
    fn from(yes: bool) -> Sure {
        if yes { Sure::Yes } else { Sure::No }
    }
}

/// Reads what someone typed. An operator or a bracket that has nothing with it yet counts as
/// nothing, because someone can still be typing. Only `*` or `?` at the start of a word is wrong.
pub fn words(text: &str, join: Join) -> Result<Words, CqlError> {
    let mut reader = Reader {
        tokens: tokens(text)?,
        next: 0,
        depth: 0,
        join,
        odd: false,
    };
    let part = reader.level()?;
    let odd = reader.odd;
    Ok(Words { part, odd })
}

#[derive(Clone, PartialEq)]
enum Token {
    Word(String),
    Phrase(String),
    /// A phrase without its last quote.
    Open(String),
    And,
    Or,
    Not,
    Start,
    End,
}

fn tokens(text: &str) -> Result<Vec<(usize, Token)>, CqlError> {
    let quote = |c| matches!(c, '"' | '“' | '”' | '„');
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        let size = first.len_utf8();
        let (token, length) = match first {
            c if c.is_whitespace() => {
                at += size;
                continue;
            }
            '(' => (Token::Start, size),
            ')' => (Token::End, size),
            c if quote(c) => match rest[size..].char_indices().find(|(_, c)| quote(*c)) {
                Some((end, c)) => (
                    Token::Phrase(rest[size..size + end].into()),
                    size + end + c.len_utf8(),
                ),
                None => (Token::Open(rest[size..].into()), rest.len()),
            },
            _ => {
                let ends = |c: char| c.is_whitespace() || quote(c) || matches!(c, '(' | ')');
                let length = rest.find(ends).unwrap_or(rest.len());
                let token = match &rest[..length] {
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "NOT" => Token::Not,
                    word if word.starts_with(['*', '?']) && has_letters(word) => {
                        let message = "Put a letter before * or ?";
                        return Err(CqlError { at, message });
                    }
                    word => Token::Word(word.into()),
                };
                (token, length)
            }
        };
        all.push((at, token));
        at += length;
    }
    Ok(all)
}

fn has_letters(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
}

struct Reader {
    tokens: Vec<(usize, Token)>,
    next: usize,
    depth: usize,
    join: Join,
    odd: bool,
}

impl Reader {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.next).map(|(_, token)| token)
    }

    /// Everything up to the bracket that closes this, or the end. `AND` goes before `OR`, and a
    /// `NOT` without `AND` or `OR` takes away from everything before it.
    fn level(&mut self) -> Result<Option<Part>, CqlError> {
        let mut any: Vec<Vec<Part>> = Vec::new();
        let mut without = Vec::new();
        let (mut ors, mut ands) = (false, false);
        // What stands between the last part and the next.
        let mut between = None;
        while let Some(token) = self.peek().cloned() {
            let at = self.tokens[self.next].0;
            let start = any.is_empty() && without.is_empty();
            let mut not = false;
            match token {
                Token::End if self.depth > 0 => break,
                Token::And | Token::Or => {
                    self.odd |= start || between.is_some();
                    between = Some(token);
                    self.next += 1;
                    continue;
                }
                Token::Not => {
                    // `a AND NOT b` is `a NOT b`, but after `OR` it's something else.
                    self.odd |= start || between == Some(Token::Or);
                    not = true;
                    self.next += 1;
                    while self.peek() == Some(&Token::Not) {
                        self.odd = true;
                        not = !not;
                        self.next += 1;
                    }
                }
                _ => {}
            }
            let Some(part) = self.one(at)? else {
                continue;
            };
            let part = match not {
                true => Part::Not(Box::new(part)),
                false => part,
            };
            let joined = match between.take() {
                None if start => None,
                None if not => {
                    without.push(part);
                    continue;
                }
                None => Some(self.join == Join::Any),
                Some(token) => Some(token == Token::Or),
            };
            ors |= joined == Some(true);
            ands |= joined == Some(false);
            match any.last_mut() {
                Some(last) if joined != Some(true) => last.push(part),
                _ => any.push(vec![part]),
            }
        }
        self.odd |= between.is_some() || ors && (ands || !without.is_empty());
        let any = any.into_iter().filter_map(|all| many(all, Part::All));
        let mut all: Vec<_> = many(any.collect(), Part::Any).into_iter().collect();
        all.extend(without);
        Ok(many(all, Part::All))
    }

    fn one(&mut self, at: usize) -> Result<Option<Part>, CqlError> {
        let Some(token) = self.peek().cloned() else {
            self.odd = true;
            return Ok(None);
        };
        if matches!(token, Token::And | Token::Or) {
            self.odd = true;
            return Ok(None);
        }
        if token == Token::End && self.depth > 0 {
            self.odd = true;
            return Ok(None);
        }
        self.next += 1;
        Ok(match token {
            Token::Start => {
                if self.depth == DEEPEST {
                    let message = "This is nested too deep";
                    return Err(CqlError { at, message });
                }
                self.depth += 1;
                let inside = self.level()?;
                self.depth -= 1;
                match self.peek() {
                    Some(Token::End) => self.next += 1,
                    _ => self.odd = true,
                }
                self.odd |= inside.is_none();
                inside
            }
            Token::Word(word) => {
                self.odd |= has_syntax(&word);
                has_letters(&word).then_some(Part::Word(word))
            }
            Token::Phrase(text) | Token::Open(text) => {
                self.odd |= text.contains(['*', '?', '\\'])
                    || matches!(self.tokens[self.next - 1].1, Token::Open(_));
                has_letters(&text).then_some(Part::Phrase(text))
            }
            _ => {
                self.odd = true;
                None
            }
        })
    }
}

/// Lucene, which reads it at Confluence, does something with these.
fn has_syntax(word: &str) -> bool {
    word.starts_with(['+', '-', '!', '/'])
        || word.contains(['~', '^', '[', ']', '{', '}', ':', '\\'])
        || word.contains("&&")
        || word.contains("||")
        // Together with another sign it's unclear where the word ends.
        || word.contains(['*', '?'])
            && word.contains(|c: char| !c.is_alphanumeric() && !matches!(c, '*' | '?' | '_'))
}

fn many(mut parts: Vec<Part>, join: impl FnOnce(Vec<Part>) -> Part) -> Option<Part> {
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(join(parts)),
    }
}

// The search box.

impl Words {
    /// Nothing to look for.
    pub fn is_empty(&self) -> bool {
        self.part.is_none()
    }

    /// For the search box: capitals, accents and the signs between words make no difference, and
    /// a word also finds its plural.
    pub fn matches(&self, text: &str) -> bool {
        let text = fold(text);
        let whole = text.split_whitespace();
        let whole = whole.map(|it| it.trim_matches(|c: char| !c.is_alphanumeric()));
        let text = Folded {
            words: pieces(&text),
            whole: whole.collect(),
        };
        self.part.as_ref().is_none_or(|part| part.matches(&text))
    }
}

struct Folded<'a> {
    words: Vec<&'a str>,
    /// Up to the spaces, for `http*.atlassian.*`.
    whole: Vec<&'a str>,
}

fn pieces(text: &str) -> Vec<&str> {
    let pieces = text.split(|c: char| !c.is_alphanumeric());
    pieces.filter(|it| !it.is_empty()).collect()
}

impl Part {
    fn matches(&self, text: &Folded) -> bool {
        match self {
            Part::All(parts) => parts.iter().all(|part| part.matches(text)),
            Part::Any(parts) => parts.iter().any(|part| part.matches(text)),
            Part::Not(part) => !part.matches(text),
            Part::Word(word) if word.contains(['*', '?']) => {
                let word = fold(word);
                let start = word.split(['*', '?']).next().unwrap_or_default();
                let mut all = text.words.iter().chain(&text.whole);
                all.any(|it| it.starts_with(start) && fits(&word, it))
            }
            Part::Word(word) => {
                let word = fold(word);
                next_to_each_other(&text.words, &pieces(&word), |a, b| {
                    a == b || is_plural(a, b) || is_plural(b, a)
                })
            }
            Part::Phrase(phrase) => {
                let phrase = fold(phrase);
                next_to_each_other(&text.words, &pieces(&phrase), |a, b| a == b)
            }
        }
    }
}

fn next_to_each_other<T>(text: &[T], phrase: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    let mut places = text.windows(phrase.len().max(1));
    phrase.is_empty() || places.any(|place| place.iter().zip(phrase).all(|(a, b)| same(a, b)))
}

/// `?` is one letter, and `*` any number.
fn fits(pattern: &str, word: &str) -> bool {
    let (pattern, word): (Vec<_>, Vec<_>) = (pattern.chars().collect(), word.chars().collect());
    let (mut p, mut w) = (0, 0);
    // Where to go on when it doesn't fit: after the last star, one letter further.
    let mut back = None;
    while w < word.len() {
        match pattern.get(p) {
            Some('*') => {
                back = Some((p + 1, w));
                p += 1;
            }
            Some(c) if *c == '?' || *c == word[w] => (p, w) = (p + 1, w + 1),
            _ => match back {
                Some((after, from)) => {
                    back = Some((after, from + 1));
                    (p, w) = (after, from + 1);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

// The search box, asked of an index of words instead of one text at a time.

/// Something to look up in an index.
#[derive(Clone, PartialEq)]
pub(in crate::wiki) enum Leaf {
    /// These next to each other. Each of the forms can be the last one.
    Near(Vec<String>, Vec<String>),
    /// A word for each of these patterns, with `?` and `*`.
    Like(Vec<String>),
}

impl Leaf {
    /// `None` for signs only.
    fn of(part: &Part) -> Option<Leaf> {
        let (text, is_phrase) = match part {
            Part::Word(word) if word.contains(['*', '?']) => {
                let word = fold(word);
                let sign = |c: char| !c.is_alphanumeric() && !matches!(c, '*' | '?');
                let all = word.split(sign).filter(|it| has_letters(it));
                return Some(Leaf::Like(all.map(String::from).collect()));
            }
            Part::Word(text) => (text, false),
            Part::Phrase(text) => (text, true),
            _ => return None,
        };
        let text = fold(text);
        let mut words: Vec<String> = pieces(&text).into_iter().map(String::from).collect();
        let last = words.pop()?;
        let forms = match is_phrase {
            true => vec![last],
            false => forms(&last),
        };
        Some(Leaf::Near(words, forms))
    }

    /// Where it is in a text that is cut in words.
    fn places(&self, words: &[(Range<usize>, String)], out: &mut Vec<Range<usize>>) {
        match self {
            Leaf::Near(first, last) => {
                for place in words.windows(first.len() + 1) {
                    let same = place.iter().zip(first).all(|((_, it), word)| it == word);
                    let end = &place[first.len()];
                    if same && last.contains(&end.1) {
                        out.push(place[0].0.start..end.0.end);
                    }
                }
            }
            Leaf::Like(all) => {
                let is_one =
                    |it: &&(Range<usize>, String)| all.iter().any(|like| fits(like, &it.1));
                out.extend(words.iter().filter(is_one).map(|it| it.0.clone()));
            }
        }
    }
}

/// The word with its plural, or the one that it is the plural of.
fn forms(word: &str) -> Vec<String> {
    let mut all = vec![format!("{word}s"), format!("{word}es")];
    all.extend(word.strip_suffix('y').map(|it| format!("{it}ies")));
    all.extend(word.strip_suffix("ies").map(|it| format!("{it}y")));
    all.extend(
        ["s", "es"]
            .iter()
            .filter_map(|end| word.strip_suffix(end).map(String::from)),
    );
    all.retain(|it| is_plural(it, word) || is_plural(word, it));
    all.insert(0, word.into());
    all
}

/// Whether a pattern of [`Leaf::Like`] fits a word of the index.
pub(in crate::wiki) fn is_like(pattern: &str, word: &str) -> bool {
    fits(pattern, word)
}

impl Words {
    /// The ones of `all` that have this. `find` gives everything that has a leaf.
    pub(in crate::wiki) fn among<E>(
        &self,
        all: &HashSet<u64>,
        find: &mut impl FnMut(&Leaf) -> Result<HashSet<u64>, E>,
    ) -> Result<HashSet<u64>, E> {
        match &self.part {
            Some(part) => part.among(all, find),
            None => Ok(all.clone()),
        }
    }

    /// Everything that a hit can have, without what it may not have.
    pub(in crate::wiki) fn wanted(&self) -> Vec<Leaf> {
        fn add(part: &Part, out: &mut Vec<Leaf>) {
            match part {
                Part::All(parts) | Part::Any(parts) => parts.iter().for_each(|it| add(it, out)),
                Part::Not(_) => {}
                leaf => out.extend(Leaf::of(leaf)),
            }
        }
        let mut out = Vec::new();
        self.part.iter().for_each(|part| add(part, &mut out));
        out
    }
}

/// Where these are in a text, from left to right and without overlap.
pub(in crate::wiki) fn places(leaves: &[Leaf], text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, letter) in text.char_indices().chain([(text.len(), ' ')]) {
        match (letter.is_alphanumeric(), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                words.push((from..at, fold(&text[from..at])));
                start = None;
            }
            _ => {}
        }
    }
    let mut all = Vec::new();
    leaves.iter().for_each(|leaf| leaf.places(&words, &mut all));
    all.sort_by_key(|it| (it.start, it.end));
    let mut out: Vec<Range<usize>> = Vec::new();
    for place in all {
        match out.last_mut() {
            Some(last) if place.start < last.end => last.end = last.end.max(place.end),
            _ => out.push(place),
        }
    }
    out
}

impl Part {
    fn among<E>(
        &self,
        all: &HashSet<u64>,
        find: &mut impl FnMut(&Leaf) -> Result<HashSet<u64>, E>,
    ) -> Result<HashSet<u64>, E> {
        Ok(match self {
            Part::All(parts) => {
                let mut left = all.clone();
                for part in parts {
                    left = part.among(&left, find)?;
                }
                left
            }
            Part::Any(parts) => {
                let mut found = HashSet::new();
                for part in parts {
                    found.extend(part.among(all, find)?);
                }
                found
            }
            Part::Not(part) => {
                let found = part.among(all, find)?;
                all.difference(&found).copied().collect()
            }
            leaf => match Leaf::of(leaf) {
                Some(leaf) => find(&leaf)?.intersection(all).copied().collect(),
                None => all.clone(),
            },
        })
    }
}

// `~`, as Confluence answers it.

/// A page as `~` sees it: the title, the text and each label on its own.
pub(super) struct Seen {
    pub parts: Vec<Vec<String>>,
    /// Without the text it can have more words.
    pub whole: bool,
}

/// Confluence leaves these out, also out of a phrase.
const SKIPPED: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

fn skipped(word: &str) -> bool {
    SKIPPED.contains(&word)
}

/// The words as Confluence cuts them: `Dev_Prod`, `v2.10`, `it's` and an address of an email stay
/// one word, and `re-use` is two. Accents stay.
pub(super) fn cut(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut end = 0;
    for (at, word) in text.unicode_word_indices() {
        let before = &text[end..at];
        end = at + word.len();
        let word = word.to_lowercase().replace('’', "'");
        match all.last_mut() {
            Some(last) if before == "@" => {
                last.push('@');
                last.push_str(&word);
            }
            _ => all.push(word),
        }
    }
    all
}

impl Words {
    /// What `~` in Confluence does with this.
    pub(super) fn find(&self, seen: &Seen) -> Sure {
        if self.odd {
            return Sure::Maybe;
        }
        // Without a word that counts it finds everything.
        let found = self.part.as_ref().and_then(|part| part.find(seen));
        found.unwrap_or(Sure::Yes)
    }

    /// The pages it can find, from what `starts` gives for the start of a word. `None` when that
    /// is all of them, or not known.
    pub(super) fn narrow(
        &self,
        starts: &impl Fn(&str) -> Option<HashSet<Hit>>,
    ) -> Option<HashSet<Hit>> {
        self.part.as_ref().filter(|_| !self.odd)?.narrow(starts)
    }
}

impl Part {
    /// `None` when no word in it counts.
    fn find(&self, seen: &Seen) -> Option<Sure> {
        let missing = if seen.whole { Sure::No } else { Sure::Maybe };
        let anywhere = |found: &dyn Fn(&[String]) -> Sure| {
            let best = seen.parts.iter().map(|part| found(part)).max();
            best.unwrap_or(Sure::No).max(missing)
        };
        match self {
            Part::All(parts) => parts.iter().filter_map(|part| part.find(seen)).min(),
            Part::Any(parts) => parts.iter().filter_map(|part| part.find(seen)).max(),
            Part::Not(part) => part.find(seen).map(Sure::not),
            Part::Word(word) if word.contains(['*', '?']) => {
                let word = word.to_lowercase();
                Some(anywhere(&|part| {
                    let fit = part.iter().map(|it| fits_stored(&word, it));
                    fit.max().unwrap_or(Sure::No)
                }))
            }
            Part::Word(word) => {
                let words = cut(word).into_iter().filter(|word| !skipped(word));
                let one = |word: String| {
                    let word = Form::of(&word);
                    anywhere(&|part| {
                        let same = part.iter().map(|it| word.same(it));
                        same.max().unwrap_or(Sure::No)
                    })
                };
                words.map(one).min()
            }
            Part::Phrase(phrase) => {
                let mut words = cut(phrase);
                let gap = |words: &[String]| words.iter().any(|word| skipped(word));
                while words.last().is_some_and(|word| skipped(word)) {
                    words.pop();
                }
                let first = words.iter().position(|word| !skipped(word))?;
                words.drain(..first);
                let forms: Vec<_> = words.iter().map(|word| Form::of(word)).collect();
                let place = |part: &[String]| {
                    let places = part.windows(words.len()).map(|place| {
                        let same = place.iter().zip(&forms).map(|(it, form)| form.same(it));
                        same.min().unwrap_or(Sure::No)
                    });
                    places.max().unwrap_or(Sure::No)
                };
                Some(anywhere(&|part| match place(part) {
                    // It found nothing for `café the admin`, which was there. So who knows.
                    _ if gap(&words) => {
                        let mut words = words.iter().filter(|word| !skipped(word));
                        let there = |word: &String| {
                            part.iter().any(|it| Form::of(word).same(it) != Sure::No)
                        };
                        Sure::from(words.all(there)).min(Sure::Maybe)
                    }
                    Sure::No if gap(part) => {
                        let part: Vec<_> =
                            part.iter().filter(|word| !skipped(word)).cloned().collect();
                        place(&part).min(Sure::Maybe)
                    }
                    found => found,
                }))
            }
        }
    }

    fn narrow(&self, starts: &impl Fn(&str) -> Option<HashSet<Hit>>) -> Option<HashSet<Hit>> {
        let all_of = |sets: &mut dyn Iterator<Item = Option<HashSet<Hit>>>| {
            sets.flatten().reduce(|a, b| &a & &b)
        };
        let word = |word: &str| starts(&start(word)?);
        match self {
            Part::All(parts) => all_of(&mut parts.iter().map(|part| part.narrow(starts))),
            Part::Any(parts) => {
                let sets: Option<Vec<_>> = parts.iter().map(|part| part.narrow(starts)).collect();
                sets?.into_iter().reduce(|a, b| &a | &b)
            }
            Part::Not(_) => None,
            Part::Word(text) if text.contains(['*', '?']) => {
                let text = text.to_lowercase();
                // Confluence can keep `company` for `companies`.
                word(text.split(['*', '?']).next()?.trim_end_matches(['e', 'y']))
            }
            Part::Word(text) | Part::Phrase(text) => {
                let words = cut(text).into_iter().filter(|word| !skipped(word));
                all_of(&mut words.map(|it| {
                    // The others start with it.
                    word(Form::of(&it).start())
                }))
            }
        }
    }
}

/// The letters and digits that it starts with, without accents.
fn start(word: &str) -> Option<String> {
    let word = fold(word);
    let end = word.find(|c: char| !c.is_alphanumeric());
    let word = &word[..end.unwrap_or(word.len())];
    (!word.is_empty()).then(|| word.into())
}

/// A pattern has to fit what Confluence keeps of a word, such as `page` for `pages`: then `page*`
/// finds it and `pages*` doesn't.
fn fits_stored(pattern: &str, word: &str) -> Sure {
    let start = pattern.split(['*', '?']).next().unwrap_or_default();
    // `company*` can fit `companies`. Most words end here.
    if !word.starts_with(start.trim_end_matches(['e', 'y'])) {
        return Sure::No;
    }
    let stems = stems(word);
    let mut fit = vec![fits(pattern, word)];
    if stems.len() > 1 {
        for stem in &stems {
            fit.extend(["", "e", "y"].map(|end| fits(pattern, &format!("{stem}{end}"))));
        }
    }
    match fit.iter().filter(|fits| **fits).count() {
        0 => Sure::No,
        all if all == fit.len() => Sure::Yes,
        _ => Sure::Maybe,
    }
}

/// Confluence finds other forms of a word too, by a dictionary. It has `site` for `sites` and
/// `stop` for `stopped`, but not `dish` for `dishes` or `stop` for `stopping`. So only the same
/// word is certain, and a form with one of these ends is for Confluence.
// ponytail: other forms count as another word, such as `French` for `France` or `happiness` for
// `happy`. Of the second kind 19 pairs were tried, and Confluence found none.
const ENDS: [&str; 34] = [
    "s", "es", "ies", "e", "y", "ed", "ied", "er", "ers", "ier", "est", "iest", "ing", "ings",
    "ly", "ily", "ness", "ment", "ments", "ion", "ions", "ation", "ations", "al", "able", "ible",
    "ity", "ities", "ive", "or", "ors", "ize", "ized", "ful",
];

/// A word that someone looks for, with its stems worked out once for all words of all pages.
struct Form<'a> {
    word: &'a str,
    stems: Vec<&'a str>,
}

impl<'a> Form<'a> {
    fn of(word: &'a str) -> Form<'a> {
        let stems = stems(word);
        Form { word, stems }
    }

    /// Each related word starts with it.
    fn start(&self) -> &'a str {
        let shortest = self.stems.iter().min_by_key(|stem| stem.len());
        shortest.copied().unwrap_or(self.word)
    }

    /// Whether Confluence finds this other word too.
    fn same(&self, other: &str) -> Sure {
        if self.word == other {
            return Sure::Yes;
        }
        // Most words end here.
        let related = other.starts_with(self.start())
            && stems(other).iter().any(|stem| self.stems.contains(stem));
        Sure::from(related).min(Sure::Maybe)
    }
}

/// What can be left of a word without its end. The word starts with each of these.
fn stems(word: &str) -> Vec<&str> {
    let mut stems = vec![word];
    for stem in ENDS.iter().filter_map(|end| word.strip_suffix(end)) {
        let mut letters = stem.chars().rev();
        let (last, before) = (letters.next(), letters.next());
        if let (Some(last), Some(before)) = (last, before) {
            stems.push(stem);
            // `stopped` of `stop`.
            if last == before && letters.next().is_some() {
                stems.push(&stem[..stem.len() - last.len_utf8()]);
            }
        }
    }
    stems
}

/// For the search box, which can find a bit more.
fn is_plural(many: &str, one: &str) -> bool {
    let Some(end) = many.strip_prefix(one) else {
        // `companies` of `company`.
        let one = one.strip_suffix('y');
        return one.is_some_and(|one| many.strip_suffix("ies") == Some(one) && one.len() > 1);
    };
    let letters = one.len() > 1 && one.ends_with(|c: char| c.is_alphabetic());
    letters
        && many != "news"
        && match end {
            // `status` and `analysis` aren't more of something.
            "s" => !one.ends_with(['s', 'u', 'i']),
            // `wines` aren't more than one `win`.
            "es" => ["s", "x", "z", "ch", "sh", "o"]
                .iter()
                .any(|it| one.ends_with(it)),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(typed: &str, join: Join, texts: &[&'static str]) -> Vec<&'static str> {
        let words = words(typed, join).unwrap_or_else(|error| panic!("{typed}: {error}"));
        let found = texts.iter().filter(|text| words.matches(text));
        found.copied().collect()
    }

    /// Each sentence of Confluence's help page about the search box.
    #[test]
    fn as_the_help_page_says() {
        let all = |typed, texts: &[&'static str]| found(typed, Join::All, texts);
        let teams = ["Dev/Prod", "Dev & Prod", "Dev_Prod", "Dev Prod"];
        let others = ["Dev", "Prod", "Prod Dev"];
        for typed in ["\"Dev/Prod\"", "\"dev prod\"", "\"Dev_Prod\""] {
            assert_eq!(all(typed, &[&teams[..], &others].concat()), teams);
        }
        let boxes = ["the entire boxes", "the entire box", "boxes, entire"];
        assert_eq!(all("\"entire boxes\"", &boxes), boxes[..1]);
        assert_eq!(
            all("\"the admin\"", &["the admin", "an admin"]),
            ["the admin"]
        );

        let food = ["chalk", "cheese", "chalk and cheese", "butter with chalk"];
        assert_eq!(all("chalk OR cheese", &food), food);
        assert_eq!(all("chalk AND cheese", &food), food[2..3]);
        assert_eq!(all("chalk NOT cheese", &food), ["chalk", food[3]]);
        assert_eq!(all("(cheese OR butter) AND chalk", &food), food[2..]);

        let words = ["butter", "better", "bitten", "batter"];
        assert_eq!(all("b?tter", &words), ["butter", "better", "batter"]);
        let chicks = ["chicken", "chickpea", "chick", "cha"];
        assert_eq!(all("chick*", &chicks), chicks[..3]);
        assert_eq!(all("c*c*", &chicks), chicks[..3]);
        assert_eq!(all("c*c?", &chicks), ["chick"]);
        let links = [
            "see http://a.atlassian.net",
            "https://b.atlassian.com/x.",
            "atlassian",
        ];
        assert_eq!(all("http*.atlassian.*", &links), links[..2]);
        let posts = [
            "outage in the past: a blog post",
            "stage past blog post",
            "outage past blog",
        ];
        let typed = "o?tag* AND past AND (\"blog\" AND \"post\")";
        assert_eq!(all(typed, &posts), posts[..1]);
        for typed in ["*hum*", "?hum*"] {
            let error = words_error(typed);
            assert_eq!((error.at, error.message), (0, "Put a letter before * or ?"));
        }
        assert_eq!(words_error("a (b *c)").at, 5);
    }

    fn words_error(typed: &str) -> CqlError {
        words(typed, Join::All).err().unwrap()
    }

    #[test]
    fn words_without_anything_between() {
        let texts = ["red", "blue", "red blue", "red blue green"];
        assert_eq!(found("red blue", Join::All, &texts), texts[2..]);
        assert_eq!(found("red blue", Join::Any, &texts), texts);
        for join in [Join::All, Join::Any] {
            assert_eq!(
                found("red blue NOT green", join, &texts).last(),
                Some(&texts[2])
            );
        }
        // AND goes first.
        assert_eq!(
            found("blue OR red AND green", Join::All, &texts),
            texts[1..]
        );
        assert_eq!(found("RED Blues", Join::All, &["Réd blue"]), ["Réd blue"]);
    }

    #[test]
    fn while_someone_types() {
        let texts = ["red", "blue"];
        for typed in [
            "red AND", "red OR", "(red", "red)", "red (", "red ()", "red NOT", "\"red",
        ] {
            assert_eq!(found(typed, Join::All, &texts), ["red"], "{typed}");
        }
        assert_eq!(found("OR red", Join::All, &texts), ["red"]);
        for typed in ["", " ", "\"", "()", "AND", "NOT", "*", "&", "((", "))"] {
            assert!(words(typed, Join::All).unwrap().is_empty(), "{typed}");
        }
        assert!(words(&"(".repeat(100_000), Join::All).is_err());
        assert!(words(&"NOT ".repeat(100_000), Join::All).is_ok());
    }

    /// Which of these Confluence finds was measured, and follows no rule.
    #[test]
    fn forms_of_a_word() {
        for (a, b) in [
            ("site", "sites"),
            ("dish", "dishes"),
            ("company", "companies"),
            ("go", "goes"),
            ("bus", "buses"),
            ("stop", "stopped"),
            ("stop", "stopping"),
            ("big", "bigger"),
            ("happy", "happier"),
            ("quote", "quoting"),
            ("quick", "quickly"),
            ("easy", "easily"),
            ("nation", "national"),
            ("agree", "agreement"),
            ("win", "wines"),
            ("new", "news"),
        ] {
            assert_eq!(Form::of(a).same(b), Sure::Maybe, "{a}");
            assert_eq!(Form::of(b).same(a), Sure::Maybe, "{b}");
        }
        for (a, b) in [
            ("klant", "klanten"),
            ("child", "children"),
            ("cafe", "café"),
            ("user", "user's"),
            ("chick", "chicken"),
            ("dev", "devprod"),
            ("happy", "happiness"),
            ("notify", "notification"),
            ("depend", "dependence"),
            ("tour", "tourism"),
        ] {
            assert_eq!(Form::of(a).same(b), Sure::No, "{a}");
        }
        let plural = |typed: &str, text: &str| words(typed, Join::All).unwrap().matches(text);
        assert!(
            plural("box", "boxes") && plural("wines", "wine") && plural("companies", "company")
        );
        assert!(!plural("win", "wines") && !plural("car", "cares") && !plural("status", "statu"));
    }

    #[test]
    fn narrowing_never_loses_a_page() {
        let texts = [
            "quote",
            "quotes",
            "quoted",
            "quoting",
            "bus",
            "buses",
            "company",
            "companies",
            "go",
            "goes",
            "happy",
            "happier",
            "stopped",
            "planning",
            "Dev_Prod",
            "zxfoo.zxbar",
            "café",
            "it's",
            "box run",
        ];
        for typed in texts.iter().copied().chain([
            "qu*",
            "b?s",
            "\"box run\"",
            "box OR bus",
            "company*",
            "quote*",
            "stop*",
            "plan",
        ]) {
            let words = words(typed, Join::All).unwrap();
            let hit = |at: usize| Hit {
                what: Default::default(),
                id: at as u64,
            };
            let starts = |start: &str| {
                let has = |text: &&str| pieces(&fold(text)).iter().any(|it| it.starts_with(start));
                let found = texts.iter().enumerate().filter(|(_, text)| has(text));
                Some(found.map(|(at, _)| hit(at)).collect())
            };
            let narrowed = words.narrow(&starts).unwrap();
            for (at, text) in texts.iter().enumerate() {
                let seen = Seen {
                    parts: vec![cut(text)],
                    whole: true,
                };
                let found = words.find(&seen) != Sure::No;
                assert!(!found || narrowed.contains(&hit(at)), "{typed}: {text}");
            }
        }
    }
}
