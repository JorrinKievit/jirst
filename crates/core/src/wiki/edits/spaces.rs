//! Making a space, changing what it says about itself, its categories, the archive, and deleting it.
//! Confluence has no version of a space, so the last change of each part counts.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, CATEGORY, DELETE_SPACE, MAKE_SPACE, Next, NotNow, SPACE, Step, Undo, Why, WikiEdit,
    around::Set, label, refuse, rows,
};
use crate::{
    edits::{is_new, new_id},
    store::StoreError,
    wiki::{
        Asked, Life, Space, Store,
        calls::{V1, V2, address, id_in, spaces, text_in, tree},
        store::{read_content, real_id},
        sync::{Halt, Part, WikiEvent, WikiSyncer},
    },
};

/// How long to wait before looking again whether Confluence deleted a space.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// It waits longer each time, up to this.
const LOOK_AT_LEAST: Duration = Duration::from_secs(60);
/// When a space still shows this long after Confluence says that it's deleted, someone has to look.
const STILL_THERE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct NewSpace {
    pub name: String,
    /// Without one, a free key is made from the name.
    pub key: Option<String>,
    pub description: String,
    /// Only this person sees it at first.
    pub private: bool,
}

impl NewSpace {
    fn making(&self) -> Result<Making, NotNow> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(NotNow::NoName);
        }
        let key = self.key.as_deref().map(str::trim).unwrap_or_default();
        if let Some(sign) = key.chars().find(|it| !it.is_ascii_alphanumeric()) {
            return Err(NotNow::InKey(sign));
        }
        Ok(Making {
            name: name.into(),
            description: self.description.trim().into(),
            private: self.private,
            key: Some(key.to_string()).filter(|it| !it.is_empty()),
            picked: false,
            taken: Vec::new(),
        })
    }
}

/// What of a space gets another value.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SpaceChange {
    pub name: Option<String>,
    pub description: Option<String>,
    /// The page that becomes its overview.
    pub home: Option<u64>,
}

impl Store {
    /// Has Confluence make a space, and gives its temporary id. [`WikiEvent::Made`] has the real one.
    /// Until then it isn't one of [`Store::spaces`]. After [`Why::KeyTaken`], drop the edit and make
    /// it again with another key.
    pub fn make_space(
        &mut self,
        new: &NewSpace,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let data = match new.making() {
            Ok(making) => json!(making),
            Err(why) => return Ok(Err(why)),
        };
        let (id, change) = (new_id(), self.change()?);
        rows::insert(&change, id, (MAKE_SPACE, ""), &data, now)?;
        change.commit()?;
        Ok(Ok(id))
    }

    /// Tries a space that Confluence refused again, with this in it. It stays the same edit, so there
    /// is never a second space, and what waits for it stays. Only while it is refused.
    pub fn make_space_again(
        &mut self,
        edit: i64,
        new: &NewSpace,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let making = match new.making() {
            Ok(making) => making,
            Err(why) => return Ok(Err(why)),
        };
        let change = self.change()?;
        let old = rows::edit(&change, edit)?
            .filter(|it| it.step == MAKE_SPACE && matches!(it.state, super::WikiState::Refused(_)));
        let Some(old) = old else {
            return Ok(Err(NotNow::NotRefused));
        };
        rows::set_data(&change, edit, &json!(making))?;
        rows::set_state(&change, edit, &super::WikiState::Waiting)?;
        change.commit()?;
        Ok(Ok(old.content))
    }

    pub fn change_space(
        &mut self,
        space: u64,
        to: &SpaceChange,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let old = self.space(real_id(&self.db, space)?)?;
        let old = old.as_ref();
        let mut all = Vec::new();
        let mut set = |about: &str, from: Value, to: Value| {
            all.push(Set::new(space, SPACE, from, to).about(about));
        };
        if let Some(name) = &to.name {
            let name = name.trim();
            if name.is_empty() {
                return Ok(Err(NotNow::NoName));
            }
            set("name", json!(old.map(|it| &it.name)), name.into());
        }
        if let Some(to) = &to.description {
            let from = json!(old.map(|it| &it.description));
            set("description", from, to.trim().into());
        }
        if let Some(home) = to.home {
            let home = real_id(&self.db, home)?;
            let page = read_content(&self.db, home)?;
            if is_new(home) || page.is_some_and(|it| it.status == Life::Draft) {
                return Ok(Err(NotNow::NotPublished));
            }
            set("home", json!(old.and_then(|it| it.home)), home.into());
        }
        self.set(&all, now)
    }

