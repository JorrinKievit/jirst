//! Finds work items by what someone types: a key, a link or words.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use icu_normalizer::{
    ComposingNormalizerBorrowed,
    properties::{CanonicalDecompositionBorrowed, Decomposed},
};
use rusqlite::{Transaction, params};

use crate::{
    adf::{self, synced},
    edits::with_edits,
    facts::{Fact, Facts, Index},
    for_you::save_talk,
    model::{RefKind, WorkItem},
    site::SiteUrl,
    store::{Store, StoreError, work_item_in_jira},
};

/// What someone typed or pasted.
#[derive(Clone, PartialEq, Eq)]
pub enum Typed {
    /// The key of a work item. It can also be a word such as "covid-19", so search for it too.
    /// A link can point at a part of it.
    Key(String, Option<Part>),
    /// The id of a board.
    Board(String),
    /// A link to somewhere else, to open in the browser.
    OtherSite(String),
    Words(String),
}

type NewPart = fn(String) -> Part;

/// A part of a work item with a link of its own, by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Comment(String),
    /// Of the work log.
    Entry(String),
}

impl Part {
    /// What Jira calls them in a link.
    const NAMES: [(&str, NewPart); 2] = [
        ("focusedCommentId", Part::Comment),
        ("focusedWorklogId", Part::Entry),
    ];

    /// The link to this part, from the one to its work item.
    pub fn link(&self, item: &str) -> String {
        let (name, id) = match self {
            Part::Comment(id) => (Part::NAMES[0].0, id),
            Part::Entry(id) => (Part::NAMES[1].0, id),
        };
        format!("{item}?{name}={id}")
    }
}

/// The field with the last of the words, in the order that [`find`] gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FoundIn {
    Key,
    Summary,
    Description,
    Comments,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u64,
    pub found_in: FoundIn,
}

