//! Finding content from the copy: per letter in the palette, with filters on the page "Search", and by
//! label.
//!
//! All of it works on [`Known`], which is read once and then kept until something changes. Only
//! the words of texts are looked up in the file.

#[cfg(test)]
pub(super) mod tests;

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    ops::Range,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    Content, FileOf, Kind, Space, Store,
    calls::people::FORMER,
    cql::{
        self, Answer, Area, Cql, CqlError, Hit, Join, Leaf, Now, Page, Pages, What, Words, places,
    },
    links::link_to,
};
use crate::{
    adf,
    query::{Choice, FieldFilter, Test, basic::CURRENT_USER},
    search::{fit_summary, fold, terms},
    site::SiteUrl,
    store::StoreError,
};

/// What search knows without reading the file: everything that isn't a draft, archived or in the
/// trash.
#[derive(Clone)]
pub struct Known {
    pub content: Vec<Content>,
    /// Their titles in small letters without accents.
    titles: Vec<String>,
    /// Where in `content` each one is.
    at: HashMap<u64, usize>,
    pub spaces: Vec<Space>,
    archived: HashSet<u64>,
    /// Those of `content`.
    pub files: Vec<FileOf>,
    /// Account ids with their names.
    pub people: Vec<(String, String)>,
    /// What has its text in the copy.
    texts: HashSet<u64>,
    /// Whether everything is in it. Until then something can be missing.
    pub is_whole: bool,
    pub has_files: bool,
    /// The same for labels and stars.
    pub has_labels: bool,
}

impl Known {
    /// Takes some 100 ms for 20,000 pages, so call it outside the thread of the screen.
    pub fn read(store: &Store) -> Result<Known, StoreError> {
        let spaces = store.spaces()?;
        let here: HashSet<u64> = spaces.iter().map(|it| it.id).collect();
        let mut content = store.current()?;
        content.retain(|it| here.contains(&it.space));
        let at: HashMap<u64, usize> = content
            .iter()
            .enumerate()
            .map(|(at, it)| (it.id, at))
            .collect();
        let mut files = store.all_files()?;
        files.retain(|it| at.contains_key(&it.page));
        let archived = spaces.iter().filter(|it| it.archived).map(|it| it.id);
        Ok(Known {
            titles: content.iter().map(|it| fold(&it.title)).collect(),
            at,
            archived: archived.collect(),
            files,
            people: store.people()?,
            texts: store.with_texts()?,
            is_whole: store.is_copied()?,
            has_files: store.files_complete()?,
            has_labels: store.extras_complete()?,
            spaces,
            content,
        })
    }

    /// Takes these out, before everything is read again.
    pub fn forget(&mut self, ids: &[u64]) {
        let gone: HashSet<u64> = ids.iter().copied().collect();
        let mut titles = std::mem::take(&mut self.titles).into_iter();
        for it in &self.content {
            self.titles
                .extend(titles.next().filter(|_| !gone.contains(&it.id)));
        }
        self.content.retain(|it| !gone.contains(&it.id));
        self.files.retain(|it| !gone.contains(&it.page));
        let content = self.content.iter().enumerate();
        self.at = content.map(|(at, it)| (it.id, at)).collect();
    }

    pub fn get(&self, id: u64) -> Option<&Content> {
        self.at.get(&id).map(|at| &self.content[*at])
    }

    pub fn space(&self, id: u64) -> Option<&Space> {
        self.spaces.iter().find(|it| it.id == id)
    }

    pub fn space_with_key(&self, key: &str) -> Option<&Space> {
        self.spaces
            .iter()
            .find(|it| it.key.eq_ignore_ascii_case(key))
    }

    pub fn person(&self, id: &str) -> Option<&str> {
        let found = self.people.iter().find(|it| it.0 == id);
        found.map(|it| &*it.1)
    }

