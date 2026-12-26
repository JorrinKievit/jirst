//! The part of sync that fetches the settings of boards, and Jira's answers for the open one.

use std::{
    collections::{HashMap, HashSet},
    sync::{PoisonError, atomic::Ordering},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use super::{Answer, Backlog, BoardKind, BoardSettings, Column, CustomFilter, LimitCounts, Sprint};
use crate::{
    api::{ApiError, Seen},
    log::CLOSED_SPRINTS,
    model::{RefKind, Reference},
    sync::{OpenBoard, OpenSlot, RETRY_PART, SpaceSlot, SyncError, SyncEvent, Syncer, or_stop},
};

/// What can be changed from here. The first three are in the settings of a board.
const CHANGED_HERE: [RefKind; 5] = [
    RefKind::Sprint,
    RefKind::Filter,
    RefKind::Board,
    RefKind::Version,
    RefKind::Component,
];
const SETTINGS_EVERY: Duration = Duration::from_secs(5 * 60);
/// Nothing on a work item tells that it left the backlog of a team-managed board.
const BACKLOG_EVERY: Duration = Duration::from_secs(60);
/// How long Jira's answers stay, however much changes.
const ANSWERS_EVERY: Duration = Duration::from_secs(60);
/// How many boards without settings to fetch per round.
const BOARDS_PER_ROUND: usize = 5;
const RETRY_BOARD: Duration = Duration::from_secs(60 * 60);
/// Sooner than the next round, and not between every two pages of a long one.
const RETRY_OFFLINE: Duration = Duration::from_secs(5);

/// What sync remembers about boards.
#[derive(Default)]
pub(crate) struct Boards {
    pub slot: OpenSlot,
    /// The spaces on the screen, when that isn't a board.
    pub space: SpaceSlot,
    open: Option<Visit>,
    /// Work items or lists changed, so Jira's answers can be old.
    pub changed: bool,
    /// The boards without settings that failed, and when to try them again.
    later: HashMap<String, Instant>,
    /// What Jira answered before it asked us to slow down, by the id of the board.
    pub finished: HashMap<String, Vec<(String, Answer)>>,
    /// Jira asked us to slow down because of the open board.
    refused: bool,
    /// So in this round that board comes after the rest of sync.
    pub last: bool,
}

/// The board on the screen.
struct Visit {
    board: OpenBoard,
    /// Jirst didn't look at it before. Features can have changed since the last time.
    opened: bool,
    /// How often the lists were changed from here.
    seen: Option<Seen>,
    settings_due: Instant,
    /// The versions and components of its spaces.
    lists_due: Instant,
    /// `None` while nothing changed since Jira last answered.
    answers_due: Option<Instant>,
    /// Also ask what Jira refused before.
    ask_refused: bool,
    asked: Instant,
    /// Why the last try failed. The screen says so until both work again.
    settings_failed: Option<String>,
    answers_failed: Option<String>,
}

impl Boards {
    /// Takes over what the screen left in the slot.
    fn look(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(next) = slot.take() else { return };
        self.finished.clear();
        let now = Instant::now();
        let old = self.open.take();
        self.open = next.map(|board| match old {
            Some(mut visit) if visit.board.id == board.id && visit.board != board => {
                if visit.board.spaces != board.spaces {
                    visit.lists_due = now;
                }
                if visit.board.asks != board.asks {
                    (visit.answers_due, visit.ask_refused) = (Some(now), true);
                }
                visit.board = board;
                visit
            }
            old => {
                let old = old.filter(|old| old.board.id == board.id);
                let failed = old.map(|old| (old.settings_failed, old.answers_failed));
                let (settings_failed, answers_failed) = failed.unwrap_or_default();
                Visit {
                    settings_failed,
                    answers_failed,
                    board,
                    opened: true,
                    seen: None,
                    settings_due: now,
                    lists_due: now,
                    answers_due: Some(now),
                    ask_refused: true,
                    asked: now,
                }
            }
        });
    }

    pub fn start_round(&mut self) {
        self.last = std::mem::take(&mut self.refused);
    }

    /// Ids of the spaces on the screen.
    pub fn spaces(&self) -> Vec<String> {
        let open = self.open.as_ref();
        let of_board = open.map(|visit| visit.board.spaces.clone());
        let mut all = of_board.unwrap_or_default();
        let more = self.space.lock().unwrap_or_else(PoisonError::into_inner);
        let more: Vec<String> = more
            .iter()
            .filter(|it| !all.contains(it))
            .cloned()
            .collect();
        all.extend(more);
        all
    }

    pub fn someone_waits(&self) -> bool {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.is_some()
    }
}

fn is_offline(error: &Option<SyncError>) -> bool {
    matches!(error, Some(SyncError::Api(ApiError::Offline)))
}

pub(crate) fn is_slow_down(result: &Result<(), SyncError>) -> bool {
    matches!(result, Err(SyncError::Api(ApiError::SlowDown { .. })))
}

/// When to try again after an error that is only about this board.
fn retry(error: &Option<SyncError>) -> Instant {
    match is_offline(error) {
        true => Instant::now() + RETRY_OFFLINE,
        false => Instant::now() + RETRY_PART,
    }
}

impl Syncer {
    /// Does what is due for the open board. A board that Jira can't give is no error here,
    /// because the rest of sync goes on.
    pub(crate) fn visit_board(&mut self) -> Result<(), SyncError> {
        if self.boards.last {
            return Ok(());
        }
        self.boards.look();
        // Out of `self` for now. After an error that stops all of sync, the same things are due.
        let Some(mut visit) = self.boards.open.take() else {
            return Ok(());
        };
        let result = self.visit(&mut visit);
        self.boards.open = Some(visit);
        self.boards.refused = is_slow_down(&result);
        result
    }

    fn visit(&mut self, visit: &mut Visit) -> Result<(), SyncError> {
        // A sprint that was started here, for example, or another query of the filter.
        let seen = self.client.seen(&CHANGED_HERE);
        if let Some(before) = visit.seen.replace(seen.clone())
            && before != seen
        {
            self.boards.changed = true;
            if before[..3] != seen[..3] {
                visit.settings_due = Instant::now();
            }
        }
        if std::mem::take(&mut self.boards.changed) {
            let due = visit.asked + ANSWERS_EVERY;
            // A query that failed doesn't make the others wait longer.
            visit.answers_due = Some(visit.answers_due.map_or(due, |other| other.min(due)));
        }
        let now = Instant::now();
        // The hourly refresh brings all of them, and it waits until no other lists are left.
        if visit.lists_due <= now && self.references_due > now {
            self.fetch_lists_first(&visit.board.spaces);
            visit.lists_due = now + SETTINGS_EVERY;
        }
        let settings = visit.settings_due <= now;
        if !settings && visit.answers_due.is_none_or(|due| due > now) {
            return Ok(());
        }
        let OpenBoard { id, asks, .. } = &visit.board;
        let had_failed = visit.settings_failed.is_some() || visit.answers_failed.is_some();
        let mut error = None;
        if settings {
            let filter = self
                .store
                .board_settings(id)?
                .map(|settings| settings.filter);
            error = or_stop(self.refresh_board(id))?;
            if error.is_none() {
                // Only reports need these. When it fails, the next refresh tries again.
                or_stop(self.fetch_closed_sprints(id))?;
            }
            visit.settings_failed = error.as_ref().map(SyncError::to_string);
            let stored = self.store.board_settings(id)?;
            visit.settings_due = match stored.as_ref().map(|settings| &settings.backlog) {
                _ if error.is_some() => retry(&error),
                Some(Backlog::Items(_)) => now + BACKLOG_EVERY,
                _ => now + SETTINGS_EVERY,
            };
            // Jira answers within the filter of the board. We can't see a change to a filter
            // that isn't shared with us, so then it's asked every time.
            let new_filter = stored.map(|settings| settings.filter);
            if error.is_none() && (new_filter != filter || new_filter == Some(None)) {
                (visit.answers_due, visit.ask_refused) = (Some(now), true);
                self.boards.finished.remove(id);
            }
        }
        if is_offline(&error) {
            let later = visit.settings_due;
            visit.answers_due = visit.answers_due.map(|due| due.max(later));
        }
        let mut stop = Ok(());
        if visit.answers_due.is_some_and(|due| due <= now) {
            let mut due = asks.clone();
            if !visit.ask_refused {
                let known = self.store.board_answers(id)?;
                due.retain(|jql| !matches!(known.get(jql), Some(Answer::Refused { .. })));
            }
            let resumed = self.boards.finished.contains_key(id);
            match or_stop(self.ask_jira(id, &due)) {
                Err(error) => stop = Err(error),
                Ok(None) => {
                    // Not when nothing is asked, because someone can turn a filter off and on
                    // again without a connection.
                    if !asks.is_empty() {
                        self.store.keep_answers(id, asks)?;
                    }
                    (visit.asked, visit.answers_failed) = (Instant::now(), None);
                    // Something can have changed since the first of them came in.
                    visit.answers_due = resumed.then(|| visit.asked + ANSWERS_EVERY);
                    visit.ask_refused = false;
                    self.boards.changed = false;
                }
                Ok(failed) => {
                    visit.asked = Instant::now();
                    visit.answers_due = Some(retry(&failed));
                    visit.answers_failed = failed.as_ref().map(SyncError::to_string);
                }
            }
        }
        let id = id.clone();
        if visit.opened && !is_offline(&error) && stop.is_ok() {
            visit.opened = false;
            stop = self.fetch_features_of_board(&id, &visit.board.spaces);
        }
        let failed = visit.settings_failed.as_ref();
        if let Some(reason) = failed.or(visit.answers_failed.as_ref()) {
            // Also when only the other part was tried, because news about that takes the
            // message off the screen.
            let reason = reason.clone();
            self.send(SyncEvent::BoardFailed { id, reason });
        } else if had_failed {
            self.send(SyncEvent::BoardChanged { id });
        }
        stop
    }

    /// Fetches the settings of a board, and the sprints it shows.
    pub fn refresh_board(&mut self, id: &str) -> Result<(), SyncError> {
        let mut saved = None;
        // Once more when someone changed a sprint or filter here while we asked. After that, what
        // is here stays until the next refresh.
        for _ in 0..2 {
            let seen = self.client.seen(&CHANGED_HERE[..3]);
            let (settings, sprints) = match self.board_settings(id) {
                Err(SyncError::Api(error)) => return Err(self.server_error(error)?.into()),
                result => result?,
            };
            // A dead token also gives "not found".
            self.check_sign_in()?;
            let store = || self.store.save_board(&settings, &sprints);
            saved = self.client.unless_changed(&seen, store).transpose()?;
            if saved.is_some() {
                break;
            }
        }
        let (changed, sprints_changed) = saved.unwrap_or_default();
        if sprints_changed {
            self.send(SyncEvent::ReferencesChanged);
        }
        if changed || sprints_changed {
            self.send(SyncEvent::BoardChanged { id: id.into() });
        }
        Ok(())
    }

    /// Fetches the closed sprints of a board, unless none was closed since the last time. A site
    /// can have thousands, so only a board that someone opens gets them. Once a day anyway, because
    /// one can start and close without this seeing it.
    pub(crate) fn fetch_closed_sprints(&mut self, id: &str) -> Result<(), SyncError> {
        let settings = self.store.board_settings(id)?;
        let has_sprints = settings.is_some_and(|settings| settings.kind.has_sprints());
        let known = self.store.setting(&format!("{CLOSED_SPRINTS}{id}"))?;
        let known = known.and_then(|at| DateTime::from_timestamp_millis(at.parse().ok()?));
        if !has_sprints || known.is_some_and(|at| Utc::now() - at < TimeDelta::days(1)) {
            return Ok(());
        }
        self.check_stop()?;
        let seen = self.client.seen(&CHANGED_HERE[..1]);
        let all = match self.client.sprints_of(id, "closed") {
            Err(error) => return Err(self.server_error(error)?.into()),
            all => all?,
        };
        // A dead token also gives an empty list.
        self.check_sign_in()?;
        // One that was completed here in the meantime may be missing. The next round asks again.
        let store = || self.store.save_closed_sprints(id, &all);
        let changed = self.client.unless_changed(&seen, store).transpose()?;
        if changed == Some(true) {
            self.send(SyncEvent::ReferencesChanged);
            self.send(SyncEvent::BoardChanged { id: id.into() });
        }
        Ok(())
    }

    /// A server error looks like a lost connection, but Jira can also give one for a single
    /// board or query. This tells them apart, and fails without a connection.
    pub(crate) fn server_error(&mut self, error: ApiError) -> Result<ApiError, SyncError> {
        if !matches!(error, ApiError::Offline) {
            return Ok(error);
        }
        self.check_sign_in()?;
        Ok(ApiError::Unexpected("a server error".into()))
    }

    fn board_settings(&self, id: &str) -> Result<(BoardSettings, Vec<Reference>), SyncError> {
        let client = &self.client;
        self.check_stop()?;
        let json = client.board_configuration(id)?;
        let mut columns: Vec<Column> = list(&json["columnConfig"]["columns"], column);
        self.check_stop()?;
        let kind = match json["type"].as_str() {
            Some("kanban") => BoardKind::Kanban,
            Some("scrum") => BoardKind::Scrum,
            Some("simple") => {
                let features = client.board_features(id)?;
                let has = |name: &str| {
                    let mut features = features.iter();
                    features.any(|it| it["feature"] == name && it["state"] == "ENABLED")
                };
                BoardKind::Team {
                    sprints: has("jsw.agility.sprints"),
                    backlog: has("jsw.agility.backlog"),
                }
            }
            _ => return Err(ApiError::Unexpected("a new kind of board".into()).into()),
        };
        self.check_stop()?;
        let backlog = match kind {
            // Jira lists the backlog as the first column, also when it's off.
            BoardKind::Kanban if columns.is_empty() => Backlog::Statuses(Vec::new()),
            BoardKind::Kanban => Backlog::Statuses(columns.remove(0).statuses),
            BoardKind::Team {
                sprints: false,
                backlog: true,
            } => match client.backlog(id) {
                Ok(ids) => Backlog::Items(ids),
                Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. })) => {
                    return Err(error.into());
                }
                // Jira gives a server error for some boards that have one. When it gave the
                // backlog before, this error passes, and we keep that.
                Err(error @ ApiError::Offline) if self.has_backlog_of(id)? => {
                    return Err(error.into());
                }
                Err(_) => Backlog::Unknown,
            },
            _ => Backlog::None,
        };
        self.check_stop()?;
        let custom_filters = client.custom_filters(id)?;
        self.check_stop()?;
        let mut sprints = match kind.has_sprints() {
            true => client.sprints_of(id, "active,future")?,
            false => Vec::new(),
        };
        self.check_stop()?;
        let filter = match json["filter"]["id"].as_str() {
            None => None,
            Some(filter) => match client.filter_jql(filter) {
                Ok(jql) => Some(jql),
                // Someone else's, and not shared with us.
                Err(
                    ApiError::NotAllowed
                    | ApiError::NotFound
                    | ApiError::Refused { status: 400, .. },
                ) => None,
                Err(error) => return Err(error.into()),
            },
        };
        let settings = BoardSettings {
            id: id.into(),
            kind,
            filter,
            filter_id: json["filter"]["id"].as_str().map(String::from),
            sub_filter: text(&json["subQuery"]["query"]),
            columns,
            limits: match json["columnConfig"]["constraintType"].as_str() {
                Some("issueCount") => LimitCounts::All,
                Some("issueCountExclSubs") => LimitCounts::WithoutSubtasks,
                _ => LimitCounts::None,
            },
            custom_filters: custom_filters.iter().filter_map(custom_filter).collect(),
            sprints: sprints.iter().filter_map(sprint).collect(),
            backlog,
            rank_field: match json["ranking"]["rankCustomFieldId"].as_u64() {
                Some(id) => format!("customfield_{id}"),
                None => String::new(),
            },
            estimate: text(&json["estimation"]["field"]["fieldId"]),
        };
        if settings.kind.has_sprints() {
            sprints.extend(self.completed_sprints(&settings)?);
        }
        Ok((settings, sprints))
    }

    fn has_backlog_of(&self, id: &str) -> Result<bool, SyncError> {
        let stored = self.store.board_settings(id)?;
        Ok(stored.is_some_and(|settings| matches!(settings.backlog, Backlog::Items(_))))
    }

    /// The sprints that were on this board, and aren't active or future any more.
    fn completed_sprints(&self, settings: &BoardSettings) -> Result<Vec<Reference>, SyncError> {
        let open: HashSet<String> = ids(settings).collect();
        let before = self.store.board_settings(&settings.id)?;
        let before: HashSet<String> = before.iter().flat_map(ids).collect();
        let mut completed = Vec::new();
        for sprint in self.store.references(RefKind::Sprint)? {
            // The first is in a work item, and the second in a sprint itself.
            let board = [&sprint.json["boardId"], &sprint.json["originBoardId"]];
            let board = board.into_iter().find_map(Value::as_u64);
            let was_here = before.contains(&sprint.id);
            // A future one that someone deleted is never found, so only ask right after it left.
            let ours = match sprint.json["state"].as_str() {
                Some("active") => {
                    was_here || board.is_some_and(|board| board.to_string() == settings.id)
                }
                Some("future") => was_here,
                _ => false,
            };
            if !ours || open.contains(&sprint.id) {
                continue;
            }
            self.check_stop()?;
            match self.client.sprint(&sprint.id) {
                Ok(sprint) => completed.push(sprint),
                Err(ApiError::NotAllowed | ApiError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(completed)
    }

    /// Asks Jira each of these queries about the work items of a board. "" is all of them.
    pub(crate) fn ask_jira(&mut self, id: &str, asks: &[String]) -> Result<(), SyncError> {
        let mut answers = self.boards.finished.remove(id).unwrap_or_default();
        let result = self.ask_the_rest(id, asks, &mut answers);
        if is_slow_down(&result) && !answers.is_empty() {
            self.boards.finished.insert(id.into(), answers);
        }
        result
    }

    fn ask_the_rest(
        &mut self,
        id: &str,
        asks: &[String],
        answers: &mut Vec<(String, Answer)>,
    ) -> Result<(), SyncError> {
        if asks.is_empty() {
            return Ok(());
        }
        let mut failed = None;
        for jql in asks {
            if answers.iter().any(|(finished, _)| finished == jql) {
                continue;
            }
            let at = Utc::now();
            let answer = match self.items_of_board(id, jql) {
                Ok(ids) => Answer::Ids { ids, at },
                Err(SyncError::Api(error)) => match error {
                    ApiError::Refused {
                        status: 400 | 413 | 414,
                        ref messages,
                    } => Answer::Refused {
                        message: match messages.is_empty() {
                            true => error.to_string(),
                            false => messages.join(" "),
                        },
                    },
                    ApiError::SignIn | ApiError::SlowDown { .. } => return Err(error.into()),
                    error => {
                        failed = Some(self.server_error(error)?);
                        continue;
                    }
                },
                Err(error) => return Err(error),
            };
            answers.push((jql.clone(), answer));
        }
        // A token that stopped working gives an empty answer.
        self.check_sign_in()?;
        if !answers.is_empty() {
            self.store.save_answers(id, answers)?;
            self.send(SyncEvent::BoardChanged { id: id.into() });
        }
        failed.map_or(Ok(()), |error| Err(error.into()))
    }

    fn items_of_board(&self, id: &str, jql: &str) -> Result<Vec<u64>, SyncError> {
        let (mut all, mut seen, mut next) = (Vec::new(), HashSet::new(), None::<String>);
        loop {
            self.check_stop()?;
            let (mut page, more) = self.client.board_items(id, jql, next.as_deref())?;
            // Something can move to the next page while we read.
            page.retain(|id| seen.insert(*id));
            all.extend(page);
            next = more;
            if next.is_none() {
                break;
            }
        }
        // A quick filter only takes away from what "" gives.
        if jql.is_empty() {
            match self.client.board_epics(id) {
                Ok(epics) => all.extend(epics.into_iter().filter(|id| seen.insert(*id))),
                Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. } | ApiError::Offline)) => {
                    return Err(error.into());
                }
                // Not every board has them, and the rest is worth more than nothing.
                Err(_) => {}
            }
        }
        Ok(all)
    }

    /// Fetches the settings of a few boards that have none yet, so they open at once and
    /// offline too. A board that fails is only about that board.
    pub(crate) fn fetch_some_boards(&mut self) -> Result<(), SyncError> {
        let known = self.store.boards_with_settings()?;
        let now = Instant::now();
        let boards = &mut self.boards;
        boards.later.retain(|_, due| *due > now);
        let open = boards.open.as_ref().map(|visit| &*visit.board.id);
        let mut all = self.store.references_in_order(RefKind::Board)?;
        all.retain(|board| {
            let id = &*board.id;
            // Other kinds open in the browser.
            let space_type = board.json["location"]["projectTypeKey"].as_str();
            space_type.is_none_or(|kind| kind == "software")
                && !known.contains(id)
                && !boards.later.contains_key(id)
                && open != Some(id)
        });
        for board in all.into_iter().take(BOARDS_PER_ROUND) {
            if self.boards.someone_waits() || self.new_edit.load(Ordering::Relaxed) {
                break;
            }
            let error = or_stop(self.refresh_board(&board.id))?;
            if is_offline(&error) {
                break;
            }
            if error.is_some() {
                self.boards.later.insert(board.id, now + RETRY_BOARD);
            }
        }
        Ok(())
    }
}