/// Decides what a text means. `site` is the one we are signed in to.
pub fn read(text: &str, site: &SiteUrl) -> Typed {
    let text = text.trim();
    let words = || Typed::Words(text.into());
    if let Some(key) = as_key(text) {
        return Typed::Key(key, None);
    }
    if text.contains(char::is_whitespace) {
        return words();
    }
    let scheme = ["https://", "http://"].into_iter().find(|scheme| {
        let start = text.get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    let rest = &text[scheme.map_or(0, str::len)..];
    let (host, _) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if !host.eq_ignore_ascii_case(site.host()) {
        return match scheme {
            Some(_) => Typed::OtherSite(text.into()),
            // People also copy a link without the start.
            None if host.to_ascii_lowercase().ends_with(".atlassian.net") => {
                Typed::OtherSite(format!("https://{text}"))
            }
            None => words(),
        };
    }
    let link = rest[host.len()..].split('#').next().unwrap_or_default();
    let (path, query) = link.split_once('?').unwrap_or((link, ""));
    let value = |name: &str| {
        let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
        pairs.find(|(key, _)| *key == name).map(|(_, value)| value)
    };
    let path: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    // In Confluence, the last part is the title of a page.
    if path.first() == Some(&"wiki") {
        return words();
    }
    let selected = value("selectedIssue").and_then(as_key);
    if let Some(key) = selected.or_else(|| path.iter().rev().find_map(|part| as_key(part))) {
        let mut parts = Part::NAMES.into_iter();
        let part = parts.find_map(|(name, part)| {
            let id = value(name).filter(|id| is_number(id))?;
            Some(part(id.into()))
        });
        return Typed::Key(key, part);
    }
    let after_boards = path.iter().skip_while(|part| **part != "boards").nth(1);
    match after_boards.copied().or_else(|| value("rapidView")) {
        Some(id) if is_number(id) => Typed::Board(id.into()),
        _ => words(),
    }
}

/// The text as Jira writes the key of a work item, if it looks like one.
fn as_key(text: &str) -> Option<String> {
    let (space, number) = text.split_once('-')?;
    let is_space = space.starts_with(|c: char| c.is_ascii_alphabetic())
        && space
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    (is_space && is_number(number)).then(|| text.to_ascii_uppercase())
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// More words than this don't make a search better, only slower.
const MOST_WORDS: usize = 10;

/// A word that someone looks for, or a phrase: words between quotes, which have to be next to
/// each other and whole.
pub(crate) struct Term {
    /// With one space between the words of a phrase.
    pub(crate) text: String,
    pub(crate) is_phrase: bool,
}

/// What someone looks for: the text without its quotes, and what is in it. A quote that isn't
/// closed counts as nothing, because someone can still be typing.
pub(crate) fn terms(typed: &str) -> (String, Vec<Term>) {
    let typed = fold(typed.trim());
    let parts: Vec<&str> = typed.split(['"', '“', '”', '„']).collect();
    let last = parts.len() - 1;
    let mut all = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        let words = words_of(part);
        if at % 2 == 1 && at < last {
            let text = words.collect::<Vec<_>>().join(" ");
            all.extend((!text.is_empty()).then_some(Term {
                text,
                is_phrase: true,
            }));
        } else {
            all.extend(words.map(|word| Term {
                text: word.into(),
                is_phrase: false,
            }));
        }
    }
    all.truncate(MOST_WORDS);
    (parts.concat().trim().into(), all)
}

fn words_of(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|word| !word.is_empty())
}

/// The work items with all these words and phrases, best first: found by key, then in the summary, the
/// description and the comments. A part of a word is enough for a key, and for every word when
/// the summary has them all. Otherwise only the last word can be half typed. Reads the store, but
/// only when `max` isn't reached without.
// ponytail: in descriptions and comments, Japanese is found only at the start of a run without
// spaces. An index per character finds the rest.
pub fn find(words: &str, index: &Index, store: &Store, max: usize) -> Result<Vec<Hit>, StoreError> {
    find_among(words, index, store, max, FoundIn::Comments, |_| true)
}

/// The work items with all these words in their key, summary or description.
// ponytail: the word index has the saved summary and description, so a plan with an unsaved change
// to one is still found by the old words. Searching those texts apart fixes it.
pub(crate) fn in_texts(
    words: &str,
    index: &Index,
    store: &Store,
) -> Result<HashSet<u64>, StoreError> {
    let hits = find_among(
        words,
        index,
        store,
        usize::MAX,
        FoundIn::Description,
        |_| true,
    )?;
    Ok(hits.into_iter().map(|it| it.id).collect())
}

/// The work items with this whole word or phrase in their summary or description, or as their key.
/// With `is_start` the last word can go on.
pub(crate) fn with_word(
    word: &str,
    is_start: bool,
    index: &Index,
    store: &Store,
) -> Result<HashSet<u64>, StoreError> {
    let folded = fold(word);
    let words: Vec<&str> = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    // Nearly every text has a word that starts with any given letter.
    let is_start = is_start && words.last().is_some_and(|word| word.len() > 1);
    let start = if is_start { " *" } else { "" };
    // Quoted, so nothing in it is an operator, and the words have to follow each other.
    let query = format!("{{summary description}} : \"{}\"{start}", words.join(" "));
    let sql = "SELECT rowid FROM words WHERE words MATCH ?1";
    let mut rows = store.db.prepare_cached(sql)?;
    let rows = rows.query_map([query], |row| Ok(row.get::<_, i64>(0)? as u64))?;
    let mut found: HashSet<u64> = rows.collect::<rusqlite::Result<_>>()?;
    if let Some(key) = as_key(word) {
        let item = index.iter().find(|it| *it.key == *key);
        found.extend(item.map(|it| it.id));
    }
    Ok(found)
}

/// Whether work items of these two spaces, by id, can be parent and child. A team-managed space
/// has its own work types, so Jira keeps its epics inside it.
pub fn shares_parents(store: &Store) -> Result<impl Fn(&str, &str) -> bool, StoreError> {
    let spaces = store.references(RefKind::Space)?.into_iter();
    let team_managed = spaces.filter(|it| it.json["simplified"] == true);
    let team_managed: HashSet<String> = team_managed.map(|it| it.id).collect();
    Ok(move |a: &str, b: &str| a == b || !(team_managed.contains(a) || team_managed.contains(b)))
}

/// The work items that can be the parent of one with this level in this space, by key or words.
/// Without a text the last changed ones. Those of the space itself come first, and a sub-task
/// has to stay in it. `space` is an id, and `levels` are those of the work types by their id.
pub fn find_parents(
    text: &str,
    (space, level): (&str, i64),
    levels: &HashMap<String, i64>,
    (index, store): (&Index, &Store),
    max: usize,
) -> Result<Vec<u64>, StoreError> {
    let is_here = |facts: &Facts| facts.first("project").is_some_and(|it| *it.id == *space);
    let shares = shares_parents(store)?;
    let can = |facts: &Facts| {
        facts
            .first("project")
            .is_some_and(|it| shares(&it.id, space))
    };
    let fits = |facts: &Facts| {
        let work_type = facts.first("issuetype");
        let above = work_type.and_then(|it| levels.get(&*it.id)) == Some(&(level + 1));
        above
            && if level >= 0 {
                can(facts)
            } else {
                is_here(facts)
            }
    };
    // Without a limit, because the ones of this space can be further down.
    let mut found = find_where(text, index, store, usize::MAX, fits)?;
    found.sort_by_key(|id| !index.item(*id).is_some_and(is_here));
    found.truncate(max);
    Ok(found)
}

/// The work items that fit, by key or words. Without a text the last changed ones.
pub fn find_where(
    text: &str,
    index: &Index,
    store: &Store,
    max: usize,
    fits: impl Fn(&Facts) -> bool,
) -> Result<Vec<u64>, StoreError> {
    if text.trim().is_empty() {
        let mut all: Vec<&Facts> = index.iter().filter(|it| fits(it)).collect();
        all.sort_by_key(|it| Reverse((it.basics().updated, it.id)));
        all.truncate(max);
        return Ok(all.into_iter().map(|it| it.id).collect());
    }
    let hits = find_among(text, index, store, max, FoundIn::Comments, fits)?;
    Ok(hits.into_iter().map(|it| it.id).collect())
}

/// `last` is where it stops looking.
fn find_among(
    words: &str,
    index: &Index,
    store: &Store,
    max: usize,
    last: FoundIn,
    keep: impl Fn(&Facts) -> bool,
) -> Result<Vec<Hit>, StoreError> {
    let (typed, words) = terms(words);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    // How well it fits is a number per field, and lower is better.
    let mut found: Vec<(FoundIn, i64, &Facts)> = Vec::new();
    for facts in index.iter().filter(|facts| keep(facts)) {
        if let Some(fit) = fit_key(&typed, &facts.key) {
            found.push((FoundIn::Key, fit, facts));
        } else if let Some(Fact::Text(summary)) = facts.get("summary")
            && let Some(fit) = fit_summary(&typed, &words, &fold(summary))
        {
            found.push((FoundIn::Summary, fit, facts));
        }
    }
    // Nearly every text has a word that starts with any given letter. In Japanese and Chinese,
    // one can be a whole word. Those take three bytes, as in some scripts where it can't.
    let is_one_letter =
        words.len() == 1 && words[0].text.len() < 3 && words[0].text.chars().count() == 1;
    if found.len() < max && !is_one_letter {
        let mut known: HashSet<u64> = found.iter().map(|(.., facts)| facts.id).collect();
        let all = [
            (FoundIn::Description, "{summary description} : "),
            (FoundIn::Comments, ""),
        ];
        for (found_in, columns) in all {
            if found.len() >= max || found_in > last {
                break;
            }
            for (id, fit) in store.with_words(&words, columns, &known)? {
                // The index can be a moment behind.
                if known.insert(id)
                    && let Some(facts) = index.item(id)
                    && keep(facts)
                {
                    found.push((found_in, fit, facts));
                }
            }
        }
    }
    found.sort_by_cached_key(|(found_in, fit, facts)| {
        let updated = match facts.get("updated") {
            Some(Fact::Time(time)) => Some(*time),
            _ => None,
        };
        (*found_in, *fit, Reverse((updated, facts.id)))
    });
    found.truncate(max);
    let hit = |(found_in, _, facts): (_, _, &Facts)| Hit {
        id: facts.id,
        found_in,
    };
    Ok(found.into_iter().map(hit).collect())
}

/// Only with something of the number in it. Otherwise "ab" gives all of space AB.
fn fit_key(typed: &str, key: &str) -> Option<i64> {
    if is_number(typed) {
        let (_, number) = key.rsplit_once('-')?;
        return match number.find(typed)? {
            0 if number.len() == typed.len() => Some(0),
            0 => Some(1),
            _ => Some(2),
        };
    }
    let start = key.get(..typed.len()).filter(|_| typed.contains('-'))?;
    let fits = start.eq_ignore_ascii_case(typed);
    fits.then_some(if key.len() == typed.len() { 0 } else { 1 })
}

pub(crate) fn fit_summary(typed: &str, words: &[Term], summary: &str) -> Option<i64> {
    let starts_word = |text: &str| {
        summary.match_indices(text).any(|(at, _)| {
            let before = summary[..at].chars().next_back();
            before.is_none_or(|c| !c.is_alphanumeric())
        })
    };
    // This runs for every work item, and few have even the words of a phrase.
    let is_there = |word: &Term| word.text.split(' ').all(|it| summary.contains(it));
    if !words.iter().all(is_there) {
        return None;
    }
    let has_phrase = words.iter().any(|it| it.is_phrase);
    let spaced = has_phrase.then(|| {
        let words: Vec<&str> = words_of(summary).collect();
        format!(" {} ", words.join(" "))
    });
    let has = |word: &Term| match &spaced {
        Some(spaced) if word.is_phrase => spaced.contains(&format!(" {} ", word.text)),
        _ => true,
    };
    if !words.iter().all(has) {
        None
    } else if summary.starts_with(typed) {
        Some(0)
    } else if starts_word(typed) {
        Some(1)
    } else if words.len() == 1 && !has_phrase && words[0].text == typed {
        Some(3)
    } else if words
        .iter()
        .all(|word| word.is_phrase || starts_word(&word.text))
    {
        Some(2)
    } else {
        Some(3)
    }
}

/// How well a name fits what someone typed, such as the name of a board. Lower is better: it
/// starts with it, a word does, every word does, or it is somewhere in the name.
pub fn fit(typed: &str, name: &str) -> Option<i64> {
    let (typed, words) = terms(typed);
    (!words.is_empty()).then(|| fit_summary(&typed, &words, &fold(name)))?
}

/// The piece of a text around the first word or phrase that someone typed: what is before it, the
/// word itself and what comes after it. `None` when the text doesn't have it.
pub fn around(typed: &str, text: &str) -> Option<[String; 3]> {
    const BEFORE: usize = 5;
    const AFTER: usize = 20;
    /// Something long before the word would push it out of view.
    const MOST_BEFORE: usize = 40;
    let (_, typed) = terms(typed);
    let words: Vec<&str> = text.split_whitespace().collect();
    // Where each part is, because "log-in" is one word here and two in a phrase.
    let mut parts: Vec<(usize, String)> = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let word = fold(word);
        parts.extend(words_of(&word).map(|part| (at, part.to_string())));
    }
    // The word that it starts in, and the one that it ends in.
    let find = |term: &Term| {
        if !term.is_phrase {
            let (at, _) = parts.iter().find(|(_, it)| it.starts_with(&term.text))?;
            return Some((*at, *at));
        }
        let phrase: Vec<&str> = term.text.split(' ').collect();
        let mut places = parts.windows(phrase.len());
        let place = places.find(|it| it.iter().map(|(_, it)| it).eq(phrase.iter()))?;
        Some((place[0].0, place[place.len() - 1].0))
    };
    let (at, last) = typed.iter().filter_map(find).min()?;
    let mut room = MOST_BEFORE;
    let near = words[..at].iter().rev().take(BEFORE).take_while(|word| {
        let length = word.chars().count() + 1;
        let fits = length <= room;
        room = room.saturating_sub(length);
        fits
    });
    let start = at - near.count();
    let mut before = words[start..at].join(" ");
    if start > 0 {
        before.insert(0, '…');
    }
    let end = words.len().min(last + 1 + AFTER);
    let found = words[at..=last].join(" ");
    Some([before, found, words[last + 1..end].join(" ")])
}

