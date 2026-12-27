//! A page, live doc or blog post that Confluence doesn't have yet.
//!
//! When its text is all there is, one request makes it. Otherwise there is a draft first, and what
//! waits behind this edit goes to that: the files, and then the text with the publish. A live doc
//! can't be a draft in Confluence, so that is there with only its title for a moment.

#[cfg(test)]
mod tests;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;

use super::{
    Arrived, CREATE, MAKE, Next, NotNow, PUBLISH, Step, Why, WikiEdit, WikiState, is_made_of,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Extras, Kind, Life, Limits, Store, Text, Version,
        calls::pages,
        layers::nothing,
        publish::{is_refusal, publish, sent_as_first, start_first},
        store::{
            edits::{self as rows, progress, set_progress, set_state, trying},
            layers, put_content, put_layers, read_content, read_space, real_id, take_real_id,
        },
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MakeAs {
    Page,
    LiveDoc,
    BlogPost,
}

impl MakeAs {
    /// And whether it is a live doc.
    pub fn kind(self) -> (Kind, bool) {
        match self {
            MakeAs::Page => (Kind::Page, false),
            MakeAs::LiveDoc => (Kind::Page, true),
            MakeAs::BlogPost => (Kind::Blog, false),
        }
    }
}

/// Where a new page goes, and as what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub make: MakeAs,
    pub space: u64,
    /// Can be one that Confluence doesn't have yet either. Below the home page without one. A blog
    /// post has none.
    pub parent: Option<u64>,
}

/// What went out, to find it back without an answer.
#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// `None` for a draft, which nobody can find back.
    sent: Option<Text>,
    /// When the newest page of that space was made before that, by the clock of the site.
    since: Option<DateTime<Utc>>,
}

pub(super) struct Create;

impl Step for Create {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(new) = to.store.new_page(edit)? else {
            return Ok(super::refuse(Why::NoPlace));
        };
        let NewPage { row, text, publish } = &new;
        if let Some(above) = row.parent
            && to.is_unpublished(above)?
        {
            // Someone can have published it here while Jirst looked. Then this one waits for that.
            let edits = rows::edits_of(&to.store.db, above)?;
            if edits.iter().any(|it| [PUBLISH, MAKE].contains(&&*it.step)) {
                return Ok(Next::Later(std::time::Duration::from_secs(1)));
            }
            return Ok(super::refuse(Why::AboveIsNew));
        }
        // An earlier request can still arrive, so this one is the same.
        let old = to.store.create_progress(edit.id)?;
        let old = (edit.may_have_arrived && old.sent.is_some()).then_some(old);
        let sent = old.as_ref().and_then(|it| it.sent.clone());
        let title = sent.as_ref().unwrap_or(text).title.clone();
        if let Some(why) = to.title_taken(row, &title, &[])? {
            if let Some(old) = &old
                && to.find_made(edit, row, old)?
            {
                return Ok(Next::Done);
            }
            if let Some(publish) = publish {
                to.store.forget_sent(*publish)?;
            }
            return Ok(super::refuse(why));
        }
        let first = match (publish, row.live) {
            _ if sent.is_some() => sent,
            (Some(_), _) => Some(text.clone()),
            (None, true) => Some(Text {
                title: text.title.clone(),
                ..empty()
            }),
            (None, false) => None,
        };
        let (kind, space) = (row.kind, row.space);
        let since = match old {
            Some(old) => old.since,
            None => {
                let newest = to.ask(|client| pages::newest_made(client, kind, space))?;
                newest.items.iter().filter_map(|it| it.made).max()
            }
        };
        let progress = Progress {
            sent: first.clone(),
            since,
        };
        to.store.set_create_progress(edit.id, &progress)?;
        if !to.store.start_making(edit, &new, to.now())? {
            // It got another text or place just now, so this one looks again.
            return Ok(Next::Later(std::time::Duration::from_secs(1)));
        }
        let (path, body) = pages::make(row, first.as_ref()).map_err(|_| no_text())?;
        let answer = match to.write(edit, Method::POST, &path, &body) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Ok(Next::Dropped),
            Err(halt) => return to.not_made(edit, &new, &progress, halt),
        };
        let made = pages::read_made(kind, &answer).ok_or_else(no_text)?;
        let version = made.version.ok_or_else(no_text)?;
        to.take_made_page(edit, &made, first.as_ref(), version)?;
        Ok(Next::Done)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let progress = to.store.create_progress(edit.id)?;
        if progress.sent.is_none() {
            // An empty draft stays on the site when it did arrive. No request finds it.
            return Ok(Arrived::No);
        }
        let Some(new) = to.store.new_page(edit)? else {
            return Ok(Arrived::No);
        };
        Ok(match to.find_made(edit, &new.row, &progress)? {
            true => Arrived::Yes,
            false => Arrived::NotYet,
        })
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        // The publish behind it gets the page.
        Ok(Next::Done)
    }
}

