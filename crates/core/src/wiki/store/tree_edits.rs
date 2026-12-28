//! The tree with the changes that Confluence doesn't have yet, and where something was before it went
//! to the trash.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::{
    Store,
    content::{Lock, Node, put_content, read_content, read_nodes, read_space_of},
    edits::edits_of_steps,
    from_json,
    layout::Feature,
    new::real_id,
    to_json,
};
use crate::{
    store::StoreError,
    wiki::{
        Content, Kind, Life,
        edits::{
            ARCHIVE, COPY, MOVE, Only, PURGE, RESTORE, Sight, TRASH, Target, WikiEdit, WikiState,
        },
    },
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "where trashed content was",
        "CREATE TABLE was_at (content INTEGER PRIMARY KEY, data TEXT NOT NULL);",
    )],
    forget: &["DELETE FROM was_at WHERE content IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[("was_at", "1")],
};

/// Where something was when this computer put it in the trash.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct WasAt {
    pub place: Target,
    /// Who could see it.
    pub sight: Sight,
    /// What was directly below it, in order.
    pub children: Vec<u64>,
    /// Of a smart link.
    pub url: Option<String>,
    /// When it went.
    pub at: DateTime<Utc>,
    /// It came back, and something above it didn't. This stays until that is there too, because
    /// then it goes back into that, and so does what was below it.
    pub is_back: bool,
}

/// How long Jirst relies on what it knows about something in the trash. Someone can bring it back,
/// put it elsewhere and throw it away again, and Confluence shows nothing of that.
const SURE: TimeDelta = TimeDelta::minutes(10);

pub(crate) fn forget_was_at(db: &Connection, id: u64) -> Result<(), StoreError> {
    db.execute("DELETE FROM was_at WHERE content = ?1", [id as i64])?;
    Ok(())
}

/// Something is in the tree, so where it was doesn't count any more. Not while this computer puts it
/// in the trash or brings it back.
pub(super) fn is_in_tree(db: &Connection, id: u64) -> Result<(), StoreError> {
    let sql = "DELETE FROM was_at WHERE content = ?1 AND NOT json_extract(data, '$.is_back')
                   AND NOT EXISTS (SELECT 1 FROM edit WHERE content = ?1 AND step IN (?2, ?3))";
    db.prepare_cached(sql)?
        .execute(params![id as i64, TRASH, RESTORE])?;
    Ok(())
}

pub(crate) fn was_at(db: &Connection, id: u64) -> Result<Option<WasAt>, StoreError> {
    let mut query = db.prepare_cached("SELECT data FROM was_at WHERE content = ?1")?;
    let data = query.query_row([id as i64], |row| row.get::<_, String>(0));
    data.optional()?.map(|it| from_json(&it)).transpose()
}

fn all_was_at(db: &Connection) -> Result<Vec<(u64, WasAt)>, StoreError> {
    let mut query = db.prepare_cached("SELECT content, data FROM was_at ORDER BY content")?;
    let all = query.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    let all = all.collect::<rusqlite::Result<Vec<_>>>()?.into_iter();
    all.map(|(id, data)| Ok((id as u64, from_json(&data)?)))
        .collect()
}

/// What came back before this, and was directly below it.
fn waits_for(db: &Connection, id: u64) -> Result<Vec<(u64, WasAt)>, StoreError> {
    let mut all = all_was_at(db)?;
    all.retain(|(_, it)| it.is_back && it.place.parent == Some(id));
    Ok(all)
}

fn set_was_at(db: &Connection, id: u64, was: &WasAt) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO was_at (content, data) VALUES (?1, ?2)";
    db.execute(sql, params![id as i64, to_json(was)?])?;
    Ok(())
}

/// Where things are in the trees. It reads each tree once.
#[derive(Default)]
pub(crate) struct Places {
    spaces: HashSet<u64>,
    all: HashMap<u64, Target>,
}

impl Places {
    pub fn of(&mut self, store: &Store, id: u64) -> Result<Option<Target>, StoreError> {
        let id = real_id(&store.db, id)?;
        if !self.all.contains_key(&id)
            && let Some(space) = store.space_shown(id)?
            && self.spaces.insert(space)
        {
            let tree = store.tree(space)?;
            // Those with the same parent follow each other in the order of the tree.
            let mut last = HashMap::new();
            for node in tree.rows.iter().chain(&tree.other).rev() {
                let parent = node.parent;
                let before = last.insert(parent, node.id);
                let place = Target {
                    space,
                    parent,
                    before,
                };
                self.all.insert(node.id, place);
            }
        }
        Ok(self.all.get(&id).cloned())
    }
}