/// Makes texts equal that differ only in capitals, accents or how a letter is stored. Changing
/// it needs a new layout of the store, which fills `words` again.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let text = ComposingNormalizerBorrowed::new_nfkc().normalize(text);
    let letters = CanonicalDecompositionBorrowed::new();
    let without_accents = |letter: char| {
        let mut base = letter;
        while let Decomposed::Expansion(first, _) = letters.decompose(base) {
            base = first;
        }
        match base {
            'a'..='z' | 'α'..='ω' => base,
            // Unicode doesn't count these as a letter with an accent.
            'ł' => 'l',
            'ø' => 'o',
            'đ' => 'd',
            'ı' => 'i',
            // In other scripts it's another letter.
            _ => letter,
        }
    };
    let mut folded = String::with_capacity(text.len());
    for letter in text.chars() {
        // Most letters are, also in a text with accents, and the rest is ten times slower.
        if letter.is_ascii() {
            folded.push(letter.to_ascii_lowercase());
            continue;
        }
        let small = letter.to_lowercase();
        for letter in small.filter(|c| !('\u{300}'..='\u{36f}').contains(c)) {
            match without_accents(letter) {
                'ß' => folded.push_str("ss"),
                // Only written like this at the end of a word.
                'ς' => folded.push('σ'),
                letter => folded.push(letter),
            }
        }
    }
    folded
}