    /// What has all of these words in its title and fits, for a list of places to choose from. What
    /// is in this space comes first, and without words nothing else does. The words are as [`fold`]
    /// gives them.
    pub fn named(
        &self,
        words: &[&str],
        space: u64,
        max: usize,
        fits: impl Fn(&Content) -> bool,
    ) -> Vec<&Content> {
        let fits = |it: &Content, title: &String| {
            words.iter().all(|word| title.contains(word)) && fits(it)
        };
        let fits = &fits;
        let found = |in_space: bool| {
            let all = self.content.iter().zip(&self.titles);
            let found = all.filter(move |(it, title)| match it.space == space {
                true => in_space && fits(it, title),
                false => {
                    let is_asked = !words.is_empty() && !self.is_archived(it.space);
                    !in_space && is_asked && fits(it, title)
                }
            });
            found.map(|it| it.0)
        };
        found(true).chain(found(false)).take(max).collect()
    }

    /// The titles above it, the highest first, without the overview of the space.
    pub fn above(&self, id: u64) -> Vec<&str> {
        let mut out = Vec::new();
        let mut seen = HashSet::from([id]);
        let mut next = self.get(id).and_then(|it| it.parent);
        while let Some(it) = next.and_then(|id| self.get(id)) {
            // Two pages can be each other's parent while a move is halfway.
            if !seen.insert(it.id) {
                break;
            }
            next = it.parent;
            if self.space(it.space).and_then(|it| it.home) != Some(it.id) {
                out.push(&*it.title);
            }
        }
        out.reverse();
        out
    }

    fn is_archived(&self, space: u64) -> bool {
        self.archived.contains(&space)
    }
}

// Per letter.

/// What fits best, of each kind. The numbers say how well, as in [`search::fit`](crate::search::fit).
#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Quick {
    /// `None` for one that only has it in its text or labels.
    pub content: Vec<(u64, Option<i64>)>,
    pub spaces: Vec<(u64, i64)>,
    pub people: Vec<(String, i64)>,
    /// By their place in [`Known::files`].
    pub files: Vec<(usize, i64)>,
}

/// At most `max` of each kind. Without words, the content that someone opened last.
pub fn quick(store: &Store, known: &Known, typed: &str, max: usize) -> Result<Quick, StoreError> {
    let visits = store.visits()?;
    let is_open = |it: &Content| !known.is_archived(it.space);
    let (typed, words) = terms(typed);
    if words.is_empty() {
        if !typed.is_empty() {
            // Only signs.
            return Ok(Quick::default());
        }
        let last = visits.iter().filter_map(|(id, _)| known.get(*id));
        let last = last.filter(|it| is_open(it)).take(max);
        return Ok(Quick {
            content: last.map(|it| (it.id, Some(0))).collect(),
            ..Quick::default()
        });
    }
    let fit = |name: &str| fit_summary(&typed, &words, name);
    let visited: HashSet<u64> = visits.iter().map(|it| it.0).collect();
    let is_near =
        |it: &Content| visited.contains(&it.id) || it.extras.as_ref().is_some_and(|it| it.starred);
    let titles = known.content.iter().zip(&known.titles);
    let mut content: Vec<(i64, &Content)> = titles
        .filter_map(|(it, title)| Some((fit(title)?, it)))
        .filter(|(_, it)| is_open(it))
        .collect();
    // One letter is in nearly every title, and only the ones that fit best need an order.
    let mut fits: Vec<i64> = content.iter().map(|it| it.0).collect();
    fits.sort_unstable();
    if let Some(worst) = max.checked_sub(1).and_then(|last| fits.get(last)) {
        content.retain(|it| it.0 <= *worst);
    }
    let content = content.into_iter();
    let content =
        content.map(|(fit, it)| ((fit, !is_near(it), Reverse(it.changed()), it.id), it.id));
    let mut content: Vec<_> = content.collect();
    content.sort_unstable();
    content.truncate(max);
    let mut content: Vec<_> = content
        .into_iter()
        .map(|((fit, ..), id)| (id, Some(fit)))
        .collect();
    // Nearly every text has a word that starts with any given letter.
    let is_one_letter = words.len() == 1 && words[0].text.chars().count() == 1;
    if content.len() < max && !is_one_letter {
        let has: HashSet<u64> = content.iter().map(|it| it.0).collect();
        let found = store.words(&typed_again(&typed, &words))?.into_iter();
        let found = found.filter(|it| !has.contains(&it.id));
        let found = found.filter(|it| known.get(it.id).is_some_and(is_open));
        let room = max - content.len();
        content.extend(found.take(room).map(|it| (it.id, None)));
    }
    let spaces = known.spaces.iter().filter(|it| !it.archived);
    let spaces = spaces.filter_map(|it| {
        let fit = [&it.name, &it.key]
            .into_iter()
            .filter_map(|it| fit(&fold(it)));
        Some((it, fit.min()?))
    });
    let mut spaces: Vec<_> = spaces.collect();
    spaces.sort_by_cached_key(|(it, fit)| (*fit, it.starred != Some(true), fold(&it.name)));
    let people = known.people.iter().filter(|it| it.1 != FORMER);
    let people = people.filter_map(|it| Some((it, fit(&fold(&it.1))?)));
    let mut people: Vec<_> = people.collect();
    people.sort_by_cached_key(|(it, fit)| (*fit, fold(&it.1), it.0.clone()));
    let files = known.files.iter().enumerate();
    let files = files.filter(|(_, it)| known.get(it.page).is_some_and(is_open));
    let mut files: Vec<_> = files
        .filter_map(|(at, it)| Some((at, fit(&fold(&it.name))?)))
        .collect();
    files.sort_by_key(|(at, fit)| (*fit, Reverse(known.files[*at].version.at), *at));
    Ok(Quick {
        content,
        spaces: spaces
            .into_iter()
            .take(max)
            .map(|(it, fit)| (it.id, fit))
            .collect(),
        people: people
            .into_iter()
            .take(max)
            .map(|(it, fit)| (it.0.clone(), fit))
            .collect(),
        files: files.into_iter().take(max).collect(),
    })
}

