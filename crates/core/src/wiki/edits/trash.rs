//! To the trash, back from it, and gone for good.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;

use super::{
    Agreed, Arrived, MAKE, Next, NotNow, PURGE, RESTORE, Step, THROW, TRASH, Target, Why, WikiEdit,
    WikiState, add,
    audience::{Sight, What, sight},
    drop,
    folders::Making,
    refuse,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Store,
        calls::{
            pages::save_body,
            tree::{children, link_of, place},
        },
        store::{
            WasAt, edits as rows, forget_was_at, progress, put_layers, real_id, set_progress,
            sorted,
        },
        sync::{Halt, WikiSyncer},
    },
};

pub(super) struct Trash;

impl Step for Trash {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        let page = match to.look_in_tree(id)? {
            Ok(page) => page,
            Err(Why::Gone | Why::Trashed) => return Ok(Next::Done),
            Err(why) => return Ok(refuse(why)),
        };
        let it = (page.kind, id);
        if let Some(next) = to.may_go(edit, &What::Leave(vec![(it, page.space)]))? {
            return Ok(next);
        }
        // Confluence doesn't keep this, and "Undo" needs it.
        let was = to.where_it_is(&page)?;
        to.store.set_was_at(id, Some(&was))?;
        to.write_delete(edit, page.kind, id, "")
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match to.look_in_tree(edit.content)? {
            Err(Why::Gone | Why::Trashed) => Arrived::Yes,
            _ => Arrived::NotYet,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.refresh(edit.content)?;
        if let Some(was) = to.store.was_at(edit.content)? {
            to.refresh_all(was.place.parent, &was.children)?;
        }
        Ok(Next::Done)
    }
}

/// How far a way back is.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Back {
    /// Jirst asked for it, so what is left is putting it in its place.
    asked: bool,
    /// Of a folder or smart link, which Confluence can't bring back.
    making: Making,
    /// The parent of that.
    below: Option<u64>,
    made: Option<u64>,
    /// Who may see the new one. It gets this before anything goes into it.
    keep: Option<Sight>,
    is_kept: bool,
}

pub(super) struct Restore;