    /// Puts a space in the archive, or brings it back.
    pub fn archive_space(
        &mut self,
        space: u64,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::switch(space, SPACE, on).about("archived")], now)
    }

    /// Adds and removes categories, and leaves those that others added alone.
    pub fn set_categories(
        &mut self,
        space: u64,
        add: &[&str],
        remove: &[&str],
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let one = |on, name: &str| Set::switch(space, CATEGORY, on).about(name);
        let mut all: Vec<Set> = remove.iter().map(|it| one(false, it)).collect();
        for typed in add {
            match label(typed) {
                Ok(name) if name.is_empty() => {}
                Ok(name) => all.push(one(true, &name)),
                Err(why) => return Ok(Err(why)),
            }
        }
        self.set(&all, now)
    }

    /// Deletes a space with everything in it. Nothing brings it back, so ask first. It stays in the
    /// copy until Confluence is done. What waited to change about it goes, or it could hold this up.
    pub fn delete_space(
        &mut self,
        space: u64,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let space = real_id(&change, space)?;
        if is_new(space) {
            return Ok(Err(NotNow::OnlyHere));
        }
        let mut is_going = false;
        for edit in rows::edits_of(&change, space)? {
            if edit.is_here() {
                rows::remove(&change, edit.id)?;
            } else {
                is_going |= edit.step == DELETE_SPACE;
            }
        }
        if !is_going {
            let data = json!(Deleting::default());
            rows::insert(&change, space, (DELETE_SPACE, ""), &data, now)?;
        }
        change.commit()?;
        Ok(Ok(()))
    }

    /// Confluence made it, so everything that waits is about its real id.
    fn space_is_made(&mut self, edit: &WikiEdit, space: &Space) -> Result<(), StoreError> {
        // When it stops here, the edit finds the space again.
        self.put_spaces(std::slice::from_ref(space))?;
        let change = self.change()?;
        rows::remove(&change, edit.id)?;
        crate::wiki::store::take_real_space(&change, edit.content, space.id)?;
        Ok(change.commit()?)
    }
}

/// Without the space, nothing else about it can go.
pub(super) fn drop_new(change: &Transaction, edit: &WikiEdit) -> Result<(), StoreError> {
    if edit.step == MAKE_SPACE {
        for it in rows::edits_of(change, edit.content)? {
            rows::remove(change, it.id)?;
        }
    }
    Ok(())
}

impl WikiSyncer {
    /// Whether the site has this space and this person can see it.
    pub(super) fn space_is_there(&mut self, id: u64) -> Result<bool, Halt> {
        let is_there = !self.ask(|client| spaces::by_id(client, &[id]))?.is_empty();
        if !is_there {
            self.check_sign_in()?;
        }
        Ok(is_there)
    }

    /// The key of a space, for an address. `None` when it's gone. Right after "Copy again" the copy
    /// has no spaces, and that says nothing about the site.
    pub(super) fn key_of(&mut self, id: u64) -> Result<Option<String>, Halt> {
        if let Some(space) = self.store.space(id)? {
            return Ok(Some(space.key));
        }
        match self.ask(|client| spaces::one(client, id)) {
            Ok(space) => Ok(Some(space.key)),
            Err(Halt::Asked(Asked::Gone)) => Ok(None),
            Err(halt) => Err(halt),
        }
    }

    /// Sends the request of a change to a space. `refused` is why, when the space is there.
    pub(super) fn change_space(
        &mut self,
        edit: &WikiEdit,
        method: Method,
        path: &str,
        body: &Value,
        refused: Why,
    ) -> Result<Next, Halt> {
        match self.write(edit, method, path, body) {
            Ok(Some(_)) => Ok(Next::Done),
            Ok(None) => Ok(Next::Dropped),
            Err(Halt::Asked(why)) => self.space_refused(edit, why, refused),
            Err(halt) => Err(halt),
        }
    }

