//! Changes to what isn't a work item: sprints, versions, components, filters, columns and boards.
//! Someone waits for the answer of Jira, and only then they are in the local copy.

mod features;
mod forms;
mod gadgets;
mod steps;
#[cfg(test)]
mod tests;
mod waiting;

use std::{
    cell::Cell,
    fmt,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ureq::http::Method;

use crate::{
    api::{ApiError, Client, DASHBOARDS, Failed, reference, text},
    ask::Ask,
    dashboards::{GadgetColour, Setup},
    edits::with_real_ids,
    forms::{from_json, to_json},
    model::{RefKind, Reference},
    store::{Store, StoreError},
    sync::{Command, SyncEvent},
};

pub use features::Features;
pub(crate) use features::FeaturesLater;
pub use forms::{
    BoardForm, BoardFrom, ComponentForm, DashboardForm, DefaultAssignee, FilterForm, OpenWork,
    RelatedWork, Share, SprintForm, VersionForm,
};
use forms::{Form, body, same};
use gadgets::position;
use steps::Affected;
pub use waiting::{Copied, Waiting};

/// How long after a request without an answer Jira can still be doing it.
const MAY_STILL_COME: TimeDelta = TimeDelta::minutes(2);
/// How long to remember that something was maybe made.
const KEEP_CREATING: TimeDelta = TimeDelta::hours(1);

/// Spaces, people and everything else go by their id. For an edit, `from` is what someone saw
/// when they started.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum SiteChange {
    CreateSprint {
        board: String,
        sprint: SprintForm,
    },
    EditSprint {
        id: u64,
        from: SprintForm,
        to: SprintForm,
    },
    StartSprint {
        id: u64,
        from: SprintForm,
        to: SprintForm,
    },
    CompleteSprint {
        id: u64,
        board: String,
        /// The statuses that count as done, from [`last_column`](crate::sprints::last_column).
        last: Vec<String>,
        /// The open work that the dialog shows. Jira has the rest.
        open: Vec<u64>,
        to: OpenWork,
    },
    /// Its open work goes to the backlog.
    DeleteSprint {
        id: u64,
    },
    /// Changes places with each of these, the nearest first, in the order of this board.
    MoveSprint {
        board: String,
        id: u64,
        swaps: Vec<u64>,
    },
    CreateVersion {
        space: String,
        version: VersionForm,
    },
    EditVersion {
        id: String,
        from: VersionForm,
        to: VersionForm,
    },
    Release {
        id: String,
        date: NaiveDate,
        /// The version that the open work goes to. `None` leaves it.
        open_to: Option<String>,
    },
    /// Makes a version for these work items and releases it when they all have it. This gives its
    /// id before that.
    ReleaseFinished {
        space: String,
        version: VersionForm,
        items: Vec<u64>,
        date: NaiveDate,
    },
    Unrelease {
        id: String,
    },
    ArchiveVersion {
        id: String,
        on: bool,
    },
    /// `None` puts it first.
    MoveVersion {
        id: String,
        after: Option<String>,
    },
    /// Work items get the other versions instead, or lose this one.
    DeleteVersion {
        id: String,
        fix_to: Option<String>,
        affects_to: Option<String>,
    },
    AddRelatedWork {
        version: String,
        work: RelatedWork,
    },
    EditRelatedWork {
        version: String,
        work: RelatedWork,
    },
    RemoveRelatedWork {
        version: String,
        id: String,
    },
    CreateComponent {
        space: String,
        component: ComponentForm,
    },
    EditComponent {
        id: String,
        from: ComponentForm,
        to: ComponentForm,
    },
    DeleteComponent {
        id: String,
        /// The component that its work items get instead.
        move_to: Option<String>,
    },
    CreateFilter(FilterForm),
    EditFilter {
        id: String,
        from: FilterForm,
        to: FilterForm,
    },
    DeleteFilter {
        id: String,
    },
    StarFilter {
        id: String,
        on: bool,
    },
    /// Makes someone else the owner.
    GiveFilter {
        id: String,
        to: String,
    },
    /// `None` goes back to everyone's own columns.
    FilterColumns {
        id: String,
        columns: Option<Vec<String>>,
    },
    /// None of them goes back to those of the site.
    MyColumns(Vec<String>),
    CreateBoard(BoardForm),
    DeleteBoard {
        id: String,
    },
    CreateDashboard(DashboardForm),
    EditDashboard {
        id: String,
        from: DashboardForm,
        to: DashboardForm,
    },
    /// With its gadgets and how they are set up.
    CopyDashboard {
        id: String,
        to: DashboardForm,
    },
    DeleteDashboard {
        id: String,
    },
    /// Gives the id of the new gadget. Places are a row and a column, both from 0.
    AddGadget {
        dashboard: String,
        /// The `id` of a [`GadgetKind`](crate::dashboards::GadgetKind).
        kind: String,
        at: (u16, u16),
    },
    MoveGadget {
        dashboard: String,
        gadget: u64,
        to: (u16, u16),
    },
    EditGadget {
        dashboard: String,
        gadget: u64,
        /// Jira keeps the old one when this is empty.
        title: String,
        /// And the old colour without one.
        colour: Option<GadgetColour>,
    },
    RemoveGadget {
        dashboard: String,
        gadget: u64,
    },
    /// For everyone who uses Jirst.
    SetUpGadget {
        dashboard: String,
        gadget: u64,
        setup: Setup,
    },
}

/// Why a change didn't happen, or maybe did.
#[derive(thiserror::Error)]
pub enum ChangeError {
    #[error("Jira refused this")]
    Refused {
        /// What isn't about one field. Empty when everything is.
        reason: String,
        /// By the name that Jira gives the field, such as `startDate`.
        fields: Vec<(String, String)>,
    },
    /// Someone else changed the same thing. These are their values, by the names in our form.
    #[error("Someone else changed this")]
    Changed { theirs: Value },
    /// Edits of these work items were refused, are in conflict, or didn't go in time.
    #[error("These changes aren't in Jira yet")]
    EditsFirst { items: Vec<u64> },
    /// Jira may still do it. After this time, trying again can't do it twice.
    #[error("Jira hasn't answered")]
    Unsure { again_at: DateTime<Utc> },
    /// Everything else of the filter is saved. Nothing after this share was tried.
    #[error("Jira changed only part of who can see this")]
    HalfShared {
        share: Share,
        /// Whether it had to be added, and not taken away.
        added: bool,
        reason: String,
        /// The id of the filter, when it is new. The next try has to be an edit of that one.
        made: Option<String>,
    },
    #[error("This needs a connection")]
    Offline,
    #[error("Jira asked us to wait")]
    SlowDown { until: DateTime<Utc> },
    #[error("Jira didn't accept this email and token")]
    SignIn,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Without what Jira wrote, so it can't end up in a log.
impl fmt::Debug for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChangeError({self})")
    }
}

/// A change in several steps that Jirst wrote down, so it can go on or find out what happened.
#[derive(Clone, PartialEq)]
pub struct Unfinished {
    pub id: i64,
    pub change: SiteChange,
    /// Ids of what was there before. A new one with the same name is ours.
    pub before: Vec<String>,
    /// The work items that have to move.
    pub open: Vec<u64>,
    /// The id of what was made on the way.
    pub made: Option<String>,
    pub tried: DateTime<Utc>,
    pub stuck: Option<Stuck>,
    /// An earlier try made it with something else filled in, so what is in the change now still
    /// has to go to Jira.
    pub(crate) refill: bool,
}

