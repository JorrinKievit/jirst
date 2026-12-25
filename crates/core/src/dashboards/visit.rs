//! The part of sync that keeps the open dashboard fresh.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use chrono::Utc;
use serde_json::Value;

use super::{JIRAS, Kind, OURS, RawGadget, SetupState};
use crate::{
    api::{ApiError, Seen},
    board::{items_of, refresh::is_slow_down},
    facts::Index,
    jql::Names,
    model::RefKind,
    reports::Source,
    sync::{RETRY_PART, SyncError, SyncEvent, Syncer, or_stop},
};

const EVERY: Duration = Duration::from_secs(5 * 60);
/// Sooner than the next round, as for a board.
const RETRY_OFFLINE: Duration = Duration::from_secs(5);
/// How many requests go at the same time. Each gadget needs two.
const AT_ONCE: usize = 4;

/// Where the screen leaves the id of the dashboard it opened. The inner `None` means it closed it.
pub(crate) type DashboardSlot = Arc<Mutex<Option<Option<String>>>>;

/// What is stored with a gadget under these names, by its id. An error is only about that gadget.
#[derive(Default)]
struct Found {
    all: HashMap<(u64, &'static str), Result<Option<Value>, ApiError>>,
    /// How often dashboards were changed from here when these came in.
    seen: Option<Seen>,
}

/// What sync remembers about dashboards.
#[derive(Default)]
pub(crate) struct Dashboards {
    pub slot: DashboardSlot,
    open: Option<Visit>,
    /// Jira asked us to slow down because of the open dashboard.
    refused: bool,
    /// So in this round it comes after the rest of sync.
    pub last: bool,
}

/// The dashboard on the screen.
struct Visit {
    id: String,
    due: Instant,
    /// How often dashboards were changed from here.
    seen: Option<Seen>,
    /// What came in before Jira asked us to slow down.
    found: Found,
    /// This visit has the gadgets already, and only boards are left.
    has_gadgets: bool,
    /// The boards that it has.
    boards: BTreeSet<String>,
}

impl Dashboards {
    pub fn start_round(&mut self) {
        self.last = std::mem::take(&mut self.refused);
    }

    pub fn someone_waits(&self) -> bool {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.is_some()
    }

    #[cfg(test)]
    pub fn time_goes_by(&mut self, time: Duration) {
        if let Some(visit) = &mut self.open {
            visit.due -= time;
        }
    }
}

fn is_offline(error: &Option<SyncError>) -> bool {
    matches!(error, Some(SyncError::Api(ApiError::Offline)))
}

/// How long until the next visit.
fn again(failed: &Option<SyncError>) -> Duration {
    match failed {
        None => EVERY,
        Some(SyncError::Api(ApiError::Offline)) => RETRY_OFFLINE,
        Some(_) => RETRY_PART,
    }
}

impl Syncer {
    /// Does what is due for the open dashboard. One that Jira can't give is no error here, because
    /// the rest of sync goes on.
    pub(crate) fn visit_dashboard(&mut self) -> Result<(), SyncError> {
        if self.dashboards.last {
            return Ok(());
        }
        let slot = self.dashboards.slot.lock();
        let next = slot.unwrap_or_else(PoisonError::into_inner).take();
        if let Some(next) = next {
            self.dashboards.open = next.map(|id| Visit {
                id,
                due: Instant::now(),
                seen: None,
                found: Found::default(),
                has_gadgets: false,
                boards: BTreeSet::new(),
            });
        }
        // Out of `self` for now. After an error that stops all of sync, the rest is still due.
        let Some(mut visit) = self.dashboards.open.take() else {
            return Ok(());
        };
        let result = self.look_at_dashboard(&mut visit);
        self.dashboards.open = Some(visit);
        self.dashboards.refused = is_slow_down(&result);
        result
    }