    pub(super) fn space_refused(
        &mut self,
        edit: &WikiEdit,
        why: Asked,
        refused: Why,
    ) -> Result<Next, Halt> {
        // The old API gives 400 for a space that isn't there.
        let can_be_gone = matches!(
            why,
            Asked::Gone | Asked::NotAllowed | Asked::Refused { status: 400, .. }
        );
        if can_be_gone && !self.space_is_there(edit.content)? {
            return Ok(refuse(Why::SpaceGone));
        }
        match why {
            Asked::Gone | Asked::NotAllowed => Ok(refuse(refused)),
            why => Err(why.into()),
        }
    }

    /// Has the copy get what the site has now, after a change of our own.
    fn refresh_space(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        match self.ask(|client| spaces::one(client, edit.content)) {
            Ok(space) => drop(self.store.put_spaces(&[space])?),
            Err(Halt::Asked(Asked::Gone)) => {}
            Err(halt) => return Err(halt),
        }
        self.store.settle(edit)?;
        self.way.tell(WikiEvent::Spaces);
        Ok(Next::Done)
    }

    /// Whether a space is already as a change makes it.
    fn space_has(&mut self, step: &dyn Step, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let space = match self.ask(|client| spaces::one(client, edit.content)) {
            Ok(space) => space,
            // It says why.
            Err(Halt::Asked(Asked::Gone)) => return Ok(Arrived::No),
            Err(halt) => return Err(halt),
        };
        let mut new = space.clone();
        let is_known = step.lay_space(&edit.about, edit.to(), &mut new);
        Ok(Arrived::when(is_known && new == space))
    }
}

/// A part of what a space says about itself, or whether it is in the archive.
pub(super) struct Detail;

impl Step for Detail {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(key) = to.key_of(edit.content)? else {
            return Ok(refuse(Why::SpaceGone));
        };
        let new = edit.to();
        let body = match &*edit.about {
            "name" => json!({"name": new}),
            "description" => json!({"description": plain(new)}),
            "home" => json!({"homepage": {"id": new.to_string()}}),
            _ if edit.is_on() => json!({"status": "archived"}),
            _ => json!({"status": "current"}),
        };
        let path = format!("{V1}/space/{key}");
        to.change_space(edit, Method::PUT, &path, &body, Why::NotAllowed)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        to.space_has(self, edit)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.refresh_space(edit)
    }

    fn lay_space(&self, about: &str, to: &Value, on: &mut Space) -> bool {
        match about {
            "name" => on.name = text_in(to).unwrap_or_default(),
            "description" => on.description = text_in(to).unwrap_or_default(),
            "home" => on.home = to.as_u64(),
            _ => on.archived = *to == true,
        }
        true
    }
}

fn plain(text: &Value) -> Value {
    json!({"plain": {"value": text, "representation": "plain"}})
}

pub(super) struct Category;

impl Step for Category {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(key) = to.key_of(edit.content)? else {
            return Ok(refuse(Why::SpaceGone));
        };
        let path = format!("{V1}/space/{key}/label");
        if edit.is_on() {
            let body = json!([{"prefix": "team", "name": edit.about}]);
            return to.change_space(edit, Method::POST, &path, &body, Why::NotAllowed);
        }
        // One that is gone already gives the same answer.
        let path = address(&path, &[("name", &edit.about), ("prefix", "team")]);
        to.change_space(edit, Method::DELETE, &path, &Value::Null, Why::NotAllowed)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        to.space_has(self, edit)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.refresh_space(edit)
    }

    fn lay_space(&self, about: &str, to: &Value, on: &mut Space) -> bool {
        let Some(all) = &mut on.categories else {
            return false;
        };
        let is_there = all.iter().any(|it| it == about);
        if *to != true {
            all.retain(|it| it != about);
        } else if !is_there {
            all.push(about.into());
        }
        true
    }
}

/// What is in the edit that makes a space.
#[derive(Clone, Serialize, Deserialize)]
struct Making {
    name: String,
    description: String,
    private: bool,
    key: Option<String>,
    /// Jirst made the key, so another one is fine too.
    picked: bool,
    /// Keys that Confluence refused, because this person can't see the spaces that have them.
    taken: Vec<String>,
}

enum Posted {
    Made(Space),
    KeyTaken,
    Not(Next),
}

pub(super) struct MakeSpace;

