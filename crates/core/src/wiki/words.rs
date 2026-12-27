//! The words that search finds, without the texts themselves.

use std::collections::HashSet;

use rusqlite::{Transaction, params};
use serde_json::Value;

use super::{
    Store,
    cql::{Leaf, Words, is_like},
    store::read_doc,
};
use crate::{
    adf,
    search::{fold, terms},
    store::StoreError,
};

pub(super) const TABLE: &str = "
    CREATE VIRTUAL TABLE words USING fts5(title, body, labels, content='',
        contentless_delete=1, tokenize='unicode61 remove_diacritics 2', prefix='2 3 4');";

/// Every word of the index, for a search with `?` or `*`. It has nothing of its own, and only this
/// connection sees it.
pub(super) const VOCABULARY: &str = "
    CREATE VIRTUAL TABLE temp.vocabulary USING fts5vocab('main', 'words', 'row');";

/// Stores the words of a content from its title, labels and text. `doc` is the text when it's at
/// hand, which saves unpacking it.
pub(super) fn save(change: &Transaction, id: u64, doc: Option<&Value>) -> Result<(), StoreError> {
    // The title of the newest version. A text can come before the list that has the same one.
    let sql = "SELECT iif(text.version_at > ifnull(content.version_at, 0), text.title,
                       content.title),
                   (SELECT group_concat(value, ' ') FROM json_each(data, '$.extras.labels'))
               FROM content LEFT JOIN text ON text.content = content.id WHERE content.id = ?1";
    let (title, labels): (String, Option<String>) = change
        .prepare_cached(sql)?
        .query_row([id as i64], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let body = match doc {
        Some(doc) => adf::plain(doc),
        None => match read_doc(change, id) {
            Ok(doc) => doc.map_or(String::new(), |doc| adf::plain(&doc)),
            // Without it, sync asks for the text again.
            Err(StoreError::Damaged) => {
                change.execute("DELETE FROM text WHERE content = ?1", [id as i64])?;
                String::new()
            }
            Err(error) => return Err(error),
        },
    };
    let sql = "INSERT OR REPLACE INTO words (rowid, title, body, labels) VALUES (?1, ?2, ?3, ?4)";
    change.prepare_cached(sql)?.execute(params![
        id as i64,
        fold(&title),
        fold(&body),
        fold(&labels.unwrap_or_default()),
    ])?;
    Ok(())
}

/// How many hits are ranked. Working out the rank takes far longer than finding them, and a word
/// that is nearly everywhere says little about which page is meant.
const RANKED: usize = 1_000;

/// A content that has the words, and how well they fit. Lower is better.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub id: u64,
    pub rank: f64,
}

impl Store {
    /// Everything with all these words and "phrases" in its title, text or labels, best first. The
    /// last word can be half typed. Also what is archived or in the trash. When there are very many,
    /// those with all of it in the title or labels come first, and the newest before the others.
    pub fn words(&self, typed: &str) -> Result<Vec<Fit>, StoreError> {
        let (_, all) = terms(typed);
        let Some(last) = all.last() else {
            return Ok(Vec::new());
        };
        // Nearly every text has a word that starts with any given letter.
        let is_half_typed = !last.is_phrase && last.text.chars().nth(1).is_some();
        let start = if is_half_typed { " *" } else { "" };
        // Quoted, so nothing in it is an operator and a phrase stays together. They hold only
        // letters, digits and spaces.
        let quoted: Vec<String> = all.iter().map(|it| format!("\"{}\"", it.text)).collect();
        let query = format!("({}{start})", quoted.join(" "));
        self.fits(&query)
    }

    /// Everything with at least one of these words and phrases, best first. The last word can be
    /// the start of one, as in the search of Confluence.
    pub(crate) fn any_word(&self, typed: &str) -> Result<Vec<Fit>, StoreError> {
        let (_, all) = terms(typed);
        let Some(last) = all.last() else {
            return Ok(Vec::new());
        };
        let start = (!last.is_phrase).then(|| format!("\"{}\" *", last.text));
        let quoted = all.iter().map(|it| format!("\"{}\"", it.text));
        let query: Vec<String> = quoted.chain(start).collect();
        self.fits(&format!("({})", query.join(" OR ")))
    }

