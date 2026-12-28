//! Another place in the tree, also in another space. What is below it goes along.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Agreed, Arrived, CREATE, MAKE, MOVE, Next, NotNow, Step, Why, WikiEdit, WikiState, add,
    audience::What, read_data, refuse,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Content, Kind, Life, Store,
        calls::tree::{self, Child, above, children},
        store::{
            Places, all_below, edits as rows, put_content, read_content, read_space, real_id,
            sorted,
        },
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

/// Where something goes in the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub space: u64,
    /// `None` is next to the overview, where Confluence doesn't show it in the tree.
    pub parent: Option<u64>,
    /// The sibling that it goes in front of. At the end without one.
    pub before: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Data {
    to: Target,
    from: Target,
    agreed: Agreed,
}

pub(super) struct Move;

/// How long Confluence can still give what was there before a change.
const SOON: Duration = Duration::from_secs(2);

pub(super) fn is_soon(edit: &WikiEdit, now: DateTime<Utc>) -> bool {
    let last = edit.last_try;
    edit.may_have_arrived && last.is_none_or(|at| now - at < TimeDelta::minutes(2))
}

/// A place as the site has it now.
#[derive(Clone)]
pub(super) struct Goal {
    pub space: u64,
    pub parent: Option<(Kind, u64)>,
    /// Among the children of that parent. `None` for the end.
    pub before: Option<u64>,
}

impl Step for Move {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let data: Data = read_data(edit)?;
        let id = edit.content;
        let page = match to.look_in_tree(id)? {
            Ok(page) => page,
            Err(why) => return Ok(refuse(why)),
        };
        let goal = match to.goal(&data.to)? {
            Ok(goal) => goal,
            Err(next) => return Ok(next),
        };
        if let Some((kind, parent)) = goal.parent
            && (parent == id
                || to
                    .ask(|client| above(client, kind, parent))?
                    .iter()
                    .any(|it| it.1 == id))
        {
            return Ok(refuse(Why::IntoItself));
        }
        if to.is_there(&page, &goal)? {
            return Ok(Next::Done);
        }
        let what = What::Move {
            it: (page.kind, id),
            from: page.space,
            space: goal.space,
            below: goal.parent,
        };
        if let Some(next) = to.may_go(edit, &what)? {
            return Ok(next);
        }
        to.write_move(edit, id, &goal)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let data: Data = read_data(edit)?;
        let (Ok(page), Ok(goal)) = (to.look_in_tree(edit.content)?, to.goal(&data.to)?) else {
            // It says why.
            return Ok(Arrived::No);
        };
        if to.is_there(&page, &goal)? {
            return Ok(Arrived::Yes);
        }
        let now = (page.space, page.parent);
        Ok(match (now, goal.parent.map(|it| it.1)) {
            (now, _) if now == (data.from.space, data.from.parent) => Arrived::NotYet,
            // Someone put another one in between.
            (now, parent) if now == (goal.space, parent) => Arrived::Yes,
            // Someone moved it, before or after this did.
            _ => Arrived::Unknown,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let data: Data = read_data(edit)?;
        let was = to.store.content(edit.content)?.map(|it| it.space);
        to.refresh(edit.content)?;
        let Some(now) = to.store.content(edit.content)? else {
            return Ok(Next::Done);
        };
        let is_old = (now.space, now.parent) == (data.from.space, data.from.parent)
            && (data.from.space, data.from.parent) != (data.to.space, data.to.parent);
        if is_old && is_soon(edit, to.now()) {
            return Ok(Next::Later(SOON));
        }
        if was != Some(now.space) {
            to.below_follows(&now)?;
        }
        if let Some(parent) = now.parent {
            to.refresh_children(parent)?;
        }
        Ok(Next::Done)
    }

    fn replace(&self, old: &Value, new: &mut Value) -> bool {
        new["from"] = old["from"].clone();
        new["from"] != new["to"]
    }
}

/// Whether fewer people see it where this move brings it than in `from`, or others, as far as the
/// copy knows.
pub(super) fn hides(
    change: &Transaction,
    edit: &WikiEdit,
    from: &Value,
) -> Result<bool, StoreError> {
    if edit.step != MOVE {
        return Ok(false);
    }
    let from = Target::deserialize(from);
    let (Ok(Data { to, .. }), Ok(from)) = (read_data(edit), from) else {
        return Ok(true);
    };
    // `None` in it is one that the copy doesn't have.
    let above = |mut up: Option<u64>| -> Result<Vec<(u64, Option<Content>)>, StoreError> {
        let mut all: Vec<(u64, Option<Content>)> = Vec::new();
        while let Some(id) = up.map(|it| real_id(change, it)).transpose()?
            && all.iter().all(|it| it.0 != id)
        {
            let row = read_content(change, id)?;
            up = row.as_ref().and_then(|it| it.parent);
            all.push((id, row));
        }
        Ok(all)
    };
    let is_open = |it: &Option<Content>| {
        let limits = it.as_ref().and_then(|it| it.limits.as_ref());
        limits.is_some_and(|it| it.view.is_everyone())
    };
    let old = above(from.parent)?;
    let mut new = above(to.parent)?.into_iter();
    Ok(to.space != from.space
        || new.any(|(id, it)| !is_open(&it) && old.iter().all(|other| other.0 != id)))
}

impl WikiSyncer {
    /// Something in the tree as the site has it now, and the copy too. An error says why it can't
    /// be changed.
    pub(super) fn look_in_tree(&mut self, id: u64) -> Result<Result<Content, Why>, Halt> {
        if self.store.known_kind(id)? == Some(Kind::Slides) {
            return Ok(Err(Why::InBrowser));
        }
        let Some((page, _)) = self.look_anywhere(id)? else {
            return Ok(Err(Why::Gone));
        };
        if page.status == Life::Trashed {
            return Ok(Err(Why::Trashed));
        }
        Ok(Ok(page))
    }

