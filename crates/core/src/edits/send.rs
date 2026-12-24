//! The part of sync that sends pending edits. Only this changes something in Jira.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Change, Edit, EditState, Place, StatusRef, Transition, stored::STILL_WORKING};
use crate::{
    adf,
    api::{ApiError, messages},
    facts,
    sync::{SyncError, SyncEvent, Syncer, or_stop},
};

/// The property of a comment that says which edit made it.
const MARKER: &str = "jirst.edit";
const COMMENTS: usize = 100;

const GONE: &str = "This work item is gone, or you can't see it any more";
const COMMENT_GONE: &str = "This comment is gone, or you can't see it any more";
const NO_LONGER_ALLOWED: &str = "Jira doesn't allow this move any more";
const NOT_NEEDED: &str = "It already has this status, so what you filled in wasn't sent";

/// What to do with an edit after a look at the value in Jira.
enum Next {
    Send(Method, String, Option<Value>),
    /// Jira has it already.
    Arrived,
    /// The person has to look at it.
    Stop(EditState),
    /// It isn't there, and Jira can still be working on it.
    LookAgain,
}

fn refuse(reason: impl Into<String>) -> Next {
    let reason = reason.into();
    Next::Stop(EditState::Refused { reason })
}

impl Syncer {
    /// How long until an edit can go. `None` when none waits for a time.
    pub(crate) fn edits_due(&self, now: DateTime<Utc>) -> Option<Duration> {
        let (edit, soonest) = self.store.next_edit(now, &HashSet::new()).ok()?;
        if edit.is_some() {
            return Some(Duration::ZERO);
        }
        Some((soonest? - now).to_std().unwrap_or_default())
    }

    /// Sends every edit that can go. One that fails by itself waits, and the others go on.
    pub(crate) fn send_all(&mut self, start: DateTime<Utc>) -> Result<(), SyncError> {
        let began = Instant::now();
        let now = || start + TimeDelta::from_std(began.elapsed()).unwrap_or_default();
        let mut tried = HashSet::new();
        while let (Some(edit), _) = self.store.next_edit(now(), &tried)? {
            self.check_stop()?;
            tried.insert(edit.id);
            if edit.state == EditState::Sent {
                self.fetch_sent(&edit, now())?;
                continue;
            }
            let Some(mut edit) = self.store.claim_edit(edit.id)? else {
                continue;
            };
            self.tell_about(&edit);
            let result = self.send_one(&mut edit, &now);
            // Whatever went wrong, it doesn't stay claimed.
            self.store.release_edit(edit.id)?;
            self.tell_about(&edit);
            if result? {
                self.fetch_sent(&edit, now())?;
            }
        }
        Ok(())
    }

    fn tell_about(&mut self, edit: &Edit) {
        let keys = vec![edit.key.clone()];
        self.send(SyncEvent::WorkItemsChanged { keys });
    }