/// With its quotes, which [`terms`] took out.
fn typed_again(typed: &str, words: &[crate::search::Term]) -> String {
    if !words.iter().any(|it| it.is_phrase) {
        return typed.into();
    }
    let words = words.iter().map(|it| match it.is_phrase {
        true => format!("\"{}\"", it.text),
        false => it.text.clone(),
    });
    words.collect::<Vec<_>>().join(" ")
}

// With filters.

/// In which order the results are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Best,
    Changed,
    Created,
}

/// The fields that [`Filters`] can have, as CQL calls them.
pub const SPACE: &str = "space";
pub const KIND: &str = "type";
pub const PERSON: &str = "contributor";
pub const CHANGED: &str = "lastmodified";
pub const LABEL: &str = "label";
pub const UNDER: &str = "ancestor";

/// What someone looks for in choices. A space is chosen by its key, a person by the account id,
/// and a page by its id.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    /// In the syntax of the search box.
    pub words: String,
    pub titles_only: bool,
    /// Also in archived spaces.
    pub archived: bool,
    /// All of them have to be true. There can be several about labels.
    pub fields: Vec<FieldFilter>,
    pub sort: Sort,
}

/// A kind to choose, with its name on the screen.
pub const KINDS: [(&str, &str); 9] = [
    ("page", "Pages"),
    (LIVE, "Live docs"),
    ("blogpost", "Blog posts"),
    ("folder", "Folders"),
    ("whiteboard", "Whiteboards"),
    ("database", "Databases"),
    ("slide", "Slides"),
    ("attachment", "Files"),
    ("comment", "Comments"),
];
/// CQL sees it as a page of a special kind.
pub const LIVE: &str = "live";

impl Filters {
    /// The choices of one field, when it has a filter with only those.
    pub fn labels(labels: &[String]) -> Vec<FieldFilter> {
        let one = |label: &String| FieldFilter {
            field: LABEL.into(),
            test: Test::Any(vec![Some(Choice {
                name: label.clone(),
                ids: vec![label.clone()],
            })]),
        };
        labels.iter().map(one).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.words.trim().is_empty() && self.fields.iter().all(|it| it.test.is_empty())
    }