    /// The ids of everything with a word that starts with these letters and digits.
    pub(crate) fn starting(&self, letters: &str) -> Result<Vec<u64>, StoreError> {
        let mut found = self
            .db
            .prepare_cached("SELECT rowid FROM words WHERE words MATCH ?1")?;
        let ids = found.query_map([format!("\"{letters}\" *")], |row| {
            Ok(row.get::<_, i64>(0)? as u64)
        })?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// The ones of `all` that have what someone looks for in their title, labels or text, or only in
    /// their title.
    pub(in crate::wiki) fn having(
        &self,
        words: &Words,
        all: &HashSet<u64>,
        in_titles: bool,
    ) -> Result<HashSet<u64>, StoreError> {
        words.among(all, &mut |leaf| {
            let Some(query) = self.query_of(leaf)? else {
                return Ok(HashSet::new());
            };
            let columns = if in_titles { "{title} : " } else { "" };
            let sql = "SELECT rowid FROM words WHERE words MATCH ?1";
            let mut found = self.db.prepare_cached(sql)?;
            let ids = found.query_map([format!("{columns}({query})")], |row| {
                Ok(row.get::<_, i64>(0)? as u64)
            })?;
            Ok(ids.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Everything that has at least one of these, best first.
    pub(in crate::wiki) fn best_first(&self, leaves: &[Leaf]) -> Result<Vec<u64>, StoreError> {
        let mut parts = Vec::new();
        for leaf in leaves {
            parts.extend(self.query_of(leaf)?);
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.fits(&format!("({})", parts.join(" OR ")))?;
        Ok(found.into_iter().map(|it| it.id).collect())
    }

    /// In the words of the index, quoted so that nothing in it is an operator. `None` when no word in
    /// the copy is like it.
    fn query_of(&self, leaf: &Leaf) -> Result<Option<String>, StoreError> {
        let any = |all: Vec<String>| format!("({})", all.join(" OR "));
        Ok(Some(match leaf {
            Leaf::Near(first, last) => {
                let one = |last: &String| {
                    let words = first.iter().chain([last]).map(String::as_str);
                    format!("\"{}\"", words.collect::<Vec<_>>().join(" "))
                };
                any(last.iter().map(one).collect())
            }
            // The signs between the parts of `http*.atlassian.*` don't count, nor does their order.
            Leaf::Like(patterns) => {
                let mut parts = Vec::new();
                for pattern in patterns {
                    let start = pattern.split(['*', '?']).next().unwrap_or_default();
                    if pattern.strip_suffix('*') == Some(start) {
                        parts.push(format!("(\"{start}\" *)"));
                        continue;
                    }
                    let like = self.words_like(start, pattern)?;
                    if like.is_empty() {
                        return Ok(None);
                    }
                    let like = like.iter().map(|it| format!("\"{it}\""));
                    parts.push(any(like.collect()));
                }
                format!("({})", parts.join(" AND "))
            }
        }))
    }

    /// The words of the whole copy that fit a pattern, which starts with these letters.
    fn words_like(&self, start: &str, pattern: &str) -> Result<Vec<String>, StoreError> {
        let sql =
            "SELECT term FROM temp.vocabulary WHERE term >= ?1 AND term < ?1 || char(1114111)";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([start], |row| row.get::<_, String>(0))?;
        let mut like = Vec::new();
        for word in all {
            let word = word?;
            if is_like(pattern, &word) {
                like.push(word);
            }
        }
        Ok(like)
    }

    /// What a query of the index finds, best first.
    fn fits(&self, query: &str) -> Result<Vec<Fit>, StoreError> {
        let sql = "SELECT rowid FROM words WHERE words MATCH ?1 ORDER BY rowid DESC";
        let ids = |query: &str| -> rusqlite::Result<Vec<i64>> {
            let mut found = self.db.prepare_cached(sql)?;
            found.query_map([query], |row| row.get(0))?.collect()
        };
        let all = ids(query)?;
        if all.len() > RANKED {
            let fit = |id, rank| Fit {
                id: id as u64,
                rank,
            };
            let first = ids(&format!("{{title labels}} : {query}"))?;
            let is_first: HashSet<i64> = first.iter().copied().collect();
            let others = all.into_iter().filter(|id| !is_first.contains(id));
            let others = others.map(|id| fit(id, 0.));
            return Ok(first.iter().map(|id| fit(*id, -1.)).chain(others).collect());
        }
        let sql = "SELECT rowid, bm25(words, 10.0, 1.0, 5.0) AS fit FROM words
                   WHERE words MATCH ?1 ORDER BY fit, rowid";
        let mut found = self.db.prepare_cached(sql)?;
        let found = found.query_map([query], |row| {
            Ok(Fit {
                id: row.get::<_, i64>(0)? as u64,
                rank: row.get(1)?,
            })
        })?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }
}