fn ids(settings: &BoardSettings) -> impl Iterator<Item = String> {
    settings.sprints.iter().map(|sprint| sprint.id.to_string())
}

fn list<T>(json: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    json.as_array().into_iter().flatten().map(read).collect()
}

/// `None` for an empty one too.
fn text(json: &Value) -> Option<String> {
    json.as_str()
        .filter(|text| !text.trim().is_empty())
        .map(String::from)
}

fn column(json: &Value) -> Column {
    let limit = |name: &str| json[name].as_u64().and_then(|limit| limit.try_into().ok());
    let status = |status: &Value| status["id"].as_str().unwrap_or_default().to_string();
    Column {
        name: json["name"].as_str().unwrap_or_default().into(),
        statuses: list(&json["statuses"], status),
        min: limit("min"),
        max: limit("max"),
    }
}

fn custom_filter(json: &Value) -> Option<CustomFilter> {
    Some(CustomFilter {
        id: json["id"].as_u64()?,
        name: json["name"].as_str()?.into(),
        jql: json["jql"].as_str().unwrap_or_default().into(),
    })
}

pub(crate) fn sprint(reference: &Reference) -> Option<Sprint> {
    Sprint::of(&reference.id, &reference.name, &reference.json)
}

#[cfg(test)]
mod tests {
    use async_channel::Receiver;
    use chrono::Duration as Age;
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::{
        fake_jira::{ACCOUNT_ID, FakeJira, item},
        model::Account,
        store::{DbKey, Store},
        sync::SyncHandle,
    };

