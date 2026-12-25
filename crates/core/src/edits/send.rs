//! The part of sync that sends pending edits. Only this changes something in Jira.

use std::time::{Duration, Instant};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use ureq::http::Method;

use super::{
    Change, Edit, EditState, Left, Place, StatusRef, Transition,
    fields::{self, TIME},
    is_new, links, people,
    stored::{SERVICE_SPACE, STILL_WORKING},
    time,
};
use crate::{
    adf,
    api::{ApiError, messages},
    board::BoardKind,
    facts,
    store::StoreError,
    sync::{SyncError, SyncEvent, Syncer, or_stop},
};

/// The property of a comment, logged time or a new work item that says which edit made it.
pub(super) const MARKER: &str = "jirst.edit";
const COMMENTS: usize = 100;

const GONE: &str = "This work item is gone, or you can't see it any more";
const COMMENT_GONE: &str = "This comment is gone, or you can't see it any more";
const ENTRY_GONE: &str = "This logged time is gone, or you can't see it any more";
const LINK_GONE: &str = "This web link is gone";
const NO_LONGER_ALLOWED: &str = "Jira doesn't allow this move any more";
const FOR_THE_CUSTOMER: &str = "Jira would show this comment to the customer";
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
                self.fetch_sent(&edit, now())?;
                continue;
            }
            let Some(mut edit) = self.store.claim_edit(edit.id)? else {
                continue;
            };
            self.tell_about(&edit);
            let result = self.send_one(&mut edit, &now);
            if self.is_uploading(edit.id) {
                tried.extend(self.files_in_line()?);
                self.tell_about(&edit);
                continue;
            }
            // Whatever went wrong, it doesn't stay claimed.
            self.store.release_edit(edit.id)?;
            self.tell_about(&edit);
            if result? {
                self.fetch_sent(&edit, now())?;
            }
        }
        Ok(())
    }

    pub(super) fn tell_about(&mut self, edit: &Edit) {
        self.send(SyncEvent::WorkItemsChanged { keys: edit.keys() });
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
        if matches!(error, ApiError::SignIn | ApiError::SlowDown { .. }) {
            return Err(error.into());
        }
        // With a dead token, Jira can't find anything. Without a connection, this fails too.
        self.check_sign_in()?;
        match reason(&error) {
            Some(reason) => {
                let state = EditState::Refused { reason };
                self.stop(edit, state)?;
                if let Change::Create(new) = &edit.change {
                    // What we know about its form can be old.
                    let space = new.space["id"].as_str().unwrap_or_default();
                    self.store.ask_space_again(space)?;
                    return Ok(false);
                }
                let not_allowed = matches!(
                    error,
                    ApiError::NotAllowed | ApiError::Refused { status: 403, .. }
                );
                if not_allowed || edit.change.field().is_some() {
                    self.ask_forms_again(edit.item)?;
                }
            }
            None => self.store.put_back_edit(edit.id, Some(now()))?,
        }
        Ok(false)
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
        let answer = match self.client.change(method, path, body.as_ref()) {
            Ok(answer) => answer,
            Err(failed) => {
                let is_gone = matches!(failed.error, ApiError::Refused { status: 404, .. });
                if is_gone && matches!(edit.change, Change::RemoveFile { .. }) {
                    // Someone else was faster.
                    self.check_sign_in()?;
                    return Ok(Next::Arrived);
                }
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
        if is_new(edit.item) || edit.change.names().into_iter().any(is_new) {
            // It waits for that one, so this can't be. Jira would only say that it's gone.
            return Err(StoreError::Damaged.into());
        }
        let path = format!("/rest/api/3/issue/{}", edit.item);
        let may_have_arrived = edit.may_have_arrived;
        let filled_in = edit.change.is_filled_in();
        if let Change::AddComment { .. } | Change::LogTime(_) = edit.change
            && may_have_arrived
        {
            let is_there = match edit.change {
                Change::LogTime(_) => self.has_entry(edit, &path)?,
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
        if let Change::AddComment { .. } | Change::EditComment { .. } = edit.change {
            // Someone can have moved it since the comment was written.
            let item = self.client.get(&path, &[("fields", "project")])?;
            match item["fields"]["project"]["projectTypeKey"].as_str() {
                Some(SERVICE_SPACE) => return Ok(refuse(FOR_THE_CUSTOMER)),
                Some(_) => {}
                // Rather later than to a customer.
                None => return Err(ApiError::Unexpected("a space without a type".into()).into()),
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
            Change::AddComment { body } => {
                let marker = json!([{"key": MARKER, "value": {"id": edit.marker}}]);
                let body = json!({"body": body, "properties": marker});
                Next::Send(Method::POST, format!("{path}/comment"), Some(body))
            }
            Change::EditComment { id, from, to } => {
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
                let body = fields::body(field, to, self.store.is_team(field)?);
                Next::Send(Method::PUT, path, Some(body))
            }
            Change::Items {
                field, add, remove, ..
            } => {
                let item = self.client.get(&path, &[("fields", field)])?;
                let theirs = &item["fields"][field.as_str()];
                let (add, remove) = fields::still_to_do(theirs, add, remove);
                if add.is_empty() && remove.is_empty() {
                    return Ok(Next::Arrived);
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
            Change::RemoveFile { id, .. } => self.look_at_old_file(edit.item, id)?,
            Change::Create(_) | Change::AddFile { .. } => return Err(StoreError::Damaged.into()),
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
                None => all[field] = fields::for_jira(value, self.store.is_team(field)?),
            }
        }
        Ok(all)
    }

    /// What a field has now, to compare with what an edit starts from.
    fn field_in_jira(&self, path: &str, field: &str, from: &Value) -> Result<Value, SyncError> {
        let mut item = self.client.get(path, &[("fields", field)])?;
        let now = item["fields"][field].take();
        if !fields::is_sprint(&now) {
            return Ok(now);
        }
        let open = fields::open_in_jira(&now);
        // Our sprint was closed meanwhile, and nobody chose another one.
        if open.is_null() && fields::has_closed(&now, from) {
            return Ok(from.clone());
        }
        Ok(open)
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
    pub(super) fn fetch_sent(&mut self, edit: &Edit, now: DateTime<Utc>) -> Result<(), SyncError> {
        let result = self.finish(edit);
        if or_stop(result)?.is_some() {
            self.check_sign_in()?;
            self.store.put_back_edit(edit.id, Some(now))?;
            self.tell_about(edit);
        }
        Ok(())
    }

    fn finish(&mut self, edit: &Edit) -> Result<(), SyncError> {
        let other = edit.change.link().map(|(_, _, other)| other.id);
        let other = other.filter(|other| *other != edit.item);
        let ids: Vec<u64> = [Some(edit.item), other].into_iter().flatten().collect();
        let items = self.client.work_items(&ids)?;
        let (own, others): (Vec<_>, Vec<_>) =
            items.into_iter().partition(|item| item.id == edit.item);
        let (item, other) = (own.first(), others.first());
        self.check_lists(&own)?;
        self.check_lists(&others)?;
        let mut keys = edit.keys();
        match item {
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
            // The edit can have hidden it from us. A dead token looks the same.
            None => self.check_sign_in()?,
        }
        // These go away with it.
        let files = self.sent_files(edit.item)?;
        if self.store.finish_edit(edit, item, other)? {
            self.send(SyncEvent::ReferencesChanged);
        }
        for file in &files {
            self.let_go_of_file(file)?;
        }
        self.send(SyncEvent::WorkItemsChanged { keys });
        Ok(())
    }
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