/// Why it waits for the person.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Stuck {
    NotCompleted,
    EditsRefused { items: Vec<u64> },
    Refused { reason: String },
}

fn read_unfinished(db: &Connection) -> Result<Vec<Unfinished>, StoreError> {
    let sql = "SELECT id, change, before, open, made, tried, stuck, refill FROM unfinished
                   ORDER BY id";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        let text = |at: usize| row.get::<_, String>(at);
        let stuck: Option<String> = row.get(6)?;
        all.push(Unfinished {
            id: row.get(0)?,
            change: from_json(&text(1)?)?,
            before: from_json(&text(2)?)?,
            open: from_json(&text(3)?)?,
            made: row.get(4)?,
            tried: DateTime::from_timestamp_millis(row.get(5)?).ok_or(StoreError::Damaged)?,
            stuck: stuck.map(|json| from_json(&json)).transpose()?,
            refill: row.get(7)?,
        });
    }
    Ok(all)
}

impl Store {
    /// The oldest first.
    pub fn unfinished(&self) -> Result<Vec<Unfinished>, StoreError> {
        read_unfinished(&self.db)
    }

    pub fn drop_unfinished(&mut self, id: i64) -> Result<(), StoreError> {
        let sql = "DELETE FROM unfinished WHERE id = ?1";
        self.db.execute(sql, [id])?;
        Ok(())
    }

    /// For tests of the app.
    #[doc(hidden)]
    pub fn add_unfinished(
        &mut self,
        change: &SiteChange,
        stuck: Option<&Stuck>,
    ) -> Result<i64, StoreError> {
        let id = self.write_down(change, &[], Utc::now())?;
        let sql = "UPDATE unfinished SET stuck = ?2 WHERE id = ?1";
        self.db
            .execute(sql, params![id, stuck.map(to_json).transpose()?])?;
        Ok(id)
    }

    /// For tests of the app: what an unfinished change made on the way.
    #[doc(hidden)]
    pub fn set_made(&mut self, unfinished: i64, made: &str) -> Result<(), StoreError> {
        let sql = "UPDATE unfinished SET made = ?2 WHERE id = ?1";
        self.db.execute(sql, params![unfinished, made])?;
        Ok(())
    }

    fn write_down(
        &mut self,
        change: &SiteChange,
        before: &[String],
        now: DateTime<Utc>,
    ) -> Result<i64, StoreError> {
        let sql = "INSERT INTO unfinished (change, before, open, tried) VALUES (?1, ?2, '[]', ?3)";
        // As one, because a new work item can get its real id at any moment. After this, that is put
        // in the row too.
        let saving = self.change()?;
        let change = with_real_ids(&saving, to_json(change)?)?;
        let values = params![change, to_json(&before)?, now.timestamp_millis()];
        saving.execute(sql, values)?;
        let id = saving.last_insert_rowid();
        saving.commit()?;
        Ok(id)
    }

    /// Forgets the sprints and boards that were maybe made long ago.
    fn forget_creating(&mut self, now: DateTime<Utc>) -> Result<(), StoreError> {
        let old = |row: &Unfinished| row.change.only_creates() && row.tried < now - KEEP_CREATING;
        for row in self.unfinished()?.iter().filter(|row| old(row)) {
            self.drop_unfinished(row.id)?;
        }
        Ok(())
    }
}

/// What changes need next to the client. All copies of an [`Ask`] share it.
#[derive(Clone, Default)]
pub(crate) struct Changing {
    pub home: Option<Home>,
    /// Held while something is made that can be there twice.
    making: Arc<Mutex<Last>>,
    /// Held during a change in steps, also by sync.
    steps: Arc<Mutex<Last>>,
    memory: Arc<Mutex<Memory>>,
    /// How long edits get to reach Jira, when tests can't wait for the usual time.
    pub patience: Option<Duration>,
}

/// The last change that worked, when, and the id of what it made.
type Last = Option<(SiteChange, Instant, Option<String>)>;

/// The changes that got no answer, so the next try looks before it does them again.
#[derive(Default)]
struct Memory {
    creating: Vec<SiteChange>,
    moving: Vec<Moving>,
    sharing: Vec<Sharing>,
}

/// A filter whose shares are only partly changed, so the next try knows that nobody else did it.
struct Sharing {
    id: String,
    /// Who can see it after each of the steps, because Jirst doesn't know which of them worked.
    states: Vec<Vec<Share>>,
}

/// A move of a sprint without an answer. After a while the same swaps mean moving it back.
struct Moving {
    id: u64,
    swaps: Vec<u64>,
    /// The order that it should give.
    goal: Vec<String>,
    at: DateTime<Utc>,
}

/// Where changes end up, and who has to know.
#[derive(Clone)]
pub(crate) struct Home {
    /// `None` after sync stopped, because signing out deletes the file.
    store: Arc<Mutex<Option<Store>>>,
    // Weak, because sync and the screen stop when the other side is gone.
    events: async_channel::WeakSender<SyncEvent>,
    commands: Weak<mpsc::Sender<Command>>,
    /// Has sync stop halfway through its lists to send edits.
    new_edit: Arc<AtomicBool>,
    /// Sync is stopping, so its own changes wait for the next time.
    stop: Arc<AtomicBool>,
}

impl Home {
    pub fn new(
        store: Store,
        events: &async_channel::Sender<SyncEvent>,
        commands: &Arc<mpsc::Sender<Command>>,
        new_edit: &Arc<AtomicBool>,
    ) -> Home {
        Home {
            store: Arc::new(Mutex::new(Some(store))),
            events: events.downgrade(),
            commands: Arc::downgrade(commands),
            new_edit: new_edit.clone(),
            stop: Arc::default(),
        }
    }

    /// For what sync does itself. It doesn't ask itself for another round, because that would
    /// also end its wait after an error.
    fn for_sync(mut self, stop: &Arc<AtomicBool>) -> Home {
        (self.commands, self.stop) = (Weak::new(), stop.clone());
        self
    }

    pub fn close(&self) {
        *self.store.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn store<T>(&self, f: impl FnOnce(&mut Store) -> Result<T, StoreError>) -> Result<T, Stop> {
        self.check_stop()?;
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        let store = store.as_mut().ok_or(ChangeError::Offline)?;
        f(store).map_err(|error| ChangeError::from(error).into())
    }

    fn check_stop(&self) -> Result<(), ChangeError> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(ChangeError::Offline),
            false => Ok(()),
        }
    }

    /// Has the screen show it, and sync look at the open board again.
    fn tell(&self, kind: RefKind) {
        if kind == RefKind::Dashboard {
            // Nothing else goes by those.
            return self.event(SyncEvent::DashboardChanged { id: None });
        }
        self.event(SyncEvent::ReferencesChanged);
        if kind == RefKind::Sprint
            && let Ok(boards) = self.store(|store| store.boards_with_settings())
        {
            // A board lists its sprints, and it knows this one already.
            for id in boards {
                self.event(SyncEvent::BoardChanged { id });
            }
        }
        self.command(Command::Now);
    }

    /// Has the screen show these work items again.
    fn tell_about(&self, keys: Vec<String>) {
        if !keys.is_empty() {
            self.event(SyncEvent::WorkItemsChanged { keys });
        }
    }

    fn event(&self, event: SyncEvent) {
        if let Some(events) = self.events.upgrade() {
            let _ = events.try_send(event);
        }
    }

    fn command(&self, command: Command) {
        if command == Command::Send {
            self.new_edit.store(true, Ordering::Relaxed);
        }
        if let Some(commands) = self.commands.upgrade() {
            let _ = commands.send(command);
        }
    }
}