    struct Setup {
        fake: FakeJira,
        syncer: Syncer,
        events: Receiver<SyncEvent>,
        _dir: TempDir,
    }

    fn setup(items: u64) -> Setup {
        let fake = FakeJira::start();
        fake.set_items((1..=items).map(|id| item(id, Age::hours(1))).collect());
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
        Setup {
            syncer: Syncer::new(fake.client(), store, account, sender),
            fake,
            events,
            _dir: dir,
        }
    }

    fn board(id: u64, rest: &str) -> String {
        format!("/rest/agile/1.0/board/{id}/{rest}")
    }

    fn issues(id: u64, jql: &str) -> String {
        let query = if jql.is_empty() { "" } else { "?jql=" };
        format!("/rest/software/1.0/board/{id}/issue{query}{jql}")
    }

    fn found(ids: &[u64]) -> Value {
        let ids = ids.iter().map(|id| json!({"id": id.to_string()}));
        json!({"issues": ids.collect::<Vec<_>>(), "isLast": true})
    }

    fn values(all: Value) -> Value {
        json!({"isLast": true, "values": all})
    }

    fn sprint_json(id: u64, state: &str) -> Value {
        json!({"id": id, "name": format!("Sprint {id}"), "state": state, "originBoardId": 3,
            "endDate": "2027-01-07T19:59:38.000Z", "goal": "Made-up goal"})
    }