    /// Finds a place. An error says what to do with the change that wants to go there.
    pub(super) fn goal(&mut self, to: &Target) -> Result<Result<Goal, Next>, Halt> {
        let Some(parent) = to.parent else {
            return Ok(Ok(Goal {
                space: to.space,
                parent: None,
                before: None,
            }));
        };
        let parent = self.store.real_id(parent)?;
        if is_new(parent) {
            // It waits for those above it too.
            let (mut up, mut seen, mut wait) = (Some(parent), Vec::new(), 5);
            while let Some(id) = up.filter(|it| is_new(*it) && !seen.contains(it)) {
                let edits = rows::edits_of(&self.store.db, id)?;
                let mut edits = edits.iter();
                let coming = edits.find(|it| [MAKE, CREATE].contains(&&*it.step));
                match coming.map(|it| &it.state) {
                    Some(WikiState::Waiting | WikiState::Sending) => {}
                    // Someone has to look at that first, and `wake_moves` wakes this one after it.
                    Some(_) => wait = 300,
                    None if id == parent => return Ok(Err(refuse(Why::NoPlace))),
                    None => {}
                }
                seen.push(id);
                up = self.store.content(id)?.and_then(|it| it.parent);
            }
            return Ok(Err(Next::Later(Duration::from_secs(wait))));
        }
        let parent = match self.look_in_tree(parent)? {
            Ok(it) if it.kind != Kind::Blog && it.status != Life::Archived => it,
            _ => return Ok(Err(refuse(Why::NoPlace))),
        };
        let before = to.before.map(|it| self.store.real_id(it)).transpose()?;
        let before = match before {
            None => None,
            Some(before) => {
                let (kind, id) = (parent.kind, parent.id);
                let all = self.ask(|client| children(client, kind, id))?;
                Some(before).filter(|it| all.iter().any(|child| child.id == *it))
            }
        };
        Ok(Ok(Goal {
            // Someone can have moved it to another space.
            space: parent.space,
            parent: Some((parent.kind, parent.id)),
            before,
        }))
    }

    pub(super) fn is_there(&mut self, page: &Content, goal: &Goal) -> Result<bool, Halt> {
        if (page.space, page.parent) != (goal.space, goal.parent.map(|it| it.1)) {
            return Ok(false);
        }
        let Some((kind, parent)) = goal.parent else {
            return Ok(true);
        };
        let all = self.ask(|client| children(client, kind, parent))?;
        let mut next = all.iter().skip_while(|it| it.id != page.id);
        let is_here = next.next().is_some();
        Ok(is_here && next.next().map(|it| it.id) == goal.before)
    }

    /// Doing it twice is the same as once.
    pub(super) fn write_move(
        &mut self,
        edit: &WikiEdit,
        id: u64,
        goal: &Goal,
    ) -> Result<Next, Halt> {
        let (how, target) = match (goal.before, goal.parent) {
            (Some(before), _) => ("before", before),
            (None, Some((_, parent))) => ("append", parent),
            (None, None) => {
                let home = self.store.space(goal.space)?.and_then(|it| it.home);
                let Some(home) = home.filter(|it| *it != id) else {
                    return Ok(refuse(Why::NoPlace));
                };
                ("after", home)
            }
        };
        let path = tree::move_at(id, how, target);
        Ok(match self.write(edit, Method::PUT, &path, &json!({}))? {
            Some(_) => Next::Done,
            None => Next::Dropped,
        })
    }

