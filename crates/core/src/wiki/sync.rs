//! Keeps the local copy of Confluence equal to the site, on a thread of its own.
//!
//! The work is in parts, each with the moment it is due. The first one in [`Part`] that is due goes,
//! and long ones let the page that someone looks at go in between. What is still missing follows
//! from the copy itself, so it goes on where it was after a restart.

mod changes;
mod comments;
mod compare;
mod extras;
mod first;

#[cfg(test)]
pub(super) mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    hash::Hash,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use chrono::TimeDelta;

use super::{
    Asked, Comment, Content, Kind, Store, Text, Version, WikiAsk,
    calls::{Part as Answer, content::one, part, spaces},
    databases::fetch::Turn,
    edits::Upload,
};
use crate::{
    api::{ApiError, Client},
    edits::is_new,
    model::Account,
    notices::NoticeStore,
    session::delete_copy,
    store::{DbKey, StoreError},
    sync::SyncEvent,
};

const CHANGES_FOCUSED: Duration = Duration::from_secs(15);
pub(super) const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
pub(super) const COMPARE_EVERY: Duration = Duration::from_secs(10 * 60);
const TASKS_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long a part waits after Confluence can't be reached, and after anything else.
const RETRY_OFFLINE: [u64; 4] = [5, 10, 20, 60];
pub(super) const RETRY_PART: Duration = Duration::from_secs(5 * 60);
/// How long a new notice waits for others.
const NOTICES_WAIT: Duration = Duration::from_secs(10);
/// When Atlassian asked both to wait, Jira goes first.
pub(super) const AFTER_JIRA: Duration = Duration::from_secs(1);
/// How many can go from the copy without a second look.
const FEW: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WikiCommand {
    /// The window got or lost focus.
    Focus(bool),
    /// Someone looks at this content. It is fetched at once, and stays fresh until the next one.
    Open(u64),
    /// Someone looks at this database inside a page. An open one doesn't need this.
    Database(u64),
    /// Someone looks at this space, so what moved in it comes now.
    Watch(u64),
    /// Check for changes right now, and try again what didn't work.
    Now,
    /// Someone looks at their tasks.
    Tasks,
    /// There is a new edit, or an answer about one.
    Send,
    /// Empty the copy and get everything again.
    CopyAgain {
        /// Whether this person agreed that what they didn't send goes too. Without that it stays,
        /// or [`WikiEvent::Unreadable`] asks for it.
        loses_drafts: bool,
    },
}

/// Something about the copy of Confluence changed. Only ids, so none of it can end up in a log.
#[derive(Clone, Debug, PartialEq)]
pub enum WikiEvent {
    /// The content tree or the blog of this space.
    Tree(u64),
    /// Something about these: the text, the title, the place, labels, comments or files. It comes
    /// after every [`WikiCommand::Open`] that worked, also when nothing is different.
    Changed(Vec<u64>),
    /// These left the copy, or an open one was never there: gone, or this person can't see it.
    Gone(Vec<u64>),
    /// Confluence didn't give the open content. Sync tries again by itself.
    CantOpen(u64, Asked),
    /// The list of spaces, or something about one.
    Spaces,
    /// The tasks of this person.
    Tasks,
    /// The queue of edits. What it does to a page comes as `Changed` too.
    Edits,
    /// Confluence made a new page, so its temporary id `was` is gone. A screen that has that one
    /// takes the other. The copy still understands the old one.
    Made { was: u64, id: u64 },
    /// Confluence made a new entry of a database, so its temporary id `was` is gone.
    MadeEntry {
        database: u64,
        was: String,
        id: String,
    },
    /// These comments of a page lost their place, by the id of their mark, because their words
    /// went.
    CommentsLost(u64, Vec<String>),
    /// How much of a new file is on its way, by the id of its edit.
    Uploading { edit: i64, percent: u8 },
    /// Names of people.
    People,
    /// Others did something that this person wants to know, as in [`SyncEvent::Notices`].
    Notices { new: Vec<String>, is_first: bool },
    /// How many texts of the first copy are here.
    Progress { texts: u64, of: u64 },
    /// See [`Store::extras_complete`].
    ExtrasComplete,
    /// Part of sync doesn't work, with words for the screen. `None` when all of it works again.
    Problem(Option<String>),
    /// The copy can't be read. It waits for [`WikiCommand::CopyAgain`] with the same `loses_drafts`.
    Unreadable {
        /// That can't keep what this person didn't send, because the file is broken.
        loses_drafts: bool,
    },
    /// A newer Jirst made the copy, so this one leaves it alone.
    NeedsUpdate,
    /// The login stopped working. A new one comes with a new [`WikiSync`].
    SignIn,
}

