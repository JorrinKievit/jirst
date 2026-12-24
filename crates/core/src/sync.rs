//! Keeps the local copy equal to the site: first copy, changes and removals.

use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};

use crate::{
    api::{ApiError, Client},
    model::{Account, RefKind, WorkItem},
    store::{Store, StoreError},
};

/// Work items per page. Jira gives no more than 100 when asked for all fields.
const PAGE: u32 = 100;
const IDS_PAGE: u32 = 5000;

/// Above this many work items, someone chooses which spaces to copy.
pub const LARGE_SITE: u64 = 50_000;

const CHANGES_FOCUSED: Duration = Duration::from_secs(15);
const CHANGES_IN_BACKGROUND: Duration = Duration::from_secs(60);
const IDS_EVERY: Duration = Duration::from_secs(10 * 60);
const REFERENCES_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long the lists or the removals wait after they failed.
const RETRY_PART: Duration = Duration::from_secs(5 * 60);
const RETRY_AFTER: [u64; 4] = [5, 10, 20, 60];

// Settings that sync keeps in the local copy.
/// Ids of the chosen spaces as a JSON list. Missing means all spaces.
const SPACES: &str = "sync.spaces";
/// The oldest change the first copy has reached.
const FIRST_COPY_OLDEST: &str = "sync.first_copy_oldest";
const FIRST_COPY_DONE: &str = "sync.first_copy_done";
/// Changes before this time are in. Moves only after Jira proved that it knows us.
const CHANGES_SINCE: &str = "sync.changes_since";

