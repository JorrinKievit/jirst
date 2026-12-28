//! Pages out of files: first all of them as drafts that are only here, and then, when someone wants
//! that, their publish. Nothing of an import that can't be stored is there.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};

use super::{
    FileBytes, FileError, MakeAs, NotNow, Spot,
    new_drafts::{LONGEST_TITLE, new_row, put_draft},
};
use crate::{
    edits::{new_ids, waiting_id},
    store::StoreError,
    wiki::{
        Access, Allowed, Content, Principal, Restrictions, Store, Text,
        import::Imported,
        layers::nothing,
        store::{read_space, real_id},
    },
};

/// Where imported pages go, and as what.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportTo {
    pub space: u64,
    /// Below the overview without one.
    pub parent: Option<u64>,
    /// The title of a new page that all of them go below.
    pub group: Option<String>,
    /// Otherwise they are drafts.
    pub publish: bool,
    /// The account of this person, when nobody else may see them. Confluence has to agree to that
    /// before anything is published.
    pub only: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct ImportDone {
    /// The page to open: the one above them, or else the first.
    pub first: u64,
    /// How many came out of the files.
    pub count: usize,
    /// Why some of them stay drafts, although they had to be published. Also when the copy couldn't
    /// be written any more, because the drafts are there by then.
    pub drafts: Option<String>,
}

/// One page, with its title and pictures as they are here.
struct Ready {
    title: String,
    text: Text,
    /// Its place in the list, which is after that.
    above: Option<usize>,
}

impl Store {
    /// What these pages are called in a space, where a title can be only once. A draft counts too,
    /// so that importing something twice shows.
    pub fn free_titles(&self, space: u64, titles: &[String]) -> Result<Vec<String>, StoreError> {
        let space = real_id(&self.db, space)?;
        let sql = "SELECT title FROM content WHERE space = ?1 AND kind = 'page'
                       AND status <> 'trashed'";
        let mut query = self.db.prepare_cached(sql)?;
        let there = query.query_map([space as i64], |row| row.get::<_, String>(0))?;
        let mut taken = HashSet::new();
        for title in there {
            taken.insert(title?.trim().to_lowercase());
        }
        // The last number of each. A site can have one title on all of its pages.
        let mut last = HashMap::new();
        let free = |title: &String| {
            let whole = match title.trim() {
                "" => "Untitled",
                title => title,
            };
            let mut free: String = whole.chars().take(LONGEST_TITLE).collect();
            let number = last.entry(free.trim().to_lowercase()).or_insert(1);
            while !taken.insert(free.trim().to_lowercase()) {
                *number += 1;
                let end = format!(" ({number})");
                let start = whole.chars().take(LONGEST_TITLE - end.len());
                free = start.collect::<String>().trim_end().to_string() + &end;
            }
            free
        };
        Ok(titles.iter().map(free).collect())
    }

    /// Stores these pages with their pictures, and publishes them when that was asked. Writes many
    /// files, so not for the thread of the screen.
    pub fn import(
        &mut self,
        pages: Vec<Imported>,
        to: &ImportTo,
        now: DateTime<Utc>,
    ) -> Result<Result<ImportDone, NotNow>, FileError> {
        let mut titles: Vec<String> = to.group.iter().cloned().collect();
        titles_of(&pages, &mut titles);
        let mut titles = self.free_titles(to.space, &titles)?.into_iter();
        let mut all = Vec::new();
        let top = to.group.as_ref().map(|_| {
            all.push(Ready {
                title: titles.next().unwrap_or_default(),
                text: nothing(),
                above: None,
            });
            0
        });
        self.make_ready(pages, top, &mut titles, &mut all, now)?;
        let count = all.len() - usize::from(top.is_some());
        let ids = match self.put_drafts(&all, to, now)? {
            Ok(ids) => ids,
            Err(why) => return Ok(Err(why)),
        };
        let Some(first) = ids.first().copied() else {
            return Ok(Err(NotNow::Nothing));
        };
        let drafts = match to.publish {
            true => self.publish_drafts(&all, &ids, to, now),
            false => None,
        };
        Ok(Ok(ImportDone {
            first,
            count,
            drafts,
        }))
    }