/// Why a change stopped, before it's clear what that means.
enum Stop {
    Jira(Failed),
    Say(ChangeError),
}

impl From<Failed> for Stop {
    fn from(failed: Failed) -> Stop {
        Stop::Jira(failed)
    }
}

/// Only for questions, because those change nothing.
impl From<ApiError> for Stop {
    fn from(error: ApiError) -> Stop {
        Stop::Jira(Failed::new(error, false))
    }
}

impl From<ChangeError> for Stop {
    fn from(error: ChangeError) -> Stop {
        Stop::Say(error)
    }
}

impl From<Stop> for ChangeError {
    fn from(stop: Stop) -> ChangeError {
        let Failed { error, fields, .. } = match stop {
            Stop::Say(error) => return error,
            Stop::Jira(failed) => failed,
        };
        match error {
            ApiError::SignIn => ChangeError::SignIn,
            ApiError::Offline => ChangeError::Offline,
            ApiError::SlowDown { wait } => ChangeError::SlowDown {
                until: Utc::now() + wait,
            },
            ApiError::Refused { ref messages, .. } => {
                let mut general = messages.clone();
                general.retain(|message| !fields.iter().any(|(_, it)| it == message));
                let reason = match general.is_empty() && fields.is_empty() {
                    true => error.to_string(),
                    false => general.join(" "),
                };
                let ours = |(field, message): (String, String)| match &*field {
                    "filterName" => ("name".into(), message),
                    _ => (field, message),
                };
                ChangeError::Refused {
                    reason,
                    fields: fields.into_iter().map(ours).collect(),
                }
            }
            error => refused(&error.to_string()),
        }
    }
}

fn refused(reason: &str) -> ChangeError {
    ChangeError::Refused {
        reason: reason.into(),
        fields: Vec::new(),
    }
}

impl SiteChange {
    /// What it changes, when that is in one of the lists.
    fn about(&self) -> Option<(RefKind, String)> {
        Some(match self {
            SiteChange::EditSprint { id, .. }
            | SiteChange::StartSprint { id, .. }
            | SiteChange::CompleteSprint { id, .. }
            | SiteChange::DeleteSprint { id }
            | SiteChange::MoveSprint { id, .. } => (RefKind::Sprint, id.to_string()),
            SiteChange::EditVersion { id, .. }
            | SiteChange::Release { id, .. }
            | SiteChange::DeleteVersion { id, .. }
            | SiteChange::Unrelease { id }
            | SiteChange::ArchiveVersion { id, .. }
            | SiteChange::MoveVersion { id, .. }
            | SiteChange::AddRelatedWork { version: id, .. }
            | SiteChange::EditRelatedWork { version: id, .. }
            | SiteChange::RemoveRelatedWork { version: id, .. } => (RefKind::Version, id.clone()),
            SiteChange::EditComponent { id, .. } | SiteChange::DeleteComponent { id, .. } => {
                (RefKind::Component, id.clone())
            }
            SiteChange::EditFilter { id, .. }
            | SiteChange::DeleteFilter { id }
            | SiteChange::StarFilter { id, .. }
            | SiteChange::GiveFilter { id, .. }
            | SiteChange::FilterColumns { id, .. } => (RefKind::Filter, id.clone()),
            SiteChange::DeleteBoard { id } => (RefKind::Board, id.clone()),
            SiteChange::EditDashboard { id, .. }
            | SiteChange::CopyDashboard { id, .. }
            | SiteChange::DeleteDashboard { id }
            | SiteChange::AddGadget { dashboard: id, .. }
            | SiteChange::MoveGadget { dashboard: id, .. }
            | SiteChange::EditGadget { dashboard: id, .. }
            | SiteChange::RemoveGadget { dashboard: id, .. }
            | SiteChange::SetUpGadget { dashboard: id, .. } => (RefKind::Dashboard, id.clone()),
            SiteChange::CreateSprint { .. }
            | SiteChange::CreateVersion { .. }
            | SiteChange::ReleaseFinished { .. }
            | SiteChange::CreateComponent { .. }
            | SiteChange::CreateFilter(_)
            | SiteChange::MyColumns(_)
            | SiteChange::CreateBoard(_)
            | SiteChange::CreateDashboard(_) => return None,
        })
    }

    /// What someone filled in, for an edit. The names are those of the form.
    pub fn wanted(&self) -> Value {
        let json = serde_json::to_value(self).unwrap_or_default();
        let mut edits = json.as_object().into_iter().flat_map(Map::values);
        edits
            .find_map(|edit| edit.get("to").filter(|_| edit.get("from").is_some()))
            .cloned()
            .unwrap_or_default()
    }

    /// The same edit after someone saw `theirs` of [`ChangeError::Changed`], so it may replace those.
    pub fn settled(&self, theirs: &Value) -> SiteChange {
        let mut json = serde_json::to_value(self).unwrap_or_default();
        let edit = json.as_object_mut().and_then(|it| it.values_mut().next());
        if let Some(edit) = edit.filter(|edit| edit.get("from").is_some()) {
            for (name, value) in theirs.as_object().into_iter().flatten() {
                edit["from"][name] = value.clone();
            }
        }
        serde_json::from_value(json).unwrap_or_else(|_| self.clone())
    }

    fn deletes(&self) -> bool {
        matches!(
            self,
            SiteChange::DeleteSprint { .. }
                | SiteChange::DeleteVersion { .. }
                | SiteChange::DeleteComponent { .. }
                | SiteChange::DeleteFilter { .. }
                | SiteChange::DeleteBoard { .. }
                | SiteChange::DeleteDashboard { .. }
        )
    }

    /// Whether its row is only there to find what was made. Sync leaves those alone.
    pub(crate) fn only_creates(&self) -> bool {
        matches!(
            self,
            SiteChange::CreateSprint { .. } | SiteChange::CreateBoard(_)
        )
    }
}

