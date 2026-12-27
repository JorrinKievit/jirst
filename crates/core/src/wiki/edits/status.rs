//! The status of a page or blog post, such as "In progress". A new one makes a version.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Next, NotNow, STATUS, Step, Undo, WikiEdit, around::Set};
use crate::{
    store::StoreError,
    wiki::{
        Content, Life, PageStatus, Store,
        calls::states,
        sync::{Halt, WikiSyncer},
    },
};

impl Store {
    /// `None` takes it away. Those to choose from come from
    /// [`states::choices`](crate::wiki::calls::states::choices), and a name of one's own has at
    /// most 20 letters.
    pub fn set_status(
        &mut self,
        content: u64,
        status: Option<&PageStatus>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let from = self.content(content)?.and_then(|it| it.extras);
        let from = from.and_then(|it| it.status);
        self.set(
            &[Set::new(content, STATUS, json!(from), json!(status))],
            now,
        )
    }
}

pub(super) struct Status;

impl Step for Status {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let known = to.store.content(edit.content)?;
        let is_draft = known.is_some_and(|it| it.status == Life::Draft);
        let path = states::path(edit.content, is_draft);
        match serde_json::from_value(edit.to().clone()) {
            Ok(Some(status)) => to.change(edit, Method::PUT, &path, &states::body(&status)),
            _ => to.change(edit, Method::DELETE, &path, &Value::Null),
        }
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        let status = serde_json::from_value(to.clone()).unwrap_or_default();
        on.extras.as_mut().map(|it| it.status = status).is_some()
    }

    fn holds_comments(&self) -> bool {
        false
    }
}
