//! What changed on a work item, when and by whom.

use std::{collections::HashMap, fmt};

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    edits::Person,
    facts,
    model::RefKind,
    store::{Store, StoreError},
};

/// One field that someone changed.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: DateTime<Utc>,
    /// Without an id and a name when Jira doesn't say who it was.
    pub by: Person,
    /// The id of the field. Things that aren't a field have Jira's name for them, such as `Link`,
    /// `RemoteWorkItemLink`, `WorklogId`, `Key` or `IssueParentAssociation`.
    pub field: String,
    /// Jira's history has it in English, and as it was back then.
    /// [`Store::history`] gives the name of today.
    pub name: String,
    /// Texts as Jira gives them. A date is `2026-12-31`, and time is in seconds.
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Without names and texts, so Jira content can't end up in a log.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Event({} {})", self.field, self.at)
    }
}

/// Reads the pages of a changelog, in their order: the oldest first.
pub(crate) fn read(changes: &[Value]) -> Vec<Event> {
    let mut events = Vec::new();
    for change in changes {
        let Some(at) = change["created"].as_str().and_then(facts::time) else {
            continue;
        };
        let by = Person::of(&change["author"]).unwrap_or(Person {
            id: String::new(),
            name: String::new(),
            email: None,
        });
        for item in change["items"].as_array().into_iter().flatten() {
            let Some(name) = item["field"].as_str() else {
                continue;
            };
            events.push(Event {
                at,
                by: by.clone(),
                field: item["fieldId"].as_str().unwrap_or(name).into(),
                name: name.into(),
                from: text(&item["from"], &item["fromString"]),
                to: text(&item["to"], &item["toString"]),
            });
        }
    }
    events
}

fn text(value: &Value, words: &Value) -> Option<String> {
    let value = value.as_str().unwrap_or_default();
    // Jira writes these in the language of the account.
    let is_date = facts::date(value).is_some() || facts::time(value).is_some();
    let text = match is_date {
        true => value,
        false => words.as_str().unwrap_or(value),
    };
    (!text.is_empty()).then(|| text.into())
}

impl Store {
    /// What changed on a work item, the oldest first, as Jira last gave it. `None` when nobody
    /// asked for it yet.
    pub fn history(&self, item: u64) -> Result<Option<Vec<Event>>, StoreError> {
        let sql = "SELECT events FROM history WHERE item = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let json: Option<String> = query
            .query_row([item as i64], |row| row.get(0))
            .optional()?;
        let Some(json) = json else { return Ok(None) };
        let mut events: Vec<Event> =
            serde_json::from_str(&json).map_err(|_| StoreError::Damaged)?;
        let names: HashMap<String, String> = self
            .references(RefKind::Field)?
            .into_iter()
            .map(|field| (field.id, field.name))
            .collect();
        for event in &mut events {
            if let Some(name) = names.get(&event.field) {
                event.name.clone_from(name);
            }
        }
        Ok(Some(events))
    }

    pub(crate) fn save_history(
        &mut self,
        item: u64,
        events: &[Event],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let events = serde_json::to_string(events).map_err(|_| StoreError::Damaged)?;
        // Only of what is here, because it goes together with the work item.
        let sql = "INSERT OR REPLACE INTO history (item, events, at)
                   SELECT id, ?2, ?3 FROM work_item WHERE id = ?1";
        let values = params![item as i64, events, now.timestamp_millis()];
        self.db.prepare_cached(sql)?.execute(values)?;
        Ok(())
    }
}
