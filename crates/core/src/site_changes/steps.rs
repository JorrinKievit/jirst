//! Changes that wait for edits, and those in several steps that go on after a restart or without
//! a connection.

use std::{
    collections::HashSet,
    sync::TryLockError,
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::params;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    ChangeError, Done, MAY_STILL_COME, OpenWork, Run, SiteChange, SprintForm, Stop, Stuck,
    Unfinished, VersionForm, equal,
    forms::{Form, body},
    in_space, read_unfinished, refused, version,
};
use crate::{
    api::{ApiError, BATCH, list, reference, text, work_item_id},
    edits::{Change, Edit, EditError, EditState, Step, add_steps, edits_of, is_new, with_edits},
    forms::to_json,
    jql::Names,
    model::{RefKind, Reference, WorkItem},
    store::{Store, StoreError, save_references, save_work_item, show_sprint, work_item_in_jira},
    sync::{Command, SyncError, SyncEvent, Syncer},
};

/// How long edits get to reach Jira while someone waits.
const PATIENCE: Duration = Duration::from_secs(30);
const LOOK_EVERY: Duration = Duration::from_millis(100);
const FIX_VERSIONS: &str = "fixVersions";

/// The work items that a change is about.
#[derive(Default)]
pub(super) struct Affected {
    items: Vec<u64>,
    /// Those with this in one of these fields, or on their way to or from it.
    id: String,
    fields: Vec<String>,
    /// Sub-tasks of those too.
    subtasks: bool,
}

impl Affected {
    pub fn with(id: &str, fields: &[&str]) -> Affected {
        Affected {
            id: id.into(),
            fields: fields.iter().map(|it| it.to_string()).collect(),
            ..Affected::default()
        }
    }

    fn holds(&self, item: &WorkItem) -> bool {
        self.fields
            .iter()
            .any(|field| holds(&item.fields[field], &self.id))
    }

    fn moves(&self, change: &Change) -> bool {
        let is_ours = |field: &String| self.fields.contains(field);
        match change {
            Change::Field {
                field, from, to, ..
            } if is_ours(field) => holds(from, &self.id) || holds(to, &self.id),
            Change::Items {
                field, add, remove, ..
            } if is_ours(field) => {
                let mut all = add.iter().chain(remove);
                all.any(|it| holds(it, &self.id))
            }
            _ => false,
        }
    }
}

fn values(value: &Value) -> &[Value] {
    match value {
        Value::Array(all) => all,
        one => std::slice::from_ref(one),
    }
}

/// Whether this is something with this id, or has it in it. Sprints have a number.
fn holds(value: &Value, id: &str) -> bool {
    values(value).iter().any(|it| match &it["id"] {
        Value::String(it) => it == id,
        Value::Number(it) => it.to_string() == id,
        _ => false,
    })
}

/// Whether only the person can do something about it.
fn needs_someone(edit: &Edit) -> bool {
    matches!(
        edit.state,
        EditState::Refused { .. }
            | EditState::Conflict { .. }
            | EditState::NeedsForm
            | EditState::Unsure
    )
}

fn items_of<'a>(edits: impl IntoIterator<Item = &'a Edit>) -> Vec<u64> {
    let mut items: Vec<u64> = edits.into_iter().map(|edit| edit.item).collect();
    items.sort_unstable();
    items.dedup();
    items
}

fn stored(error: EditError) -> StoreError {
    match error {
        EditError::Store(error) => error,
        _ => StoreError::Damaged,
    }
}

/// What is left of completing a sprint after it is closed.
struct Closed<'a> {
    row: i64,
    sprint: &'a Reference,
    /// As Jira has them now.
    items: &'a [WorkItem],
    /// The statuses that count as done.
    last: &'a [String],
    /// The id and the name of the field, and the sprint that the open work goes to.
    to: Option<(&'a str, &'a str, Value)>,
}

impl Closed<'_> {
    fn is_done(&self, item: &WorkItem) -> bool {
        let status = item.fields["status"]["id"].as_str();
        status.is_some_and(|status| self.last.iter().any(|it| it == status))
    }

    /// Whether Jira has it in this sprint and in no other open one. Sub-tasks follow their parent.
    fn is_left(&self, item: &WorkItem, field: &str) -> bool {
        let sprints = values(&item.fields[field]);
        let elsewhere = |it: &Value| {
            it["id"].is_number() && it["state"] != "closed" && !holds(it, &self.sprint.id)
        };
        holds(&item.fields[field], &self.sprint.id)
            && !sprints.iter().any(elsewhere)
            && item.fields["issuetype"]["subtask"] != true
    }
}