fn no_text() -> Asked {
    Asked::Unexpected("a new page without an id or a version".into())
}

/// What Confluence makes of a page without a text.
fn empty() -> Text {
    Text {
        doc: json!({"type": "doc", "version": 1, "content": [{"type": "paragraph"}]}),
        ..nothing()
    }
}

/// What there is to make.
#[derive(PartialEq)]
struct NewPage {
    row: Content,
    /// Of the first publish.
    text: Text,
    /// The edit of that publish, when it can go in the same request.
    publish: Option<i64>,
}

impl WikiSyncer {
    /// Whether a page is only here, or a draft in Confluence.
    fn is_unpublished(&mut self, id: u64) -> Result<bool, Halt> {
        if is_new(id) {
            return Ok(true);
        }
        let is_draft = |it: &Content| it.status == Life::Draft;
        if !self.store.content(id)?.as_ref().is_some_and(is_draft) {
            return Ok(false);
        }
        // Someone can have published it in the browser.
        Ok(self.look_anywhere(id)?.is_some_and(|it| is_draft(&it.0)))
    }

    /// Confluence didn't make it, as far as we know.
    fn not_made(
        &mut self,
        edit: &WikiEdit,
        new: &NewPage,
        progress: &Progress,
        halt: Halt,
    ) -> Result<Next, Halt> {
        // An earlier request can have arrived late, and then its title is in the way.
        if edit.may_have_arrived
            && is_refusal(&halt)
            && progress.sent.is_some()
            && self.find_made(edit, &new.row, progress)?
        {
            return Ok(Next::Done);
        }
        let can_arrive = self.store.edit(edit.id)?;
        let can_arrive = can_arrive.is_some_and(|it| it.may_have_arrived);
        if let Some(publish) = new.publish
            && (is_refusal(&halt) || !can_arrive)
        {
            self.store.forget_sent(publish)?;
        }
        let why = match &halt {
            Halt::Asked(Asked::Gone) => Some(Why::NoPlace),
            Halt::Asked(Asked::NotAllowed) => Some(Why::NotHere),
            Halt::Asked(Asked::Refused { status, messages }) if *status == 400 => {
                let title = &progress.sent.as_ref().unwrap_or(&new.text).title;
                self.title_taken(&new.row, title, messages)?
            }
            _ => None,
        };
        match why {
            Some(why) => Ok(super::refuse(why)),
            None => Err(halt),
        }
    }

    /// Looks for the page that a request without an answer made: by this person, with the same
    /// first version, and newer than everything that was there before. By its title it wouldn't be
    /// found any more after someone gave it another one.
    fn find_made(
        &mut self,
        edit: &WikiEdit,
        row: &Content,
        progress: &Progress,
    ) -> Result<bool, Halt> {
        let Some(sent) = &progress.sent else {
            return Ok(false);
        };
        let me = self.way.site.account_id().to_string();
        let (kind, space) = (row.kind, row.space);
        let is_after = |it: &Content| progress.since.is_none_or(|since| it.made > Some(since));
        let mut list = self.ask(|client| pages::newest_made(client, kind, space))?;
        loop {
            let is_last = list.items.iter().any(|it| !is_after(it));
            for made in list.items.iter().filter(|it| is_after(it)) {
                if made.made_by.as_deref() != Some(&me) {
                    continue;
                }
                let id = made.id;
                let first = match self.ask(|client| pages::old_texts(client, kind, id)) {
                    Err(Halt::Asked(Asked::Gone)) => continue,
                    texts => texts?.pop(),
                };
                if let Some(first) = first
                    && is_made_of(sent, &first)
                    && let Some(version) = first.version
                {
                    self.take_made_page(edit, made, Some(sent), version)?;
                    return Ok(true);
                }
            }
            match list.next.filter(|_| !is_last) {
                Some(at) => list = self.ask(|client| pages::more_made(client, kind, &at))?,
                None => return Ok(false),
            }
        }
    }

    /// Confluence made it, so from here on everything here is about its real id. `sent` is what
    /// went along, and `version` what that became.
    fn take_made_page(
        &mut self,
        edit: &WikiEdit,
        made: &Content,
        sent: Option<&Text>,
        version: Version,
    ) -> Result<(), Halt> {
        let was = edit.content;
        self.store.page_is_made(edit, made, sent, version)?;
        self.way.tell(WikiEvent::Made { was, id: made.id });
        self.way.tell(WikiEvent::Tree(made.space));
        self.way.tell(WikiEvent::Changed(vec![made.id]));
        Ok(())
    }

