//! Jira and Confluence as one: work items that someone makes from words of a page, and the work
//! items that a page has to do with.
//!
//! A work item goes first, and its link follows with the key that Jira gave it. Until then the copy
//! of Jira keeps where the link goes, in a setting, because there the real id takes over from the
//! temporary one in the same moment as everywhere else. The app then hands it to the queue of
//! Confluence, as [`LINK_ITEMS`].

#[cfg(test)]
mod tests;

use std::{collections::HashSet, ops::Range, time::Duration};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Life, Store, Text,
    calls::pages::{place, save_body},
    comments::Words,
    edits::{Arrived, LINK_ITEMS, Next, Place, Step, Why, WikiEdit, refuse},
    links::{InText, in_text},
    macros::{Out, Work, WorkAsked, list_of},
    publish::Publish,
    store::edits as rows,
    sync::{Halt, WikiSyncer},
};
use crate::{
    adf::{Macro, content, kind, same::is_text},
    dashboards::{Filled, Here},
    edits::{Change, EditState, is_new, new_key},
    model::WorkItem,
    permalink::{self, SiteLink},
    site::SiteUrl,
    store::{Store as Jira, StoreError, read_setting, set_setting},
};

/// The setting with the links that wait for a key. Taking over a real id changes the ids and keys
/// in every setting.
const WAITING: &str = "app.links_in_pages";
/// How long the page can stay behind the change.
const BEHIND: TimeDelta = TimeDelta::seconds(20);

// Words of a page.

/// The words that a work item is made from.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct FromPage {
    pub page: u64,
    pub words: Words,
}

/// A row of a table or an item of a list.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Line {
    pub words: Words,
    pub summary: String,
    /// A link to a work item is in it already.
    pub has_item: bool,
}

/// How many letters are in it, as [`Words`] counts them.
fn length(node: &Value) -> usize {
    match kind(node) {
        "codeBlock" => 0,
        _ if is_text(node) => node["text"].as_str().map_or(0, |it| it.chars().count()),
        _ => content(node).iter().map(length).sum(),
    }
}

/// What is directly in a node, each with where its letters are.
fn inside(node: &Value, start: usize) -> impl Iterator<Item = (Range<usize>, &Value)> {
    let mut at = start;
    content(node).iter().map(move |it| {
        let from = at;
        at += length(it);
        (from..at, it)
    })
}

