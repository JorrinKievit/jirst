//! Moving a work item to another space or work type, archiving, restoring and deleting it.

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ureq::http::Method;

use super::{
    Change, Edit, EditError, EditState, Step,
    create::item_in,
    fields, is_new,
    send::{Next, refuse},
    stored::{STILL_WORKING, delete, edits_of, read_edits, refresh_facts, write},
};
use crate::{
    api::{ApiError, messages, text},
    model::WorkItem,
    store::{OTHER_END, Store, StoreError, subtasks_of, work_item_in_jira},
    sync::{SyncError, Syncer},
};

/// Marks a work item that waits to be deleted. Nobody gets to see one with it.
const DELETED: &str = "jirst.deleted";
/// Where Jira says whether a work item is archived.
const ARCHIVED: &str = "softArchived";

/// How long until the next look at how far a move is. The first ones come soon, because one work
/// item takes about two seconds.
const LOOK: TimeDelta = TimeDelta::seconds(2);
const LOOK_LATER: TimeDelta = TimeDelta::seconds(15);
const SOON: TimeDelta = TimeDelta::minutes(1);
/// After this, the person decides what happens to a move that Jira doesn't finish.
const GIVE_UP: TimeDelta = TimeDelta::hours(1);

const STILL_MOVING: &str = "Jira is still not done after an hour, and may still move it";
const MOVE_STOPPED: &str = "Jira stopped before the move was done";
const NOT_ALLOWED: &str = "Jira didn't do this";

/// Where a work item moves to. Its sub-tasks go along.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveTo {
    /// As Jira gives them.
    pub space: Value,
    pub work_type: Value,
    /// For a sub-task.
    pub parent: Option<u64>,
    /// The ids of a status that isn't in the new workflow, and of the one that takes its place.
    /// Without any, Jira chooses.
    pub statuses: Vec<(String, String)>,
    /// What the new space requires, with the values as in [`Change::Field`].
    pub fields: Map<String, Value>,
    /// The task that does it in Jira. Sync fills this in.
    pub task: Option<String>,
}

impl MoveTo {
    /// What Jira takes for this work item.
    fn body(&self, item: u64) -> Option<Value> {
        let id = |value: &Value| value["id"].as_str().map(String::from);
        let mut target = format!("{},{}", id(&self.space)?, id(&self.work_type)?);
        if let Some(parent) = self.parent {
            target += &format!(",{parent}");
        }
        let mut how = json!({
            "issueIdsOrKeys": [item.to_string()],
            "inferClassificationDefaults": true,
            "inferSubtaskTypeDefault": true,
            "inferStatusDefaults": self.statuses.is_empty(),
            "inferFieldDefaults": self.fields.is_empty(),
        });
        if !self.statuses.is_empty() {
            // The other way around: each new status with the old ones that become it.
            let mut statuses = json!({});
            for (from, to) in &self.statuses {
                match statuses[to].as_array_mut() {
                    Some(all) => all.push(json!(from)),
                    None => statuses[to] = json!([from]),
                }
            }
            how["targetStatus"] = json!([{"statuses": statuses}]);
        }
        if !self.fields.is_empty() {
            let field = |(field, value): (&String, &Value)| {
                let (kind, value) = match value["type"] == "doc" {
                    true => ("adf", value.clone()),
                    false => ("raw", json!(raw(value))),
                };
                let value = json!({"retain": false, "type": kind, "value": value});
                (field.clone(), value)
            };
            let all: Map<String, Value> = self.fields.iter().map(field).collect();
            how["targetMandatoryFields"] = json!([{"fields": all}]);
        }
        Some(json!({"targetToSourcesMapping": {target: how}}))
    }