impl Step for MakeSpace {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(mut new) = read::<Making>(&edit.data) else {
            return Ok(refuse(Why::Unreadable));
        };
        for _ in 0..10 {
            let key = match &new.key {
                Some(key) => key.clone(),
                None => {
                    let (name, taken) = (&new.name, &new.taken);
                    let key = to.ask(|client| spaces::free_key_but(client, name, taken))?;
                    let Some(key) = key else {
                        break;
                    };
                    (new.key, new.picked) = (Some(key.clone()), true);
                    // It goes in the queue first, to find the space back by.
                    to.store.set_edit_data(edit.id, &json!(new))?;
                    key
                }
            };
            let is_taken = match to.ask(|client| spaces::by_key(client, &key))? {
                Some((space, by)) if edit.may_have_arrived && to.is_ours(&new, &space, &by) => {
                    return to.take_space(edit, &space);
                }
                Some(_) => true,
                None => match to.post_space(edit, &new, &key)? {
                    Posted::Made(space) => return to.take_space(edit, &space),
                    Posted::Not(next) => return Ok(next),
                    Posted::KeyTaken => true,
                },
            };
            if !is_taken || !new.picked {
                break;
            }
            new.taken.push(key);
            new.key = None;
        }
        Ok(refuse(Why::KeyTaken))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(new) = read::<Making>(&edit.data) else {
            return Ok(Arrived::No);
        };
        let Some(key) = new.key.clone() else {
            return Ok(Arrived::No);
        };
        match to.ask(|client| spaces::by_key(client, &key))? {
            Some((space, by)) if to.is_ours(&new, &space, &by) => {
                to.take_space(edit, &space)?;
                Ok(Arrived::Yes)
            }
            _ => Ok(Arrived::NotYet),
        }
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}

fn read<T: serde::de::DeserializeOwned>(data: &Value) -> Option<T> {
    serde_json::from_value(data.clone()).ok()
}

impl WikiSyncer {
    /// Whether a request without an answer made this one. The key was free before that.
    fn is_ours(&self, new: &Making, space: &Space, by: &Option<String>) -> bool {
        by.as_deref() == Some(self.way.site.account_id()) && space.name == new.name
    }

    fn take_space(&mut self, edit: &WikiEdit, space: &Space) -> Result<Next, Halt> {
        self.store.space_is_made(edit, space)?;
        let (was, id) = (edit.content, space.id);
        self.way.tell(WikiEvent::Made { was, id });
        self.way.tell(WikiEvent::Spaces);
        self.want_details(id);
        // Its overview.
        self.wake(Part::Changes);
        Ok(Next::Done)
    }

    /// The new way, and the old one where that is refused: on a site without roles, and for a
    /// private space on a free plan.
    fn post_space(&mut self, edit: &WikiEdit, new: &Making, key: &str) -> Result<Posted, Halt> {
        let text = json!(new.description);
        let mut body = json!({"key": key, "name": new.name, "description": plain(&text)["plain"]});
        if new.private {
            body["createPrivateSpace"] = true.into();
        }
        let old = json!({"key": key, "name": new.name, "description": plain(&text)});
        let old_path = match new.private {
            true => format!("{V1}/space/_private"),
            false => format!("{V1}/space"),
        };
        for (path, body) in [(format!("{V2}/spaces"), body), (old_path, old)] {
            let answer = match self.write(edit, Method::POST, &path, &body) {
                Ok(Some(answer)) => answer,
                Ok(None) => return Ok(Posted::Not(Next::Dropped)),
                Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => continue,
                // These words are English whatever the language of the account is.
                Err(Halt::Asked(Asked::Refused { status, messages }))
                    if status == 400 && messages.iter().any(|it| it.contains("already exists")) =>
                {
                    return Ok(Posted::KeyTaken);
                }
                Err(halt) => return Err(halt),
            };
            let home = id_in(&answer["homepageId"]).or_else(|| id_in(&answer["homepage"]["id"]));
            let id = id_in(&answer["id"])
                .ok_or_else(|| Asked::Unexpected("a new space without an id".into()))?;
            return Ok(Posted::Made(Space {
                id,
                key: text_in(&answer["key"]).unwrap_or_else(|| key.into()),
                name: new.name.clone(),
                personal: false,
                archived: false,
                description: new.description.clone(),
                home,
                categories: None,
                starred: Some(false),
                operations: None,
            }));
        }
        Ok(Posted::Not(refuse(Why::NoSpaces)))
    }
}