impl Store {
    pub(crate) fn was_at(&self, id: u64) -> Result<Option<WasAt>, StoreError> {
        was_at(&self.db, id)
    }

    /// `None` when it is back.
    pub(crate) fn set_was_at(&mut self, id: u64, was: Option<&WasAt>) -> Result<(), StoreError> {
        match was {
            Some(was) => set_was_at(&self.db, id, was),
            None => forget_was_at(&self.db, id),
        }
    }

    /// Who could see something before it went to the trash. With something unknown in it when
    /// nobody can be sure.
    pub(crate) fn sight_before(
        &self,
        id: u64,
        space: u64,
        now: DateTime<Utc>,
    ) -> Result<Sight, StoreError> {
        let was = self.was_at(id)?;
        let is_sure =
            |it: &WasAt| !it.is_back && (TimeDelta::zero()..SURE).contains(&(now - it.at));
        let is_sure = was.as_ref().is_some_and(is_sure);
        let only = Vec::new();
        let mut sight = was.map_or(Sight { space, only }, |it| it.sight);
        if !is_sure {
            sight.only.push(Only::Unknown(id));
        }
        Ok(sight)
    }

    /// Confluence gave a folder or smart link another id when it came back.
    pub(crate) fn is_made_again(&mut self, was: u64, id: u64) -> Result<(), StoreError> {
        let change = self.change()?;
        for (content, mut it) in all_was_at(&change)? {
            let ids = it.children.iter_mut();
            let ids = ids.chain(it.place.parent.iter_mut());
            for it in ids.chain(it.place.before.iter_mut()) {
                if *it == was {
                    *it = id;
                }
            }
            set_was_at(&change, content, &it)?;
        }
        Ok(change.commit()?)
    }

    pub(crate) fn waits_for(&self, id: u64) -> Result<Vec<(u64, WasAt)>, StoreError> {
        waits_for(&self.db, id)
    }

    /// It is back, as `id`. When everything above it is too, nobody needs to know any more where it
    /// was, nor where those below it were that waited for this.
    pub(crate) fn is_back(&mut self, was: u64, id: u64) -> Result<(), StoreError> {
        let change = self.change()?;
        let Some(mut it) = was_at(&change, was)? else {
            return Ok(());
        };
        forget_was_at(&change, was)?;
        let above = it.place.parent.map(|it| was_at(&change, it)).transpose()?;
        if above.flatten().is_some() {
            it.is_back = true;
            set_was_at(&change, id, &it)?;
        } else {
            let mut done = vec![id];
            while let Some(id) = done.pop() {
                for (below, _) in waits_for(&change, id)? {
                    forget_was_at(&change, below)?;
                    done.push(below);
                }
            }
        }
        Ok(change.commit()?)
    }

    /// Where it is in the tree, with what waits to be sent. `None` for a blog post and for what
    /// isn't in the tree.
    pub fn place_of(&self, id: u64) -> Result<Option<Target>, StoreError> {
        Places::default().of(self, id)
    }

    /// The same of several, which reads the tree only once.
    pub fn places_of(&self, ids: &[u64]) -> Result<Vec<(u64, Target)>, StoreError> {
        let mut places = Places::default();
        let all = ids
            .iter()
            .map(|id| Ok(places.of(self, *id)?.map(|it| (*id, it))));
        all.filter_map(Result::transpose).collect()
    }

    /// Which of these someone moved again, after a move from the first places to the second.
    pub fn moved_since(
        &self,
        was: &[(u64, Target)],
        put: &[(u64, Target)],
    ) -> Result<HashSet<u64>, StoreError> {
        let was: HashMap<u64, &Target> = was.iter().map(|(id, it)| (*id, it)).collect();
        let mut places = Places::default();
        let mut moved = HashSet::new();
        for (id, put) in put {
            let Some(now) = places.of(self, *id)? else {
                continue;
            };
            let mut parent = put.parent;
            if let Some(it) = parent {
                // A new folder can have its real id by now.
                let real = real_id(&self.db, it)?;
                // Without its parent it went up by itself.
                if places.of(self, real)?.is_none() {
                    continue;
                }
                parent = Some(real);
            }
            // It is back already when Confluence refused the move.
            let is_back = |it: &&Target| (it.space, it.parent) == (now.space, now.parent);
            if (now.space, now.parent) != (put.space, parent) && !was.get(id).is_some_and(is_back) {
                moved.insert(*id);
            }
        }
        Ok(moved)
    }