    /// Whether a work item as Jira has it is there already, with its sub-tasks.
    fn is_there(&self, item: &Value) -> bool {
        let fields = &item["fields"];
        let space = self.space["key"].as_str();
        let is_here = |(_, key): &(u64, String)| {
            let its = key.rsplit_once('-').map(|(space, _)| space);
            space.is_none() || its == space
        };
        fields["project"]["id"] == self.space["id"]
            && fields["issuetype"]["id"] == self.work_type["id"]
            && self
                .parent
                .is_none_or(|parent| item_in(&fields["parent"]) == Some(parent))
            && subtasks_in(item).iter().all(is_here)
    }
}

/// Everything but rich text goes as a list of texts, with ids for what has one.
fn raw(value: &Value) -> Vec<String> {
    match fields::for_jira(value, false) {
        Value::Null => Vec::new(),
        Value::Array(all) => all.iter().flat_map(raw).collect(),
        Value::Object(all) => all.values().flat_map(raw).collect(),
        Value::String(text) => vec![text],
        other => vec![other.to_string()],
    }
}

impl Change {
    /// Whether everything else about the work item has to go to Jira first. A work item can't be
    /// changed when it is archived, and has other fields and statuses after a move.
    pub(super) fn goes_last(&self) -> bool {
        matches!(self, Change::Move(_) | Change::Archive)
    }

    /// Whether it is about the whole work item, with its sub-tasks.
    pub(super) fn is_lifecycle(&self) -> bool {
        matches!(
            self,
            Change::Move(_) | Change::Archive | Change::Restore | Change::Delete { .. }
        )
    }

    fn task(&self) -> Option<&String> {
        match self {
            Change::Move(to) => to.task.as_ref(),
            _ => None,
        }
    }
}

impl Edit {
    /// Whether Jira is busy with it. Then it can't be stopped any more.
    pub fn is_moving(&self) -> bool {
        self.state == EditState::Waiting && self.change.task().is_some()
    }
}

/// Whether nobody gets to see this work item, as it is with its edits.
pub(crate) fn is_hidden(item: &WorkItem) -> bool {
    is_deleted(item) || item.fields[ARCHIVED]["isArchived"] == true
}

/// Whether it waits to be deleted.
pub(crate) fn is_deleted(item: &WorkItem) -> bool {
    item.fields[DELETED] == true
}

