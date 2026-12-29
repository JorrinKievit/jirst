//! The part of sync that sends pending edits. Only this changes something in Jira.

use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use ureq::http::Method;

use super::{
    Change, Edit, EditState, Left, StatusRef, Transition, epics,
    fields::{self, TIME, parent_of_subtask},
    is_new, lifecycle, links, people,
    stored::STILL_WORKING,
    time,
};
use crate::{
    adf,
    api::{ApiError, messages},
    board::BoardKind,
    facts, goals, service,
    store::StoreError,
    sync::{SyncError, SyncEvent, Syncer, or_stop},
};

/// The property of a comment, logged time or a new work item that says which edit made it.
pub(super) const MARKER: &str = "jirst.edit";
const COMMENTS: usize = 100;
/// How often Jirst looks whether Jira shows a goal that it has linked.
const CATCHES_UP: u32 = 4;

const GONE: &str = "This work item is gone, or you can't see it any more";
const COMMENT_GONE: &str = "This comment is gone, or you can't see it any more";
const ENTRY_GONE: &str = "This entry is gone, or you can't see it any more";
const LINK_GONE: &str = "This web link is gone";
const NO_LONGER_ALLOWED: &str = "Jira doesn't allow this move any more";
const FOR_THE_CUSTOMER: &str = "Jira would show this comment to the customer";
const NO_REQUEST: &str =
    "This isn't a request from a customer any more, so Jira has no internal notes for it";
const NOT_NEEDED: &str = "It already has this status, so what you filled in wasn't sent";

/// What to do with an edit after a look at the value in Jira.
pub(super) enum Next {
    Send(Method, String, Option<Value>),
    /// Jira has it already.
    Arrived,
    /// The person has to look at it.
    Stop(EditState),
    /// It isn't there, and Jira can still be working on it.
    LookAgain,
    /// A new work item is in the local copy as Jira has it, or a file is here and waits again.
    Done,
    /// A file goes out on a thread of its own.
    OnItsWay,
}

pub(super) fn refuse(reason: impl Into<String>) -> Next {
    let reason = reason.into();
    Next::Stop(EditState::Refused { reason })
}

impl Syncer {
    /// How long until an edit can go. `None` when none waits for a time.
    pub(crate) fn edits_due(&self, now: DateTime<Utc>) -> Option<Duration> {
        let in_line = self.files_in_line().ok()?;
        let (edit, soonest) = self.store.next_edit(now, &in_line).ok()?;
        if edit.is_some() {
            return Some(Duration::ZERO);
        }
        Some((soonest? - now).to_std().unwrap_or_default())
    }

    /// Sends every edit that can go. One that fails by itself waits, and the others go on. Stops
    /// when it's time to look at what changed in Jira.
    pub(crate) fn send_all(&mut self, start: DateTime<Utc>) -> Result<(), SyncError> {
        let began = Instant::now();
        let sent_before = self.sending;
        let result = self.send_for_a_while(start, began, sent_before);
        self.sending = sent_before + began.elapsed();
        result
    }

    fn send_for_a_while(
        &mut self,
        start: DateTime<Utc>,
        began: Instant,
        sent_before: Duration,
    ) -> Result<(), SyncError> {
        let now = || start + TimeDelta::from_std(began.elapsed()).unwrap_or_default();
        self.more_to_send = false;
        self.finish_upload(&now)?;
        let mut tried = self.files_in_line()?;
        let mut is_first = true;
        while let (Some(edit), _) = self.store.next_edit(now(), &tried)? {
            self.check_stop()?;
            // At least one goes each time, however slow this computer is.
            let may_wait = !is_first || !sent_before.is_zero();
            is_first = false;
            if may_wait && sent_before + began.elapsed() >= self.send_at_most {
                self.more_to_send = true;
                return Ok(());
            }
            tried.insert(edit.id);
            if edit.state == EditState::Sent {
                let sent = self.store.claim_batch(edit.id, &self.alone)?;
                tried.extend(sent.iter().map(|edit| edit.id));
                self.fetch_sent(&sent, now())?;
                continue;
            }
            let mut edits = self.store.claim_batch(edit.id, &self.alone)?;
            let Some(edit) = edits.first_mut() else {
                continue;
            };
            let id = edit.id;
            let result = if edit.change.is_move() {
                tried.extend(edits.iter().map(|edit| edit.id));
                self.tell_about(&edits)?;
                self.send_moves(&edits, &now)
            } else {
                let mut edit = edit.clone();
                self.tell_about(&edits)?;
                let result = self.send_one(&mut edit, &now);
                edits = vec![edit];
                result.map(|arrived| if arrived { edits.clone() } else { Vec::new() })
            };
            if self.is_uploading(id) {
                tried.extend(self.files_in_line()?);
                self.tell_about(&edits)?;
                continue;
            }
            // Whatever went wrong, they don't stay claimed.
            let ids: Vec<i64> = edits.iter().map(|edit| edit.id).collect();
            self.store.put_back_edits(&ids, None)?;
            self.tell_about(&edits)?;
            if edits.len() > 1 {
                // One by one from here on.
                tried.retain(|id| !(ids.contains(id) && self.alone.contains(id)));
            }
            let arrived = result?;
            if !arrived.is_empty() {
                self.fetch_sent(&arrived, now())?;
            }
        }
        Ok(())
    }

