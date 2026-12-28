//! Another owner. It makes a version, and only the new owner or an administrator can turn it back,
//! so it has no undo and a screen asks first.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Next, NotNow, OWNER, Place, Publish, Step, Why, WikiEdit, around::Set, refuse};
use crate::{
    store::StoreError,
    wiki::{
        Content, Kind, Life, Store,
        calls::pages::{place, save_body},
        sync::{Halt, WikiSyncer},
    },
};

/// How long the page can stay behind the change.
const BEHIND: TimeDelta = TimeDelta::seconds(20);

impl Store {
    /// Gives a published page to someone else, by their account id. The overview of a space and a
    /// blog post have no owner that can change.
    pub fn set_owner(
        &mut self,
        content: u64,
        person: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        self.set_owner_of(&[content], person, now)
    }

    /// The same for several. Nothing changes when one of them has no owner that can change.
    pub fn set_owner_of(
        &mut self,
        contents: &[u64],
        person: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let mut all = Vec::new();
        for id in contents {
            let page = self.content(*id)?;
            let Some(page) = page.filter(|it| it.kind == Kind::Page && it.status == Life::Current)
            else {
                return Ok(Err(NotNow::NoOwner));
            };
            let space = self.space(page.space)?;
            if space.is_some_and(|it| it.home == Some(*id)) {
                return Ok(Err(NotNow::NoOwner));
            }
            all.push(Set::new(*id, OWNER, json!(page.owner), person.into()));
        }
        Ok(self.set(&all, now)?.map(drop))
    }
}

pub(super) struct Owner;

impl Step for Owner {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (page, text) = match to.look_at(edit.content)? {
            Place::Here(page, text) => (page, text),
            Place::Not(why) => return Ok(refuse(why)),
        };
        // The same request would publish a draft, or bring a page back from the archive.
        if page.kind != Kind::Page || page.status != Life::Current {
            return Ok(refuse(Why::NotAllowed));
        }
        if json!(page.owner) == *edit.to() {
            return Ok(Next::Done);
        }
        // The only request that takes an owner saves the whole page.
        let number = page.version.map_or(1, |it| it.number + 1);
        let mut body = save_body(&page, &text.title, &text.doc, number, "");
        body["ownerId"] = edit.to().clone();
        let path = place(page.kind, page.id).map_err(|_| crate::wiki::Asked::Gone)?;
        to.store.saves_again(edit.id, &text)?;
        to.change(edit, Method::PUT, &path, &body)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let page = to.look_anywhere(edit.content)?.map(|it| it.0);
        // Right after a change, Confluence sometimes still gives the version before it.
        let is_old = page.is_some_and(|it| json!(it.owner) != *edit.to());
        let is_soon = edit.last_try.is_some_and(|at| to.now() - at < BEHIND);
        if is_old && is_soon {
            return Ok(Next::Later(Duration::from_secs(2)));
        }
        // Comments that came in between get their place back, as after a publish.
        let mut edit = edit.clone();
        to.store.starts_tidying(&mut edit)?;
        match Publish.after(to, &edit)? {
            Next::Done => {}
            next => return Ok(next),
        }
        to.refresh(edit.content)?;
        to.settle(&edit)?;
        Ok(Next::Done)
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        on.owner = to.as_str().map(String::from);
        true
    }
}