    /// The same for Confluence.
    pub fn cql(&self) -> String {
        let words = self.words.trim();
        let field = if self.titles_only {
            "title"
        } else {
            "siteSearch"
        };
        let words = (!words.is_empty()).then(|| format!("{field} ~ {}", quoted(words)));
        self.written(words)
    }

    fn written(&self, words: Option<String>) -> String {
        let parts = words
            .into_iter()
            .chain(self.fields.iter().filter_map(written));
        let parts: Vec<String> = parts.collect();
        let order = match self.sort {
            Sort::Best => None,
            Sort::Changed => Some("lastmodified"),
            Sort::Created => Some("created"),
        };
        let order = order.filter(|_| !parts.is_empty());
        let order = order.map(|it| format!(" order by {it} desc"));
        parts.join(" and ") + &order.unwrap_or_default()
    }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One filter as CQL. `None` when everything passes.
fn written(filter: &FieldFilter) -> Option<String> {
    if filter.test.is_empty() {
        return None;
    }
    let field = &*filter.field;
    let ids = |all: &[Option<Choice>]| -> Vec<String> {
        let all = all.iter().flatten().flat_map(|it| &it.ids);
        all.cloned().collect()
    };
    let listed = |ids: Vec<String>, is_in: bool| {
        let one = |id: &String| match &**id {
            CURRENT_USER => id.clone(),
            id => quoted(id),
        };
        let ids: Vec<String> = ids.iter().map(one).collect();
        let word = if is_in { "in" } else { "not in" };
        (!ids.is_empty()).then(|| format!("{field} {word} ({})", ids.join(", ")))
    };
    Some(match &filter.test {
        Test::Any(all) if field == KIND => kinds(&ids(all), true)?,
        Test::NoneOf(all) if field == KIND => kinds(&ids(all), false)?,
        Test::Any(all) => listed(ids(all), true)?,
        Test::NoneOf(all) => listed(ids(all), false)?,
        Test::Dates { from, to } => {
            let from = from.map(|day| format!("{field} >= {day}"));
            let to = to.map(|day| format!("{field} <= {day}"));
            let both: Vec<String> = from.into_iter().chain(to).collect();
            both.join(" and ")
        }
        Test::Last { amount, unit } => format!("{field} >= now(\"-{amount}{unit}\")"),
        Test::Next { amount, unit } => {
            format!("{field} >= now() and {field} <= now(\"{amount}{unit}\")")
        }
        Test::ThisWeek => format!("{field} >= startOfWeek() and {field} <= endOfWeek()"),
        Test::Contains(_) | Test::Numbers { .. } => return None,
    })
}

fn kinds(all: &[String], is_in: bool) -> Option<String> {
    let has = |kind: &str| all.iter().any(|it| it == kind);
    let (equal, joined) = if is_in {
        ("=", " or ")
    } else {
        ("!=", " and ")
    };
    let mut parts = Vec::new();
    // A page that isn't a live doc, or the other way around. `not` can't be at the start.
    let live = |is_live: bool| match (is_in, is_live) {
        (true, true) => "type = page and subtype = live",
        (true, false) => "type = page and subtype != live",
        (false, true) => "(type != page or subtype != live)",
        (false, false) => "(type != page or subtype = live)",
    };
    match (has("page"), has(LIVE)) {
        (true, true) => parts.push(format!("type {equal} page")),
        (true, false) => parts.push(live(false).into()),
        (false, true) => parts.push(live(true).into()),
        (false, false) => {}
    }
    let others = all.iter().filter(|it| !matches!(&***it, "page" | LIVE));
    parts.extend(others.map(|it| format!("type {equal} {it}")));
    match parts.len() {
        0 | 1 => parts.pop(),
        _ => Some(format!("({})", parts.join(joined))),
    }
}

/// What the page "Search" looks for.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Search {
    Filters(Filters),
    Cql(String),
}

impl Search {
    pub fn is_empty(&self) -> bool {
        match self {
            Search::Filters(it) => it.is_empty(),
            Search::Cql(it) => it.trim().is_empty(),
        }
    }