impl Step for Restore {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        let was = to.store.was_at(id)?;
        let mut back: Back = progress(&to.store.db, edit.id)?.unwrap_or_default();
        // Before it asks the site anything, because that other one can wait for an answer.
        if !back.asked
            && back.made.is_none()
            && let Some(parent) = was.as_ref().and_then(|it| it.place.parent)
            && to.comes_back(parent)?
        {
            return Ok(Next::Later(Duration::from_secs(5)));
        }
        let Some((page, text)) = to.look_anywhere(id)? else {
            return Ok(refuse(Why::Gone));
        };
        if matches!(page.kind, Kind::Folder | Kind::Link) {
            return to.make_again(edit, &page, was, back);
        }
        if page.status == Life::Trashed {
            if !matches!(page.kind, Kind::Page | Kind::Blog) {
                return Ok(refuse(Why::InBrowser));
            }
            let place = was.as_ref().and_then(|it| it.place.parent);
            let place = match place {
                Some(parent) => to.look_in_tree(parent)?.ok(),
                None => None,
            };
            let home = to.store.space(page.space)?.and_then(|it| it.home);
            let mut places = vec![home.map(|it| (Kind::Page, it))];
            places.extend(place.map(|it| Some((it.kind, it.id))));
            let what = What::Restore {
                it: (page.kind, id),
                space: page.space,
                was: to.store.sight_before(id, page.space, to.now())?,
                places,
            };
            if let Some(next) = to.may_go(edit, &what)? {
                return Ok(next);
            }
            let unreadable = || Asked::Unexpected("a page without a text".into());
            let text = text.ok_or_else(unreadable)?;
            let number = page.version.map_or(1, |it| it.number + 1);
            back.asked = true;
            set_progress(&to.store.db, edit.id, &back)?;
            let path = place_of(&page)?;
            let body = save_body(&page, &page.title, &text.doc, number, "");
            match to.write(edit, Method::PUT, &path, &body) {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(Next::Dropped),
                // It says only that it can't, also for a title that something else has by now.
                Err(halt @ Halt::Asked(Asked::Refused { status: 409, .. })) => {
                    return match to.title_taken(&page, &page.title, &[])? {
                        Some(why) => {
                            back.asked = false;
                            set_progress(&to.store.db, edit.id, &back)?;
                            Ok(refuse(why))
                        }
                        None => Err(halt),
                    };
                }
                Err(halt) => return Err(halt),
            }
        }
        match was {
            Some(was) if back.asked => to.put_back(edit, id, &was),
            _ => Ok(Next::Done),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let back: Back = progress(&to.store.db, edit.id)?.unwrap_or_default();
        let page = to.look_anywhere(edit.content)?.map(|it| it.0);
        Ok(match page {
            // This stays in the trash, and there is a new one.
            Some(it) if matches!(it.kind, Kind::Folder | Kind::Link) => match back.made {
                Some(_) => Arrived::No,
                None => match to.find_made_again(&it, &back)? {
                    Some(_) => Arrived::No,
                    None => Arrived::NotYet,
                },
            },
            Some(it) if it.status == Life::Trashed => Arrived::NotYet,
            // It looks what is left to do.
            _ => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let back: Back = progress(&to.store.db, edit.id)?.unwrap_or_default();
        let id = back.made.unwrap_or(edit.content);
        to.refresh(edit.content)?;
        to.refresh(id)?;
        if let Some(was) = to.store.was_at(edit.content)? {
            to.refresh_all(was.place.parent, &was.children)?;
            to.refresh_children(id)?;
        }
        to.store.is_back(edit.content, id)?;
        Ok(Next::Done)
    }
}

/// Before a change to the trash or back goes, because the person took it back. Where something was
/// only counts while it is in the trash.
pub(super) fn take_back(change: &Transaction, edit: &WikiEdit) -> Result<(), StoreError> {
    let is_in_tree = match &*edit.step {
        RESTORE => progress::<Back>(change, edit.id)?.is_some_and(|it| it.asked),
        step => step == TRASH,
    };
    match is_in_tree {
        true => forget_was_at(change, edit.content),
        false => Ok(()),
    }
}

fn place_of(page: &Content) -> Result<String, Halt> {
    let place = place(page.kind, page.id);
    Ok(place.map_err(|_| Asked::Unexpected("something without an address".into()))?)
}

impl WikiSyncer {
    /// Whether something else waits to come back from the trash.
    fn comes_back(&self, id: u64) -> Result<bool, StoreError> {
        let is_it = |it: &WikiEdit| {
            let is_going = matches!(
                it.state,
                WikiState::Waiting | WikiState::Sending | WikiState::Asks
            );
            it.step == RESTORE && is_going
        };
        Ok(rows::edits_of(&self.store.db, id)?.iter().any(is_it))
    }

    fn where_it_is(&mut self, page: &Content) -> Result<WasAt, Halt> {
        let (it, space) = ((page.kind, page.id), page.space);
        let sight = self.ask(|client| sight(client, it, space))?;
        let below = self.ask(|client| children(client, it.0, it.1))?;
        let mut before = None;
        if let Some(parent) = page.parent
            && let Ok(parent) = self.look_in_tree(parent)?
        {
            let all = self.ask(|client| children(client, parent.kind, parent.id))?;
            let mut all = all.iter().skip_while(|it| it.id != page.id).skip(1);
            before = all.next().map(|it| it.id);
        }
        let url = match page.kind {
            Kind::Link => self.ask(|client| link_of(client, page.id))?,
            _ => None,
        };
        Ok(WasAt {
            place: Target {
                space,
                parent: page.parent,
                before,
            },
            sight,
            children: below.iter().map(|it| it.id).collect(),
            url,
            at: self.now(),
            is_back: false,
        })
    }

    /// What went up to a parent, or came back from it.
    fn refresh_all(&mut self, parent: Option<u64>, children: &[u64]) -> Result<(), Halt> {
        match parent {
            Some(parent) => self.refresh_children(parent),
            None => {
                for id in children {
                    self.refresh(*id)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn write_delete(
        &mut self,
        edit: &WikiEdit,
        kind: Kind,
        id: u64,
        how: &str,
    ) -> Result<Next, Halt> {
        let path = place(kind, id).map_err(|_| Asked::Unexpected("slides".into()))? + how;
        let done = self.write_with(edit, |client| client.change(Method::DELETE, &path, None))?;
        Ok(match done {
            Some(_) => Next::Done,
            None => Next::Dropped,
        })
    }

    /// Puts something that is back where it was, and what was below it below it again. What someone
    /// else moved since stays there.
    fn put_back(&mut self, edit: &WikiEdit, id: u64, at: &WasAt) -> Result<Next, Halt> {
        let Ok(page) = self.look_in_tree(id)? else {
            return Ok(Next::Done);
        };
        let home = self.store.space(page.space)?.and_then(|it| it.home);
        let is_ours = page.parent == home || page.parent == at.place.parent;
        let mut is_back = false;
        if page.kind != Kind::Blog && is_ours {
            // Without its parent it stays below the home page.
            match self.goal(&at.place)? {
                Ok(goal) if goal.space == page.space => {
                    if !self.is_there(&page, &goal)? {
                        let next = self.write_move(edit, id, &goal)?;
                        if !matches!(next, Next::Done) {
                            return Ok(next);
                        }
                    }
                    is_back = true;
                }
                _ => {}
            }
        }
        // Next to it they have the same above them. From elsewhere more people could see them here.
        for child in at.children.iter().filter(|_| is_back) {
            let parent = at.place.parent;
            if let Some(next) = self.put_into(edit, *child, parent, (&page, None))? {
                return Ok(next);
            }
        }
        self.put_waiting(edit, &page, home)
    }

    /// Puts what came back before this into it, and what was below those into them.
    fn put_waiting(
        &mut self,
        edit: &WikiEdit,
        page: &Content,
        home: Option<u64>,
    ) -> Result<Next, Halt> {
        let (mut above, mut seen) = (vec![page.clone()], Vec::new());
        while let Some(top) = above.pop() {
            for (id, was) in self.store.waits_for(top.id)? {
                let Ok(it) = self.look_in_tree(id)? else {
                    continue;
                };
                if seen.contains(&id) || it.space != top.space {
                    continue;
                }
                seen.push(id);
                if it.parent == home && home.is_some() {
                    let what = What::Move {
                        it: (it.kind, id),
                        from: it.space,
                        space: top.space,
                        below: Some((top.kind, top.id)),
                    };
                    if let Some(next) = self.may_go(edit, &what)? {
                        return Ok(next);
                    }
                    let to = (&top, was.place.before);
                    if let Some(next) = self.put_into(edit, id, home, to)? {
                        return Ok(next);
                    }
                } else if it.parent != Some(top.id) {
                    // Someone put it elsewhere. What waits for this one still goes into it.
                    above.push(it);
                    continue;
                }
                for child in was.children {
                    let to = (&it, None);
                    if let Some(next) = self.put_into(edit, child, Some(top.id), to)? {
                        return Ok(next);
                    }
                }
                self.refresh_children(top.id)?;
                self.refresh_children(id)?;
                above.push(it);
            }
        }
        Ok(Next::Done)
    }

    /// Moves something into this, when it is still below that parent. Gives what to do instead when
    /// that stopped.
    fn put_into(
        &mut self,
        edit: &WikiEdit,
        id: u64,
        from: Option<u64>,
        (to, before): (&Content, Option<u64>),
    ) -> Result<Option<Next>, Halt> {
        let Ok(it) = self.look_in_tree(id)? else {
            return Ok(None);
        };
        if it.parent != from || it.space != to.space {
            return Ok(None);
        }
        let place = Target {
            space: to.space,
            parent: Some(to.id),
            before,
        };
        let goal = match self.goal(&place)? {
            Ok(goal) => goal,
            Err(next) => return Ok(Some(next)),
        };
        let next = self.write_move(edit, id, &goal)?;
        Ok(Some(next).filter(|it| !matches!(it, Next::Done)))
    }

    /// Confluence has no way back for a folder or smart link, so there comes a new one.
    fn make_again(
        &mut self,
        edit: &WikiEdit,
        page: &Content,
        was: Option<WasAt>,
        mut back: Back,
    ) -> Result<Next, Halt> {
        let Some(was) = was else {
            return Ok(refuse(Why::InBrowser));
        };
        if page.status != Life::Trashed {
            return Ok(Next::Done);
        }
        if back.made.is_none() && back.making.is_started() {
            back.made = self.find_made_again(page, &back)?;
        }
        if back.made.is_none() {
            let goal = match self.goal(&was.place)? {
                Ok(goal) if goal.space == page.space => goal,
                Err(next @ Next::Later(_)) => return Ok(next),
                // Without its parent it goes below the home page, like a page.
                _ => {
                    let home = Target {
                        space: page.space,
                        parent: self.store.space(page.space)?.and_then(|it| it.home),
                        before: None,
                    };
                    match self.goal(&home)? {
                        Ok(goal) => goal,
                        Err(next) => return Ok(next),
                    }
                }
            };
            let what = What::Restore {
                it: (page.kind, page.id),
                space: page.space,
                was: self.store.sight_before(page.id, page.space, self.now())?,
                places: vec![goal.parent],
            };
            let found = self.audience(&what)?;
            let (keeps, stop) = self.is_agreed(edit, &found)?;
            if let Some(stop) = stop {
                return Ok(stop);
            }
            back.keep = keeps.into_iter().next().map(|it| it.before);
            // Before there is a new one that everybody sees.
            if back.keep.is_some() {
                let home = self.store.space(page.space)?.and_then(|it| it.home);
                let near = goal.parent.or(home.map(|id| (Kind::Page, id)));
                let can = match near.filter(|_| page.kind != Kind::Link) {
                    Some(near) => self.can_restrict(near)?,
                    None => false,
                };
                if !can {
                    return Ok(refuse(Why::CantRestrict));
                }
            }
            let new = Content {
                parent: goal.parent.map(|it| it.1),
                ..page.clone()
            };
            if !back.making.is_started() || back.below != new.parent {
                back.making = self.before_making(&new, was.url.clone())?;
                back.below = new.parent;
            }
            set_progress(&self.store.db, edit.id, &back)?;
            let made = match self.make_other(edit, &new, &back.making)? {
                Ok(made) => made,
                Err(next) => return Ok(next),
            };
            self.put(std::slice::from_ref(&made))?;
            back.made = Some(made.id);
        }
        set_progress(&self.store.db, edit.id, &back)?;
        let Some(made) = back.made else {
            return Ok(Next::Done);
        };
        if let Some(sight) = back.keep.clone().filter(|_| !back.is_kept) {
            if let Some(stop) = self.keep_restricted(edit, made, &sight)? {
                return Ok(stop);
            }
            back.is_kept = true;
            set_progress(&self.store.db, edit.id, &back)?;
        }
        self.store.is_made_again(page.id, made)?;
        self.put_back(edit, made, &was)
    }

    fn find_made_again(&mut self, page: &Content, back: &Back) -> Result<Option<u64>, Halt> {
        let new = Content {
            parent: back.below,
            ..page.clone()
        };
        Ok(self.find_other(&new, &back.making)?.map(|it| it.id))
    }
}

/// Deletes for good what is in the trash.
pub(super) struct Purge;

impl Step for Purge {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        let Some((page, _)) = to.look_anywhere(id)? else {
            return Ok(Next::Done);
        };
        if page.status != Life::Trashed {
            return Ok(refuse(Why::NotInTrash));
        }
        if !matches!(page.kind, Kind::Page | Kind::Blog) {
            return Ok(refuse(Why::InBrowser));
        }
        to.write_delete(edit, page.kind, id, "?purge=true")
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        is_gone(to, edit)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.forget_for_good(edit)
    }
}

/// Throws away a page that Confluence has and that nobody published.
pub(super) struct Throw;

impl Step for Throw {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        match to.look_anywhere(id)? {
            None => Ok(Next::Done),
            Some((page, _)) if page.status == Life::Draft => {
                to.write_delete(edit, page.kind, id, "?draft=true")
            }
            // Someone published it.
            Some(_) => Ok(refuse(Why::NotADraft)),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        is_gone(to, edit)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.forget_for_good(edit)
    }
}

fn is_gone(to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
    Ok(match to.look_anywhere(edit.content)? {
        None => Arrived::Yes,
        Some(_) => Arrived::NotYet,
    })
}

impl WikiSyncer {
    /// With what this person wrote on it, because they were asked about that.
    fn forget_for_good(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        let spaces = self.store.space_of(id)?.into_iter().collect();
        self.store.throw_away(id)?;
        self.remove(vec![id], spaces)?;
        Ok(Next::Done)
    }
}

/// Whether an edit of this one waits for this person. A trash would wait behind that, and look as
/// if it is gone.
fn needs_answer(db: &Connection, id: u64) -> Result<bool, StoreError> {
    let is_stopped = |it: &WikiEdit| !matches!(it.state, WikiState::Waiting | WikiState::Sending);
    Ok(rows::edits_of(db, id)?.iter().any(is_stopped))
}

impl Store {
    /// Whether [`Store::trash`] refuses this one with [`NotNow::AnswerFirst`].
    pub fn needs_answer(&self, id: u64) -> Result<bool, StoreError> {
        needs_answer(&self.db, id)
    }

    /// Whether this is in the trash or goes there. One that the copy doesn't have can be there.
    pub fn is_thrown(&self, id: u64) -> Result<bool, StoreError> {
        let goes = rows::edits_of(&self.db, id)?
            .iter()
            .any(|it| it.step == TRASH);
        let known = self.content(id)?;
        Ok(goes || known.is_none_or(|it| it.status == Life::Trashed))
    }

    /// Puts these in the trash. What is below them moves up, unless it goes too: from the bottom of
    /// the tree to the top, so that nothing is somewhere for a moment where more people see it.
    pub fn trash(
        &mut self,
        ids: &[u64],
        agreed: &Agreed,
        now: DateTime<Utc>,
    ) -> Result<Result<Vec<i64>, NotNow>, StoreError> {
        let all = sorted(self, ids)?;
        let change = self.change()?;
        let mut made = Vec::new();
        for id in all.into_iter().rev() {
            if is_new(id) {
                return Ok(Err(NotNow::OnlyHere));
            }
            if needs_answer(&change, id)? {
                return Ok(Err(NotNow::AnswerFirst));
            }
            made.extend(add(
                &change,
                id,
                (TRASH, ""),
                json!({"agreed": agreed}),
                now,
            )?);
        }
        change.commit()?;
        Ok(Ok(made))
    }

    /// "Undo" of the trash, and "Restore". Brings it back to where it was when this computer put it
    /// there, and otherwise below the home page. A title that something else has by now is refused:
    /// Confluence can't bring it back under another one, but [`copy`](Store::copy) can make a new
    /// page of it.
    pub fn restore(
        &mut self,
        id: u64,
        agreed: &Agreed,
        now: DateTime<Utc>,
    ) -> Result<Result<Option<i64>, NotNow>, StoreError> {
        let change = self.change()?;
        let waits = rows::edits_of(&change, id)?;
        // It didn't go yet.
        if let Some(trash) = waits
            .iter()
            .rev()
            .find(|it| it.step == TRASH && it.is_here())
        {
            rows::remove(&change, trash.id)?;
            forget_was_at(&change, id)?;
            change.commit()?;
            return Ok(Ok(None));
        }
        let made = add(&change, id, (RESTORE, ""), json!({"agreed": agreed}), now)?;
        change.commit()?;
        Ok(Ok(made))
    }

    /// Deletes these from the trash. Nothing brings them back, so ask first.
    pub fn delete_for_good(
        &mut self,
        ids: &[u64],
        now: DateTime<Utc>,
    ) -> Result<Vec<i64>, StoreError> {
        let change = self.change()?;
        let mut made = Vec::new();
        for id in ids {
            made.extend(add(&change, *id, (PURGE, ""), json!({}), now)?);
        }
        change.commit()?;
        Ok(made)
    }

    /// Throws away a page that was never published, with its text. Nothing brings it back, so ask
    /// first. `None` when Confluence doesn't have it.
    pub fn delete_draft(
        &mut self,
        id: u64,
        now: DateTime<Utc>,
    ) -> Result<Result<Option<i64>, NotNow>, StoreError> {
        let change = self.change()?;
        let id = real_id(&change, id)?;
        let edits = rows::edits_of(&change, id)?;
        if edits.iter().any(|it| !it.is_here()) {
            return Ok(Err(NotNow::OnItsWay));
        }
        if !is_new(id) {
            // Its text is a draft again when Confluence doesn't delete it. The last one first, so
            // that each text goes into the one above it.
            for edit in edits.iter().rev() {
                if let Some(edit) = rows::edit(&change, edit.id)?
                    && let Err(why) = drop(&change, &edit)?
                {
                    return Ok(Err(why));
                }
            }
            let made = add(&change, id, (THROW, ""), json!({}), now)?;
            change.commit()?;
            return Ok(Ok(made));
        }
        for edit in &rows::all_of(&change, id)? {
            if edit.step == MAKE {
                drop(&change, edit)?.ok();
            }
            rows::remove(&change, edit.id)?;
        }
        put_layers(&change, id, &[])?;
        crate::wiki::store::drop_new(&change, id)?;
        change.commit()?;
        Ok(Ok(None))
    }

    /// Everything here about something that is gone for good.
    fn throw_away(&mut self, id: u64) -> Result<(), StoreError> {
        let change = self.change()?;
        put_layers(&change, id, &[])?;
        for edit in rows::all_of(&change, id)? {
            // A file of another page that moves here stays there, and its change says why.
            let is_of_other = edit.content != id && edit.data["page"] == id;
            if !is_of_other {
                rows::remove(&change, edit.id)?;
            }
        }
        Ok(change.commit()?)
    }
}
