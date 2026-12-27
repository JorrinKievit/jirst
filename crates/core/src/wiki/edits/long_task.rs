//! What Confluence goes on with after its answer: copying a tree, archiving, and deleting a
//! space. The id of the task is
//! stored before anything waits for it, so a restart only asks how it went.

use serde::{Deserialize, Serialize};

use super::{ARCHIVE, COPY, DELETE_SPACE, Next, archive, copy, spaces::is_deleting};
use crate::{
    store::StoreError,
    wiki::{
        Asked, Store,
        calls::tree::{self, Task},
        store::{edits::edits_of_steps, progress},
        sync::{Halt, WikiSyncer},
    },
};

/// A change that takes Confluence a while, for the list of waiting changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LongTask {
    /// The edit that waits for it.
    pub edit: i64,
    /// Or the space that is deleted.
    pub content: u64,
    pub what: Doing,
    pub done: u64,
    /// `None` while Confluence doesn't say how many there are.
    pub of: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Copying,
    Archiving,
    /// Confluence doesn't say how much there is.
    DeletingSpace,
}

/// The task of an edit, as far as it is known.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Running {
    pub id: Option<String>,
    /// It was looked up after a lost answer, so it can be one of the browser.
    pub is_found: bool,
    /// The tasks that were there before the request.
    pub before: Vec<String>,
    pub percent: u64,
    pub of: Option<u64>,
}

pub(super) enum Went {
    /// It goes on. Look again after this.
    On(Next),
    /// `None` when Confluence forgot about it.
    Done(Option<Task>),
}

/// How often to look how far it is.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);

impl WikiSyncer {
    pub(super) fn before_task(&mut self) -> Result<Running, Halt> {
        let before = self.ask(tree::tasks)?.into_iter().map(|it| it.id).collect();
        Ok(Running {
            before,
            ..Running::default()
        })
    }

    /// Looks for the task that a request without an answer started: one of this kind that runs, and
    /// wasn't there before.
    pub(super) fn find_task(&mut self, runner: &str, now: &mut Running) -> Result<bool, Halt> {
        let all = self.ask(tree::tasks)?;
        let is_it = |it: &Task| it.what == runner && !it.finished && !now.before.contains(&it.id);
        now.id = all.into_iter().find(is_it).map(|it| it.id);
        now.is_found = now.id.is_some();
        Ok(now.is_found)
    }

    /// How far it is. The one who asks stores what is in `now`.
    pub(super) fn how_it_goes(&mut self, now: &mut Running) -> Result<Went, Halt> {
        let Some(id) = now.id.clone() else {
            return Ok(Went::Done(None));
        };
        let task = match self.ask(|client| tree::task(client, &id)) {
            Err(Halt::Asked(Asked::Gone)) => return Ok(Went::Done(None)),
            task => task?,
        };
        (now.percent, now.of) = (task.percent, task.of.or(now.of));
        Ok(match task.finished {
            true => Went::Done(Some(task)),
            false => Went::On(Next::Later(LOOK)),
        })
    }
}

impl Store {
    /// What Confluence is busy with for this person.
    pub fn long_tasks(&self) -> Result<Vec<LongTask>, StoreError> {
        let mut found = Vec::new();
        for edit in edits_of_steps(&self.db, &[COPY, ARCHIVE, DELETE_SPACE])? {
            let (id, content) = (edit.id, edit.content);
            let (what, done, of) = match &*edit.step {
                COPY => {
                    let now: Option<copy::Progress> = progress(&self.db, id)?;
                    let Some(now) = now.map(|it| it.task).filter(|it| it.id.is_some()) else {
                        continue;
                    };
                    let done = now.of.unwrap_or(0) * now.percent / 100;
                    (Doing::Copying, done, now.of)
                }
                DELETE_SPACE if is_deleting(&edit) => (Doing::DeletingSpace, 0, None),
                DELETE_SPACE => continue,
                _ => {
                    let now: Option<archive::Progress> = progress(&self.db, id)?;
                    let Some(now) = now.filter(|it| it.task.id.is_some()) else {
                        continue;
                    };
                    let done = now.done + now.sent.len() as u64 * now.task.percent / 100;
                    (Doing::Archiving, done, Some(now.of))
                }
            };
            found.push(LongTask {
                edit: id,
                content,
                what,
                done,
                of,
            });
        }
        Ok(found)
    }
}
