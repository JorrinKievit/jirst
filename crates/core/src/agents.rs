//! Agents that work on work items. Jira has each time that one does, a session, in a field of the
//! work item.

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{facts, model::WorkItem};

mod columns;
pub mod sync;
#[cfg(test)]
pub(crate) mod tests;

/// The type of the field, at the end of its full name.
pub(crate) const FIELD_TYPE: &str = "agent-sessions";

/// How long a card says that an agent failed.
const FAILED_FOR: TimeDelta = TimeDelta::hours(24);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Working,
    NeedsInput,
    Finished,
    Failed,
}

/// What made an agent start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    Assigned,
    /// To a column or status with an agent.
    Moved,
    Mentioned,
    Other,
}

/// One time that an agent works on a work item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: Arc<str>,
    /// The account of the agent. What it writes can come from another one.
    pub agent: Arc<str>,
    /// The account of who started it.
    pub by: Option<Arc<str>>,
    pub state: State,
    pub start: Start,
    pub started: DateTime<Utc>,
    /// When its state changed last.
    pub changed: DateTime<Utc>,
}

impl State {
    pub fn words(self) -> &'static str {
        match self {
            State::Working => "Working",
            State::NeedsInput => "Needs input",
            State::Finished => "Finished",
            State::Failed => "Failed",
        }
    }

    /// Jira can add states, and has them in three groups.
    fn of(state: Option<&str>, category: Option<&str>) -> State {
        match (state, category) {
            (Some("LOADING" | "WORKING"), _) => State::Working,
            (Some("INPUT_REQUIRED" | "AUTH_REQUIRED" | "ARTEFACT_READY"), _) => State::NeedsInput,
            (Some("FAILED" | "REJECTED"), _) => State::Failed,
            (Some("COMPLETED" | "CANCELLED"), _) => State::Finished,
            (_, Some("WORKING")) => State::Working,
            (_, Some("NEEDS_INPUT")) => State::NeedsInput,
            _ => State::Finished,
        }
    }
}

impl Session {
    fn of(raw: &Value) -> Option<Session> {
        let text = |name: &str| raw[name].as_str();
        Some(Session {
            id: text("sessionId")?.into(),
            agent: text("agentAccountId")?.into(),
            by: text("authorAccountId").map(Into::into),
            state: State::of(text("state"), text("stateCategory")),
            start: match text("invocationType") {
                Some("ISSUE_ASSIGNMENT") => Start::Assigned,
                Some("ISSUE_WORKFLOW_ASSIGNMENT") => Start::Moved,
                Some("ISSUE_COMMENT_MENTION") => Start::Mentioned,
                _ => Start::Other,
            },
            started: facts::time(text("startTime")?)?,
            changed: facts::time(text("lastStateChangeAt").or(text("startTime"))?)?,
        })
    }
}

/// The sessions in the field, the newest change first. `None` when it isn't a list. One that Jirst
/// can't read is left out.
pub fn read(field: &Value) -> Option<Vec<Session>> {
    let mut all: Vec<Session> = field.as_array()?.iter().filter_map(Session::of).collect();
    all.sort_by_key(|it| std::cmp::Reverse(it.changed));
    Some(all)
}

/// The sessions of a work item.
pub fn of(item: &WorkItem) -> Vec<Session> {
    let fields = item.fields.as_object().into_iter().flatten();
    let mut lists = fields.filter(|(_, it)| it.as_array().is_some_and(|it| is_field(it)));
    let sessions = lists.next().and_then(|(_, list)| read(list));
    sessions.unwrap_or_default()
}

/// Whether a list is one of sessions.
pub(crate) fn is_field(list: &[Value]) -> bool {
    list.iter().any(|it| it["sessionId"].is_string())
}

/// The session that a card shows, of those that [`read`] gave: what goes on or waits for someone,
/// and for a day what failed last.
pub fn current(sessions: &[Session], is_done: bool, now: DateTime<Utc>) -> Option<&Session> {
    let first = |state: State| sessions.iter().find(|it| it.state == state);
    let failed = || {
        let last = sessions.first()?;
        (last.state == State::Failed && now - last.changed < FAILED_FOR).then_some(last)
    };
    first(State::Working).or_else(|| {
        let waits = || first(State::NeedsInput).or_else(failed);
        (!is_done).then(waits).flatten()
    })
}
