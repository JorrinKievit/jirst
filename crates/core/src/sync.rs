//! Keeps the local copy equal to the site: first copy, changes and removals.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use chrono::{DateTime, Datelike, Days, TimeDelta, Timelike, Utc};

use crate::{
    agents::sync::Agents,
    api::{ApiError, Client, Seen},
    ask::{Ask, Cards, CardsSlot},
    board::refresh::Boards,
    dashboards::{DashboardSlot, Dashboards},
    duration::WorkTime,
    edits::{UPLOAD_LIMIT, Upload, moved_sprint},
    files::Files,
    forms::Forms,
    log::{Histories, HistorySlot, HistoryState},
    model::{Account, RefKind, Reference, WorkItem},
    notices::{NoticeStore, start_notices},
    session::Session,
    site_changes::{FeaturesLater, Home},
    store::{
        CONFLUENCE, DbKey, JQL_WORDS, MY_ID, MY_NAME, Store, StoreError, TIME_ZONE, TRACKS_TIME,
        VOTES, WATCHES, WEEK_START, WORK_TIME,
    },
    wiki::{WikiCommand, WikiEvent, WikiSync},
};

/// Work items per page. Jira gives no more than 100 when asked for all fields.
pub(crate) const PAGE: u32 = 100;
pub(crate) const IDS_PAGE: u32 = 5000;

/// Above this many work items, someone chooses which spaces to copy.
pub const LARGE_SITE: u64 = 50_000;

pub(crate) const CHANGES_FOCUSED: Duration = Duration::from_secs(15);
const CHANGES_IN_BACKGROUND: Duration = Duration::from_secs(60);
const IDS_EVERY: Duration = Duration::from_secs(10 * 60);
const REFERENCES_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long the lists or the removals wait after they failed.
pub(crate) const RETRY_PART: Duration = Duration::from_secs(5 * 60);
const JQL_WORDS_EVERY: TimeDelta = TimeDelta::days(1);
const WEEK_START_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How many versions, components and sprints to ask for before checking for changes again.
/// A site with hundreds of spaces needs a thousand requests.
const LISTS_PER_ROUND: usize = 40;
/// How long edits go before changes from Jira come in. Hundreds of edits take minutes.
const SEND_AT_MOST: Duration = Duration::from_secs(20);
/// How long notices wait at most for history.
const NOTICES_WAIT: Duration = Duration::from_secs(10);
const RETRY_AFTER: [u64; 4] = [5, 10, 20, 60];

// Settings that sync keeps in the local copy.
/// Ids of the chosen spaces as a JSON list. Missing means all spaces.
pub(crate) const SPACES: &str = "sync.spaces";
/// The oldest change the first copy has reached.
const FIRST_COPY_OLDEST: &str = "sync.first_copy_oldest";
pub(crate) const FIRST_COPY_DONE: &str = "sync.first_copy_done";
/// Work items that an older Jirst didn't copy completely, as a JSON list of ids.
const INCOMPLETE: &str = "sync.incomplete";
/// Answers when this person can use the Confluence of the site.
const SPACES_OF_PAGES: &str = "/wiki/api/v2/spaces";
/// When the words of JQL came in.
const JQL_WORDS_AT: &str = "sync.jql_words_at";
/// Changes before this time are in. Moves only after Jira proved that it knows us.
const CHANGES_SINCE: &str = "sync.changes_since";