    /// For Confluence.
    pub fn cql(&self) -> String {
        match self {
            Search::Filters(it) => it.cql(),
            Search::Cql(it) => it.clone(),
        }
    }

    pub fn has_archived(&self) -> bool {
        matches!(self, Search::Filters(it) if it.archived)
    }
}

/// What the copy says about a search.
#[derive(Default)]
#[cfg_attr(test, derive(Debug))]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Confluence can have more.
    pub asks: bool,
    /// How many could have the words in their text, which isn't in the copy.
    pub without_text: usize,
}

/// The words that someone typed.
pub struct Typed {
    words: Words,
    /// The same with the last word as the start of one, because someone may still be typing it.
    started: Option<Words>,
}

impl Typed {
    /// `None` when there is nothing to look for.
    pub fn new(text: &str) -> Result<Option<Typed>, CqlError> {
        Typed::joined(text, Join::Any)
    }

    /// `join` is between words that have nothing between them.
    fn joined(text: &str, join: Join) -> Result<Option<Typed>, CqlError> {
        let words = cql::words(text, join)?;
        if words.is_empty() {
            return Ok(None);
        }
        let last = text.split(|it: char| !it.is_alphanumeric()).next_back();
        let last = last.unwrap_or_default();
        let can_go_on = last.chars().nth(1).is_some()
            && !matches!(last, "AND" | "OR" | "NOT")
            // Inside a phrase a star is a sign like any other.
            && text.matches(['"', '“', '”', '„']).count().is_multiple_of(2);
        let started = can_go_on.then(|| cql::words(&format!("{text}*"), join));
        Ok(Some(Typed {
            words,
            started: started.and_then(Result::ok),
        }))
    }

    fn all(&self) -> impl Iterator<Item = &Words> {
        [&self.words].into_iter().chain(&self.started)
    }

    fn finds(&self, name: &str) -> bool {
        self.all().any(|it| it.matches(name))
    }

    fn leaves(&self) -> Vec<Leaf> {
        let mut all: Vec<Leaf> = Vec::new();
        for leaf in self.all().flat_map(Words::wanted) {
            if !all.contains(&leaf) {
                all.push(leaf);
            }
        }
        all
    }
}

/// The copy, for a query.
struct Copy<'a> {
    known: &'a Known,
    store: &'a Store,
    archived: bool,
    /// Whether words can be somewhere that the copy doesn't look: in comments and in files.
    has_words: bool,
}

impl Pages for Copy<'_> {
    fn pages(&self) -> Vec<Page<'_>> {
        let known = self.known;
        let is_open = |space: u64| self.archived || !known.is_archived(space);
        let content = known.content.iter().filter(|it| is_open(it.space));
        let content = content.map(|it| Page::of(it, known.texts.contains(&it.id)));
        let files = known.files.iter().filter_map(|it| {
            Some(Page {
                id: number(&it.id)?,
                what: What::File,
                space: known
                    .get(it.page)
                    .map(|it| it.space)
                    .filter(|it| is_open(*it))?,
                title: &it.name,
                changed: Some(it.version.at),
                ..Page::default()
            })
        });
        let spaces = known
            .spaces
            .iter()
            .filter(|it| is_open(it.id))
            .map(|it| Page {
                id: it.id,
                what: What::Space,
                space: it.id,
                parent: Some(None),
                title: &it.name,
                starred: it.starred,
                ..Page::default()
            });
        content.chain(files).chain(spaces).collect()
    }

    fn spaces(&self) -> Vec<Area<'_>> {
        let all = self.known.spaces.iter();
        let all = all.filter(|it| self.archived || !it.archived);
        all.map(Area::of).collect()
    }

    fn has(&self, what: What) -> bool {
        match what {
            What::Comment => false,
            What::File => self.known.has_files && !self.has_words,
            What::Space => true,
            _ => self.known.is_whole,
        }
    }

    fn text(&self, page: Hit) -> Option<String> {
        match page.what {
            What::Page | What::Blog => Some(adf::plain(&self.store.text(page.id).ok()??.doc)),
            What::File | What::Comment | What::Space => None,
            _ => Some(String::new()),
        }
    }

    fn starting(&self, letters: &str) -> Option<HashSet<Hit>> {
        let ids = self.store.starting(letters).ok()?.into_iter();
        let hits = ids.filter_map(|id| self.known.get(id));
        let hits = hits.map(|it| Hit {
            what: What::of(it.kind),
            id: it.id,
        });
        Some(hits.collect())
    }
}