#[derive(Clone, Debug, PartialEq)]
pub enum SyncEvent {
    ReferencesChanged,
    WorkItemsChanged {
        keys: Vec<String>,
    },
    Progress {
        done: u64,
        total: u64,
    },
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
    /// Something else went wrong. Sync tries again later.
    Failed {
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

pub struct Syncer {
    client: Client,
    store: Store,
    account: Account,
    events: async_channel::Sender<SyncEvent>,
    stop: Arc<AtomicBool>,
    ids_due: Instant,
    references_due: Instant,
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
    store.set_setting(SPACES, &serde_json::json!(ids).to_string())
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
fn or_stop(result: Result<(), SyncError>) -> Result<Option<SyncError>, SyncError> {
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
            client,
            store,
            account,
            events,
            stop: Arc::default(),
            ids_due: Instant::now(),
            references_due: Instant::now(),
        }
    }

    /// Does whatever is due.
    fn round(&mut self) -> Result<(), SyncError> {
        if self.store.setting(FIRST_COPY_DONE)?.is_none() {
            self.first_copy(Utc::now)?;
            self.ids_due = Instant::now() + IDS_EVERY;
            self.references_due = Instant::now() + REFERENCES_EVERY;
        }
        // A part that keeps failing must not keep the others from running.
        let mut failed = or_stop(self.fetch_changes(Utc::now()))?;
        if self.references_due <= Instant::now() {
            self.references_due = Instant::now() + RETRY_PART;
            match or_stop(self.refresh_references())? {
                None => self.references_due = Instant::now() + REFERENCES_EVERY,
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
        failed.map_or(Ok(()), Err)
    }

    /// Fetches spaces, boards, filters, statuses, fields, work types and priorities.
    pub fn refresh_references(&mut self) -> Result<(), SyncError> {
        let mut fetched = Vec::new();
        for kind in RefKind::ALL {
            self.check_stop()?;
            match self.client.references(kind) {
                Ok(all) => fetched.push((kind, all)),
                // Without a licence for software spaces there are no boards.
                Err(ApiError::NotAllowed | ApiError::NotFound) if kind == RefKind::Board => {
                    fetched.push((kind, Vec::new()));
                }
                Err(error) => return Err(error.into()),
            }
        }
        // An empty list can also mean that the token stopped working.
        self.check_sign_in()?;
        for (kind, all) in fetched {
            self.store.replace_references(kind, &all)?;
        }
        self.send(SyncEvent::ReferencesChanged);
        Ok(())
    }

    /// Copies all work items, last changed first. Continues where an earlier try stopped.
    pub fn first_copy(&mut self, now: impl Fn() -> DateTime<Utc>) -> Result<(), SyncError> {
        self.refresh_references()?;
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
            let page = self.client.search(&jql, "*all", PAGE, next.as_deref())?;
            let items = self.complete(page.items)?;
            if let Some(oldest) = items.iter().map(|item| item.updated).min() {
                let oldest = oldest.to_rfc3339();
                self.store
                    .save_page(&items, &[(FIRST_COPY_OLDEST, &oldest)])?;
                let keys = items.into_iter().map(|item| item.key).collect();
                self.send(SyncEvent::WorkItemsChanged { keys });
                self.send_progress(total)?;
            }
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        // Without this, a token that stopped working halfway looks like a small site.
        self.check_sign_in()?;
        self.store.set_setting(FIRST_COPY_DONE, "yes")?;
        self.send(SyncEvent::Synced { at: now() });
        Ok(())
    }

    /// Fetches what changed since the last time this worked.
    pub fn fetch_changes(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let scope = self.scope()?;
        let since = self.time(CHANGES_SINCE)?.unwrap_or(now);
        let minutes = minutes_to_ask(since, now);
        let jql = format!("{scope} AND updated >= \"-{minutes}m\" ORDER BY updated DESC");
        let mut next = None;
        loop {
            self.check_stop()?;
            let page = self.client.search(&jql, "*all", PAGE, next.as_deref())?;
            let items = self.complete(page.items)?;
            self.save(items)?;
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        // An empty answer looks the same with a token that stopped working.
        self.check_sign_in()?;
        self.store.set_setting(CHANGES_SINCE, &now.to_rfc3339())?;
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

        let gone: Vec<u64> = here.difference(&there).copied().collect();
        let keys = self.store.remove_work_items(&gone)?;
        if !keys.is_empty() {
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        // In parts, so what came in before an interruption stays.
        let new: Vec<u64> = there.difference(&here).copied().collect();
        for ids in new.chunks(PAGE as usize) {
            self.check_stop()?;
            let items = self.client.work_items(ids)?;
            self.save(items)?;
        }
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
    fn save(&mut self, items: Vec<WorkItem>) -> Result<(), SyncError> {
        let mut changed = Vec::new();
        for item in items {
            let stored = self.store.work_item(&item.key)?;
            let same = stored.is_some_and(|old| old == item || old.updated > item.updated);
            if !same {
                changed.push(item);
            }
        }
        if !changed.is_empty() {
            self.store.save_work_items(&changed)?;
            let keys = changed.into_iter().map(|item| item.key).collect();
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        Ok(())
    }

    /// Searches answer a dead token with an empty list, so this asks who we are.
    fn check_sign_in(&self) -> Result<(), SyncError> {
        match self.client.myself()?.account_id == self.account.account_id {
            true => Ok(()),
            false => Err(ApiError::SignIn.into()),
        }
    }

    /// The query for everything we copy.
    fn scope(&self) -> Result<String, SyncError> {
        // Ids, because Jira finds nothing for the old key of a space, without an error.
        Ok(match chosen_spaces(&self.store)? {
            Some(ids) => format!("project in ({})", ids.join(", ")),
            None => EVERYTHING.into(),
        })
    }

    fn time(&self, setting: &str) -> Result<Option<DateTime<Utc>>, SyncError> {
        let time = self.store.setting(setting)?.map(|time| time.parse());
        Ok(time.transpose().map_err(|_| StoreError::Damaged)?)
    }

    fn check_stop(&self) -> Result<(), SyncError> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(SyncError::Stopped),
            false => Ok(()),
        }
    }

    fn send_progress(&self, total: u64) -> Result<(), SyncError> {
        let done = self.store.work_item_count()?;
        // Jira's count is an estimate.
        self.send(SyncEvent::Progress {
            done,
            total: total.max(done),
        });
        Ok(())
    }

    fn send(&self, event: SyncEvent) {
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
    Stop,
}

/// Sync running on its own thread.
pub struct SyncHandle {
    commands: mpsc::Sender<Command>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl SyncHandle {
    pub fn start(syncer: Syncer) -> SyncHandle {
        let (commands, receiver) = mpsc::channel();
        let stop = syncer.stop.clone();
        let thread = std::thread::spawn(move || run(syncer, receiver));
        SyncHandle {
            commands,
            stop,
            thread,
        }
    }

    pub fn send(&self, command: Command) {
        if command == Command::Stop {
            self.stop.store(true, Ordering::Relaxed);
        }
        // Sync may have stopped by itself after a sign-in error.
        let _ = self.commands.send(command);
    }

    /// Stops and waits until the store is closed. Can take as long as one request.
    pub fn stop(self) {
        self.send(Command::Stop);
        let _ = self.thread.join();
    }
}

fn run(mut syncer: Syncer, commands: mpsc::Receiver<Command>) {
    let mut focused = true;
    let mut failures = 0;
    loop {
        let result = syncer.round();
        let retry = Duration::from_secs(RETRY_AFTER[failures.min(RETRY_AFTER.len() - 1)]);
        failures = if result.is_ok() { 0 } else { failures + 1 };
        let mut wait = Some(match focused {
            true => CHANGES_FOCUSED,
            false => CHANGES_IN_BACKGROUND,
        });
        // Whether focus or "Sync now" may cut the wait short.
        let mut patient = false;
        match result {
            Ok(()) => {}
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

        let started = Instant::now();
        loop {
            let command = match wait {
                Some(wait) => commands.recv_timeout(wait.saturating_sub(started.elapsed())),
                None => commands
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Ok(Command::Focused(now)) => focused = now,
                Ok(Command::Now) if !patient => break,
                Ok(Command::Now) => continue,
            }
            if focused && !patient {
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
        store::DbKey,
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
            s.syncer.first_copy(Utc::now).unwrap();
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
        let s = setup(vec![]);
        let sync = SyncHandle::start(s.syncer);
        for command in [None, Some(Command::Now), Some(Command::Focused(true))] {
            drain(&s.events);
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
}
