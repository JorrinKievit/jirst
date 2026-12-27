//! What is around a title: an emoji, a header picture and the width of the page. Confluence keeps
//! them as properties, each with a version of its own.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{COVER, EMOJI, Next, NotNow, Step, Undo, WIDTH, Why, WikiEdit, around::Set, refuse};
use crate::{
    edits::mark_in,
    store::StoreError,
    wiki::{
        Asked, Content, Cover, Extras, Life, Store,
        calls::{V2, address, content as keys, lists::plural, whole},
        sync::{Halt, WikiSyncer},
    },
};

/// How often someone else can be first before it waits for a while.
const AGAIN: usize = 5;

impl Store {
    /// The hexadecimal code points, such as `1f600`. `None` takes it away.
    pub fn set_emoji(
        &mut self,
        content: u64,
        emoji: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set_extra(content, (EMOJI, json!(emoji)), |it| json!(it.emoji), now)
    }

    /// The whole width of the window, or only as much as reads well.
    pub fn set_width(
        &mut self,
        content: u64,
        wide: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set_extra(content, (WIDTH, wide.into()), |it| json!(it.wide), now)
    }

    /// The header picture. Its file is on the page already, or it is a new one that is
    /// still here.
    pub fn set_cover(
        &mut self,
        content: u64,
        cover: Option<&Cover>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set_extra(content, (COVER, json!(cover)), |it| json!(it.cover), now)
    }

    fn set_extra(
        &mut self,
        content: u64,
        (step, to): (&'static str, Value),
        from: impl FnOnce(&Extras) -> Value,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let extras = self.content(content)?.and_then(|it| it.extras);
        let from = from(&extras.unwrap_or_default());
        self.set(&[Set::new(content, step, from, to)], now)
    }
}

/// The name of the property without its end, and its value in Confluence. `None` for nothing.
type Property = (&'static str, fn(&Value) -> Option<Value>);

fn property_of(step: &str) -> Property {
    match step {
        EMOJI => (keys::EMOJI, |to| {
            Some(to.clone()).filter(|it| it.is_string())
        }),
        WIDTH => (keys::WIDTH, |to| {
            let name = if *to == true { keys::WIDE } else { "default" };
            Some(name.into())
        }),
        // JSON in a text.
        _ => (keys::COVER, |to| {
            to.is_object().then(|| to.to_string().into())
        }),
    }
}

/// By the name of its step.
pub(super) struct TitleExtra(pub &'static str);

impl Step for TitleExtra {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // Its file always goes first. For everyone else this would be a picture that isn't there.
        if edit.to()["id"].as_str().and_then(mark_in).is_some() {
            return Ok(refuse(Why::FileChanged));
        }
        let Some((page, _)) = to.look_anywhere(edit.content)? else {
            return Ok(refuse(to.why_not(edit.content)?));
        };
        let Some(kind) = plural(page.kind) else {
            return Ok(refuse(Why::NotAllowed));
        };
        let path = format!("{V2}/{kind}/{}/properties", page.id);
        let (name, value) = property_of(self.0);
        let value = value(edit.to());
        // The editor in the browser has its own, and publishing there would bring the old one
        // back. The one that the page shows goes last, because that tells whether all of it
        // arrived.
        let all = match page.status {
            Life::Draft => [(keys::PUBLISHED, true), (keys::DRAFT, true)],
            _ => [(keys::DRAFT, false), (keys::PUBLISHED, true)],
        };
        for (end, is_needed) in all {
            let key = format!("{name}{end}");
            match put(to, edit, &path, &key, value.as_ref(), is_needed)? {
                Next::Done => {}
                next => return Ok(next),
            }
        }
        Ok(Next::Done)
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        let Some(extras) = &mut on.extras else {
            return false;
        };
        match self.0 {
            EMOJI => extras.emoji = to.as_str().map(String::from),
            WIDTH => extras.wide = Some(*to == true),
            _ => extras.cover = serde_json::from_value(to.clone()).unwrap_or_default(),
        }
        true
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

/// Gives a property this value. One that isn't there is only made when it `is_needed`.
fn put(
    to: &mut WikiSyncer,
    edit: &WikiEdit,
    path: &str,
    key: &str,
    value: Option<&Value>,
    is_needed: bool,
) -> Result<Next, Halt> {
    for _ in 0..AGAIN {
        let all = to.ask(|client| whole(client, address(path, &[("key", key)])))?;
        let old = all.iter().find(|it| it["key"] == key);
        let one = |old: &Value| format!("{path}/{}", old["id"].as_str().unwrap_or_default());
        let sent = match (old, value) {
            (None, None) => return Ok(Next::Done),
            (None, _) if !is_needed => return Ok(Next::Done),
            (Some(old), Some(value)) if old["value"] == *value => return Ok(Next::Done),
            (None, Some(value)) => to.write(
                edit,
                Method::POST,
                path,
                &json!({"key": key, "value": value}),
            ),
            (Some(old), Some(value)) => {
                let number = old["version"]["number"].as_u64().unwrap_or(0) + 1;
                let body = json!({"key": key, "value": value, "version": {"number": number}});
                to.write(edit, Method::PUT, &one(old), &body)
            }
            (Some(old), None) => to.write(edit, Method::DELETE, &one(old), &Value::Null),
        };
        match sent {
            Ok(Some(_)) => return Ok(Next::Done),
            Ok(None) => return Ok(Next::Dropped),
            // Someone else was first.
            Err(Halt::Asked(Asked::Refused { status: 409, .. })) => {}
            // Someone else took it away, or this person can't change it.
            Err(Halt::Asked(Asked::Gone)) => {
                let path = address(path, &[("key", key)]);
                let now = to.ask(|client| whole(client, path.clone()))?;
                if old.is_none() || now.iter().any(|it| it["id"] == old.unwrap()["id"]) {
                    return Ok(refuse(to.why_not(edit.content)?));
                }
            }
            Err(halt) => return Err(halt),
        }
        if to.store.edit(edit.id)?.is_none() {
            return Ok(Next::Dropped);
        }
    }
    Ok(Next::Later(Duration::from_secs(30)))
}