    /// Everything below it is in the same space.
    pub(super) fn below_follows(&mut self, top: &Content) -> Result<(), Halt> {
        let mut all = Vec::new();
        for id in self.store.below(top.id)? {
            // The row itself: what waits isn't in Confluence yet.
            if let Some(it) = read_content(&self.store.db, id)? {
                all.push(Content {
                    space: top.space,
                    ..it
                });
            }
        }
        self.put(&all)?;
        Ok(())
    }

    /// Gives the copy the children of this one in their order. Those that it doesn't have come with
    /// the changes.
    pub(super) fn refresh_children(&mut self, parent: u64) -> Result<(), Halt> {
        let Some(parent) = self.store.content(parent)? else {
            return Ok(());
        };
        if parent.kind == Kind::Slides || is_new(parent.id) {
            return Ok(());
        }
        let (kind, id) = (parent.kind, parent.id);
        let all = self.ask(|client| children(client, kind, id))?;
        let mut moved = Vec::new();
        for Child { id, position, .. } in all {
            // The row itself: what waits isn't in Confluence yet.
            if let Some(it) = read_content(&self.store.db, id)? {
                moved.push(Content {
                    space: parent.space,
                    parent: Some(parent.id),
                    position,
                    status: Life::Current,
                    ..it
                });
            }
        }
        self.put(&moved)?;
        self.way.tell(WikiEvent::Tree(parent.space));
        Ok(())
    }
}

impl Store {
    /// Moves these, in the order of the tree. What is below another one of them goes along with that.
    /// To undo it, move them to where they were, see [`place_of`](Store::place_of).
    pub fn move_to(
        &mut self,
        ids: &[u64],
        to: &Target,
        agreed: &Agreed,
        now: DateTime<Utc>,
    ) -> Result<Result<Vec<i64>, NotNow>, StoreError> {
        let all = sorted(self, ids)?;
        let mut now_at = Places::default();
        let mut above = Vec::new();
        let mut up = to.parent.map(|it| self.real_id(it)).transpose()?;
        while let Some(id) = up.filter(|it| !above.contains(it)) {
            above.push(id);
            up = now_at.of(self, id)?.and_then(|it| it.parent);
        }
        if all.iter().any(|it| above.contains(it)) {
            return Ok(Err(NotNow::IntoItself));
        }
        let mut to = to.clone();
        // The first one behind it that stays.
        while let Some(id) = to.before.filter(|it| all.contains(it)) {
            to.before = now_at.of(self, id)?.and_then(|it| it.before);
        }
        let mut places = Vec::new();
        'all: for id in &all {
            let Some(from) = now_at.of(self, *id)? else {
                return Ok(Err(NotNow::NotInTree));
            };
            let (mut up, mut seen) = (from.parent, Vec::new());
            while let Some(it) = up.filter(|it| !seen.contains(it)) {
                if all.contains(&it) {
                    continue 'all;
                }
                seen.push(it);
                up = now_at.of(self, it)?.and_then(|it| it.parent);
            }
            places.push((*id, from));
        }
        let change = self.change()?;
        let home = read_space(&change, to.space)?.and_then(|it| it.home);
        let mut made = Vec::new();
        for (id, from) in places {
            if is_new(id) {
                // It is made in the right place at once.
                let creating = rows::edits_of(&change, id)?;
                let creating = creating
                    .iter()
                    .find(|it| [MAKE, CREATE].contains(&&*it.step));
                let row = read_content(&change, id)?;
                let is_here = creating.is_none_or(|it| it.is_here());
                match row {
                    Some(row) if is_here => {
                        let parent = to.parent.map(|it| real_id(&change, it)).transpose()?;
                        let parent = match parent {
                            None if row.status == Life::Draft => home,
                            parent => parent,
                        };
                        // What is below something that is only here is only here too.
                        for below in all_below(&change, id)? {
                            if let Some(it) = read_content(&change, below)? {
                                let space = to.space;
                                put_content(&change, &Content { space, ..it })?;
                            }
                        }
                        let row = Content {
                            space: to.space,
                            parent,
                            ..row
                        };
                        put_content(&change, &row)?;
                        made.extend(creating.map(|it| it.id));
                        continue;
                    }
                    Some(_) => {}
                    None => return Ok(Err(NotNow::NoPlace)),
                }
            }
            let data = json!({"to": to, "from": from, "agreed": agreed});
            made.extend(add(&change, id, (MOVE, ""), data, now)?);
        }
        change.commit()?;
        Ok(Ok(made))
    }
}