impl Ask {
    fn run(&self) -> Result<Run<'_>, ChangeError> {
        Ok(Run {
            ask: self,
            client: self.client().map_err(|_| ChangeError::Offline)?,
            home: self.changing.home.as_ref().ok_or(ChangeError::Offline)?,
        })
    }

    pub(crate) fn for_sync(&self, stop: &Arc<AtomicBool>) -> Ask {
        let mut ask = self.clone();
        ask.changing.home = ask.changing.home.map(|home| home.for_sync(stop));
        ask
    }

    pub(crate) fn change_site(&self, change: &SiteChange) -> Result<Option<String>, ChangeError> {
        let run = self.run()?;
        self.explain(&run, change, run.once(change))
    }

    pub(crate) fn go_on_with(&self, unfinished: i64) -> Result<Option<String>, ChangeError> {
        let run = self.run()?;
        let _alone = lock(&self.changing.steps);
        let row = run.home.store(|store| store.unfinished_one(unfinished))?;
        // Without it, sync finished it.
        let Some(row) = row else { return Ok(None) };
        let change = row.change.clone();
        self.explain(&run, &change, run.try_again(row))
    }

    /// Finds out what an answer of Jira means.
    fn explain(
        &self,
        run: &Run,
        change: &SiteChange,
        result: Done,
    ) -> Result<Option<String>, ChangeError> {
        let failed = match result {
            Err(Stop::Jira(failed)) => failed,
            result => return result.map_err(ChangeError::from),
        };
        let not_there = matches!(
            failed.error,
            ApiError::NotFound | ApiError::NotAllowed | ApiError::Refused { .. }
        );
        if not_there {
            // To a dead token, Jira says that nothing is there.
            match self.check_sign_in() {
                Ok(()) => {}
                Err(ApiError::SignIn) => return Err(ChangeError::SignIn),
                // Then we can't tell, and what Jira said is still the reason.
                Err(_) => return Err(Stop::Jira(failed).into()),
            }
            // For a filter that is gone, Jira gives 400 when you delete it.
            if let Some((kind, id)) = change.about()
                && failed.fields.is_empty()
                && matches!(run.client.one(kind, &id), Ok(None))
            {
                run.forget(kind, &id)?;
                return match change.deletes() {
                    true => Ok(None),
                    false => Err(refused(
                        "This is gone. Someone deleted it, or you can't see it any more.",
                    )),
                };
            }
        }
        Err(Stop::Jira(failed).into())
    }
}

/// One change, while it runs.
struct Run<'a> {
    ask: &'a Ask,
    client: &'a Client,
    home: &'a Home,
}

type Done = Result<Option<String>, Stop>;