    /// The space that it is in once everything is sent.
    pub fn space_shown(&self, id: u64) -> Result<Option<u64>, StoreError> {
        let id = real_id(&self.db, id)?;
        let mut up = id;
        let moves = moves(&self.db)?;
        let mut seen = HashSet::new();
        // The last move of itself or of something above it decides.
        while seen.insert(up) {
            let last = moves.iter().rev().find(|(it, _)| *it == up);
            if let Some((_, to)) = last {
                return Ok(Some(to.space));
            }
            match read_content(&self.db, up)?.and_then(|it| it.parent) {
                Some(parent) => up = parent,
                None => break,
            }
        }
        read_space_of(&self.db, id)
    }

    /// Everything below it in the copy.
    pub(crate) fn below(&self, id: u64) -> Result<Vec<u64>, StoreError> {
        below(&self.db, id)
    }

    /// The trash of a space, from what Confluence `listed`: with what goes there now, and without
    /// what comes back or goes for good. What waits is first.
    pub fn in_trash(&self, space: u64, listed: Vec<Content>) -> Result<Vec<Content>, StoreError> {
        let (mut all, mut new) = (listed, Vec::new());
        let edits = edits_of_steps(&self.db, &[TRASH, RESTORE, PURGE])?;
        for edit in edits.into_iter().filter(is_going) {
            let id = edit.content;
            if edit.step != TRASH {
                all.retain(|it| it.id != id);
                new.retain(|it: &Content| it.id != id);
            } else if let Some(it) = self.content(id)?.filter(|it| it.space == space)
                && !all.iter().any(|it| it.id == id)
            {
                new.push(it);
            }
        }
        new.append(&mut all);
        Ok(new)
    }
}

pub(crate) fn below(db: &Connection, id: u64) -> Result<Vec<u64>, StoreError> {
    let sql = "WITH RECURSIVE below (id) AS (
            SELECT id FROM content WHERE parent = ?1
            UNION SELECT content.id FROM content JOIN below ON content.parent = below.id)
        SELECT id FROM below WHERE id <> ?1";
    let mut query = db.prepare_cached(sql)?;
    let all = query.query_map([id as i64], |row| Ok(row.get::<_, i64>(0)? as u64))?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

/// Puts a new folder or smart link in the copy.
pub(crate) fn put_new(change: &Transaction, new: &Content) -> Result<(), StoreError> {
    put_content(change, new).map(drop)
}

/// It isn't made after all. What was put below it goes where it was.
pub(crate) fn drop_new(change: &Transaction, id: u64) -> Result<(), StoreError> {
    let parent = read_content(change, id)?.and_then(|it| it.parent);
    let sql = "UPDATE content SET parent = ?2 WHERE parent = ?1";
    change.execute(sql, params![id as i64, parent.map(|it| it as i64)])?;
    change.execute("DELETE FROM content WHERE id = ?1", [id as i64])?;
    change.execute("DELETE FROM words WHERE rowid = ?1", [id as i64])?;
    wake_moves(change)
}

/// What goes to a place that Confluence doesn't have waits for that. See `goal`.
pub(super) fn wake_moves(change: &Transaction) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET next_try = NULL WHERE step IN (?1, ?2) AND state = 'waiting'";
    change.execute(sql, [MOVE, COPY])?;
    Ok(())
}

pub(super) fn is_going(edit: &WikiEdit) -> bool {
    matches!(edit.state, WikiState::Waiting | WikiState::Sending)
}

impl Store {
    /// What is on its way to the trash or the archive.
    pub(crate) fn leaving(&self) -> Result<HashMap<u64, Life>, StoreError> {
        let mut all = HashMap::new();
        let edits = edits_of_steps(&self.db, &[TRASH, ARCHIVE, RESTORE])?;
        for edit in edits.into_iter().filter(is_going) {
            match &*edit.step {
                TRASH => {
                    all.insert(edit.content, Life::Trashed);
                    continue;
                }
                RESTORE => {
                    all.remove(&edit.content);
                    continue;
                }
                _ => {}
            }
            let ids = edit.data["ids"].as_array().into_iter().flatten();
            all.extend(ids.filter_map(|it| Some((it.as_u64()?, Life::Archived))));
        }
        Ok(all)
    }
}

fn moves(db: &Connection) -> Result<Vec<(u64, Target)>, StoreError> {
    let all = edits_of_steps(db, &[MOVE])?.into_iter().filter(is_going);
    let mut found = Vec::new();
    for edit in all {
        // One that can't be read never goes out.
        if let Ok(to) = serde_json::from_value::<Target>(edit.data["to"].clone()) {
            found.push((edit.content, to));
        }
    }
    Ok(found)
}