    pub(super) fn tell_about(&mut self, edits: &[Edit]) -> Result<(), StoreError> {
        let mut keys = Vec::new();
        for edit in edits {
            keys.extend(edit.keys());
            if edit.change.is_sprint() {
                keys.extend(self.store.subtask_keys(&edit.key)?);
            }
        }
        self.send(SyncEvent::WorkItemsChanged { keys });
        // They are equal, so there is one board.
        if let Some(Change::OnBoard { board, .. }) = edits.first().map(|edit| &edit.change) {
            let id = board.clone();
            self.send(SyncEvent::BoardChanged { id });
        }
        Ok(())
    }

    /// Sends equal moves in one request. Gives those that Jira has now. An error here is one that
    /// stops all of sync.
    fn send_moves(
        &mut self,
        edits: &[Edit],
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Vec<Edit>, SyncError> {
        let next = match self.look_at_moves(edits) {
            Ok(next) => next,
            Err(SyncError::Api(error)) => {
                self.failed(edits, error, now)?;
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };
        if next.iter().any(Option::is_some) {
            // In a public space, a dead token gives what everyone can see.
            self.check_sign_in()?;
        }
        let (mut arrived, mut going) = (Vec::new(), Vec::new());
        for (edit, next) in edits.iter().zip(next) {
            match next {
                None => going.push(edit.clone()),
                Some(next) => {
                    if self.came_of(edit, Ok(next), now)? {
                        arrived.push(edit.clone());
                    }
                }
            }
        }
        let items: Vec<u64> = going.iter().map(|edit| edit.item).collect();
        let Some(first) = going.first() else {
            return Ok(arrived);
        };
        let request = first.change.move_request(&items);
        let (path, body) = request.ok_or(StoreError::Damaged)?;
        let method = match first.change {
            Change::Rank { .. } => Method::PUT,
            _ => Method::POST,
        };
        self.check_stop()?;
        let ids: Vec<i64> = going.iter().map(|edit| edit.id).collect();
        self.store.trying_edits(&ids, now())?;
        let answer = match self.client.change(method, &path, Some(&body)) {
            Ok(answer) => answer,
            Err(failed) => {
                // An earlier try can still arrive, whatever happened to this one.
                let earlier = going.iter().any(|edit| edit.may_have_arrived);
                let may_have_arrived = failed.may_have_arrived || earlier;
                self.store.tried_edits(&ids, may_have_arrived, now())?;
                self.failed(&going, failed.error, now)?;
                return Ok(arrived);
            }
        };
        let refused = refused_ones(&answer);
        let is_named = |(item, _): &(Option<u64>, String)| {
            item.is_some_and(|item| going.iter().any(|edit| edit.item == item))
        };
        if going.len() > 1 && !refused.iter().all(is_named) {
            // Jira doesn't say which one, and the same move twice changes nothing.
            self.alone.extend(ids);
            return Ok(arrived);
        }
        let mut done = Vec::new();
        for edit in going {
            let reasons = refused.iter().filter(|(item, _)| {
                // The only one, whatever Jira calls it.
                *item == Some(edit.item) || ids.len() == 1
            });
            let reasons: Vec<&str> = reasons.map(|(_, reason)| &**reason).collect();
            match reasons.is_empty() {
                true => done.push(edit),
                false => {
                    self.came_of(&edit, Ok(refuse(reasons.join(" "))), now)?;
                }
            }
        }
        let ids: Vec<i64> = done.iter().map(|edit| edit.id).collect();
        self.store.edits_arrived(&ids)?;
        arrived.extend(done);
        Ok(arrived)
    }

    /// Compares moves with what Jira has now. `None` for one that can go. A place and a board have
    /// nothing to compare.
    fn look_at_moves(&self, edits: &[Edit]) -> Result<Vec<Option<Next>>, SyncError> {
        self.check_stop()?;
        let mut news = edits.iter().flat_map(|edit| {
            let names = edit.change.names();
            names.into_iter().chain([edit.item])
        });
        if news.any(is_new) {
            // It waits for that one, so this can't be. Jira would only say that it's gone.
            return Err(StoreError::Damaged.into());
        }
        let Some(Change::Field { field, .. }) = edits.first().map(|edit| &edit.change) else {
            return Ok(edits.iter().map(|_| None).collect());
        };
        let ids: Vec<String> = edits.iter().map(|edit| edit.item.to_string()).collect();
        let body = json!({"issueIdsOrKeys": ids, "fields": [field]});
        let answer = self.client.post("/rest/api/3/issue/bulkfetch", &body)?;
        let all = answer["issues"]
            .as_array()
            .ok_or_else(|| ApiError::Unexpected("no work items".into()))?;
        let look = edits.iter().zip(&ids).map(|(edit, id)| {
            let Some(item) = all.iter().find(|item| item["id"] == **id) else {
                return Some(refuse(GONE));
            };
            let (from, to) = edit.change.values()?;
            let theirs = sprint_now(&item["fields"][field.as_str()], &from);
            compare(field, &from, &to, theirs)
        });
        Ok(look.collect())
    }

    /// Tells whether Jira has it now. An error here is one that stops all of sync.
    fn send_one(
        &mut self,
        edit: &mut Edit,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<bool, SyncError> {
        let next = match edit.change {
            Change::Create(_) => self.create(edit, now),
            Change::AddFile { .. } => self.send_file(edit, now),
            Change::Move(_) => self.move_item(edit, now),
            _ => self.look(edit, now()),
        };
        let next = next.and_then(|next| match next {
            Next::Done | Next::OnItsWay => Ok(next),
            Next::Send(method, path, body) => self.write(edit, method, &path, body, now),
            next => {
                // In a public space, a dead token gives what everyone can see.
                self.check_sign_in()?;
                Ok(next)
            }
        });
        self.came_of(edit, next, now)
    }

    /// Saves what came of an edit. Tells whether Jira has it now.
    pub(super) fn came_of(
        &mut self,
        edit: &Edit,
        next: Result<Next, SyncError>,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<bool, SyncError> {
        let error = match next {
            Ok(Next::Arrived | Next::Send(..)) => {
                self.store.edit_arrived(edit.id)?;
                return Ok(true);
            }
            Ok(Next::Done | Next::OnItsWay) => return Ok(false),
            Ok(Next::Stop(state)) => {
                self.stop(edit, state)?;
                return Ok(false);
            }
            Ok(Next::LookAgain) => {
                self.store.look_again(edit.id, now())?;
                return Ok(false);
            }
            Err(SyncError::Api(error)) => error,
            Err(error) => return Err(error),
        };
        self.failed(std::slice::from_ref(edit), error, now)?;
        Ok(false)
    }

    /// Jira didn't do this. When it refuses several together, each goes on its own.
    fn failed(
        &mut self,
        edits: &[Edit],
        error: ApiError,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<(), SyncError> {
        if matches!(error, ApiError::SignIn | ApiError::SlowDown { .. }) {
            return Err(error.into());
        }
        // With a dead token, Jira can't find anything. Without a connection, this fails too.
        self.check_sign_in()?;
        match (reason(&error), edits) {
            (Some(reason), [edit]) => {
                let state = EditState::Refused { reason };
                self.stop(edit, state)?;
                if let Change::Create(new) = &edit.change {
                    // What we know about its form can be old.
                    let space = new.space["id"].as_str().unwrap_or_default();
                    self.store.ask_space_again(space)?;
                    return Ok(());
                }
                let not_allowed = matches!(
                    error,
                    ApiError::NotAllowed | ApiError::Refused { status: 403, .. }
                );
                if not_allowed || edit.change.field().is_some() {
                    self.ask_forms_again(edit.item)?;
                }
            }
            (Some(_), _) => self.alone.extend(edits.iter().map(|edit| edit.id)),
            (None, _) => {
                let ids: Vec<i64> = edits.iter().map(|edit| edit.id).collect();
                self.store.put_back_edits(&ids, Some(now()))?;
            }
        }
        Ok(())
    }

    /// Has the person look at an edit, and at those that waited for it.
    fn stop(&mut self, edit: &Edit, state: EditState) -> Result<(), SyncError> {
        let keys = self.store.stop_edit(edit, state)?;
        if !keys.is_empty() {
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        Ok(())
    }

    /// Sends the request that changes something.
    fn write(
        &mut self,
        edit: &Edit,
        method: Method,
        path: &str,
        body: Option<Value>,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Next, SyncError> {
        self.check_stop()?;
        self.store.trying_edit(edit.id, now())?;
        match self.client.change(method, path, body.as_ref()) {
            Ok(answer) if path == goals::GRAPHQL => match goals::not_done(&answer) {
                None => Ok(Next::Arrived),
                Some(error) => {
                    // One of several can be done, and doing it again changes nothing.
                    self.store.tried_edit(edit.id, true, now())?;
                    self.keep_done(edit, &goals::done(&answer))?;
                    Err(error.into())
                }
            },
            Ok(answer) => {
                // Both names, because the two parts of Jira each have their own.
                let shows = answer["public"] == true || answer["jsdPublic"] == true;
                let is_for_us = match edit.change {
                    Change::AddNote { .. } => true,
                    Change::EditComment { to_customer, .. } => {
                        !to_customer && self.store.is_known_request(edit.item)?
                    }
                    _ => false,
                };
                if shows && is_for_us {
                    let key = edit.key.clone();
                    self.send(SyncEvent::NoteShows { key });
                }
                Ok(match lifecycle::nothing_done(&answer) {
                    Some(reason) => refuse(reason),
                    None => Next::Arrived,
                })
            }
            Err(failed) => {
                let is_gone = matches!(failed.error, ApiError::Refused { status: 404, .. });
                let removes = matches!(
                    edit.change,
                    Change::RemoveFile { .. } | Change::Delete { .. }
                );
                if is_gone && removes {
                    // Someone else was faster.
                    self.check_sign_in()?;
                    return Ok(Next::Arrived);
                }
                // An earlier try can still arrive, whatever happened to this one.
                let may_have_arrived = failed.may_have_arrived || edit.may_have_arrived;
                self.store.tried_edit(edit.id, may_have_arrived, now())?;
                Err(failed.error.into())
            }
        }
    }

    /// Puts the goals that were linked or unlinked in the local copy, when others of the same edit
    /// were refused. Jira itself can show them later.
    fn keep_done(&mut self, edit: &Edit, done: &[String]) -> Result<(), StoreError> {
        let Change::Items {
            field, add, remove, ..
        } = &edit.change
        else {
            return Ok(());
        };
        let is_done = |goal: &&Value| {
            goal["id"]
                .as_str()
                .is_some_and(|id| done.iter().any(|it| it == id))
        };
        let of = |all: &[Value]| Vec::from_iter(all.iter().filter(is_done).cloned());
        let (add, remove) = (of(add), of(remove));
        if add.is_empty() && remove.is_empty() {
            return Ok(());
        }
        if let Some(mut item) = self.store.work_item_in_jira(edit.item)? {
            fields::put_items(&mut item.fields, field, &add, &remove);
            self.store.save_work_items(&[item])?;
        }
        Ok(())
    }

    /// Compares an edit with what Jira has now, and works out the request for it.
    fn look(&mut self, edit: &mut Edit, now: DateTime<Utc>) -> Result<Next, SyncError> {
        self.check_stop()?;
        if is_new(edit.item) || edit.change.names().into_iter().any(is_new) {
            // It waits for that one, so this can't be. Jira would only say that it's gone.
            return Err(StoreError::Damaged.into());
        }
        let path = format!("/rest/api/3/issue/{}", edit.item);
        let may_have_arrived = edit.may_have_arrived;
        let filled_in = edit.change.is_filled_in();
        if let Change::AddComment { .. } | Change::AddNote { .. } | Change::LogTime(_) = edit.change
            && may_have_arrived
        {
            let is_there = match &edit.change {
                Change::LogTime(_) => self.has_entry(edit, &path)?,
                Change::AddNote { text } => self.has_note(edit, text, &path)?,
                _ => self.has_comment(edit, &path)?,
            };
            if is_there {
                return Ok(Next::Arrived);
            }
            // Also when the clock went back a little.
            let since = edit.last_try.map(|last| (now - last).abs());
            if since.is_some_and(|since| since < STILL_WORKING) {
                return Ok(Next::LookAgain);
            }
        }
        // Someone can have moved it since the comment was written.
        let is_request = match edit.change {
            Change::AddComment { .. } | Change::AddNote { .. } | Change::EditComment { .. } => {
                self.is_request(&path)?
            }
            _ => false,
        };
        Ok(match &mut edit.change {
            Change::Status {
                from,
                to,
                transition,
                form,
            } => {
                let query = [("fields", "status"), ("expand", "transitions")];
                let item = self.client.get(&path, &query)?;
                let theirs = &item["fields"]["status"];
                let current = StatusRef::of(theirs)
                    .ok_or_else(|| ApiError::Unexpected("a work item without status".into()))?;
                if current.id == to.id {
                    return Ok(match filled_in && !may_have_arrived {
                        true => refuse(NOT_NEEDED),
                        false => Next::Arrived,
                    });
                }
                if current.id != from.id {
                    let theirs = theirs.clone();
                    return Ok(Next::Stop(EditState::Conflict { theirs }));
                }
                let all = item["transitions"].as_array().into_iter().flatten();
                let there: Vec<Transition> = all
                    .filter_map(Transition::of)
                    .filter(|it| it.to.id == to.id)
                    .collect();
                let same = there.iter().find(|it| it.id == *transition);
                let fits = same.filter(|it| form.is_some() || !it.has_form);
                let without_form = || there.iter().find(|it| !it.has_form && !filled_in);
                let Some(chosen) = fits.or_else(without_form) else {
                    // Another move to the same status has another form.
                    return Ok(match same.or_else(|| there.iter().find(|it| it.has_form)) {
                        Some(with_form) => {
                            *transition = with_form.id.clone();
                            Next::Stop(EditState::NeedsForm)
                        }
                        None => refuse(NO_LONGER_ALLOWED),
                    });
                };
                move_with(&path, &chosen.id, self.answers(form)?)
            }
            // There is nothing to see of it.
            Change::Action {
                transition, form, ..
            } => move_with(&path, transition, self.answers(form)?),
            Change::Assignee { from, to } => {
                let item = self.client.get(&path, &[("fields", "assignee")])?;
                let theirs = &item["fields"]["assignee"];
                let id = |person: &Option<super::Person>| person.as_ref().map(|it| it.id.clone());
                let current = theirs["accountId"].as_str().map(String::from);
                if current == id(to) {
                    return Ok(Next::Arrived);
                }
                if current != id(from) {
                    let theirs = theirs.clone();
                    return Ok(Next::Stop(EditState::Conflict { theirs }));
                }
                let body = json!({"accountId": id(to)});
                Next::Send(Method::PUT, format!("{path}/assignee"), Some(body))
            }
            Change::AddComment {
                to_customer: false, ..
            } if is_request => refuse(FOR_THE_CUSTOMER),
            Change::AddNote { .. } if !is_request => refuse(NO_REQUEST),
            // Never through the address for other comments: that shows it to the customer.
            Change::AddNote { text } => {
                if edit.there.is_none() {
                    let there: Vec<String> = self
                        .own_comments(&path)?
                        .iter()
                        .filter_map(|it| it["id"].as_str().map(String::from))
                        .collect();
                    self.store.set_there(edit.id, &there)?;
                    edit.there = Some(there);
                }
                let path = format!("/rest/servicedeskapi/request/{}/comment", edit.item);
                let body = json!({"body": service::as_markup(text), "public": false});
                Next::Send(Method::POST, path, Some(body))
            }
            Change::AddComment { body, reply_to, .. } => {
                let marker = json!([{"key": MARKER, "value": {"id": edit.marker}}]);
                let mut body = json!({"body": body, "properties": marker});
                if let Some(id) = reply_to
                    && let Some(thread) = self.thread_of(edit.item, id, is_request)?
                {
                    body["parentId"] = json!(thread);
                }
                Next::Send(Method::POST, format!("{path}/comment"), Some(body))
            }
            Change::EditComment {
                id,
                from,
                to,
                to_customer,
            } => {
                let path = format!("{path}/comment/{id}");
                let Some(comment) = self.part_in_jira(edit.item, &path)? else {
                    return Ok(refuse(COMMENT_GONE));
                };
                let theirs = &comment["body"];
                if adf::same(theirs, to) {
                    return Ok(Next::Arrived);
                }
                if !adf::same(theirs, from) {
                    let theirs = theirs.clone();
                    return Ok(Next::Stop(EditState::Conflict { theirs }));
                }
                if is_request && !*to_customer && comment["jsdPublic"] != false {
                    return Ok(refuse(FOR_THE_CUSTOMER));
                }
                let mut body = json!({"body": to});
                // A reply follows the comment it belongs to, and Jira doesn't take one for it.
                if comment["parentId"].is_null() {
                    keep_visibility(&mut body, &comment);
                }
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::DeleteComment { id, from } => {
                let path = format!("{path}/comment/{id}");
                let Some(comment) = self.part_in_jira(edit.item, &path)? else {
                    return Ok(Next::Arrived);
                };
                if !adf::same(&comment["body"], from) {
                    let theirs = comment["body"].clone();
                    return Ok(Next::Stop(EditState::Conflict { theirs }));
                }
                Next::Send(Method::DELETE, path, None)
            }
            Change::Field {
                field, from, to, ..
            } => {
                let theirs = self.field_in_jira(&path, field, from)?;
                if let Some(next) = compare(field, from, to, theirs) {
                    return Ok(next);
                }
                let body = fields::body(field, to, self.store.takes_only_id(field)?);
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::Items {
                field, add, remove, ..
            } => {
                let item = self.client.get(&path, &[("fields", field)])?;
                let theirs = &item["fields"][field.as_str()];
                let is_goals = goals::is_goals(&self.store.db, field)?;
                let (add, mut left) = fields::still_to_do(theirs, add, remove);
                if is_goals && let Some(here) = self.store.work_item_in_jira(edit.item)? {
                    // Jira can still have to hear that these are linked. Unlinking one that isn't
                    // changes nothing.
                    left = remove.clone();
                    let here = &here.fields[field.as_str()];
                    let has = |all: &Value, it: &Value| fields::has(fields::list(all), it);
                    left.retain(|it| has(here, it) || has(theirs, it));
                }
                let remove = left;
                if add.is_empty() && remove.is_empty() {
                    return Ok(Next::Arrived);
                }
                if is_goals {
                    let body = goals::link_body(edit.item, &add, &remove);
                    let body = body.ok_or(StoreError::Damaged)?;
                    return Ok(Next::Send(Method::POST, goals::GRAPHQL.into(), Some(body)));
                }
                let body = fields::items_body(field, &add, &remove);
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::Estimate {
                board,
                field,
                from,
                to,
            } => {
                let (from, to) = (json!(from), json!(to));
                let settings = self.store.board_settings(board)?;
                // Jira has no estimates per board for these.
                if settings.is_some_and(|board| matches!(board.kind, BoardKind::Team { .. })) {
                    let theirs = self.field_in_jira(&path, field, &from)?;
                    if let Some(next) = compare(field, &from, &to, theirs) {
                        return Ok(next);
                    }
                    let body = fields::body(field, &to, false);
                    return Ok(Next::Send(Method::PUT, path, Some(body)));
                }
                let path = format!("/rest/agile/1.0/issue/{}/estimation", edit.item);
                // Jira leaves an estimate that isn't on the screen out of some work items, but
                // not out of this.
                let theirs = match self.client.get(&path, &[("boardId", board)]) {
                    // Until Jira's search knows a new work item, it isn't on any board.
                    Err(ApiError::Refused { status: 400, .. })
                        if self.store.is_new_in_jira(edit.item, now)? =>
                    {
                        return Ok(Next::LookAgain);
                    }
                    answer => answer?,
                };
                if let Some(next) = compare(field, &from, &to, theirs["value"].clone()) {
                    return Ok(next);
                }
                let value = match fields::time_name(field) {
                    Some(_) => json!(fields::minutes(&to)),
                    None => json!(to.as_f64().map(|to| to.to_string())),
                };
                let path = format!("{path}?boardId={board}");
                Next::Send(Method::PUT, path, Some(json!({"value": value})))
            }
            Change::Epic { colour, done } => {
                if let (Some((from, to)), Some(field)) = (&*colour, self.store.colour_field()?) {
                    let theirs = self.field_in_jira(&path, &field, &Value::Null)?;
                    if let Some(next) = compare(&field, &json!(from), &json!(to), theirs) {
                        return Ok(next);
                    }
                }
                let to = colour.as_ref().map(|(_, to)| &**to);
                let body = epics::body(to, *done).ok_or(StoreError::Damaged)?;
                let path = format!("/rest/agile/1.0/epic/{}", edit.item);
                Next::Send(Method::POST, path, Some(body))
            }
            Change::RemoveFile { id, .. } => self.look_at_old_file(edit.item, id)?,
            Change::Archive | Change::Restore | Change::Delete { .. } => self.look_at_life(edit)?,
            // These have a way of their own.
            Change::Create(_)
            | Change::AddFile { .. }
            | Change::Move(_)
            | Change::Rank { .. }
            | Change::OnBoard { .. } => return Err(StoreError::Damaged.into()),
            // The same link again changes nothing.
            Change::Link {
                kind,
                outward,
                other,
            } => {
                let body = links::body(edit.item, kind, *outward, other.id);
                Next::Send(Method::POST, "/rest/api/3/issueLink".into(), Some(body))
            }
            Change::Unlink { id, .. } => {
                let path = format!("/rest/api/3/issueLink/{id}");
                match self.client.get(&path, &[]) {
                    Err(ApiError::NotFound) => Next::Arrived,
                    answer => {
                        answer?;
                        Next::Send(Method::DELETE, path, None)
                    }
                }
            }
            Change::WebLink { id, url, title } => {
                let path = format!("{path}/remotelink");
                match id {
                    // With this id, the same address again changes nothing.
                    None => {
                        let object = json!({"url": url, "title": title});
                        let body = json!({"globalId": links::global_id(url), "object": object});
                        Next::Send(Method::POST, path, Some(body))
                    }
                    Some(id) => {
                        let path = format!("{path}/{id}");
                        let Some(link) = self.part_in_jira(edit.item, &path)? else {
                            return Ok(refuse(LINK_GONE));
                        };
                        match links::changed(link, url, title) {
                            Some(body) => Next::Send(Method::PUT, path, Some(body)),
                            None => Next::Arrived,
                        }
                    }
                }
            }
            Change::RemoveWebLink { id, .. } => {
                let path = format!("{path}/remotelink/{id}");
                match self.part_in_jira(edit.item, &path)? {
                    Some(_) => Next::Send(Method::DELETE, path, None),
                    None => Next::Arrived,
                }
            }
            Change::LogTime(entry) => {
                let mut body = time::body(entry, &Value::Null);
                body["properties"] = json!([{"key": MARKER, "value": {"id": edit.marker}}]);
                let path = format!("{path}/worklog?{}", entry.left.query());
                Next::Send(Method::POST, path, Some(body))
            }
            Change::EditTime { id, from, to } => {
                let path = format!("{path}/worklog/{id}");
                let Some(entry) = self.part_in_jira(edit.item, &path)? else {
                    return Ok(refuse(ENTRY_GONE));
                };
                // Nothing shows whether this arrived, and twice is the same as once.
                let sets_left = matches!(to.left, Left::Set(_));
                let is_there = time::same(&entry, &to.json());
                if is_there && !sets_left {
                    return Ok(Next::Arrived);
                }
                if !is_there && !time::same(&entry, from) {
                    return Ok(Next::Stop(EditState::Conflict { theirs: entry }));
                }
                let mut body = time::body(to, &entry);
                keep_visibility(&mut body, &entry);
                let path = format!("{path}?{}", to.left.query());
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::RemoveTime { id, from, left } => {
                let path = format!("{path}/worklog/{id}");
                let Some(entry) = self.part_in_jira(edit.item, &path)? else {
                    return Ok(Next::Arrived);
                };
                if !time::same(&entry, from) {
                    return Ok(Next::Stop(EditState::Conflict { theirs: entry }));
                }
                Next::Send(Method::DELETE, format!("{path}?{}", left.query()), None)
            }
            // Jira takes each of these as often as we ask, and it stays the same.
            Change::Watch { person, on } => {
                let path = format!("{path}/watchers");
                match on {
                    true => Next::Send(Method::POST, path, Some(json!(person.id))),
                    false => {
                        let path = format!("{path}?accountId={}", person.id);
                        Next::Send(Method::DELETE, path, None)
                    }
                }
            }
            Change::Vote { on } => {
                let method = if *on { Method::POST } else { Method::DELETE };
                Next::Send(method, format!("{path}/votes"), None)
            }
            Change::Share { to, note } => {
                let body = people::share_body(to, note);
                Next::Send(Method::POST, format!("{path}/notify"), Some(body))
            }
        })
    }

    /// What someone filled in for a move, as Jira takes it.
    fn answers(&self, form: &Option<Value>) -> Result<Option<Value>, SyncError> {
        let fields = form.as_ref().and_then(Value::as_object);
        fields.map(|fields| self.form_for_jira(fields)).transpose()
    }

    /// Several fields at once, by id. Jira has one field for the two estimates.
    pub(super) fn form_for_jira(&self, fields: &Map<String, Value>) -> Result<Value, SyncError> {
        let mut all = json!({});
        for (field, value) in fields {
            match fields::time_name(field) {
                Some(name) => all[TIME][name] = json!(fields::minutes(value)),
                None => all[field] = fields::for_jira(value, self.store.takes_only_id(field)?),
            }
        }
        Ok(all)
    }

    /// What a field has now, to compare with what an edit starts from.
    fn field_in_jira(&self, path: &str, field: &str, from: &Value) -> Result<Value, SyncError> {
        let mut item = self.client.get(path, &[("fields", field)])?;
        Ok(sprint_now(&item["fields"][field].take(), from))
    }

    /// A comment, logged time or a web link. `None` when it is gone and the work item isn't.
    fn part_in_jira(&mut self, item: u64, path: &str) -> Result<Option<Value>, SyncError> {
        match self.client.get(path, &[]) {
            Ok(part) => Ok(Some(part)),
            Err(ApiError::NotFound) => {
                let item = format!("/rest/api/3/issue/{item}");
                self.client.get(&item, &[("fields", "status")])?;
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The comment that starts the thread of this one, because Jira refuses a reply to a reply.
    /// `None` when there is no thread for the answer: the comment is gone, or it is an internal
    /// note and the answer is for the customer.
    fn thread_of(
        &mut self,
        item: u64,
        comment: &str,
        is_request: bool,
    ) -> Result<Option<u64>, SyncError> {
        let path = format!("/rest/api/3/issue/{item}/comment/{comment}");
        let Some(comment) = self.part_in_jira(item, &path)? else {
            return Ok(None);
        };
        if is_request && comment["jsdPublic"] == false {
            return Ok(None);
        }
        let number = |id: &Value| id.as_u64().or_else(|| id.as_str()?.parse().ok());
        Ok(number(&comment["parentId"]).or(number(&comment["id"])))
    }

    /// Looks for the logged time of an edit.
    fn has_entry(&self, edit: &Edit, path: &str) -> Result<bool, SyncError> {
        let path = format!("{path}/worklog");
        let query = [("expand", "properties")];
        let entries = self.client.pages(&path, "worklogs", 5000, &query)?;
        let mut properties = entries
            .iter()
            .filter_map(|entry| entry["properties"].as_array())
            .flatten();
        Ok(properties.any(|it| it["key"] == MARKER && it["value"]["id"] == *edit.marker))
    }

    /// Whether a customer reads the comments on this. In doubt it does, so nothing goes to one by
    /// mistake.
    fn is_request(&self, path: &str) -> Result<bool, SyncError> {
        let field = self.store.request_field()?;
        let fields = match &field {
            Some(field) => format!("project,{field}"),
            None => "project".into(),
        };
        let item = self.client.get(path, &[("fields", &fields)])?;
        let is_request = service::is_request_in_jira(&item, field.as_deref());
        // Rather later than to a customer.
        is_request.ok_or_else(|| ApiError::Unexpected("a space without a type".into()).into())
    }

    /// The comments that this person wrote, as Jira has them.
    fn own_comments(&self, path: &str) -> Result<Vec<Value>, SyncError> {
        let path = format!("{path}/comment");
        let mut all = self.client.pages(&path, "comments", COMMENTS, &[])?;
        all.retain(|it| it["author"]["accountId"] == *self.account.account_id);
        Ok(all)
    }

    /// Looks for a note of ours that wasn't there before the first try. A note can't carry a
    /// property to find it by.
    fn has_note(&mut self, edit: &Edit, text: &str, path: &str) -> Result<bool, SyncError> {
        let there = edit.there.as_deref().unwrap_or_default();
        let all = self.own_comments(path)?;
        let ours = all
            .iter()
            .filter(|it| !there.iter().any(|id| it["id"] == **id))
            .filter(|it| service::is_the_note(&it["body"], text));
        let ours: Vec<_> = ours.collect();
        let is_internal = ours.iter().any(|it| it["jsdPublic"] == false);
        if !ours.is_empty() && !is_internal {
            // Sending it again would show it to the customer twice.
            let key = edit.key.clone();
            self.send(SyncEvent::NoteShows { key });
        }
        Ok(!ours.is_empty())
    }

    /// Looks for the comment of an edit among our own, newest first.
    fn has_comment(&self, edit: &Edit, path: &str) -> Result<bool, SyncError> {
        let path = format!("{path}/comment");
        // A day, because our clock can be wrong.
        let oldest = edit.first_try.unwrap_or(edit.made) - TimeDelta::days(1);
        let mut start = 0;
        loop {
            self.check_stop()?;
            let (at, max) = (start.to_string(), COMMENTS.to_string());
            let query = [
                ("orderBy", "-created"),
                ("startAt", &*at),
                ("maxResults", &*max),
            ];
            let answer = self.client.get(&path, &query)?;
            let comments = answer["comments"]
                .as_array()
                .ok_or_else(|| ApiError::Unexpected("no comments".into()))?;
            let ours: Vec<u64> = comments
                .iter()
                .filter(|comment| comment["author"]["accountId"] == *self.account.account_id)
                .filter_map(|comment| comment["id"].as_str()?.parse().ok())
                .collect();
            if !ours.is_empty() {
                let path = "/rest/api/3/comment/list?expand=properties";
                let answer = self.client.post(path, &json!({"ids": ours}))?;
                let found = answer["values"]
                    .as_array()
                    .ok_or_else(|| ApiError::Unexpected("no comments".into()))?;
                let mut properties = found
                    .iter()
                    .filter_map(|comment| comment["properties"].as_array())
                    .flatten();
                if properties.any(|it| it["key"] == MARKER && it["value"]["id"] == *edit.marker) {
                    return Ok(true);
                }
            }
            start += comments.len();
            let is_old = comments.last().is_none_or(|comment| {
                let created = comment["created"].as_str().and_then(facts::time);
                created.is_some_and(|created| created < oldest)
            });
            if is_old
                || answer["total"]
                    .as_u64()
                    .is_some_and(|all| start as u64 >= all)
            {
                return Ok(false);
            }
        }
    }

    /// Fetches the versions that have these edits in them, and saves those in their place.
    pub(super) fn fetch_sent(
        &mut self,
        edits: &[Edit],
        now: DateTime<Utc>,
    ) -> Result<(), SyncError> {
        self.look_at_sent(edits);
        let result = self.finish(edits);
        if or_stop(result)?.is_some() {
            self.check_sign_in()?;
            let ids: Vec<i64> = edits.iter().map(|edit| edit.id).collect();
            self.store.put_back_edits(&ids, Some(now))?;
            self.tell_about(edits)?;
        }
        Ok(())
    }

    fn finish(&mut self, edits: &[Edit]) -> Result<(), SyncError> {
        let mut ids: Vec<u64> = edits.iter().map(|edit| edit.item).collect();
        for edit in edits {
            let other = edit.change.link().map(|(_, _, other)| other.id);
            ids.extend(other.filter(|other| *other != edit.item));
        }
        // What looks different besides them, with the keys that it had.
        let (mut keys, mut files, mut deleted) = (Vec::new(), Vec::new(), Vec::new());
        for edit in edits.iter().filter(|edit| edit.change.is_lifecycle()) {
            keys.extend(self.store.subtask_keys(&edit.key)?);
            let mut family = self.store.subtasks_in_jira(edit.item)?;
            family.push(edit.item);
            if matches!(edit.change, Change::Move(_) | Change::Delete { .. }) {
                ids.extend(self.store.relatives(&family)?);
            }
            match edit.change {
                Change::Delete { .. } => {
                    files.extend(self.store.files_of(&family)?);
                    ids.extend(family);
                    deleted.push(edit.item);
                }
                _ => ids.extend(family),
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let mut items = self.client.work_items(&ids)?;
        for edit in edits.iter().filter(|edit| edit.tries < CATCHES_UP) {
            // Jira takes a few seconds to hear about a goal, and until then it would seem undone.
            if let Change::Items {
                field, add, remove, ..
            } = &edit.change
                && goals::is_goals(&self.store.db, field)?
                && let Some(item) = items.iter().find(|item| item.id == edit.item)
                && fields::still_to_do(&item.fields[field.as_str()], add, remove)
                    != (Vec::new(), Vec::new())
            {
                return Err(ApiError::Offline.into());
            }
        }
        // Jira can still give them for a moment. A sub-task that someone gave another parent is still
        // there, with what waits for it.
        items.retain(|item| {
            let is_below = parent_of_subtask(item).is_some_and(|it| deleted.contains(&it));
            !is_below && !deleted.contains(&item.id)
        });
        for edit in edits {
            if edit.change == Change::Restore {
                // Jira's search takes a while to find them again.
                self.store.remember_restored(&items, Utc::now())?;
            }
        }
        let subtasks = self.moved_along(&items)?;
        items.retain(|item| subtasks.iter().all(|it| it.id != item.id));
        items.extend(subtasks);
        let (own, others): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| edits.iter().any(|edit| edit.item == item.id));
        self.check_lists(&own)?;
        self.check_lists(&others)?;
        keys.extend(others.iter().map(|item| item.key.clone()));
        let mut is_gone = false;
        for edit in edits {
            keys.extend(edit.keys());
            match own.iter().find(|item| item.id == edit.item) {
                Some(item) => {
                    if edit.change.is_web_link() {
                        let links = self.client.web_links(edit.item)?;
                        self.store.save_web_links(edit.item, &links)?;
                        // An answer to a question from before this is old.
                        self.forms.web_links_at.insert(edit.item, Instant::now());
                    }
                    if item.key != edit.key {
                        keys.push(item.key.clone());
                    }
                }
                None => is_gone = true,
            }
            // These go away with it.
            files.extend(self.sent_files(edit.item)?);
        }
        if is_gone {
            // The edit can have hidden it from us. A dead token looks the same.
            self.check_sign_in()?;
        }
        if self.store.finish_edits(edits, &own, &others)? {
            self.send(SyncEvent::ReferencesChanged);
        }
        for file in &files {
            self.let_go_of_file(file)?;
        }
        self.send(SyncEvent::WorkItemsChanged { keys });
        if let Some(Change::OnBoard { board, .. }) = edits.first().map(|edit| &edit.change) {
            let id = board.clone();
            self.send(SyncEvent::BoardChanged { id });
        }
        Ok(())
    }
}

/// The open sprint that a work item has in Jira, to compare with the one an edit starts from.
/// Every other value stays as it is.
fn sprint_now(now: &Value, from: &Value) -> Value {
    if !fields::is_sprint(now) {
        return now.clone();
    }
    let open = fields::open_in_jira(now);
    // Our sprint was closed meanwhile, and nobody chose another one.
    match open.is_null() && fields::has_closed(now, from) {
        true => from.clone(),
        false => open,
    }
}

/// Ranking can answer per work item. Gives those that Jira refused, with why.
fn refused_ones(answer: &Value) -> Vec<(Option<u64>, String)> {
    let entries = answer["entries"].as_array().into_iter().flatten();
    let refused = entries.filter_map(|entry| {
        let errors = entry["errors"].as_array().into_iter().flatten();
        let mut errors: Vec<String> = errors
            .filter_map(|error| error.as_str().map(String::from))
            .collect();
        errors.extend(messages(entry));
        let status = entry["status"].as_u64().unwrap_or(200);
        let id = &entry["issueId"];
        let id = id.as_u64().or_else(|| id.as_str()?.parse().ok());
        (status >= 400 || !errors.is_empty()).then(|| match errors.is_empty() {
            true => (id, format!("Jira refused this ({status})")),
            false => (id, errors.join(" ")),
        })
    });
    refused.collect()
}

/// Whatever isn't sent back would be gone, and then everyone could read it.
fn keep_visibility(body: &mut Value, theirs: &Value) {
    let visibility = &theirs["visibility"];
    if visibility.is_object() {
        // Jira gives a value too, and refuses to take both.
        let by = match visibility["identifier"].is_null() {
            true => "value",
            false => "identifier",
        };
        body["visibility"] = json!({"type": visibility["type"], by: visibility[by]});
    }
}

/// `None` when Jira still has the value that the edit starts from.
fn compare(field: &str, from: &Value, to: &Value, theirs: Value) -> Option<Next> {
    if fields::same(field, &theirs, to) {
        return Some(Next::Arrived);
    }
    let unchanged = fields::same(field, &theirs, from);
    (!unchanged).then_some(Next::Stop(EditState::Conflict { theirs }))
}

fn move_with(path: &str, transition: &str, form: Option<Value>) -> Next {
    let mut body = json!({"transition": {"id": transition}});
    if let Some(fields) = form {
        body["fields"] = fields;
    }
    Next::Send(Method::POST, format!("{path}/transitions"), Some(body))
}

/// Why Jira doesn't do this, or `None` for something that can pass.
fn reason(error: &ApiError) -> Option<String> {
    match error {
        ApiError::NotFound => Some(GONE.into()),
        ApiError::NotAllowed => Some(error.to_string()),
        // Someone else is changing the same work item.
        ApiError::Refused {
            status: 408 | 409, ..
        } => None,
        ApiError::Refused { status, messages } => Some(match messages.is_empty() {
            true if *status == 404 => GONE.into(),
            true => error.to_string(),
            false => messages.join(" "),
        }),
        _ => None,
    }
}
