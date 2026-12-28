//! Stars and likes. The last value counts, and sending one twice does nothing.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, LIKE, Next, NotNow, STAR, STAR_SPACE, Step, Undo, Why, WikiEdit, around::Set,
};
use crate::{
    store::StoreError,
    wiki::{
        Content, Space, Store,
        calls::{V1, spaces},
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

impl Store {
    pub fn star(
        &mut self,
        content: u64,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.star_all(&[content], on, now)
    }

    /// The same for several, with one undo.
    pub fn star_all(
        &mut self,
        contents: &[u64],
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let all = contents.iter().map(|id| Set::switch(*id, STAR, on));
        self.set(&all.collect::<Vec<_>>(), now)
    }

    pub fn star_space(
        &mut self,
        space: u64,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::switch(space, STAR_SPACE, on)], now)
    }

    pub fn like(
        &mut self,
        content: u64,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::switch(content, LIKE, on)], now)
    }
}

pub(super) fn relate(
    to: &mut WikiSyncer,
    edit: &WikiEdit,
    name: &str,
    what: &str,
) -> Result<Next, Halt> {
    let path = format!("{V1}/relation/{name}/from/user/current/to/{what}");
    match edit.is_on() {
        true => to.change(edit, Method::PUT, &path, &json!({})),
        false => to.change(edit, Method::DELETE, &path, &Value::Null),
    }
}

pub(super) struct Star;

impl Step for Star {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        relate(to, edit, "favourite", &format!("content/{}", edit.content))
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        let extras = on.extras.as_mut();
        extras.map(|it| it.starred = *to == true).is_some()
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

pub(super) struct Like;

impl Step for Like {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        relate(to, edit, "like", &format!("content/{}", edit.content))
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // Confluence counts all likes and doesn't always name this person. So the copy knows it
        // before the new count comes in, or this one would be added to that again.
        to.store.settle(edit)?;
        to.refresh(edit.content)?;
        to.settle(edit)?;
        Ok(Next::Done)
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        let Some(extras) = &mut on.extras else {
            return false;
        };
        let to = *to == true;
        let was = extras.liked.replace(to);
        match (was, to) {
            (Some(false), true) => extras.likes += 1,
            (Some(true), false) => extras.likes = extras.likes.saturating_sub(1),
            _ => {}
        }
        was.is_some()
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

pub(super) struct StarSpace;

impl Step for StarSpace {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        match to.key_of(edit.content)? {
            Some(key) => relate(to, edit, "favourite", &format!("space/{key}")),
            None => Ok(super::refuse(Why::SpaceGone)),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let me = to.way.site.account_id().to_string();
        let starred = to.ask(|client| spaces::is_starred(client, edit.content, &me))?;
        Ok(Arrived::when(starred == edit.is_on()))
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.store.settle(edit)?;
        to.way.tell(WikiEvent::Spaces);
        // The texts of its pages come now.
        to.want_texts();
        Ok(Next::Done)
    }

    fn lay_space(&self, _: &str, to: &Value, on: &mut Space) -> bool {
        on.starred.replace(*to == true).is_some()
    }
}