    /// Keeps the pictures of these and of what is below them.
    fn make_ready(
        &mut self,
        pages: Vec<Imported>,
        above: Option<usize>,
        titles: &mut impl Iterator<Item = String>,
        all: &mut Vec<Ready>,
        now: DateTime<Utc>,
    ) -> Result<(), FileError> {
        for page in pages {
            let mut marks = HashMap::new();
            for (name, bytes) in &page.files {
                let mark = self.keep_file(name, FileBytes::Here(bytes), now)?;
                marks.insert(name.clone(), waiting_id(&mark));
            }
            let mut doc = page.doc;
            new_ids(&mut doc, &mut |id, _| marks.get(id).cloned());
            let title = titles.next().unwrap_or_default();
            all.push(Ready {
                text: Text {
                    title: title.clone(),
                    doc,
                    version: None,
                },
                title,
                above,
            });
            let at = all.len() - 1;
            self.make_ready(page.children, Some(at), titles, all, now)?;
        }
        Ok(())
    }

    /// All of them or none.
    fn put_drafts(
        &mut self,
        all: &[Ready],
        to: &ImportTo,
        now: DateTime<Utc>,
    ) -> Result<Result<Vec<u64>, NotNow>, StoreError> {
        let change = self.change()?;
        let space = real_id(&change, to.space)?;
        let Some(home) = read_space(&change, space)?.map(|it| it.home) else {
            return Ok(Err(NotNow::NoPlace));
        };
        let parent = to.parent.map(|it| real_id(&change, it)).transpose()?;
        let mut ids: Vec<u64> = Vec::new();
        // The last place below each parent. The ids say nothing about the order.
        let mut last: HashMap<Option<u64>, i64> = HashMap::new();
        for it in all {
            let spot = Spot {
                make: MakeAs::Page,
                space,
                parent: it.above.map(|at| ids[at]).or(parent).or(home),
            };
            let place = match last.get(&spot.parent) {
                Some(place) => place + 1,
                None => last_place(&change, spot.parent)?.saturating_add(1),
            };
            last.insert(spot.parent, place);
            let row = Content {
                position: Some(place),
                ..new_row(&spot, &it.title, now)
            };
            let text = Text {
                title: it.title.clone(),
                ..it.text.clone()
            };
            put_draft(&change, &row, text, now)?;
            ids.push(row.id);
        }
        change.commit()?;
        Ok(Ok(ids))
    }

    /// The first reason why one of them can't go. What is below that one stays a draft too, and
    /// everything after it when the copy can't be written.
    fn publish_drafts(
        &mut self,
        all: &[Ready],
        ids: &[u64],
        to: &ImportTo,
        now: DateTime<Utc>,
    ) -> Option<String> {
        let mut stays = HashSet::new();
        let mut first = None;
        for (at, (it, id)) in all.iter().zip(ids).enumerate() {
            if it.above.is_some_and(|above| stays.contains(&above)) {
                stays.insert(at);
                continue;
            }
            let only = to.only.as_ref().filter(|_| it.above.is_none());
            match self.publish_draft(*id, only, now) {
                Ok(Ok(())) => {}
                Ok(Err(why)) => {
                    stays.insert(at);
                    first.get_or_insert(why.to_string());
                }
                // Each of the others could take as long to fail.
                Err(error) => {
                    first.get_or_insert(error.to_string());
                    break;
                }
            }
        }
        first
    }

    fn publish_draft(
        &mut self,
        id: u64,
        only: Option<&String>,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        // What is below it can only be seen by who sees this one.
        if let Some(me) = only {
            let only = Restrictions {
                access: Access::Nothing,
                all: vec![Allowed {
                    who: Principal::Person(me.clone()),
                    may_edit: true,
                }],
            };
            let both = (&Restrictions::default(), &only);
            if let Err(why) = self.restrict(id, both, me, false, now)? {
                return Ok(Err(why));
            }
        }
        match self.draft_place(id)? {
            Some(place) => Ok(self.create(id, &place.spot, "", now)?.map(drop)),
            None => Ok(Err(NotNow::NoPlace)),
        }
    }

    /// Whether every one of these pages has its text here, and which ones don't.
    pub fn without_text(&self, pages: &[u64]) -> Result<Vec<u64>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT 1 FROM text WHERE content = ?1")?;
        let mut all = Vec::new();
        for id in pages {
            if !query.exists(params![*id as i64])? {
                all.push(*id);
            }
        }
        Ok(all)
    }
}

fn last_place(db: &Connection, parent: Option<u64>) -> Result<i64, StoreError> {
    let sql = "SELECT max(position) FROM content WHERE parent IS ?1";
    let mut query = db.prepare_cached(sql)?;
    let last = query.query_row([parent.map(|it| it as i64)], |row| row.get(0));
    Ok(last.map(|it: Option<i64>| it.unwrap_or(0))?)
}

/// In the order in which they are made.
pub fn titles_of(pages: &[Imported], out: &mut Vec<String>) {
    for page in pages {
        out.push(page.title.clone());
        titles_of(&page.children, out);
    }
}
