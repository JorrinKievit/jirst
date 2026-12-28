//! A page, live doc or blog post that is only here: where it starts, where it goes, and how it goes
//! away. It is a row in the copy with a temporary id and one layer, and no edit until
//! [`Store::create`].

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use super::{CREATE, MAKE, MakeAs, NotNow, PUBLISH, Spot, WikiEdit};
use crate::{
    edits::{is_new, new_id},
    search::fold,
    store::StoreError,
    wiki::{
        Content, Extras, Kind, Layer, LayerKind, Life, Limits, Node, Space, Store, Text,
        layers::nothing,
        store::{
            edits as rows, layers, put_content, put_layers, read_content, read_space, real_id,
        },
    },
};

/// Where a draft goes that is only here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub spot: Spot,
    /// What it was started below isn't in the tree of its space any more, so it goes below the
    /// overview.
    pub is_lost: bool,
    /// The same of a blog post, which goes there only when it is a page again.
    pub is_gone: bool,
}

/// A draft that was thrown away, for [`Store::bring_back`].
pub struct Thrown {
    row: Content,
    text: Text,
    changed: DateTime<Utc>,
    /// What waited around it, such as its files and who may see it. A file that moves here is a
    /// change of the page that has it.
    around: Vec<WikiEdit>,
    /// What was directly below it.
    children: Vec<u64>,
}

impl Thrown {
    pub fn space(&self) -> u64 {
        self.row.space
    }

    pub fn title(&self) -> &str {
        &self.text.title
    }
}

/// What became of a draft that someone left, see [`Store::leave_draft`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
    Stays,
    /// There was nothing in it.
    Dropped,
    /// It is a live doc, and those go to Confluence by themselves.
    Made,
    /// The same, but it can't go there, and this says why.
    Waits(String),
}

/// Longer than Confluence takes.
pub(super) const LONGEST_TITLE: usize = 255;

impl MakeAs {
    pub fn of(kind: Kind, live: bool) -> Option<MakeAs> {
        match kind {
            Kind::Page if live => Some(MakeAs::LiveDoc),
            Kind::Page => Some(MakeAs::Page),
            Kind::Blog => Some(MakeAs::BlogPost),
            _ => None,
        }
    }
}

impl Space {
    /// Whether this person may make something in it. Also when Jirst doesn't know yet, and then
    /// Confluence can refuse it.
    pub fn may_make(&self, kind: Kind) -> bool {
        let what = match kind {
            Kind::Blog => "create blogpost",
            // It has no word for the others.
            _ => "create page",
        };
        let all = self.operations.as_ref();
        !self.archived && all.is_none_or(|it| it.iter().any(|it| it == what))
    }
}

impl Content {
    /// The same for a page below it.
    pub fn may_make_below(&self) -> bool {
        let is_there = matches!(self.status, Life::Current | Life::Draft);
        let all = self.operations.as_ref().filter(|_| !is_new(self.id));
        // About a page, "create page" is only called "create", see `calls::operations_in`.
        let is_it = |it: &String| it == "create page" || self.kind == Kind::Page && it == "create";
        let may = all.is_none_or(|it| it.iter().any(is_it));
        self.kind != Kind::Blog && is_there && may
    }
}

impl Store {
    /// Starts a page that is only here, with an empty text, and gives its temporary id.
    pub fn start_draft(
        &mut self,
        spot: &Spot,
        title: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let change = self.change()?;
        let space = real_id(&change, spot.space)?;
        let Some(home) = read_space(&change, space)?.map(|it| it.home) else {
            return Ok(Err(NotNow::NoPlace));
        };
        let (kind, _) = spot.make.kind();
        let parent = spot.parent.map(|it| real_id(&change, it)).transpose()?;
        let parent = parent.or(home).filter(|_| kind == Kind::Page);
        let row = new_row(
            &Spot {
                space,
                parent,
                ..*spot
            },
            title,
            now,
        );
        let text = Text {
            title: row.title.clone(),
            ..nothing()
        };
        put_draft(&change, &row, text, now)?;
        change.commit()?;
        Ok(Ok(row.id))
    }

    /// Where a draft goes that is only here. `None` for everything else, and while Jirst makes it in
    /// Confluence.
    pub fn draft_place(&self, id: u64) -> Result<Option<Place>, StoreError> {
        let id = real_id(&self.db, id)?;
        let Some(row) = self.content(id)?.filter(|it| is_new(it.id)) else {
            return Ok(None);
        };
        if self.is_being_made(id)? {
            return Ok(None);
        }
        let Some(make) = MakeAs::of(row.kind, row.live) else {
            return Ok(None);
        };
        let is_gone = match row.parent {
            // Until everything is here, one that is missing can still come.
            Some(parent) if self.is_copied()? => match self.content(parent)? {
                Some(it) => {
                    let is_out = matches!(it.status, Life::Archived | Life::Trashed);
                    is_out || it.space != row.space || self.leaving()?.contains_key(&parent)
                }
                None => true,
            },
            _ => false,
        };
        let home = self.space(row.space)?.and_then(|it| it.home);
        let spot = Spot {
            make,
            space: row.space,
            parent: if is_gone { home } else { row.parent },
        };
        Ok(Some(Place {
            spot,
            // That one was never going there.
            is_lost: is_gone && make != MakeAs::BlogPost,
            is_gone,
        }))
    }

