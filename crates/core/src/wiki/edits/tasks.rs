//! Ticking an action item. It makes a version of its page.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Arrived, Next, NotNow, Place, Step, TICK, Undo, Why, WikiEdit, around::Set, refuse};
use crate::{
    adf::kind,
    store::StoreError,
    wiki::{
        Asked, Of, Store, Task, Text,
        calls::{V2, tasks::tasks},
        sync::{Halt, Part, WikiSyncer},
    },
};

/// How long the text can stay behind the tick.
const BEHIND: TimeDelta = TimeDelta::seconds(20);

impl Store {
    /// Ticks an action item in the published text of a page, by its `localId`. One that isn't
    /// published yet is a part of the draft.
    pub fn tick_task(
        &mut self,
        page: u64,
        local: &str,
        done: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::switch(page, TICK, done).about(local)], now)
    }
}

pub(super) struct Tick;

fn find(to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Option<Task>, Halt> {
    let all = to.ask(|client| tasks(client, &Of::Page(edit.content)))?;
    Ok(all.into_iter().find(|it| it.local == edit.about))
}

impl Step for Tick {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        if let Some(task) = find(to, edit)? {
            // Ticking it again would make another version.
            if task.done == edit.is_on() {
                return Ok(Next::Done);
            }
            let status = if edit.is_on() {
                "complete"
            } else {
                "incomplete"
            };
            let path = format!("{V2}/tasks/{}", task.id);
            return to.change(edit, Method::PUT, &path, &json!({"status": status}));
        }
        match to.look_at(edit.content)? {
            Place::Not(why) => Ok(refuse(why)),
            Place::Here(_, text) if is_ticked(&text.doc, &edit.about).is_some() => {
                // The list of tasks is some seconds behind the text.
                Err(Asked::Unexpected("a task that has no id yet".into()).into())
            }
            Place::Here(..) => Ok(refuse(Why::NoTask)),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match find(to, edit)? {
            Some(task) => Arrived::when(task.done == edit.is_on()),
            None => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.refresh(edit.content)?;
        let text = to.store.text(edit.content)?;
        let is_in_text = text.and_then(|it| is_ticked(&it.doc, &edit.about));
        // Right after a change, Confluence sometimes still gives the version before it.
        let is_soon = edit.last_try.is_some_and(|at| to.now() - at < BEHIND);
        if is_in_text == Some(!edit.is_on()) && is_soon && edit.may_have_arrived {
            return Ok(Next::Later(Duration::from_secs(2)));
        }
        to.store.tick(edit)?;
        to.wake(Part::Tasks);
        Ok(Next::Done)
    }

    fn lay_text(&self, about: &str, to: &Value, on: &mut Text) {
        tick(&mut on.doc, about, *to == true);
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

pub(in crate::wiki) fn is_task(node: &Value) -> bool {
    matches!(kind(node), "taskItem" | "blockTaskItem")
}

fn is_ticked(node: &Value, local: &str) -> Option<bool> {
    if is_task(node) && node["attrs"]["localId"] == local {
        return Some(node["attrs"]["state"] == "DONE");
    }
    let mut inner = crate::adf::content(node).iter();
    inner.find_map(|it| is_ticked(it, local))
}

/// The state of the action item with this id, in a text.
pub fn tick(node: &mut Value, local: &str, done: bool) {
    if is_task(node) && node["attrs"]["localId"] == local {
        node["attrs"]["state"] = if done { "DONE" } else { "TODO" }.into();
    }
    let inner = node.get_mut("content").and_then(Value::as_array_mut);
    inner
        .into_iter()
        .flatten()
        .for_each(|it| tick(it, local, done));
}