/// These letters of a text on one line, with a space where it has a line break or another block.
pub fn on_one_line(doc: &Value, letters: &Range<usize>) -> String {
    fn read(node: &Value, start: usize, letters: &Range<usize>, out: &mut String) {
        if kind(node) == "hardBreak" {
            out.push(' ');
        }
        for (range, it) in inside(node, start) {
            if range.end < letters.start || range.start > letters.end {
                continue;
            }
            if is_text(it) {
                let from = letters.start.saturating_sub(range.start);
                let count = letters
                    .end
                    .min(range.end)
                    .saturating_sub(range.start + from);
                let text = it["text"].as_str().unwrap_or_default();
                out.extend(text.chars().skip(from).take(count));
            } else if kind(it) != "codeBlock" {
                read(it, range.start, letters, out);
            }
        }
        if content(node).iter().any(is_text) {
            out.push(' ');
        }
    }
    let mut out = String::new();
    read(doc, 0, letters, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_list(node: &Value) -> bool {
    matches!(
        kind(node),
        "bulletList" | "orderedList" | "taskList" | "decisionList"
    )
}

/// The first line with letters. What is in a list or table of its own has rows of its own.
fn first_line(node: &Value, start: usize) -> Option<Range<usize>> {
    if content(node).iter().any(is_text) {
        return Some(start..start + length(node)).filter(|it| !it.is_empty());
    }
    let own = inside(node, start).filter(|(_, it)| !is_list(it) && kind(it) != "table");
    own.filter(|(range, _)| !range.is_empty())
        .find_map(|(range, it)| first_line(it, range.start))
}

/// The rows of the innermost table that has all of these letters, or the items of that list. Of a
/// table it is what stands in the column where they start. Empty when they are in neither. `coming` are the words whose work
/// item is made and whose link isn't in the text.
pub fn lines_around(
    doc: &Value,
    letters: &Range<usize>,
    coming: &[Words],
    site: &SiteUrl,
) -> Vec<Line> {
    let coming: Vec<_> = coming.iter().filter_map(|it| it.letters(doc)).collect();
    let (mut node, mut start, mut found) = (doc, 0, None);
    if letters.is_empty() {
        return Vec::new();
    }
    loop {
        if is_list(node) || kind(node) == "table" {
            found = Some((node, start));
        }
        let has_all =
            |range: &Range<usize>| range.start <= letters.start && letters.end <= range.end;
        match inside(node, start).find(|it| has_all(&it.0)) {
            Some((range, it)) => (node, start) = (it, range.start),
            None => break,
        }
    }
    let Some((node, start)) = found else {
        return Vec::new();
    };
    let parts = match kind(node) {
        "table" => cells(node, start, letters.start),
        // A list in a list of tasks stands beside its items.
        _ => {
            let items = inside(node, start).filter(|it| !is_list(it.1));
            items
                .map(|(range, it)| (range.clone(), it, vec![(range, it)]))
                .collect()
        }
    };
    let lines = parts.into_iter().filter_map(|(range, it, about)| {
        let line = first_line(it, range.start)?;
        Some(Line {
            words: Words::select(doc, line.clone())?,
            summary: on_one_line(doc, &line),
            has_item: about.iter().any(|it| has_item(it, &coming, site)),
        })
    });
    lines.collect()
}

/// Whether a row of a table or an item of a list has a work item, as a link or a macro. The items
/// of a list in it have their own.
fn has_item((range, node): &Placed, coming: &[Range<usize>], site: &SiteUrl) -> bool {
    let is_cell = matches!(kind(node), "tableCell" | "tableHeader");
    let is_in = |range: &Range<usize>| {
        let mut all = coming.iter();
        all.any(|it| it.start < range.end && range.start < it.end)
    };
    let mut parts = inside(node, range.start).filter(|it| is_cell || !is_list(it.1));
    if parts.any(|it| is_in(&it.0)) {
        return true;
    }
    let mut own = (*node).clone();
    if !is_cell && let Some(all) = own["content"].as_array_mut() {
        all.retain(|it| !is_list(it));
    }
    let is_one = |it: &Macro| {
        let key = it.params.text.get("key");
        it.key == "jira" && key.is_some_and(|key| !key.trim().is_empty())
    };
    in_text(&own).iter().any(|it| item_in(it, site).is_some()) || macros_in(&own).iter().any(is_one)
}

/// Something in a text, with where its letters are.
type Placed<'a> = (Range<usize>, &'a Value);
/// Where a line is, what it is, and what has to be free of work items for it.
type Part<'a> = (Range<usize>, &'a Value, Vec<Placed<'a>>);

/// The cells of a table in the column that has this letter, without the row of names, each with
/// every cell of the rows that it is in, also one from above that goes on there.
fn cells(table: &Value, start: usize, letter: usize) -> Vec<Part<'_>> {
    /// No table is wider, and a wrong number may not cost memory.
    const WIDEST: u64 = 1_000;
    let span = |cell: &Value, name: &str| {
        // Confluence makes fractions of whole numbers.
        let span = cell["attrs"][name].as_f64().unwrap_or(1.);
        (span as u64).clamp(1, WIDEST) as usize
    };
    // How many rows a cell from above still takes, for each column.
    let mut taken: Vec<usize> = Vec::new();
    let mut all = Vec::new();
    let mut wanted = None;
    let mut rows: Vec<Vec<Placed>> = vec![Vec::new(); content(table).len()];
    for (at, (range, row)) in inside(table, start).enumerate() {
        let is_names = content(row).iter().all(|it| kind(it) == "tableHeader");
        let mut column = 0;
        for (range, cell) in inside(row, range.start) {
            while taken.get(column).is_some_and(|it| *it > 0) {
                column += 1;
            }
            let columns = column..column + span(cell, "colspan");
            if taken.len() < columns.end {
                taken.resize(columns.end, 0);
            }
            taken[columns.clone()].fill(span(cell, "rowspan"));
            if range.contains(&letter) {
                wanted = Some(column);
            }
            column = columns.end;
            let tall = at..rows.len().min(at + span(cell, "rowspan"));
            for row in &mut rows[tall.clone()] {
                row.push((range.clone(), cell));
            }
            if !is_names {
                all.push((columns, range, cell, tall));
            }
        }
        taken.iter_mut().for_each(|it| *it = it.saturating_sub(1));
    }
    let Some(wanted) = wanted else {
        return Vec::new();
    };
    let all = all.into_iter().filter(|it| it.0.contains(&wanted));
    all.map(|(_, range, cell, tall)| (range, cell, rows[tall].concat()))
        .collect()
}