/// The number in `att123`.
fn number(file: &str) -> Option<u64> {
    file.strip_prefix("att")?.parse().ok()
}

/// Where the words of `siteSearch ~` start in a query. That is the quote before them when they have
/// quotes of their own, because then they are written in another way.
fn place_of_words(cql: &str, words: &str) -> usize {
    let field = cql.to_ascii_lowercase().rfind("sitesearch");
    let value = field.and_then(|from| Some(from + cql[from..].find('~')? + 1));
    let value = value.unwrap_or_default();
    let spaces = cql[value..].len() - cql[value..].trim_start().len();
    value + cql[value..].find(words).unwrap_or(spaces)
}

/// Everything in the copy that a search finds. It can read many texts, so call it outside the
/// thread of the screen.
pub fn advanced(
    store: &Store,
    known: &Known,
    search: &Search,
    now: &Now,
) -> Result<Result<Found, CqlError>, StoreError> {
    if search.is_empty() {
        return Ok(Ok(Found::default()));
    }
    let read = || -> Result<_, CqlError> {
        let (words, rest, in_titles) = match search {
            Search::Filters(it) => {
                let rest = match it.written(None) {
                    text if text.is_empty() => Cql::everything(),
                    text => cql::parse(&text)?,
                };
                (it.words.clone(), rest, it.titles_only)
            }
            Search::Cql(text) => {
                let mut rest = cql::parse(text)?;
                (rest.take_words().unwrap_or_default(), rest, false)
            }
        };
        // In a query, the place of the error counts from its start.
        let from = match search {
            Search::Filters(_) => 0,
            Search::Cql(text) => place_of_words(text, &words),
        };
        let further = |error: CqlError| CqlError {
            at: from + error.at,
            ..error
        };
        let whole = || Typed::joined(&words, Join::All).map_err(further);
        // Every word has to be in a title, as in Confluence. Someone can delete all that it finds.
        let typed = match in_titles {
            true => whole()?,
            false => Typed::new(&words).map_err(further)?,
        };
        let whole = whole()?;
        Ok((typed, whole, !words.trim().is_empty(), rest, in_titles))
    };
    let (typed, whole, has_words, rest, in_titles) = match read() {
        Ok(read) => read,
        Err(error) => return Ok(Err(error)),
    };
    if has_words && typed.is_none() {
        // Only signs, which find nothing in Confluence either.
        return Ok(Ok(Found::default()));
    }
    let copy = Copy {
        known,
        store,
        archived: search.has_archived(),
        has_words: has_words && !in_titles,
    };
    let (mut hits, mut asks) = match cql::answer(&rest, &copy, now) {
        Answer::Known(hits) => (hits, false),
        Answer::Ask(hits) => (hits, true),
    };
    let mut without_text = 0;
    if let Some(typed) = &typed {
        let is_content = |hit: &Hit| !matches!(hit.what, What::File | What::Space);
        let all: HashSet<u64> = hits
            .iter()
            .filter(|it| is_content(it))
            .map(|it| it.id)
            .collect();
        let mut found = HashSet::new();
        for words in typed.all() {
            found.extend(store.having(words, &all, in_titles)?);
        }
        let names: HashMap<u64, &str> = known
            .files
            .iter()
            .filter_map(|it| Some((number(&it.id)?, &*it.name)))
            .collect();
        hits.retain(|hit| match hit.what {
            What::File => names.get(&hit.id).is_some_and(|it| typed.finds(it)),
            What::Space => known.space(hit.id).is_some_and(|it| typed.finds(&it.name)),
            _ => {
                let is_found = found.contains(&hit.id);
                let could = matches!(hit.what, What::Page | What::Blog)
                    && !in_titles
                    && !known.texts.contains(&hit.id);
                without_text += usize::from(!is_found && could);
                is_found
            }
        });
        asks |= without_text > 0;
        if !rest.has_order() {
            // From the index, because looking in 20,000 titles one by one takes a second.
            let mut whole_titles = HashSet::new();
            for words in whole.iter().flat_map(Typed::all) {
                whole_titles.extend(store.having(words, &found, true)?);
            }
            let best = store.best_first(&typed.leaves())?.into_iter().enumerate();
            let best: HashMap<u64, usize> = best.map(|(at, id)| (id, at)).collect();
            hits.sort_by_cached_key(|hit| {
                let name = match hit.what {
                    What::File => names.get(&hit.id).copied(),
                    What::Space => known.space(hit.id).map(|it| &*it.name),
                    _ => None,
                };
                let is_whole = match (name, &whole) {
                    (Some(name), Some(whole)) => whole.finds(name),
                    _ => is_content(hit) && whole_titles.contains(&hit.id),
                };
                // One word of several in a title says less than all of them in the text.
                let group = match hit.what {
                    What::Space if is_whole => 0,
                    What::File if is_whole => 2,
                    What::Space | What::File => 4,
                    _ if is_whole => 1,
                    _ => 3,
                };
                let place = is_content(hit).then(|| best.get(&hit.id).copied());
                (group, place.flatten().unwrap_or(usize::MAX))
            });
        }
    }
    Ok(Ok(Found {
        hits,
        asks,
        without_text,
    }))
}

