//! Bringing back an old version of a page, and deleting one. The number of a version changes when
//! someone deletes one before it, so both go by the moment it was made and look up the number just
//! before they send.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, DELETE_VERSION, Next, NotNow, Place, RESTORE_VERSION, Step, Why, WikiEdit, WikiState,
    add, is_made_of, read_data, refuse,
};
use crate::{
    adf::same,
    store::StoreError,
    wiki::{
        Asked, Content, Store, Text, Version,
        calls::{V1, pages, versions::Published},
        sync::{Halt, WikiSyncer},
    },
};

/// How long the page can stay behind the change.
const BEHIND: TimeDelta = TimeDelta::seconds(20);

#[derive(Serialize, Deserialize)]
struct Restores {
    version: Version,
    message: String,
    /// The version that this person saw as the newest. `None` when it may go over whatever is there.
    seen: Option<DateTime<Utc>>,
    /// The version that was current when it went out.
    before: Option<DateTime<Utc>>,
}

#[derive(Serialize, Deserialize)]
struct Deletes {
    version: Version,
    by: Option<String>,
}

impl WikiEdit {
    /// The version that this restores or deletes, with the number that it had then.
    pub fn version(&self) -> Option<Version> {
        let is_one = [RESTORE_VERSION, DELETE_VERSION].contains(&&*self.step);
        is_one.then(|| serde_json::from_value(self.data["version"].clone()).ok())?
    }
}

impl Store {
    /// Makes a new version with the text and title of an old one, and with a comment that can be
    /// empty. `seen` is the newest version that this person saw. The copy can have another one: the
    /// list comes from Confluence, and sync goes on while someone types the comment.
    pub fn restore_version(
        &mut self,
        content: u64,
        version: Version,
        (seen, message): (DateTime<Utc>, &str),
        now: DateTime<Utc>,
    ) -> Result<Result<i64, NotNow>, StoreError> {
        if self.content(content)?.and_then(|it| it.version).is_none() {
            return Ok(Err(NotNow::NotPublished));
        }
        if seen <= version.at {
            return Ok(Err(NotNow::CurrentVersion));
        }
        let data = json!(Restores {
            version,
            message: message.trim().into(),
            seen: Some(seen),
            before: None,
        });
        self.add_version_edit(content, (RESTORE_VERSION, ""), data, now)
    }

    /// Deletes an old version for good. `seen` as in [`Store::restore_version`].
    pub fn delete_version(
        &mut self,
        content: u64,
        it: &Published,
        seen: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Result<i64, NotNow>, StoreError> {
        if self.content(content)?.and_then(|it| it.version).is_none() {
            return Ok(Err(NotNow::NotPublished));
        }
        if seen <= it.version.at {
            return Ok(Err(NotNow::CurrentVersion));
        }
        let data = json!(Deletes {
            version: it.version,
            by: it.by.clone(),
        });
        // Several can wait at once.
        let about = it.version.at.to_rfc3339();
        self.add_version_edit(content, (DELETE_VERSION, &about), data, now)
    }

    fn add_version_edit(
        &mut self,
        content: u64,
        about: (&str, &str),
        data: Value,
        now: DateTime<Utc>,
    ) -> Result<Result<i64, NotNow>, StoreError> {
        let change = self.change()?;
        let id = add(&change, content, about, data, now)?;
        change.commit()?;
        id.map(Ok).ok_or(StoreError::Damaged)
    }
}

pub(super) struct RestoreVersion;

impl Step for RestoreVersion {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let mut it: Restores = read_data(edit)?;
        let (page, now) = match to.look_at(edit.content)? {
            Place::Here(page, now) => (page, now),
            Place::Not(why) => return Ok(refuse(why)),
        };
        let (id, kind) = (page.id, page.kind);
        if let Some(seen) = it.seen {
            let me = to.way.site.account_id().to_string();
            let newer = to.ask(|client| pages::versions_after(client, kind, id, seen))?;
            // Something of this person itself was on its way before this.
            if newer.iter().any(|it| it.by.as_deref() != Some(&me)) {
                return Ok(refuse(Why::NewerVersion));
            }
        }
        let Some(old) = to.ask(|client| pages::text_at(client, kind, id, it.version))? else {
            return Ok(refuse(Why::VersionGone));
        };
        if old.title == now.title && same(&old.doc, &now.doc) {
            return Ok(Next::Done);
        }
        // Confluence would do it, and then two pages have one title.
        if old.title != page.title
            && let Some(why) = to.title_taken(&page, &old.title, &[])?
        {
            return Ok(refuse(why));
        }
        it.before = now.version.map(|it| it.at);
        to.store.set_edit_data(edit.id, &json!(it))?;
        let number = old.version.map_or(it.version.number, |it| it.number);
        let path = format!("{V1}/content/{id}/version");
        let body = json!({"operationKey": "restore", "params": {"versionNumber": number,
            "message": it.message, "restoreTitle": true}});
        to.change(edit, Method::POST, &path, &body)
    }

