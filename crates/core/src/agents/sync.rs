//! Notices what agents do. Jira doesn't count that as a change of the work item, but its search
//! can find it. Without an agent at work this costs no extra requests.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{FIELD_TYPE, State};
use crate::{
    api::{self, ApiError},
    details::type_of,
    edits::{Change, Edit, Person},
    model::{RefKind, WorkItem},
    notices::mentions,
    store::{Store, StoreError, read_setting},
    sync::{PAGE, SyncError, SyncEvent, Syncer, or_stop},
};

#[cfg(test)]
mod tests;

/// How often to look while an agent works.
const FAST: Duration = Duration::from_secs(5);
/// How long to look that often after someone gave an agent something to do.
const AFTER_WORK: Duration = Duration::from_secs(2 * 60);
/// How long not to, after Jira asked to slow down.
const REST: Duration = Duration::from_secs(10 * 60);
/// An agent whose session didn't change for this long isn't looked at that often.
const STALE: TimeDelta = TimeDelta::hours(24);
/// The sessions that an older Jirst didn't notice are in, or the site had none.
pub(crate) const CAUGHT_UP: &str = "sync.sessions_caught_up";

/// How long the name of an agent counts.
const NAMES_EVERY: TimeDelta = TimeDelta::days(1);
/// How many names Jira gives at once.
const NAMES: usize = 200;
/// The agents that did something on a work item here, as JSON: by account an [`Agent`].
pub const AGENTS: &str = "sync.agents";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Agent {
    /// Empty when Jira doesn't say.
    name: String,
    /// When Jira was asked for the name.
    asked: Option<DateTime<Utc>>,
}

/// By account.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Known(BTreeMap<Arc<str>, Agent>);

impl Known {
    pub(crate) fn name_of(&self, account: &str) -> String {
        let name = self.0.get(account).map(|it| &*it.name);
        name.filter(|it| !it.is_empty()).unwrap_or("Agent").into()
    }
}

pub(crate) fn known_agents(db: &Connection) -> Result<Known, StoreError> {
    let known = read_setting(db, AGENTS)?;
    let known = known.and_then(|known| serde_json::from_str(&known).ok());
    Ok(known.unwrap_or_default())
}

/// Where sync leaves the agents that it knows, for questions to Jira.
pub(crate) type AgentsSlot = Arc<Mutex<Vec<Person>>>;

/// What sync knows about agents.
#[derive(Default)]
pub(crate) struct Agents {
    pub(crate) people: AgentsSlot,
    /// The work items where one works, with when that changed last. `None` until it read the local
    /// copy.
    working: Option<HashMap<u64, DateTime<Utc>>>,
    known: Known,
    /// When sync last asked for sessions.
    asked: Option<Instant>,
    work_until: Option<Instant>,
    rest_until: Option<Instant>,
    /// Jira can't read the query with sessions. Until the lists of the site come in again.
    pub(crate) refused: bool,
}

impl Agents {
    pub(crate) fn just_asked(&mut self) {
        self.asked = Some(Instant::now());
    }

    fn lock_people(&self) -> std::sync::MutexGuard<'_, Vec<Person>> {
        self.people.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers what the agents do on these work items.
    pub(crate) fn note(&mut self, items: &[WorkItem]) {
        for item in items {
            let sessions = super::of(item);
            for session in &sessions {
                self.known.0.entry(session.agent.clone()).or_default();
            }
            let works = sessions.iter().find(|it| it.state == State::Working);
            if let Some(working) = &mut self.working {
                match works {
                    Some(session) => working.insert(item.id, session.changed),
                    None => working.remove(&item.id),
                };
            }
        }
    }

    /// Leaves Jira alone for a while when it asked to slow down.
    pub(crate) fn rest_after(&mut self, result: &Result<(), SyncError>) {
        if let Err(SyncError::Api(ApiError::SlowDown { .. })) = result {
            self.rest_until = Some(Instant::now() + REST);
        }
    }
}