/// The nodes of a space in the order of their siblings, after all that waits to be sent.
pub(super) fn with_edits(
    db: &Connection,
    space: u64,
    nodes: Vec<Node>,
) -> Result<Vec<Node>, StoreError> {
    let steps = [MOVE, TRASH, ARCHIVE, RESTORE];
    let mut edits = edits_of_steps(db, &steps)?;
    edits.retain(is_going);
    if edits.is_empty() {
        return Ok(nodes);
    }
    let mut on = Changed::default();
    on.add(space, nodes);
    // A whole branch can come in from another space.
    for edit in &edits {
        let from = read_space_of(db, edit.content)?;
        for other in from.into_iter().chain(edit.data["to"]["space"].as_u64()) {
            if !on.spaces.contains(&other) {
                on.add(other, read_nodes(db, other)?);
            }
        }
    }
    for edit in &edits {
        let id = edit.content;
        match &*edit.step {
            MOVE => {
                if let Ok(mut to) = serde_json::from_value::<Target>(edit.data["to"].clone()) {
                    to.parent = to.parent.map(|it| real_id(db, it)).transpose()?;
                    to.before = to.before.map(|it| real_id(db, it)).transpose()?;
                    on.put(id, &to);
                }
            }
            TRASH => on.leave(id, None),
            ARCHIVE => {
                let ids = edit.data["ids"].as_array().into_iter().flatten();
                for id in ids.filter_map(|it| it.as_u64()) {
                    on.leave(id, Some(Life::Archived));
                }
            }
            _ => {
                // First what it goes back into.
                let mut up = vec![id];
                while let Some(was) = was_at(db, up[up.len() - 1])?
                    && let Some(parent) = was.place.parent
                    && !up.contains(&parent)
                    && edits
                        .iter()
                        .any(|it| it.step == RESTORE && it.content == parent)
                {
                    up.push(parent);
                }
                for id in up.into_iter().rev() {
                    on.restore(db, id)?;
                }
            }
        }
    }
    Ok(on.nodes_of(space))
}

#[derive(Default)]
struct Changed {
    spaces: HashSet<u64>,
    /// With its space.
    nodes: HashMap<u64, (u64, Node)>,
    /// In order. What is at the top is by its space.
    below: BTreeMap<(Option<u64>, u64), Vec<u64>>,
    archived: Vec<u64>,
}

fn key(space: u64, parent: Option<u64>) -> (Option<u64>, u64) {
    (parent, if parent.is_none() { space } else { 0 })
}

impl Changed {
    fn add(&mut self, space: u64, nodes: Vec<Node>) {
        self.spaces.insert(space);
        for node in nodes {
            match node.status {
                Life::Archived => self.archived.push(node.id),
                _ => {
                    let siblings = self.below.entry(key(space, node.parent));
                    siblings.or_default().push(node.id);
                }
            }
            self.nodes.insert(node.id, (space, node));
        }
    }

    fn parent(&self, id: u64) -> Option<u64> {
        self.nodes.get(&id)?.1.parent
    }

    fn is_below(&self, id: u64, top: u64) -> bool {
        let mut seen = HashSet::new();
        let mut up = Some(id);
        while let Some(it) = up.filter(|it| seen.insert(*it)) {
            if it == top {
                return true;
            }
            up = self.parent(it);
        }
        false
    }

    /// Takes it from its siblings, and tells where it was among them.
    fn take(&mut self, id: u64) -> Option<usize> {
        let (space, node) = self.nodes.get(&id)?;
        let siblings = self.below.get_mut(&key(*space, node.parent))?;
        let at = siblings.iter().position(|it| *it == id)?;
        siblings.remove(at);
        Some(at)
    }

    fn put(&mut self, id: u64, to: &Target) {
        // Someone moved the new parent below this one. Confluence refuses it then.
        let is_loop = to.parent.is_some_and(|it| self.is_below(it, id));
        if is_loop || !self.nodes.contains_key(&id) || self.take(id).is_none() {
            return;
        }
        self.place(id, to);
    }

    fn place(&mut self, id: u64, to: &Target) {
        let siblings = self.below.entry(key(to.space, to.parent)).or_default();
        let at = to
            .before
            .and_then(|it| siblings.iter().position(|at| *at == it));
        siblings.insert(at.unwrap_or(siblings.len()), id);
        let mut all = vec![id];
        while let Some(it) = all.pop() {
            if let Some((space, _)) = self.nodes.get_mut(&it)
                && *space != to.space
            {
                *space = to.space;
                all.extend(self.below.get(&(Some(it), 0)).into_iter().flatten());
            }
        }
        if let Some((_, node)) = self.nodes.get_mut(&id) {
            node.parent = to.parent;
        }
    }