    fn look_at_dashboard(&mut self, visit: &mut Visit) -> Result<(), SyncError> {
        let seen = self.client.seen(&[RefKind::Dashboard]);
        let is_due = visit.due <= Instant::now();
        if !is_due {
            // A gadget can be about another board now.
            if visit.seen.as_ref() != Some(&seen) {
                let failed = or_stop(self.refresh_boards_of(&visit.id, &mut visit.boards))?;
                visit.seen = Some(seen);
                if failed.is_some() {
                    visit.due = visit.due.min(Instant::now() + again(&failed));
                }
            }
            return Ok(());
        }
        let mut failed = None;
        if !visit.has_gadgets {
            failed = or_stop(self.fetch_gadgets(&visit.id, &mut visit.found))?;
            visit.found = Found::default();
            visit.has_gadgets = true;
            visit.boards.clear();
        }
        if !is_offline(&failed) {
            let error = or_stop(self.refresh_boards_of(&visit.id, &mut visit.boards))?;
            failed = match is_offline(&error) {
                true => error,
                false => failed.or(error),
            };
        }
        visit.has_gadgets = false;
        visit.seen = Some(seen);
        visit.due = Instant::now() + again(&failed);
        Ok(())
    }

    /// Fetches the gadgets of a dashboard, with what is stored with them.
    pub fn refresh_dashboard(&mut self, id: &str) -> Result<(), SyncError> {
        self.fetch_gadgets(id, &mut Found::default())
    }

    /// `found` is what an earlier try got.
    fn fetch_gadgets(&mut self, id: &str, found: &mut Found) -> Result<(), SyncError> {
        let mut failed = None;
        // Once more when someone changed a dashboard here while we asked. After that, what is here
        // stays until the next time.
        for _ in 0..2 {
            let seen = self.client.seen(&[RefKind::Dashboard]);
            if found.seen.as_ref() != Some(&seen) {
                // From before a change, such as a new setup.
                found.all.clear();
                found.seen = Some(seen.clone());
            }
            let all = match self.client.gadgets(id) {
                Err(ApiError::NotFound | ApiError::NotAllowed) => None,
                Err(error) => return Err(self.server_error(error)?.into()),
                Ok(all) => Some(all),
            };
            let all = match all {
                None => {
                    // To a dead token, nothing is there.
                    self.check_sign_in()?;
                    None
                }
                Some(all) => Some(self.with_setups(id, all, found, &mut failed)?),
            };
            let store = || match &all {
                Some(all) => self.store.save_gadgets(id, all),
                // It is gone, or someone stopped sharing it.
                None => (self.store.remove_reference(RefKind::Dashboard, id)).map(|()| true),
            };
            if let Some(changed) = self.client.unless_changed(&seen, store).transpose()? {
                if all.is_none() {
                    self.send(SyncEvent::DashboardChanged { id: None });
                }
                if changed {
                    self.send(SyncEvent::DashboardChanged {
                        id: Some(id.into()),
                    });
                }
                break;
            }
        }
        failed.map_or(Ok(()), |error: ApiError| Err(error.into()))
    }

