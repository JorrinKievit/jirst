//! What is around a content, such as its labels: how a change shows at once, takes the place of an
//! earlier one, and is taken back.

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    ADD_ENTRIES, CATEGORY, CHANGE_ENTRIES, CHANGE_FILE, COMMENT, COMMENT_FILE, COVER, DELETE_SPACE,
    EDIT_COMMENT, EMOJI, FILE, LABEL, LIKE, NotNow, PAGE_FILE, PUBLISH, RENAME, RESTRICT, ROLE,
    SPACE, STAR, STAR_SPACE, STATUS, WIDTH, Why, WikiEdit, WikiState,
    files::{drop_unused_covers, send_cover},
    refuse, remember,
    restrictions::shows_more,
    rows,
    space_people::opens_up,
    step, step_back,
};
use crate::{
    edits::mark_in,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Space, Store, Text,
        edits::Next,
        store::{new_file, put_content, read_content, read_space, real_id, time},
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

/// What takes a change back, also after Confluence got it. For [`Store::undo`].
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
#[must_use]
pub struct Undo {
    known: Vec<Set>,
    /// What the copy didn't know the old value of, with the moment of its edit. This only comes
    /// back while that edit waits.
    unknown: Vec<(Set, i64)>,
    stays: Vec<u64>,
}

impl Undo {
    /// Everything was that way already, or the copy didn't know how it was. Turning that back would
    /// take away what Confluence had.
    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    /// For a change that can't be taken back.
    pub fn nothing() -> Undo {
        Undo::default()
    }

    /// What it is about, each once.
    pub fn contents(&self) -> Vec<u64> {
        let unknown = self.unknown.iter().map(|it| &it.0);
        let all = self.known.iter().chain(unknown);
        let mut all: Vec<u64> = all.map(|it| it.content).collect();
        all.sort();
        all.dedup();
        all
    }

    /// Of what [`Store::undo`] gives: how many can still have the change. It doesn't wait any more,
    /// and nobody knows what they had before.
    pub fn stays(&self) -> usize {
        self.stays.len()
    }
}

/// Something that gets another value. The data has `from`, as this person saw it, and `to`.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) struct Set {
    pub content: u64,
    pub step: &'static str,
    pub about: String,
    pub data: Value,
}

impl Set {
    pub fn new(content: u64, step: &'static str, from: Value, to: Value) -> Set {
        Set {
            content,
            step,
            about: String::new(),
            data: json!({"from": from, "to": to}),
        }
    }

    /// On or off.
    pub fn switch(content: u64, step: &'static str, on: bool) -> Set {
        Set::new(content, step, (!on).into(), on.into())
    }

    pub fn about(self, about: &str) -> Set {
        Set {
            about: about.into(),
            ..self
        }
    }

    fn back(&self) -> Set {
        let mut back = self.clone();
        for (name, other) in [("from", "to"), ("loses", "loses_back")] {
            if let (Some(one), Some(two)) = (self.data.get(name), self.data.get(other)) {
                (back.data[name], back.data[other]) = (two.clone(), one.clone());
            }
        }
        back
    }
}

impl WikiEdit {
    /// What it becomes, for a change that is one of these.
    pub(in crate::wiki) fn to(&self) -> &Value {
        &self.data["to"]
    }

    pub fn is_on(&self) -> bool {
        *self.to() == true
    }

    /// Whether it shows. The page has nothing of a change that someone still has to look at.
    pub fn is_going(&self) -> bool {
        matches!(
            self.state,
            WikiState::Waiting | WikiState::Sending | WikiState::Asks
        )
    }
}

impl Store {
    /// Puts these in the queue. What they have already is left out.
    pub(super) fn set(
        &mut self,
        all: &[Set],
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let change = self.change()?;
        let mut undo = Undo::default();
        for set in all {
            // Confluence can have made the page since the screen or an undo took its id.
            let mut set = Set {
                content: real_id(&change, set.content)?,
                ..set.clone()
            };
            if set.step == COVER {
                real_covers(&change, &mut set)?;
            }
            let set = &set;
            let is_known = is_known(&change, set)?;
            if set.step == COVER && !send_cover(&change, set, now)? {
                return Ok(Err(NotNow::NoPicture));
            }
            match put(&change, set, now)? {
                Ok(true) if is_known => undo.known.insert(0, set.back()),
                Ok(true) => undo.unknown.insert(0, (set.clone(), time(now))),
                Ok(false) => {}
                Err(why) => return Ok(Err(why)),
            }
            if set.step == COVER {
                drop_unused_covers(&change, set.content)?;
            }
        }
        change.commit()?;
        Ok(Ok(undo))
    }

