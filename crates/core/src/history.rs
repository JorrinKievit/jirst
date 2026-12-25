//! What changed on a work item, when and by whom.

use std::{collections::HashMap, fmt};

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    edits::Person,
    facts,
    model::{RefKind, Reference},
    store::{Store, StoreError},
};

/// One field that someone changed.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: DateTime<Utc>,
    /// Without an id and a name when Jira doesn't say who it was.
    pub by: Person,
    /// The id of the field. Things that aren't a field have Jira's name for them, such as `Link`,
    /// `RemoteWorkItemLink`, `WorklogId`, `Key` or `IssueParentAssociation`.
    pub field: String,
    /// Jira's history has it in English, and as it was back then.
    /// [`Store::history`] gives the name of today.
    pub name: String,
    /// Texts as Jira gives them. A date is `2026-12-31`, and time is in seconds.
    pub from: Option<String>,
    pub to: Option<String>,
    /// The ids of those, for something that has one. A status can have another name now, and
    /// Jira's history has its default ones in English.
    #[serde(default)]
    pub from_id: Option<String>,
    #[serde(default)]
    pub to_id: Option<String>,
}

/// Without names and texts, so Jira content can't end up in a log.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Event({} {})", self.field, self.at)
    }
}

/// Reads the pages of a changelog, in their order: the oldest first.
pub(crate) fn read(changes: &[Value]) -> Vec<Event> {
    let mut events = Vec::new();
    for change in changes {
        let Some(at) = change["created"].as_str().and_then(facts::time) else {
            continue;
        };
        let by = Person::of(&change["author"]).unwrap_or(Person {
            id: String::new(),
            name: String::new(),
            email: None,
        });
        for item in change["items"].as_array().into_iter().flatten() {
            let Some(name) = item["field"].as_str() else {
                continue;
            };
            events.push(Event {
                at,
                by: by.clone(),
                field: item["fieldId"].as_str().unwrap_or(name).into(),
                name: name.into(),
                from: text(&item["from"], &item["fromString"]),
                to: text(&item["to"], &item["toString"]),
                from_id: item["from"].as_str().map(Into::into),
                to_id: item["to"].as_str().map(Into::into),
            });
        }
    }
    events
}

fn text(value: &Value, words: &Value) -> Option<String> {
    let value = value.as_str().unwrap_or_default();
    // Jira writes these in the language of the account.
    let is_date = facts::date(value).is_some() || facts::time(value).is_some();
    let text = match is_date {
        true => value,
        false => words.as_str().unwrap_or(value),
    };
    (!text.is_empty()).then(|| text.into())
}

/// Gives the fields the names of today. `fields` are the site's.
pub fn rename(events: &mut [Event], fields: &[Reference]) {
    let names: HashMap<&str, &str> = fields.iter().map(|it| (&*it.id, &*it.name)).collect();
    for event in events {
        if let Some(name) = names.get(&*event.field) {
            event.name = (*name).into();
        }
    }
}

/// A piece of a text that someone changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Same(String),
    Removed(String),
    Added(String),
}

/// What was removed from a text and added to it, by word. Of what stayed the same, only the words
/// next to a change are there.
pub fn difference(from: &str, to: &str) -> Vec<Piece> {
    /// Comparing more words than this takes too long, and too much memory.
    const MOST: usize = 1_000_000;
    let words = |text: &str| -> Vec<String> {
        let words = text.split_inclusive(char::is_whitespace);
        words.map(String::from).collect()
    };
    // The last word has no space after it, and is still the same when more comes after it. When
    // spaces are all that changed, they count.
    let is_only_space = from.split_whitespace().eq(to.split_whitespace());
    let is_same = |a: &str, b: &str| match is_only_space {
        true => a == b,
        false => a.trim_end() == b.trim_end(),
    };
    // With its space, for what comes after it.
    fn either<'a>(a: &'a str, b: &'a str) -> &'a str {
        if a.len() > b.len() { a } else { b }
    }
    let (from, to) = (words(from), words(to));
    let both = from.iter().zip(&to);
    let start = both.take_while(|(a, b)| is_same(a, b)).count();
    let ends = from[start..].iter().rev().zip(to[start..].iter().rev());
    let end = ends.take_while(|(a, b)| is_same(a, b)).count();
    let (old, new) = (&from[start..from.len() - end], &to[start..to.len() - end]);
    let mut pieces = Pieces(Vec::new());
    for (a, b) in from[..start].iter().zip(&to) {
        pieces.add(Piece::Same, either(a, b));
    }
    // ponytail: two large texts without much in common are one change. Compare by line first if
    // anyone minds.
    let (mut a, mut b) = (0, 0);
    if old.len() * new.len() <= MOST {
        // How many words the rest of both has in common, from each place on.
        let wide = new.len() + 1;
        let mut common = vec![0_u32; (old.len() + 1) * wide];
        for a in (0..old.len()).rev() {
            for b in (0..new.len()).rev() {
                common[a * wide + b] = match is_same(&old[a], &new[b]) {
                    true => common[(a + 1) * wide + b + 1] + 1,
                    false => common[(a + 1) * wide + b].max(common[a * wide + b + 1]),
                };
            }
        }
        while a < old.len() && b < new.len() {
            if is_same(&old[a], &new[b]) {
                pieces.add(Piece::Same, either(&old[a], &new[b]));
                (a, b) = (a + 1, b + 1);
            } else if common[(a + 1) * wide + b] >= common[a * wide + b + 1] {
                pieces.add(Piece::Removed, &old[a]);
                a += 1;
            } else {
                pieces.add(Piece::Added, &new[b]);
                b += 1;
            }
        }
    }
    old[a..]
        .iter()
        .for_each(|it| pieces.add(Piece::Removed, it));
    new[b..].iter().for_each(|it| pieces.add(Piece::Added, it));
    let rest = from[from.len() - end..].iter().zip(&to[to.len() - end..]);
    rest.for_each(|(a, b)| pieces.add(Piece::Same, either(a, b)));
    pieces.shorten()
}