    /// Says so when that is why Confluence refused a text or a title.
    pub(in crate::wiki) fn maybe_title(
        &mut self,
        page: &Content,
        title: &str,
        halt: Halt,
    ) -> Result<Next, Halt> {
        if let Halt::Asked(Asked::Refused {
            status: 400,
            messages,
        }) = &halt
            && title != page.title
            && let Some(why) = self.title_taken(page, title, messages)?
        {
            return Ok(super::refuse(why));
        }
        Err(halt)
    }

    /// Whether another page or blog post in the space has this title. `messages` is what Confluence
    /// said when it refused it, because this person may not see that page.
    pub(in crate::wiki) fn title_taken(
        &mut self,
        page: &Content,
        title: &str,
        messages: &[String],
    ) -> Result<Option<Why>, Halt> {
        let (kind, space) = (page.kind, page.space);
        let there = self.ask(|client| pages::with_title(client, kind, space, title))?;
        if let Some(other) = there.into_iter().find(|id| *id != page.id) {
            return Ok(Some(Why::TitleTaken(Some(other))));
        }
        // These words are English whatever the language of the account is.
        let is_said = messages
            .iter()
            .any(|it| it.contains("title already exists"));
        Ok(is_said.then_some(Why::TitleTaken(None)))
    }
}