    /// Takes a change back. What it gives does it again. [`NotNow::OwnRole`] when that takes away
    /// something of this person: ask, and use [`Store::set_role`].
    pub fn undo(
        &mut self,
        undo: &Undo,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        if undo.known.iter().any(|it| it.data["loses"] == true) {
            return Ok(Err(NotNow::OwnRole));
        }
        let mut again = match self.set(&undo.known, now)? {
            Ok(again) => again,
            Err(why) => return Ok(Err(why)),
        };
        let change = self.change()?;
        for (set, made) in &undo.unknown {
            let all = rows::edits_of(&change, set.content)?;
            let edit = all
                .iter()
                .find(|it| it.step == set.step && it.about == set.about && time(it.made) == *made);
            let is_back = match edit {
                Some(edit) => step_back(&change, edit)?.is_ok(),
                None => false,
            };
            if !is_back && !again.stays.contains(&set.content) {
                again.stays.push(set.content);
            }
        }
        change.commit()?;
        Ok(Ok(again))
    }

    /// The last value that waits for something that the copy doesn't have.
    pub(super) fn waiting(
        &self,
        content: u64,
        about: (&str, &str),
    ) -> Result<Option<Value>, StoreError> {
        let all = rows::edits_of(&self.db, content)?.into_iter().rev();
        let mut all = all.filter(|it| (&*it.step, &*it.about) == about && it.is_going());
        Ok(all.next().map(|it| it.to().clone()))
    }

    /// Confluence has it, so the copy gets it, also when what Confluence shows is still behind.
    pub(super) fn settle(&mut self, edit: &WikiEdit) -> Result<bool, StoreError> {
        let Some(step) = step(&edit.step) else {
            return Ok(false);
        };
        if let Some(mut space) = read_space(&self.db, edit.content)? {
            step.lay_space(&edit.about, edit.to(), &mut space);
            return Ok(!self.put_spaces(&[space])?.is_empty());
        }
        let change = self.change()?;
        let Some(mut content) = read_content(&change, edit.content)? else {
            return Ok(false);
        };
        step.lay(&edit.about, edit.to(), &mut content);
        let is_changed = put_content(&change, &content)?;
        change.commit()?;
        Ok(is_changed)
    }
}

/// A screen or an undo can still have the temporary id of a picture that Confluence has by now.
fn real_covers(change: &Transaction, set: &mut Set) -> Result<(), StoreError> {
    for side in ["from", "to"] {
        let mark = set.data[side]["id"].as_str().and_then(mark_in);
        let file = mark.map(|it| new_file(change, it)).transpose()?.flatten();
        if let Some(media) = file.and_then(|it| it.media) {
            set.data[side]["id"] = media.into();
        }
    }
    Ok(())
}