struct Pieces(Vec<Piece>);

impl Pieces {
    /// Adds a word, to the last piece when that is of the same kind.
    fn add(&mut self, kind: fn(String) -> Piece, word: &str) {
        let new = kind(word.into());
        match (self.0.last_mut(), new) {
            (Some(Piece::Same(text)), Piece::Same(word))
            | (Some(Piece::Removed(text)), Piece::Removed(word))
            | (Some(Piece::Added(text)), Piece::Added(word)) => *text += &word,
            (_, new) => self.0.push(new),
        }
    }

    fn shorten(mut self) -> Vec<Piece> {
        /// How many words stay on each side of a change.
        const NEAR: usize = 6;
        let last = self.0.len().saturating_sub(1);
        for (at, piece) in self.0.iter_mut().enumerate() {
            let Piece::Same(text) = piece else { continue };
            let words: Vec<&str> = text.split_inclusive(char::is_whitespace).collect();
            let before = if at == 0 { 0 } else { NEAR };
            let after = if at == last { 0 } else { NEAR };
            if words.len() > before + after + 1 {
                let head = words[..before].concat();
                let tail = words[words.len() - after..].concat();
                *text = format!("{head}… {tail}");
            }
        }
        self.0
    }
}

impl Store {
    /// When Jira gave the history of a work item.
    pub fn history_at(&self, item: u64) -> Result<Option<DateTime<Utc>>, StoreError> {
        let sql = "SELECT at FROM history WHERE item = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let at: Option<i64> = query
            .query_row([item as i64], |row| row.get(0))
            .optional()?;
        Ok(at.and_then(DateTime::from_timestamp_millis))
    }

    /// What changed on a work item, the oldest first, as Jira last gave it. `None` when nobody
    /// asked for it yet.
    pub fn history(&self, item: u64) -> Result<Option<Vec<Event>>, StoreError> {
        let sql = "SELECT events FROM history WHERE item = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let json: Option<String> = query
            .query_row([item as i64], |row| row.get(0))
            .optional()?;
        let Some(json) = json else { return Ok(None) };
        let mut events: Vec<Event> =
            serde_json::from_str(&json).map_err(|_| StoreError::Damaged)?;
        rename(&mut events, &self.references(RefKind::Field)?);
        Ok(Some(events))
    }

    pub(crate) fn save_history(
        &mut self,
        item: u64,
        events: &[Event],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let events = serde_json::to_string(events).map_err(|_| StoreError::Damaged)?;
        // Only of what is here, because it goes together with the work item.
        let sql = "INSERT OR REPLACE INTO history (item, events, at)
                   SELECT id, ?2, ?3 FROM work_item WHERE id = ?1";
        let values = params![item as i64, events, now.timestamp_millis()];
        self.db.prepare_cached(sql)?.execute(values)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(from: &str, to: &str) -> String {
        let pieces = difference(from, to).into_iter().map(|it| match it {
            Piece::Same(text) => text,
            Piece::Removed(text) => format!("[-{text}-]"),
            Piece::Added(text) => format!("[+{text}+]"),
        });
        pieces.collect()
    }

    #[test]
    fn differences() {
        for (from, to, expected) in [
            ("", "One two", "[+One two+]"),
            ("One two", "", "[-One two-]"),
            ("One two", "One two three", "One two [+three+]"),
            ("One two three", "One two", "One two [-three-]"),
            ("One two", "One\ntwo", "[-One -][+One\n+]two"),
            ("a b c", "a x c", "a [-b -][+x +]c"),
            ("a b c d e", "a c d x e", "a [-b -]c d [+x +]e"),
            (
                "1 2 3 4 5 6 7 8 9 x",
                "1 2 3 4 5 6 7 8 9 y",
                "… 4 5 6 7 8 9 [-x-][+y+]",
            ),
            (
                "x 1 2 3 4 5 6 7 8 9",
                "y 1 2 3 4 5 6 7 8 9",
                "[-x -][+y +]1 2 3 4 5 6 … ",
            ),
        ] {
            assert_eq!(text(from, to), expected, "{from}");
        }
        // Too much to compare word by word.
        let many = |word: &str| format!("{word} ").repeat(1100);
        let pieces = difference(&many("a"), &many("b"));
        assert_eq!(pieces, [Piece::Removed(many("a")), Piece::Added(many("b"))]);
    }
}