/// Puts one of these changes in a work item, of itself or of the parent that it is a sub-task of.
pub(super) fn apply(db: &Connection, item: &mut WorkItem, edit: &Edit) -> Result<(), StoreError> {
    match &edit.change {
        Change::Delete { .. } => item.fields[DELETED] = json!(true),
        Change::Archive => item.fields[ARCHIVED] = json!({"isArchived": true}),
        Change::Restore => item.fields[ARCHIVED] = json!({"isArchived": false}),
        Change::Move(to) => {
            if item.fields["project"]["id"] != to.space["id"] {
                item.fields["project"] = to.space.clone();
                if let Some(key) = to.space["key"].as_str() {
                    item.space_key = key.into();
                }
                // Those belong to the old space, so Jira drops them.
                if let Some(all) = item.fields.as_object_mut() {
                    for field in ["components", "fixVersions", "versions"] {
                        all.remove(field);
                    }
                }
            }
            // Jira chooses the work type of the sub-tasks.
            if edit.item == item.id {
                move_itself(db, item, to)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn move_itself(db: &Connection, item: &mut WorkItem, to: &MoveTo) -> Result<(), StoreError> {
    let was_subtask = item.fields["issuetype"]["subtask"] == true;
    item.fields["issuetype"] = to.work_type.clone();
    let status = &item.fields["status"]["id"];
    let status = to.statuses.iter().find(|(from, _)| status == from);
    if let Some((_, status)) = status {
        let sql = "SELECT json FROM reference WHERE kind = 'status' AND id = ?1";
        let mut query = db.prepare_cached(sql)?;
        let known: Option<String> = query.query_row([status], |row| row.get(0)).optional()?;
        if let Some(status) = known.and_then(|json| serde_json::from_str(&json).ok()) {
            item.fields["status"] = status;
        }
    }
    match to.parent {
        Some(parent) => {
            if let Some(parent) = work_item_in_jira(db, parent)? {
                let fields = json!({
                    "summary": parent.fields["summary"], "status": parent.fields["status"],
                    "issuetype": parent.fields["issuetype"],
                });
                item.fields["parent"] =
                    json!({"id": parent.id.to_string(), "key": parent.key, "fields": fields});
            }
        }
        None if was_subtask => {
            if let Some(all) = item.fields.as_object_mut() {
                all.remove("parent");
            }
        }
        None => {}
    }
    for (field, value) in &to.fields {
        item.fields[field.as_str()] = value.clone();
    }
    Ok(())
}

/// Says no when one of these is about a work item that is being moved, because its fields and
/// statuses are those of another space by the time that Jira gets it.
pub(super) fn check(db: &Connection, steps: &[Step]) -> Result<(), EditError> {
    let mut moving = HashSet::new();
    for edit in read_edits(db, "WHERE json_type(change, '$.Move') IS NOT NULL", [])? {
        if !edit.is_refused() {
            moving.insert(edit.item);
        }
    }
    let is_move = |step: &Step| matches!(step.change, Change::Move(_));
    // Nearly always, and reading each work item takes most of the time for a hundred.
    if moving.is_empty() && !steps.iter().any(is_move) {
        return Ok(());
    }
    for step in steps {
        // Of a sub-task, the parent that it has and the one that it gets.
        let row = work_item_in_jira(db, step.item)?;
        let parent = row.as_ref().and_then(fields::parent_of_subtask);
        let is_subtask = match &step.change {
            Change::Create(new) => new.work_type["subtask"] == true,
            _ => parent.is_some(),
        };
        let new_parent = match &step.change {
            Change::Create(_) | Change::Field { .. } if is_subtask => step.change.names(),
            _ => Vec::new(),
        };
        // These would take a sub-task along that is on its way to somewhere else.
        let subtasks = match step.change.is_lifecycle() {
            true => subtasks_of(db, step.item)?,
            false => Vec::new(),
        };
        let about = parent.into_iter().chain(new_parent).chain(subtasks);
        let mut about = about.chain([step.item]);
        if about.any(|id| moving.contains(&id)) {
            return Err(EditError::Moving);
        }
        if is_move(step) {
            moving.insert(step.item);
        }
    }
    Ok(())
}

/// Whether a retry of an edit is too late, because Jira is moving the work item already. Before
/// that, the move waits for it.
pub(super) fn is_on_its_way(db: &Connection, edit: &Edit) -> Result<bool, StoreError> {
    let row = work_item_in_jira(db, edit.item)?;
    let parent = row.as_ref().and_then(fields::parent_of_subtask);
    if edit.change.is_lifecycle() {
        // It would take a sub-task along that goes to somewhere else, as in `check`.
        for id in subtasks_of(db, edit.item)? {
            let edits = edits_of(db, id)?;
            let is_move = |it: &Edit| matches!(it.change, Change::Move(_)) && !it.is_refused();
            if edits.iter().any(is_move) {
                return Ok(true);
            }
        }
    }
    for id in parent.into_iter().chain([edit.item]) {
        let edits = edits_of(db, id)?;
        let mut others = edits.iter().filter(|it| it.id != edit.id);
        if others.any(|it| {
            matches!(it.change, Change::Move(_)) && !it.is_refused() && !it.is_untouched()
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether other edits of this work item or its sub-tasks have to go to Jira before this one.
pub(super) fn is_held_up(db: &Connection, edit: &Edit, all: &[Edit]) -> Result<bool, StoreError> {
    if !edit.change.goes_last() || edit.state != EditState::Waiting || edit.is_moving() {
        return Ok(false);
    }
    let mut family = subtasks_of(db, edit.item)?;
    family.push(edit.item);
    Ok(all.iter().any(|other| {
        // Nobody knows when one that is refused or unsure goes.
        let is_open = !matches!(
            other.state,
            EditState::Refused { .. } | EditState::Unsure | EditState::Sent
        );
        // Such as restoring it after this.
        let is_before = other.id < edit.id || !other.change.is_lifecycle();
        // A work item that is deleted needs no move.
        let is_delete = matches!(other.change, Change::Delete { .. });
        is_open && is_before && !is_delete && other.id != edit.id && family.contains(&other.item)
    }))
}

/// What has to happen to one of these before it is saved. Gives the id of the edit when there is
/// one already, and an inner `None` when nothing is left to do.
pub(super) fn prepare(
    saving: &Transaction,
    item: u64,
    change: &mut Change,
) -> Result<Option<Option<i64>>, StoreError> {
    if !change.is_lifecycle() {
        return Ok(None);
    }
    let is_archive = |change: &Change| matches!(change, Change::Archive);
    let is_same_thing = |edit: &Edit| {
        matches!(
            (&edit.change, &*change),
            (
                Change::Archive | Change::Restore,
                Change::Archive | Change::Restore
            ) | (Change::Delete { .. }, Change::Delete { .. })
                | (Change::Move(_), Change::Move(_))
        )
    };
    let mut last = None;
    for old in edits_of(saving, item)?.into_iter().filter(is_same_thing) {
        match old.is_refused() {
            true => delete(saving, old.id)?,
            false => last = Some(old),
        }
    }
    match (&mut *change, last) {
        (Change::Move(to), _) => to.task = None,
        (Change::Delete { .. }, Some(mut old)) => {
            if old.is_untouched() {
                (old.change, old.state) = (change.clone(), EditState::Waiting);
                write(saving, &old)?;
            }
            return Ok(Some(Some(old.id)));
        }
        (Change::Archive | Change::Restore, Some(old)) => {
            if is_archive(&old.change) == is_archive(change) {
                return Ok(Some(Some(old.id)));
            }
            if old.is_untouched() {
                delete(saving, old.id)?;
                return Ok(Some(None));
            }
        }
        (Change::Archive | Change::Restore, None) => {
            let row = work_item_in_jira(saving, item)?;
            let is_archived = row.is_some_and(|it| it.fields[ARCHIVED]["isArchived"] == true);
            if is_archived == is_archive(change) {
                return Ok(Some(None));
            }
        }
        _ => {}
    }
    Ok(None)
}

/// Removes deleted work items with everything that waited for them.
pub(super) fn forget(saving: &Transaction, items: &[u64]) -> Result<(), StoreError> {
    let mut touched = HashSet::new();
    for id in items {
        let filter = format!("WHERE item = ?1 OR {OTHER_END} = ?1");
        for edit in read_edits(saving, &filter, [*id as i64])? {
            delete(saving, edit.id)?;
            touched.insert(edit.item);
        }
        for sql in [
            "DELETE FROM work_item WHERE id = ?1",
            "DELETE FROM facts WHERE id = ?1",
            "DELETE FROM draft WHERE item = ?1",
        ] {
            saving.prepare_cached(sql)?.execute([*id as i64])?;
        }
    }
    for id in touched {
        refresh_facts(saving, id)?;
    }
    Ok(())
}

/// The sub-tasks that Jira gives with a work item, by id and key.
fn subtasks_in(item: &Value) -> Vec<(u64, String)> {
    let all = item["fields"]["subtasks"].as_array().into_iter().flatten();
    all.filter_map(|it| Some((item_in(it)?, it["key"].as_str()?.into())))
        .collect()
}

/// The keys of the sub-tasks that a conflict about deleting is about.
pub(super) fn keys(subtasks: &[(u64, String)]) -> String {
    let keys: Vec<&str> = subtasks.iter().map(|(_, key)| &**key).collect();
    match keys.is_empty() {
        true => "No sub-tasks".into(),
        false => keys.join(", "),
    }
}

impl Store {
    /// The work items in Jira that name one of these as their parent or link to it. Jira doesn't
    /// mark them as changed when that one goes away or gets another key.
    pub(crate) fn relatives(&self, items: &[u64]) -> Result<Vec<u64>, StoreError> {
        let items: HashSet<u64> = items.iter().copied().collect();
        let mut found = Vec::new();
        if items.is_empty() {
            return Ok(found);
        }
        self.each_facts(|facts| {
            let is_child = facts.parent().is_some_and(|parent| items.contains(&parent));
            let is_linked = facts.links().iter().any(|it| items.contains(&it.other));
            if (is_child || is_linked) && !is_new(facts.id) && !items.contains(&facts.id) {
                found.push(facts.id);
            }
        })?;
        Ok(found)
    }

    /// The work items that wait to be restored, with their sub-tasks. Jira's search doesn't have
    /// them yet.
    pub(super) fn restoring(&self) -> Result<Vec<u64>, StoreError> {
        let mut all = Vec::new();
        for edit in read_edits(&self.db, "WHERE change = '\"Restore\"'", [])? {
            if !edit.is_refused() {
                all.push(edit.item);
                all.extend(subtasks_of(&self.db, edit.item)?);
            }
        }
        Ok(all)
    }

    /// Remembers the task that moves a work item, and when to look how far it is. Without one, Jira
    /// can still be busy, so another try has to wait from now on.
    fn save_task(
        &mut self,
        id: i64,
        task: Option<&String>,
        look: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.on_edit(id, |_, edit| {
            if let Change::Move(to) = &mut edit.change {
                to.task = task.cloned();
            }
            if task.is_none() {
                edit.last_try = Some(look);
            }
            edit.next_try = Some(look);
            Ok(())
        })?;
        Ok(())
    }
}

impl Syncer {
    /// Works out the request that archives, restores or deletes a work item.
    pub(super) fn look_at_life(&self, edit: &Edit) -> Result<Next, SyncError> {
        let path = format!("/rest/api/3/issue/{}", edit.item);
        let field = match edit.change {
            Change::Delete { .. } => "subtasks",
            _ => ARCHIVED,
        };
        let item = match self.client.get(&path, &[("fields", field)]) {
            Err(ApiError::NotFound) if matches!(edit.change, Change::Delete { .. }) => {
                return Ok(Next::Arrived);
            }
            item => item?,
        };
        if let Change::Delete { subtasks } = &edit.change {
            let there = subtasks_in(&item);
            let is_named = |id: u64| subtasks.iter().any(|(named, _)| *named == id);
            if !there.iter().all(|(id, _)| is_named(*id)) {
                let theirs = json!(there);
                return Ok(Next::Stop(EditState::Conflict { theirs }));
            }
            // Without this, Jira refuses when someone adds one just now.
            let path = match there.is_empty() {
                true => path,
                false => format!("{path}?deleteSubtasks=true"),
            };
            return Ok(Next::Send(Method::DELETE, path, None));
        }
        let archive = matches!(edit.change, Change::Archive);
        if (item["fields"][ARCHIVED]["isArchived"] == true) == archive {
            return Ok(Next::Arrived);
        }
        let act = if archive { "archive" } else { "unarchive" };
        let body = json!({"issueIdsOrKeys": [edit.item.to_string()]});
        let path = format!("/rest/api/3/issue/{act}");
        Ok(Next::Send(Method::PUT, path, Some(body)))
    }

    /// Has Jira move a work item, which it does in a task of its own, or looks how far it is.
    pub(super) fn move_item(
        &mut self,
        edit: &mut Edit,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Next, SyncError> {
        self.check_stop()?;
        let Change::Move(to) = &mut edit.change else {
            return Err(StoreError::Damaged.into());
        };
        if is_new(edit.item) || to.parent.is_some_and(is_new) {
            // It waits for that one, so this can't be.
            return Err(StoreError::Damaged.into());
        }
        if to.task.is_none() {
            let path = format!("/rest/api/3/issue/{}", edit.item);
            let query = [("fields", "project,issuetype,parent,subtasks")];
            if to.is_there(&self.client.get(&path, &query)?) {
                return Ok(Next::Arrived);
            }
            let since = edit.last_try.map(|last| (now() - last).abs());
            if edit.may_have_arrived && since.is_some_and(|since| since < STILL_WORKING) {
                return Ok(Next::LookAgain);
            }
            let body = to.body(edit.item).ok_or(StoreError::Damaged)?;
            self.check_stop()?;
            self.store.trying_edit(edit.id, now())?;
            (edit.last_try, edit.may_have_arrived) = (Some(now()), true);
            let path = "/rest/api/3/bulk/issues/move";
            let answer = match self.client.change(Method::POST, path, Some(&body)) {
                Ok(answer) => answer,
                Err(failed) => {
                    self.store
                        .tried_edit(edit.id, failed.may_have_arrived, now())?;
                    return Err(failed.error.into());
                }
            };
            // Before anything else, so a restart only has to ask.
            to.task = Some(text(&answer, "taskId")?);
            self.store
                .save_task(edit.id, to.task.as_ref(), now() + LOOK)?;
        }
        let task = to.task.clone().unwrap_or_default();
        let queue = format!("/rest/api/3/bulk/queue/{task}");
        let answer = match self.client.get(&queue, &[]) {
            // Jira forgets a task after a while. Then the work item itself has to tell.
            Err(ApiError::NotFound | ApiError::NotAllowed | ApiError::Refused { .. }) => {
                self.check_sign_in()?;
                self.store.save_task(edit.id, None, now())?;
                to.task = None;
                return Ok(Next::LookAgain);
            }
            answer => answer?,
        };
        let mut why = MOVE_STOPPED;
        let is_over = match answer["status"].as_str() {
            Some("COMPLETE") => true,
            Some("FAILED" | "CANCELLED" | "DEAD") => false,
            _ if edit
                .last_try
                .is_some_and(|last| (now() - last).abs() > GIVE_UP) =>
            {
                why = STILL_MOVING;
                false
            }
            _ => {
                let since = edit.last_try.map(|last| (now() - last).abs());
                let is_new = since.is_none_or(|since| since < SOON);
                let look = now() + if is_new { LOOK } else { LOOK_LATER };
                self.store.save_task(edit.id, Some(&task), look)?;
                return Ok(Next::Done);
            }
        };
        let failed = answer["failedAccessibleIssues"].as_object();
        let mut reasons: Vec<&str> = Vec::new();
        for reason in failed.into_iter().flat_map(Map::values) {
            let all = reason
                .as_array()
                .map_or(std::slice::from_ref(reason), |it| it);
            for reason in all.iter().filter_map(Value::as_str) {
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }
        let done = answer["processedAccessibleIssues"].as_array();
        let is_it = |id: &Value| *id == edit.item || *id == edit.item.to_string().as_str();
        let is_done = done.is_some_and(|done| done.iter().any(is_it));
        if is_over && is_done && failed.is_none_or(Map::is_empty) {
            return Ok(Next::Arrived);
        }
        // Some of it can have moved.
        let mut family = self.store.subtasks_in_jira(edit.item)?;
        family.push(edit.item);
        let there = self.client.work_items(&family)?;
        self.save(there)?;
        to.task = None;
        Ok(refuse(match reasons.is_empty() {
            true => why.into(),
            false => reasons.join(" "),
        }))
    }
}

/// Why Jira archived or restored nothing, although it didn't give an error.
pub(super) fn nothing_done(answer: &Value) -> Option<String> {
    (answer["numberOfIssuesUpdated"] == 0).then(|| {
        let reasons = messages(answer);
        match reasons.is_empty() {
            true => NOT_ALLOWED.into(),
            false => reasons.join(" "),
        }
    })
}

impl Store {
    /// The edits that add a file to one of these.
    pub(super) fn files_of(&self, items: &[u64]) -> Result<Vec<Edit>, StoreError> {
        let mut edits = self.edits()?;
        edits.retain(|it| items.contains(&it.item) && it.change.is_file());
        Ok(edits)
    }
}
