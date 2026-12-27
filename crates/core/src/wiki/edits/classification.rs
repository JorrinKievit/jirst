//! How secret a page is. The copy doesn't have it, so a screen asks with
//! [`calls::classification`](crate::wiki::calls::classification).

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Arrived, CLASSIFICATION, Next, NotNow, Step, Undo, WikiEdit, around::Set, refuse};
use crate::{
    store::StoreError,
    wiki::{
        Asked, Life, Store,
        calls::classification::{of, path},
        sync::{Halt, WikiSyncer},
    },
};

impl Store {
    /// Gives it a level by its id. `None` is the one that its space has for new pages. `from` is
    /// what it had.
    pub fn set_classification(
        &mut self,
        content: u64,
        from: Option<&str>,
        to: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let set = Set::new(content, CLASSIFICATION, json!(from), json!(to));
        self.set(&[set], now)
    }

    /// The level that waits to be sent. The outer one is `None` when none waits.
    pub fn classification(&self, content: u64) -> Result<Option<Option<String>>, StoreError> {
        let waiting = self.waiting(content, (CLASSIFICATION, ""))?;
        Ok(waiting.map(|it| it.as_str().map(String::from)))
    }
}

pub(super) struct Classification;

impl Step for Classification {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some((page, _)) = to.look_anywhere(edit.content)? else {
            return Ok(refuse(to.why_not(edit.content)?));
        };
        let status = match page.status {
            Life::Draft => "draft",
            _ => "current",
        };
        let path = path(page.kind, page.id).map_err(|_| Asked::NotAllowed)?;
        match edit.to() {
            Value::Null => {
                let path = format!("{path}/reset");
                to.change(edit, Method::POST, &path, &json!({"status": status}))
            }
            level => {
                let body = json!({"id": level, "status": status});
                to.change(edit, Method::PUT, &path, &body)
            }
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(kind) = to.store.known_kind(edit.content)? else {
            return Ok(Arrived::No);
        };
        let level = match to.ask(|client| of(client, kind, edit.content)) {
            Ok(level) => Some(level.id),
            Err(Halt::Asked(Asked::Gone)) => None,
            Err(halt) => return Err(halt),
        };
        // Which one a reset gives isn't known here. Sending that again does nothing.
        Ok(Arrived::when(level.is_some() && json!(level) == *edit.to()))
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}