impl Store {
    /// Every agent that did something on a work item here.
    pub fn agents(&self) -> Result<Vec<Person>, StoreError> {
        let known = known_agents(&self.db)?;
        let person = |id: &Arc<str>| Person {
            id: (**id).into(),
            name: known.name_of(id),
            email: None,
        };
        Ok(known.0.keys().map(person).collect())
    }
}

impl Syncer {
    /// The id of the field with sessions, and its name in a query. Its other name is translated.
    /// `None` when the site has no agents.
    pub(crate) fn sessions_field(&self) -> Result<Option<(String, String)>, StoreError> {
        if self.agents.refused {
            return Ok(None);
        }
        let fields = self.store.references(RefKind::Field)?;
        let mut fields = fields.into_iter();
        let field = fields.find(|it| type_of(&it.json["schema"]) == FIELD_TYPE);
        Ok(field.and_then(|field| {
            let name = field.json["clauseNames"][0].as_str()?;
            let is_word = name.chars().all(char::is_alphanumeric);
            is_word.then(|| (field.id.to_string(), name.into()))
        }))
    }

    /// Jira can't read the query with sessions. Once it can again, sync asks for what it missed.
    pub(crate) fn refuse_sessions(&mut self) -> Result<(), StoreError> {
        self.agents.refused = true;
        let sql = "DELETE FROM setting WHERE name = ?1";
        self.store.db.execute(sql, [CAUGHT_UP])?;
        Ok(())
    }

    /// How long until it's time to look at what agents do, besides the normal rounds. `None` when
    /// nobody waits for that.
    pub(crate) fn sessions_due(&self) -> Option<Duration> {
        let agents = &self.agents;
        let later = |at: Option<Instant>| at.is_some_and(|at| at > Instant::now());
        if !self.focused || agents.refused || later(agents.rest_until) {
            return None;
        }
        let mut working = agents.working.iter().flat_map(HashMap::values);
        let works = working.any(|changed| Utc::now() - *changed < STALE);
        if !works && !later(agents.work_until) {
            return None;
        }
        let next = agents.asked.map(|at| at + FAST);
        Some(next.map_or(Duration::ZERO, |at| {
            at.saturating_duration_since(Instant::now())
        }))
    }

    /// One small search for the sessions that just changed. Only they go into the local copy, so
    /// the next round still finds what else changed. Trouble here never stops the rest of sync.
    pub(crate) fn fetch_sessions(&mut self) -> Result<(), SyncError> {
        // Also when there is nothing to ask, or it would be due again at once.
        self.agents.just_asked();
        let Some((field, name)) = self.sessions_field()? else {
            return Ok(());
        };
        if let Some(working) = &mut self.agents.working {
            for id in working.keys().copied().collect::<Vec<_>>() {
                if self.store.is_unknown(id)? {
                    working.remove(&id);
                }
            }
        }
        // ponytail: one page. With more than 100 changes in two minutes, the rounds bring the rest.
        let changed = format!("{name}[lastStateChangeAt] >= -2m");
        let result = self.search_sessions(&changed, &field, None).map(drop);
        self.agents.rest_after(&result);
        or_stop(result).map(drop)
    }

    /// Saves the sessions that a page of this search gives, and gives the token of the next page.
    fn search_sessions(
        &mut self,
        condition: &str,
        field: &str,
        next: Option<&str>,
    ) -> Result<Option<String>, SyncError> {
        let jql = format!("{} AND {condition}", self.scope()?);
        let page = match self.client.search(&jql, field, PAGE, next) {
            Err(error @ ApiError::Refused { status: 400, .. }) => {
                self.refuse_sessions()?;
                return Err(error.into());
            }
            page => page?,
        };
        let mut items = Vec::new();
        for mut raw in page.items {
            let stored = match self.store.work_item_in_jira(api::work_item_id(&raw)?) {
                // The next round brings the whole work item.
                Err(StoreError::Damaged) => None,
                stored => stored?,
            };
            let Some(mut item) = stored else { continue };
            let mut sessions = raw["fields"][field].take();
            api::drop_empty(&mut sessions);
            if let Value::Object(fields) = &mut item.fields {
                match sessions.is_null() {
                    true => fields.remove(field),
                    false => fields.insert(field.into(), sessions),
                };
            }
            items.push(item);
        }
        self.save(items)?;
        Ok(page.next)
    }