/// What is in the edit that deletes a space.
#[derive(Default, Serialize, Deserialize)]
struct Deleting {
    /// Where Confluence says how far it is.
    task: Option<String>,
    /// Since when Confluence says that it's done.
    done: Option<DateTime<Utc>>,
}

/// How far Confluence is with deleting.
enum How {
    Busy,
    Done,
    /// In Confluence's words.
    Failed(String),
    /// Confluence forgets a task after a while.
    Unknown,
}

pub(super) struct DeleteSpace;

impl Step for DeleteSpace {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let mut data: Deleting = read(&edit.data).unwrap_or_default();
        if !to.space_is_there(edit.content)? {
            return Ok(Next::Done);
        }
        data.done = None;
        if let Some(task) = data.task.take() {
            let doing = to.deleting(&task)?;
            to.store.set_edit_data(edit.id, &json!(data))?;
            if let How::Failed(words) = doing {
                return Ok(refuse(Why::Said(words)));
            }
        }
        let Some(key) = to.key_of(edit.content)? else {
            return Ok(refuse(Why::SpaceGone));
        };
        // The address only has the key, and another space can have that one by now.
        let there = to.ask(|client| spaces::by_key(client, &key))?;
        if there.is_none_or(|(it, _)| it.id != edit.content) {
            return Ok(refuse(Why::SpaceGone));
        }
        let path = format!("{V1}/space/{key}");
        let answer = match to.write(edit, Method::DELETE, &path, &Value::Null) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Ok(Next::Dropped),
            Err(Halt::Asked(why)) => return to.space_refused(edit, why, Why::NotAllowed),
            Err(halt) => return Err(halt),
        };
        // Before any waiting, so that after a restart it follows the same one.
        let number = || id_in(&answer["id"]).map(|it| it.to_string());
        data.task = text_in(&answer["id"]).or_else(number);
        to.store.set_edit_data(edit.id, &json!(data))?;
        Ok(Next::Later(LOOK_AGAIN))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let mut data: Deleting = read(&edit.data).unwrap_or_default();
        if !to.space_is_there(edit.content)? {
            return Ok(Arrived::Yes);
        }
        let Some(task) = data.task.clone() else {
            return Ok(Arrived::NotYet);
        };
        let now = to.now();
        let since = |at: Option<DateTime<Utc>>| {
            let since = at.and_then(|at| (now - at).to_std().ok());
            since.unwrap_or_default()
        };
        let doing = to.deleting(&task)?;
        if matches!(doing, How::Done) && data.done.is_none() {
            data.done = Some(now);
            to.store.set_edit_data(edit.id, &json!(data))?;
        }
        Ok(match doing {
            How::Done if since(data.done) > STILL_THERE => Arrived::Unknown,
            // The list of spaces can be a moment behind.
            How::Busy | How::Done => {
                Arrived::LookAgain((since(edit.last_try) / 4).clamp(LOOK_AGAIN, LOOK_AT_LEAST))
            }
            How::Failed(_) | How::Unknown => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = edit.content;
        let gone = to.store.known(Some(id))?.into_keys().collect();
        to.remove(gone, [id].into())?;
        to.store.remove_spaces(&[id])?;
        // A change that was on its way when someone deleted the space, and that was refused.
        for other in rows::edits_of(&to.store.db, id)? {
            if other.id != edit.id && other.is_here() {
                to.store.remove_edit(other.id)?;
            }
        }
        to.way.tell(WikiEvent::Spaces);
        Ok(Next::Done)
    }
}

/// Whether Confluence is at work on it.
pub(super) fn is_deleting(edit: &WikiEdit) -> bool {
    read::<Deleting>(&edit.data).is_some_and(|it| it.task.is_some())
}

impl WikiSyncer {
    fn deleting(&mut self, task: &str) -> Result<How, Halt> {
        let it = match self.ask(|client| tree::task(client, task)) {
            Ok(it) => it,
            Err(Halt::Asked(Asked::Gone)) => return Ok(How::Unknown),
            Err(halt) => return Err(halt),
        };
        Ok(match (it.finished, it.successful) {
            (true, true) => How::Done,
            (true, false) => How::Failed(it.errors.join(" ")),
            _ => How::Busy,
        })
    }
}