    /// "Publish as": makes a page that is only here a live doc or a blog post, or a page again. It
    /// keeps what it was started below, for when it is a page again.
    pub fn draft_becomes(
        &mut self,
        id: u64,
        make: MakeAs,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let id = real_id(&change, id)?;
        let Some(mut row) = read_content(&change, id)?.filter(|_| is_new(id)) else {
            return Ok(Err(NotNow::HasPlace));
        };
        let edits = rows::edits_of(&change, id)?;
        if edits.iter().any(|it| it.step == CREATE && it.is_going()) {
            return Ok(Err(NotNow::OnItsWay));
        }
        (row.kind, row.live) = make.kind();
        if row.kind == Kind::Blog && !children(&change, id)?.is_empty() {
            return Ok(Err(NotNow::HasBelow));
        }
        put_content(&change, &row)?;
        change.commit()?;
        Ok(Ok(()))
    }

    /// Whether Jirst is making it in Confluence. `false` when that was refused.
    pub(in crate::wiki) fn is_being_made(&self, id: u64) -> Result<bool, StoreError> {
        let all = rows::edits_of(&self.db, id)?;
        Ok(all.iter().any(|it| it.step == CREATE && it.is_going()))
    }

    /// Puts the drafts of a space that lost what they were below under its overview, as
    /// [`Store::draft_place`] says.
    pub(in crate::wiki) fn catch_drafts(
        &self,
        space: u64,
        nodes: &mut [Node],
    ) -> Result<(), StoreError> {
        let here: HashSet<u64> = nodes.iter().map(|it| it.id).collect();
        let is_lost = |it: &Node| is_new(it.id) && it.parent.is_some_and(|it| !here.contains(&it));
        if !nodes.iter().any(is_lost) || !self.is_copied()? {
            return Ok(());
        }
        let home = self.space(space)?.and_then(|it| it.home);
        for node in nodes.iter_mut().filter(|it| is_lost(it)) {
            node.parent = home;
        }
        Ok(())
    }

    /// Takes away a draft that is only here and has nothing in it: no title, no text and nothing
    /// around or below it. `false` when it stays.
    pub fn drop_if_empty(&mut self, id: u64) -> Result<bool, StoreError> {
        let change = self.change()?;
        let id = real_id(&change, id)?;
        if !is_new(id) || read_content(&change, id)?.is_none() {
            return Ok(false);
        }
        let is_empty = |it: &Layer| it.text.title.trim().is_empty() && is_blank(&it.text.doc);
        let has_more = !layers(&change, id)?.iter().all(is_empty)
            || !rows::all_of(&change, id)?.is_empty()
            || !children(&change, id)?.is_empty();
        if has_more {
            return Ok(false);
        }
        put_layers(&change, id, &[])?;
        crate::wiki::store::drop_new(&change, id)?;
        change.commit()?;
        Ok(true)
    }

    /// Someone goes on with something else. An empty draft goes away, and a live doc goes to
    /// Confluence, because it has no "Publish". One that Confluence refused waits for someone.
    pub fn leave_draft(&mut self, id: u64, now: DateTime<Utc>) -> Result<Left, StoreError> {
        let Some(Place { spot, .. }) = self.draft_place(id)? else {
            return Ok(Left::Stays);
        };
        if self.drop_if_empty(id)? {
            return Ok(Left::Dropped);
        }
        let edits = rows::edits_of(&self.db, real_id(&self.db, id)?)?;
        if spot.make != MakeAs::LiveDoc || edits.iter().any(|it| it.step == CREATE) {
            return Ok(Left::Stays);
        }
        let top = self.layers(id)?.pop();
        let title = top.map(|it| it.text.title).unwrap_or_default();
        if let Some(why) = self.why_not_there(id, &title, &spot)? {
            return Ok(Left::Waits(why));
        }
        Ok(match self.create(id, &spot, "", now)? {
            Ok(_) => Left::Made,
            Err(why) => Left::Waits(why.to_string()),
        })
    }