impl Store {
    /// Has Confluence make a page of a draft that is only here, and publishes it. `draft` is a
    /// temporary id from [`new_id`](crate::edits::new_id), whose layers have the text. The same
    /// again gives it another place or text, as long as it isn't published. A blog post or live doc
    /// that Confluence has already can't get another place.
    pub fn create(
        &mut self,
        draft: u64,
        spot: &Spot,
        message: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<i64, NotNow>, StoreError> {
        let change = self.change()?;
        let id = real_id(&change, draft)?;
        let is_made = !is_new(id);
        // A screen can still have the id from before the space was made.
        let space = real_id(&change, spot.space)?;
        if is_new(space) {
            return Ok(Err(NotNow::NoPlace));
        }
        let spot = &Spot { space, ..*spot };
        let placed = match is_made {
            true => move_to(&change, id, spot)?,
            false => place(&change, id, spot, now)?.map(|()| None),
        };
        let below = match placed {
            Ok(below) => below,
            Err(why) => return Ok(Err(why)),
        };
        let mut done = publish(&change, id, message, now)?;
        if done == Err(NotNow::Nothing) {
            // Only its place is another one, so the text that waits is the same.
            let waits = rows::edits_of(&change, id)?;
            let waits = waits.iter().find(|it| it.step == PUBLISH);
            done = waits.map(|it| it.id).ok_or(NotNow::Nothing);
        }
        if is_made
            && done.is_ok()
            && let Err(why) = publish_below(&change, id, below)?
        {
            return Ok(Err(why));
        }
        if done.is_ok() {
            change.commit()?;
        }
        Ok(done)
    }

    fn new_page(&self, edit: &WikiEdit) -> Result<Option<NewPage>, StoreError> {
        new_page(&self.db, edit)
    }

    fn create_progress(&self, id: i64) -> Result<Progress, StoreError> {
        Ok(progress(&self.db, id)?.unwrap_or_default())
    }

    fn set_create_progress(&mut self, id: i64, new: &Progress) -> Result<(), StoreError> {
        set_progress(&self.db, id, new)
    }

    /// From here on it can't get another place, and nothing moves below its first publish until it
    /// is known what became of that. `false` when it isn't `new` any more.
    fn start_making(
        &mut self,
        edit: &WikiEdit,
        new: &NewPage,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let mut is_it = new_page(&change, edit)?.as_ref() == Some(new);
        if let Some(publish) = new.publish {
            is_it = is_it && start_first(&change, publish, &new.text, now)?;
        }
        if is_it && trying(&change, edit.id, now)? {
            change.commit()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn page_is_made(
        &mut self,
        edit: &WikiEdit,
        made: &Content,
        sent: Option<&Text>,
        version: Version,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        take_real_id(&change, edit.content, made)?;
        rows::remove(&change, edit.id)?;
        // The publish finds out by itself what became of its text.
        let is_whole = match sent {
            Some(sent) => sent_as_first(&change, made, sent, version)?,
            None => false,
        };
        if !is_whole {
            let mut all = layers(&change, made.id)?;
            if let Some(first) = all.first_mut() {
                let on = sent.cloned().unwrap_or_else(empty);
                first.on = Some(Text {
                    version: Some(version),
                    ..on
                });
            }
            put_layers(&change, made.id, &all)?;
        }
        Ok(change.commit()?)
    }
}

fn new_page(db: &Connection, edit: &WikiEdit) -> Result<Option<NewPage>, StoreError> {
    let Some(row) = read_content(db, edit.content)? else {
        return Ok(None);
    };
    let Some(first) = layers(db, edit.content)?.into_iter().next() else {
        return Ok(None);
    };
    // Whatever comes in between, such as a file or a restriction, has to be there before the text
    // is. And only a draft takes a comment along for its first version.
    let next = rows::edits_of(db, edit.content)?.into_iter().nth(1);
    let next = next.filter(|it| it.step == PUBLISH && it.data["message"] == "");
    Ok(Some(NewPage {
        row,
        text: first.text,
        publish: next.map(|it| it.id),
    }))
}

/// Below what a page goes that Confluence has already. `None` when it stays where it is.
fn move_to(
    change: &Transaction,
    id: u64,
    spot: &Spot,
) -> Result<Result<Option<u64>, NotNow>, StoreError> {
    let Some(row) = read_content(change, id)? else {
        return Ok(Err(NotNow::HasPlace));
    };
    let (kind, live) = spot.make.kind();
    let home = read_space(change, spot.space)?.and_then(|it| it.home);
    let parent = spot.parent.filter(|_| kind == Kind::Page);
    let parent = parent.map(|it| real_id(change, it)).transpose()?;
    let parent = parent.or(home.filter(|_| kind == Kind::Page));
    if (row.kind, row.live) != (kind, live) {
        return Ok(Err(NotNow::HasPlace));
    }
    if row.status != Life::Draft || kind != Kind::Page {
        let is_there = row.space == spot.space && (parent.is_none() || row.parent == parent);
        return Ok(is_there.then_some(None).ok_or(NotNow::HasPlace));
    }
    // The copy doesn't know the home page of that space yet.
    let Some(parent) = parent else {
        return Ok(Err(NotNow::NoPlace));
    };
    let above = read_content(change, parent)?;
    if is_new(parent) || above.is_some_and(|it| it.status == Life::Draft) {
        return Ok(Err(NotNow::AboveIsNew));
    }
    Ok(Ok(Some(parent)))
}

/// Has every publish of a page that waits put it there first, whichever of them stays. One that is
/// on its way without a place leaves the page where it is.
fn publish_below(
    change: &Transaction,
    id: u64,
    below: Option<u64>,
) -> Result<Result<(), NotNow>, StoreError> {
    let stays = read_content(change, id)?.and_then(|it| it.parent);
    for mut edit in rows::edits_of(change, id)? {
        if edit.step != PUBLISH || edit.is_unreadable() {
            continue;
        }
        if edit.is_here() {
            edit.data["below"] = json!(below);
            rows::set_data(change, edit.id, &edit.data)?;
            if let WikiState::Refused(_) = edit.state {
                set_state(change, edit.id, &WikiState::Waiting)?;
            }
        } else if below.is_some() && edit.data["below"].as_u64().or(stays) != below {
            return Ok(Err(NotNow::OnItsWay));
        }
    }
    Ok(Ok(()))
}

/// Puts a new page in its place, and has it made before anything else about it.
fn place(
    change: &Transaction,
    id: u64,
    spot: &Spot,
    now: DateTime<Utc>,
) -> Result<Result<(), NotNow>, StoreError> {
    let title = layers(change, id)?.pop().map(|it| it.text.title);
    let Some(title) = title else {
        return Ok(Err(NotNow::Nothing));
    };
    if title.trim().is_empty() {
        return Ok(Err(NotNow::NoTitle));
    }
    let (kind, live) = spot.make.kind();
    let parent = spot.parent.filter(|_| kind == Kind::Page);
    let parent = parent.map(|it| real_id(change, it)).transpose()?;
    if kind == Kind::Blog && !super::new_drafts::children(change, id)?.is_empty() {
        return Ok(Err(NotNow::HasBelow));
    }
    let old = read_content(change, id)?;
    let creating = rows::edits_of(change, id)?;
    let creating = creating.into_iter().find(|it| it.step == CREATE);
    if creating.as_ref().is_some_and(|it| !it.is_here()) {
        let place = |it: &Content| (it.kind, it.live, it.space, it.parent);
        return Ok(
            match old.as_ref().map(place) == Some((kind, live, spot.space, parent)) {
                true => Ok(()),
                false => Err(NotNow::OnItsWay),
            },
        );
    }
    let new = Content {
        id,
        kind,
        space: spot.space,
        parent,
        position: old.as_ref().and_then(|it| it.position),
        title: title.trim().into(),
        status: Life::Draft,
        version: None,
        live,
        made: old.as_ref().and_then(|it| it.made).or(Some(now)),
        made_by: old.as_ref().and_then(|it| it.made_by.clone()),
        owner: old.as_ref().and_then(|it| it.owner.clone()),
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
    };
    put_content(change, &new)?;
    match creating {
        // It was refused, and can go again with what is different now.
        Some(edit) => set_state(change, edit.id, &WikiState::Waiting)?,
        None => drop(rows::insert(change, id, (CREATE, ""), &json!({}), now)?),
    }
    Ok(Ok(()))
}
