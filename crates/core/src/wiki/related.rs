//! Which pages someone may want to read after this one, worked out from the local copy. Confluence
//! goes by who reads what, and doesn't tell.

use std::{
    collections::{HashMap, HashSet},
    fmt,
};

use serde_json::Value;

use super::{Content, Kind, Store, macros::preview::without_macros};
use crate::{adf, search::fold, site::SiteUrl, store::StoreError};

/// How many there are at most.
const MOST: usize = 5;
/// How many of the rarest words of a page say what it is about.
const WORDS: usize = 12;
/// A shorter word says too little.
const LETTERS: usize = 5;
/// Only so many different words of a long page are looked at.
const LOOKED_AT: usize = 3_000;
/// One word that two pages have can be chance.
const SHARED: usize = 2;
/// With this many pages with a label, it says little.
const COMMON: usize = 50;

/// Why a page is in the list. The first one counts most.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    LinksHere,
    LinkedFrom,
    Labels(Vec<String>),
    /// As the page has them.
    Words(Vec<String>),
    SameParent,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::LinksHere => f.write_str("Links to this page"),
            Why::LinkedFrom => f.write_str("This page links to it"),
            Why::Labels(all) if all.len() == 1 => write!(f, "Both have the label {}", all[0]),
            Why::Labels(all) => write!(f, "Both have the labels {}", all.join(", ")),
            Why::Words(all) => write!(f, "Both mention {}", all.join(", ")),
            Why::SameParent => f.write_str("In the same place in the tree"),
        }
    }
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Related {
    pub content: Content,
    pub why: Why,
}

/// The best first. Empty for a page that has no words of its own, and for what isn't a page. It
/// reads the list of all content, so call it outside the thread of the screen.
pub fn related(store: &Store, site: &SiteUrl, id: u64) -> Result<Vec<Related>, StoreError> {
    let (Some(here), Some(text)) = (store.content(id)?, store.text(id)?) else {
        return Ok(Vec::new());
    };
    let own = own_words(&text.doc);
    if here.kind != Kind::Page || own.is_empty() {
        return Ok(Vec::new());
    }
    let home = store.space(here.space)?.and_then(|it| it.home);
    let mut all = store.current()?;
    // The overview of a space links to everything, and everyone knows it.
    all.retain(|it| it.kind == Kind::Page && it.id != here.id && Some(it.id) != home);
    let labels = |it: &Content| {
        it.extras
            .as_ref()
            .map_or(Vec::new(), |it| it.labels.clone())
    };

    let links_here = store.links_to(site, here.id)?;
    let links_here: HashSet<u64> = links_here.iter().map(|it| it.id).collect();
    let linked = store.links_from(site, here.id)?;
    let words = store.shared_words(&own, here.id)?;
    let mut with_label: HashMap<String, usize> =
        labels(&here).into_iter().map(|it| (it, 0)).collect();
    for label in all.iter().flat_map(labels) {
        with_label.entry(label).and_modify(|count| *count += 1);
    }

    let mut found = Vec::new();
    for it in all {
        let mut why = Vec::new();
        let mut fit = 0.;
        if links_here.contains(&it.id) {
            why.push(Why::LinksHere);
            fit += 3.;
        }
        if linked.contains(&it.id) {
            why.push(Why::LinkedFrom);
            fit += 2.;
        }
        let shared: Vec<String> = labels(&it)
            .into_iter()
            .filter(|label| with_label.contains_key(label))
            .collect();
        for label in &shared {
            fit += if with_label[label] > COMMON { 0.5 } else { 2. };
        }
        if !shared.is_empty() {
            why.push(Why::Labels(shared));
        }
        if let Some(words) = words.get(&it.id).filter(|it| it.len() >= SHARED) {
            fit += 0.6 * words.len() as f64;
            why.push(Why::Words(words.iter().take(3).cloned().collect()));
        }
        // What is at the top of the space has nothing to do with each other.
        if it.parent.is_some() && it.parent == here.parent && it.parent != home {
            fit += 1.;
            why.push(Why::SameParent);
        }
        if let Some(why) = why.into_iter().min() {
            found.push((fit, Related { content: it, why }));
        }
    }
    found.sort_by(|(one, a), (other, b)| {
        let newest = || b.content.changed().cmp(&a.content.changed());
        let by_fit = other.total_cmp(one).then_with(newest);
        by_fit.then_with(|| a.content.id.cmp(&b.content.id))
    });
    Ok(found.into_iter().take(MOST).map(|it| it.1).collect())
}

/// The different words that someone wrote on the page itself, without those in macros: folded, and
/// as they are there.
fn own_words(doc: &Value) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    let text = adf::plain(&without_macros(doc));
    for word in text.split(|it: char| !it.is_alphanumeric()) {
        let folded = fold(word);
        if !folded.is_empty() && seen.insert(folded.clone()) {
            all.push((folded, word.to_string()));
        }
    }
    all
}

impl Store {
    /// What the text of a page links to or shows, as far as it is in the copy.
    fn links_from(&self, site: &SiteUrl, id: u64) -> Result<HashSet<u64>, StoreError> {
        let mut all = HashSet::new();
        for it in self.leads_to(site, id)? {
            if let super::LeadsTo::Content(it) = it {
                all.insert(it.id);
            }
        }
        Ok(all)
    }

    /// The rarest of these words that other content has too, by that content.
    fn shared_words(
        &self,
        words: &[(String, String)],
        here: u64,
    ) -> Result<HashMap<u64, Vec<String>>, StoreError> {
        let texts: i64 = self
            .db
            .query_row("SELECT count(*) FROM text", [], |row| row.get(0))?;
        // Without this a small site has no rare words, and in a large one everything is related.
        let most = (texts / 100).clamp(4, 40);
        let sql = "SELECT doc FROM temp.vocabulary WHERE term = ?1";
        let mut count = self.db.prepare_cached(sql)?;
        let mut rare = Vec::new();
        let is_telling =
            |word: &str| word.chars().count() >= LETTERS && word.chars().all(char::is_alphabetic);
        let telling = words.iter().filter(|(folded, _)| is_telling(folded));
        for (folded, word) in telling.take(LOOKED_AT) {
            let mut rows = count.query([folded])?;
            let docs: i64 = rows.next()?.map_or(Ok(0), |row| row.get(0))?;
            if (2..=most).contains(&docs) {
                rare.push((docs, folded, word));
            }
        }
        rare.sort();
        let mut found: HashMap<u64, Vec<String>> = HashMap::new();
        for (_, folded, word) in rare.into_iter().take(WORDS) {
            // Quoted, so it can't be an operator.
            let sql = "SELECT rowid FROM words WHERE words MATCH ?1";
            let mut query = self.db.prepare_cached(sql)?;
            let ids = query.query_map([format!("\"{folded}\"")], |row| row.get::<_, i64>(0))?;
            for id in ids {
                let id = id? as u64;
                if id != here {
                    found.entry(id).or_default().push(word.clone());
                }
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