    /// Why a draft with this title can't be published there, by the copy. Confluence has the last
    /// word.
    pub fn why_not_there(
        &self,
        id: u64,
        title: &str,
        spot: &Spot,
    ) -> Result<Option<String>, StoreError> {
        let (kind, live) = spot.make.kind();
        let what = match kind {
            Kind::Blog => "blog post",
            _ if live => "live doc",
            _ => "page",
        };
        match title.trim().chars().count() {
            0 => return Ok(Some(format!("Give this {what} a title first"))),
            count if count > LONGEST_TITLE => {
                return Ok(Some("A title has at most 255 characters".into()));
            }
            _ => {}
        }
        let Some(space) = self.space(spot.space)? else {
            return Ok(Some(NotNow::NoPlace.to_string()));
        };
        if !space.may_make(kind) {
            return Ok(Some(format!("You can't make a {what} in {}", space.name)));
        }
        if kind == Kind::Blog {
            if !children(&self.db, real_id(&self.db, id)?)?.is_empty() {
                return Ok(Some(NotNow::HasBelow.to_string()));
            }
        } else if let Some(parent) = spot.parent
            && let Some(parent) = self.content(parent)?
        {
            let title = match parent.title.trim() {
                "" => "Untitled",
                title => title,
            };
            if self.draft_place(parent.id)?.is_some() {
                let why = format!("Publish {title} first, or choose another place");
                return Ok(Some(why));
            }
            if !parent.may_make_below() {
                return Ok(Some(format!("You can't make a {what} below {title}")));
            }
        }
        let taken = self.title_taken((kind, space.id), title, id)?;
        Ok(taken.map(|_| title_taken_text(kind, &space.name)))
    }

    /// Throws away a page that is only here, and gives what [`Store::bring_back`] needs. A page that
    /// Confluence has is for [`Store::delete_draft`].
    pub fn throw_draft(
        &mut self,
        id: u64,
        now: DateTime<Utc>,
    ) -> Result<Result<Thrown, NotNow>, StoreError> {
        let id = real_id(&self.db, id)?;
        let row = read_content(&self.db, id)?.filter(|_| is_new(id));
        let top = layers(&self.db, id)?.pop();
        let (Some(row), Some(top)) = (row, top) else {
            // It went to Confluence meanwhile, or it is gone.
            return Ok(Err(NotNow::Nothing));
        };
        let around = rows::all_of(&self.db, id)?.into_iter();
        let around = around.filter(|it| ![CREATE, PUBLISH, MAKE].contains(&&*it.step));
        let thrown = Thrown {
            row,
            text: top.text,
            changed: top.changed,
            around: around.collect(),
            children: children(&self.db, id)?,
        };
        Ok(self.delete_draft(id, now)?.map(|_| thrown))
    }

    /// "Undo" of that. It is a draft again, also when it waited to be published.
    pub fn bring_back(&mut self, thrown: Thrown, now: DateTime<Utc>) -> Result<(), StoreError> {
        let change = self.change()?;
        let id = thrown.row.id;
        let mut row = thrown.row;
        // It can be made meanwhile, with another id.
        row.parent = row.parent.map(|it| real_id(&change, it)).transpose()?;
        put_draft(&change, &row, thrown.text, thrown.changed)?;
        for it in &thrown.around {
            rows::insert(&change, it.content, (&it.step, &it.about), &it.data, now)?;
        }
        // Not what someone moved since.
        let sql = "UPDATE content SET parent = ?2 WHERE id = ?1 AND parent IS ?3";
        let was = row.parent.map(|it| it as i64);
        for child in thrown.children {
            let child = real_id(&change, child)? as i64;
            change.execute(sql, params![child, id as i64, was])?;
        }
        Ok(change.commit()?)
    }