/// The text with a link to a work item right behind these words. Nothing comes in between, because a
/// letter more would make the places of other words uncertain. `None` when the words are gone.
fn with_link(doc: &Value, words: &Words, url: &str) -> Option<Value> {
    fn put(node: &mut Value, at: &mut usize, end: usize, card: &Value) -> bool {
        if kind(node) == "codeBlock" {
            return false;
        }
        let Some(all) = node.get_mut("content").and_then(Value::as_array_mut) else {
            return false;
        };
        for n in 0..all.len() {
            if !is_text(&all[n]) {
                if put(&mut all[n], at, end, card) {
                    return true;
                }
                continue;
            }
            let letters: Vec<char> = all[n]["text"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .collect();
            if !(*at < end && end <= *at + letters.len()) {
                *at += letters.len();
                continue;
            }
            let (before, after) = letters.split_at(end - *at);
            if !after.is_empty() {
                let mut rest = all[n].clone();
                rest["text"] = after.iter().collect::<String>().into();
                all[n]["text"] = before.iter().collect::<String>().into();
                all.insert(n + 1, rest);
            }
            all.insert(n + 1, card.clone());
            return true;
        }
        false
    }
    let end = words.letters(doc)?.end;
    let mut out = doc.clone();
    let card = json!({"type": "inlineCard", "attrs": {"url": url}});
    put(&mut out, &mut 0, end, &card).then_some(out)
}

fn has_link(doc: &Value, url: &str) -> bool {
    let is_it = |it: &InText| matches!(it, InText::Address { url: there, .. } if there == url);
    in_text(doc).iter().any(is_it)
}

// The link, while its work item waits for a key.

#[derive(Serialize, Deserialize)]
struct Waits {
    item: u64,
    key: String,
    /// Those that were made together go in one version of the page.
    batch: u64,
    #[serde(flatten)]
    from: FromPage,
}

/// A link that can go into its page.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct ItemLink {
    pub item: u64,
    pub key: String,
    #[serde(flatten)]
    pub from: FromPage,
}

fn waiting(db: &rusqlite::Connection) -> Result<Vec<Waits>, StoreError> {
    match read_setting(db, WAITING)?.filter(|it| !it.is_empty()) {
        Some(json) => serde_json::from_str(&json).map_err(|_| StoreError::Damaged),
        None => Ok(Vec::new()),
    }
}

impl Jira {
    /// Remembers which page gets a link to these work items, before they are made. All of them are
    /// from one page.
    pub fn link_later(&mut self, items: &[(u64, FromPage)]) -> Result<(), StoreError> {
        let Some((batch, _)) = items.first() else {
            return Ok(());
        };
        let change = self.change()?;
        let mut all = waiting(&change)?;
        all.extend(items.iter().map(|(item, from)| Waits {
            item: *item,
            key: new_key(*item),
            batch: *batch,
            from: from.clone(),
        }));
        save_waiting(&change, &all)?;
        Ok(change.commit()?)
    }

    /// The links whose work items Jira has. Those of one batch wait for each other, but not for one
    /// that Jira refused.
    pub fn links_ready(&self) -> Result<Vec<ItemLink>, StoreError> {
        let all = waiting(&self.db)?;
        if all.is_empty() {
            return Ok(Vec::new());
        }
        let coming: HashSet<u64> = self
            .edits()?
            .iter()
            .filter(|it| matches!(it.change, Change::Create(_)))
            .filter(|it| !matches!(it.state, EditState::Refused { .. }))
            .map(|it| it.item)
            .collect();
        let held = all.iter().filter(|it| coming.contains(&it.item));
        let held: HashSet<u64> = held.map(|it| it.batch).collect();
        let ready = all.into_iter();
        let ready = ready.filter(|it| !is_new(it.item) && !held.contains(&it.batch));
        let ready = ready.map(|it| ItemLink {
            item: it.item,
            key: it.key,
            from: it.from,
        });
        Ok(ready.collect())
    }

