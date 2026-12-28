//! Labels, one edit each: Confluence refuses all of a request for one wrong label.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{LABEL, Next, NotNow, Step, Undo, Why, WikiEdit, WikiState, around::Set};
use crate::{
    store::StoreError,
    wiki::{
        Content, Store,
        calls::{V1, address},
        sync::{Halt, WikiSyncer},
    },
};

/// What Confluence refuses in a label.
const NOT_IN_LABELS: &str = "!#&()*,.:;<>?@[]^";

/// What becomes of a label that someone typed. Confluence would make two of one with a space.
pub fn label(typed: &str) -> Result<String, NotNow> {
    let words: Vec<_> = typed.split_whitespace().collect();
    let name = words.join("-").to_lowercase();
    match name.chars().find(|it| NOT_IN_LABELS.contains(*it)) {
        Some(sign) => Err(NotNow::InLabel(sign)),
        None => Ok(name),
    }
}

impl Store {
    /// Adds and removes labels, and leaves those that others added alone.
    pub fn set_labels(
        &mut self,
        content: u64,
        add: &[&str],
        remove: &[&str],
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set_labels_of(&[content], add, remove, now)
    }

    /// The same for several, with one undo. What has a label already keeps it when that is undone.
    pub fn set_labels_of(
        &mut self,
        contents: &[u64],
        add: &[&str],
        remove: &[&str],
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let mut names: Vec<(bool, String)> =
            remove.iter().map(|it| (false, it.to_string())).collect();
        for typed in add {
            match label(typed) {
                Ok(name) if name.is_empty() => {}
                Ok(name) => names.push((true, name)),
                Err(why) => return Ok(Err(why)),
            }
        }
        let of = |id: &u64| {
            let id = *id;
            let one = move |(on, name): &(bool, String)| Set::switch(id, LABEL, *on).about(name);
            names.iter().map(one).collect::<Vec<_>>()
        };
        let all: Vec<Set> = contents.iter().flat_map(of).collect();
        self.set(&all, now)
    }
}

pub(super) struct Label;

impl Step for Label {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let path = format!("{V1}/content/{}/label", edit.content);
        if edit.is_on() {
            let body = json!([{"prefix": "global", "name": edit.about}]);
            return to.change(edit, Method::POST, &path, &body);
        }
        let path = address(&path, &[("name", &edit.about)]);
        Ok(
            match to.change(edit, Method::DELETE, &path, &Value::Null)? {
                // The page is there, so it was the label that wasn't.
                Next::Stop(WikiState::Refused(Why::NotAllowed)) => Next::Done,
                next => next,
            },
        )
    }

    fn lay(&self, about: &str, to: &Value, on: &mut Content) -> bool {
        let Some(extras) = &mut on.extras else {
            return false;
        };
        let is_there = extras.labels.iter().any(|it| it == about);
        if *to != true {
            extras.labels.retain(|it| it != about);
        } else if !is_there {
            extras.labels.push(about.into());
        }
        true
    }

    fn holds_comments(&self) -> bool {
        false
    }
}