    /// Out of the tree. What is below it moves up, in its place.
    fn leave(&mut self, id: u64, status: Option<Life>) {
        if status.is_none() && self.archived.contains(&id) {
            self.archived.retain(|it| *it != id);
            self.nodes.remove(&id);
            return;
        }
        let Some(at) = self.take(id) else {
            return;
        };
        let (space, parent) = (self.nodes[&id].0, self.parent(id));
        let up = self.below.remove(&(Some(id), 0)).unwrap_or_default();
        for it in &up {
            if let Some((_, node)) = self.nodes.get_mut(it) {
                node.parent = parent;
            }
        }
        let siblings = self.below.entry(key(space, parent)).or_default();
        siblings.splice(at..at, up);
        match status {
            Some(status) => {
                if let Some((_, node)) = self.nodes.get_mut(&id) {
                    node.status = status;
                }
                self.archived.push(id);
            }
            None => drop(self.nodes.remove(&id)),
        }
    }

    /// Back from the trash, where it was or below the home page.
    fn restore(&mut self, db: &Connection, id: u64) -> Result<(), StoreError> {
        let Some(it) = read_content(db, id)? else {
            return Ok(());
        };
        if self.nodes.contains_key(&id) || matches!(it.kind, Kind::Blog) {
            return Ok(());
        }
        let was = was_at(db, id)?;
        let is_there = |id: &u64| self.nodes.contains_key(id);
        let place = was.as_ref().map(|it| it.place.clone());
        let place = place.filter(|it| it.parent.as_ref().is_none_or(is_there));
        let home = super::read_space(db, it.space)?.and_then(|it| it.home);
        let to = place.unwrap_or(Target {
            space: it.space,
            parent: home,
            before: None,
        });
        let node = Node {
            id,
            kind: it.kind,
            parent: to.parent,
            level: 0,
            lock: Lock::of(it.limits.as_ref()),
            changed: it.changed(),
            title: it.title,
            status: Life::Current,
            live: it.live,
            emoji: it.extras.and_then(|it| it.emoji),
        };
        self.nodes.insert(id, (to.space, node));
        self.place(id, &to);
        let Some(was) = was else {
            return Ok(());
        };
        let is_back = to.parent == was.place.parent;
        for child in was.children.into_iter().filter(|_| is_back) {
            // Whoever moved it meanwhile meant that.
            if self.nodes.contains_key(&child) && self.parent(child) == to.parent {
                let to = Target {
                    space: to.space,
                    parent: Some(id),
                    before: None,
                };
                self.put(child, &to);
            }
        }
        // Those that came back before this go into it, with what was below them.
        let (mut above, mut seen) = (vec![id], HashSet::new());
        while let Some(top) = above.pop() {
            for (below, was) in waits_for(db, top)? {
                if !seen.insert(below) || home.is_none() {
                    continue;
                }
                above.push(below);
                if self.parent(below) == home {
                    self.put(below, &was.place);
                }
                if self.parent(below) != Some(top) {
                    continue;
                }
                let to = Target {
                    space: to.space,
                    parent: Some(below),
                    before: None,
                };
                for child in was.children {
                    if self.parent(child) == Some(top) {
                        self.put(child, &to);
                    }
                }
            }
        }
        Ok(())
    }

    fn nodes_of(mut self, space: u64) -> Vec<Node> {
        let order = std::mem::take(&mut self.below).into_values().flatten();
        let order: Vec<u64> = order.chain(std::mem::take(&mut self.archived)).collect();
        let mut one = |id| {
            let (its, node) = self.nodes.remove(&id)?;
            (its == space).then_some(node)
        };
        order.into_iter().filter_map(&mut one).collect()
    }
}

/// For the ids that someone chose: in the order of the tree, each once.
pub(crate) fn sorted(store: &Store, ids: &[u64]) -> Result<Vec<u64>, StoreError> {
    let mut all = Vec::new();
    for id in ids {
        let id = real_id(&store.db, *id)?;
        if !all.contains(&id) {
            all.push(id);
        }
    }
    if all.len() < 2 {
        return Ok(all);
    }
    let mut spaces = Vec::new();
    for id in &all {
        let space = store.space_shown(*id)?;
        if !spaces.contains(&space) {
            spaces.push(space);
        }
    }
    let mut order = HashMap::new();
    for space in spaces.into_iter().flatten() {
        let tree = store.tree(space)?;
        for node in tree.rows.iter().chain(&tree.other).chain(&tree.archived) {
            order.insert(node.id, order.len());
        }
    }
    all.sort_by_key(|it| order.get(it).copied().unwrap_or(usize::MAX));
    Ok(all)
}