impl Run<'_> {
    /// Someone who presses a button twice wants one sprint, and gets the same one twice.
    fn once(&self, change: &SiteChange) -> Done {
        let slot = if change.is_in_steps() {
            &self.ask.changing.steps
        } else if change.only_creates()
            || matches!(
                change,
                SiteChange::AddRelatedWork { .. } | SiteChange::AddGadget { .. }
            )
        {
            &self.ask.changing.making
        } else {
            return self.change(change);
        };
        let asked = Instant::now();
        let mut last = lock(slot);
        if let Some((same, at, id)) = &*last
            && same == change
            && asked < *at
        {
            return Ok(id.clone());
        }
        let made = self.change(change)?;
        *last = Some((change.clone(), Instant::now(), made.clone()));
        Ok(made)
    }

    fn change(&self, change: &SiteChange) -> Done {
        match change {
            SiteChange::CreateSprint { board, sprint } => {
                return self.create_sprint(change, board, sprint);
            }
            SiteChange::EditSprint { id, from, to } => self.edit_sprint(*id, from, to, false)?,
            SiteChange::StartSprint { id, from, to } => self.edit_sprint(*id, from, to, true)?,
            SiteChange::CompleteSprint { .. } | SiteChange::ReleaseFinished { .. } => {
                return self.in_steps(change);
            }
            SiteChange::DeleteSprint { id } => {
                self.edits_first(|store| self.affected_by_sprint(store, *id))?;
                let path = format!("/rest/agile/1.0/sprint/{id}");
                self.send(Method::DELETE, &path, None)?;
                self.forget(RefKind::Sprint, &id.to_string())?;
            }
            SiteChange::MoveSprint { board, id, swaps } => self.move_sprint(board, *id, swaps)?,

            SiteChange::CreateVersion { space, version } => {
                let find = || self.client.versions(space);
                let body = in_space(version.body(), space)?;
                let path = "/rest/api/3/version";
                return self.create_named(change, RefKind::Version, version, find, path, &body);
            }
            SiteChange::EditVersion { id, from, to } => {
                if from.driver.is_some() && to.driver.is_none() {
                    // Jira ignores `null`, and gives a server error for an empty one.
                    return Err(refused(
                        "Jira doesn't let Jirst remove the driver. Choose someone else, or remove it in the browser.",
                    )
                    .into());
                }
                self.edit(RefKind::Version, id, from, to, |_, changes| {
                    self.put(&version(id), &body::<VersionForm>(changes))
                })?;
            }
            SiteChange::Release { id, date, open_to } => {
                self.edits_first(|_| Ok(Affected::with(id, &["fixVersions"])))?;
                self.release(id, *date, open_to.as_deref())?;
            }
            SiteChange::DeleteVersion {
                id,
                fix_to,
                affects_to,
            } => {
                self.edits_first(|_| Ok(Affected::with(id, &["fixVersions", "versions"])))?;
                let mut body = json!({});
                for (name, to) in [
                    ("moveFixIssuesTo", fix_to),
                    ("moveAffectedIssuesTo", affects_to),
                ] {
                    if let Some(to) = to {
                        let gone = |_| refused("There is no such version.");
                        body[name] = json!(to.parse::<u64>().map_err(gone)?);
                    }
                }
                let path = format!("{}/removeAndSwap", version(id));
                self.send(Method::POST, &path, Some(&body))?;
                self.forget(RefKind::Version, id)?;
            }
            SiteChange::Unrelease { id } => {
                let answer = self.put(&version(id), &json!({"released": false}))?;
                self.keep(RefKind::Version, id, &answer)?;
            }
            SiteChange::ArchiveVersion { id, on } => {
                let answer = self.put(&version(id), &json!({"archived": on}))?;
                self.keep(RefKind::Version, id, &answer)?;
            }
            SiteChange::MoveVersion { id, after } => self.move_version(id, after.as_deref())?,
            SiteChange::AddRelatedWork { version, work } => {
                return self.add_related_work(change, version, work);
            }
            SiteChange::EditRelatedWork { version, work } => {
                let mut body = related_work(work);
                body["relatedWorkId"] = json!(work.id);
                self.put(&related_work_of(version), &body)?;
            }
            SiteChange::RemoveRelatedWork { version, id } => {
                let path = related_work_of(version);
                let answer = self.send(Method::DELETE, &format!("{path}/{id}"), None);
                if let Err(failed) = answer {
                    // For one that is gone, Jira gives a server error.
                    let left = self.client.whole_list(&path);
                    if !left.is_ok_and(|all| all.iter().all(|it| it["relatedWorkId"] != **id)) {
                        return Err(failed.into());
                    }
                    self.ask.check_sign_in()?;
                }
            }

            SiteChange::CreateComponent { space, component } => {
                let find = || self.client.components(space);
                let mut body = component.body();
                // The only thing that Jira doesn't take by the id of the space.
                let there = self
                    .client
                    .get(&format!("/rest/api/3/project/{space}"), &[])?;
                body["project"] = json!(text(&there, "key")?);
                let (kind, path) = (RefKind::Component, "/rest/api/3/component");
                return self.create_named(change, kind, component, find, path, &body);
            }
            SiteChange::EditComponent { id, from, to } => {
                self.edit(RefKind::Component, id, from, to, |now, changes| {
                    // Each of these two can be someone else's, and then nobody saw that they don't
                    // go together. Jira takes it, and does as the space says.
                    let theirs = ComponentForm::of(now).json();
                    let after = |name: &str| changes.get(name).unwrap_or(&theirs[name]);
                    let is_about = ["lead", "assignee"].iter().any(|it| changes.contains_key(*it));
                    let has_none = after("lead").is_null()
                        && *after("assignee") == json!(DefaultAssignee::Lead);
                    if is_about && has_none {
                        // Or the form would start with the old lead again.
                        self.keep(RefKind::Component, id, now)?;
                        let text = "Someone else changed the lead or the default assignee just now. \
                                    Close this and edit it again.";
                        return Err(refused(text).into());
                    }
                    let path = format!("/rest/api/3/component/{id}");
                    self.put(&path, &body::<ComponentForm>(changes))
                })?;
            }

            SiteChange::DeleteComponent { id, move_to } => {
                self.edits_first(|_| Ok(Affected::with(id, &["components"])))?;
                let mut path = format!("/rest/api/3/component/{id}");
                if let Some(to) = move_to {
                    path += &format!("?moveIssuesTo={to}");
                }
                self.send(Method::DELETE, &path, None)?;
                self.forget(RefKind::Component, id)?;
            }

            SiteChange::CreateFilter(filter) => {
                let made = self.create_filter(change, filter);
                let id = match &made {
                    Ok(id) => id,
                    Err(Stop::Say(ChangeError::HalfShared { made, .. })) => made,
                    Err(_) => &None,
                };
                if let Some(id) = id {
                    // As in Jira. Without the star it is still there, on the page Filters.
                    self.star(id, true).ok();
                }
                return made;
            }
            SiteChange::EditFilter { id, from, to } => self.edit_filter(id, from, to)?,
            SiteChange::DeleteFilter { id } => {
                self.send(Method::DELETE, &filter(id), None)?;
                self.forget(RefKind::Filter, id)?;
            }
            SiteChange::StarFilter { id, on } => self.star(id, *on)?,
            SiteChange::GiveFilter { id, to } => {
                let path = format!("{}/owner", filter(id));
                self.put(&path, &json!({"accountId": to}))?;
                self.keep(RefKind::Filter, id, &Value::Null)?;
            }
            SiteChange::FilterColumns { id, columns } => {
                let path = format!("{}/columns", filter(id));
                match columns {
                    Some(columns) => self.put(&path, &json!({"columns": columns}))?,
                    None => self.send(Method::DELETE, &path, None)?,
                };
            }
            SiteChange::MyColumns(columns) => {
                let path = "/rest/api/3/user/columns";
                match columns.is_empty() {
                    true => self.send(Method::DELETE, path, None)?,
                    false => self.put(path, &json!({"columns": columns}))?,
                };
            }

            SiteChange::CreateBoard(board) => return self.create_board(board),
            SiteChange::DeleteBoard { id } => {
                let path = format!("/rest/agile/1.0/board/{id}");
                self.send(Method::DELETE, &path, None)?;
                self.forget(RefKind::Board, id)?;
            }

            SiteChange::CreateDashboard(form) => return self.create_dashboard(change, None, form),
            SiteChange::CopyDashboard { id, to } => {
                return self.create_dashboard(change, Some(id), to);
            }
            SiteChange::EditDashboard { id, from, to } => self.edit_dashboard(id, from, to)?,
            SiteChange::DeleteDashboard { id } => {
                self.send(Method::DELETE, &format!("{DASHBOARDS}/{id}"), None)?;
                self.forget(RefKind::Dashboard, id)?;
            }
            SiteChange::AddGadget {
                dashboard,
                kind,
                at,
            } => return self.add_gadget(change, dashboard, kind, *at),
            SiteChange::MoveGadget {
                dashboard,
                gadget,
                to,
            } => self.change_gadget(dashboard, *gadget, &json!({"position": position(*to)}))?,
            SiteChange::EditGadget {
                dashboard,
                gadget,
                title,
                colour,
            } => {
                let mut body = json!({});
                if let Some(colour) = colour {
                    body["color"] = json!(colour);
                }
                if !title.trim().is_empty() {
                    body["title"] = json!(title.trim());
                }
                self.change_gadget(dashboard, *gadget, &body)?;
            }
            SiteChange::RemoveGadget { dashboard, gadget } => {
                self.remove_gadget(dashboard, *gadget)?;
            }
            SiteChange::SetUpGadget {
                dashboard,
                gadget,
                setup,
            } => self.set_up_gadget(dashboard, *gadget, setup)?,
        }
        Ok(None)
    }

    fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Failed> {
        self.client.change(method, path, body)
    }

    fn put(&self, path: &str, body: &Value) -> Result<Value, Stop> {
        Ok(self.send(Method::PUT, path, Some(body))?)
    }

    /// Stores what Jira has now after a change to it. `answer` is what the change itself gave,
    /// for when Jira can't tell more.
    fn keep(&self, kind: RefKind, id: &str, answer: &Value) -> Result<(), Stop> {
        // Only once, because after another change it's old.
        let answer = Cell::new(Some(answer));
        let now = || match (self.client.one(kind, id), answer.take()) {
            (Err(_), Some(answer)) => reference(kind, answer.clone()).map(Some),
            (now, _) => now,
        };
        self.save_fetched(kind, now, |store, now| match now {
            Some(now) => {
                store.save_references(std::slice::from_ref(&now))?;
                match kind {
                    RefKind::Sprint => store.show_sprint(id, Some(&now)),
                    _ => Ok(()),
                }
            }
            None => remove(store, kind, id),
        })
    }

    /// Fetches something that a change made different, and stores it. Asks again when another
    /// change came in between, because the answer can be from before that one. When Jira can't
    /// give it, sync will bring it.
    fn save_fetched<T>(
        &self,
        kind: RefKind,
        fetch: impl Fn() -> Result<T, ApiError>,
        store: impl Fn(&mut Store, T) -> Result<(), StoreError>,
    ) -> Result<(), Stop> {
        // ponytail: after a few tries sync brings it. Only changes without a pause get there.
        for _ in 0..5 {
            let seen = self.client.seen(&[kind]);
            let Ok(now) = fetch() else { break };
            let stored = self
                .client
                .change_unless_changed(&seen, kind, || self.home.store(|it| store(it, now)));
            if let Some(stored) = stored {
                stored?;
                self.home.tell(kind);
                return Ok(());
            }
        }
        // What sync is fetching now can still be from before the change.
        self.save(kind, |_| Ok(()))
    }

    fn forget(&self, kind: RefKind, id: &str) -> Result<(), Stop> {
        self.save(kind, |store| remove(store, kind, id))
    }

    fn save(
        &self,
        kind: RefKind,
        store: impl FnOnce(&mut Store) -> Result<(), StoreError>,
    ) -> Result<(), Stop> {
        self.client.after_change(kind, || self.home.store(store))?;
        self.home.tell(kind);
        Ok(())
    }

    /// Sends only what is different, unless someone else changed that too.
    fn edit<F: Form>(
        &self,
        kind: RefKind,
        id: &str,
        from: &F,
        to: &F,
        send: impl FnOnce(&Value, Map<String, Value>) -> Result<Value, Stop>,
    ) -> Result<(), Stop> {
        let now = self.client.one(kind, id)?.ok_or(ApiError::NotFound)?;
        let changes = differences(from, to, &F::of(&now.json))?;
        let answer = match changes.is_empty() {
            true => now.json,
            false => send(&now.json, changes)?,
        };
        self.keep(kind, id, &answer)
    }

    fn edit_sprint(
        &self,
        id: u64,
        from: &SprintForm,
        to: &SprintForm,
        start: bool,
    ) -> Result<(), Stop> {
        let (id, path) = (id.to_string(), format!("/rest/agile/1.0/sprint/{id}"));
        let now = self.client.one(RefKind::Sprint, &id)?;
        let now = now.ok_or(ApiError::NotFound)?.json;
        let changes = differences(from, to, &SprintForm::of(&now))?;
        let start = start && now["state"] != "active";
        if start && now["state"] == "closed" {
            return Err(refused("This sprint is already completed.").into());
        }
        let removes_date = changes.values().any(Value::is_null);
        let mut fields = body::<SprintForm>(changes);
        if start {
            fields["state"] = json!("active");
            // Jira wants both. What you didn't change can have been changed by someone else.
            for date in ["startDate", "endDate"] {
                if fields.get(date).is_none() && !now[date].is_null() {
                    fields[date] = now[date].clone();
                }
            }
        }
        let unchanged = fields.as_object().is_none_or(Map::is_empty);
        let answer = if unchanged {
            now
        } else if removes_date {
            // `POST` ignores an empty date, and `PUT` empties everything that isn't there.
            let mut all = json!({});
            let known = ["name", "state", "goal", "startDate", "endDate"];
            for name in known.into_iter().chain(["completeDate", "originBoardId"]) {
                let value = fields.get(name).unwrap_or(&now[name]);
                if !value.is_null() {
                    all[name] = value.clone();
                }
            }
            self.put(&path, &all)?
        } else {
            self.send(Method::POST, &path, Some(&fields))?
        };
        self.keep(RefKind::Sprint, &id, &answer)
    }

    /// `board` is the one on the screen, because a sprint can show on boards that aren't its own.
    fn move_sprint(&self, board: &str, id: u64, swaps: &[u64]) -> Result<(), Stop> {
        let all = || self.client.sprints_of(board, "active,future");
        let ids = |all: Vec<Reference>| all.into_iter().map(|it| it.id).collect::<Vec<_>>();
        let mut order = ids(all()?);
        let id_text = id.to_string();
        let before = |order: &[String], other: &str| {
            let place = |id: &str| order.iter().position(|it| it == id);
            place(&id_text) < place(other)
        };
        let memory = || self.ask.changing.memory.lock();
        let memory = || memory().unwrap_or_else(PoisonError::into_inner);
        let earlier = {
            let moving = &mut memory().moving;
            moving.retain(|it| Utc::now() < it.at + MAY_STILL_COME);
            let at = moving
                .iter()
                .position(|it| it.id == id && it.swaps == swaps);
            at.map(|at| moving.remove(at).goal)
        };
        let goal = earlier.unwrap_or_else(|| {
            let mut goal = order.clone();
            for other in swaps {
                swap(&mut goal, &id_text, &other.to_string());
            }
            goal
        });
        let mut result = Ok(());
        for other in swaps.iter().map(u64::to_string) {
            if !order.contains(&id_text) || !order.contains(&other) {
                result = Err(refused("The order of the sprints changed. Try again.").into());
                break;
            }
            if before(&order, &other) == before(&goal, &other) {
                continue;
            }
            let path = format!("/rest/agile/1.0/sprint/{id}/swap");
            let number: u64 = other.parse().unwrap_or_default();
            let body = json!({"sprintToSwapWith": number});
            let Err(failed) = self.send(Method::POST, &path, Some(&body)) else {
                swap(&mut order, &id_text, &other);
                continue;
            };
            if failed.may_have_arrived {
                // A second swap would undo it, so look first whether Jira did it.
                if let Ok(now) = all() {
                    order = ids(now);
                    if before(&order, &other) == before(&goal, &other) {
                        continue;
                    }
                }
                memory().moving.push(Moving {
                    id,
                    swaps: swaps.to_vec(),
                    goal,
                    at: Utc::now(),
                });
            }
            result = Err(failed.into());
            break;
        }
        // Also after a failure, because some of them can have worked.
        let stored = self.save_fetched(RefKind::Sprint, all, |store, now| {
            store.save_in_order(&now)?;
            store.order_sprints(board, &now)
        });
        result.and(stored)
    }

    fn move_version(&self, id: &str, after: Option<&str>) -> Result<(), Stop> {
        let now = self.client.one(RefKind::Version, id)?;
        let now = now.ok_or(ApiError::NotFound)?;
        let body = match after {
            None => json!({"position": "First"}),
            Some(after) => {
                let after = self.client.one(RefKind::Version, after)?;
                let gone = || refused("The version to put it after is gone.");
                json!({"after": after.ok_or_else(gone)?.json["self"]})
            }
        };
        self.send(Method::POST, &format!("{}/move", version(id)), Some(&body))?;
        let space = now.json["projectId"].to_string();
        let (kind, all) = (RefKind::Version, || self.client.versions(&space));
        self.save_fetched(kind, all, |store, all| {
            store.replace_in_space(kind, &space, &all).map(drop)
        })
    }

    fn add_related_work(&self, change: &SiteChange, version: &str, work: &RelatedWork) -> Done {
        let path = related_work_of(version);
        let find = || {
            let all = self.client.whole_list(&path)?;
            let same = |it: &&Value| {
                it["category"] == *work.category
                    && it["title"] == *work.title
                    && it["url"] == *work.url
            };
            Ok(all.iter().find(same).cloned())
        };
        let made = self.create_once(change, find, || {
            self.send(Method::POST, &path, Some(&related_work(work)))
        })?;
        Ok(made["relatedWorkId"].as_str().map(String::from))
    }

    fn star(&self, id: &str, on: bool) -> Result<(), Stop> {
        let method = if on { Method::PUT } else { Method::DELETE };
        let answer = self.send(method, &format!("{}/favourite", filter(id)), None)?;
        self.keep(RefKind::Filter, id, &answer)
    }

    fn create_filter(&self, change: &SiteChange, filter: &FilterForm) -> Done {
        can_share(filter)?;
        // Jira would store a role as everyone in its space, so those are added afterwards.
        let mut first = filter.clone();
        first.viewers.retain(|it| !is_role(it));
        let find = || self.my_filters(&filter.name);
        let (body, path) = (first.body(), "/rest/api/3/filter");
        let made = self.create_named(change, RefKind::Filter, &first, find, path, &body)?;
        let role = filter.viewers.iter().find(|it| is_role(it));
        let Some((id, role)) = made.as_ref().zip(role) else {
            return Ok(made);
        };
        // The filter is there, so the next try has to be an edit of it, whatever went wrong.
        match self.share(id, &first.viewers, &filter.tidy().viewers) {
            Ok(()) => Ok(made),
            Err(Stop::Say(ChangeError::HalfShared {
                share,
                added,
                reason,
                ..
            })) => Err(ChangeError::HalfShared {
                share,
                added,
                reason,
                made,
            }
            .into()),
            Err(stop) => Err(ChangeError::HalfShared {
                share: role.clone(),
                added: true,
                reason: match stop {
                    Stop::Jira(failed) => failed.error.to_string(),
                    Stop::Say(error) => error.to_string(),
                },
                made,
            }
            .into()),
        }
    }

    fn edit_filter(&self, id: &str, from: &FilterForm, to: &FilterForm) -> Result<(), Stop> {
        let there = self.client.one(RefKind::Filter, id)?;
        let there = there.ok_or(ApiError::NotFound)?.json;
        let now = FilterForm::of(&there);
        let mut from = from.clone();
        // Someone who changes only the name or the query leaves the shares as they are in Jira.
        let has_new_viewers = !is_same(&from.tidy().viewers, &to.tidy().viewers);
        let is_ours = lock(&self.ask.changing.memory)
            .sharing
            .iter()
            .filter(|it| it.id == id)
            .any(|it| it.states.iter().any(|state| is_same(state, &now.viewers)));
        if has_new_viewers && is_ours {
            from.viewers = now.viewers.clone();
        }
        let mut changes = differences(&from, to, &now)?;
        if changes.contains_key("viewers") || changes.contains_key("editors") {
            can_share(&now)?;
            can_share(to)?;
        }
        let wanted = to.tidy().viewers;
        let has_role = now.viewers.iter().chain(&wanted).any(is_role);
        let one_by_one = has_role && changes.remove("viewers").is_some();
        if one_by_one && there["owner"]["accountId"] != *self.ask.account_id() {
            return Err(refused(
                "Only the owner can change who sees a filter that is shared with a role.",
            )
            .into());
        }
        let answer = match changes.is_empty() {
            true => there,
            false => self.put(&filter(id), &body::<FilterForm>(changes))?,
        };
        match one_by_one {
            true => self.share(id, &now.viewers, &wanted),
            false => {
                self.shared(id);
                self.keep(RefKind::Filter, id, &answer)
            }
        }
    }

    /// Changes who sees a filter one share at a time, because a list can't have a role in it.
    /// What goes is first, so when it stops halfway fewer people see it and never more.
    fn share(&self, id: &str, old: &[Share], wanted: &[Share]) -> Result<(), Stop> {
        lock(&self.ask.changing.memory).sharing.push(Sharing {
            id: id.into(),
            states: states(old, wanted),
        });
        let result = self.share_one_by_one(id, wanted);
        if result.is_ok() {
            self.shared(id);
        }
        // Also after a failure, because some of it can have worked.
        let stored = self.keep(RefKind::Filter, id, &Value::Null);
        result.and(stored)
    }

    fn share_one_by_one(&self, id: &str, wanted: &[Share]) -> Result<(), Stop> {
        let path = format!("{}/permission", filter(id));
        let there = || self.client.whole_list(&path);
        let half = |share: &Share, added: bool, failed: Failed| match failed.error {
            ApiError::Refused { .. } | ApiError::NotAllowed | ApiError::NotFound => {
                // The other field says the same about whoever asked.
                let said = failed.fields.iter().find(|(name, _)| name == "shares");
                let reason = said.map(|(_, text)| text.clone());
                Stop::Say(ChangeError::HalfShared {
                    share: share.clone(),
                    added,
                    reason: reason.unwrap_or_else(|| failed.error.to_string()),
                    made: None,
                })
            }
            _ => failed.into(),
        };
        let now: Vec<Share> = there()?.iter().map(Share::of).collect();
        for share in now.iter().filter(|it| has_to_go(it, wanted)) {
            // Every change gives all of them new ids.
            let all = there()?;
            let Some(old) = all.iter().find(|it| Share::of(it) == *share) else {
                continue;
            };
            let path = format!("{path}/{}", old["id"]);
            self.send(Method::DELETE, &path, None)
                .map_err(|failed| half(share, false, failed))?;
        }
        for share in wanted.iter().filter(|it| !now.contains(it)) {
            self.send(Method::POST, &path, share.alone().as_ref())
                .map_err(|failed| half(share, true, failed))?;
        }
        Ok(())
    }

    /// Nothing is half done any more.
    fn shared(&self, id: &str) {
        let memory = &mut lock(&self.ask.changing.memory);
        memory.sharing.retain(|it| it.id != id);
    }

    /// The filters of this person with this text in their name.
    fn my_filters(&self, name: &str) -> Result<Vec<Reference>, ApiError> {
        let me = self.ask.account_id();
        let query = [
            ("filterName", name.trim()),
            ("accountId", me),
            ("expand", "description,jql,sharePermissions,editPermissions"),
        ];
        let all = self
            .client
            .pages("/rest/api/3/filter/search", "values", 50, &query)?;
        let filter = |json| reference(RefKind::Filter, json);
        all.into_iter().map(filter).collect()
    }

    /// Makes something whose name can be there only once.
    fn create_named<F: Form>(
        &self,
        change: &SiteChange,
        kind: RefKind,
        form: &F,
        all: impl Fn() -> Result<Vec<Reference>, ApiError>,
        path: &str,
        body: &Value,
    ) -> Done {
        let find = || {
            // Someone who may edit a filter may see it, so Jira keeps only one of those.
            let ours = |it: &Reference| match kind {
                RefKind::Filter => {
                    let (ours, theirs) = (form.json(), F::of(&it.json).json());
                    let shares = |form: &Map<String, Value>| {
                        let lists = ["viewers", "editors"].map(|name| form[name].as_array());
                        json!(lists.into_iter().flatten().flatten().collect::<Vec<_>>())
                    };
                    ["name", "jql", "description"]
                        .iter()
                        .all(|name| ours[*name] == theirs[*name])
                        && same(&shares(&ours), &shares(&theirs))
                }
                _ => equal(form, &it.json),
            };
            Ok(all()?.into_iter().find(ours).map(|it| it.json))
        };
        let made = self.create_once(change, find, || self.send(Method::POST, path, Some(body)))?;
        let made = reference(kind, made)?;
        self.keep(kind, &made.id, &made.json)?;
        Ok(Some(made.id))
    }

    /// Makes something, unless an earlier try without an answer did.
    fn create_once(
        &self,
        change: &SiteChange,
        find: impl Fn() -> Result<Option<Value>, ApiError>,
        make: impl FnOnce() -> Result<Value, Failed>,
    ) -> Result<Value, Stop> {
        let memory = || self.ask.changing.memory.lock();
        let memory = || memory().unwrap_or_else(PoisonError::into_inner);
        let tried = memory().creating.contains(change);
        let forget = || memory().creating.retain(|it| it != change);
        if tried && let Some(found) = find()? {
            forget();
            return Ok(found);
        }
        let failed = match make() {
            Ok(made) => {
                forget();
                return Ok(made);
            }
            Err(failed) => failed,
        };
        if failed.may_have_arrived && !tried {
            memory().creating.push(change.clone());
        }
        // An earlier try can have arrived just now. Then Jira says that the name is taken.
        if (failed.may_have_arrived || tried)
            && let Ok(Some(found)) = find()
        {
            forget();
            return Ok(found);
        }
        if !failed.may_have_arrived && matches!(failed.error, ApiError::Refused { .. }) {
            forget();
        }
        Err(failed.into())
    }

    fn create_sprint(&self, change: &SiteChange, board: &str, sprint: &SprintForm) -> Done {
        let name = sprint.name.trim();
        // One of the same name counts too. What else is different is changed below.
        let same = |other: &SiteChange| {
            matches!(other, SiteChange::CreateSprint { board: on, sprint }
                if on == board && sprint.name.trim() == name)
        };
        let made = self.written_down(change, same, |row| self.make_sprint(row, board, sprint))?;
        Ok(Some(made.id))
    }

    fn create_board(&self, board: &BoardForm) -> Done {
        let filter = match &board.from {
            BoardFrom::Filter(id) => id.clone(),
            BoardFrom::Spaces {
                filter: Some(id), ..
            } => id.clone(),
            BoardFrom::Spaces { ids, filter: None } => self.filter_for(&board.name, ids)?,
        };
        let name = board.name.trim();
        let kind = if board.scrum { "scrum" } else { "kanban" };
        let number: u64 = filter
            .parse()
            .map_err(|_| refused("There is no such filter."))?;
        let place = match &board.space {
            Some(space) => json!({"type": "project", "projectKeyOrId": space}),
            None => json!({"type": "user"}),
        };
        let body = json!({"name": name, "type": kind, "filterId": number, "location": place});
        // With the filter in it, a second try is the same change.
        let change = SiteChange::CreateBoard(BoardForm {
            name: name.into(),
            from: BoardFrom::Filter(filter),
            ..board.clone()
        });
        let path = "/rest/agile/1.0/board";
        let all = || {
            let all = self
                .client
                .pages(path, "values", 50, &[("name", name), ("type", kind)])?;
            let board = |json| reference(RefKind::Board, json);
            all.into_iter().map(board).collect()
        };
        let same = |other: &SiteChange| *other == change;
        let made = self.written_down(&change, same, |row| {
            let made = match self.made(row, RefKind::Board)? {
                Some(made) => made,
                None => self.make(row, RefKind::Board, name, all, path, &body)?,
            };
            self.keep(RefKind::Board, &made.id, &made.json)?;
            Ok(made)
        })?;
        Ok(Some(made.id))
    }

    /// The filter for a board with everything in these spaces. When the board is refused, the
    /// next try finds the one that is there already.
    fn filter_for(&self, board: &str, spaces: &[String]) -> Result<String, Stop> {
        let [first, ..] = spaces else {
            return Err(refused("Choose a space.").into());
        };
        let share = self.client.permissions(first)?.share;
        let spaces_of = |id: &String| Share::Space { id: id.clone() };
        let mut filter = FilterForm {
            name: filter_name(board),
            description: String::new(),
            jql: query_for(spaces),
            viewers: match share {
                true => spaces.iter().map(spaces_of).collect(),
                false => Vec::new(),
            },
            editors: Vec::new(),
        };
        let there = self.my_filters(&filter.name)?;
        // Jira keeps the filter of a deleted board, and a name can be there only once.
        let first = filter.name.clone();
        for number in 2.. {
            match there.iter().find(|it| it.name == filter.name) {
                Some(there) if equal(&filter, &there.json) => return Ok(there.id.clone()),
                Some(_) => filter.name = format!("{first} {number}"),
                None => break,
            }
        }
        let made = self.create_filter(&SiteChange::CreateFilter(filter.clone()), &filter)?;
        Ok(made.ok_or_else(|| ApiError::Unexpected("a filter without id".into()))?)
    }

    /// Makes something whose name can be there twice. So it is written down first, until all is
    /// done or Jira certainly made nothing.
    fn written_down(
        &self,
        change: &SiteChange,
        same: impl Fn(&SiteChange) -> bool,
        make: impl FnOnce(&mut Unfinished) -> Result<Reference, Stop>,
    ) -> Result<Reference, Stop> {
        let now = Utc::now();
        let mut row = self.home.store(|store| {
            store.forget_creating(now)?;
            if let Some(row) = store.unfinished()?.into_iter().find(|it| same(&it.change)) {
                return Ok(row);
            }
            let id = store.write_down(change, &[], now)?;
            store.unfinished_one(id)?.ok_or(StoreError::Damaged)
        })?;
        row.refill |= row.change != *change;
        let made = make(&mut row);
        if made.is_ok() || row.before.is_empty() {
            self.home.store(|store| store.drop_unfinished(row.id))?;
        }
        made
    }
}