    /// A newer version of this person with that text is it. With another one there it is never sent
    /// again, because it would go over what someone wrote since.
    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let it: Restores = read_data(edit)?;
        let (page, _) = match to.look_at(edit.content)? {
            Place::Here(page, now) => (page, now),
            // It says why.
            Place::Not(_) => return Ok(Arrived::No),
        };
        let Some(before) = it.before else {
            return Ok(Arrived::No);
        };
        let (id, kind) = (page.id, page.kind);
        let newer = to.ask(|client| pages::versions_after(client, kind, id, before))?;
        if newer.is_empty() {
            return Ok(Arrived::NotYet);
        }
        let old = to.ask(|client| pages::text_at(client, kind, id, it.version))?;
        let me = to.way.site.account_id().to_string();
        for made in newer.iter().filter(|it| it.by.as_deref() == Some(&me)) {
            let version = made.version;
            let made = to.ask(|client| pages::text_at(client, kind, id, version))?;
            if is_it(old.as_ref(), made.as_ref()) {
                return Ok(Arrived::Yes);
            }
        }
        Ok(Arrived::Stop(WikiState::Refused(Why::NewerVersion)))
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let it: Restores = read_data(edit)?;
        to.refresh(edit.content)?;
        // Right after a change, Confluence sometimes still gives the version before it.
        let now = to.store.text(edit.content)?.and_then(|it| it.version);
        let is_old = edit.may_have_arrived && now.map(|it| it.at) <= it.before;
        let is_soon = edit.last_try.is_some_and(|at| to.now() - at < BEHIND);
        Ok(match is_old && is_soon {
            true => Next::Later(Duration::from_secs(2)),
            false => Next::Done,
        })
    }
}

fn is_it(old: Option<&Text>, made: Option<&Text>) -> bool {
    old.zip(made)
        .is_some_and(|(old, made)| is_made_of(old, made))
}

pub(super) struct DeleteVersion;

impl DeleteVersion {
    /// The version as it is numbered now, and whether it is the current one. `None` when it is gone.
    fn find(
        to: &mut WikiSyncer,
        page: &Content,
        it: &Deletes,
    ) -> Result<Option<(u64, bool)>, Halt> {
        let (id, kind, at) = (page.id, page.kind, it.version.at);
        let before = at - TimeDelta::milliseconds(1);
        let all = to.ask(|client| pages::versions_after(client, kind, id, before))?;
        let place = all
            .iter()
            .position(|one| one.version.at == at && one.by == it.by);
        Ok(place.map(|at| (all[at].version.number, at + 1 == all.len())))
    }
}

impl Step for DeleteVersion {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let it: Deletes = read_data(edit)?;
        let page = match to.look_at(edit.content)? {
            Place::Here(page, _) => page,
            Place::Not(why) => return Ok(refuse(why)),
        };
        let number = match DeleteVersion::find(to, &page, &it)? {
            None => return Ok(Next::Done),
            Some((_, true)) => return Ok(refuse(Why::CurrentVersion)),
            Some((number, false)) => number,
        };
        // ponytail: someone who deletes an earlier one in this very moment moves the numbers. The
        // API has nothing else to name a version by.
        let path = format!("{V1}/content/{}/version/{number}", page.id);
        let done = to.change(edit, Method::DELETE, &path, &Value::Null);
        // Another delete can have been first, and then the number is another version or nothing.
        if matches!(&done, Err(Halt::Asked(Asked::Refused { status: 400, .. })))
            && DeleteVersion::find(to, &page, &it)?.is_none()
        {
            return Ok(Next::Done);
        }
        done
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let it: Deletes = read_data(edit)?;
        Ok(match to.look_at(edit.content)? {
            Place::Here(page, _) => Arrived::when(DeleteVersion::find(to, &page, &it)?.is_none()),
            Place::Not(_) => Arrived::No,
        })
    }
}

#[cfg(test)]
mod tests;