impl Store {
    /// The edits that Jira doesn't have, of the work items that a change is about.
    fn edits_on(
        &self,
        what: impl FnOnce(&Store) -> Result<Affected, StoreError>,
    ) -> Result<Vec<Edit>, StoreError> {
        // All from the same moment, because a new work item can get its real id meanwhile.
        let now = self.db.unchecked_transaction()?;
        let what = what(self)?;
        let mut edits = self.edits()?;
        let mut affected: HashSet<u64> = what.items.iter().copied().collect();
        let mut seen = HashSet::new();
        for edit in &edits {
            if what.moves(&edit.change) {
                affected.insert(edit.item);
            }
            if !seen.insert(edit.item) || affected.contains(&edit.item) || what.fields.is_empty() {
                continue;
            }
            let holds = |id: u64| -> Result<(bool, Option<u64>), StoreError> {
                let Some(item) = work_item_in_jira(&now, id)? else {
                    return Ok((false, None));
                };
                let parent = &item.fields["parent"]["id"];
                let parent = parent.as_str().and_then(|id| id.parse().ok());
                Ok((
                    what.holds(&item) || what.holds(&with_edits(&now, item)?),
                    parent,
                ))
            };
            let (mut is_in, parent) = holds(edit.item)?;
            if let Some(parent) = parent.filter(|_| what.subtasks && !is_in) {
                is_in = holds(parent)?.0;
            }
            if is_in {
                affected.insert(edit.item);
            }
        }
        edits.retain(|edit| edit.state != EditState::Sent && affected.contains(&edit.item));
        Ok(edits)
    }

    /// How many edits have to reach Jira before this sprint can be completed or deleted. `field`
    /// is the one that holds sprints.
    pub fn edits_in_sprint(&self, id: u64, field: Option<&str>) -> Result<usize, StoreError> {
        let affected = Affected {
            subtasks: true,
            ..Affected::with(&id.to_string(), field.as_slice())
        };
        Ok(self.edits_on(|_| Ok(affected))?.len())
    }

    /// The work items that only the person can help these edits with: their own, or those of an
    /// edit that they wait for.
    fn in_the_way(&self, edits: &[Edit]) -> Result<Vec<u64>, StoreError> {
        let all = self.edits()?;
        let mut left: Vec<i64> = edits.iter().map(|edit| edit.id).collect();
        let (mut seen, mut found) = (HashSet::new(), Vec::new());
        while let Some(id) = left.pop() {
            if let Some(edit) = all.iter().find(|edit| edit.id == id)
                && seen.insert(id)
            {
                left.extend(&edit.after);
                found.extend(needs_someone(edit).then_some(edit));
            }
        }
        Ok(items_of(found))
    }

    pub(super) fn unfinished_one(&self, id: i64) -> Result<Option<Unfinished>, StoreError> {
        Ok(self.unfinished()?.into_iter().find(|row| row.id == id))
    }

    /// Everything but the change itself, which stays as it is.
    pub(super) fn save_unfinished(&mut self, row: &Unfinished) -> Result<(), StoreError> {
        let sql = "UPDATE unfinished SET before = ?2, open = ?3, made = ?4, tried = ?5, stuck = ?6,
                       refill = ?7
                   WHERE id = ?1";
        self.db.execute(
            sql,
            params![
                row.id,
                to_json(&row.before)?,
                to_json(&row.open)?,
                row.made,
                row.tried.timestamp_millis(),
                row.stuck.as_ref().map(to_json).transpose()?,
                row.refill,
            ],
        )?;
        Ok(())
    }

    /// Lets a row take the place of an earlier one.
    fn replace_unfinished(&mut self, row: &Unfinished, old: i64) -> Result<(), StoreError> {
        // Between these two there is nothing to lose: sync takes the newest, with what is in the
        // older one.
        self.save_unfinished(row)?;
        self.drop_unfinished(old)
    }

    /// Closes a sprint here, moves its open work and forgets the row, all or nothing. Gives the
    /// keys of what moved.
    fn finish_completing(&mut self, closed: &Closed) -> Result<Vec<String>, StoreError> {
        let saving = self.change()?;
        for item in closed.items {
            save_work_item(&saving, item)?;
        }
        save_references(&saving, std::slice::from_ref(closed.sprint))?;
        show_sprint(&saving, &closed.sprint.id, Some(closed.sprint))?;
        let (mut steps, mut keys) = (Vec::new(), Vec::new());
        if let Some((field, name, to)) = &closed.to {
            for item in closed.items {
                // Someone can have moved it here since, and Jira doesn't have that yet.
                let is_moved = |edit: &Edit| match &edit.change {
                    Change::Field { field: it, to, .. } => {
                        it == field
                            && !holds(to, &closed.sprint.id)
                            && !matches!(edit.state, EditState::Refused { .. })
                    }
                    _ => false,
                };
                if !closed.is_left(item, field)
                    || edits_of(&saving, item.id)?.iter().any(is_moved)
                    || closed.is_done(&with_edits(&saving, item.clone())?)
                {
                    continue;
                }
                keys.push(item.key.clone());
                steps.push(Step {
                    item: item.id,
                    change: Change::Field {
                        field: field.to_string(),
                        name: name.to_string(),
                        from: Value::Null,
                        to: to.clone(),
                    },
                    after: Vec::new(),
                });
            }
        }
        add_steps(&saving, steps, Utc::now()).map_err(stored)?;
        saving.execute("DELETE FROM unfinished WHERE id = ?1", [closed.row])?;
        saving.commit()?;
        Ok(keys)
    }