/// The thread, and the way to it.
pub struct WikiSync {
    commands: Arc<mpsc::Sender<WikiCommand>>,
    stop: Arc<AtomicBool>,
    ask: WikiAsk,
    thread: JoinHandle<()>,
}

impl WikiSync {
    /// Makes the file at `path` when this person has Confluence. Otherwise it asks again every hour.
    pub fn start(
        client: Client,
        account: &Account,
        path: PathBuf,
        key: DbKey,
        events: async_channel::Sender<SyncEvent>,
    ) -> WikiSync {
        let (commands, receiver) = mpsc::channel();
        let ask = WikiAsk::new(client, account);
        let stop = Arc::<AtomicBool>::default();
        let commands = Arc::new(commands);
        let mut way = Way::new(ask.clone(), events, receiver, stop.clone());
        way.wake = Arc::downgrade(&commands);
        let thread = std::thread::spawn(move || run(way, &path, &key));
        WikiSync {
            commands,
            stop,
            ask,
            thread,
        }
    }

    /// A thread that only gets the commands, for tests of the app. Its questions can't reach
    /// anything.
    #[doc(hidden)]
    pub fn stand_in(run: impl FnOnce(Receiver<WikiCommand>) + Send + 'static) -> WikiSync {
        let (commands, receiver) = mpsc::channel();
        WikiSync {
            commands: Arc::new(commands),
            stop: Arc::default(),
            ask: WikiAsk::nobody(),
            thread: std::thread::spawn(move || run(receiver)),
        }
    }

    pub fn look(&self, command: WikiCommand) {
        // It may have stopped already.
        let _ = self.commands.send(command);
    }

    /// Questions to the same site, for a background thread.
    pub fn ask(&self) -> WikiAsk {
        self.ask.clone()
    }

    /// Has it stop after its last request, without waiting for that.
    pub(crate) fn end(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes it.
        self.look(WikiCommand::Now);
    }

    /// Stops and waits until the copy is closed. Can take as long as one request.
    pub fn stop(self) {
        self.end();
        drop(self.commands);
        let _ = self.thread.join();
    }
}

/// Why a part stopped halfway.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Halt {
    #[error(transparent)]
    Asked(#[from] Asked),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("sync was stopped")]
    Stopped,
    /// Emptying the copy failed, because the file is broken.
    #[error("the copy can't be emptied")]
    Broken,
}

/// In the order in which they go when several are due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Edits,
    Open,
    Databases,
    Space,
    Watched,
    Changes,
    Compare,
    Names,
    Tasks,
    Extras,
    Comments,
    Files,
    Texts,
    Details,
}

impl Part {
    const ALL: [Part; 14] = [
        Part::Edits,
        Part::Open,
        Part::Databases,
        Part::Space,
        Part::Watched,
        Part::Changes,
        Part::Compare,
        Part::Names,
        Part::Tasks,
        Part::Extras,
        Part::Comments,
        Part::Files,
        Part::Texts,
        Part::Details,
    ];
}

#[derive(Clone, Copy, Default)]
struct Plan {
    due: Option<Instant>,
    failures: usize,
    is_busy: bool,
}

/// What the thread has before there is a copy.
pub(crate) struct Way {
    pub(super) site: WikiAsk,
    events: async_channel::Sender<SyncEvent>,
    commands: Receiver<WikiCommand>,
    /// The other end of those, for a thread that has to wake this one. Not the sender itself,
    /// because sync ends when nobody has that any more.
    pub(super) wake: Weak<mpsc::Sender<WikiCommand>>,
    stop: Arc<AtomicBool>,
    /// What someone looks at. They can open something before there is a copy.
    looks: Cell<Looks>,
    /// The problem that was told last.
    problem: RefCell<Option<String>>,
}