    /// A page with this title that isn't in Confluence yet, so that a link to it doesn't start
    /// another one. Titles are the same here as in [`Store::find_title`].
    pub fn started(&self, space: u64, title: &str) -> Result<Option<u64>, StoreError> {
        let title = fold(title.trim());
        let sql = "SELECT id, title FROM content WHERE space = ?1 AND kind = 'page'
                       AND status = 'draft' ORDER BY id";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([space as i64])?;
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)? as u64;
            if is_new(id) && fold(row.get::<_, String>(1)?.trim()) == title {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// Another page or blog post in the space with this title, by the copy. Titles are the same
    /// whatever their capitals, but not without their accents. One that waits to be made counts, and
    /// a draft doesn't.
    // ponytail: reads every title of the space, some 10 ms for 20,000, so ask in the background.
    pub fn title_taken(
        &self,
        (kind, space): (Kind, u64),
        title: &str,
        except: u64,
    ) -> Result<Option<u64>, StoreError> {
        let all = [(kind, title.to_string())];
        Ok(self.first_taken(space, &all, except)?.map(|it| it.1))
    }

    /// The first of these that is taken, and by what. Reads the titles once for all of them.
    pub fn first_taken(
        &self,
        space: u64,
        titles: &[(Kind, String)],
        except: u64,
    ) -> Result<Option<(usize, u64)>, StoreError> {
        let except = real_id(&self.db, except)?;
        let sql = format!(
            "SELECT id, title FROM content AS it WHERE space = ?1 AND kind = ?2 AND id <> ?3
                 AND (status IN ('current', 'archived') OR status = 'draft' AND EXISTS
                     (SELECT 1 FROM edit WHERE content = it.id AND {IS_MADE}))
             ORDER BY id"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let mut there: HashMap<(&str, String), u64> = HashMap::new();
        let kinds: HashSet<&str> = titles.iter().map(|it| it.0.name()).collect();
        for kind in kinds {
            let mut rows = query.query(params![space as i64, kind, except as i64])?;
            while let Some(row) = rows.next()? {
                let title = row.get::<_, String>(1)?.trim().to_lowercase();
                there
                    .entry((kind, title))
                    .or_insert(row.get::<_, i64>(0)? as u64);
            }
        }
        Ok(titles.iter().enumerate().find_map(|(at, (kind, title))| {
            let title = title.trim().to_lowercase();
            let taken = there.get(&(kind.name(), title.clone()));
            taken.filter(|_| !title.is_empty()).map(|id| (at, *id))
        }))
    }
}

/// It is on its way. One that Confluence refused is a draft again.
const IS_MADE: &str = "step = 'create' AND state IN ('waiting', 'sending', 'asks')";

/// For a title that another page or blog post in this space has.
pub fn title_taken_text(kind: Kind, space: &str) -> String {
    let what = match kind {
        Kind::Blog => "blog post",
        _ => "page",
    };
    format!("There is a {what} with this title already in {space}")
}

/// The row of a page that is only here, exactly there.
pub(super) fn new_row(spot: &Spot, title: &str, now: DateTime<Utc>) -> Content {
    let (kind, live) = spot.make.kind();
    Content {
        id: new_id(),
        kind,
        space: spot.space,
        parent: spot.parent,
        position: None,
        title: title.trim().into(),
        status: Life::Draft,
        version: None,
        live,
        made: Some(now),
        made_by: None,
        owner: None,
        changed_by: None,
        // Confluence has nothing around it, so what waits shows.
        extras: Some(Extras {
            liked: Some(false),
            wide: Some(false),
            ..Extras::default()
        }),
        limits: Some(Limits::default()),
        contributed: None,
        operations: None,
    }
}

pub(super) fn put_draft(
    change: &Transaction,
    row: &Content,
    text: Text,
    changed: DateTime<Utc>,
) -> Result<(), StoreError> {
    put_content(change, row)?;
    let layer = Layer {
        content: row.id,
        kind: LayerKind::Draft,
        on: None,
        text,
        changed,
    };
    put_layers(change, row.id, &[layer])
}

pub(super) fn children(db: &Connection, id: u64) -> Result<Vec<u64>, StoreError> {
    let mut query = db.prepare_cached("SELECT id FROM content WHERE parent = ?1 ORDER BY id")?;
    let all = query.query_map([id as i64], |row| Ok(row.get::<_, i64>(0)? as u64))?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

/// Confluence gets a draft without its title when something goes before its text, such as who may see
/// it. Here it has the one that waits.
pub(in crate::wiki) fn name_draft(
    db: &Connection,
    (id, status): (u64, Life),
    title: &mut String,
) -> Result<(), StoreError> {
    if status == Life::Draft
        && title.trim().is_empty()
        && let Some(own) = own_title(db, id)?
    {
        *title = own.trim().into();
    }
    Ok(())
}

fn own_title(db: &Connection, id: u64) -> Result<Option<String>, StoreError> {
    let sql = "SELECT title FROM layer WHERE content = ?1 ORDER BY place DESC LIMIT 1";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([id as i64], |row| row.get(0)).optional()?)
}

/// The tree shows a new page with the title that its draft has.
pub(in crate::wiki) fn name_new(change: &Transaction, id: u64) -> Result<(), StoreError> {
    let sql = format!(
        "UPDATE content SET title = ?2 WHERE id = ?1
             AND NOT EXISTS (SELECT 1 FROM edit WHERE content = ?1 AND {IS_MADE})"
    );
    if let Some(title) = own_title(change, id)? {
        change.execute(&sql, params![id as i64, title.trim()])?;
    }
    Ok(())
}

/// Whether a text is only empty lines.
fn is_blank(doc: &Value) -> bool {
    let says_nothing = |it: &Value| match it["type"].as_str() {
        Some("text") => it["text"].as_str().is_some_and(|it| it.trim().is_empty()),
        kind => kind == Some("hardBreak"),
    };
    let is_empty = |it: &Value| {
        let content = it["content"].as_array();
        it["type"] == "paragraph" && content.is_none_or(|it| it.iter().all(says_nothing))
    };
    doc["content"]
        .as_array()
        .is_none_or(|it| it.iter().all(is_empty))
}