    /// Adds a version to the work items of a row that are here, and writes down which. Gives
    /// their keys.
    fn add_version(
        &mut self,
        row: &mut Unfinished,
        made: &Reference,
    ) -> Result<Vec<String>, StoreError> {
        let saving = self.change()?;
        let (mut steps, mut keys) = (Vec::new(), Vec::new());
        row.open.clear();
        // Read again, because a new one can have its real id by now.
        let now = read_unfinished(&saving)?.into_iter();
        let now = now.filter(|it| it.id == row.id);
        for item in &now.flat_map(|it| it.work()).collect::<Vec<_>>() {
            let Some(there) = work_item_in_jira(&saving, *item)? else {
                continue;
            };
            keys.push(there.key);
            row.open.push(*item);
            steps.push(Step {
                item: *item,
                change: Change::Items {
                    field: FIX_VERSIONS.into(),
                    name: "Fix versions".into(),
                    add: vec![json!({"id": made.id, "name": made.name})],
                    remove: Vec::new(),
                },
                after: Vec::new(),
            });
        }
        add_steps(&saving, steps, Utc::now()).map_err(stored)?;
        saving.execute(
            "UPDATE unfinished SET open = ?2 WHERE id = ?1",
            params![row.id, to_json(&row.open)?],
        )?;
        saving.commit()?;
        Ok(keys)
    }
}

impl SiteChange {
    /// Whether it is written down and done step by step.
    pub(super) fn is_in_steps(&self) -> bool {
        matches!(
            self,
            SiteChange::CompleteSprint { .. } | SiteChange::ReleaseFinished { .. }
        )
    }

    /// Whether a row for one is a row for the other too.
    fn is_same_work(&self, other: &SiteChange) -> bool {
        match (self, other) {
            (
                SiteChange::CompleteSprint { id, .. },
                SiteChange::CompleteSprint { id: other, .. },
            ) => id == other,
            (
                SiteChange::ReleaseFinished { space, version, .. },
                SiteChange::ReleaseFinished {
                    space: other_space,
                    version: other,
                    ..
                },
            ) => {
                // To Jira these are the same name.
                let name = |version: &VersionForm| version.name.trim().to_lowercase();
                space == other_space && name(version) == name(other)
            }
            _ => false,
        }
    }

    /// Whether something else is filled in for what they both make.
    fn fills_in_else(&self, other: &SiteChange) -> bool {
        match (self, other) {
            (
                SiteChange::CompleteSprint { to, .. },
                SiteChange::CompleteSprint { to: other, .. },
            ) => to != other,
            (
                SiteChange::ReleaseFinished { version, .. },
                SiteChange::ReleaseFinished { version: other, .. },
            ) => version != other,
            _ => false,
        }
    }

    /// Whether what one makes on the way is what the other wants.
    fn makes_the_same(&self, other: &SiteChange) -> bool {
        match (self, other) {
            (
                SiteChange::CompleteSprint {
                    board,
                    to: OpenWork::New(new),
                    ..
                },
                SiteChange::CompleteSprint {
                    board: other_board,
                    to: OpenWork::New(other),
                    ..
                },
            ) => board == other_board && new.name.trim() == other.name.trim(),
            _ => self.is_same_work(other) && matches!(self, SiteChange::ReleaseFinished { .. }),
        }
    }
}

/// One change in steps, while it runs.
struct Job {
    row: Unfinished,
    /// The row for the same thing that was there already, or this one as it was.
    was: Option<Unfinished>,
    /// Someone waits for the answer. Otherwise sync goes on with it.
    asked: bool,
    /// Edits have to be in Jira first.
    looks: bool,
    /// From here on the row stays when something goes wrong.
    begun: bool,
}