/// `false` when nothing changes by it.
fn put(
    change: &Transaction,
    set: &Set,
    now: DateTime<Utc>,
) -> Result<Result<bool, NotNow>, StoreError> {
    let kind = step(set.step).ok_or(StoreError::Damaged)?;
    // Every way to give a role passes here, also taking back that one was taken away.
    if opens_up(set) {
        return Ok(Err(NotNow::OnlyInBrowser));
    }
    let is_deletion = |it: &WikiEdit| it.step == DELETE_SPACE && (it.is_going() || !it.is_here());
    if rows::edits_of(change, set.content)?.iter().any(is_deletion) {
        return Ok(Err(NotNow::BeingDeleted));
    }
    if set.step == RESTRICT {
        let words = meant_for_fewer(rows::all_of(change, set.content)?, set);
        if let Err(why) = hold_words(change, words)? {
            return Ok(Err(why));
        }
    }
    let all = rows::edits_of(change, set.content)?;
    let last = all.last().map(|it| it.id);
    let same = all.into_iter().filter(|it| {
        it.step == set.step && it.about == set.about && it.is_here() && !it.is_unreadable()
    });
    // It takes the place of one that was stopped, and of the last one. Another one stays, because
    // what waits behind it was made for after it. A restriction that lets fewer people in than the
    // new one has nothing like that behind it any more.
    let to = &set.data["to"];
    let is_free = |it: &WikiEdit| {
        it.state != WikiState::Waiting || Some(it.id) == last || it.step == COVER || loosens(it, to)
    };
    let old: Vec<WikiEdit> = same.skip_while(|it| !is_free(it)).collect();
    let mut data = set.data.clone();
    for it in old.iter().rev() {
        kind.replace(&it.data, &mut data);
    }
    let place = old.first();
    // A header picture goes behind its file, and nothing waits for it.
    let place = place
        .filter(|it| set.step != COVER && (it.state != WikiState::Waiting || Some(it.id) != last));
    for it in &old[usize::from(place.is_some())..] {
        rows::remove(change, it.id)?;
    }
    let is_so = is_so(change, set)?;
    let stays = remember(change, &old, &mut data, now, is_so)?;
    let is_so = is_so && !stays;
    let Some(place) = place else {
        if !is_so {
            rows::insert(change, set.content, (set.step, &set.about), &data, now)?;
        }
        return Ok(Ok(!is_so || !old.is_empty()));
    };
    if is_so {
        rows::remove(change, place.id)?;
        return Ok(Ok(true));
    }
    // It keeps its place: a publish that waits for a restriction waits for this one now.
    rows::set_data(change, place.id, &data)?;
    rows::set_made(change, place.id, now)?;
    rows::set_state(change, place.id, &WikiState::Waiting)?;
    Ok(Ok(true))
}

/// Whether the `from` is what Confluence has. For what isn't in the copy, the screen asked.
fn is_known(change: &Transaction, set: &Set) -> Result<bool, StoreError> {
    let extras =
        || Ok::<_, StoreError>(read_content(change, set.content)?.and_then(|it| it.extras));
    Ok(match set.step {
        LABEL | STAR | STATUS | EMOJI => extras()?.is_some(),
        // An old copy has the rest and not these two.
        WIDTH | COVER => extras()?.is_some_and(|it| it.wide.is_some()),
        LIKE => extras()?.is_some_and(|it| it.liked.is_some()),
        // What a space has no value for can't be put back.
        ROLE => !opens_up(&set.back()),
        SPACE => read_space(change, set.content)?.is_some() && !set.data["from"].is_null(),
        CATEGORY => read_space(change, set.content)?.is_some_and(|it| it.categories.is_some()),
        STAR_SPACE => read_space(change, set.content)?.is_some_and(|it| it.starred.is_some()),
        _ => true,
    })
}

/// Whether that is what this person sees already.
fn is_so(change: &Transaction, set: &Set) -> Result<bool, StoreError> {
    let kind = step(set.step).ok_or(StoreError::Damaged)?;
    if !is_known(change, set)? {
        return Ok(false);
    }
    let (about, to) = (&*set.about, &set.data["to"]);
    if let Some(mut space) = read_space(change, set.content)? {
        lay_space(change, &mut space)?;
        let mut new = space.clone();
        return Ok(kind.lay_space(about, to, &mut new) && new == space);
    }
    let Some(mut content) = read_content(change, set.content)? else {
        return Ok(false);
    };
    lay(change, &mut content)?;
    let mut new = content.clone();
    Ok(kind.lay(about, to, &mut new) && new == content)
}

/// Whether someone can see or edit more when `to` takes the place of this restriction.
pub(super) fn loosens(edit: &WikiEdit, to: &Value) -> bool {
    edit.step == RESTRICT && shows_more(edit.to(), to)
}

/// What waits and would be seen by more people with this restriction than it was meant for. Each is
/// meant for those of the last restriction before it, wherever that is by now: in the queue, on its
/// way, or in Confluence.
fn meant_for_fewer(all: Vec<WikiEdit>, set: &Set) -> Vec<WikiEdit> {
    let first = all.iter().find(|it| it.step == RESTRICT);
    let mut people = first
        .map_or(&set.data["from"], |it| &it.data["from"])
        .clone();
    let mut fewer = Vec::new();
    for it in all {
        if it.step == RESTRICT {
            people = it.to().clone();
        } else if shows_more(&people, &set.data["to"]) {
            fewer.push(it);
        }
    }
    fewer
}