    /// Asks what is stored with each of these gadgets that can be set up. When Jira doesn't give
    /// that for one of them, it keeps what is known, and `failed` says why.
    fn with_setups(
        &mut self,
        dashboard: &str,
        all: Vec<Value>,
        found: &mut Found,
        failed: &mut Option<ApiError>,
    ) -> Result<Vec<RawGadget>, SyncError> {
        let asks =
            |json: &&Value| matches!(Kind::of(json), Kind::Known(kind) if !kind.asks.is_empty());
        let ids = all.iter().filter(asks);
        let ids = ids.filter_map(|json| json["id"].as_u64());
        let mut questions: Vec<_> = ids.flat_map(|id| [(id, OURS), (id, JIRAS)]).collect();
        questions.retain(|it| !found.all.contains_key(it));
        // ponytail: the next four wait for the slowest of these. Requests take about as long.
        for some in questions.chunks(AT_ONCE) {
            self.check_stop()?;
            let client = &self.client;
            let ask = |(gadget, name): (u64, &str)| client.gadget_property(dashboard, gadget, name);
            let answers: Vec<_> = std::thread::scope(|scope| {
                let threads: Vec<_> = some
                    .iter()
                    .map(|it| scope.spawn(move || ask(*it)))
                    .collect();
                let answers = threads.into_iter().map(|it| it.join());
                answers
                    .map(|it| it.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
                    .collect()
            });
            let mut stop = None;
            for (question, answer) in some.iter().zip(answers) {
                match answer {
                    Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. })) => {
                        stop = Some(error);
                    }
                    // Fails without a connection, and otherwise it is only about this one.
                    Err(error) => {
                        let error = self.server_error(error)?;
                        found.all.insert(*question, Err(error));
                    }
                    answer => drop(found.all.insert(*question, answer)),
                }
            }
            // After the others, so those don't have to come again.
            if let Some(error) = stop {
                return Err(error.into());
            }
        }
        // To a dead token, nothing is stored with them. Before they leave `found`, because this can
        // be refused too.
        self.check_sign_in()?;
        let known = self.store.raw_gadgets(dashboard)?.unwrap_or_default();
        let each = all.into_iter().map(|json| {
            let id = json["id"].as_u64().unwrap_or_default();
            let mut take = |name| found.all.remove(&(id, name)).unwrap_or(Ok(None));
            match (take(OURS), take(JIRAS)) {
                (Ok(ours), Ok(jiras)) => RawGadget {
                    json,
                    ours,
                    jiras,
                    failed: false,
                },
                (Err(error), _) | (_, Err(error)) => {
                    *failed = Some(error);
                    let known = known.iter().find(|it| it.id() == Some(id));
                    RawGadget {
                        json,
                        ours: known.and_then(|it| it.ours.clone()),
                        jiras: known.and_then(|it| it.jiras.clone()),
                        failed: known.is_none_or(|it| it.failed),
                    }
                }
            }
        });
        Ok(each.collect())
    }

    /// The boards that gadgets are about, but for the ones in `done`. Otherwise only an open board
    /// is kept fresh.
    fn refresh_boards_of(
        &mut self,
        id: &str,
        done: &mut BTreeSet<String>,
    ) -> Result<(), SyncError> {
        let names = Names::load(&self.store, &self.account.account_id)?;
        let mut boards = BTreeSet::new();
        for gadget in self.store.gadgets(id, &names)?.unwrap_or_default() {
            let (SetupState::Ready { setup, .. } | SetupState::Asks { known: setup }) =
                gadget.setup;
            boards.extend(setup.board);
            if let Some(Source::Board(board)) = setup.source {
                boards.insert(board);
            }
        }
        // One that someone can't see says so in its gadget.
        boards
            .retain(|board| names.thing(RefKind::Board, board).is_some() && !done.contains(board));
        if boards.is_empty() {
            return Ok(());
        }
        let index = Index::load(&self.store)?;
        let mut failed = None;
        for board in boards {
            self.check_stop()?;
            let mut error = or_stop(self.refresh_board(&board))?;
            if error.is_none() {
                error = or_stop(self.fetch_closed_sprints(&board))?;
            }
            let settings = self.store.board_settings(&board)?;
            if let Some(settings) = settings.filter(|_| error.is_none()) {
                // With no answers, because what is here can be old.
                let none = Default::default();
                let is_local = items_of(&settings, &index, &names, &none, Utc::now()).is_ok();
                if !is_local {
                    let asked = self.ask_jira(&board, &[String::new()]);
                    if asked.is_err() {
                        // Nobody may come back for it before it is old.
                        self.boards.finished.remove(&board);
                    }
                    error = or_stop(asked)?;
                }
            }
            if is_offline(&error) {
                return Err(ApiError::Offline.into());
            }
            failed = failed.or(error);
            done.insert(board);
        }
        failed.map_or(Ok(()), Err)
    }
}