// How a result looks.

/// A text with the places of what someone looked for.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Marked {
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Of {
    Content {
        id: u64,
        kind: Kind,
        live: bool,
    },
    /// Such as `att123`.
    File {
        id: String,
        page: Option<u64>,
    },
    Comment {
        id: u64,
        page: Option<u64>,
    },
    Space {
        key: String,
    },
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Row {
    pub of: Of,
    pub title: Marked,
    /// The part of its text with what someone looked for, or else the start.
    pub piece: Option<Marked>,
    /// The titles above it, the highest first.
    pub above: Vec<String>,
    /// The name of its space.
    pub space: Option<String>,
    pub changed: Option<DateTime<Utc>>,
    /// The name of who changed it last.
    pub by: Option<String>,
    pub emoji: Option<String>,
    /// In the browser.
    pub address: Option<String>,
}

/// About how many letters of a text a result shows, and how many of those before the first word.
const PIECE: usize = 220;
const BEFORE: usize = 60;

/// The part of a text around what someone looks for.
fn piece(leaves: &[Leaf], text: &str) -> Option<Marked> {
    let first = places(leaves, text).first().map_or(0, |it| it.start);
    let start = text.floor_char_boundary(first.saturating_sub(BEFORE));
    // Not halfway a word.
    let start = match start {
        0 => 0,
        start => {
            let next = text[start..first].find(char::is_whitespace);
            next.map_or(first, |it| start + it)
        }
    };
    let mut out = String::new();
    if !text[..start].trim().is_empty() {
        out.push('…');
    }
    let mut words = text[start..].split_whitespace().peekable();
    while let Some(word) = words.next() {
        if !out.is_empty() && out != "…" {
            out.push(' ');
        }
        // Something without spaces can be very long.
        out.push_str(&word[..word.floor_char_boundary(PIECE)]);
        if out.len() >= PIECE && words.peek().is_some() {
            out.push('…');
            break;
        }
    }
    (!out.is_empty()).then(|| marked(leaves, out))
}

fn marked(leaves: &[Leaf], text: String) -> Marked {
    let marks = places(leaves, &text);
    Marked { text, marks }
}

/// What to show of these. It reads their texts, so ask for as many as someone can see.
pub fn rows(
    store: &Store,
    known: &Known,
    search: &Search,
    hits: &[Hit],
    site: &SiteUrl,
) -> Result<Vec<Row>, StoreError> {
    let words = match search {
        Search::Filters(it) => Some(it.words.clone()),
        Search::Cql(text) => cql::parse(text).ok().and_then(|mut it| it.take_words()),
    };
    let typed = words.and_then(|it| Typed::new(&it).ok().flatten());
    let leaves = typed.map(|it| it.leaves()).unwrap_or_default();
    let of_content = |it: &Content| -> Result<Row, StoreError> {
        let text = store.text(it.id)?;
        let space = known.space(it.space);
        let address = space.and_then(|space| link_to(site, &space.key, it, None, None));
        Ok(Row {
            of: Of::Content {
                id: it.id,
                kind: it.kind,
                live: it.live,
            },
            title: marked(&leaves, it.title.clone()),
            piece: text.and_then(|it| piece(&leaves, &adf::plain(&it.doc))),
            above: known.above(it.id).into_iter().map(String::from).collect(),
            space: space.map(|it| it.name.clone()),
            changed: it.changed(),
            by: it
                .changed_by
                .as_deref()
                .and_then(|id| known.person(id))
                .map(String::from),
            emoji: it.extras.as_ref().and_then(|it| it.emoji.clone()),
            address: address.map(String::from),
        })
    };
    let mut rows = Vec::new();
    for hit in hits {
        rows.extend(match hit.what {
            What::Space => known.space(hit.id).map(|it| Row {
                of: Of::Space {
                    key: it.key.clone(),
                },
                title: marked(&leaves, it.name.clone()),
                piece: piece(&[], &it.description),
                above: Vec::new(),
                space: None,
                changed: None,
                by: None,
                emoji: None,
                address: Some(format!("{site}/wiki/spaces/{}", it.key)),
            }),
            What::File => {
                let mut all = known.files.iter();
                let file = all.find(|it| number(&it.id) == Some(hit.id));
                let on = file.and_then(|it| known.get(it.page));
                file.zip(on).map(|(it, on)| {
                    let space = known.space(on.space);
                    let address = space.and_then(|it| link_to(site, &it.key, on, None, None));
                    let above = known.above(on.id).into_iter().chain([&*on.title]);
                    Row {
                        of: Of::File {
                            id: it.id.clone(),
                            page: Some(it.page),
                        },
                        title: marked(&leaves, it.name.clone()),
                        piece: None,
                        above: above.map(String::from).collect(),
                        space: space.map(|it| it.name.clone()),
                        changed: Some(it.version.at),
                        by: None,
                        emoji: None,
                        address: address.map(String::from),
                    }
                })
            }
            _ => known.get(hit.id).map(of_content).transpose()?,
        });
    }
    Ok(rows)
}

// Labels.

/// Every label with how much content has it, by name. `space` is for only those of one space.
/// While [`Known::has_labels`] is false, some can be missing.
pub fn labels(known: &Known, space: Option<u64>) -> Vec<(String, usize)> {
    count(known, space, &[])
}

/// The labels that content with all of these has too, the most used first.
pub fn related(known: &Known, space: Option<u64>, labels: &[String]) -> Vec<(String, usize)> {
    let mut all = count(known, space, labels);
    all.retain(|(it, _)| !labels.contains(it));
    all.sort_by_key(|it| Reverse(it.1));
    all
}

fn count(known: &Known, space: Option<u64>, with: &[String]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for it in &known.content {
        let is_in = match space {
            Some(space) => it.space == space,
            None => !known.is_archived(it.space),
        };
        let labels = it.extras.as_ref().map(|it| &it.labels).filter(|_| is_in);
        let labels = labels.filter(|all| with.iter().all(|it| all.contains(it)));
        for label in labels.into_iter().flatten() {
            *counts.entry(label).or_default() += 1;
        }
    }
    let mut all: Vec<_> = counts
        .into_iter()
        .map(|(it, count)| (it.to_string(), count))
        .collect();
    all.sort_by_cached_key(|(it, _)| (fold(it), it.clone()));
    all
}
