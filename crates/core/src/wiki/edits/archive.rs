//! Archiving pages, at most 300 in one request. Nothing in the API brings one back.

use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;

use super::{
    ARCHIVE, Agreed, Arrived, Next, NotNow, Step, Why, WikiEdit, WikiState, add,
    audience::What,
    long_task::{Running, Went},
    move_content::is_soon,
    read_data, refuse,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Store,
        calls::{
            V1,
            lists::{by_id, read},
        },
        publish::is_refusal,
        store::{edits as rows, progress, set_progress, sorted},
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

const MOST: usize = 300;
/// How many can be refused by themselves before all of them are.
const ENOUGH: usize = 3;
const RUNNER: &str = "BulkArchiveTaskRunner";

#[derive(Serialize, Deserialize)]
struct Data {
    ids: Vec<u64>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Progress {
    /// What the request that is under way has.
    pub sent: Vec<u64>,
    pub task: Running,
    pub done: u64,
    pub of: u64,
    /// Those that Confluence doesn't archive.
    stayed: Vec<u64>,
    why: Option<Why>,
    /// How many to send at once.
    size: Option<usize>,
}

pub(super) struct Archive;

impl Step for Archive {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Data { ids } = read_data(edit)?;
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        now.of = ids.len() as u64;
        loop {
            let all = to.by_ids(&ids)?;
            let mut left: Vec<&Content> = all
                .iter()
                .filter(|it| it.status == Life::Current && !now.stayed.contains(&it.id))
                .collect();
            now.done = (ids.len() - left.len() - now.stayed.len()) as u64;
            // Something else about one of them goes first.
            for it in left.clone() {
                let first = rows::edits_of(&to.store.db, it.id)?;
                let mut first = first.iter().filter(|it| it.id < edit.id);
                match first.next().map(|it| &it.state) {
                    None => {}
                    Some(WikiState::Waiting | WikiState::Sending) => {
                        return Ok(Next::Later(Duration::from_secs(5)));
                    }
                    Some(_) => {
                        now.stayed.push(it.id);
                        now.why.get_or_insert(Why::AnswerFirst);
                        left.retain(|other| other.id != it.id);
                    }
                }
            }
            if left.is_empty() {
                return to.is_archived(edit, now);
            }
            let some = left.len().min(now.size.unwrap_or(MOST));
            let leaving = left[..some].iter().map(|it| ((it.kind, it.id), it.space));
            let what = What::Leave(leaving.collect());
            if let Some(next) = to.may_go(edit, &what)? {
                return Ok(next);
            }
            now.sent = left[..some].iter().map(|it| it.id).collect();
            now.task = to.before_task()?;
            set_progress(&to.store.db, edit.id, &now)?;
            let pages: Vec<_> = now.sent.iter().map(|id| json!({"id": id})).collect();
            let path = format!("{V1}/content/archive");
            match to.write(edit, Method::POST, &path, &json!({"pages": pages})) {
                Ok(Some(answer)) => {
                    let id = answer["id"].as_str().map(String::from);
                    let unreadable = || Asked::Unexpected("archiving without a task".into());
                    now.task.id = Some(id.ok_or_else(unreadable)?);
                    now.size = None;
                    set_progress(&to.store.db, edit.id, &now)?;
                    return Ok(Next::Done);
                }
                Ok(None) => return Ok(Next::Dropped),
                Err(halt) if is_refusal(&halt) && !is_passing(&halt) => {
                    // One that can't go makes Confluence refuse all of them.
                    if let [one] = now.sent[..] {
                        now.stayed.push(one);
                        now.why = Some(why(halt));
                        if now.done == 0 && now.stayed.len() >= ENOUGH.min(ids.len()) {
                            now.stayed = ids.clone();
                            return to.is_archived(edit, now);
                        }
                    } else {
                        now.size = Some(now.sent.len() / 2);
                    }
                    now.sent.clear();
                    set_progress(&to.store.db, edit.id, &now)?;
                }
                Err(halt) => return Err(halt),
            }
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        if now.task.id.is_some() {
            return Ok(Arrived::Yes);
        }
        if now.sent.is_empty() {
            return Ok(Arrived::No);
        }
        if to.find_task(RUNNER, &mut now.task)? {
            set_progress(&to.store.db, edit.id, &now)?;
            return Ok(Arrived::Yes);
        }
        let all = to.by_ids(&now.sent)?;
        Ok(match all.iter().any(|it| it.status == Life::Current) {
            true => Arrived::NotYet,
            false => Arrived::Yes,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        let went = to.how_it_goes(&mut now.task)?;
        set_progress(&to.store.db, edit.id, &now)?;
        to.way.tell(WikiEvent::Edits);
        let task = match went {
            Went::On(next) => return Ok(next),
            Went::Done(task) => task,
        };
        let all = to.by_ids(&now.sent)?;
        let left = all.iter().filter(|it| it.status == Life::Current);
        let left: Vec<u64> = left.map(|it| it.id).collect();
        let failed = task.filter(|it| !it.successful);
        if !left.is_empty() {
            if failed.is_none() && is_soon(edit, to.now()) {
                return Ok(Next::Later(Duration::from_secs(2)));
            }
            if now.task.is_found {
                // It was one that this person started in the browser.
                now.task.before.extend(now.task.id.take());
                now.task.is_found = false;
                set_progress(&to.store.db, edit.id, &now)?;
                return Ok(Next::Later(Duration::ZERO));
            }
            now.stayed.extend(&left);
            let words = failed.map(|it| it.errors.join(" ")).unwrap_or_default();
            now.why = Some(Why::Said(words));
        }
        // What was below them went up.
        let mut parents = HashSet::new();
        for it in &all {
            if it.status == Life::Archived {
                let old = to.store.content(it.id)?.and_then(|it| it.parent);
                parents.extend(old.filter(|it| !now.sent.contains(it)));
            }
        }
        to.put(&all)?;
        now.done += (now.sent.len() - left.len()) as u64;
        now.sent.clear();
        now.task = Running::default();
        set_progress(&to.store.db, edit.id, &now)?;
        for parent in parents {
            to.refresh_children(parent)?;
        }
        // It looks if there are more.
        to.store.never_arrived(edit.id)?;
        Ok(Next::Later(Duration::ZERO))
    }
}

/// These say nothing about the pages.
fn is_passing(halt: &Halt) -> bool {
    matches!(
        halt,
        Halt::Asked(Asked::Refused {
            status: 408 | 409 | 423 | 425,
            ..
        })
    )
}

fn why(halt: Halt) -> Why {
    match halt {
        Halt::Asked(Asked::Refused { messages, .. }) => Why::Said(messages.join(" ")),
        Halt::Asked(Asked::Gone) => Why::Gone,
        _ => Why::NotAllowed,
    }
}

impl WikiSyncer {
    /// These as the site has them. What isn't there isn't in it.
    fn by_ids(&mut self, ids: &[u64]) -> Result<Vec<Content>, Halt> {
        let mut found = Vec::new();
        for some in ids.chunks(200) {
            let mut next = Some(by_id("pages", some, false));
            while let Some(at) = next {
                let part = self.part(&at)?;
                found.extend(part.items.iter().filter_map(|it| read(Kind::Page, it)));
                next = part.next;
            }
        }
        // An empty list can come from a dead login too.
        self.check_sign_in()?;
        let place = |it: &Content| ids.iter().position(|id| *id == it.id);
        found.sort_by_key(place);
        Ok(found)
    }

    /// Nothing is left to send. Keeps the edit when something stayed, and names that.
    fn is_archived(&mut self, edit: &WikiEdit, now: Progress) -> Result<Next, Halt> {
        // "Try again" is about those only.
        set_progress(&self.store.db, edit.id, &Progress::default())?;
        if now.stayed.is_empty() {
            // Without its `after`, which waits for a task.
            self.store.remove_edit(edit.id)?;
            return Ok(Next::Dropped);
        }
        let mut data = edit.data.clone();
        data["ids"] = json!(now.stayed);
        self.store.set_edit_data(edit.id, &data)?;
        Ok(refuse(now.why.unwrap_or(Why::NotAllowed)))
    }
}

impl Store {
    /// How many of its pages are in the archive by now.
    pub(in crate::wiki) fn archived(&self, edit: &WikiEdit) -> Result<usize, StoreError> {
        if edit.step != ARCHIVE {
            return Ok(0);
        }
        let now: Option<Progress> = progress(&self.db, edit.id)?;
        Ok(now.map_or(0, |it| it.done as usize))
    }

    /// Archives these pages. What is below them and isn't one of them moves up. There is no way back
    /// in the API, so ask first and say that restoring is in the browser. When some can't go, the edit
    /// stays with those, see [`WikiEdit::stayed`]. Nobody knows whether one request can have pages of
    /// several spaces, so each space has its own edit.
    pub fn archive(
        &mut self,
        ids: &[u64],
        agreed: &Agreed,
        now: DateTime<Utc>,
    ) -> Result<Result<Vec<i64>, NotNow>, StoreError> {
        let mut all = sorted(self, ids)?;
        // From the bottom to the top, as for the trash: they can go in more than one request.
        all.reverse();
        let mut by_space = BTreeMap::<Option<u64>, Vec<u64>>::new();
        for id in &all {
            if is_new(*id) {
                return Ok(Err(NotNow::OnlyHere));
            }
            if self.known_kind(*id)? != Some(Kind::Page) {
                return Ok(Err(NotNow::OnlyPages));
            }
            let space = self.space_shown(*id)?;
            by_space.entry(space).or_default().push(*id);
        }
        let change = self.change()?;
        // Two of them are two changes, whatever is in them.
        let about = now.timestamp_micros().to_string();
        let mut made = Vec::new();
        for ids in by_space.values() {
            let data = json!({"ids": ids, "agreed": agreed});
            made.extend(add(&change, ids[0], (ARCHIVE, &about), data, now)?);
        }
        change.commit()?;
        Ok(Ok(made))
    }
}

impl WikiEdit {
    /// The pages of an archiving that Confluence still has to do, or didn't want to.
    pub fn stayed(&self) -> Vec<u64> {
        read_data::<Data>(self).map_or(Vec::new(), |it| it.ids)
    }
}
