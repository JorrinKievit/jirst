//! Copies of something in the tree, with or without what is below it.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;

use super::{
    Agreed, Arrived, COPY, Next, NotNow, Step, Target, Why, WikiEdit, WikiState, add,
    audience::{Sight, What},
    long_task::{Running, Went},
    move_content::Goal,
    read_data, refuse,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Content, Kind, Life, Store,
        calls::{V1, V2, id_in, tree::children},
        store::{progress, read_content, set_progress},
        sync::{Halt, Part, WikiEvent, WikiSyncer},
    },
};

const RUNNER: &str = "BulkPageCopyTaskRunner";

/// What goes along. Comments never do, because no request of Confluence copies them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyWith {
    /// With everything below it.
    pub children: bool,
    pub files: bool,
    pub labels: bool,
    /// Those of each page itself. What a parent restricts never goes along.
    pub restrictions: bool,
    /// For one page its title, and with children the words in front of every title. In the same
    /// space it needs some, because a title is there only once.
    pub title: String,
}

#[derive(Serialize, Deserialize)]
struct Data {
    to: Target,
    with: CopyWith,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Progress {
    /// What was below the new parent before the request.
    before: Option<Vec<u64>>,
    /// The parent that it went to first.
    below: u64,
    title: String,
    pub task: Running,
    made: Option<u64>,
    /// Who may see the copy. It was made below the first one, where nobody else sees it, and goes
    /// to its place after it has restrictions of its own.
    keep: Option<Sight>,
    is_kept: bool,
}

pub(super) struct Copy;

impl Step for Copy {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let data: Data = read_data(edit)?;
        let id = edit.content;
        let old: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        if old.made.is_some() || old.task.id.is_some() {
            // It is there, and something after it was refused.
            return Ok(Next::Done);
        }
        let Some((page, _)) = to.look_anywhere(id)? else {
            return Ok(refuse(Why::Gone));
        };
        let is_tree = data.with.children || page.kind != Kind::Page;
        if matches!(page.kind, Kind::Blog | Kind::Slides) {
            return Ok(refuse(Why::InBrowser));
        }
        if is_tree && page.status == Life::Trashed {
            return Ok(refuse(Why::Trashed));
        }
        let goal = match to.copy_goal(&data.to)? {
            Ok(goal) => goal,
            Err(next) => return Ok(next),
        };
        let Some((kind, parent)) = goal.parent else {
            return Ok(refuse(Why::NoPlace));
        };
        let it = (page.kind, id);
        let what = What::Copy {
            it,
            from: page.space,
            was: match page.status {
                Life::Trashed => Some(to.store.sight_before(id, page.space, to.now())?),
                _ => None,
            },
            space: goal.space,
            below: goal.parent,
            children: data.with.children,
            restrictions: data.with.restrictions,
        };
        let found = to.audience(&what)?;
        let (keeps, stop) = to.is_agreed(edit, &found)?;
        if let Some(stop) = stop {
            return Ok(stop);
        }
        let keep = keeps.iter().find(|it| it.content == id);
        if !keeps.is_empty() && (page.status == Life::Trashed || !to.can_restrict(it)?) {
            return Ok(refuse(Why::CantRestrict));
        }
        let (kind, below) = match keep {
            Some(_) => it,
            None => (kind, parent),
        };
        let title = match (is_tree, &*data.with.title) {
            (true, words) => format!("{words}{}", page.title),
            (false, "") => page.title.clone(),
            (false, title) => title.into(),
        };
        if !edit.may_have_arrived || old.before.is_none() {
            let before = to.ask(|client| children(client, kind, below))?;
            let task = to.before_task()?;
            let now = Progress {
                before: Some(before.iter().map(|it| it.id).collect()),
                below,
                title: title.clone(),
                task,
                keep: keep.map(|it| it.before.clone()),
                ..Progress::default()
            };
            set_progress(&to.store.db, edit.id, &now)?;
        }
        let with = &data.with;
        let mut body = json!({"copyAttachments": with.files, "copyLabels": with.labels,
            "copyPermissions": with.restrictions || !keeps.is_empty(), "copyProperties": true});
        let path = match is_tree {
            true => {
                body["destinationPageId"] = below.to_string().into();
                body["copyDescendants"] = with.children.into();
                body["titleOptions"] = json!({"prefix": with.title});
                format!("{V1}/content/{id}/pagehierarchy/copy")
            }
            false => {
                body["destination"] = json!({"type": "parent_content", "value": below.to_string()});
                body["pageTitle"] = title.into();
                format!("{V1}/content/{id}/copy")
            }
        };
        let Some(answer) = to.write(edit, Method::POST, &path, &body)? else {
            return Ok(Next::Dropped);
        };
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        match is_tree {
            true => now.task.id = answer["id"].as_str().map(String::from),
            false => now.made = id_in(&answer["id"]),
        }
        if now.made.is_none() && now.task.id.is_none() {
            return Err(Asked::Unexpected("a copy without an id".into()).into());
        }
        set_progress(&to.store.db, edit.id, &now)?;
        Ok(Next::Done)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        if now.made.is_some() || now.task.id.is_some() {
            return Ok(Arrived::Yes);
        }
        if now.before.is_none() {
            return Ok(Arrived::No);
        }
        // The task first: while that runs, the copy isn't whole.
        let is_running = to.find_task(RUNNER, &mut now.task)?;
        if !is_running {
            now.made = to.find_copy(&now)?;
        }
        set_progress(&to.store.db, edit.id, &now)?;
        Ok(match is_running || now.made.is_some() {
            true => Arrived::Yes,
            false => Arrived::NotYet,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let data: Data = read_data(edit)?;
        let mut now: Progress = progress(&to.store.db, edit.id)?.unwrap_or_default();
        if now.made.is_none() {
            let went = to.how_it_goes(&mut now.task)?;
            set_progress(&to.store.db, edit.id, &now)?;
            to.way.tell(WikiEvent::Edits);
            let task = match went {
                Went::On(next) => return Ok(next),
                Went::Done(task) => task,
            };
            let made = task.as_ref().and_then(|it| it.made);
            // After a lost answer it took a task that was new. This person can have started that one
            // in the browser.
            if now.task.is_found
                && !match made {
                    Some(made) => to.is_our_copy(&now, made)?,
                    None => false,
                }
            {
                now.task.before.extend(now.task.id.take());
                now.task.is_found = false;
                set_progress(&to.store.db, edit.id, &now)?;
                return Ok(Next::Later(Duration::ZERO));
            }
            if let Some(task) = task.as_ref().filter(|it| !it.successful) {
                // Trying again starts a new one.
                set_progress(&to.store.db, edit.id, &Progress::default())?;
                return Ok(refuse(Why::Said(task.errors.join(" "))));
            }
            now.made = match made {
                Some(made) => Some(made),
                None => to.find_copy(&now)?,
            };
            if now.made.is_none() {
                // Confluence forgot the task. Trying again starts a new one.
                set_progress(&to.store.db, edit.id, &Progress::default())?;
                return Ok(Next::Stop(WikiState::Unsure));
            }
            set_progress(&to.store.db, edit.id, &now)?;
        }
        if let Some(made) = now.made {
            if let Some(next) = to.put_in_place(edit, &data, &mut now, made)? {
                return Ok(next);
            }
            to.refresh(made)?;
            let parent = to.store.content(made)?.and_then(|it| it.parent);
            if let Some(parent) = parent {
                to.refresh_children(parent)?;
            }
        }
        // What is below it comes with the changes.
        to.wake(Part::Changes);
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

/// Confluence puts a number behind a title that is there already.
fn is_title(wanted: &str, made: &str) -> bool {
    let number = made.strip_prefix(wanted).map(|it| {
        let it = it.strip_prefix(" (").and_then(|it| it.strip_suffix(')'));
        it.is_some_and(|it| it.parse::<u32>().is_ok())
    });
    made == wanted || number == Some(true)
}

impl WikiSyncer {
    fn copy_goal(&mut self, to: &Target) -> Result<Result<Goal, Next>, Halt> {
        let home = self.store.space(to.space)?.and_then(|it| it.home);
        let parent = to.parent.or(home);
        self.goal(&Target {
            parent,
            before: None,
            ..to.clone()
        })
    }

    fn is_our_copy(&mut self, now: &Progress, made: u64) -> Result<bool, Halt> {
        let page = self.look_in_tree(made)?;
        Ok(page.is_ok_and(|it| it.parent == Some(now.below) && is_title(&now.title, &it.title)))
    }

    fn find_copy(&mut self, now: &Progress) -> Result<Option<u64>, Halt> {
        let Ok(parent) = self.look_in_tree(now.below)? else {
            return Ok(None);
        };
        let before = now.before.clone().unwrap_or_default();
        let me = self.way.site.account_id().to_string();
        for it in self.ask(|client| children(client, parent.kind, parent.id))? {
            if !before.contains(&it.id)
                && is_title(&now.title, &it.title)
                && let Some((made, _)) = self.look_anywhere(it.id)?
                && made.made_by.as_deref() == Some(&me)
            {
                return Ok(Some(it.id));
            }
        }
        Ok(None)
    }

    /// For "Keep it restricted": the copy gets its restrictions, and then goes to its place and gets
    /// its title.
    fn put_in_place(
        &mut self,
        edit: &WikiEdit,
        data: &Data,
        now: &mut Progress,
        made: u64,
    ) -> Result<Option<Next>, Halt> {
        let Some(sight) = now.keep.clone() else {
            return Ok(None);
        };
        if !now.is_kept {
            let stop = self.keep_restricted(edit, made, &sight)?;
            if stop.is_some() {
                return Ok(stop);
            }
            now.is_kept = true;
            set_progress(&self.store.db, edit.id, now)?;
        }
        let page = match self.look_in_tree(made)? {
            Ok(page) => page,
            // Someone took it away.
            Err(_) => return Ok(None),
        };
        if page.parent == Some(now.below) {
            let goal = match self.copy_goal(&data.to)? {
                Ok(goal) => goal,
                Err(next) => return Ok(Some(next)),
            };
            if goal.parent.map(|it| it.1) != Some(now.below) {
                let next = self.write_move(edit, made, &goal)?;
                if !matches!(next, Next::Done) {
                    return Ok(Some(next));
                }
            }
        }
        self.name_copy(edit, &page, &now.title)
    }

    /// Next to the first one it got a number, which it may not need in its own place.
    fn name_copy(
        &mut self,
        edit: &WikiEdit,
        page: &Content,
        title: &str,
    ) -> Result<Option<Next>, Halt> {
        let Ok(page) = self.look_in_tree(page.id)? else {
            return Ok(None);
        };
        if page.title == title || page.kind != Kind::Page {
            return Ok(None);
        }
        if self.title_taken(&page, title, &[])?.is_some() {
            return Ok(None);
        }
        let path = format!("{V2}/pages/{}/title", page.id);
        let body = json!({"status": "current", "title": title});
        Ok(match self.write(edit, Method::PUT, &path, &body)? {
            Some(_) => None,
            None => Some(Next::Dropped),
        })
    }
}

impl Store {
    /// Copies something to below another, or below the home page of a space. It isn't in the tree
    /// until Confluence made it.
    pub fn copy(
        &mut self,
        id: u64,
        to: &Target,
        with: &CopyWith,
        agreed: &Agreed,
        now: DateTime<Utc>,
    ) -> Result<Result<Option<i64>, NotNow>, StoreError> {
        let id = self.real_id(id)?;
        if is_new(id) {
            return Ok(Err(NotNow::OnlyHere));
        }
        let change = self.change()?;
        // As in `send`: everything but one page gets words in front, and those can end with a space.
        let kind = read_content(&change, id)?.map(|it| it.kind);
        let is_prefix = with.children || kind.is_some_and(|it| it != Kind::Page);
        // Two copies are two changes, also when they are the same.
        let about = now.timestamp_micros().to_string();
        let with = CopyWith {
            title: match is_prefix {
                true => with.title.clone(),
                false => with.title.trim().into(),
            },
            ..with.clone()
        };
        let data = json!({"to": to, "with": with, "agreed": agreed});
        let made = add(&change, id, (COPY, &about), data, now)?;
        change.commit()?;
        Ok(Ok(made))
    }
}