impl Store {
    /// The work items that have all these words and phrases in these columns, and how well each fits. Without
    /// the `known` ones, because working out how well a text fits takes most of the time.
    fn with_words(
        &self,
        words: &[Term],
        columns: &str,
        known: &HashSet<u64>,
    ) -> Result<Vec<(u64, i64)>, StoreError> {
        // Quoted, so nothing in it is an operator and a phrase stays together. They hold only
        // letters, digits and spaces.
        let quoted = words.iter().map(|it| format!("\"{}\"", it.text));
        let quoted: Vec<String> = quoted.collect();
        let is_half_typed = words.last().is_some_and(|it| !it.is_phrase);
        let start = if is_half_typed { " *" } else { "" };
        let query = format!("{columns}({}{start})", quoted.join(" "));
        let sql = "SELECT rowid, rank FROM words WHERE words MATCH ?1
                       AND rowid NOT IN (SELECT value FROM json_each(?2))";
        let known: Vec<String> = known.iter().map(|id| (*id as i64).to_string()).collect();
        let known = format!("[{}]", known.join(","));
        let mut rows = self.db.prepare_cached(sql)?;
        let rows = rows.query_map([query, known], |row| {
            // Whole numbers, so of two that fit about as well the last changed one comes first.
            let rank = row.get::<_, f64>(1)?.round() as i64;
            Ok((row.get::<_, i64>(0)? as u64, rank))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The work items that an older Jirst stored without what search or the page For you needs.
    pub(crate) fn without_words(&self) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT id FROM facts WHERE id NOT IN (SELECT rowid FROM words)
                       OR id IN (SELECT item FROM talk_left) ORDER BY id";
        let mut query = self.db.prepare(sql)?;
        let ids = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Has search find these work items. Skips the ones that are gone or can't be read.
    pub(crate) fn add_words(&mut self, ids: &[u64]) -> Result<(), StoreError> {
        let change = self.change()?;
        for id in ids {
            let item = work_item_in_jira(&change, *id)
                .and_then(|item| item.map(|item| with_edits(&change, item)).transpose());
            match item {
                Ok(Some(item)) => save_words(&change, &item)?,
                Ok(None) | Err(StoreError::Damaged) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(change.commit()?)
    }
}

/// Stores the words of a work item with its pending edits, and which of them wait for an answer.
/// They go together with its facts.
pub(crate) fn save_words(change: &Transaction, item: &WorkItem) -> Result<(), StoreError> {
    let fields = &item.fields;
    let comments = fields["comment"]["comments"].as_array();
    let comments = comments.into_iter().flatten();
    let comments: Vec<String> = comments
        .map(|comment| adf::plain(&comment["body"]))
        .collect();
    let sql = "INSERT OR REPLACE INTO words (rowid, summary, description, comments)
               VALUES (?1, ?2, ?3, ?4)";
    change.prepare_cached(sql)?.execute(params![
        item.id as i64,
        fold(fields["summary"].as_str().unwrap_or_default()),
        fold(&adf::plain(&fields["description"])),
        fold(&comments.join(" ")),
    ])?;
    save_talk(change, item)?;
    synced::save(change, item)
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;
    use crate::{edits::Change, store::DbKey};

    #[test]
    fn names_fit_best_first() {
        let fits = ["Café board", "The café board", "Board of the café", "Decaf"];
        let typed = ["cafe b", "cafe b", "cafe b", "caf"];
        let fits: Vec<_> = typed.iter().zip(fits).map(|it| fit(it.0, it.1)).collect();
        assert_eq!(fits, [Some(0), Some(1), Some(2), Some(3)]);
        for typed in ["", " ", "*", "x"] {
            assert_eq!(fit(typed, "Decaf"), None, "{typed}");
        }
    }

    #[test]
    fn piece_around_a_word() {
        let text = "one two three four five six The (Invoice) is  late";
        let piece = around("late invo", text).unwrap();
        assert_eq!(piece, ["…three four five six The", "(Invoice)", "is late"]);
        assert_eq!(around("one", text).unwrap()[..2], ["", "one"]);
        let long = format!("See {} the invoice", "x".repeat(60));
        assert_eq!(around("inv", &long).unwrap()[0], "…the");
        for typed in ["", "voice", "\"", "\"late invoice\"", "\"invo\""] {
            assert!(around(typed, text).is_none(), "{typed}");
        }
        let piece = around("\"the invoice is\"", text).unwrap();
        assert_eq!(piece[1..], ["The (Invoice) is", "late"]);
        assert_eq!(
            around("\"in progress\"", "Now in-progress").unwrap()[1],
            "in-progress"
        );
    }

    /// Later ids changed later.
    fn item(id: u64, summary: &str, description: &str, comments: &[&str]) -> WorkItem {
        let updated = DateTime::from_timestamp(1_800_000_000 + id as i64, 0).unwrap();
        let comments: Vec<Value> = comments
            .iter()
            .map(|text| json!({"id": "7", "body": adf::from_markdown(text)}))
            .collect();
        WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated,
            fields: json!({
                "summary": summary, "description": adf::from_markdown(description),
                "comment": {"comments": comments}, "updated": updated.to_rfc3339(),
            }),
        }
    }

    fn store_with(items: &[WorkItem]) -> (TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        store.save_work_items(items).unwrap();
        (dir, store)
    }

    fn hits(store: &Store, words: &str) -> Vec<(u64, FoundIn)> {
        let index = Index::load(store).unwrap();
        let hits = find(words, &index, store, 100).unwrap();
        hits.iter().map(|hit| (hit.id, hit.found_in)).collect()
    }

    #[test]
    fn reads_what_people_paste() {
        let site = SiteUrl::parse("example").unwrap();
        let ours = "https://example.atlassian.net";
        let key = |text: &str| Typed::Key(text.into(), None);
        let board = |id: &str| Typed::Board(id.into());
        let other = |link: &str| Typed::OtherSite(link.into());
        let words = |text: &str| Typed::Words(text.into());
        for (text, expected) in [
            (" ab-12 ", key("AB-12")),
            ("A1_B-3", key("A1_B-3")),
            (&format!("{ours}/browse/AB-12"), key("AB-12")),
            (&format!("{ours}/browse/ab-12/"), key("AB-12")),
            (
                &format!("{ours}/browse/AB-12?focusedCommentId=1#comment-1"),
                Typed::Key("AB-12".into(), Some(Part::Comment("1".into()))),
            ),
            (
                &Part::Entry("7".into()).link(&format!("{ours}/browse/AB-12")),
                Typed::Key("AB-12".into(), Some(Part::Entry("7".into()))),
            ),
            ("HTTP://EXAMPLE.atlassian.net/browse/AB-12", key("AB-12")),
            ("example.atlassian.net/browse/AB-12", key("AB-12")),
            (
                &format!("{ours}/jira/software/c/projects/AB/boards/7?label=x&selectedIssue=AB-12"),
                key("AB-12"),
            ),
            (
                &format!("{ours}/jira/software/projects/AB/issues/AB-12?jql=x"),
                key("AB-12"),
            ),
            (
                &format!("{ours}/jira/software/c/projects/AB/boards/7"),
                board("7"),
            ),
            (
                &format!("{ours}/jira/software/projects/AB/boards/7/backlog?epics=visible"),
                board("7"),
            ),
            (
                &format!("{ours}/secure/RapidBoard.jspa?projectKey=AB&rapidView=7"),
                board("7"),
            ),
            (
                "https://other.atlassian.net/browse/AB-12",
                other("https://other.atlassian.net/browse/AB-12"),
            ),
            (
                "other.atlassian.net/browse/AB-12",
                other("https://other.atlassian.net/browse/AB-12"),
            ),
            (
                "https://example.atlassian.net@evil.com/browse/AB-12",
                other("https://example.atlassian.net@evil.com/browse/AB-12"),
            ),
            (
                "http://example/browse/AB-12",
                other("http://example/browse/AB-12"),
            ),
            // The title of a page in Confluence.
            (
                &format!("{ours}/wiki/spaces/AB/pages/1/COVID-19"),
                words(&format!("{ours}/wiki/spaces/AB/pages/1/COVID-19")),
            ),
            (
                &format!("{ours}/browse/AB"),
                words(&format!("{ours}/browse/AB")),
            ),
            (
                &format!("{ours}/boards/x"),
                words(&format!("{ours}/boards/x")),
            ),
            ("", words("")),
            (" customer invoice ", words("customer invoice")),
            ("AB-12 is broken", words("AB-12 is broken")),
            ("AB-", words("AB-")),
            ("12", words("12")),
            ("1-2", words("1-2")),
            ("e-mail", words("e-mail")),
            ("javascript:alert(1)", words("javascript:alert(1)")),
        ] {
            assert!(read(text, &site) == expected, "{text}");
        }
    }

    #[test]
    fn operators_in_texts() {
        let (_dir, store) = store_with(&[
            item(
                1,
                "Fix the roof",
                "The tiles are broken",
                &["Ask about gutters"],
            ),
            item(2, "Paint the roof", "", &[]),
            item(3, "Gutters", "With new tiles", &[]),
            item(4, "Door", "", &[]),
            item(5, "Login", "Ask team B about alpha", &[]),
            item(6, "Door 2", "alpha beta", &[]),
            item(7, "Door 3", "beta then alpha", &[]),
        ]);
        let index = Index::load(&store).unwrap();
        for (words, expected) in [
            ("roof tiles", vec![1]),
            ("roof -tiles", vec![2]),
            ("roof NOT tiles", vec![2]),
            ("roof OR tiles", vec![1, 2, 3]),
            ("+tiles gut", vec![3]),
            ("-roof", vec![3, 4, 5, 6, 7]),
            ("AB-2 OR AB-4", vec![2, 4]),
            ("roof OR *", vec![1, 2, 3, 4, 5, 6, 7]),
            // A letter or number is a word like any other, and not a part of a key.
            ("team b -door", vec![5]),
            ("alpha -b", vec![6, 7]),
            ("alpha -5", vec![5, 6, 7]),
            ("door -\"alpha beta\"", vec![4, 7]),
            ("alpha -AB-5", vec![6, 7]),
            ("alpha -be", vec![5, 6, 7]),
            ("alpha -\"beta\"", vec![5]),
        ] {
            let found = crate::query::in_texts(words, &index, Some(&store)).unwrap();
            assert_eq!(found, HashSet::from_iter(expected), "{words}");
        }
        let without = crate::query::in_texts("-roof", &index, None);
        assert!(without.is_some_and(|it| it.is_empty()));
        assert!(crate::query::in_texts(" ", &index, Some(&store)).is_none());
    }

    #[test]
    fn finds_by() {
        use FoundIn::*;
        let (_dir, store) = store_with(&[
            item(12, "Customer can't pay an invoice", "", &[]),
            item(3, "The café is CLOSED", "", &[]),
            item(4, "顧客サポートと導入支援", "", &[]),
            item(5, "Else", "Printing **labels** in Curaçao", &[]),
            item(6, "Different", "", &["First", "Ask Zoë about shipping"]),
            item(7, "Shipping", "Ask Kim", &[]),
            item(8, "Łódź, Straße, ışık, Καφές, οδός", "猫と犬", &[]),
        ]);
        for (words, expected) in [
            ("ab-12", vec![(12, Key)]),
            ("AB-1", vec![(12, Key)]),
            ("12", vec![(12, Key)]),
            ("2", vec![(12, Key)]),
            ("cust", vec![(12, Summary)]),
            ("invoice customer", vec![(12, Summary)]),
            ("voic", vec![(12, Summary)]),
            ("cafe", vec![(3, Summary)]),
            ("CAFÉ closed", vec![(3, Summary)]),
            // The same letter, written as an e with an accent after it.
            ("cafe\u{301}", vec![(3, Summary)]),
            ("導入", vec![(4, Summary)]),
            ("label", vec![(5, Description)]),
            ("curacao", vec![(5, Description)]),
            ("curaçao printing", vec![(5, Description)]),
            ("zoe", vec![(6, Comments)]),
            // One word in the summary, and one in another field.
            ("shipping ask", vec![(7, Description), (6, Comments)]),
            ("shipping", vec![(7, Summary), (6, Comments)]),
            ("lodz", vec![(8, Summary)]),
            ("STRASSE", vec![(8, Summary)]),
            ("ISIK", vec![(8, Summary)]),
            ("καφες", vec![(8, Summary)]),
            ("ΟΔΟΣ", vec![(8, Summary)]),
            ("猫", vec![(8, Description)]),
            // Every key starts with this, and one comment has "about".
            ("ab", vec![(6, Comments)]),
            ("customer nothing", vec![]),
            // A phrase is whole words in their order.
            ("\"pay an invoice\"", vec![(12, Summary)]),
            ("“PAY an” cust", vec![(12, Summary)]),
            ("\"an pay\"", vec![]),
            ("\"invoi\"", vec![]),
            ("\"cafe is\"", vec![(3, Summary)]),
            ("\"printing labels\"", vec![(5, Description)]),
            ("\"labels printing\"", vec![]),
            ("\"ask zoe\" ship", vec![(6, Comments)]),
            ("ship \"ask zoe\"", vec![]),
            // Someone still types it, or means inches.
            ("\"invoice cust", vec![(12, Summary)]),
            ("\"\"", vec![]),
        ] {
            assert_eq!(hits(&store, words), expected, "{words}");
        }
    }

    #[test]
    fn best_first() {
        let (_dir, store) = store_with(&[
            item(12, "Else", "", &[]),
            item(120, "Else", "", &[]),
            item(512, "Else", "", &[]),
            item(1, "12 orders", "", &[]),
            item(2, "Else", "12 orders", &[]),
            item(3, "Else", "", &["12 orders"]),
            item(4, "Else", "", &["12 orders"]),
        ]);
        let ids = |words: &str| -> Vec<u64> {
            let hits = hits(&store, words);
            hits.iter().map(|(id, _)| *id).collect()
        };
        assert_eq!(ids("12"), [12, 120, 512, 1, 2, 4, 3]);
        assert_eq!(ids("ab-12"), [12, 120]);

        let (_dir, store) = store_with(&[
            item(1, "Order form", "", &[]),
            item(2, "New order form", "", &[]),
            item(3, "Form for an order", "", &[]),
            item(4, "Reorder forms", "", &[]),
            item(5, "Order form", "", &[]),
        ]);
        let index = Index::load(&store).unwrap();
        let ids = |max: usize| -> Vec<u64> {
            let hits = find("order form", &index, &store, max).unwrap();
            hits.iter().map(|hit| hit.id).collect()
        };
        assert_eq!(ids(100), [5, 1, 2, 3, 4]);
        assert_eq!(ids(2), [5, 1]);
        assert_eq!(ids(0), Vec::<u64>::new());
    }

    #[test]
    fn strange_input() {
        let (_dir, store) = store_with(&[item(1, "C++ AND \"near\"", "NOT here", &["x"])]);
        let long = "a".repeat(10_000);
        let many = "a b ".repeat(10_000);
        for words in [
            "",
            "   ",
            "\"",
            "\"\"",
            "*",
            "a*",
            "-",
            "-x",
            "^a",
            "AND",
            "OR",
            "NOT",
            "NEAR(",
            "()",
            "summary:",
            "{summary} : x",
            "'",
            "\0",
            "a\0b",
            "%",
            "_",
            "\u{301}",
            "\u{93e}",
            "\u{93e}\u{93f}",
            "🚀🚀",
            &long,
            &many,
        ] {
            hits(&store, words);
        }
        for (words, found_in) in [
            ("\"and\" near(", FoundIn::Summary),
            ("c++", FoundIn::Summary),
            ("not", FoundIn::Description),
        ] {
            assert_eq!(hits(&store, words), [(1, found_in)], "{words}");
        }
        for nothing in ["", "  ", "*", "\"", "\0"] {
            assert_eq!(hits(&store, nothing), [], "{nothing}");
        }
        // One letter is in every description.
        assert_eq!(hits(&store, "h"), []);
    }

    #[test]
    fn follows_changes() {
        let (_dir, mut store) = store_with(&[
            item(1, "One", "Old text", &[]),
            item(2, "Two", "Gone tomorrow", &[]),
        ]);
        assert_eq!(hits(&store, "old").len(), 1);
        let mut newer = item(1, "One", "New text", &[]);
        newer.updated += chrono::TimeDelta::days(1);
        store.save_work_items(&[newer]).unwrap();
        assert_eq!(hits(&store, "old"), []);
        assert_eq!(hits(&store, "new"), [(1, FoundIn::Description)]);

        let comment = Change::AddComment {
            body: adf::from_markdown("Waiting for the supplier"),
            to_customer: false,
            reply_to: None,
        };
        store.add_edit(1, comment, Utc::now()).unwrap();
        assert_eq!(hits(&store, "supplier"), [(1, FoundIn::Comments)]);
        let edit = store.edits().unwrap()[0].id;
        assert!(store.discard_edit(edit).unwrap());
        assert_eq!(hits(&store, "supplier"), []);

        // Both ways in which a work item can go: removed, and its key was taken over.
        let index = Index::load(&store).unwrap();
        store.remove_work_items(&[2]).unwrap();
        assert_eq!(find("tomorrow", &index, &store, 9).unwrap(), []);
        let mut other = item(3, "Three", "", &[]);
        other.key = "AB-1".into();
        store.save_work_items(&[other]).unwrap();
        assert_eq!(find("new", &index, &store, 9).unwrap(), []);
    }

    /// Run with `--release -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures time, so it needs a release build"]
    fn ten_thousand_in_time() {
        let texts = [
            "customer", "invoice", "printer", "café", "delivery", "order", "in", "is", "to", "the",
            "colour", "shipping", "improve", "Curaçao", "index", "payment",
        ];
        let text = |id: u64, count: u64| -> String {
            let words = (0..count).map(|at| {
                let mix = (id * 7919 + at * at * 31) as usize;
                // Every text has some words of its own, as real ones do.
                match mix % 5 {
                    0 => format!("w{}", mix % 30_011),
                    _ => texts[mix % texts.len()].to_string(),
                }
            });
            words.collect::<Vec<_>>().join(" ")
        };
        let items: Vec<WorkItem> = (1..=10_000)
            .map(|id| item(id, &text(id, 8), &text(id + 1, 150), &[&text(id + 2, 60)]))
            .collect();
        let start = std::time::Instant::now();
        let (_dir, store) = store_with(&items);
        println!("saved in {:?}", start.elapsed());
        let index = Index::load(&store).unwrap();
        // The fastest of a few, because other programs only make it slower.
        let time = |typed: &str, max: usize| {
            let times = (0..7).map(|_| {
                let start = std::time::Instant::now();
                find(typed, &index, &store, max).unwrap();
                start.elapsed()
            });
            times.min().unwrap()
        };
        let mut slowest = std::time::Duration::ZERO;
        for words in ["customer invoice", "w12 in", "curacao zzz"] {
            for (end, _) in words.char_indices() {
                let typed = &words[..=end];
                // Without a maximum, so no kind of match is skipped.
                let (summaries, all) = (time(typed, 0), time(typed, usize::MAX));
                println!("{typed:20} {all:?}, of which summaries {summaries:?}");
                slowest = slowest.max(all);
            }
        }
        assert!(slowest.as_millis() < 50, "{slowest:?}");
    }

    #[test]
    fn parents_are_one_level_up() {
        let dir = TempDir::new().unwrap();
        let mut store = Store::open(&dir.path().join("copy"), &DbKey::random().unwrap()).unwrap();
        let at = |id: u64, space: &str, work_type: &str, summary: &str| {
            let mut item = item(id, summary, "", &[]);
            item.fields["project"] = json!({"id": space, "key": space, "name": space});
            item.fields["issuetype"] = json!({"id": work_type, "name": work_type});
            item
        };
        let items = [
            at(1, "10", "epic", "Tickets on your phone"),
            at(2, "10", "story", "Buy a ticket"),
            at(3, "10", "sub", "Ticket button"),
            at(4, "20", "epic", "Ticket office"),
            at(5, "20", "story", "Sell a ticket"),
            at(6, "10", "epic", "Harbour"),
        ];
        store.save_work_items(&items).unwrap();
        let index = Index::load(&store).unwrap();
        let levels = [("epic", 1), ("story", 0), ("sub", -1)];
        let levels = levels.map(|(id, level)| (id.to_string(), level)).into();
        let find = |text: &str, child: (&str, i64), max| {
            find_parents(text, child, &levels, (&index, &store), max).unwrap()
        };
        assert_eq!(find("", ("10", 0), 9), [6, 1, 4]);
        assert_eq!(find("ticket", ("10", 0), 9), [1, 4]);
        assert_eq!(find("ab-1", ("20", 0), 9), [1]);
        // The one of the space itself also when there is room for only one.
        assert_eq!(find("ticket", ("20", 0), 1), [4]);
        // A sub-task stays in its space.
        assert_eq!(find("", ("10", -1), 9), [2]);
        assert_eq!(find("", ("10", 1), 9), [0; 0]);

        // An epic of a team-managed space is only for that space.
        let space = json!({"id": "20", "name": "B", "simplified": true});
        let space = crate::model::Reference {
            kind: crate::model::RefKind::Space,
            id: "20".into(),
            name: "B".into(),
            json: space,
        };
        store.save_references(&[space]).unwrap();
        let find = |child| find_parents("", child, &levels, (&index, &store), 9).unwrap();
        assert_eq!(find(("10", 0)), [6, 1]);
        assert_eq!(find(("20", 0)), [4]);

        // Any other rule, with and without words.
        let odd =
            |text: &str, max| find_where(text, &index, &store, max, |it| it.id % 2 == 1).unwrap();
        assert_eq!(odd("", 2), [5, 3]);
        assert_eq!(odd("office", 9), [0; 0]);
        assert_eq!(odd("ab-5", 9), [5]);
    }
}