    /// Reads what agents do from the local copy, and once asks for what an older Jirst missed.
    pub(crate) fn look_for_agents(&mut self) -> Result<(), SyncError> {
        if self.agents.working.is_none() {
            self.agents.working = Some(HashMap::new());
            let known = known_agents(&self.store.db)?;
            self.agents.known.0.extend(known.0);
            *self.agents.lock_people() = self.store.agents()?;
            let items = self.store.with_sessions()?;
            self.agents.note(&items);
        }
        let Some((field, name)) = self.sessions_field()? else {
            return Ok(());
        };
        if self.store.setting(CAUGHT_UP)?.is_some() {
            return Ok(());
        }
        let missed = format!(
            "({name}[stateCategory] in (WORKING, NEEDS_INPUT) OR {name}[lastStateChangeAt] >= -365d)"
        );
        let mut next = None;
        loop {
            self.check_stop()?;
            next = self.search_sessions(&missed, &field, next.as_deref())?;
            if next.is_none() {
                break;
            }
        }
        self.check_sign_in()?;
        Ok(self.store.set_setting(CAUGHT_UP, "yes")?)
    }

    /// The first copy has everything, also what agents do.
    pub(crate) fn has_all_sessions(&mut self) -> Result<(), SyncError> {
        if self.sessions_field()?.is_some() {
            self.store.set_setting(CAUGHT_UP, "yes")?;
        }
        Ok(())
    }

    /// Looks often for a while when one of these edits, which Jira just got, can start an agent.
    pub(crate) fn look_at_sent(&mut self, edits: &[Edit]) {
        let known = &self.agents.known.0;
        let starts = |edit: &Edit| match &edit.change {
            Change::Assignee { to: Some(to), .. } => known.contains_key(&*to.id),
            Change::AddComment { body, .. } => known.keys().any(|it| mentions(body, it)),
            // A column or status can have an agent.
            Change::Status { .. } => !known.is_empty(),
            _ => false,
        };
        if edits.iter().any(starts) {
            self.agents_got_work();
        }
    }

    /// Asks for the names of agents, for each once a day at most.
    pub(crate) fn name_agents(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let is_recent = |at: DateTime<Utc>| (at..at + NAMES_EVERY).contains(&now);
        let due = self.agents.known.0.iter();
        let due = due.filter(|(_, it)| !it.asked.is_some_and(is_recent));
        let due: Vec<Arc<str>> = due.map(|(id, _)| id.clone()).take(NAMES).collect();
        if due.is_empty() {
            return Ok(());
        }
        let ids: Vec<&str> = due.iter().map(|id| &**id).collect();
        let people = match self.client.people(&ids) {
            Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. } | ApiError::Offline)) => {
                return Err(error.into());
            }
            // Tomorrow again. Until then it's called an agent.
            people => people.unwrap_or_default(),
        };
        for id in due {
            let agent = self.agents.known.0.entry(id.clone()).or_default();
            agent.asked = Some(now);
            if let Some(person) = people.iter().find(|it| *it.id == *id) {
                agent.name = person.name.clone();
            }
        }
        let known = serde_json::to_string(&self.agents.known).map_err(|_| StoreError::Damaged)?;
        self.store.set_setting(AGENTS, &known)?;
        let people = self.store.agents()?;
        let is_new = *self.agents.lock_people() != people;
        if is_new {
            *self.agents.lock_people() = people;
            self.send(SyncEvent::ReferencesChanged);
        }
        Ok(())
    }

    pub(crate) fn agents_got_work(&mut self) {
        self.agents.work_until = Some(Instant::now() + AFTER_WORK);
    }
}