/// How new the work items in the local copy are, also when Jirst has just started.
pub fn changes_since(store: &Store) -> Option<DateTime<Utc>> {
    let at = store.setting(CHANGES_SINCE).ok()??;
    Some(DateTime::parse_from_rfc3339(&at).ok()?.to_utc())
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyncEvent {
    /// A list, the time zone, the first day of the week or the forms of a space changed.
    ReferencesChanged,
    WorkItemsChanged {
        keys: Vec<String>,
    },
    /// Others did something that this person wants to know, with the ids of all notices that nobody
    /// called [`Store::told`] for and that no event had. At most one per round.
    Notices {
        new: Vec<String>,
        /// They came in before now, such as while Jirst was closed.
        is_first: bool,
    },
    /// What changed on these work items is here now. It comes after `WorkItemsChanged`.
    HistoryChanged {
        items: Vec<u64>,
        state: HistoryState,
    },
    /// Jira made a new work item, so its temporary id `was` is gone. The keys of both follow in
    /// `WorkItemsChanged`.
    Created {
        was: u64,
        id: u64,
        key: String,
    },
    Progress {
        done: u64,
        total: u64,
    },
    /// Jira shows an internal note on this work item to the customer.
    NoteShows {
        key: String,
    },
    /// How far a file is, by the id of its edit. Only while its bytes go out.
    Uploading {
        edit: i64,
        percent: u8,
    },
    /// Search doesn't find everything yet in a local copy from an older Jirst.
    PreparingSearch,
    SearchReady,
    Synced {
        at: DateTime<Utc>,
    },
    Waiting {
        until: DateTime<Utc>,
    },
    Offline,
    SignInNeeded,
    /// The site is large. Sync goes on after `choose_spaces`, with a new syncer.
    ChooseSpaces,
    /// Something about the copy of Confluence.
    Wiki(WikiEvent),
    /// Something else went wrong. Sync tries again later.
    Failed {
        reason: String,
    },
    /// New settings, answers, versions or sprints of this board are stored.
    BoardChanged {
        id: String,
    },
    /// The gadgets of this dashboard, or the list of them all without an id.
    DashboardChanged {
        id: Option<String>,
    },
    /// Jira doesn't give this board, or not all of it. Sync tries again later.
    BoardFailed {
        id: String,
        reason: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the site is too large to copy without choosing spaces")]
    TooLarge,
    #[error("sync was stopped")]
    Stopped,
}

/// The board that is on the screen, and what the last `build` said about it.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenBoard {
    pub id: String,
    /// The queries that Jira has to answer.
    pub asks: Vec<String>,
    /// Ids of the spaces whose versions and components have to stay fresh.
    pub spaces: Vec<String>,
}

/// Where the screen leaves the board it opened. The inner `None` means it closed the board.
pub(crate) type OpenSlot = Arc<Mutex<Option<Option<OpenBoard>>>>;
pub(crate) type SpaceSlot = Arc<Mutex<Vec<String>>>;

pub struct Syncer {
    /// The window has it.
    pub(crate) focused: bool,
    pub(crate) agents: Agents,
    pub(crate) client: Client,
    pub(crate) store: Store,
    pub(crate) account: Account,
    pub(crate) events: async_channel::Sender<SyncEvent>,
    stop: Arc<AtomicBool>,
    /// There is an edit that sync hasn't looked at.
    pub(crate) new_edit: Arc<AtomicBool>,
    /// For the changes to a site that stopped halfway. `None` in tests that don't have any.
    pub(crate) changes: Option<Ask>,
    /// The edits that an earlier sync left halfway wait again.
    edits_released: bool,
    search_ready: bool,
    pub(crate) ids_due: Instant,
    pub(crate) references_due: Instant,
    /// When we last asked for the lists of the site.
    lists_asked: Option<Instant>,
    /// A work item refers to something that they don't have.
    lists_incomplete: bool,
    /// Goals and Atlassian projects without a name here.
    pub(crate) homes_unnamed: HashSet<String>,
    homes_due: Instant,
    /// After it went wrong, also for new ones. By [`HomeKind`], because a site can have one of them.
    pub(crate) homes_not_before: [Instant; 2],
    week_start_due: Instant,
    jql_words_due: Instant,
    /// What the last refresh of the lists still has to fetch.
    lists_left: Vec<(RefKind, String)>,
    pub(crate) boards: Boards,
    pub(crate) dashboards: Dashboards,
    pub(crate) cards: Cards,
    pub(crate) forms: Forms,
    pub(crate) features_later: FeaturesLater,
    pub(crate) files: Option<Files>,
    /// Where the copy of Confluence goes, and its key.
    wiki: Option<(PathBuf, DbKey)>,
    pub(crate) upload: Option<Upload>,
    /// Wakes sync when an upload is over. Weak, because sync ends when nobody else has it.
    pub(crate) wake: Weak<mpsc::Sender<Command>>,
    pub(crate) histories: Histories,
    /// The notices that were in an event already. `None` before the first one.
    announced: Option<HashSet<String>>,
    /// Since when notices wait for history that is on its way.
    notices_wait: Option<Instant>,
    /// How long it sent edits since it last looked at what changed in Jira.
    pub(crate) sending: Duration,
    pub(crate) send_at_most: Duration,
    /// Changes from Jira came in this round.
    saw_changes: bool,
    /// It stopped sending to look at that.
    pub(crate) more_to_send: bool,
    /// Edits that Jira refused together with others, so each goes on its own.
    pub(crate) alone: HashSet<i64>,
}

/// Limits the local copy to these spaces. Needs the list of spaces in the store.
pub fn choose_spaces(store: &mut Store, keys: &[String]) -> Result<(), StoreError> {
    // Ids, because a space can get another key.
    let spaces = store.references(RefKind::Space)?;
    let chosen = spaces.iter().filter(|space| {
        let key = space.json["key"].as_str();
        key.is_some_and(|key| keys.iter().any(|chosen| chosen == key))
    });
    let ids: Vec<&str> = chosen.map(|space| &*space.id).collect();
    store.set_setting(SPACES, &serde_json::json!(ids).to_string())?;
    // One that is added later is copied first.
    let sql = "DELETE FROM notice_since WHERE space NOT IN (SELECT value FROM json_each(?1))";
    store
        .db
        .execute(sql, [serde_json::json!(ids).to_string()])?;
    Ok(())
}

/// Ids of the spaces the local copy is limited to. `None` means it holds all of them.
pub fn chosen_spaces(store: &Store) -> Result<Option<Vec<String>>, StoreError> {
    let ids = store.setting(SPACES)?.map(|ids| serde_json::from_str(&ids));
    let ids: Option<Vec<String>> = ids.transpose().map_err(|_| StoreError::Damaged)?;
    match ids {
        // The query for no spaces is an error, and one for all of them would be wrong.
        Some(ids) if ids.is_empty() => Err(StoreError::Damaged),
        ids => Ok(ids),
    }
}

/// Whether the first copy is complete. Until then work items can be missing.
pub fn is_copied(store: &Store) -> Result<bool, StoreError> {
    Ok(store.setting(FIRST_COPY_DONE)?.is_some())
}

/// The query for all work items on a site. Jira refuses queries without any restriction.
pub const EVERYTHING: &str = "created >= \"1970-01-02\"";

/// How many minutes back to ask for changes: the whole gap, rounded up, plus two.
pub fn minutes_to_ask(since: DateTime<Utc>, now: DateTime<Utc>) -> i64 {
    if now < since {
        // The clock went back, so the gap is unknown.
        return 24 * 60;
    }
    ((now - since).num_seconds() + 59) / 60 + 2
}

/// Splits errors in those that only concern one part of sync, and those that stop everything.
pub(crate) fn or_stop(result: Result<(), SyncError>) -> Result<Option<SyncError>, SyncError> {
    match result {
        Ok(()) => Ok(None),
        Err(SyncError::Api(error))
            if !matches!(error, ApiError::SignIn | ApiError::SlowDown { .. }) =>
        {
            Ok(Some(error.into()))
        }
        Err(error) => Err(error),
    }
}

impl Syncer {
    pub fn new(
        client: Client,
        store: Store,
        account: Account,
        events: async_channel::Sender<SyncEvent>,
    ) -> Syncer {
        Syncer {
            focused: true,
            agents: Agents::default(),
            client,
            store,
            account,
            events,
            stop: Arc::default(),
            new_edit: Arc::default(),
            changes: None,
            edits_released: false,
            search_ready: false,
            ids_due: Instant::now(),
            references_due: Instant::now(),
            lists_asked: None,
            lists_incomplete: false,
            homes_unnamed: HashSet::new(),
            homes_due: Instant::now(),
            homes_not_before: [Instant::now(); 2],
            week_start_due: Instant::now(),
            jql_words_due: Instant::now(),
            lists_left: Vec::new(),
            boards: Boards::default(),
            dashboards: Dashboards::default(),
            cards: Cards::default(),
            forms: Forms::default(),
            features_later: FeaturesLater::default(),
            files: None,
            wiki: None,
            upload: None,
            wake: Weak::new(),
            histories: Histories::default(),
            announced: None,
            notices_wait: None,
            sending: Duration::ZERO,
            send_at_most: SEND_AT_MOST,
            saw_changes: false,
            more_to_send: false,
            alone: HashSet::new(),
        }
    }

    /// Keeps the copy of Confluence fresh too, on a thread of its own.
    pub fn with_confluence(mut self, session: &Session) -> Syncer {
        self.wiki = Some((session.wiki_path(), session.db_key.clone()));
        self
    }

    /// Does whatever is due.
    pub(crate) fn round(&mut self) -> Result<(), SyncError> {
        self.saw_changes = false;
        let result = self.do_round();
        self.agents.rest_after(&result);
        // Otherwise edits would never go again when Jira can't give the changes.
        if !self.saw_changes {
            self.sending = Duration::ZERO;
        }
        result.and(self.tell_notices())
    }

    /// Sends the event for the new notices. While history that can give more of them is on its way,
    /// it waits, so what happened while Jirst was closed is one event.
    fn tell_notices(&mut self) -> Result<(), SyncError> {
        let is_known = |id: &String| self.announced.as_ref().is_some_and(|it| it.contains(id));
        let is_first = self.announced.is_none();
        if !is_first && self.store.untold_notices()?.iter().all(is_known) {
            return Ok(());
        }
        let is_coming = self.history_due() == Some(Duration::ZERO)
            && self.histories.can_come(&self.store.notices_waiting()?);
        let since = *self.notices_wait.get_or_insert_with(Instant::now);
        if is_coming && since.elapsed() < NOTICES_WAIT {
            return Ok(());
        }
        self.notices_wait = None;
        self.store.drop_old_notices(Utc::now())?;
        let all = self.store.untold_notices()?;
        let known = self.announced.take().unwrap_or_default();
        let new: Vec<String> = all
            .iter()
            .filter(|it| !known.contains(*it))
            .cloned()
            .collect();
        self.announced = Some(all.into_iter().collect());
        if !new.is_empty() {
            self.send(SyncEvent::Notices { new, is_first });
        }
        Ok(())
    }

    fn do_round(&mut self) -> Result<(), SyncError> {
        // First, because it doesn't need Jira.
        self.prepare_search()?;
        self.boards.start_round();
        self.dashboards.start_round();
        self.send_some_edits(Utc::now())?;
        let unfinished = or_stop(self.go_through_unfinished())?;
        if self.store.setting(FIRST_COPY_DONE)?.is_none() {
            self.first_copy(Utc::now)?;
            self.ids_due = Instant::now() + IDS_EVERY;
            self.references_due = Instant::now() + REFERENCES_EVERY;
        }
        self.visit_board()?;
        self.visit_dashboard()?;
        // A part that keeps failing must not keep the others from running.
        let mut failed = or_stop(self.fetch_changes(Utc::now()))?;
        if !matches!(failed, Some(SyncError::Api(ApiError::Offline))) {
            // Not worth a message: work items are here, and it tries again.
            or_stop(self.look_for_agents())?;
            or_stop(self.name_agents(Utc::now()))?;
            self.fetch_transitions()?;
            self.fetch_history()?;
            self.fetch_forms(Utc::now())?;
        }
        // A refresh that is still going on comes first.
        // A new work type or status, for example. Not again and again for something that Jira
        // leaves out of its lists.
        let recent = |at: Instant| at.elapsed() < RETRY_PART;
        let incomplete = self.lists_incomplete && !self.lists_asked.is_some_and(recent);
        if (self.references_due <= Instant::now() || incomplete) && self.lists_left.is_empty() {
            self.references_due = Instant::now() + RETRY_PART;
            match or_stop(self.refresh_site_lists())? {
                None => {
                    self.references_due = Instant::now() + REFERENCES_EVERY;
                    self.lists_left = self.space_lists()?;
                }
                error => failed = failed.or(error),
            }
        }
        if self.ids_due <= Instant::now() {
            self.ids_due = Instant::now() + RETRY_PART;
            match or_stop(self.compare_ids())? {
                None => self.ids_due = Instant::now() + IDS_EVERY,
                error => failed = failed.or(error),
            }
        }
        // Last, because Jira is most likely to ask us to slow down here.
        let offline = matches!(failed, Some(SyncError::Api(ApiError::Offline)));
        if !offline && !self.lists_left.is_empty() {
            failed = failed.or(or_stop(self.fetch_some_lists())?);
        }
        if !offline {
            self.fetch_some_boards()?;
            self.fetch_some_features(Utc::now())?;
        }
        if self.week_start_due <= Instant::now() {
            self.week_start_due = Instant::now() + RETRY_PART;
            // Not worth a message: without it, Jira answers the few queries that need it.
            if or_stop(self.find_week_start(Utc::now()))?.is_none()
                && self.store.week_start()?.is_some()
            {
                self.week_start_due = Instant::now() + WEEK_START_EVERY;
            }
        }
        if !offline && (self.homes_due <= Instant::now() || self.has_new_homes()) {
            self.homes_due = Instant::now() + RETRY_PART;
            // Not worth a message: the ids stay, and only their names are missing.
            or_stop(self.fetch_homes(Utc::now()))?;
        }
        if self.jql_words_due <= Instant::now() {
            self.jql_words_due = Instant::now() + RETRY_PART;
            // Not worth a message either: the old ones stay.
            or_stop(self.fetch_jql_words(Utc::now()))?;
        }
        if std::mem::take(&mut self.boards.last) {
            self.visit_board()?;
        }
        if std::mem::take(&mut self.dashboards.last) {
            self.visit_dashboard()?;
        }
        failed.or(unfinished).map_or(Ok(()), Err)
    }

    /// Has search and the page For you find what an older Jirst stored. In parts, so others can write in between.
    fn prepare_search(&mut self) -> Result<(), SyncError> {
        if self.search_ready {
            return Ok(());
        }
        // It looks for comments that mention this person.
        self.remember_me(&self.account.clone())?;
        let ids = self.store.without_words()?;
        if !ids.is_empty() {
            self.send(SyncEvent::PreparingSearch);
            for part in ids.chunks(PAGE as usize) {
                self.check_stop()?;
                self.store.add_words(part)?;
            }
            self.send(SyncEvent::SearchReady);
        }
        self.search_ready = true;
        Ok(())
    }

    /// The round after the time that Jira asked us to wait.
    #[cfg(test)]
    pub(crate) fn next_round(&mut self) -> Result<(), SyncError> {
        self.client.forget_wait();
        self.round()
    }

    /// For between two requests of something that takes long.
    pub(crate) fn do_what_someone_waits_for(&mut self) -> Result<(), SyncError> {
        self.keep_learned()?;
        self.send_some_edits(Utc::now())?;
        self.visit_board()?;
        self.visit_dashboard()
    }

    /// What the screen asks for between two rounds. A card that just got another status needs
    /// other transitions too.
    pub(crate) fn between_rounds(&mut self) -> Result<(), SyncError> {
        let result = self.do_between_rounds();
        self.agents.rest_after(&result);
        result
    }

    fn do_between_rounds(&mut self) -> Result<(), SyncError> {
        self.keep_learned()?;
        self.send_some_edits(Utc::now())?;
        // Its version can be on all work items now.
        self.go_through_unfinished()?;
        self.fetch_transitions()?;
        if self.sessions_due() == Some(Duration::ZERO) {
            self.fetch_sessions()?;
        }
        self.fetch_history()?;
        self.tell_notices()
    }

    /// Sends the edits that can go now, for as long as a round may take for that.
    pub fn send_edits(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        self.sending = Duration::ZERO;
        self.send_some_edits(now)
    }

    /// The same, but stops when it's time for the changes from Jira.
    fn send_some_edits(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        self.new_edit.store(false, Ordering::Relaxed);
        if !self.edits_released {
            self.store.release_edits()?;
            self.remember_me(&self.account.clone())?;
            self.edits_released = true;
        }
        self.send_all(now)
    }

    /// Edits show who made them.
    fn remember_me(&mut self, me: &Account) -> Result<(), SyncError> {
        for (setting, value) in [(MY_ID, &me.account_id), (MY_NAME, &me.display_name)] {
            if self.store.setting(setting)?.as_ref() != Some(value) {
                self.store.set_setting(setting, value)?;
            }
        }
        Ok(())
    }

    /// Fetches all lists: those of the site and those of its spaces.
    pub fn refresh_references(&mut self) -> Result<(), SyncError> {
        self.refresh_site_lists()?;
        self.refresh_space_lists()
    }

    /// Fetches spaces, boards, filters, statuses, fields, work types, priorities and kinds of
    /// links.
    fn refresh_site_lists(&mut self) -> Result<(), SyncError> {
        self.lists_asked = Some(Instant::now());
        let mut fetched = Vec::new();
        for kind in RefKind::OF_SITE {
            fetched.push((kind, self.site_list(kind)?));
        }
        self.check_stop()?;
        // Without it, Jira's own default counts.
        let configuration = match self.client.get("/rest/api/3/configuration", &[]) {
            Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. })) => {
                return Err(error.into());
            }
            answer => answer.ok(),
        };
        // Without it, Jira says itself that a file is too large.
        let limit = match self.client.get("/rest/api/3/attachment/meta", &[]) {
            Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. })) => {
                return Err(error.into());
            }
            answer => answer.ok().and_then(|it| it["uploadLimit"].as_u64()),
        };
        // Any refusal means that this person can't use it, or that the site doesn't have it.
        let has_pages = match self.client.get(SPACES_OF_PAGES, &[("limit", "1")]) {
            Ok(_) => Some(true),
            Err(error @ ApiError::SlowDown { .. }) => return Err(error.into()),
            Err(
                ApiError::SignIn
                | ApiError::NotFound
                | ApiError::NotAllowed
                | ApiError::Refused { .. },
            ) => Some(false),
            Err(_) => None,
        };
        // An empty list can also mean that the token stopped working.
        self.check_sign_in()?;
        if let Some(has_pages) = has_pages {
            self.remember(CONFLUENCE, &has_pages.to_string())?;
        }
        if let Some(limit) = limit {
            self.remember(UPLOAD_LIMIT, &limit.to_string())?;
        }
        if let Some(time) = configuration.as_ref().and_then(WorkTime::of) {
            let time = serde_json::to_string(&time).map_err(|_| StoreError::Damaged)?;
            self.remember(WORK_TIME, &time)?;
        }
        for (setting, name) in [
            (TRACKS_TIME, "timeTrackingEnabled"),
            (VOTES, "votingEnabled"),
            (WATCHES, "watchingEnabled"),
        ] {
            let on = configuration.as_ref().and_then(|it| it[name].as_bool());
            if let Some(on) = on {
                self.remember(setting, &on.to_string())?;
            }
        }
        self.lists_incomplete = false;
        self.agents.refused = false;
        for (kind, list) in fetched {
            if !self.store_site_list(kind, list)? {
                // Someone changed one of them here in the meantime, so this list is old.
                let list = self.site_list(kind)?;
                self.check_sign_in()?;
                self.lists_incomplete |= !self.store_site_list(kind, list)?;
            }
        }
        self.send(SyncEvent::ReferencesChanged);
        Ok(())
    }

    fn site_list(&self, kind: RefKind) -> Result<(Seen, Vec<Reference>), SyncError> {
        self.check_stop()?;
        let seen = self.client.seen(&[kind]);
        match self.client.references(kind) {
            Ok(all) => Ok((seen, all)),
            // Without a licence for software spaces there are no boards, and a site can turn links
            // off.
            Err(ApiError::NotAllowed | ApiError::NotFound)
                if matches!(kind, RefKind::Board | RefKind::LinkType) =>
            {
                Ok((seen, Vec::new()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Tells whether it did. A list from before a change that was made here isn't stored.
    fn store_site_list(
        &mut self,
        kind: RefKind,
        (seen, all): (Seen, Vec<Reference>),
    ) -> Result<bool, SyncError> {
        let store = || self.store.replace_references(kind, &all);
        let stored = self.client.unless_changed(&seen, store).transpose()?;
        if kind == RefKind::Dashboard && stored.is_some() {
            self.send(SyncEvent::DashboardChanged { id: None });
        }
        Ok(stored.is_some())
    }

    /// Fetches versions, components and sprints. Jira doesn't mark work items as changed when
    /// a version is released or a sprint starts.
    pub fn refresh_space_lists(&mut self) -> Result<(), SyncError> {
        self.lists_left = self.space_lists()?;
        while !self.lists_left.is_empty() {
            self.fetch_some_lists()?;
        }
        Ok(())
    }

    /// Every open sprint by its id, and the versions and components by the id of their space.
    fn space_lists(&self) -> Result<Vec<(RefKind, String)>, SyncError> {
        let mut lists = Vec::new();
        // Closed ones hardly ever change, and a site can have thousands.
        for sprint in self.store.references(RefKind::Sprint)? {
            if sprint.json["state"] != "closed" {
                lists.push((RefKind::Sprint, sprint.id));
            }
        }
        let spaces = match chosen_spaces(&self.store)? {
            Some(ids) => ids,
            None => {
                let spaces = self.store.references(RefKind::Space)?;
                spaces.into_iter().map(|space| space.id).collect()
            }
        };
        for space in spaces {
            lists.push((RefKind::Version, space.clone()));
            lists.push((RefKind::Component, space));
        }
        Ok(lists)
    }

    /// Fetches and stores the next lists that are left. When one fails, the ones before it are
    /// stored, and it waits for the next refresh so it can't hold up the rest.
    fn fetch_some_lists(&mut self) -> Result<(), SyncError> {
        let mut fetched = Vec::new();
        let mut failed = None;
        let mut done = 0;
        for (kind, id) in self.lists_left.iter().take(LISTS_PER_ROUND) {
            self.check_stop()?;
            let someone_waits = self.boards.someone_waits()
                || self.dashboards.someone_waits()
                || self.new_edit.load(Ordering::Relaxed);
            if done > 0 && someone_waits {
                break;
            }
            let seen = self.client.seen(&[*kind]);
            let answer = match kind {
                RefKind::Version => self.client.versions(id),
                RefKind::Component => self.client.components(id),
                _ => self.client.sprint(id).map(|sprint| vec![sprint]),
            };
            done += 1;
            match answer {
                Ok(all) => fetched.push((*kind, id.clone(), seen, all)),
                // Gone or hidden. What we know about it stays.
                Err(ApiError::NotAllowed | ApiError::NotFound) => {}
                // No more requests now, so this part starts again later.
                Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. })) => {
                    return Err(error.into());
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        // A dead token also gives "not found".
        self.check_sign_in()?;
        let (mut changed, mut again) = (false, Vec::new());
        for (kind, id, seen, all) in fetched {
            let store = || match kind {
                RefKind::Sprint => self.store.save_references(&all),
                _ => self.store.replace_in_space(kind, &id, &all),
            };
            match self.client.unless_changed(&seen, store) {
                Some(stored) => changed |= stored?,
                // Someone changed one of them here in the meantime, so this list is old.
                None => again.push((kind, id)),
            }
        }
        self.lists_left.drain(..done);
        self.lists_left.extend(again);
        if changed {
            self.send(SyncEvent::ReferencesChanged);
        }
        failed.map_or(Ok(()), |error| Err(error.into()))
    }

    /// Puts the versions and components of these spaces before the other lists that are left.
    pub(crate) fn fetch_lists_first(&mut self, spaces: &[String]) {
        let mut lists = Vec::new();
        for space in spaces {
            lists.push((RefKind::Version, space.clone()));
            lists.push((RefKind::Component, space.clone()));
        }
        let left = std::mem::take(&mut self.lists_left);
        // The ones that wait already stay in front, or the last spaces would never come.
        let (waiting, others): (Vec<_>, _) = left.into_iter().partition(|it| lists.contains(it));
        lists.retain(|list| !waiting.contains(list));
        self.lists_left = [waiting, lists, others].concat();
    }

    /// Finds out on which day a week starts. Jira doesn't tell, so this asks about one work item
    /// whether it was created after the start of this week, shifted by some days.
    pub fn find_week_start(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let Some(zone) = self.store.time_zone()? else {
            return Ok(());
        };
        // Not close to midnight, because the clock may have changed since.
        let created = self.store.newest_created(|time| {
            let hour = time.with_timezone(&zone).hour();
            (2..22).contains(&hour)
        })?;
        let Some((id, created)) = created else {
            return Ok(());
        };
        let today = now.with_timezone(&zone).date_naive();
        let created = created.with_timezone(&zone).date_naive();
        // Query n finds it when the week started n days ago or earlier.
        let start = |ago: u64| today - Days::new(ago);
        let query = |ago| {
            let days = (created - start(ago)).num_days();
            format!("created >= startOfWeek(\"{days}d\")")
        };
        let queries: Vec<String> = (0..=7).map(query).collect();
        let answers = self.client.matches(&[id], &queries)?;
        let found = answers.iter().take_while(|ids| ids.contains(&id)).count() as u64;
        // None or all of them: the work item is gone, or our clock is wrong.
        if (1..=7).contains(&found) {
            self.remember(WEEK_START, &start(found - 1).weekday().to_string())?;
        }
        Ok(())
    }

    /// Fetches the fields and functions of JQL, unless they came in less than a day ago.
    pub fn fetch_jql_words(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let recent = |at| (at..at + JQL_WORDS_EVERY).contains(&now);
        if self.time(JQL_WORDS_AT)?.is_some_and(recent) {
            return Ok(());
        }
        let words = self.client.jql_words()?;
        // Someone without an account gets some too.
        self.check_sign_in()?;
        let words = serde_json::to_string(&words).map_err(|_| StoreError::Damaged)?;
        self.remember(JQL_WORDS, &words)?;
        self.store.set_setting(JQL_WORDS_AT, &now.to_rfc3339())?;
        Ok(())
    }

    /// Copies all work items, last changed first. Continues where an earlier try stopped.
    pub fn first_copy(&mut self, now: impl Fn() -> DateTime<Utc>) -> Result<(), SyncError> {
        self.refresh_site_lists()?;
        if self.time(CHANGES_SINCE)?.is_none() {
            if chosen_spaces(&self.store)?.is_none() && self.client.count(EVERYTHING)? > LARGE_SITE
            {
                return Err(SyncError::TooLarge);
            }
            self.store.set_setting(CHANGES_SINCE, &now().to_rfc3339())?;
        }
        let scope = self.scope()?;
        let total = self.client.count(&scope)?;
        let mut jql = scope.clone();
        if let Some(oldest) = self.time(FIRST_COPY_OLDEST)? {
            // Relative, because Jira reads a date in the time zone of the user.
            let minutes = ((now() - oldest).num_minutes() - 1).max(0);
            jql += &format!(" AND updated <= \"-{minutes}m\"");
        }
        jql += " ORDER BY updated DESC";

        self.send_progress(total)?;
        let mut next = None;
        loop {
            self.check_stop()?;
            self.do_what_someone_waits_for()?;
            let page = self.client.search(&jql, "*all", PAGE, next.as_deref())?;
            let items = self.complete(page.items)?;
            if let Some(oldest) = items.iter().map(|item| item.updated).min() {
                let items = self.meet_new(items)?;
                self.check_lists(&items)?;
                let oldest = oldest.to_rfc3339();
                let page = self
                    .store
                    .save_page(&items, &[(FIRST_COPY_OLDEST, &oldest)]);
                if page? {
                    self.send(SyncEvent::ReferencesChanged);
                }
                let keys = items.into_iter().map(|item| item.key).collect();
                self.send(SyncEvent::WorkItemsChanged { keys });
                self.send_progress(total)?;
                (self.sending, self.saw_changes) = (Duration::ZERO, true);
            }
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        // Without this, a token that stopped working halfway looks like a small site.
        self.check_sign_in()?;
        self.store.set_setting(FIRST_COPY_DONE, "yes")?;
        self.has_all_sessions()?;
        start_notices(&self.store.db, now())?;
        self.lists_left = self.space_lists()?;
        self.send(SyncEvent::Synced { at: now() });
        Ok(())
    }

    /// Fetches what changed since the last time this worked.
    pub fn fetch_changes(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let scope = self.scope()?;
        let since = self.time(CHANGES_SINCE)?.unwrap_or(now);
        let minutes = minutes_to_ask(since, now);
        let updated = format!("updated >= \"-{minutes}m\"");
        // What an agent does isn't a change of the work item for Jira.
        let mut changed = match self.sessions_field()? {
            Some((_, name)) => format!("({updated} OR {name}[lastStateChangeAt] >= -{minutes}m)"),
            None => updated.clone(),
        };
        let mut next = None;
        loop {
            self.check_stop()?;
            let jql = format!("{scope} AND {changed} ORDER BY updated DESC");
            let page = match self.client.search(&jql, "*all", PAGE, next.as_deref()) {
                Err(ApiError::Refused { status: 400, .. }) if changed != updated => {
                    self.refuse_sessions()?;
                    (changed, next) = (updated.clone(), None);
                    continue;
                }
                page => page?,
            };
            let items = self.complete(page.items)?;
            // The screen reads everything about these again.
            self.keep_learned()?;
            self.save(items)?;
            (self.sending, self.saw_changes) = (Duration::ZERO, true);
            // After weeks offline this can take a while.
            self.do_what_someone_waits_for()?;
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        // An empty answer looks the same with a token that stopped working.
        self.check_sign_in()?;
        self.store.set_setting(CHANGES_SINCE, &now.to_rfc3339())?;
        self.agents.just_asked();
        self.send(SyncEvent::Synced { at: now });
        Ok(())
    }

    /// Removes what is gone or hidden, and fetches what became visible.
    pub fn compare_ids(&mut self) -> Result<(), SyncError> {
        let scope = self.scope()?;
        let here = self.store.work_item_ids()?;
        let mut there = self.all_ids(&scope)?;
        if there.is_empty() && !here.is_empty() {
            // Rare enough to ask twice before removing everything.
            there = self.all_ids(&scope)?;
        }
        // After reading, so a token that stopped working halfway is noticed too.
        self.check_sign_in()?;

        let mut gone: Vec<u64> = here.difference(&there).copied().collect();
        let just_made = self.store.just_made(Utc::now())?;
        gone.retain(|id| !just_made.contains(id));
        // Jira doesn't mark these as changed when their parent goes away. They go before anything
        // is removed, so it happens again when this stops halfway.
        let relatives = self.store.relatives(&gone)?;
        let relatives = self.client.work_items(&relatives)?;
        self.save(relatives)?;
        let keys = self.store.remove_work_items(&gone)?;
        if !keys.is_empty() {
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        // In parts, so what came in before an interruption stays.
        let mut new: Vec<u64> = there.difference(&here).copied().collect();
        let incomplete = self.store.setting(INCOMPLETE)?;
        let incomplete = incomplete.and_then(|ids| serde_json::from_str(&ids).ok());
        let incomplete: Vec<u64> = incomplete.unwrap_or_default();
        new.extend(
            incomplete
                .iter()
                .filter(|id| here.contains(id) && there.contains(id)),
        );
        for ids in new.chunks(PAGE as usize) {
            self.check_stop()?;
            self.do_what_someone_waits_for()?;
            let items = self.client.work_items(ids)?;
            self.save(items)?;
        }
        if !incomplete.is_empty() {
            self.store.set_setting(INCOMPLETE, "[]")?;
        }
        start_notices(&self.store.db, Utc::now())?;
        Ok(())
    }

    /// The ids of all work items in Jira.
    fn all_ids(&self, scope: &str) -> Result<HashSet<u64>, SyncError> {
        let mut ids = HashSet::new();
        // An order that doesn't shift when something changes while we read.
        let jql = format!("{scope} ORDER BY created ASC");
        let mut next = None;
        loop {
            self.check_stop()?;
            let page = self.client.search(&jql, "id", IDS_PAGE, next.as_deref())?;
            for item in page.items {
                let id = item["id"].as_str().and_then(|id| id.parse().ok());
                ids.insert(id.ok_or(ApiError::Unexpected("a work item without id".into()))?);
            }
            next = page.next;
            if next.is_none() {
                return Ok(ids);
            }
        }
    }

    fn complete(&self, raw: Vec<serde_json::Value>) -> Result<Vec<WorkItem>, SyncError> {
        raw.into_iter()
            .map(|raw| {
                self.check_stop()?;
                Ok(self.client.complete(raw)?)
            })
            .collect()
    }

    /// Saves work items and names only the ones that really changed.
    pub(crate) fn save(&mut self, items: Vec<WorkItem>) -> Result<(), SyncError> {
        self.agents.note(&items);
        let mut changed = Vec::new();
        for item in self.meet_new(items)? {
            let stored = match self.store.work_item_in_jira(item.id) {
                // This version takes the place of one that can't be read.
                Err(StoreError::Damaged) => None,
                stored => stored?,
            };
            let same = stored.as_ref();
            let same = same.is_some_and(|old| *old == item || old.updated > item.updated);
            if !same {
                changed.push(item);
            }
        }
        let subtasks = self.moved_along(&changed)?;
        changed.retain(|item| subtasks.iter().all(|it| it.id != item.id));
        changed.extend(subtasks);
        if !changed.is_empty() {
            self.check_lists(&changed)?;
            if self.store.save_work_items(&changed)? {
                self.send(SyncEvent::ReferencesChanged);
            }
            let keys = changed.into_iter().map(|item| item.key).collect();
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        Ok(())
    }

    /// The sub-tasks of those of these work items that are in another sprint than in the local copy.
    /// Jira moves them along without marking them as changed. Ask before anything is saved, so it
    /// happens again when the connection drops here.
    pub(crate) fn moved_along(&mut self, items: &[WorkItem]) -> Result<Vec<WorkItem>, SyncError> {
        let mut ids = HashSet::new();
        for item in items {
            let old = match self.store.work_item_in_jira(item.id) {
                Err(StoreError::Damaged) => None,
                old => old?,
            };
            if old.is_some_and(|old| old.updated <= item.updated && moved_sprint(&old, item)) {
                ids.extend(crate::edits::subtasks(item));
                ids.extend(self.store.subtasks_in_jira(item.id)?);
            }
        }
        let ids: Vec<u64> = ids.into_iter().collect();
        let subtasks = self.client.work_items(&ids)?;
        self.meet_new(subtasks)
    }

    /// Remembers whether the lists of the site miss something that these work items have.
    pub(crate) fn check_lists(&mut self, items: &[WorkItem]) -> Result<(), SyncError> {
        for item in items {
            self.note_homes(&item.fields)?;
        }
        for item in items {
            if self.lists_incomplete {
                break;
            }
            self.lists_incomplete = !self.store.knows_lists_of(item)?;
        }
        Ok(())
    }

    /// Searches answer a dead token with an empty list, so this asks who we are.
    pub(crate) fn check_sign_in(&mut self) -> Result<(), SyncError> {
        let (account, time_zone) = self.client.myself_and_time_zone()?;
        if account.account_id != self.account.account_id {
            return Err(ApiError::SignIn.into());
        }
        self.remember_me(&account)?;
        match time_zone {
            Some(zone) => self.remember(TIME_ZONE, &zone),
            None => Ok(()),
        }
    }

    /// Stores something that changes what queries mean.
    fn remember(&mut self, setting: &str, value: &str) -> Result<(), SyncError> {
        if self.store.setting(setting)?.as_deref() != Some(value) {
            self.store.set_setting(setting, value)?;
            self.send(SyncEvent::ReferencesChanged);
        }
        Ok(())
    }

    /// The query for everything we copy.
    pub(crate) fn scope(&self) -> Result<String, SyncError> {
        // Ids, because Jira finds nothing for the old key of a space, without an error.
        Ok(match chosen_spaces(&self.store)? {
            Some(ids) => format!("project in ({})", ids.join(", ")),
            None => EVERYTHING.into(),
        })
    }

    pub(crate) fn time(&self, setting: &str) -> Result<Option<DateTime<Utc>>, SyncError> {
        let time = self.store.setting(setting)?.map(|time| time.parse());
        Ok(time.transpose().map_err(|_| StoreError::Damaged)?)
    }

    pub(crate) fn check_stop(&self) -> Result<(), SyncError> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(SyncError::Stopped),
            false => Ok(()),
        }
    }

    fn send_progress(&mut self, total: u64) -> Result<(), SyncError> {
        let done = self.store.work_item_count()?;
        // Jira's count is an estimate.
        self.send(SyncEvent::Progress {
            done,
            total: total.max(done),
        });
        Ok(())
    }

    pub(crate) fn send(&mut self, event: SyncEvent) {
        if matches!(
            event,
            SyncEvent::WorkItemsChanged { .. } | SyncEvent::ReferencesChanged
        ) {
            self.boards.changed = true;
            self.histories.look = true;
        }
        // It can count its estimates in another field now.
        self.histories.look |= matches!(event, SyncEvent::BoardChanged { .. });
        // Nobody listening is fine: the store is what counts.
        let _ = self.events.try_send(event);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The window got or lost focus.
    Focused(bool),
    /// Check for changes right now.
    Now,
    /// There is a new edit, or one that has to go again.
    Send,
    /// The screen shows other cards.
    Cards,
    Stop,
}

/// Sync running on its own thread.
pub struct SyncHandle {
    /// The only strong one, because sync stops when it's gone.
    commands: Arc<mpsc::Sender<Command>>,
    stop: Arc<AtomicBool>,
    new_edit: Arc<AtomicBool>,
    open: OpenSlot,
    dashboard: DashboardSlot,
    space: SpaceSlot,
    cards: CardsSlot,
    histories: HistorySlot,
    ask: Ask,
    wiki: Option<WikiSync>,
    thread: JoinHandle<()>,
}

impl SyncHandle {
    pub fn start(mut syncer: Syncer) -> SyncHandle {
        let (commands, receiver) = mpsc::channel();
        let commands = Arc::new(commands);
        syncer.wake = Arc::downgrade(&commands);
        let (stop, new_edit) = (syncer.stop.clone(), syncer.new_edit.clone());
        let (open, cards) = (syncer.boards.slot.clone(), syncer.cards.slot.clone());
        let dashboard = syncer.dashboards.slot.clone();
        let space = syncer.boards.space.clone();
        let histories = syncer.histories.slot.clone();
        let mut ask = Ask::new(syncer.client.clone(), &syncer.account).leaving(
            syncer.forms.learned.clone(),
            syncer.store.levels().ok().flatten(),
        );
        ask = ask.knowing(syncer.agents.people.clone());
        // Without it nothing but work items can be changed, and everything else works.
        if let Ok(store) = syncer.store.again() {
            ask.changing.home = Some(Home::new(store, &syncer.events, &commands, &new_edit));
        }
        syncer.changes = Some(ask.for_sync(&stop));
        let wiki = syncer.wiki.take().map(|(path, key)| {
            // The same client, so when Atlassian asks one to wait, both do.
            let (client, events) = (syncer.client.clone(), syncer.events.clone());
            WikiSync::start(client, &syncer.account, path, key, events)
        });
        let thread = std::thread::spawn(move || run(syncer, receiver));
        SyncHandle {
            commands,
            stop,
            new_edit,
            open,
            dashboard,
            space,
            cards,
            histories,
            ask,
            wiki,
            thread,
        }
    }

    /// A thread that only gets the commands, for tests of the app. Its questions can't reach
    /// anything.
    #[doc(hidden)]
    pub fn stand_in(run: impl FnOnce(mpsc::Receiver<Command>) + Send + 'static) -> SyncHandle {
        let (commands, receiver) = mpsc::channel();
        SyncHandle {
            commands: Arc::new(commands),
            stop: Arc::default(),
            new_edit: Arc::default(),
            open: OpenSlot::default(),
            dashboard: DashboardSlot::default(),
            space: SpaceSlot::default(),
            cards: CardsSlot::default(),
            histories: HistorySlot::default(),
            ask: Ask::nobody(),
            wiki: None,
            thread: std::thread::spawn(move || run(receiver)),
        }
    }

    /// With this for Confluence, for tests of the app.
    #[doc(hidden)]
    pub fn and_wiki(mut self, wiki: WikiSync) -> SyncHandle {
        self.wiki = Some(wiki);
        self
    }

    /// `None` when nobody asked for a copy of Confluence.
    pub fn wiki(&self) -> Option<&WikiSync> {
        self.wiki.as_ref()
    }

    pub fn send(&self, command: Command) {
        match (command, &self.wiki) {
            (Command::Stop, Some(wiki)) => wiki.end(),
            (Command::Focused(focused), Some(wiki)) => wiki.look(WikiCommand::Focus(focused)),
            _ => {}
        }
        match command {
            Command::Stop => self.stop.store(true, Ordering::Relaxed),
            Command::Send => self.new_edit.store(true, Ordering::Relaxed),
            Command::Focused(_) | Command::Now | Command::Cards => {}
        }
        // Sync may have stopped by itself after a sign-in error.
        let _ = self.commands.send(command);
    }

    /// Keeps this board fresh from now on, and no other. The same board with other queries or
    /// spaces tells what changed about it, and exactly the same one is a new try.
    pub fn open_board(&self, board: Option<OpenBoard>) {
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = Some(board);
        self.send(Command::Now);
    }

    /// Keeps the gadgets of this dashboard fresh from now on, and those of no other. The same one
    /// again is a new try.
    pub fn open_dashboard(&self, id: Option<String>) {
        let slot = self.dashboard.lock();
        *slot.unwrap_or_else(PoisonError::into_inner) = Some(id);
        self.send(Command::Now);
    }

    /// Fetches what someone can create and do in these spaces, as for those of the open board.
    pub fn open_spaces(&self, spaces: Vec<String>) {
        let mut open = self.space.lock().unwrap_or_else(PoisonError::into_inner);
        let is_new = spaces.iter().any(|it| !open.contains(it));
        *open = spaces;
        drop(open);
        if is_new {
            self.send(Command::Now);
        }
    }

    /// Questions to the same site, with the same waiting when Jira asks for that.
    pub fn ask(&self) -> Ask {
        self.ask.clone()
    }

    /// Fetches the history of these work items before that of others from now on, and keeps the
    /// transitions of the first 1,000 fresh. Give them in the order of the board. None of them
    /// stops it.
    pub fn open_cards(&self, cards: Vec<u64>) {
        *self.cards.lock().unwrap_or_else(PoisonError::into_inner) = Some(cards);
        self.send(Command::Cards);
    }

    /// Fetches everything that Jirst keeps of the history of these work items, before that of
    /// others.
    pub fn want_history(&self, items: Vec<u64>) {
        let slot = self.histories.lock();
        *slot.unwrap_or_else(PoisonError::into_inner) = items;
        self.send(Command::Cards);
    }

    /// Stops and waits until the store is closed. Can take as long as one request.
    pub fn stop(self) {
        self.send(Command::Stop);
        let _ = self.thread.join();
        if let Some(wiki) = self.wiki {
            wiki.stop();
        }
        if let Some(home) = &self.ask.changing.home {
            home.close();
        }
    }
}

fn run(mut syncer: Syncer, commands: mpsc::Receiver<Command>) {
    let mut failures = 0;
    // Only what the screen asked for, because it's not yet time for the rest.
    let mut only_asked = false;
    let mut started = Instant::now();
    let mut wait = None;
    loop {
        let result = match only_asked {
            true => syncer.between_rounds(),
            false => syncer.round(),
        };
        let retry = Duration::from_secs(RETRY_AFTER[failures.min(RETRY_AFTER.len() - 1)]);
        let had_failed = failures > 0;
        failures = if result.is_ok() { 0 } else { failures + 1 };
        // Whether focus, "Sync now" or a new edit may cut the wait short.
        let mut patient = false;
        // After an error, the edits go with the next round.
        let edits_wait = result.is_ok();
        if !only_asked || result.is_err() {
            started = Instant::now();
        }
        match result {
            // The rest goes on as planned, or at once when Jira is back.
            // Changes from Jira come first, and then the rest of the edits.
            Ok(()) if syncer.more_to_send => wait = Some(Duration::ZERO),
            Ok(()) if only_asked => {
                if had_failed {
                    wait = Some(Duration::ZERO);
                }
            }
            Ok(()) => {
                wait = Some(match syncer.focused {
                    true => CHANGES_FOCUSED,
                    false => CHANGES_IN_BACKGROUND,
                });
            }
            Err(SyncError::Stopped) => return,
            Err(SyncError::Api(ApiError::SlowDown { wait: asked })) => {
                let until = Utc::now() + asked;
                syncer.send(SyncEvent::Waiting { until });
                (wait, patient) = (Some(asked), true);
            }
            Err(SyncError::Api(ApiError::SignIn)) => {
                syncer.send(SyncEvent::SignInNeeded);
                // A new token comes with a new syncer.
                (wait, patient) = (None, true);
            }
            Err(SyncError::TooLarge) => {
                syncer.send(SyncEvent::ChooseSpaces);
                (wait, patient) = (None, true);
            }
            Err(SyncError::Api(ApiError::Offline)) => {
                syncer.send(SyncEvent::Offline);
                wait = Some(retry);
            }
            Err(error) => {
                let reason = error.to_string();
                syncer.send(SyncEvent::Failed { reason });
                wait = Some(retry);
            }
        }

        only_asked = false;
        loop {
            let mut left = wait.map(|wait| wait.saturating_sub(started.elapsed()));
            // History goes on in between, one request at a time.
            let edits_due = match edits_wait {
                true => [
                    syncer.edits_due(Utc::now()),
                    syncer.history_due(),
                    syncer.sessions_due(),
                ],
                false => [None; 3],
            };
            let edits_due = edits_due.into_iter().flatten().min();
            let edits_first = edits_due.is_some_and(|due| left.is_none_or(|left| due < left));
            if edits_first {
                left = edits_due;
            }
            let command = match left {
                Some(left) => commands.recv_timeout(left),
                None => commands
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    only_asked = edits_first;
                    break;
                }
                Ok(Command::Focused(now)) => syncer.focused = now,
                Ok(Command::Now) if !patient => break,
                // After an error, the cards go with the next round too.
                Ok(Command::Cards) if !edits_wait => continue,
                Ok(Command::Send | Command::Cards) if !patient => {
                    only_asked = true;
                    break;
                }
                Ok(Command::Now | Command::Send | Command::Cards) => continue,
            }
            if syncer.focused && !patient {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use async_channel::Receiver;
    use chrono::Duration as Age;
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::{
        fake_jira::{ACCOUNT_ID, FakeJira, item, item_in},
        query::JqlWords,
    };

    struct Setup {
        fake: FakeJira,
        syncer: Syncer,
        events: Receiver<SyncEvent>,
        _dir: TempDir,
    }

    fn setup(items: Vec<serde_json::Value>) -> Setup {
        let fake = FakeJira::start();
        fake.set_items(items);
        let space = |id: &str, key: &str| json!({"id": id, "key": key, "name": key});
        fake.set_references(RefKind::Space, vec![space("1", "AB"), space("2", "CD")]);
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        let account = Account {
            account_id: ACCOUNT_ID.into(),
            display_name: "Sam".into(),
        };
        let (sender, events) = async_channel::unbounded();
        let syncer = Syncer::new(fake.client(), store, account, sender);
        Setup {
            fake,
            syncer,
            events,
            _dir: dir,
        }
    }

    /// Work items 1 to `count`, where 1 changed last and each next one an hour earlier.
    fn hourly(count: u64) -> Vec<serde_json::Value> {
        (1..=count)
            .map(|id| item(id, Age::hours(id as i64)))
            .collect()
    }

    fn drain(events: &Receiver<SyncEvent>) -> Vec<SyncEvent> {
        std::iter::from_fn(|| events.try_recv().ok()).collect()
    }

    fn changed_keys(events: &Receiver<SyncEvent>) -> Vec<String> {
        let changed = drain(events).into_iter().filter_map(|event| match event {
            SyncEvent::WorkItemsChanged { keys } => Some(keys),
            _ => None,
        });
        changed.flatten().collect()
    }

    fn is_sign_in(result: Result<(), SyncError>) -> bool {
        matches!(result, Err(SyncError::Api(ApiError::SignIn)))
    }

    fn is_offline(result: Result<(), SyncError>) -> bool {
        matches!(result, Err(SyncError::Api(ApiError::Offline)))
    }

    fn wait_for(events: &Receiver<SyncEvent>, wanted: impl Fn(&SyncEvent) -> bool) -> SyncEvent {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match events.try_recv() {
                Ok(event) if wanted(&event) => return event,
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("the event didn't come");
    }

    #[test]
    fn copies_every_work_item() {
        let mut s = setup(hourly(250));
        s.syncer.first_copy(Utc::now).unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 250);
        assert_eq!(s.syncer.store.references(RefKind::Space).unwrap().len(), 2);
        let events = drain(&s.events);
        assert!(events.contains(&SyncEvent::Progress {
            done: 100,
            total: 250
        }));
        assert!(matches!(events.last(), Some(SyncEvent::Synced { .. })));
    }

    #[test]
    fn prepares_search_without_a_connection() {
        let mut s = setup(vec![]);
        let words = |s: &Setup| s.syncer.store.without_words().unwrap().len();
        let here = (1..=250).map(|id| WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated: Utc::now(),
            fields: json!({"summary": "x"}),
        });
        let store = &mut s.syncer.store;
        store.save_work_items(&here.collect::<Vec<_>>()).unwrap();
        store.db.execute("DELETE FROM words", []).unwrap();
        assert_eq!(words(&s), 250);
        // One that can't be read holds up nothing else.
        let sql = "UPDATE work_item SET fields = '{' WHERE id = 7";
        s.syncer.store.db.execute(sql, []).unwrap();
        for expected in [
            &[SyncEvent::PreparingSearch, SyncEvent::SearchReady][..],
            &[],
        ] {
            s.fake.fail_next(503, &[]);
            assert!(is_offline(s.syncer.round()));
            assert_eq!(words(&s), 1);
            assert_eq!(drain(&s.events), expected);
        }
    }

    #[test]
    fn repairs_a_work_item_that_cant_be_read() {
        let mut s = setup(hourly(3));
        s.syncer.round().unwrap();
        let comment = |text: &str| crate::edits::Change::AddComment {
            body: crate::adf::from_markdown(text),
            to_customer: false,
            reply_to: None,
        };
        let store = &mut s.syncer.store;
        store.add_edit(1, comment("One"), Utc::now()).unwrap();
        store.add_edit(2, comment("Two"), Utc::now()).unwrap();
        for sql in [
            "UPDATE work_item SET fields = '{' WHERE id = 1",
            "DELETE FROM words",
        ] {
            store.db.execute(sql, []).unwrap();
        }
        assert_eq!(store.edits().unwrap().len(), 2);
        s.syncer.search_ready = false;
        s.fake.put_item(item(1, Age::zero()));
        s.syncer.round().unwrap();
        s.syncer.round().unwrap();
        let store = &s.syncer.store;
        assert_eq!(store.edits().unwrap(), []);
        assert!(store.work_item("AB-1").unwrap().is_some());
        assert_eq!(store.without_words().unwrap(), Vec::<u64>::new());
    }

    #[test]
    fn newest_first() {
        let mut s = setup(hourly(250));
        s.fake.before_page(2, |fake| fake.fail_next(503, &[]));
        assert!(is_offline(s.syncer.first_copy(Utc::now)));
        let newest: HashSet<u64> = (1..=100).collect();
        assert_eq!(s.syncer.store.work_item_ids().unwrap(), newest);
    }

    #[test]
    fn continues_after_an_interruption() {
        let mut s = setup(hourly(450));
        s.fake.before_page(3, |fake| fake.fail_next(503, &[]));
        assert!(is_offline(s.syncer.first_copy(Utc::now)));
        s.fake.forget_requests();
        s.syncer.first_copy(Utc::now).unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 450);
        let searches = s.fake.requests();
        let searches = searches
            .iter()
            .filter(|line| line.contains("search/jql"))
            .count();
        assert_eq!(searches, 3, "250 left, so three pages");
    }

    #[test]
    fn change_during_the_copy_is_not_lost() {
        let mut s = setup(hourly(250));
        s.fake.before_page(2, |fake| {
            let mut changed = item(250, Age::zero());
            changed["fields"]["summary"] = json!("Changed while copying");
            fake.put_item(changed);
        });
        s.syncer.first_copy(Utc::now).unwrap();
        s.syncer.fetch_changes(Utc::now()).unwrap();
        let item = s.syncer.store.work_item("AB-250").unwrap().unwrap();
        assert_eq!(item.fields["summary"], "Changed while copying");
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 250);
    }

    #[test]
    fn copies_only_chosen_spaces() {
        let mut s = setup(vec![item(1, Age::zero()), item_in("CD", 2, Age::zero())]);
        s.syncer.refresh_references().unwrap();
        choose_spaces(&mut s.syncer.store, &["AB".into()]).unwrap();
        s.syncer.first_copy(Utc::now).unwrap();
        assert_eq!(s.syncer.store.work_item_ids().unwrap(), HashSet::from([1]));
        let requests = s.fake.requests();
        let mut searches = requests.iter().filter(|line| line.contains("search/jql"));
        assert!(searches.all(|line| line.contains("project in (1)")));
    }

    #[test]
    fn chosen_spaces_dont_depend_on_the_list_of_spaces() {
        let mut s = setup(vec![item(1, Age::zero())]);
        s.syncer.refresh_references().unwrap();
        choose_spaces(&mut s.syncer.store, &["AB".into()]).unwrap();
        s.syncer.first_copy(Utc::now).unwrap();

        s.fake.set_references(RefKind::Space, vec![]);
        s.syncer.refresh_references().unwrap();
        s.syncer.compare_ids().unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 1);
        s.fake.put_item(item(2, Age::zero()));
        s.syncer.fetch_changes(Utc::now()).unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 2);
    }

    #[test]
    fn large_site_asks_for_spaces() {
        for (count, asks) in [(LARGE_SITE + 1, true), (LARGE_SITE, false)] {
            let mut s = setup(vec![]);
            s.fake.count_as(count);
            let result = s.syncer.first_copy(Utc::now);
            assert_eq!(matches!(result, Err(SyncError::TooLarge)), asks, "{count}");
            // The spaces to choose from are in.
            assert_eq!(s.syncer.store.references(RefKind::Space).unwrap().len(), 2);

            choose_spaces(&mut s.syncer.store, &["AB".into()]).unwrap();
            assert_eq!(
                chosen_spaces(&s.syncer.store).unwrap(),
                Some(vec!["1".into()])
            );
            s.syncer.first_copy(Utc::now).unwrap();
        }
    }

    #[test]
    fn large_site_waits_for_a_choice() {
        let s = setup(vec![]);
        s.fake.count_as(LARGE_SITE + 1);
        let sync = SyncHandle::start(s.syncer);
        wait_for(&s.events, |event| *event == SyncEvent::ChooseSpaces);
        let requests = s.fake.requests().len();
        sync.send(Command::Now);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.fake.requests().len(), requests);
        sync.stop();
    }

    #[test]
    fn empty_site_finishes() {
        let mut s = setup(vec![]);
        s.syncer.first_copy(Utc::now).unwrap();
        assert!(matches!(
            drain(&s.events).last(),
            Some(SyncEvent::Synced { .. })
        ));
    }

    #[test]
    fn first_copy_isnt_done_when_the_token_stops_working() {
        let mut s = setup(hourly(250));
        s.fake.before_page(2, |fake| fake.answer_as_anonymous(true));
        assert!(is_sign_in(s.syncer.first_copy(Utc::now)));
        s.fake.answer_as_anonymous(false);
        s.syncer.first_copy(Utc::now).unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 250);
    }

    #[test]
    fn dead_token_is_noticed_by_the_first_check_without_losing_changes() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        drain(&s.events);
        s.fake.answer_as_anonymous(true);
        s.fake.put_item(item(4, Age::minutes(30)));
        assert!(is_sign_in(
            s.syncer.fetch_changes(Utc::now() + Age::hours(1))
        ));
        assert_eq!(drain(&s.events), [], "it must not say that it is synced");
        s.fake.answer_as_anonymous(false);
        s.syncer.fetch_changes(Utc::now() + Age::hours(1)).unwrap();
        assert!(s.syncer.store.work_item("AB-4").unwrap().is_some());
    }

    #[test]
    fn missing_list_of_spaces_changes_nothing() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        for status in [403, 404] {
            s.fake
                .before_references(RefKind::Space, move |fake| fake.fail_next(status, &[]));
            assert!(s.syncer.refresh_references().is_err());
            assert_eq!(s.syncer.store.references(RefKind::Space).unwrap().len(), 2);
        }
    }

    #[test]
    fn last_work_items_can_disappear() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        s.fake.set_items(vec![]);
        s.syncer.compare_ids().unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 0);
    }

    #[test]
    fn one_empty_answer_deletes_nothing() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        s.fake.before_page(1, |fake| fake.set_items(vec![]));
        s.fake.before_page(2, |fake| fake.set_items(hourly(3)));
        s.syncer.compare_ids().unwrap();
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 3);
    }

    #[test]
    fn one_part_that_fails_doesnt_stop_the_others() {
        for status in [400, 403, 503] {
            // The check for changes fails.
            let mut s = setup(hourly(3));
            s.syncer.first_copy(Utc::now).unwrap();
            s.fake.remove_item(2);
            s.fake
                .before_page(1, move |fake| fake.fail_next(status, &[]));
            assert!(s.syncer.round().is_err());
            assert_eq!(s.syncer.store.work_item_count().unwrap(), 2, "{status}");
            s.syncer.round().unwrap();

            // The lists fail.
            let mut s = setup(hourly(3));
            s.syncer.round().unwrap();
            (s.syncer.references_due, s.syncer.ids_due) = (Instant::now(), Instant::now());
            s.fake.remove_item(2);
            s.fake
                .before_references(RefKind::Filter, move |fake| fake.fail_next(status, &[]));
            assert!(s.syncer.round().is_err());
            assert_eq!(s.syncer.store.work_item_count().unwrap(), 2, "{status}");
            // Not again right away, because checking for changes goes on.
            s.fake.forget_requests();
            s.syncer.round().unwrap();
            let requests = s.fake.requests();
            assert!(!requests.iter().any(|line| line.contains("filter/search")));
        }
    }

    #[test]
    fn slow_down_stops_the_whole_round() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        s.fake.forget_requests();
        s.fake.fail_next(429, &[("Retry-After", "2")]);
        assert!(s.syncer.round().is_err());
        assert_eq!(s.fake.requests().len(), 1);
    }

    #[test]
    fn boards_without_permission_are_skipped() {
        let mut s = setup(vec![]);
        s.syncer.client.references(RefKind::Space).unwrap();
        s.fake
            .set_references(RefKind::Priority, vec![json!({"id": "1", "name": "High"})]);
        s.fake
            .before_references(RefKind::Board, |fake| fake.fail_next(403, &[]));
        s.syncer.refresh_references().unwrap();
        assert_eq!(
            s.syncer.store.references(RefKind::Priority).unwrap().len(),
            1
        );
        assert_eq!(s.syncer.store.references(RefKind::Board).unwrap().len(), 0);
    }

    #[test]
    fn asks_for_the_whole_gap_plus_two_minutes() {
        let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let now = t("2026-01-05T10:00:00Z");
        assert_eq!(minutes_to_ask(now, t("2026-01-05T10:00:15Z")), 3);
        assert_eq!(minutes_to_ask(t("2026-01-02T10:00:00Z"), now), 4322);
        assert_eq!(minutes_to_ask(now, t("2026-01-05T09:00:00Z")), 1440); // clock went back
    }

    #[test]
    fn picks_up_a_change() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        drain(&s.events);
        let mut changed = item(2, Age::zero());
        changed["fields"]["summary"] = json!("Changed");
        s.fake.put_item(changed);
        s.syncer.fetch_changes(Utc::now()).unwrap();
        assert_eq!(changed_keys(&s.events), ["AB-2"]);
        let item = s.syncer.store.work_item("AB-2").unwrap().unwrap();
        assert_eq!(item.fields["summary"], "Changed");
    }

    #[test]
    fn unchanged_items_send_no_event() {
        let mut s = setup(vec![item(1, Age::seconds(30))]);
        s.syncer.first_copy(Utc::now).unwrap();
        drain(&s.events);
        s.syncer.fetch_changes(Utc::now()).unwrap();
        assert_eq!(changed_keys(&s.events), Vec::<String>::new());
    }

    #[test]
    fn removes_deleted_items() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        drain(&s.events);
        s.fake.remove_item(2);
        s.syncer.compare_ids().unwrap();
        assert_eq!(
            s.syncer.store.work_item_ids().unwrap(),
            HashSet::from([1, 3])
        );
        assert_eq!(changed_keys(&s.events), ["AB-2"]);
    }

    #[test]
    fn fetches_items_that_became_visible() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        s.fake.put_item(item(4, Age::days(900)));
        s.syncer.compare_ids().unwrap();
        assert!(s.syncer.store.work_item("AB-4").unwrap().is_some());
    }

    #[test]
    fn anonymous_answer_deletes_nothing() {
        let mut s = setup(hourly(3));
        s.syncer.first_copy(Utc::now).unwrap();
        s.fake.answer_as_anonymous(true);
        assert!(is_sign_in(s.syncer.compare_ids()));
        assert!(is_sign_in(s.syncer.refresh_references()));
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 3);
        assert_eq!(s.syncer.store.references(RefKind::Space).unwrap().len(), 2);
    }

    #[test]
    fn half_a_list_deletes_nothing() {
        let mut s = setup(hourly(5001));
        s.syncer.store.save_work_items(&[stored(9999)]).unwrap();
        s.fake.before_page(2, |fake| fake.fail_next(503, &[]));
        assert!(is_offline(s.syncer.compare_ids()));
        assert_eq!(
            s.syncer.store.work_item_ids().unwrap(),
            HashSet::from([9999])
        );
    }

    fn stored(id: u64) -> WorkItem {
        FakeJira::start()
            .client()
            .complete(item(id, Age::zero()))
            .unwrap()
    }

    #[test]
    fn failed_check_is_repeated_in_full() {
        let mut s = setup(vec![]);
        let start = Utc::now();
        s.syncer.first_copy(|| start).unwrap();
        s.fake.before_page(1, |fake| fake.fail_next(503, &[]));
        assert!(is_offline(s.syncer.fetch_changes(start + Age::minutes(10))));
        s.syncer.fetch_changes(start + Age::minutes(20)).unwrap();
        let requests = s.fake.requests();
        let last = requests
            .iter()
            .rfind(|line| line.contains("search/jql"))
            .unwrap();
        assert!(last.contains(r#"updated >= "-22m""#), "{last}");
    }

    #[test]
    fn waits_as_long_as_jira_asks() {
        let s = setup(vec![]);
        s.fake.fail_next(429, &[("Retry-After", "2")]);
        let sync = SyncHandle::start(s.syncer);
        wait_for(&s.events, |event| {
            matches!(event, SyncEvent::Waiting { .. })
        });
        let waiting = Instant::now();
        sync.send(Command::Now);
        sync.send(Command::Focused(true));
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(s.fake.requests().len(), 1);
        wait_for(&s.events, |event| matches!(event, SyncEvent::Synced { .. }));
        assert!(waiting.elapsed() > Duration::from_millis(1900));

        s.fake.fail_next(429, &[("Retry-After", "60")]);
        sync.send(Command::Now);
        wait_for(&s.events, |event| {
            matches!(event, SyncEvent::Waiting { .. })
        });
        let stopping = Instant::now();
        sync.stop();
        assert!(stopping.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn sign_in_error_stops_asking() {
        let s = setup(vec![]);
        s.fake.set_token_valid(false);
        let sync = SyncHandle::start(s.syncer);
        wait_for(&s.events, |event| *event == SyncEvent::SignInNeeded);
        let requests = s.fake.requests().len();
        sync.send(Command::Now);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.fake.requests().len(), requests);
        assert_eq!(drain(&s.events), []);
        sync.stop();
    }

    #[test]
    fn focus_and_now_check_at_once() {
        let mut s = setup(vec![]);
        // The first round says "synced" twice, the others once.
        s.syncer.round().unwrap();
        drain(&s.events);
        let sync = SyncHandle::start(s.syncer);
        for command in [None, Some(Command::Now), Some(Command::Focused(true))] {
            if let Some(command) = command {
                sync.send(command);
            }
            wait_for(&s.events, |event| matches!(event, SyncEvent::Synced { .. }));
            std::thread::sleep(Duration::from_millis(100));
        }
        drain(&s.events);
        sync.send(Command::Focused(false));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(drain(&s.events), []);
        sync.stop();
    }

    fn version(id: &str, space: u64, released: bool) -> serde_json::Value {
        json!({"id": id, "name": format!("Version {id}"), "projectId": space, "released": released})
    }

    fn sprint(id: u64, state: &str) -> serde_json::Value {
        json!({"id": id, "name": format!("Sprint {id}"), "state": state, "originBoardId": 3})
    }

    /// A work item with these versions and sprints, with the JSON that work items have.
    fn planned(id: u64, versions: &[&str], sprints: &[(u64, &str)]) -> serde_json::Value {
        let mut item = item(id, Age::zero());
        let versions = versions.iter().map(|id| {
            json!({"id": id, "name": format!("Version {id}"), "archived": false, "released": false})
        });
        let sprints = sprints.iter().map(|(id, state)| {
            json!({"id": id, "name": format!("Sprint {id}"), "state": state, "boardId": 3})
        });
        item["fields"]["fixVersions"] = versions.collect();
        item["fields"]["customfield_10020"] = sprints.collect();
        item
    }

    fn list(s: &Setup, kind: RefKind, field: &str) -> Vec<(String, serde_json::Value)> {
        let all = s.syncer.store.references(kind).unwrap();
        let all = all.into_iter().map(|one| (one.id, one.json[field].clone()));
        all.collect()
    }

    fn count(s: &Setup, path: &str) -> usize {
        let requests = s.fake.requests();
        requests.iter().filter(|line| line.contains(path)).count()
    }

    fn references_changed(events: &Receiver<SyncEvent>) -> usize {
        let events = drain(events).into_iter();
        events
            .filter(|event| *event == SyncEvent::ReferencesChanged)
            .count()
    }

    #[test]
    fn released_version_and_started_sprint_are_noticed() {
        let mut s = setup(vec![planned(1, &["10"], &[(6, "future")])]);
        let set = |released, state| {
            let versions = vec![version("10", 1, released), version("11", 2, false)];
            s.fake.set_references(RefKind::Version, versions);
            s.fake
                .set_references(RefKind::Sprint, vec![sprint(6, state)]);
        };
        set(false, "future");
        s.syncer.round().unwrap();
        let released = |id: &str, yes: bool| (id.to_string(), json!(yes));
        let versions = list(&s, RefKind::Version, "released");
        assert_eq!(versions, [released("10", false), released("11", false)]);
        assert_eq!(
            list(&s, RefKind::Sprint, "state"),
            [("6".into(), json!("future"))]
        );

        set(true, "active");
        s.syncer.refresh_references().unwrap();
        let versions = list(&s, RefKind::Version, "released");
        assert_eq!(versions, [released("10", true), released("11", false)]);
        assert_eq!(
            list(&s, RefKind::Sprint, "state"),
            [("6".into(), json!("active"))]
        );
    }

    #[test]
    fn new_sprint_and_version_are_known_at_once() {
        let mut s = setup(vec![planned(1, &[], &[(6, "active")])]);
        s.syncer.first_copy(Utc::now).unwrap();
        assert_eq!(
            list(&s, RefKind::Sprint, "state"),
            [("6".into(), json!("active"))]
        );
        s.fake.forget_requests();
        drain(&s.events);

        let mut changed = planned(1, &["12"], &[(6, "active"), (7, "future")]);
        changed["fields"]["components"] = json!([{"id": "20", "name": "Editor"}]);
        s.fake.put_item(changed);
        s.syncer.fetch_changes(Utc::now()).unwrap();
        let sprints = [("6".into(), json!("active")), ("7".into(), json!("future"))];
        assert_eq!(list(&s, RefKind::Sprint, "state"), sprints);
        assert_eq!(
            list(&s, RefKind::Version, "projectId"),
            [("12".into(), json!(1))]
        );
        assert_eq!(
            list(&s, RefKind::Component, "projectId"),
            [("20".into(), json!(1))]
        );
        assert_eq!(references_changed(&s.events), 1);
        // The work item brought them, so there was nothing more to ask.
        assert_eq!(count(&s, "/sprint/") + count(&s, "/project/"), 0);
    }

    #[test]
    fn closed_sprints_are_not_asked_for() {
        let mut s = setup(vec![planned(1, &[], &[(5, "closed"), (6, "active")])]);
        s.fake
            .set_references(RefKind::Sprint, vec![sprint(6, "active")]);
        s.syncer.round().unwrap();
        s.syncer.refresh_references().unwrap();
        assert_eq!((count(&s, "/sprint/5"), count(&s, "/sprint/6")), (0, 2));
        let closed = |id: &str| (id.to_string(), json!("closed"));
        assert_eq!(list(&s, RefKind::Sprint, "state")[0], closed("5"));

        s.fake
            .set_references(RefKind::Sprint, vec![sprint(6, "closed")]);
        s.syncer.refresh_references().unwrap();
        s.syncer.refresh_references().unwrap();
        assert_eq!(count(&s, "/sprint/6"), 3);
        let sprints = list(&s, RefKind::Sprint, "state");
        assert_eq!(sprints, [closed("5"), closed("6")]);
    }

    #[test]
    fn reopened_sprint_is_noticed() {
        let mut s = setup(vec![planned(1, &[], &[(6, "closed")])]);
        s.syncer.round().unwrap();
        s.fake
            .set_references(RefKind::Sprint, vec![sprint(6, "active")]);
        drain(&s.events);
        s.fake.put_item(planned(2, &[], &[(6, "active")]));
        s.syncer.fetch_changes(Utc::now()).unwrap();
        let active = [("6".to_string(), json!("active"))];
        assert_eq!(list(&s, RefKind::Sprint, "state"), active);
        assert_eq!(references_changed(&s.events), 1);
        // It's asked for again from now on.
        s.syncer.refresh_references().unwrap();
        assert_eq!(count(&s, "/sprint/6"), 1);
    }

    #[test]
    fn many_lists_are_fetched_in_parts() {
        let mut s = setup(vec![]);
        let spaces = (1..=50).map(|id: u64| {
            let name = format!("S{id}");
            json!({"id": id.to_string(), "key": name, "name": name})
        });
        s.fake.set_references(RefKind::Space, spaces.collect());
        // The spaces are fetched by name, so S9 comes last.
        let versions = vec![version("1", 1, false), version("9", 9, false)];
        s.fake.set_references(RefKind::Version, versions);
        let asked = |s: &Setup| count(s, "/version") + count(s, "/components");
        s.syncer.next_round().unwrap();
        assert_eq!(asked(&s), LISTS_PER_ROUND);
        assert_eq!(list(&s, RefKind::Version, "projectId").len(), 1);

        // Jira asks to slow down. The next round starts with the same part.
        s.fake
            .before_references(RefKind::Version, |fake| fake.fail_next(429, &[]));
        assert!(s.syncer.next_round().is_err());
        assert_eq!(asked(&s), LISTS_PER_ROUND + 1);
        s.syncer.next_round().unwrap();
        s.syncer.next_round().unwrap();
        s.syncer.next_round().unwrap();
        assert_eq!(asked(&s), 101);
        assert_eq!(list(&s, RefKind::Version, "projectId").len(), 2);

        // Only the list that Jira can't give is skipped.
        s.syncer.references_due = Instant::now();
        s.fake
            .before_references(RefKind::Version, |fake| fake.fail_next(500, &[]));
        assert!(s.syncer.next_round().is_err());
        assert_eq!(s.syncer.lists_left.len(), 99);

        // A new refresh waits until this one is done.
        s.syncer.references_due = Instant::now();
        s.fake.forget_requests();
        for left in [59, 19, 0] {
            s.syncer.next_round().unwrap();
            assert_eq!(s.syncer.lists_left.len(), left);
        }
        assert_eq!(count(&s, "/project/search"), 0);
        s.syncer.next_round().unwrap();
        assert_eq!(count(&s, "/project/search"), 1);
    }

    #[test]
    fn failing_list_or_check_leaves_the_other_lists_alone() {
        let mut s = setup(vec![planned(1, &[], &[(6, "future")])]);
        s.fake
            .set_references(RefKind::Sprint, vec![sprint(6, "future")]);
        s.syncer.round().unwrap();

        // The versions of the first space fail.
        s.fake
            .set_references(RefKind::Sprint, vec![sprint(6, "active")]);
        s.fake
            .set_references(RefKind::Version, vec![version("9", 2, false)]);
        s.syncer.references_due = Instant::now();
        s.fake
            .before_references(RefKind::Version, |fake| fake.fail_next(500, &[]));
        assert!(s.syncer.round().is_err());
        let active = [("6".to_string(), json!("active"))];
        assert_eq!(list(&s, RefKind::Sprint, "state"), active);
        s.syncer.round().unwrap();
        let versions = list(&s, RefKind::Version, "projectId");
        assert_eq!(versions, [("9".to_string(), json!(2))]);

        // The check for changes fails, and Jira is there.
        s.fake
            .set_references(RefKind::Version, vec![version("9", 2, true)]);
        s.syncer.references_due = Instant::now();
        s.fake.before_page(1, |fake| fake.fail_next(400, &[]));
        assert!(s.syncer.round().is_err());
        let versions = list(&s, RefKind::Version, "released");
        assert_eq!(versions, [("9".to_string(), json!(true))]);
    }

    #[test]
    fn new_work_type_brings_the_lists() {
        let mut s = setup(hourly(1));
        let known = json!({"id": "1", "key": "AB", "name": "AB"});
        s.fake.set_references(RefKind::Space, vec![known]);
        s.syncer.round().unwrap();
        s.syncer.round().unwrap();
        s.fake.forget_requests();
        let new = json!({"id": "77", "name": "Brand new"});
        s.fake.set_references(RefKind::WorkType, vec![new.clone()]);
        let mut changed = item(2, Age::zero());
        changed["fields"]["issuetype"] = new;
        s.fake.put_item(changed);
        s.syncer.round().unwrap();
        // The lists are only seconds old.
        assert_eq!(count(&s, "/issuetype"), 0);
        // Minutes later they come, also when nothing else changed. After that they are complete.
        for _ in 0..2 {
            s.syncer.lists_asked = Instant::now().checked_sub(RETRY_PART);
            s.syncer.lists_left.clear();
            s.syncer.round().unwrap();
            assert_eq!(count(&s, "/issuetype"), 1);
        }
        let types = s.syncer.store.references(RefKind::WorkType).unwrap();
        assert_eq!(types.len(), 1);
    }

    #[test]
    fn new_work_type_during_the_first_copy() {
        let mut new = item(1, Age::zero());
        new["fields"]["issuetype"] = json!({"id": "77", "name": "Brand new"});
        let mut s = setup(vec![new]);
        s.syncer.first_copy(Utc::now).unwrap();
        assert!(s.syncer.lists_incomplete);
    }

    #[test]
    fn lists_that_wait_stay_in_front() {
        let mut s = setup(Vec::new());
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        s.syncer.lists_left = vec![
            (RefKind::Version, "9".into()),
            (RefKind::Version, "3".into()),
        ];
        s.syncer.fetch_lists_first(&ids(&["1", "3"]));
        let order: Vec<_> = s.syncer.lists_left.iter().map(|(_, id)| &**id).collect();
        assert_eq!(order, ["3", "1", "1", "3", "9"]);
    }

    #[test]
    fn slow_lists_dont_hold_up_removals() {
        let mut s = setup(hourly(3));
        s.syncer.round().unwrap();
        s.fake.remove_item(2);
        s.syncer.references_due = Instant::now();
        s.syncer.ids_due = Instant::now();
        s.fake
            .before_references(RefKind::Version, |fake| fake.fail_next(429, &[]));
        assert!(s.syncer.round().is_err());
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 2);
    }

    #[test]
    fn lists_tell_when_they_change() {
        let mut s = setup(vec![]);
        s.syncer.first_copy(Utc::now).unwrap();
        for (all, changes) in [
            (vec![version("10", 1, false)], 1),
            (vec![version("10", 1, false)], 0),
            (vec![version("10", 1, true)], 1),
            (vec![], 1),
            (vec![], 0),
        ] {
            drain(&s.events);
            s.fake.set_references(RefKind::Version, all);
            s.syncer.refresh_space_lists().unwrap();
            assert_eq!(references_changed(&s.events), changes);
        }
    }

    #[test]
    fn knows_if_the_site_tracks_time() {
        let mut s = setup(vec![]);
        assert!(s.syncer.store.tracks_time().unwrap());
        // Without an answer it stays as it was.
        for (answer, expected) in [
            (json!({"timeTrackingEnabled": false}), false),
            (json!({}), false),
            (json!({"timeTrackingEnabled": true}), true),
        ] {
            let path = "/rest/api/3/configuration";
            s.fake.set_answer(path, 200, answer);
            s.syncer.refresh_site_lists().unwrap();
            assert_eq!(s.syncer.store.tracks_time().unwrap(), expected);
        }
    }

    #[test]
    fn knows_if_people_vote_and_watch() {
        let mut s = setup(vec![]);
        let has = |s: &Setup| {
            let store = &s.syncer.store;
            (store.has_votes().unwrap(), store.has_watchers().unwrap())
        };
        assert_eq!(has(&s), (true, true));
        for (answer, expected) in [
            (
                json!({"votingEnabled": false, "watchingEnabled": true}),
                (false, true),
            ),
            (json!({"watchingEnabled": false}), (false, false)),
            (json!({"votingEnabled": true}), (true, false)),
        ] {
            let path = "/rest/api/3/configuration";
            s.fake.set_answer(path, 200, answer);
            s.syncer.refresh_site_lists().unwrap();
            assert_eq!(has(&s), expected);
        }
    }

    #[test]
    fn missing_sprint_or_space_is_no_error() {
        let mut s = setup(vec![planned(1, &[], &[(6, "active"), (7, "future")])]);
        s.fake
            .set_references(RefKind::Sprint, vec![sprint(7, "active")]);
        s.fake
            .set_references(RefKind::Version, vec![version("10", 1, false)]);
        s.syncer.round().unwrap();
        let sprints = [("6".into(), json!("active")), ("7".into(), json!("active"))];
        assert_eq!(list(&s, RefKind::Sprint, "state"), sprints);

        for status in [403, 404] {
            s.fake
                .before_references(RefKind::Version, move |fake| fake.fail_next(status, &[]));
            s.syncer.refresh_space_lists().unwrap();
            assert_eq!(list(&s, RefKind::Version, "projectId").len(), 1, "{status}");
        }
    }

    #[test]
    fn dead_token_keeps_the_lists() {
        let mut s = setup(vec![planned(1, &["10"], &[(6, "active")])]);
        s.fake
            .set_references(RefKind::Version, vec![version("10", 1, false)]);
        s.syncer.round().unwrap();
        s.fake.answer_as_anonymous(true);
        assert!(is_sign_in(s.syncer.refresh_space_lists()));
        assert_eq!(
            s.syncer.store.references(RefKind::Version).unwrap().len(),
            1
        );
        assert_eq!(s.syncer.store.references(RefKind::Sprint).unwrap().len(), 1);
    }

    #[test]
    fn only_lists_of_chosen_spaces() {
        let mut s = setup(vec![]);
        s.syncer.refresh_references().unwrap();
        choose_spaces(&mut s.syncer.store, &["AB".into()]).unwrap();
        s.fake.forget_requests();
        s.syncer.refresh_references().unwrap();
        assert_eq!(count(&s, "/project/1/"), 2);
        assert_eq!(count(&s, "/project/2/"), 0);
    }

    #[test]
    fn words_of_jql_once_a_day() {
        let mut s = setup(vec![item(1, TimeDelta::days(1))]);
        let path = "/rest/api/3/jql/autocompletedata";
        let words = |field: &str| json!({"visibleFieldNames": [{"value": field}], "visibleFunctionNames": []});
        // Not there, and that isn't a failed round.
        s.syncer.round().unwrap();
        assert!(s.syncer.store.jql_words().unwrap() == JqlWords::default());

        let now = Utc::now();
        s.fake.set_answer(path, 200, words("status"));
        s.syncer.fetch_jql_words(now).unwrap();
        let first = s.syncer.store.jql_words().unwrap();
        assert!(first == JqlWords::of(&words("status")).unwrap());
        s.fake.set_answer(path, 200, words("labels"));
        let later = now + TimeDelta::hours(23);
        s.syncer.fetch_jql_words(later).unwrap();
        assert!(s.syncer.store.jql_words().unwrap() == first);
        let next = now + TimeDelta::hours(24);
        s.fake.set_token_valid(false);
        assert!(s.syncer.fetch_jql_words(next).is_err());
        assert!(s.syncer.store.jql_words().unwrap() == first);
        s.fake.set_token_valid(true);
        s.syncer.fetch_jql_words(next).unwrap();
        assert!(s.syncer.store.jql_words().unwrap() != first);
    }

    #[test]
    fn finds_the_week_start() {
        use chrono::Weekday::{Fri, Mon, Sat, Sun};
        // Both sides of midnight in Amsterdam, and the day that the clock changes.
        let nows = [
            "2026-12-20T12:00:00Z",
            "2026-12-20T22:59:00Z",
            "2026-03-29T12:00:00Z",
        ];
        let check = |start, created: &str, now: DateTime<Utc>| {
            let mut old = item(1, Age::zero());
            old["fields"]["created"] = json!(created);
            // Too close to midnight to trust.
            let mut late = item(2, Age::zero());
            late["fields"]["created"] = json!("2026-12-14T23:59:00.000+0100");
            let mut s = setup(vec![old, late]);
            s.syncer.first_copy(Utc::now).unwrap();
            s.fake.set_week(start, now);
            s.syncer.find_week_start(now).unwrap();
            assert_eq!(s.syncer.store.week_start().unwrap(), Some(start), "{now}");
            assert_eq!(count(&s, "jql/match"), 1);
        };
        // Side by side, because 84 local copies one by one take longer than all other tests.
        std::thread::scope(|scope| {
            for (start, created) in [
                (Sun, "2026-12-14T12:00:00.000+0100"),
                (Mon, "2025-11-30T12:00:00.000+0100"),
                (Sat, "2025-07-04T21:59:00.000+0200"),
                (Fri, "2026-12-14T02:00:00.000+0100"),
            ] {
                for now in nows {
                    let now = now.parse::<DateTime<Utc>>().unwrap();
                    scope.spawn(move || {
                        for day in 0..7 {
                            check(start, created, now + Age::days(day));
                        }
                    });
                }
            }
        });
    }

    #[test]
    fn week_start_stays_unknown_without_a_clear_answer() {
        let now: DateTime<Utc> = "2026-12-20T12:00:00Z".parse().unwrap();
        // Our clock is a day behind and a week ahead.
        for wrong in [Age::days(-1), Age::days(7)] {
            let mut old = item(1, Age::zero());
            old["fields"]["created"] = json!("2026-12-14T12:00:00.000+0100");
            let mut s = setup(vec![old]);
            s.syncer.first_copy(Utc::now).unwrap();
            s.fake.set_week(chrono::Weekday::Sun, now);
            s.syncer.find_week_start(now + wrong).unwrap();
            assert_eq!(s.syncer.store.week_start().unwrap(), None, "{wrong}");
        }
        // Nothing to ask about.
        let mut s = setup(vec![]);
        s.syncer.round().unwrap();
        assert_eq!(s.syncer.store.week_start().unwrap(), None);
        assert_eq!(count(&s, "jql/match"), 0);
    }

    #[test]
    fn failing_week_start_is_not_a_failed_round() {
        let mut old = item(1, Age::zero());
        old["fields"]["created"] = json!("2026-12-14T12:00:00.000+0100");
        let mut s = setup(vec![old]);
        s.fake.fail_matches(true);
        s.syncer.round().unwrap();
        assert_eq!(s.syncer.store.week_start().unwrap(), None);
        s.fake.fail_matches(false);
        // Not again right away, and once a day after it worked.
        for asked in [1, 2, 2] {
            s.syncer.round().unwrap();
            assert_eq!(count(&s, "jql/match"), asked);
            if asked == 1 {
                s.syncer.week_start_due = Instant::now();
            }
        }
        assert!(s.syncer.store.week_start().unwrap().is_some());
    }

    #[test]
    fn remembers_the_time_zone() {
        let mut s = setup(vec![]);
        s.syncer.round().unwrap();
        let zone = s.syncer.store.time_zone().unwrap();
        assert_eq!(zone, Some(chrono_tz::Europe::Amsterdam));
        drain(&s.events);
        s.fake.set_time_zone("Mars/Olympus");
        s.syncer.fetch_changes(Utc::now()).unwrap();
        assert_eq!(s.syncer.store.time_zone().unwrap(), None);
        assert_eq!(references_changed(&s.events), 1);
    }
}
