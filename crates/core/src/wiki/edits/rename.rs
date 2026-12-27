//! Another title, without a word about the text.

use std::time::Duration;

use serde_json::{Value, json};
use ureq::http::Method;

use super::{Arrived, Next, Place, Step, WikiEdit, WikiState};
use crate::{
    store::StoreError,
    wiki::{
        Kind,
        calls::{V2, pages::save_body},
        sync::{Halt, WikiSyncer},
    },
};

pub(super) struct Rename;

fn wanted(edit: &WikiEdit) -> Result<(&str, &str), StoreError> {
    let text = |name: &str| edit.data[name].as_str().ok_or(StoreError::Damaged);
    Ok((text("from")?, text("to")?))
}

impl Step for Rename {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (from, title) = wanted(edit)?;
        let (page, text) = match to.look_at(edit.content)? {
            Place::Here(page, text) => (page, text),
            Place::Not(why) => return Ok(super::refuse(why)),
        };
        if page.title == title {
            return Ok(Next::Done);
        }
        if page.title != from {
            let mut data = edit.data.clone();
            data["theirs"] = page.title.into();
            to.store.set_edit_data(edit.id, &data)?;
            return Ok(Next::Stop(WikiState::Conflict));
        }
        let (path, body) = match page.kind {
            Kind::Page => (
                format!("{V2}/pages/{}/title", page.id),
                json!({"status": page.status.name(), "title": title}),
            ),
            // Only pages have an address for it.
            _ => {
                let number = page.version.map_or(1, |it| it.number + 1);
                let body = save_body(&page, title, &text.doc, number, "");
                (format!("{V2}/blogposts/{}", page.id), body)
            }
        };
        match to.write(edit, Method::PUT, &path, &body) {
            Ok(Some(_)) => Ok(Next::Done),
            Ok(None) => Ok(Next::Dropped),
            Err(halt) => to.maybe_title(&page, title, halt),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let (from, title) = wanted(edit)?;
        Ok(match to.look_at(edit.content)? {
            Place::Here(page, _) if page.title == title => Arrived::Yes,
            Place::Here(page, _) if page.title == from => Arrived::NotYet,
            // It says why.
            _ => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (from, _) = wanted(edit)?;
        to.refresh(edit.content)?;
        // Right after a change, Confluence sometimes still gives the version before it.
        let is_old = to.store.content(edit.content)?;
        let is_old = is_old.is_some_and(|it| it.title == from);
        let is_soon = edit
            .last_try
            .is_none_or(|at| to.now() - at < chrono::TimeDelta::minutes(2));
        Ok(match is_old && is_soon && edit.may_have_arrived {
            true => Next::Later(Duration::from_secs(2)),
            false => Next::Done,
        })
    }

    fn replace(&self, old: &Value, new: &mut Value) -> bool {
        new["from"] = old["from"].clone();
        new["from"] != new["to"]
    }

    fn holds_comments(&self) -> bool {
        false
    }
}
