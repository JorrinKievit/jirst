//! Watching. The copy doesn't have who watches what, so a screen asks with [`calls::watch`] and
//! lays over it what waits.
//!
//! [`calls::watch`]: crate::wiki::calls::watch

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, Next, NotNow, Step, Undo, WATCH, WATCH_LABEL, WATCH_SPACE, WATCHER, Why, WikiEdit,
    around::Set, refuse,
};
use crate::{
    store::StoreError,
    wiki::{
        Asked, Store,
        calls::watch::{self, Watched},
        sync::{Halt, WikiSyncer},
    },
};

/// Labels have no content, so all of them are about this one. See `Store::next_edit`.
pub(in crate::wiki) const NOWHERE: u64 = 0;

fn place(watched: &Watched) -> (u64, &'static str, &str) {
    match watched {
        Watched::Content(id) => (*id, WATCH, ""),
        Watched::Space(id) => (*id, WATCH_SPACE, ""),
        Watched::Label(name) => (NOWHERE, WATCH_LABEL, name),
    }
}

impl Store {
    pub fn watch(
        &mut self,
        watched: &Watched,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let (content, step, about) = place(watched);
        self.set(&[Set::switch(content, step, on).about(about)], now)
    }

    /// The same for several contents. Without an undo, because the copy doesn't know which of them
    /// this person watched before.
    pub fn watch_all(
        &mut self,
        contents: &[u64],
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let all = contents.iter().map(|id| Set::switch(*id, WATCH, on));
        Ok(self.set(&all.collect::<Vec<_>>(), now)?.map(drop))
    }

    /// Whether this person watches it, when a change of that waits. Otherwise the site tells.
    pub fn watching(&self, watched: &Watched) -> Result<Option<bool>, StoreError> {
        let (content, step, about) = place(watched);
        let waiting = self.waiting(content, (step, about))?;
        Ok(waiting.map(|it| it == true))
    }

    /// Has someone else watch a content or a space or not, which only an administrator of the space
    /// can. See [`Space::may_administer`](crate::wiki::Space::may_administer).
    pub fn set_watcher(
        &mut self,
        content: u64,
        person: &str,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::switch(content, WATCHER, on).about(person)], now)
    }

    /// Who watches a content or a space: what the site said, with what waits. `me` is this person.
    pub fn watchers(
        &self,
        content: u64,
        asked: &[String],
        me: &str,
    ) -> Result<Vec<String>, StoreError> {
        let mut all = asked.to_vec();
        for edit in super::rows::edits_of(&self.db, content)? {
            let who = match &*edit.step {
                WATCH | WATCH_SPACE => me,
                WATCHER => &edit.about,
                _ => continue,
            };
            if edit.is_going() {
                all.retain(|it| it != who);
                all.extend(edit.is_on().then(|| who.to_string()));
            }
        }
        Ok(all)
    }
}

/// The address of what an edit is about, or why there is none.
fn path(to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Result<String, Why>, Halt> {
    Ok(Ok(match &*edit.step {
        WATCH => watch::path("content", &edit.content.to_string(), None),
        WATCHER => match to.store.space(edit.content)? {
            Some(space) => watch::path("space", &space.key, Some(&edit.about)),
            None => watch::path("content", &edit.content.to_string(), Some(&edit.about)),
        },
        WATCH_LABEL => watch::path("label", &edit.about, None),
        _ => match to.key_of(edit.content)? {
            Some(key) => watch::path("space", &key, None),
            None => return Ok(Err(Why::SpaceGone)),
        },
    }))
}

pub(super) struct Watch;

impl Step for Watch {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let path = match path(to, edit)? {
            Ok(path) => path,
            Err(why) => return Ok(refuse(why)),
        };
        let sent = match edit.is_on() {
            true => to.change(edit, Method::POST, &path, &json!({})),
            false => to.change(edit, Method::DELETE, &path, &Value::Null),
        };
        match sent {
            // Confluence says it this way when nothing has the label.
            Err(Halt::Asked(Asked::NotAllowed)) if edit.step == WATCH_LABEL => {
                Ok(refuse(Why::NoLabel))
            }
            sent => sent,
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Ok(path) = path(to, edit)? else {
            return Ok(Arrived::No);
        };
        Ok(match to.ask(|client| watch::is_on(client, &path)) {
            Ok(on) => Arrived::when(on == edit.is_on()),
            // It says why.
            Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => Arrived::No,
            Err(halt) => return Err(halt),
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // Search only knows it later.
        if matches!(&*edit.step, WATCH | WATCH_SPACE) {
            let is_space = edit.step == WATCH_SPACE;
            let now = to.now();
            to.store
                .watches(edit.content, is_space, edit.is_on(), now)?;
        }
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}