/// Words may not go to more people than this person thought: a publish becomes the draft again, and
/// a new title, file or comment stops.
pub(super) fn hold_words(
    change: &Transaction,
    waiting: Vec<WikiEdit>,
) -> Result<Result<(), NotNow>, StoreError> {
    let steps = [
        PUBLISH,
        RENAME,
        FILE,
        COMMENT,
        EDIT_COMMENT,
        COMMENT_FILE,
        PAGE_FILE,
        CHANGE_FILE,
        ADD_ENTRIES,
        CHANGE_ENTRIES,
    ];
    let has_words = |it: &WikiEdit| steps.contains(&&*it.step);
    for it in waiting.into_iter().rev().filter(has_words) {
        if !it.is_here() {
            return Ok(Err(NotNow::OnItsWay));
        }
        if it.step != PUBLISH {
            // The files of a publish are gone with it already, so this is another one.
            if it.state == WikiState::Waiting {
                let state = WikiState::Refused(Why::NotRestricted);
                rows::set_state(change, it.id, &state)?;
            }
            continue;
        }
        if let Err(why) = super::drop(change, &it)? {
            return Ok(Err(why));
        }
    }
    Ok(Ok(()))
}

/// Lays what waits over what Confluence has.
pub(in crate::wiki) fn lay(db: &Connection, on: &mut Content) -> Result<(), StoreError> {
    lay_these(&rows::edits_of(db, on.id)?, on);
    Ok(())
}

pub(in crate::wiki) fn lay_these(edits: &[WikiEdit], on: &mut Content) {
    let id = on.id;
    let edits = edits.iter().filter(|it| it.content == id);
    for edit in edits.filter(|it| it.is_going()) {
        if let Some(step) = step(&edit.step) {
            step.lay(&edit.about, edit.to(), on);
        }
    }
}

pub(in crate::wiki) fn lay_space(db: &Connection, on: &mut Space) -> Result<(), StoreError> {
    for edit in rows::edits_of(db, on.id)? {
        if let Some(step) = step(&edit.step).filter(|_| edit.is_going()) {
            step.lay_space(&edit.about, edit.to(), on);
        }
    }
    Ok(())
}

pub(super) fn lay_text(edits: &[WikiEdit], on: &mut Text) {
    for edit in edits.iter().filter(|it| it.is_going()) {
        if let Some(step) = step(&edit.step) {
            step.lay_text(&edit.about, edit.to(), on);
        }
    }
}

impl WikiSyncer {
    /// Sends the request of a change. The new API says "not found" for what isn't allowed too, so
    /// that is looked up.
    pub(in crate::wiki) fn change(
        &mut self,
        edit: &WikiEdit,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<Next, Halt> {
        match self.write(edit, method, path, body) {
            Ok(Some(_)) => Ok(Next::Done),
            Ok(None) => Ok(Next::Dropped),
            Err(Halt::Asked(Asked::Gone)) => Ok(refuse(self.why_not(edit.content)?)),
            Err(halt) => Err(halt),
        }
    }

    /// Why something about this content can't be done.
    pub(super) fn why_not(&mut self, id: u64) -> Result<Why, Halt> {
        // Those can't be asked for by their id.
        if self.store.known_kind(id)? == Some(Kind::Slides) {
            return Ok(Why::NotAllowed);
        }
        Ok(match self.look_anywhere(id)? {
            None => Why::Gone,
            Some((it, _)) if it.status == Life::Trashed => Why::Trashed,
            Some(_) => Why::NotAllowed,
        })
    }

    /// Has the copy get a change that Confluence has.
    pub(super) fn settle(&mut self, edit: &WikiEdit) -> Result<(), Halt> {
        if self.store.settle(edit)?
            && let Some(space) = self.store.space_of(edit.content)?
        {
            self.way.tell(WikiEvent::Tree(space));
        }
        Ok(())
    }
}