    /// The words of a page whose link waits here. Not those of a work item that someone discarded.
    pub fn words_waiting(&self, page: u64) -> Result<Vec<Words>, StoreError> {
        let all = waiting(&self.db)?
            .into_iter()
            .filter(|it| it.from.page == page);
        let all: Vec<Waits> = all.collect();
        if all.is_empty() {
            return Ok(Vec::new());
        }
        let made = self.edits()?.into_iter();
        let made = made.filter(|it| matches!(it.change, Change::Create(_)));
        let made: HashSet<u64> = made.map(|it| it.item).collect();
        let all = all.into_iter();
        let all = all.filter(|it| !is_new(it.item) || made.contains(&it.item));
        Ok(all.map(|it| it.from.words).collect())
    }

    /// The queue of Confluence has these now. Those whose work item someone discarded go too.
    pub fn forget_links(&mut self, items: &[u64]) -> Result<(), StoreError> {
        let made = self.edits()?.into_iter();
        let made = made.filter(|it| matches!(it.change, Change::Create(_)));
        let made: HashSet<u64> = made.map(|it| it.item).collect();
        let change = self.change()?;
        let mut all = waiting(&change)?;
        let before = all.len();
        // Read in the transaction, so one that became real in between has its real id here.
        all.retain(|it| !items.contains(&it.item) && (!is_new(it.item) || made.contains(&it.item)));
        if all.len() < before {
            save_waiting(&change, &all)?;
            change.commit()?;
        }
        Ok(())
    }
}

fn save_waiting(db: &rusqlite::Connection, all: &[Waits]) -> Result<(), StoreError> {
    let json = match all.is_empty() {
        true => String::new(),
        false => serde_json::to_string(all).map_err(|_| StoreError::Damaged)?,
    };
    set_setting(db, WAITING, &json)
}

// The link in the page.

/// One link of an edit.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Put {
    key: String,
    url: String,
    words: Words,
}

fn links_of(to: &Value) -> Vec<Put> {
    serde_json::from_value(to.clone()).unwrap_or_default()
}

impl WikiEdit {
    /// The addresses of the work items that this puts in a page.
    pub fn item_links(&self) -> Vec<String> {
        let all = match self.step == LINK_ITEMS {
            true => links_of(&self.data["to"]),
            false => Vec::new(),
        };
        all.into_iter().map(|it| it.url).collect()
    }
}

impl Store {
    /// The words of a page whose link is in the queue, also when Confluence refused it.
    pub fn words_to_link(&self, page: u64) -> Result<Vec<Words>, StoreError> {
        let all = self.edits()?.into_iter();
        let all = all.filter(|it| it.content == page && it.step == LINK_ITEMS);
        let all = all.flat_map(|it| links_of(&it.data["to"]));
        Ok(all.map(|it| it.words).collect())
    }

    /// Puts links to work items behind the words that they are from, in the published text. A draft
    /// isn't published by it, and follows. Asking for the same twice does nothing.
    pub fn link_items(
        &mut self,
        links: &[ItemLink],
        site: &SiteUrl,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        let mut pages: Vec<u64> = Vec::new();
        for it in links {
            if !pages.contains(&it.from.page) {
                pages.push(it.from.page);
            }
        }
        for page in pages {
            let there = rows::edits_of(&change, page)?;
            let there: Vec<String> = there.iter().flat_map(WikiEdit::item_links).collect();
            let all = links.iter().filter(|it| it.from.page == page);
            let all = all.map(|it| Put {
                url: format!("{site}/browse/{}", it.key),
                key: it.key.clone(),
                words: it.from.words.clone(),
            });
            let all: Vec<Put> = all.filter(|it| !there.contains(&it.url)).collect();
            if !all.is_empty() {
                add(&change, page, &all, now)?;
            }
        }
        Ok(change.commit()?)
    }

    /// The words of these are gone, so they stop by themselves and the others go on. `false` when
    /// someone took the edit back.
    fn split_links(
        &mut self,
        edit: &WikiEdit,
        (found, gone): (&[Put], &[Put]),
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        if rows::edit(&change, edit.id)?.is_none() {
            return Ok(false);
        }
        rows::set_data(&change, edit.id, &json!({"to": found}))?;
        add(&change, edit.content, gone, edit.made)?;
        change.commit()?;
        Ok(true)
    }
}