impl Run<'_> {
    /// Waits until Jira has every edit of these work items. New ones get their real id meanwhile.
    pub(super) fn edits_first(
        &self,
        affected: impl Fn(&Store) -> Result<Affected, StoreError>,
    ) -> Result<(), Stop> {
        let left = || self.home.store(|store| store.edits_on(&affected));
        let mut started = None;
        loop {
            let edits = left()?;
            if edits.is_empty() {
                return Ok(());
            }
            let items = self.home.store(|store| store.in_the_way(&edits))?;
            if !items.is_empty() {
                return Err(ChangeError::EditsFirst { items }.into());
            }
            let since = *started.get_or_insert_with(|| {
                self.home.command(Command::Send);
                Instant::now()
            });
            let is_over = since.elapsed() >= self.ask.changing.patience.unwrap_or(PATIENCE);
            if is_over || since.elapsed() < LOOK_EVERY {
                // Without a connection, waiting doesn't help.
                self.ask.check_sign_in()?;
            }
            if is_over {
                let items = items_of(&edits);
                return Err(ChangeError::EditsFirst { items }.into());
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }

    pub(super) fn affected_by_sprint(
        &self,
        store: &Store,
        id: u64,
    ) -> Result<Affected, StoreError> {
        let names = Names::load(store, self.ask.account_id())?;
        Ok(Affected {
            subtasks: true,
            ..Affected::with(&id.to_string(), names.sprint_field().as_slice())
        })
    }

    /// `date` is when it was released, and open work goes to the version `open_to`.
    pub(super) fn release(
        &self,
        id: &str,
        date: NaiveDate,
        open_to: Option<&str>,
    ) -> Result<(), Stop> {
        let mut body = json!({"released": true, "releaseDate": date});
        if let Some(other) = open_to {
            let other = self.client.one(RefKind::Version, other)?;
            let gone = || refused("The version for the open work is gone. Choose another one.");
            body["moveUnfixedIssuesTo"] = other.ok_or_else(gone)?.json["self"].clone();
        }
        let answer = self.put(&version(id), &body)?;
        self.keep(RefKind::Version, id, &answer)
    }

    /// Writes a change down and does it. Once Jira may have a part of it, sync goes on when
    /// something goes wrong.
    pub(super) fn in_steps(&self, change: &SiteChange) -> Done {
        let rows = self.home.store(|store| store.unfinished())?;
        let was = rows
            .into_iter()
            .rfind(|row| row.change.is_same_work(change));
        if let (SiteChange::CompleteSprint { id, .. }, None) = (change, &was) {
            let sprint = self.client.one(RefKind::Sprint, &id.to_string())?;
            let sprint = sprint.ok_or(ApiError::NotFound)?;
            if sprint.json["state"] == "closed" {
                return Err(refused(&format!("{} is already completed", sprint.name)).into());
            }
        }
        let row = self
            .home
            .store(|store| store.write_down(change, &[], Utc::now()))?;
        let mut job = Job {
            row: self.row(row)?,
            was,
            asked: true,
            looks: true,
            begun: false,
        };
        let result = self.do_steps(&mut job);
        if result.is_err() && !job.begun {
            self.home.store(|store| store.drop_unfinished(row))?;
        }
        result
    }

    /// Goes on with a row that waits for the person.
    pub(super) fn try_again(&self, row: Unfinished) -> Done {
        let mut job = Job {
            looks: !matches!(
                row.stuck,
                Some(Stuck::EditsRefused { .. } | Stuck::Refused { .. })
            ),
            was: Some(row.clone()),
            row,
            asked: true,
            begun: true,
        };
        let result = self.do_steps(&mut job);
        if let Err(stop) = &result
            && stop.is_final()
        {
            self.put_back(&mut job)?;
        }
        result
    }

    fn do_steps(&self, job: &mut Job) -> Done {
        match job.row.change.clone() {
            SiteChange::CompleteSprint {
                id,
                board,
                last,
                to,
                ..
            } => self.complete(job, id, &board, &last, &to),
            SiteChange::ReleaseFinished {
                space,
                version,
                date,
                ..
            } => self.release_finished(job, &space, &version, date),
            _ => Ok(None),
        }
    }

    fn row(&self, id: i64) -> Result<Unfinished, Stop> {
        let row = self.home.store(|store| store.unfinished_one(id))?;
        Ok(row.ok_or(ChangeError::Store(StoreError::Damaged))?)
    }

    fn save_row(&self, row: &Unfinished) -> Result<(), Stop> {
        self.home.store(|store| store.save_unfinished(row))
    }

    /// From here on Jira may do something of it, so this row counts and not the earlier one.
    fn begin(&self, job: &mut Job) -> Result<(), Stop> {
        job.row.stuck = None;
        let was = job.was.as_ref().filter(|was| was.id != job.row.id);
        let Some(was) = was else {
            self.save_row(&job.row)?;
            job.begun = true;
            return Ok(());
        };
        if job.row.change.makes_the_same(&was.change) {
            job.row.before = was.before.clone();
            job.row.made = was.made.clone();
            job.row.tried = was.tried;
            job.row.refill = was.refill || job.row.change.fills_in_else(&was.change);
        }
        if let SiteChange::CompleteSprint { .. } = job.row.change {
            job.row.open.extend(&was.open);
        }
        self.home
            .store(|store| store.replace_unfinished(&job.row, was.id))?;
        job.begun = true;
        Ok(())
    }

    /// Jira certainly did nothing with it.
    fn put_back(&self, job: &mut Job) -> Result<(), Stop> {
        let Some(was) = &job.was else {
            return self.home.store(|store| store.drop_unfinished(job.row.id));
        };
        job.row.stuck = was.stuck.clone();
        self.save_row(&job.row)
    }

    fn get_stuck(&self, job: &mut Job, why: Stuck) -> Done {
        self.begin(job)?;
        job.row.stuck = Some(why);
        self.save_row(&job.row)?;
        self.home.tell(RefKind::Sprint);
        Ok(None)
    }

    fn complete(
        &self,
        job: &mut Job,
        id: u64,
        board: &str,
        last: &[String],
        to: &OpenWork,
    ) -> Done {
        let row = job.row.id;
        if job.asked && job.looks {
            self.edits_first(|store| {
                let mut affected = self.affected_by_sprint(store, id)?;
                affected.items = store
                    .unfinished_one(row)?
                    .map_or(Vec::new(), |row| row.work());
                Ok(affected)
            })?;
            job.row = self.row(row)?;
        }
        let id_text = id.to_string();
        let Some(sprint) = self.client.one(RefKind::Sprint, &id_text)? else {
            // To a dead token, nothing is there.
            self.ask.check_sign_in()?;
            self.begin(job)?;
            self.home.store(|store| store.drop_unfinished(row))?;
            return match job.asked {
                true => Err(ApiError::NotFound.into()),
                false => Ok(None),
            };
        };
        if sprint.json["state"] == "closed" {
            job.row.open.extend(job.row.work());
            self.begin(job)?;
        } else {
            if !job.asked {
                if Utc::now() < job.row.tried + MAY_STILL_COME {
                    return Ok(None);
                }
                return self.get_stuck(job, Stuck::NotCompleted);
            }
            if let OpenWork::Sprint(other) = to {
                self.sprint_for_open_work(*other)?;
            }
            job.row.open = self.open_in_sprint(board, id, last)?;
            job.row.open.extend(job.row.work());
            self.begin(job)?;
            self.close_sprint(job, id)?;
        }

        let to = match to {
            OpenWork::Backlog => None,
            OpenWork::Sprint(other) => Some(self.sprint_for_open_work(*other)?),
            OpenWork::New(form) => Some(self.make_sprint(&mut job.row, board, form)?),
        };
        let made = matches!(
            job.row.change,
            SiteChange::CompleteSprint {
                to: OpenWork::New(_),
                ..
            }
        );
        let made = to.as_ref().filter(|_| made).map(|it| it.id.clone());
        self.home.check_stop()?;
        let sprint = self.client.one(RefKind::Sprint, &id_text)?;
        let sprint = sprint.ok_or(ApiError::NotFound)?;
        let mut items = Vec::new();
        if to.is_some() {
            let mut open = job.row.open.clone();
            // Someone can have discarded a new one.
            open.retain(|id| !is_new(*id));
            open.sort_unstable();
            open.dedup();
            for part in open.chunks(BATCH) {
                self.home.check_stop()?;
                items.extend(self.client.work_items(part)?);
            }
            self.home.check_stop()?;
            // A dead token gives none, or in a public space ones with less in them.
            self.ask.check_sign_in()?;
        }
        let names = |store: &mut Store| Names::load(store, self.ask.account_id());
        let names = self.home.store(names)?;
        let field = names.sprint_field();
        let unknown = || refused("Jirst doesn't have the fields of this site yet. Try again soon.");
        let to = match &to {
            Some(to) => {
                let field = field.ok_or_else(unknown)?;
                // As work items have it.
                let to = json!({"id": to.json["id"], "name": to.name, "state": to.json["state"],
                    "boardId": to.json["originBoardId"]});
                Some((field, names.field_name(field), to))
            }
            None => None,
        };
        let closed = Closed {
            row,
            sprint: &sprint,
            items: &items,
            last,
            to,
        };
        let mut keys = Vec::new();
        self.save(RefKind::Sprint, |store| {
            keys = store.finish_completing(&closed)?;
            Ok(())
        })?;
        if !keys.is_empty() {
            self.home.command(Command::Send);
        }
        self.home.tell_about(keys);
        Ok(made)
    }

    fn close_sprint(&self, job: &mut Job, id: u64) -> Result<(), Stop> {
        job.row.tried = Utc::now();
        self.save_row(&job.row)?;
        let path = format!("/rest/agile/1.0/sprint/{id}");
        let answer = self.send(Method::POST, &path, Some(&json!({"state": "closed"})));
        let Err(failed) = answer else {
            return Ok(());
        };
        if !failed.may_have_arrived {
            self.put_back(job)?;
            return Err(failed.into());
        }
        // The request itself can have taken a minute.
        job.row.tried = Utc::now();
        self.save_row(&job.row)?;
        match self.client.one(RefKind::Sprint, &id.to_string()) {
            Ok(Some(sprint)) if sprint.json["state"] == "closed" => Ok(()),
            Ok(_) => Err(ChangeError::Unsure {
                again_at: job.row.tried + MAY_STILL_COME,
            }
            .into()),
            Err(_) => Err(failed.into()),
        }
    }

    fn sprint_for_open_work(&self, id: u64) -> Result<Reference, Stop> {
        let sprint = self.client.one(RefKind::Sprint, &id.to_string())?;
        let sprint = sprint.filter(|sprint| sprint.json["state"] != "closed");
        let gone = "The sprint for the open work is gone or completed. Choose another one.";
        Ok(sprint.ok_or_else(|| refused(gone))?)
    }

    /// The open work in a sprint as Jira has it now, without sub-tasks. Refuses when a finished
    /// work item has open ones.
    fn open_in_sprint(&self, board: &str, id: u64, last: &[String]) -> Result<Vec<u64>, Stop> {
        let path = format!("/rest/software/1.0/board/{board}/sprint/{id}/issue");
        let is_done = |item: &Value| {
            let status = item["fields"]["status"]["id"].as_str();
            status.is_some_and(|status| last.iter().any(|it| it == status))
        };
        let (mut open, mut half_done) = (Vec::new(), Vec::new());
        let mut next: Option<String> = None;
        loop {
            let mut query = vec![
                ("fields", "status,subtasks,issuetype"),
                ("maxResults", "100"),
            ];
            query.extend(next.as_deref().map(|token| ("nextPageToken", token)));
            let mut answer = self.client.get(&path, &query)?;
            for item in list(&mut answer, "issues")? {
                let subtasks = values(&item["fields"]["subtasks"]);
                let is_open = |subtask: &Value| subtask.is_object() && !is_done(subtask);
                if !is_done(&item) {
                    if item["fields"]["issuetype"]["subtask"] != true {
                        open.push(work_item_id(&item)?);
                    }
                } else if subtasks.iter().any(is_open) {
                    half_done.push(text(&item, "key")?);
                }
            }
            next = answer["nextPageToken"].as_str().map(String::from);
            if next.is_none() {
                break;
            }
        }
        match half_done.is_empty() {
            true => Ok(open),
            false => Err(refused(&format!(
                "These work items are done, but have open sub-tasks: {}. Finish those first.",
                half_done.join(", ")
            ))
            .into()),
        }
    }

    fn release_finished(
        &self,
        job: &mut Job,
        space: &str,
        form: &VersionForm,
        date: NaiveDate,
    ) -> Done {
        let row = job.row.id;
        if job.row.open.is_empty() {
            // Jirst can have stopped while it waited for the edits.
            let is_first = job.row.before.is_empty() && job.row.made.is_none();
            if job.asked && job.looks {
                self.edits_first(|store| {
                    let row = store.unfinished_one(row)?;
                    Ok(Affected {
                        items: row.map_or(Vec::new(), |row| row.work()),
                        ..Affected::default()
                    })
                })?;
                job.row = self.row(row)?;
            } else if !job.asked && is_first {
                let items = job.row.work();
                let edits = self.home.store(|store| {
                    store.edits_on(|_| {
                        Ok(Affected {
                            items,
                            ..Affected::default()
                        })
                    })
                })?;
                if let Some(result) = self.wait_for(job, &edits) {
                    return result;
                }
            }
            self.begin(job)?;
            let made = match self.make_version(&mut job.row, space, form) {
                Ok(made) => made,
                Err(stop) => {
                    if job.asked && job.row.before.is_empty() && job.row.made.is_none() {
                        self.put_back(job)?;
                    }
                    return Err(stop);
                }
            };
            let add = |store: &mut Store| store.add_version(&mut job.row, &made);
            let keys = self.home.store(add)?;
            self.home.tell_about(keys);
            self.home.command(Command::Send);
            if !job.row.open.is_empty() {
                // Sync releases it when they are all in Jira.
                return Ok(Some(made.id));
            }
        } else if !job.asked {
            let made = job.row.made.clone().unwrap_or_default();
            let affected = Affected::with(&made, &[FIX_VERSIONS]);
            let mut edits = self.home.store(|store| {
                store.edits_on(|_| {
                    Ok(Affected {
                        items: job.row.open.clone(),
                        ..Affected::default()
                    })
                })
            })?;
            // Without the work item itself, its version can't go either.
            let is_new = |edit: &Edit| matches!(edit.change, Change::Create(_));
            edits.retain(|edit| affected.moves(&edit.change) || is_new(edit));
            if let Some(result) = self.wait_for(job, &edits) {
                return result;
            }
        }
        let made = job.row.made.clone().ok_or(ApiError::NotFound)?;
        // While the edits were on their way, someone can have released it with another date.
        let there = match job.asked {
            true => None,
            false => self.client.one(RefKind::Version, &made)?,
        };
        match there.filter(|it| it.json["released"] == true) {
            Some(there) => self.keep(RefKind::Version, &made, &there.json)?,
            None => self.release(&made, date, None)?,
        }
        self.home.store(|store| store.drop_unfinished(row))?;
        Ok(Some(made))
    }

    /// What sync does as long as Jira doesn't have these. `None` when it has all.
    fn wait_for(&self, job: &mut Job, edits: &[Edit]) -> Option<Done> {
        let items = match self.home.store(|store| store.in_the_way(edits)) {
            Ok(items) => items,
            Err(stop) => return Some(Err(stop)),
        };
        if !items.is_empty() {
            return Some(self.get_stuck(job, Stuck::EditsRefused { items }));
        }
        (!edits.is_empty()).then_some(Ok(None))
    }

    fn make_version(
        &self,
        row: &mut Unfinished,
        space: &str,
        form: &VersionForm,
    ) -> Result<Reference, Stop> {
        let kind = RefKind::Version;
        let made = match self.made(row, kind)? {
            Some(made) => made,
            None => {
                let body = in_space(Form::body(form), space)?;
                let all = || self.client.versions(space);
                self.make(
                    row,
                    kind,
                    form.name.trim(),
                    all,
                    "/rest/api/3/version",
                    &body,
                )?
            }
        };
        self.keep(kind, &made.id, &made.json)?;
        if !row.refill {
            return Ok(made);
        }
        // It can be one from an earlier try, with other dates.
        let now = self.client.one(kind, &made.id)?.ok_or(ApiError::NotFound)?;
        if !equal(form, &now.json) {
            let from = VersionForm::of(&now.json);
            let to = keep_filled(&from, form)?;
            self.edit(kind, &made.id, &from, &to, |_, changes| {
                self.put(&version(&made.id), &body::<VersionForm>(changes))
            })?;
        }
        self.filled_in(row)?;
        Ok(made)
    }

    fn filled_in(&self, row: &mut Unfinished) -> Result<(), Stop> {
        if std::mem::take(&mut row.refill) {
            self.save_row(row)?;
        }
        Ok(())
    }

    /// What a row made on the way, if that is still there.
    pub(super) fn made(
        &self,
        row: &mut Unfinished,
        kind: RefKind,
    ) -> Result<Option<Reference>, Stop> {
        let Some(id) = &row.made else {
            return Ok(None);
        };
        let made = self.client.one(kind, id)?;
        if made.is_none() {
            self.ask.check_sign_in()?;
            (row.made, row.before) = (None, Vec::new());
            self.save_row(row)?;
        }
        Ok(made)
    }

    /// Makes something, unless an earlier try did, and writes down what. A new one with this name
    /// that wasn't there before is ours.
    pub(super) fn make(
        &self,
        row: &mut Unfinished,
        kind: RefKind,
        name: &str,
        all: impl Fn() -> Result<Vec<Reference>, ApiError>,
        path: &str,
        body: &Value,
    ) -> Result<Reference, Stop> {
        let find = |before: &[String]| {
            // Names of versions are the same to Jira whatever their capitals are.
            let is_same = |it: &str| match kind {
                RefKind::Version => it.to_lowercase() == name.to_lowercase(),
                _ => it == name,
            };
            let ours = |it: &Reference| is_same(it.name.trim()) && !before.contains(&it.id);
            Ok::<_, ApiError>(all()?.into_iter().find(ours))
        };
        let save = |row: &mut Unfinished, tried: DateTime<Utc>| {
            row.tried = tried;
            self.save_row(row)
        };
        let made = |row: &mut Unfinished, one: Reference| {
            row.made = Some(one.id.clone());
            self.save_row(row)?;
            Ok(one)
        };
        let is_first = row.before.is_empty();
        let started = Utc::now();
        if is_first {
            // Something that is no id, so it isn't empty from the first try on.
            row.before = vec![String::new()];
            match all() {
                Ok(all) => row.before.extend(all.into_iter().map(|it| it.id)),
                Err(error) => {
                    row.before.clear();
                    return Err(error.into());
                }
            }
        } else {
            if let Some(found) = find(&row.before)? {
                return made(row, found);
            }
            let again_at = row.tried + MAY_STILL_COME;
            if started < again_at {
                return Err(ChangeError::Unsure { again_at }.into());
            }
        }
        save(row, started)?;
        let failed = match self.send(Method::POST, path, Some(body)) {
            Ok(json) => return made(row, reference(kind, json)?),
            Err(failed) => failed,
        };
        // The request itself can have taken a minute.
        let tried = Utc::now();
        if !failed.may_have_arrived {
            // An earlier try can have arrived just now. Then Jira says that the name is taken.
            if !is_first && let Ok(Some(found)) = find(&row.before) {
                return made(row, found);
            }
            row.before.clear();
            save(row, tried)?;
            return Err(failed.into());
        }
        save(row, tried)?;
        if matches!(failed.error, ApiError::SlowDown { .. }) {
            return Err(failed.into());
        }
        match find(&row.before)? {
            Some(found) => made(row, found),
            None => Err(ChangeError::Unsure {
                again_at: tried + MAY_STILL_COME,
            }
            .into()),
        }
    }

    /// Makes the sprint of a row, or finds the one that an earlier try made. That one gets what is
    /// in the form only when someone filled in something else since, because a colleague can have
    /// changed it.
    pub(super) fn make_sprint(
        &self,
        row: &mut Unfinished,
        board: &str,
        form: &SprintForm,
    ) -> Result<Reference, Stop> {
        let kind = RefKind::Sprint;
        let mut made = match self.made(row, kind)? {
            Some(made) => made,
            None => {
                let origin: u64 = board
                    .parse()
                    .map_err(|_| refused("There is no such board."))?;
                let mut body = Form::body(form);
                body["originBoardId"] = json!(origin);
                let all = || self.client.sprints_of(board, "active,future");
                let path = "/rest/agile/1.0/sprint";
                self.make(row, kind, form.name.trim(), all, path, &body)?
            }
        };
        self.keep(kind, &made.id, &made.json)?;
        if row.refill
            && !equal(form, &made.json)
            && let Ok(id) = made.id.parse()
        {
            let from = SprintForm::of(&made.json);
            self.edit_sprint(id, &from, &keep_filled(&from, form)?, false)?;
            made.name = form.name.trim().into();
        }
        self.filled_in(row)?;
        Ok(made)
    }
}

/// The form, with what Jira has where it's empty.
fn keep_filled<F: Form + DeserializeOwned>(theirs: &F, form: &F) -> Result<F, Stop> {
    let mut all = theirs.json();
    let filled = form.json().into_iter();
    all.extend(filled.filter(|(_, value)| !value.is_null() && value != ""));
    let all = serde_json::from_value(Value::Object(all));
    Ok(all.map_err(|_| ChangeError::Store(StoreError::Damaged))?)
}

impl Unfinished {
    /// The work items in the change itself. They have their real ids by now.
    fn work(&self) -> Vec<u64> {
        match &self.change {
            SiteChange::CompleteSprint { open: items, .. }
            | SiteChange::ReleaseFinished { items, .. } => items.clone(),
            _ => Vec::new(),
        }
    }
}

impl Stop {
    /// Whether trying the same again gives the same.
    fn is_final(&self) -> bool {
        match self {
            Stop::Jira(failed) => {
                !failed.may_have_arrived
                    && matches!(
                        failed.error,
                        ApiError::Refused { .. } | ApiError::NotFound | ApiError::NotAllowed
                    )
            }
            Stop::Say(error) => matches!(
                error,
                ChangeError::Refused { .. }
                    | ChangeError::Changed { .. }
                    | ChangeError::EditsFirst { .. }
            ),
        }
    }
}

impl Syncer {
    /// Goes on with the changes that someone started and that stopped halfway.
    pub(crate) fn go_through_unfinished(&mut self) -> Result<(), SyncError> {
        let goes = |row: &Unfinished| row.change.is_in_steps() && row.stuck.is_none();
        if !self.store.unfinished()?.iter().any(goes) {
            return Ok(());
        }
        let Some(ask) = self.changes.clone() else {
            return Ok(());
        };
        // ponytail: while someone waits for one of them, the others wait too. A lock per row when
        // that turns out to take long.
        let _alone = match ask.changing.steps.try_lock() {
            Ok(alone) => alone,
            Err(TryLockError::Poisoned(alone)) => alone.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(()),
        };
        let Ok(run) = ask.run() else {
            return Ok(());
        };
        let rows = self.store.unfinished()?;
        let mut failed = None;
        for (at, row) in rows.iter().enumerate() {
            let is_same = |other: &&Unfinished| other.change.is_same_work(&row.change);
            if !goes(row) || rows[at + 1..].iter().any(|it| is_same(&it)) {
                continue;
            }
            self.check_stop()?;
            let mut job = Job {
                row: row.clone(),
                was: rows[..at].iter().rfind(is_same).cloned(),
                asked: false,
                looks: false,
                begun: true,
            };
            let result = run.do_steps(&mut job);
            self.boards.changed = true;
            let Err(stop) = result else {
                continue;
            };
            if stop.is_final() {
                // To a dead token, nothing is there.
                self.check_sign_in()?;
                let reason = match ChangeError::from(stop) {
                    ChangeError::Refused { reason, fields } => {
                        let fields = fields.into_iter().map(|(_, message)| message);
                        let all = std::iter::once(reason).chain(fields);
                        all.filter(|it| !it.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ")
                    }
                    other => other.to_string(),
                };
                job.row.stuck = Some(Stuck::Refused { reason });
                self.store.save_unfinished(&job.row)?;
                self.send(SyncEvent::ReferencesChanged);
                continue;
            }
            match stop {
                Stop::Jira(it)
                    if matches!(it.error, ApiError::SignIn | ApiError::SlowDown { .. }) =>
                {
                    return Err(it.error.into());
                }
                Stop::Jira(it) => failed = Some(it.error),
                Stop::Say(ChangeError::Store(error)) => return Err(error.into()),
                // It waits until Jira can't be busy with it any more, or sync is stopping.
                Stop::Say(_) => {}
            }
        }
        failed.map_or(Ok(()), |error| Err(error.into()))
    }
}