    fn version(id: &str, released: bool) -> Value {
        json!({"id": id, "name": id, "projectId": 1, "released": released})
    }

    impl Setup {
        /// A board as the test site gives it, with the statuses 1, 2 and 3.
        fn add_board(&self, id: u64, kind: &str) {
            let status = |id: u64| json!({"id": id.to_string(), "self": "x"});
            let mut configuration = json!({
                "id": id, "name": "Made up", "type": kind,
                "filter": {"id": id.to_string(), "self": "x"},
                "columnConfig": {"constraintType": "none", "columns": [
                    {"name": "To Do", "statuses": [status(1)]},
                    {"name": "Doing", "statuses": [status(2), status(3)], "min": 1, "max": 4},
                ]},
                "ranking": {"rankCustomFieldId": 10019},
            });
            if kind == "kanban" {
                let columns = configuration["columnConfig"]["columns"].as_array_mut();
                let backlog = json!({"name": "Backlog", "statuses": []});
                columns.unwrap().insert(0, backlog);
                configuration["columnConfig"]["constraintType"] = json!("issueCount");
                configuration["subQuery"] = json!({"query": "fixVersion is EMPTY"});
            }
            let custom = json!([{"id": 7, "boardId": id, "name": "Mine", "position": 0,
                "jql": "assignee = currentUser()"}]);
            let filter = json!({"id": id.to_string(), "jql": "project = AB ORDER BY Rank ASC"});
            for (path, answer) in [
                (board(id, "configuration"), configuration),
                (board(id, "quickfilter"), values(custom)),
                (format!("/rest/api/3/filter/{id}"), filter),
            ] {
                self.fake.set_answer(&path, 200, answer);
            }
        }

        fn features(&self, id: u64, sprints: bool, backlog: bool) {
            let state = |on| if on { "ENABLED" } else { "DISABLED" };
            let features = json!({"features": [
                {"feature": "jsw.agility.sprints", "state": state(sprints)},
                {"feature": "jsw.agility.backlog", "state": state(backlog)},
            ]});
            self.fake.set_answer(&board(id, "features"), 200, features);
        }

        fn active_sprints(&self, id: u64, sprints: Vec<Value>) {
            let path = board(id, "sprint");
            self.fake.set_answer(&path, 200, values(json!(sprints)));
        }

        fn open(&self, id: u64, asks: &[&str], spaces: &[&str]) {
            let open = open_board(id, asks, spaces);
            *self.syncer.boards.slot.lock().unwrap() = Some(Some(open));
        }

        /// Settings and answers are due again, as if minutes have passed.
        fn later(&mut self) {
            let visit = self.syncer.boards.open.as_mut().unwrap();
            (visit.settings_due, visit.lists_due) = (Instant::now(), Instant::now());
            visit.asked = Instant::now() - ANSWERS_EVERY;
            if let Some(due) = &mut visit.answers_due {
                *due = Instant::now();
            }
        }

        fn settings(&self, id: u64) -> Option<BoardSettings> {
            self.syncer.store.board_settings(&id.to_string()).unwrap()
        }

        fn answer(&self, id: u64, jql: &str) -> Option<Answer> {
            let answers = self.syncer.store.board_answers(&id.to_string()).unwrap();
            answers.get(jql).cloned()
        }

        fn ids(&self, id: u64, jql: &str) -> Vec<u64> {
            match self.answer(id, jql) {
                Some(Answer::Ids { ids, .. }) => ids,
                _ => panic!("no ids for {jql}"),
            }
        }

        fn count(&self, path: &str) -> usize {
            let mut requests = self.fake.requests();
            // The settings of the site, not of a board.
            requests.retain(|line| !line.ends_with("/rest/api/3/configuration"));
            requests.iter().filter(|line| line.contains(path)).count()
        }

        /// The events about boards since the last time.
        fn events(&self) -> Vec<String> {
            let events = std::iter::from_fn(|| self.events.try_recv().ok());
            let about = events.filter_map(|event| match event {
                SyncEvent::BoardChanged { id } => Some(format!("{id} changed")),
                SyncEvent::BoardFailed { id, .. } => Some(format!("{id} failed")),
                _ => None,
            });
            about.collect()
        }
    }

    fn open_board(id: u64, asks: &[&str], spaces: &[&str]) -> OpenBoard {
        let list = |all: &[&str]| all.iter().map(|one| one.to_string()).collect();
        OpenBoard {
            id: id.to_string(),
            asks: list(asks),
            spaces: list(spaces),
        }
    }

    fn is_offline_error(result: Result<(), SyncError>) -> bool {
        matches!(result, Err(SyncError::Api(ApiError::Offline)))
    }

    #[test]
    fn reads_settings_of_each_kind() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.syncer.refresh_board("2").unwrap();
        let settings = s.settings(2).unwrap();
        assert_eq!(settings.kind, BoardKind::Kanban);
        assert!(settings.backlog == Backlog::Statuses(vec![]));
        assert_eq!(settings.limits, LimitCounts::All);
        assert_eq!(settings.sub_filter.as_deref(), Some("fixVersion is EMPTY"));
        assert_eq!(settings.rank_field, "customfield_10019");
        let filter = settings.filter.as_deref();
        assert_eq!(filter, Some("project = AB ORDER BY Rank ASC"));
        let columns: Vec<_> = settings.columns.iter().map(|it| &*it.name).collect();
        assert_eq!(columns, ["To Do", "Doing"]);
        let doing = &settings.columns[1];
        assert_eq!(doing.statuses, ["2", "3"]);
        assert_eq!((doing.min, doing.max), (Some(1), Some(4)));
        let custom = &settings.custom_filters[0];
        assert_eq!((custom.id, &*custom.name), (7, "Mine"));
        assert_eq!(custom.jql, "assignee = currentUser()");
        assert_eq!(s.count("/sprint") + s.count("/features"), 0);
        // With its backlog on, that column has statuses.
        let status = |id: &str| json!({"id": id});
        let configuration = json!({"id": 2, "type": "kanban", "columnConfig": {"columns": [
            {"name": "Backlog", "statuses": [status("8"), status("9")]},
            {"name": "To Do", "statuses": [status("1")]},
        ]}});
        let path = board(2, "configuration");
        s.fake.set_answer(&path, 200, configuration);
        s.syncer.refresh_board("2").unwrap();
        let settings = s.settings(2).unwrap();
        assert!(settings.backlog == Backlog::Statuses(vec!["8".into(), "9".into()]));
        assert_eq!(settings.columns.len(), 1);
        assert_eq!(settings.columns[0].name, "To Do");