fn add(
    change: &rusqlite::Transaction,
    page: u64,
    all: &[Put],
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    // By the first of them, so that one never takes the place of another.
    rows::insert(
        change,
        page,
        (LINK_ITEMS, &all[0].key),
        &json!({"to": all}),
        now,
    )?;
    Ok(())
}

pub(super) struct LinkItems;

impl Step for LinkItems {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (page, text) = match to.look_at(edit.content)? {
            Place::Here(page, text) => (page, text),
            Place::Not(why) => return Ok(refuse(why)),
        };
        // The same request would publish a draft, or bring a page back from the archive.
        if page.status != Life::Current {
            return Ok(refuse(Why::NotAllowed));
        }
        let all: Vec<Put> =
            serde_json::from_value(edit.to().clone()).map_err(|_| StoreError::Damaged)?;
        let (mut doc, mut found, mut gone) = (text.doc.clone(), Vec::new(), Vec::new());
        for it in all {
            if has_link(&doc, &it.url) {
                found.push(it);
            } else if let Some(with) = with_link(&doc, &it.words, &it.url) {
                doc = with;
                found.push(it);
            } else {
                gone.push(it);
            }
        }
        if found.is_empty() {
            return Ok(refuse(Why::PlaceGone));
        }
        if !gone.is_empty() && !to.store.split_links(edit, (&found, &gone))? {
            return Ok(Next::Dropped);
        }
        if doc == text.doc {
            return Ok(Next::Done);
        }
        let number = text.version.map_or(1, |it| it.number + 1);
        let body = save_body(&page, &text.title, &doc, number, "");
        let path = place(page.kind, page.id).map_err(|_| super::Asked::Gone)?;
        to.store.saves_again(edit.id, &text)?;
        to.change(edit, Method::PUT, &path, &body)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Place::Here(_, text) = to.look_at(edit.content)? else {
            // It says why.
            return Ok(Arrived::No);
        };
        let mut all = links_of(edit.to()).into_iter();
        Ok(match all.any(|it| has_link(&text.doc, &it.url)) {
            true => Arrived::Yes,
            false => Arrived::NotYet,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // Right after a change, Confluence sometimes still gives the version before it.
        let is_soon = edit.last_try.is_some_and(|at| to.now() - at < BEHIND);
        if edit.may_have_arrived && is_soon && self.arrived(to, edit)? == Arrived::NotYet {
            return Ok(Next::Later(Duration::from_secs(2)));
        }
        // Comments that came in between get their place back, as after a publish.
        let mut edit = edit.clone();
        to.store.starts_tidying(&mut edit)?;
        match Publish.after(to, &edit)? {
            Next::Done => to.refresh(edit.content)?,
            next => return Ok(next),
        }
        Ok(Next::Done)
    }

    fn lay_text(&self, _: &str, to: &Value, on: &mut Text) {
        for it in links_of(to) {
            if !has_link(&on.doc, &it.url)
                && let Some(doc) = with_link(&on.doc, &it.words, &it.url)
            {
                on.doc = doc;
            }
        }
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

// The work items of a page.

/// How a page and a work item have to do with each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tie {
    OnPage,
    /// In a list of work items on the page.
    InList,
    /// The work item has a link to the page.
    LinksHere,
}

fn item_in(link: &InText, site: &SiteUrl) -> Option<String> {
    let InText::Address { url, .. } = link else {
        return None;
    };
    let url = match url.starts_with('/') && !url.starts_with("//") {
        true => format!("{site}{url}"),
        false => url.clone(),
    };
    match permalink::read(&url, site) {
        SiteLink::Item(key) => Some(key),
        _ => None,
    }
}

/// The macros and lists of work items in a text, from top to bottom.
pub fn macros_in(doc: &Value) -> Vec<Macro> {
    let mut all = Vec::new();
    // Without going into itself, because a text can be deeper than the stack.
    let mut left = vec![doc];
    while let Some(node) = left.pop() {
        let attrs = &node["attrs"];
        if matches!(
            kind(node),
            "extension" | "bodiedExtension" | "inlineExtension"
        ) {
            all.push(Macro::of(attrs));
        } else if attrs["datasource"].is_object() {
            all.extend(list_of(attrs["url"].as_str(), &attrs["datasource"]));
        }
        left.extend(content(node).iter().rev());
    }
    all.retain(super::macros::is_about_work);
    all
}

/// The work items of a page that are in the copy of Jira, each once: first those on the page, from
/// top to bottom. One that isn't in there says nothing, because this person may not see it. `lists`
/// is what became of [`macros_in`]. Call it outside the thread of the screen.
pub fn work_of(
    page: u64,
    doc: &Value,
    lists: &[Out],
    here: Here,
    site: &SiteUrl,
) -> Result<Vec<(u64, Tie)>, StoreError> {
    let mut all: Vec<(u64, Tie)> = Vec::new();
    let mut add = |id: u64, tie| {
        if !all.iter().any(|it| it.0 == id) {
            all.push((id, tie));
        }
    };
    for key in in_text(doc).iter().filter_map(|it| item_in(it, site)) {
        here.index
            .by_key(&key)
            .into_iter()
            .for_each(|it| add(it.id, Tie::OnPage));
    }
    for out in lists {
        match out {
            Out::Work(WorkAsked::One { key, .. }) => {
                let item = here.index.by_key(key);
                item.into_iter().for_each(|it| add(it.id, Tie::OnPage));
            }
            Out::Work(asked @ WorkAsked::List { .. }) => {
                if let Some(Work::Gadget { content, .. }) = asked.answer(here, site)?
                    && let Filled::Table { results, .. } = content.filled
                {
                    results.ids.iter().for_each(|it| add(*it, Tie::InList));
                }
            }
            _ => {}
        }
    }
    for id in here.store.items_with_page(page, site)? {
        if here.index.item(id).is_some() {
            add(id, Tie::LinksHere);
        }
    }
    Ok(all)
}

/// Whether a link to this page is anywhere in the fields of a work item.
fn leads_to(value: &Value, page: u64, site: &SiteUrl) -> bool {
    let is_it = |url: &Value| {
        let to = url.as_str().map(|it| permalink::read(it, site));
        matches!(to, Some(SiteLink::Content { id, .. }) if id == page)
    };
    match value {
        Value::Array(all) => all.iter().any(|it| leads_to(it, page, site)),
        Value::Object(all) => all.iter().any(|(name, it)| match &**name {
            "href" | "url" => is_it(it),
            _ => leads_to(it, page, site),
        }),
        _ => false,
    }
}

impl Jira {
    /// The work items that link to this page in a text, a comment or a web link, the newest change
    /// first. Of web links only those that Jirst fetched, which it does when someone opens the work
    /// item.
    fn items_with_page(&self, page: u64, site: &SiteUrl) -> Result<Vec<u64>, StoreError> {
        let mut found: Vec<(DateTime<Utc>, u64)> = Vec::new();
        // ponytail: it goes through all work items, on another thread and only for an open panel.
        // An index of links, as the pages have, is the next step.
        let sql = "SELECT id FROM work_item WHERE instr(fields, ?1)
                   UNION SELECT item FROM web_link WHERE instr(link, ?1)";
        let ids: Vec<u64> = {
            let mut query = self.db.prepare_cached(sql)?;
            let ids =
                query.query_map([page.to_string()], |row| Ok(row.get::<_, i64>(0)? as u64))?;
            ids.collect::<rusqlite::Result<_>>()?
        };
        let waits = self.edits()?.into_iter().filter_map(|it| match it.change {
            Change::WebLink { .. } => Some(it.item),
            _ => None,
        });
        let ids: HashSet<u64> = ids.into_iter().chain(waits).collect();
        for id in ids {
            let item: Option<WorkItem> = match self.key_of(id)? {
                Some(key) => self.work_item(&key)?,
                None => None,
            };
            let Some(item) = item else { continue };
            let is_web = || -> Result<bool, StoreError> {
                let all = self.web_links(id)?;
                Ok(all
                    .iter()
                    .any(|it| leads_to(&json!({"url": it.url}), page, site)))
            };
            if leads_to(&item.fields, page, site) || is_web()? {
                found.push((item.updated, id));
            }
        }
        found.sort_by(|a, b| b.cmp(a));
        Ok(found.into_iter().map(|it| it.1).collect())
    }
}