/// The filter that Jirst makes for a board with this name.
pub fn filter_name(board: &str) -> String {
    format!("Filter for {}", board.trim())
}

/// Everything in these spaces, by their ids, in the order that people give it.
pub fn query_for(spaces: &[String]) -> String {
    format!("project in ({}) ORDER BY Rank ASC", spaces.join(", "))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What someone changed, by the names in the form. Leaves out what Jira has already.
fn differences<F: Form>(from: &F, to: &F, theirs: &F) -> Result<Map<String, Value>, ChangeError> {
    let (from, mut to, theirs) = (from.json(), to.json(), theirs.json());
    to.retain(|name, to| !same(to, &from[name]) && !same(to, &theirs[name]));
    let mut conflicts = Map::new();
    for (name, value) in theirs {
        if to.contains_key(&name) && !same(&value, &from[&name]) {
            conflicts.insert(name, value);
        }
    }
    match conflicts.is_empty() {
        true => Ok(to),
        false => Err(ChangeError::Changed {
            theirs: Value::Object(conflicts),
        }),
    }
}

/// Whether Jira has exactly what is in this form.
fn equal<F: Form>(form: &F, json: &Value) -> bool {
    let (ours, theirs) = (form.json(), F::of(json).json());
    ours.iter().all(|(name, value)| same(value, &theirs[name]))
}

fn is_same(a: &[Share], b: &[Share]) -> bool {
    a.iter().all(|it| b.contains(it)) && b.iter().all(|it| a.contains(it))
}

/// Everyone takes the place of all others by itself.
fn has_to_go(share: &Share, wanted: &[Share]) -> bool {
    wanted != [Share::Everyone] && !wanted.contains(share) && *share != Share::Hidden
}

/// Who can see a filter before and after each step of changing that one share at a time.
fn states(old: &[Share], wanted: &[Share]) -> Vec<Vec<Share>> {
    let mut now = old.to_vec();
    let mut all = vec![now.clone()];
    for share in old.iter().filter(|it| has_to_go(it, wanted)) {
        now.retain(|it| it != share);
        all.push(now.clone());
    }
    for share in wanted.iter().filter(|it| !old.contains(it)) {
        if *share == Share::Everyone {
            now.clear();
        }
        now.push(share.clone());
        all.push(now.clone());
    }
    all
}

fn is_role(share: &Share) -> bool {
    matches!(share, Share::Role { .. })
}

/// Refuses sharing that Jira would change into something else.
fn can_send(shares: &[Share]) -> Result<(), ChangeError> {
    match shares.iter().all(|share| share.json().is_some()) {
        true => Ok(()),
        false => Err(refused(
            "This is shared in a way that Jirst can't change. Change sharing in the browser.",
        )),
    }
}

/// A filter can get roles, but only for those who see it.
fn can_share(filter: &FilterForm) -> Result<(), ChangeError> {
    let mut viewers = filter.viewers.clone();
    viewers.retain(|it| !is_role(it));
    can_send(&viewers)?;
    can_send(&filter.editors)
}

fn swap(order: &mut [String], one: &str, other: &str) {
    let place = |id: &str| order.iter().position(|it| it == id);
    if let (Some(one), Some(other)) = (place(one), place(other)) {
        order.swap(one, other);
    }
}

fn remove(store: &mut Store, kind: RefKind, id: &str) -> Result<(), StoreError> {
    store.remove_reference(kind, id)?;
    match kind {
        RefKind::Sprint => store.show_sprint(id, None),
        _ => Ok(()),
    }
}

fn in_space(mut body: Value, space: &str) -> Result<Value, ChangeError> {
    let id: u64 = space
        .parse()
        .map_err(|_| refused("There is no such space."))?;
    body["projectId"] = json!(id);
    Ok(body)
}

fn version(id: &str) -> String {
    format!("/rest/api/3/version/{id}")
}

fn filter(id: &str) -> String {
    format!("/rest/api/3/filter/{id}")
}

pub(crate) fn related_work_of(version: &str) -> String {
    format!("/rest/api/3/version/{version}/relatedwork")
}

fn related_work(work: &RelatedWork) -> Value {
    json!({"category": work.category, "title": work.title, "url": work.url})
}