#[derive(Clone, Copy)]
struct Looks {
    focused: bool,
    open: Option<u64>,
    watched: Option<u64>,
}

impl Way {
    fn new(
        site: WikiAsk,
        events: async_channel::Sender<SyncEvent>,
        commands: Receiver<WikiCommand>,
        stop: Arc<AtomicBool>,
    ) -> Way {
        Way {
            site,
            events,
            commands,
            wake: Weak::new(),
            stop,
            looks: Cell::new(Looks {
                focused: true,
                open: None,
                watched: None,
            }),
            problem: RefCell::default(),
        }
    }

    /// Says it once, and once that it's over.
    fn tell_problem(&self, problem: Option<String>) {
        if self.problem.replace(problem.clone()) != problem {
            self.tell(WikiEvent::Problem(problem));
        }
    }

    pub(super) fn tell(&self, event: WikiEvent) {
        // Nobody listening is fine: the store is what counts.
        let _ = self.events.try_send(SyncEvent::Wiki(event));
    }

    /// Tells from another thread how far a file is.
    pub(super) fn tell_upload(&self, edit: i64) -> impl Fn(u8) + Send + 'static {
        let events = self.events.clone();
        move |percent| {
            let event = WikiEvent::Uploading { edit, percent };
            let _ = events.try_send(SyncEvent::Wiki(event));
        }
    }

    pub(super) fn stop_sign(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub(super) fn check_stop(&self) -> Result<(), Halt> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(Halt::Stopped),
            false => Ok(()),
        }
    }

    /// The next command, or `None` after this long.
    fn next(&self, wait: Option<Duration>) -> Result<Option<WikiCommand>, Halt> {
        let command = match wait {
            Some(wait) => self.commands.recv_timeout(wait),
            None => self
                .commands
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected),
        };
        self.check_stop()?;
        match command {
            Ok(command) => {
                let mut looks = self.looks.get();
                match command {
                    WikiCommand::Focus(focused) => looks.focused = focused,
                    WikiCommand::Open(id) => looks.open = Some(id),
                    WikiCommand::Watch(space) => looks.watched = Some(space),
                    _ => {}
                }
                self.looks.set(looks);
                Ok(Some(command))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(Halt::Stopped),
        }
    }

    /// Waits until nobody wants this any more.
    fn rest(&self) -> Halt {
        loop {
            if let Err(halt) = self.next(None) {
                return halt;
            }
        }
    }

    /// Returns when this person has Confluence.
    fn wait_for_confluence(&self) -> Result<(), Halt> {
        let mut failures = 0;
        loop {
            self.check_stop()?;
            let wait = match self.site.ask(spaces::any) {
                Ok(()) => return Ok(()),
                Err(Asked::SignIn) => {
                    self.tell(WikiEvent::SignIn);
                    return Err(self.rest());
                }
                Err(Asked::SlowDown { wait }) => wait + AFTER_JIRA,
                Err(Asked::Offline) => {
                    failures += 1;
                    retry(failures)
                }
                Err(Asked::Gone | Asked::NotAllowed) => HOUR,
                Err(_) => RETRY_PART,
            };
            self.sleep(wait)?;
        }
    }

    /// Waits this long, whatever someone asks for.
    fn sleep(&self, wait: Duration) -> Result<(), Halt> {
        let until = Instant::now() + wait;
        while self
            .next(Some(until.saturating_duration_since(Instant::now())))?
            .is_some()
        {}
        Ok(())
    }

    fn open(&self, path: &Path, key: &DbKey) -> Result<Store, Halt> {
        let mut failures = 0;
        loop {
            if !path.exists() {
                self.wait_for_confluence()?;
            }
            match Store::open(path, key) {
                Ok(store) => {
                    self.tell_problem(None);
                    return Ok(store);
                }
                Err(StoreError::NewerLayout) => {
                    self.tell(WikiEvent::NeedsUpdate);
                    return Err(self.rest());
                }
                Err(error) if is_unreadable(&error) => self.offer_to_delete(path)?,
                // The file is in use, or the disk is full. Nothing is wrong with the copy.
                Err(error) => {
                    failures += 1;
                    self.tell_problem(Some(error.to_string()));
                    // "Try again" doesn't wait.
                    let until = Instant::now() + retry(failures);
                    let left = || until.saturating_duration_since(Instant::now());
                    while let Some(command) = self.next(Some(left()))? {
                        if command == WikiCommand::Now {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Deletes the file when this person agrees that what they didn't send goes too.
    fn offer_to_delete(&self, path: &Path) -> Result<(), Halt> {
        let loses_drafts = true;
        self.tell(WikiEvent::Unreadable { loses_drafts });
        loop {
            match self.next(None)? {
                Some(WikiCommand::CopyAgain { loses_drafts: true }) => break,
                // They said yes to another question.
                Some(WikiCommand::CopyAgain { .. }) => {
                    self.tell(WikiEvent::Unreadable { loses_drafts });
                }
                _ => {}
            }
        }
        // When something else has it open, it says so again.
        let _ = delete_copy(path);
        Ok(())
    }
}

pub(super) fn retry(failures: usize) -> Duration {
    Duration::from_secs(RETRY_OFFLINE[failures.clamp(1, RETRY_OFFLINE.len()) - 1])
}

/// Whether only a new copy helps.
fn is_unreadable(error: &StoreError) -> bool {
    matches!(error, StoreError::Damaged) || error.is_broken_file()
}

fn run(mut way: Way, path: &Path, key: &DbKey) {
    while let Ok(store) = way.open(path, key) {
        // It comes back when the file is too broken to empty it.
        let Some(back) = WikiSyncer::new(way, store).run() else {
            return;
        };
        way = back;
        if way.offer_to_delete(path).is_err() {
            return;
        }
    }
}

pub(crate) struct WikiSyncer {
    pub(super) way: Way,
    pub(super) store: Store,
    /// How far tests are ahead of the clock.
    pub(super) ahead: TimeDelta,
    /// The token is that of the account that made the edits.
    pub(super) is_mine: bool,
    /// The file that is on its way.
    pub(super) upload: Option<Upload>,
    pub(super) focused: bool,
    plans: [Plan; Part::ALL.len()],
    /// The content that someone looks at.
    pub(super) open: Option<u64>,
    watched: Option<u64>,
    /// The databases that someone looks at.
    pub(super) databases: HashMap<u64, Turn>,
    copy_again: bool,
    /// What Confluence said itself, and when. Search still has the old labels then.
    direct: HashMap<u64, Instant>,
    /// The same for who can see it, which doesn't come with the page.
    direct_limits: HashMap<u64, Instant>,
    /// Whose extras go before the round, and how often that was tried.
    extras_first: VecDeque<(u64, u8)>,
    extras_round: Instant,
    /// How many to ask for at once, of those and in the round.
    extras_batch: usize,
    round_batch: usize,
    /// Search gave something in this round.
    round_worked: bool,
    /// Search can't give these.
    no_extras: HashSet<u64>,
    /// Whose text is missing, the last changed first.
    texts: VecDeque<(u64, Kind, Version)>,
    texts_changed: bool,
    /// These versions have no text that Jirst can read. Asked again every hour, because it can
    /// be Confluence that didn't work for a while.
    no_text: HashMap<u64, Version>,
    /// How many texts to ask for at once.
    batch: usize,
    /// What a comparison wants to remove, and the next one has to agree with.
    doubt: HashSet<u64>,
    comments_doubt: HashSet<u64>,
    files_doubt: HashSet<String>,
    slides_doubt: HashSet<u64>,
    /// The last comparison found that this person has no Confluence.
    no_access: bool,
    /// People without a name so far, and those that were asked for since the start.
    unnamed: HashSet<String>,
    named: HashSet<String>,
    /// Spaces whose categories and rights are due, and when all of them are again.
    details: VecDeque<u64>,
    details_round: Instant,
    /// The notices that nobody called `told` for and that an event had.
    announced: HashSet<String>,
    /// Since when there are new ones.
    notices_wait: Option<Instant>,
    /// What happened while Jirst was closed is told.
    is_caught_up: bool,
}

impl WikiSyncer {
    pub(crate) fn new(way: Way, store: Store) -> WikiSyncer {
        let now = Instant::now();
        let looks = way.looks.get();
        let mut syncer = WikiSyncer {
            way,
            store,
            ahead: TimeDelta::zero(),
            is_mine: false,
            upload: None,
            focused: looks.focused,
            plans: Default::default(),
            open: looks.open,
            watched: looks.watched,
            databases: HashMap::new(),
            copy_again: false,
            direct: HashMap::new(),
            direct_limits: HashMap::new(),
            extras_first: VecDeque::new(),
            extras_round: now,
            extras_batch: extras::MOST,
            round_batch: extras::MOST,
            round_worked: false,
            no_extras: HashSet::new(),
            texts: VecDeque::new(),
            texts_changed: true,
            no_text: HashMap::new(),
            batch: first::BATCH,
            doubt: HashSet::new(),
            comments_doubt: HashSet::new(),
            files_doubt: HashSet::new(),
            slides_doubt: HashSet::new(),
            no_access: false,
            unnamed: HashSet::new(),
            named: HashSet::new(),
            details: VecDeque::new(),
            details_round: now,
            announced: HashSet::new(),
            notices_wait: None,
            is_caught_up: false,
        };
        if syncer.edits_due().is_some() {
            syncer.wake(Part::Edits);
        }
        // What stays is only in the way.
        let _ = syncer.store.forget_new_files(chrono::Utc::now());
        syncer.unnamed = syncer.store.half_known_people().unwrap_or_default();
        if !syncer.unnamed.is_empty() {
            syncer.wake(Part::Names);
        }
        syncer.wake(Part::Compare);
        if looks.open.is_some() {
            syncer.wake(Part::Open);
        }
        if looks.watched.is_some() {
            syncer.wake(Part::Space);
        }
        if syncer.store.is_copied().unwrap_or(false) {
            syncer.wake_the_rest();
        }
        syncer
    }

    pub(super) fn wake(&mut self, part: Part) {
        self.plans[part as usize].due = Some(Instant::now());
    }

    /// The restrictions in the copy are what Confluence said itself.
    pub(super) fn knows_limits(&mut self, id: u64) {
        self.direct_limits.insert(id, Instant::now());
    }

    /// The same for its labels, stars and the like.
    pub(super) fn knows_extras(&mut self, id: u64) {
        self.direct.insert(id, Instant::now());
    }

    /// Other texts than before can be missing now.
    pub(super) fn want_texts(&mut self) {
        self.texts_changed = true;
        self.wake(Part::Texts);
    }

    /// One content as Confluence gives it now, with its text. See [`one`].
    pub(super) fn ask_one(
        &mut self,
        kind: Option<Kind>,
        id: u64,
    ) -> Result<Option<(Content, Option<Text>)>, Halt> {
        let me = self.way.site.account_id().to_string();
        self.ask(|client| one(client, kind, id, &me))
    }

    /// Everything that needs the lists to be there.
    fn wake_the_rest(&mut self) {
        for part in [
            Part::Watched,
            Part::Changes,
            Part::Tasks,
            Part::Extras,
            Part::Comments,
            Part::Files,
            Part::Texts,
        ] {
            let due = &mut self.plans[part as usize].due;
            *due = due.or(Some(Instant::now()));
        }
    }

    /// Gives the way back when the copy has to be deleted.
    fn run(mut self) -> Option<Way> {
        loop {
            let halt = match self.step() {
                Ok(wait) => self.wait(wait).err(),
                Err(halt) => Some(halt),
            };
            match halt {
                None => {}
                Some(Halt::Asked(Asked::SignIn)) => {
                    self.way.tell(WikiEvent::SignIn);
                    self.way.rest();
                    return None;
                }
                Some(Halt::Broken) => {
                    self.way.looks.set(Looks {
                        focused: self.focused,
                        open: self.open,
                        watched: self.watched,
                    });
                    return Some(self.way);
                }
                Some(_) => return None,
            }
        }
    }

    /// Does the first part that is due. Tells how long to wait when none is.
    fn step(&mut self) -> Result<Option<Duration>, Halt> {
        self.take_commands()?;
        if std::mem::take(&mut self.copy_again) {
            match self.store.copy_again() {
                Ok(()) => self.start_over(),
                Err(error) if is_unreadable(&error) => return Err(Halt::Broken),
                Err(error) => {
                    self.copy_again = true;
                    self.way.tell_problem(Some(error.to_string()));
                    return Ok(Some(retry(1)));
                }
            }
        }
        let now = Instant::now();
        let due = |part: &Part| self.plans[*part as usize].due;
        if let Some(part) = Part::ALL
            .into_iter()
            .find(|it| due(it).is_some_and(|it| it <= now))
        {
            self.work(part)?;
            self.tell_notices(false)?;
            return Ok(Some(Duration::ZERO));
        }
        let next = Part::ALL.iter().filter_map(due).min();
        self.tell_notices(true)?;
        Ok(next.map(|it| it.saturating_duration_since(now)))
    }

    /// Sends the event for the new notices. While something else is due it waits a moment, so a page
    /// with its text and comments, and everything from while Jirst was closed, is one event.
    fn tell_notices(&mut self, is_idle: bool) -> Result<(), Halt> {
        let untold = match self.store.untold_notices() {
            Ok(untold) => untold,
            // The part that reads the copy says so.
            Err(_) => return Ok(()),
        };
        let is_new = |it: &&String| !self.announced.contains(*it);
        let new: Vec<String> = untold.iter().filter(is_new).cloned().collect();
        if !new.is_empty() {
            let since = *self.notices_wait.get_or_insert_with(Instant::now);
            if !is_idle && since.elapsed() < NOTICES_WAIT {
                return Ok(());
            }
            let is_first = !self.is_caught_up;
            self.way.tell(WikiEvent::Notices { new, is_first });
        }
        self.notices_wait = None;
        self.announced = untold.into_iter().collect();
        let is_fresh = self.plans[Part::Changes as usize].failures == 0;
        self.is_caught_up |= is_idle && is_fresh && self.store.is_copied().unwrap_or(false);
        Ok(())
    }

    fn wait(&mut self, wait: Option<Duration>) -> Result<(), Halt> {
        if wait == Some(Duration::ZERO) {
            return Ok(());
        }
        if let Some(command) = self.way.next(wait)? {
            self.take(command);
        }
        Ok(())
    }

    fn take_commands(&mut self) -> Result<(), Halt> {
        self.way.check_stop()?;
        while let Ok(command) = self.way.commands.try_recv() {
            self.take(command);
        }
        self.way.check_stop()
    }

    fn take(&mut self, command: WikiCommand) {
        let is_copied = self.store.is_copied().unwrap_or(false);
        if command == WikiCommand::Now {
            for part in Part::ALL {
                if self.plans[part as usize].failures > 0 {
                    self.wake(part);
                }
            }
        }
        match command {
            WikiCommand::Focus(focused) => {
                self.focused = focused;
                if focused && let Some(id) = self.open {
                    self.look_again(id);
                }
                if focused && is_copied {
                    self.wake(Part::Changes);
                }
            }
            WikiCommand::Open(id) => {
                self.open = Some(id);
                self.wake(Part::Open);
            }
            WikiCommand::Database(id) => self.look_into(id, false),
            WikiCommand::Watch(space) => {
                self.watched = Some(space);
                self.wake(Part::Space);
            }
            WikiCommand::Now if is_copied => self.wake(Part::Changes),
            WikiCommand::Tasks if is_copied => self.wake(Part::Tasks),
            // They come with the first copy.
            WikiCommand::Now | WikiCommand::Tasks => {}
            WikiCommand::Send => self.wake(Part::Edits),
            WikiCommand::CopyAgain { .. } => self.copy_again = true,
        }
    }

    /// As if there was never a copy.
    fn start_over(&mut self) {
        self.plans = Default::default();
        self.databases.clear();
        self.extras_first.clear();
        self.no_extras.clear();
        self.texts.clear();
        self.no_text.clear();
        self.doubt.clear();
        self.comments_doubt.clear();
        self.files_doubt.clear();
        self.slides_doubt.clear();
        self.named.clear();
        self.details_round = Instant::now();
        self.texts_changed = true;
        self.wake(Part::Edits);
        self.wake(Part::Compare);
        if self.open.is_some() {
            self.wake(Part::Open);
        }
    }

    /// Does one part, and decides when it is due again. A part that doesn't work must not keep the
    /// others from running, so this only fails when all of sync has to stop.
    fn work(&mut self, part: Part) -> Result<(), Halt> {
        let plan = &mut self.plans[part as usize];
        (plan.due, plan.is_busy) = (None, true);
        let done = match part {
            Part::Edits => self.send_edits(),
            Part::Open => self.fetch_open(),
            Part::Databases => self.fetch_databases(),
            Part::Space => self.compare_watched(),
            Part::Watched => self.fetch_watched(),
            Part::Changes => self.fetch_changes(),
            Part::Compare => self.compare(None),
            Part::Names => self.fetch_names(),
            Part::Tasks => self.fetch_tasks(),
            Part::Extras => self.fetch_extras(),
            Part::Comments => self.compare_comments(),
            Part::Files => self.compare_files(),
            Part::Texts => self.fetch_texts(),
            Part::Details => self.fetch_details(),
        };
        self.plans[part as usize].is_busy = false;
        let again = match done {
            Ok(()) => {
                self.plans[part as usize].failures = 0;
                // The open page says for itself that it didn't come.
                let others = Part::ALL.iter().filter(|it| **it != Part::Open);
                if others.fold(0, |sum, it| sum + self.plans[*it as usize].failures) == 0 {
                    self.way.tell_problem(None);
                }
                self.every(part)
            }
            Err(halt @ (Halt::Stopped | Halt::Broken | Halt::Asked(Asked::SignIn))) => {
                return Err(halt);
            }
            Err(halt) => {
                let failures = &mut self.plans[part as usize].failures;
                *failures += 1;
                let failures = *failures;
                match (&halt, part, self.open) {
                    (Halt::Store(error), ..) if is_unreadable(error) => {
                        let loses_drafts = false;
                        self.way.tell(WikiEvent::Unreadable { loses_drafts });
                    }
                    (Halt::Asked(why), Part::Open, Some(id)) => {
                        self.way.tell(WikiEvent::CantOpen(id, why.clone()));
                    }
                    _ if failures == 1 => self.way.tell_problem(Some(halt.to_string())),
                    _ => {}
                }
                Some(match halt {
                    Halt::Asked(Asked::Offline) => retry(failures),
                    // It asks for fewer the next time.
                    _ if part == Part::Texts => retry(failures),
                    _ => RETRY_PART,
                })
            }
        };
        // It can be due already, by something that came in meanwhile.
        let due = &mut self.plans[part as usize].due;
        let again = again.map(|it| Instant::now() + it);
        *due = [*due, again].into_iter().flatten().min();
        Ok(())
    }

    /// How long after a part worked it is due again. `None` for one that waits for something.
    fn every(&self, part: Part) -> Option<Duration> {
        match part {
            Part::Edits => self.edits_due(),
            Part::Open | Part::Space | Part::Names => None,
            Part::Databases => self.databases_due(),
            Part::Changes if self.focused => Some(CHANGES_FOCUSED),
            Part::Changes | Part::Extras => Some(MINUTE),
            Part::Compare if self.no_access && !self.store.is_copied().unwrap_or(false) => {
                Some(HOUR)
            }
            Part::Compare | Part::Comments => Some(COMPARE_EVERY),
            Part::Tasks => Some(TASKS_EVERY),
            Part::Files | Part::Watched => Some(HOUR),
            Part::Texts => (self.texts_changed || !self.texts.is_empty()).then_some(Duration::ZERO),
            Part::Details => (!self.details.is_empty()).then_some(Duration::ZERO),
        }
    }

    /// Between two requests of something long: what someone waits for.
    pub(super) fn breathe(&mut self) -> Result<(), Halt> {
        self.take_commands()?;
        for part in [Part::Edits, Part::Open, Part::Space, Part::Changes] {
            let plan = self.plans[part as usize];
            if !plan.is_busy && plan.due.is_some_and(|it| it <= Instant::now()) {
                self.work(part)?;
            }
        }
        Ok(())
    }

    /// Sends a request, also when Atlassian wants us to wait first. So a long list doesn't start
    /// again from the beginning.
    pub(super) fn ask<T>(
        &mut self,
        call: impl Fn(&Client) -> Result<T, ApiError>,
    ) -> Result<T, Halt> {
        loop {
            self.way.check_stop()?;
            match self.way.site.ask(&call) {
                Err(Asked::SlowDown { wait }) => self.pause(wait + AFTER_JIRA)?,
                answer => return Ok(answer?),
            }
        }
    }

    pub(super) fn part(&mut self, at: &str) -> Result<Answer, Halt> {
        self.ask(|client| part(client, at))
    }

    /// A login that stops working halfway must not look like things that are gone.
    pub(super) fn check_sign_in(&mut self) -> Result<(), Halt> {
        loop {
            match self.way.site.check_sign_in() {
                Err(Asked::SlowDown { wait }) => self.pause(wait + AFTER_JIRA)?,
                answer => return Ok(answer?),
            }
        }
    }

    pub(super) fn pause(&mut self, wait: Duration) -> Result<(), Halt> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.way.next(Some(left))? {
                Some(command) => self.take(command),
                None => return Ok(()),
            }
        }
    }

    /// Stores content as Confluence gave it, and gives the ids of what differs.
    pub(super) fn put(&mut self, all: &[Content]) -> Result<Vec<u64>, Halt> {
        let mut spaces = HashMap::new();
        for it in all {
            spaces.insert(it.id, (self.store.space_of(it.id)?, it.space));
            let people = [&it.made_by, &it.owner, &it.changed_by];
            self.meet(people.into_iter().flatten());
        }
        let changed = self.store.put_content(all)?;
        if changed.is_empty() {
            return Ok(changed);
        }
        let trees: HashSet<u64> = changed
            .iter()
            .filter_map(|id| spaces.get(id))
            .flat_map(|(old, new)| old.iter().chain([new]))
            .copied()
            .collect();
        for space in trees {
            self.way.tell(WikiEvent::Tree(space));
        }
        self.way.tell(WikiEvent::Changed(changed.clone()));
        self.texts_changed = true;
        // The first round gets all of them anyway.
        if self.store.is_copied()? {
            self.wake(Part::Texts);
            for id in &changed {
                self.ask_extras(*id);
            }
        }
        Ok(changed)
    }

    /// Has the extras of a content come before the round gets there.
    pub(super) fn ask_extras(&mut self, id: u64) {
        if self.extras_first.iter().all(|it| it.0 != id) {
            self.extras_first.push_back((id, 0));
        }
    }

    /// Stores comments. The text of a page with a new one on words comes again, because its mark is
    /// in there.
    pub(super) fn put_comments(&mut self, all: &[Comment]) -> Result<(), Halt> {
        self.meet(all.iter().filter_map(|it| it.by.as_ref()));
        let pages = self.store.put_comments(all)?;
        if pages.is_empty() {
            return Ok(());
        }
        for page in pages {
            self.no_text.remove(&page);
        }
        self.texts_changed = true;
        if self.store.is_copied()? {
            self.wake(Part::Texts);
        }
        Ok(())
    }

    /// Remembers whose names to ask. Once per start, because hardly anyone gets another name.
    pub(super) fn meet<'a>(&mut self, people: impl Iterator<Item = &'a String>) {
        for id in people {
            if !self.named.contains(id) && self.unnamed.insert(id.clone()) {
                self.wake(Part::Names);
            }
        }
    }

    /// Takes content out of the copy.
    pub(in crate::wiki) fn remove(
        &mut self,
        gone: Vec<u64>,
        spaces: HashSet<u64>,
    ) -> Result<(), Halt> {
        if gone.is_empty() {
            return Ok(());
        }
        self.store.remove(&gone)?;
        for space in spaces {
            self.way.tell(WikiEvent::Tree(space));
        }
        self.way.tell(WikiEvent::Gone(gone));
        Ok(())
    }
}

/// What may go now. When that is more than a quarter, only what the time before found too.
fn agreed<T: Clone + Eq + Hash>(doubt: &mut HashSet<T>, gone: Vec<T>, all: usize) -> Vec<T> {
    let before = std::mem::take(doubt);
    if gone.len() <= FEW || gone.len() * 4 <= all {
        return gone;
    }
    *doubt = gone.iter().cloned().collect();
    gone.into_iter().filter(|it| before.contains(it)).collect()
}

/// Leaves out what only this computer has.
fn on_site(id: Option<u64>) -> Option<u64> {
    id.filter(|it| !is_new(*it))
}
