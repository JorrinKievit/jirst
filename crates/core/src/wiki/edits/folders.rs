//! New folders and smart links. They have a temporary id until Confluence made them, like a page.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;
use url::Url;

use super::{Arrived, MAKE, Next, NotNow, Step, Target, Why, WikiEdit, refuse};
use crate::{
    edits::new_id,
    store::StoreError,
    wiki::{
        Asked, Content, Extras, Kind, Life, Limits, Store,
        calls::{
            V2,
            lists::{plural, read},
            tree::{children, link_of},
        },
        store::{
            edits::{self as rows, wake_below},
            progress, put_new, real_id, set_progress, take_real_id,
        },
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

/// What there was before a request, to find what it made.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Making {
    before: Option<Vec<u64>>,
    /// Of a smart link.
    url: Option<String>,
}

impl Making {
    pub(super) fn is_started(&self) -> bool {
        self.before.is_some()
    }
}

pub(super) struct Make;

impl Step for Make {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(row) = to.store.content(edit.content)? else {
            return Ok(refuse(Why::NoPlace));
        };
        let place = Target {
            space: row.space,
            parent: row.parent,
            before: None,
        };
        let goal = match to.goal(&place)? {
            Ok(goal) => goal,
            Err(next) => return Ok(next),
        };
        if goal.space != row.space {
            return Ok(refuse(Why::NoPlace));
        }
        let mut making: Making = progress(&to.store.db, edit.id)?.unwrap_or_default();
        if edit.may_have_arrived
            && let Some(made) = to.find_other(&row, &making)?
        {
            to.take_other(edit, &made)?;
            return Ok(Next::Done);
        }
        if !edit.may_have_arrived || !making.is_started() {
            let url = edit.data["url"].as_str().map(String::from);
            making = to.before_making(&row, url)?;
            set_progress(&to.store.db, edit.id, &making)?;
        }
        // Someone can have dragged it elsewhere just now.
        let now = to.store.content(edit.content)?;
        if now.is_none_or(|it| (it.space, it.parent) != (row.space, row.parent)) {
            return Ok(Next::Later(std::time::Duration::from_secs(1)));
        }
        match to.make_other(edit, &row, &making)? {
            Ok(made) => {
                to.take_other(edit, &made)?;
                Ok(Next::Done)
            }
            Err(next) => Ok(next),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let making: Making = progress(&to.store.db, edit.id)?.unwrap_or_default();
        let Some(row) = to.store.content(edit.content)? else {
            return Ok(Arrived::No);
        };
        Ok(match to.find_other(&row, &making)? {
            Some(made) => {
                to.take_other(edit, &made)?;
                Arrived::Yes
            }
            None => Arrived::NotYet,
        })
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}

impl WikiSyncer {
    /// Its parent, which is the home page without one.
    fn above_new(&mut self, new: &Content) -> Result<Option<(Kind, u64)>, Halt> {
        let home = || {
            self.store
                .space(new.space)
                .map(|it| it.and_then(|it| it.home))
        };
        let parent = match new.parent {
            Some(parent) => Some(self.store.real_id(parent)?),
            None => home()?,
        };
        let Some(parent) = parent else {
            return Ok(None);
        };
        Ok(self.look_in_tree(parent)?.ok().map(|it| (it.kind, it.id)))
    }

    pub(super) fn before_making(
        &mut self,
        new: &Content,
        url: Option<String>,
    ) -> Result<Making, Halt> {
        let before = match self.above_new(new)? {
            Some((kind, id)) => self.ask(|client| children(client, kind, id))?,
            None => Vec::new(),
        };
        Ok(Making {
            before: Some(before.iter().map(|it| it.id).collect()),
            url,
        })
    }

    /// What a request without an answer made: below the same parent, with this title, and not there
    /// before. The list of children is right at once, unlike search.
    pub(super) fn find_other(
        &mut self,
        new: &Content,
        making: &Making,
    ) -> Result<Option<Content>, Halt> {
        let (Some(before), Some((kind, id))) = (&making.before, self.above_new(new)?) else {
            return Ok(None);
        };
        let me = self.way.site.account_id().to_string();
        for it in self.ask(|client| children(client, kind, id))? {
            if it.kind != new.kind || it.title != new.title || before.contains(&it.id) {
                continue;
            }
            let id = it.id;
            let is_same =
                new.kind != Kind::Link || self.ask(|client| link_of(client, id))? == making.url;
            if is_same
                && let Some((made, _)) = self.look_anywhere(it.id)?
                && made.made_by.as_deref() == Some(&me)
            {
                return Ok(Some(made));
            }
        }
        Ok(None)
    }

    pub(super) fn make_other(
        &mut self,
        edit: &WikiEdit,
        new: &Content,
        making: &Making,
    ) -> Result<Result<Content, Next>, Halt> {
        let mut body = json!({"spaceId": new.space.to_string(), "title": new.title});
        if let Some(parent) = new.parent {
            body["parentId"] = self.store.real_id(parent)?.to_string().into();
        }
        if let Some(url) = &making.url {
            body["embedUrl"] = json!(url);
        }
        let path = format!("{V2}/{}", plural(new.kind).unwrap_or_default());
        let answer = match self.write(edit, Method::POST, &path, &body) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Ok(Err(Next::Dropped)),
            Err(halt) => {
                // An earlier request can have arrived late, and then its title is in the way.
                if edit.may_have_arrived
                    && crate::wiki::publish::is_refusal(&halt)
                    && let Some(made) = self.find_other(new, making)?
                {
                    return Ok(Ok(made));
                }
                let why = match &halt {
                    Halt::Asked(Asked::Refused {
                        status: 400,
                        messages,
                    }) if messages.iter().any(|it| it.contains("same title")) => Why::FolderTaken,
                    Halt::Asked(Asked::Gone) => Why::NoPlace,
                    Halt::Asked(Asked::NotAllowed) => Why::NotHere,
                    _ => return Err(halt),
                };
                return Ok(Err(refuse(why)));
            }
        };
        let unreadable = || Asked::Unexpected("something new without an id".into());
        Ok(Ok(read(new.kind, &answer).ok_or_else(unreadable)?))
    }

    fn take_other(&mut self, edit: &WikiEdit, made: &Content) -> Result<(), Halt> {
        let was = edit.content;
        self.store.other_is_made(edit, made)?;
        self.way.tell(WikiEvent::Made { was, id: made.id });
        self.way.tell(WikiEvent::Tree(made.space));
        self.way.tell(WikiEvent::Changed(vec![made.id]));
        self.wake(crate::wiki::sync::Part::Edits);
        Ok(())
    }
}

impl Store {
    /// Gives the temporary id of the folder. `parent` can be new too.
    pub fn make_folder(
        &mut self,
        space: u64,
        parent: Option<u64>,
        title: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        self.make_new(Kind::Folder, (space, parent), title, None, now)
    }

    /// The same for a smart link to a page on the web.
    pub fn make_link(
        &mut self,
        space: u64,
        parent: Option<u64>,
        title: &str,
        url: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let url = Url::parse(url.trim()).ok();
        let Some(url) = url.filter(|it| matches!(it.scheme(), "http" | "https")) else {
            return Ok(Err(NotNow::NotALink));
        };
        self.make_new(Kind::Link, (space, parent), title, Some(url.as_str()), now)
    }

    fn make_new(
        &mut self,
        kind: Kind,
        (space, parent): (u64, Option<u64>),
        title: &str,
        url: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(Err(NotNow::NoTitle));
        }
        let change = self.change()?;
        let home = crate::wiki::store::read_space(&change, space)?.and_then(|it| it.home);
        let parent = parent.map(|it| real_id(&change, it)).transpose()?.or(home);
        let id = new_id();
        let new = Content {
            id,
            kind,
            space,
            parent,
            position: None,
            title: title.into(),
            // What is below it waits for it, as below a new page.
            status: Life::Draft,
            version: None,
            live: false,
            made: Some(now),
            made_by: None,
            owner: None,
            changed_by: None,
            // Confluence has nothing around it, so what waits shows.
            extras: Some(Extras::default()),
            limits: Some(Limits::default()),
            contributed: None,
            operations: None,
        };
        put_new(&change, &new)?;
        rows::insert(&change, id, (MAKE, ""), &json!({"url": url}), now)?;
        change.commit()?;
        Ok(Ok(id))
    }

    fn other_is_made(&mut self, edit: &WikiEdit, made: &Content) -> Result<(), StoreError> {
        let change = self.change()?;
        take_real_id(&change, edit.content, made)?;
        wake_below(&change, made.id)?;
        rows::remove(&change, edit.id)?;
        Ok(change.commit()?)
    }
}