    /// Tells whether Jira has it now. An error here is one that stops all of sync.
    fn send_one(
        &mut self,
        edit: &mut Edit,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<bool, SyncError> {
        let next = self.look(edit, now()).and_then(|next| match next {
            Next::Send(method, path, body) => self.write(edit, method, &path, body, now),
            next => {
                // In a public space, a dead token gives what everyone can see.
                self.check_sign_in()?;
                Ok(next)
            }
        });
        let error = match next {
            Ok(Next::Arrived | Next::Send(..)) => {
                self.store.edit_arrived(edit.id)?;
                return Ok(true);
            }
            Ok(Next::Stop(state)) => {
                self.store.stop_edit(edit, state)?;
                return Ok(false);
            }
            Ok(Next::LookAgain) => {
                self.store.look_again(edit.id, now())?;
                return Ok(false);
            }
            Err(SyncError::Api(error)) => error,
            Err(error) => return Err(error),
        };
        if matches!(error, ApiError::SignIn | ApiError::SlowDown { .. }) {
            return Err(error.into());
        }
        // With a dead token, Jira can't find anything. Without a connection, this fails too.
        self.check_sign_in()?;
        match reason(&error) {
            Some(reason) => {
                let state = EditState::Refused { reason };
                self.store.stop_edit(edit, state)?;
            }
            None => self.store.put_back_edit(edit.id, Some(now()))?,
        }
        Ok(false)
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
        let answer = match self.client.change(method, path, body.as_ref()) {
            Ok(answer) => answer,
            Err(failed) => {
                // An earlier try can still arrive, whatever happened to this one.
                let may_have_arrived = failed.may_have_arrived || edit.may_have_arrived;
                self.store.tried_edit(edit.id, may_have_arrived, now())?;
                return Err(failed.error.into());
            }
        };
        // Ranking gives an answer per work item.
        let entries = answer["entries"].as_array().into_iter().flatten();
        let refused = entries.filter_map(|entry| {
            let errors = entry["errors"].as_array().into_iter().flatten();
            let mut errors: Vec<String> = errors
                .filter_map(|error| error.as_str().map(String::from))
                .collect();
            errors.extend(messages(entry));
            let status = entry["status"].as_u64().unwrap_or(200);
            (status >= 400 || !errors.is_empty()).then(|| match errors.is_empty() {
                true => format!("Jira refused this ({status})"),
                false => errors.join(" "),
            })
        });
        let refused: Vec<String> = refused.collect();
        Ok(match refused.is_empty() {
            true => Next::Arrived,
            false => refuse(refused.join(" ")),
        })
    }

    /// Compares an edit with what Jira has now, and works out the request for it.
    fn look(&mut self, edit: &mut Edit, now: DateTime<Utc>) -> Result<Next, SyncError> {
        self.check_stop()?;
        let path = format!("/rest/api/3/issue/{}", edit.item);
        let may_have_arrived = edit.may_have_arrived;
        let filled_in = edit.change.is_filled_in();
        if let Change::AddComment { .. } = edit.change
            && may_have_arrived
        {
            if self.has_comment(edit, &path)? {
                return Ok(Next::Arrived);
            }
            // Also when the clock went back a little.
            let since = edit.last_try.map(|last| (now - last).abs());
            if since.is_some_and(|since| since < STILL_WORKING) {
                return Ok(Next::LookAgain);
            }
        }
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
                move_with(&path, &chosen.id, form)
            }
            // There is nothing to see of it.
            Change::Action {
                transition, form, ..
            } => move_with(&path, transition, form),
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
            // A place, not a value, so there is nothing to compare.
            Change::Rank { field, place, .. } => {
                let mut body = json!({"issues": [edit.item.to_string()]});
                match place {
                    Place::Before(id) => body["rankBeforeIssue"] = json!(id.to_string()),
                    Place::After(id) => body["rankAfterIssue"] = json!(id.to_string()),
                }
                if let Some(Ok(id)) = field.strip_prefix("customfield_").map(str::parse::<u64>) {
                    body["rankCustomFieldId"] = json!(id);
                }
                Next::Send(Method::PUT, "/rest/agile/1.0/issue/rank".into(), Some(body))
            }
            Change::AddComment { body, .. } => {
                let marker = json!([{"key": MARKER, "value": {"id": edit.marker}}]);
                let body = json!({"body": body, "properties": marker});
                Next::Send(Method::POST, format!("{path}/comment"), Some(body))
            }
            Change::EditComment { id, from, to } => {
                let path = format!("{path}/comment/{id}");
                let Some(comment) = self.comment_in_jira(edit.item, &path)? else {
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
                let mut body = json!({"body": to});
                // A reply follows the comment it belongs to, and Jira doesn't take one for it.
                let visibility = &comment["visibility"];
                if visibility.is_object() && comment["parentId"].is_null() {
                    // Jira gives a value too, and refuses to take both.
                    let by = match visibility["identifier"].is_null() {
                        true => "value",
                        false => "identifier",
                    };
                    body["visibility"] = json!({"type": visibility["type"], by: visibility[by]});
                }
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::DeleteComment { id, from } => {
                let path = format!("{path}/comment/{id}");
                let Some(comment) = self.comment_in_jira(edit.item, &path)? else {
                    return Ok(Next::Arrived);
                };
                if !adf::same(&comment["body"], from) {
                    let theirs = comment["body"].clone();
                    return Ok(Next::Stop(EditState::Conflict { theirs }));
                }
                Next::Send(Method::DELETE, path, None)
            }
        })
    }

    /// `None` when the comment is gone and the work item isn't.
    fn comment_in_jira(&mut self, item: u64, path: &str) -> Result<Option<Value>, SyncError> {
        match self.client.get(path, &[]) {
            Ok(comment) => Ok(Some(comment)),
            Err(ApiError::NotFound) => {
                let item = format!("/rest/api/3/issue/{item}");
                self.client.get(&item, &[("fields", "status")])?;
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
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

    /// Fetches the version that has the edit in it, and saves it in the place of the edit.
    fn fetch_sent(&mut self, edit: &Edit, now: DateTime<Utc>) -> Result<(), SyncError> {
        let result = self.finish(edit);
        if or_stop(result)?.is_some() {
            self.check_sign_in()?;
            self.store.put_back_edit(edit.id, Some(now))?;
            self.tell_about(edit);
        }
        Ok(())
    }

    fn finish(&mut self, edit: &Edit) -> Result<(), SyncError> {
        let item = self.client.work_items(&[edit.item])?.pop();
        let mut keys = vec![edit.key.clone()];
        match &item {
            Some(item) => {
                self.check_lists(std::slice::from_ref(item))?;
                if item.key != edit.key {
                    keys.push(item.key.clone());
                }
            }
            // The edit can have hidden it from us. A dead token looks the same.
            None => self.check_sign_in()?,
        }
        if self.store.finish_edit(edit, item.as_ref())? {
            self.send(SyncEvent::ReferencesChanged);
        }
        self.send(SyncEvent::WorkItemsChanged { keys });
        Ok(())
    }
}

fn move_with(path: &str, transition: &str, form: &Option<Value>) -> Next {
    let mut body = json!({"transition": {"id": transition}});
    if let Some(fields) = form {
        body["fields"] = fields.clone();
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