        s.add_board(3, "scrum");
        s.active_sprints(3, vec![sprint_json(6, "active")]);
        s.syncer.refresh_board("3").unwrap();
        let settings = s.settings(3).unwrap();
        assert_eq!(settings.kind, BoardKind::Scrum);
        assert!(settings.backlog == Backlog::None && settings.sub_filter.is_none());
        assert_eq!(settings.limits, LimitCounts::None);
        let sprint = &settings.sprints[0];
        assert_eq!((sprint.id, &*sprint.name), (6, "Sprint 6"));
        assert_eq!(sprint.goal.as_deref(), Some("Made-up goal"));
        assert_eq!(sprint.end, Some("2027-01-07T19:59:38Z".parse().unwrap()));
        assert_eq!(s.syncer.store.references(RefKind::Sprint).unwrap().len(), 1);

        s.add_board(4, "simple");
        for (sprints, backlog) in [(true, true), (false, false)] {
            s.features(4, sprints, backlog);
            s.active_sprints(4, vec![]);
            s.syncer.refresh_board("4").unwrap();
            let settings = s.settings(4).unwrap();
            assert_eq!(settings.kind, BoardKind::Team { sprints, backlog });
            assert!(settings.backlog == Backlog::None);
            assert_eq!(settings.columns.len(), 2);
        }
        assert_eq!(s.count("/board/4/sprint"), 1);
        assert_eq!(s.count("/backlog"), 0);
    }

    #[test]
    fn team_backlog() {
        let mut s = setup(0);
        s.add_board(5, "simple");
        s.features(5, false, true);
        let path = board(5, "backlog");
        let ids = json!({"total": 2, "issues": [{"id": "10"}, {"id": "12"}]});
        s.fake.set_answer(&path, 200, ids);
        s.open(5, &[], &[]);
        s.syncer.visit_board().unwrap();
        assert!(s.settings(5).unwrap().backlog == Backlog::Items(vec![10, 12]));
        let due = s.syncer.boards.open.as_ref().unwrap().settings_due;
        assert!(due <= Instant::now() + BACKLOG_EVERY);

        // A server error that passes doesn't put the backlog on the board.
        s.fake.set_answer(&path, 500, json!({}));
        s.later();
        s.syncer.visit_board().unwrap();
        assert!(s.settings(5).unwrap().backlog == Backlog::Items(vec![10, 12]));
        assert_eq!(s.events(), ["5 changed", "5 failed"]);

        // What the test site really does, every time.
        s.add_board(6, "simple");
        s.features(6, false, true);
        s.fake.set_answer(&board(6, "backlog"), 500, json!({}));
        s.syncer.refresh_board("6").unwrap();
        assert!(s.settings(6).unwrap().backlog == Backlog::Unknown);
    }

    #[test]
    fn filter_of_someone_else() {
        for status in [400, 403, 404] {
            let mut s = setup(0);
            s.add_board(2, "kanban");
            s.fake.set_answer("/rest/api/3/filter/2", status, json!({}));
            // The second page has one from the first, because something moved.
            let first = json!({"issues": [{"id": "3"}, {"id": "1"}], "nextPageToken": "x"});
            s.fake.set_answer(&issues(2, ""), 200, first);
            s.syncer.refresh_board("2").unwrap();
            assert!(s.settings(2).unwrap().filter.is_none());
            let fake = s.fake.clone();
            s.fake.before_answer(2, move |_| {
                fake.set_answer(&issues(2, ""), 200, found(&[1, 2]));
            });
            s.syncer.ask_jira("2", &["".into()]).unwrap();
            assert_eq!(s.ids(2, ""), [3, 1, 2]);
        }
    }

    #[test]
    fn local_board_asks_nothing() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.open(2, &[], &["1"]);
        s.syncer.round().unwrap();
        assert!(s.settings(2).is_some());
        assert_eq!(s.count("/issue "), 0);
        assert_eq!(s.count("/software/"), 0);
    }

    #[test]
    fn asks_custom_filters_within_the_board() {
        let mut s = setup(0);
        s.fake
            .set_answer(&issues(2, "summary ~ x"), 200, found(&[4]));
        s.syncer.ask_jira("2", &["summary ~ x".into()]).unwrap();
        assert_eq!(s.ids(2, "summary ~ x"), [4]);
        let asked =
            "GET /rest/software/1.0/board/2/issue fields=id jql=summary ~ x maxResults=5000";
        assert_eq!(s.fake.requests()[0], asked);
        assert_eq!(s.events(), ["2 changed"]);
    }

    #[test]
    fn opens_during_the_first_copy() {
        let mut s = setup(250);
        s.add_board(2, "kanban");
        let slot = s.syncer.boards.slot.clone();
        s.fake.before_page(2, move |_| {
            *slot.lock().unwrap() = Some(Some(open_board(2, &[], &[])));
        });
        s.syncer.first_copy(Utc::now).unwrap();
        let requests = s.fake.requests();
        let pages = requests.iter().enumerate();
        let mut pages = pages.filter(|(_, line)| line.contains("search/jql"));
        let third = pages.nth(2).unwrap().0;
        let asked = requests
            .iter()
            .position(|line| line.contains("/board/2/configuration"));
        assert!(asked.unwrap() < third);
        assert_eq!(s.events(), ["2 changed"]);
    }

    #[test]
    fn open_board_stays_fresh() {
        let mut s = setup(0);
        s.add_board(3, "scrum");
        s.active_sprints(3, vec![]);
        s.fake
            .set_references(RefKind::Version, vec![version("10", false)]);
        s.open(3, &[], &["1"]);
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["3 changed"]);
        s.fake.forget_requests();
        s.syncer.round().unwrap();
        assert_eq!(s.count("/board/3/"), 0, "not again right away");
        let due = s.syncer.boards.open.as_ref().unwrap().settings_due;
        assert!(due <= Instant::now() + Duration::from_secs(5 * 60));
        s.later();
        s.syncer.round().unwrap();
        assert_eq!(s.count("/board/3/configuration"), 1);
        assert_eq!(s.events(), Vec::<String>::new());

        s.fake
            .set_references(RefKind::Version, vec![version("10", true)]);
        s.later();
        s.syncer.round().unwrap();
        let versions = s.syncer.store.references(RefKind::Version).unwrap();
        assert_eq!(versions[0].json["released"], true);
        let all: Vec<_> = std::iter::from_fn(|| s.events.try_recv().ok()).collect();
        assert!(all.contains(&SyncEvent::ReferencesChanged));

        s.active_sprints(3, vec![sprint_json(6, "active")]);
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(s.settings(3).unwrap().sprints.len(), 1);
        let all: Vec<_> = std::iter::from_fn(|| s.events.try_recv().ok()).collect();
        let changed = SyncEvent::BoardChanged { id: "3".into() };
        assert_eq!(all, [SyncEvent::ReferencesChanged, changed]);
    }

    #[test]
    fn completed_sprint_is_closed() {
        let mut s = setup(0);
        s.add_board(3, "scrum");
        // Sprint 8 was made on another board, and has work items of this one.
        let mut other = sprint_json(8, "active");
        other["originBoardId"] = json!(4);
        s.active_sprints(3, vec![sprint_json(6, "active"), other.clone()]);
        s.syncer.refresh_board("3").unwrap();
        other["state"] = json!("closed");
        s.fake.set_references(
            RefKind::Sprint,
            vec![sprint_json(6, "closed"), other, sprint_json(7, "active")],
        );
        s.active_sprints(3, vec![sprint_json(7, "active")]);
        s.syncer.refresh_board("3").unwrap();
        let sprints = s.syncer.store.references(RefKind::Sprint).unwrap();
        let states = sprints.iter().map(|it| it.json["state"].as_str().unwrap());
        assert_eq!(states.collect::<Vec<_>>(), ["closed", "active", "closed"]);
        s.fake.forget_requests();
        s.syncer.refresh_board("3").unwrap();
        assert_eq!(s.count("/1.0/sprint/"), 0);
    }

    #[test]
    fn closed_sprints_of_a_board() {
        let mut s = setup(0);
        s.add_board(3, "scrum");
        s.active_sprints(3, vec![sprint_json(6, "active")]);
        let closed = |id: u64, day: u64| {
            let mut sprint = sprint_json(id, "closed");
            sprint["completeDate"] = json!(format!("2026-11-{day}T10:00:00.000Z"));
            sprint
        };
        let path = format!("{}?state=closed", board(3, "sprint"));
        s.fake
            .set_answer(&path, 200, values(json!([closed(5, 20), closed(4, 10)])));
        let asked = |s: &Setup| s.count("state=closed");
        // Only for a board that someone opens.
        s.syncer.refresh_board("3").unwrap();
        assert_eq!(asked(&s), 0);
        s.open(3, &[], &[]);
        s.syncer.visit_board().unwrap();
        let ids = |s: &Setup, board: &str| -> Vec<u64> {
            let all = s.syncer.store.closed_sprints(board).unwrap();
            all.iter().map(|sprint| sprint.id).collect()
        };
        assert_eq!((asked(&s), ids(&s, "3")), (1, vec![4, 5]));
        assert_eq!(ids(&s, "4"), Vec::<u64>::new());
        let first = s.syncer.store.closed_sprints("3").unwrap().remove(0);
        assert_eq!(first.completed, "2026-11-10T10:00:00Z".parse().ok());
        assert!(!first.active);
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(asked(&s), 1);

        // A sprint that closes, and Jira can't give them the first time.
        s.active_sprints(3, vec![]);
        s.fake.set_references(RefKind::Sprint, vec![closed(6, 25)]);
        s.fake.set_answer(&path, 400, json!({}));
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!((asked(&s), ids(&s, "3")), (2, vec![4, 5]));
        let all = json!([closed(5, 20), closed(4, 10), closed(6, 25)]);
        s.fake.set_answer(&path, 200, values(all));
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!((asked(&s), ids(&s, "3")), (3, vec![4, 5, 6]));
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(asked(&s), 3);

        // One that was still in the future, and closed before this looked again.
        s.active_sprints(3, vec![sprint_json(7, "future")]);
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(asked(&s), 3);
        s.active_sprints(3, vec![]);
        s.fake
            .set_references(RefKind::Sprint, vec![closed(6, 25), closed(7, 26)]);
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(asked(&s), 4);
        // Once a day in any case.
        let yesterday = (Utc::now() - TimeDelta::hours(25)).timestamp_millis();
        let setting = format!("{CLOSED_SPRINTS}3");
        s.syncer
            .store
            .set_setting(&setting, &yesterday.to_string())
            .unwrap();
        s.later();
        s.syncer.visit_board().unwrap();
        assert_eq!(asked(&s), 5);
    }

    #[test]
    fn refresh_brings_sprints() {
        let mut s = setup(0);
        s.add_board(3, "scrum");
        let mut next = sprint_json(7, "future");
        next["startDate"] = json!("2027-01-08T09:00:00.000Z");
        next["originBoardId"] = json!(4);
        // No work item has these.
        s.active_sprints(
            3,
            vec![sprint_json(6, "active"), next, sprint_json(8, "future")],
        );
        s.syncer.refresh_board("3").unwrap();
        assert_eq!(
            s.count("/board/3/sprint maxResults=50 startAt=0 state=active,future"),
            1
        );
        let settings = s.settings(3).unwrap();
        let all = settings.sprints.iter();
        let all: Vec<_> = all.map(|it| (it.id, it.active, it.board)).collect();
        assert_eq!(all, [(6, true, 3), (7, false, 4), (8, false, 3)]);
        let start = "2027-01-08T09:00:00Z".parse().unwrap();
        assert_eq!(settings.sprints[1].start, Some(start));
        let active: Vec<_> = settings.active_sprints().map(|it| it.id).collect();
        assert_eq!(active, [6]);

        // One was started and completed since the last time, and one was deleted.
        s.fake
            .set_references(RefKind::Sprint, vec![sprint_json(7, "closed")]);
        s.active_sprints(3, vec![sprint_json(6, "active")]);
        s.syncer.refresh_board("3").unwrap();
        assert_eq!(s.settings(3).unwrap().sprints.len(), 1);
        let sprints = s.syncer.store.references(RefKind::Sprint).unwrap();
        let states = sprints.iter().map(|it| it.json["state"].as_str().unwrap());
        assert_eq!(states.collect::<Vec<_>>(), ["active", "closed", "future"]);
        s.fake.forget_requests();
        s.syncer.refresh_board("3").unwrap();
        assert_eq!(s.count("/1.0/sprint/"), 0, "not again for the deleted one");
    }

    #[test]
    fn one_bad_query() {
        let mut s = setup(1);
        s.add_board(2, "kanban");
        s.syncer.round().unwrap();
        s.fake.forget_requests();
        let refusal = json!({"errorMessages": ["Field 'foo' does not exist"], "errors": {}});
        s.fake.set_answer(&issues(2, "foo = 1"), 400, refusal);
        s.fake
            .set_answer(&issues(2, "summary ~ x"), 200, found(&[4]));
        s.open(2, &["foo = 1", "summary ~ x"], &[]);
        s.syncer.round().unwrap();
        let message = "Field 'foo' does not exist".into();
        assert!(s.answer(2, "foo = 1") == Some(Answer::Refused { message }));
        assert_eq!(s.ids(2, "summary ~ x"), [4]);
        assert_eq!(s.count("search/jql"), 1);
        let asked = |s: &Setup| (s.count("jql=foo"), s.count("jql=summary"));
        assert_eq!(asked(&s), (1, 1));

        // Nothing changed. Then something does, but not a minute later.
        s.syncer.round().unwrap();
        s.fake.put_item(item(2, Age::zero()));
        s.syncer.round().unwrap();
        s.syncer.round().unwrap();
        assert_eq!(asked(&s), (1, 1));
        s.later();
        s.syncer.round().unwrap();
        assert_eq!(asked(&s), (1, 2));

        s.open(2, &["foo = 1"], &[]);
        s.syncer.round().unwrap();
        assert_eq!(asked(&s), (2, 2));
        assert!(s.answer(2, "summary ~ x").is_none());
        s.open(2, &["foo = 1"], &[]);
        s.syncer.round().unwrap();
        assert_eq!(asked(&s), (3, 2));
    }

    #[test]
    fn bad_board_during_the_first_copy() {
        std::thread::scope(|scope| {
            for status in [400, 403, 404, 500] {
                for known in [false, true] {
                    scope.spawn(move || {
                        let mut s = setup(250);
                        s.add_board(2, "kanban");
                        if known {
                            s.syncer.refresh_board("2").unwrap();
                            s.events();
                        }
                        s.fake
                            .set_answer(&board(2, "configuration"), status, json!({}));
                        let slot = s.syncer.boards.slot.clone();
                        s.fake.before_page(1, move |_| {
                            *slot.lock().unwrap() = Some(Some(open_board(2, &[], &[])));
                        });
                        s.fake.forget_requests();
                        s.syncer.first_copy(Utc::now).unwrap();
                        assert_eq!(s.syncer.store.work_item_count().unwrap(), 250);
                        assert_eq!(s.events(), ["2 failed"], "{status}");
                        assert_eq!(s.count("/configuration"), 1);
                        assert_eq!(s.settings(2).is_some(), known);
                    });
                }
            }
        });
    }

    #[test]
    fn board_that_works_again_always_says_so() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.open(2, &[], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 changed"]);
        s.fake.set_answer(&board(2, "quickfilter"), 403, json!({}));
        s.later();
        s.syncer.round().unwrap();
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 failed"]);
        // Someone presses "Try again".
        s.open(2, &[], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 failed"]);
        s.add_board(2, "kanban");
        s.open(2, &[], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 changed"]);

        // Without a connection it's tried again in the next round, which is seconds later.
        s.fake.set_answer(&board(2, "quickfilter"), 503, json!({}));
        s.fake.set_answer("/rest/api/3/myself", 503, json!({}));
        s.later();
        s.syncer.visit_board().unwrap();
        s.syncer.visit_board().unwrap();
        assert_eq!(s.events(), ["2 failed"]);
        let visit = s.syncer.boards.open.as_mut().unwrap();
        assert!(visit.settings_due <= Instant::now() + Duration::from_secs(5));
        visit.settings_due = Instant::now();
        s.fake.clear_answer("/rest/api/3/myself");
        s.add_board(2, "kanban");
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 changed"]);
    }

    #[test]
    fn server_error_on_the_settings_leaves_the_answers_alone() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.syncer.round().unwrap();
        s.events();
        s.fake.set_answer(&board(2, "quickfilter"), 500, json!({}));
        s.fake.set_answer(&issues(2, "a"), 200, found(&[1]));
        s.open(2, &["a"], &[]);
        s.fake.forget_requests();
        for _ in 0..3 {
            s.syncer.round().unwrap();
        }
        assert_eq!(s.ids(2, "a"), [1]);
        assert_eq!((s.count("/quickfilter"), s.count("jql=a")), (1, 1));
        let visit = s.syncer.boards.open.as_ref().unwrap();
        assert!(visit.settings_due > Instant::now() + RETRY_PART / 2);
        assert_eq!(s.events(), ["2 changed", "2 failed"]);
    }

    #[test]
    fn slow_board_lets_the_rest_go_first() {
        let mut s = setup(1);
        s.add_board(2, "kanban");
        s.syncer.next_round().unwrap();
        s.fake.set_answer(&issues(2, "a"), 200, found(&[1]));
        s.fake.set_answer(&issues(2, "b"), 429, json!({}));
        s.open(2, &["a", "b"], &[]);
        s.fake.put_item(item(5, chrono::Duration::zero()));
        s.fake.forget_requests();
        assert!(s.syncer.next_round().is_err());
        assert_eq!(s.count("search/jql"), 0);
        assert!(s.syncer.next_round().is_err());
        assert_eq!(s.syncer.store.work_item_count().unwrap(), 2);
        assert_eq!((s.count("jql=a"), s.count("jql=b")), (1, 2));
        // When the rest is refused, the board comes first again.
        s.fake.before_page(1, |fake| fake.fail_next(429, &[]));
        assert!(s.syncer.next_round().is_err());
        assert_eq!(s.count("jql=b"), 2);
        s.fake.set_answer(&issues(2, "b"), 200, found(&[5]));
        s.syncer.next_round().unwrap();
        assert_eq!((s.ids(2, "a"), s.ids(2, "b")), (vec![1], vec![5]));
        assert_eq!((s.count("jql=a"), s.count("jql=b")), (1, 3));
        // The first answer is from before the change.
        let visit = s.syncer.boards.open.as_ref().unwrap();
        assert!(visit.answers_due.is_some());
    }

    #[test]
    fn answers_stay_with_their_board() {
        let mut s = setup(1);
        s.fake.set_answer(&issues(2, "a"), 200, found(&[1]));
        s.fake.set_answer(&issues(2, "b"), 429, json!({}));
        s.fake.set_answer(&issues(3, "a"), 200, found(&[]));
        let asks = ["a".to_string(), "b".into()];
        assert!(s.syncer.ask_jira("2", &asks).is_err());
        s.syncer.client.forget_wait();
        // A dashboard with a gadget about another board.
        s.syncer.ask_jira("3", &asks[..1]).unwrap();
        assert_eq!(s.ids(3, "a"), [0; 0]);
        s.fake.set_answer(&issues(2, "b"), 200, found(&[1]));
        s.syncer.ask_jira("2", &asks).unwrap();
        // Once for each board.
        assert_eq!((s.ids(2, "a"), s.count("jql=a")), (vec![1], 2));
    }

    #[test]
    fn slow_board_doesnt_stop_the_first_copy() {
        let mut s = setup(250);
        s.add_board(2, "kanban");
        s.fake.set_answer(&issues(2, "a"), 429, json!({}));
        s.open(2, &["a"], &[]);
        for copied in [0, 250] {
            assert!(s.syncer.next_round().is_err());
            assert_eq!(s.syncer.store.work_item_count().unwrap(), copied);
        }
    }

    #[test]
    fn answers_of_an_old_filter_are_gone() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&issues(2, ""), 200, found(&[1]));
        s.open(2, &[""], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.ids(2, ""), [1]);
        let filter = json!({"jql": "summary ~ other"});
        s.fake.set_answer("/rest/api/3/filter/2", 200, filter);
        s.fake.set_answer(&issues(2, ""), 429, json!({}));
        s.later();
        assert!(s.syncer.visit_board().is_err());
        assert!(s.answer(2, "").is_none());
    }

    #[test]
    fn failing_query_leaves_the_others_alone() {
        for status in [403, 500] {
            let mut s = setup(0);
            s.add_board(2, "kanban");
            s.syncer.round().unwrap();
            for (jql, status) in [("a", 200), ("b", status), ("c", 200)] {
                s.fake.set_answer(&issues(2, jql), status, found(&[1]));
            }
            s.open(2, &["a", "b", "c"], &[]);
            s.syncer.round().unwrap();
            assert_eq!(s.ids(2, "a"), [1]);
            assert_eq!(s.ids(2, "c"), [1]);
            assert!(s.answer(2, "b").is_none());
            assert_eq!(s.events().last().unwrap(), "2 failed");
            s.syncer.round().unwrap();
            s.syncer.round().unwrap();
            assert_eq!(s.count("jql=a"), 1, "{status}");
            assert_eq!(s.events(), Vec::<String>::new());
        }
    }

    #[test]
    fn new_filter_needs_new_answers() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&issues(2, ""), 200, found(&[1]));
        s.open(2, &[""], &[]);
        s.syncer.round().unwrap();
        // The first round brought lists. That makes them due once more.
        s.later();
        s.syncer.round().unwrap();
        let asked = s.count("/software/");
        s.later();
        s.syncer.round().unwrap();
        assert_eq!(s.count("/software/"), asked, "nothing changed");

        let filter = json!({"jql": "summary ~ other"});
        s.fake.set_answer("/rest/api/3/filter/2", 200, filter);
        s.fake.set_answer(&issues(2, ""), 200, found(&[2]));
        s.later();
        s.syncer.round().unwrap();
        assert_eq!(s.ids(2, ""), [2]);

        // We can't see whether this one changes.
        s.fake.set_answer("/rest/api/3/filter/2", 403, json!({}));
        for ids in [[3], [4]] {
            s.fake.set_answer(&issues(2, ""), 200, found(&ids));
            s.later();
            s.syncer.round().unwrap();
            assert_eq!(s.ids(2, ""), ids);
        }
    }

    #[test]
    fn lists_of_many_spaces_dont_hold_up_sync() {
        let mut s = setup(1);
        s.add_board(2, "kanban");
        s.syncer.next_round().unwrap();
        assert!(s.syncer.references_due > Instant::now());
        let spaces: Vec<_> = (1..=100).map(|id| id.to_string()).collect();
        let spaces: Vec<_> = spaces.iter().map(|id| &**id).collect();
        s.open(2, &[], &spaces);
        s.fake.forget_requests();
        s.syncer.next_round().unwrap();
        let lists = |s: &Setup| s.count("/version") + s.count("/components");
        assert_eq!((lists(&s), s.count("search/jql")), (40, 1));
        s.fake
            .before_references(RefKind::Version, |fake| fake.fail_next(429, &[]));
        assert!(s.syncer.next_round().is_err());
        assert_eq!(s.count("search/jql"), 2);
        for _ in 0..4 {
            s.syncer.next_round().unwrap();
        }
        // Everything once, and once more what Jira refused.
        assert_eq!(lists(&s), 201);
    }

    #[test]
    fn last_answer_stays_without_a_connection() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&issues(2, "a"), 200, found(&[1]));
        s.open(2, &["a"], &[]);
        s.syncer.round().unwrap();
        for jql in ["a", "b"] {
            s.fake.set_answer(&issues(2, jql), 503, json!({}));
        }
        for asks in [&[][..], &["b"], &["a"]] {
            s.open(2, asks, &[]);
            s.syncer.round().unwrap();
            assert_eq!(s.ids(2, "a"), [1]);
        }
    }

    #[test]
    fn failure_is_told_while_jira_asks_to_wait() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&board(2, "quickfilter"), 403, json!({}));
        s.fake.set_answer(&issues(2, "a"), 429, json!({}));
        s.open(2, &["a"], &[]);
        assert!(s.syncer.visit_board().is_err());
        assert_eq!(s.events(), ["2 failed"]);
    }

    #[test]
    fn answers_dont_hide_that_the_settings_failed() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&board(2, "quickfilter"), 403, json!({}));
        s.fake.set_answer(&issues(2, ""), 403, json!({}));
        s.open(2, &[""], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 failed"]);
        // Only the answers are due again.
        s.fake.set_answer(&issues(2, ""), 200, found(&[1]));
        let visit = s.syncer.boards.open.as_mut().unwrap();
        assert!(visit.settings_due > Instant::now() + Duration::from_secs(4 * 60));
        visit.answers_due = Some(Instant::now());
        s.syncer.round().unwrap();
        assert_eq!(s.events(), ["2 changed", "2 failed"]);
    }

    #[test]
    fn waits_with_the_rest() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.syncer.next_round().unwrap();
        s.fake.forget_requests();
        s.fake.set_answer(&issues(2, "summary ~ x"), 429, json!({}));
        s.open(2, &["summary ~ x"], &[]);
        assert!(matches!(
            s.syncer.next_round(),
            Err(SyncError::Api(ApiError::SlowDown { .. }))
        ));
        assert_eq!(s.count("search/jql"), 0, "the rest waits too");
        s.fake
            .set_answer(&issues(2, "summary ~ x"), 200, found(&[1]));
        s.syncer.next_round().unwrap();
        assert_eq!(s.ids(2, "summary ~ x"), [1]);

        s.fake.fail_next(429, &[("Retry-After", "60")]);
        let sync = SyncHandle::start(s.syncer);
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match s.events.try_recv() {
                Ok(SyncEvent::Waiting { .. }) => break,
                _ => assert!(Instant::now() < end, "it doesn't wait"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let requests = s.fake.requests().len();
        sync.open_board(Some(open_board(3, &[], &[])));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.fake.requests().len(), requests);
        sync.stop();
    }

    #[test]
    fn opening_wakes_sync() {
        let s = setup(0);
        s.add_board(2, "kanban");
        let wait_for = |wanted: &dyn Fn(&SyncEvent) -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !s.events.try_recv().is_ok_and(|event| wanted(&event)) {
                assert!(Instant::now() < end, "the event didn't come");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let sync = SyncHandle::start(s.syncer);
        wait_for(&|event| matches!(event, SyncEvent::Synced { .. }));
        sync.open_board(Some(open_board(2, &[], &[])));
        wait_for(&|event| matches!(event, SyncEvent::BoardChanged { .. }));
        sync.stop();
    }

    #[test]
    fn epics_of_a_board() {
        let mut s = setup(3);
        s.add_board(2, "scrum");
        s.fake.set_answer(&issues(2, ""), 200, found(&[1, 2]));
        let epics = board(2, "epic");
        let all = json!([{"id": 3, "key": "AB-3"}, {"id": 1, "key": "AB-1"}]);
        s.fake.set_answer(&epics, 200, values(all));
        s.open(2, &[""], &[]);
        s.syncer.round().unwrap();
        assert_eq!(s.ids(2, ""), [1, 2, 3]);
    }

    #[test]
    fn closed_board_is_left_alone() {
        let mut s = setup(1);
        s.add_board(2, "kanban");
        s.fake
            .set_answer(&issues(2, "summary ~ x"), 200, found(&[1]));
        s.open(2, &["summary ~ x"], &[]);
        s.syncer.round().unwrap();
        s.later();
        s.fake.forget_requests();
        *s.syncer.boards.slot.lock().unwrap() = Some(None);
        s.fake.put_item(item(2, Age::zero()));
        s.syncer.round().unwrap();
        s.syncer.round().unwrap();
        assert_eq!(s.count("/board/"), 0);
        // What is stored stays for the next time.
        assert_eq!(s.ids(2, "summary ~ x"), [1]);
    }

    #[test]
    fn failure_keeps_the_old_settings() {
        let mut s = setup(0);
        s.add_board(3, "scrum");
        s.active_sprints(3, vec![]);
        s.syncer.refresh_board("3").unwrap();
        let before = s.settings(3);
        s.events();
        s.active_sprints(3, vec![sprint_json(6, "active")]);
        s.fake.set_answer("/rest/api/3/filter/3", 503, json!({}));
        s.fake.set_answer("/rest/api/3/myself", 503, json!({}));
        assert!(is_offline_error(s.syncer.refresh_board("3")));
        assert!(s.settings(3) == before);
        assert_eq!(s.syncer.store.references(RefKind::Sprint).unwrap(), []);
        assert_eq!(s.events(), Vec::<String>::new());
    }

    #[test]
    fn dead_token_keeps_answers() {
        let mut s = setup(0);
        s.add_board(2, "kanban");
        s.fake.set_answer(&issues(2, ""), 200, found(&[1]));
        s.syncer.refresh_board("2").unwrap();
        s.syncer.ask_jira("2", &["".into()]).unwrap();
        s.fake.answer_as_anonymous(true);
        for result in [
            s.syncer.ask_jira("2", &["".into()]),
            s.syncer.refresh_board("2"),
        ] {
            assert!(matches!(result, Err(SyncError::Api(ApiError::SignIn))));
        }
        assert_eq!(s.ids(2, ""), [1]);
        assert!(s.settings(2).unwrap().filter.is_some());
    }

    #[test]
    fn settings_come_in_by_themselves() {
        let mut s = setup(0);
        let listed = |id: u64, kind: &str| {
            let location = json!({"projectId": 1, "projectTypeKey": kind});
            json!({"id": id, "name": format!("Board {id}"), "location": location})
        };
        let mut boards: Vec<_> = (1..=8).map(|id| listed(id, "software")).collect();
        boards[1] = listed(2, "business");
        boards[2]["location"] = Value::Null;
        s.fake.set_references(RefKind::Board, boards);
        for id in [1, 3, 5, 6, 7, 8] {
            s.add_board(id, "kanban");
        }
        // Board 4 isn't there.
        s.syncer.round().unwrap();
        let stored = |s: &Setup| {
            let ids = (1..=8).filter(|id| s.settings(*id).is_some());
            ids.collect::<Vec<_>>()
        };
        assert_eq!(stored(&s), [1, 3, 5, 6]);
        s.syncer.round().unwrap();
        assert_eq!(stored(&s), [1, 3, 5, 6, 7, 8]);
        assert!(!s.events().iter().any(|event| event.contains("failed")));
        s.syncer.round().unwrap();
        assert_eq!(s.count("/configuration"), 7);

        s.add_board(4, "kanban");
        let due = s.syncer.boards.later.get_mut("4").unwrap();
        assert!(*due > Instant::now() + Duration::from_secs(59 * 60));
        *due = Instant::now();
        s.syncer.round().unwrap();
        assert!(s.settings(4).is_some());
    }
}
