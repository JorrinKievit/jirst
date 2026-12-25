//! What each space has turned on, such as releases. The tabs of a board follow from it.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{OptionalExtension, params};

use crate::{
    forms::{from_json, to_json},
    model::RefKind,
    store::{Store, StoreError},
    sync::{SyncError, SyncEvent, Syncer, chosen_spaces, or_stop},
};

const KEEP: TimeDelta = TimeDelta::days(1);
/// How many spaces to ask for per round.
const PER_ROUND: usize = 5;
const RETRY: Duration = Duration::from_secs(60 * 60);

/// By the names that Jira gives them, such as `jsw.classic.releases`. What a space turned off is
/// here with a `-` in front, as in `-jsw.classic.releases`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Features(BTreeSet<String>);

impl Features {
    pub fn on(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    /// Whether Jira said that one of these is off. It doesn't list everything for every space.
    pub fn off(&self, names: &[&str]) -> bool {
        names
            .iter()
            .any(|name| self.0.contains(&format!("-{name}")))
    }
}

/// The spaces that failed, and when to try them again.
pub(crate) type FeaturesLater = HashMap<String, Instant>;

impl Store {
    /// What the space with this id has turned on. Nothing until sync knows it.
    pub fn features(&self, space: &str) -> Result<Features, StoreError> {
        let sql = "SELECT list FROM features WHERE space = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let list: Option<String> = query.query_row([space], |row| row.get(0)).optional()?;
        let names = list.and_then(|list| from_json(&list).ok());
        Ok(Features(names.unwrap_or_default()))
    }

    /// For tests of the app.
    #[doc(hidden)]
    pub fn set_features(&mut self, space: &str, names: &[&str]) -> Result<(), StoreError> {
        let names = names.iter().map(ToString::to_string).collect();
        self.save_features(space, names, Utc::now()).map(|_| ())
    }

    /// Tells whether that changed anything.
    fn save_features(
        &mut self,
        space: &str,
        names: Vec<String>,
        at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let features = Features(names.into_iter().collect());
        let changed = self.features(space)? != features;
        let sql = "INSERT OR REPLACE INTO features (space, list, at) VALUES (?1, ?2, ?3)";
        let values = params![space, to_json(&features.0)?, at.timestamp_millis()];
        self.db.execute(sql, values)?;
        Ok(changed)
    }

    fn with_fresh_features(&self, now: DateTime<Utc>) -> Result<HashSet<String>, StoreError> {
        let sql = "SELECT space FROM features WHERE at BETWEEN ?1 AND ?2";
        let times = [now - KEEP, now].map(|time| time.timestamp_millis());
        let mut query = self.db.prepare_cached(sql)?;
        let spaces = query.query_map(times, |row| row.get(0))?;
        Ok(spaces.collect::<rusqlite::Result<_>>()?)
    }
}

impl Syncer {
    /// Fetches the features of a few spaces that have none here or old ones, so the tabs of a
    /// board that opens for the first time are there at once.
    pub(crate) fn fetch_some_features(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let fresh = self.store.with_fresh_features(now)?;
        self.features_later.retain(|_, at| *at > Instant::now());
        let chosen = chosen_spaces(&self.store)?;
        let mut due = Vec::new();
        for space in self.store.references(RefKind::Space)? {
            let software = space.json["projectTypeKey"].as_str() == Some("software");
            let copied = chosen.as_ref().is_none_or(|ids| ids.contains(&space.id));
            let waits = self.features_later.contains_key(&space.id);
            if software && copied && !waits && !fresh.contains(&space.id) {
                due.push(space.id);
            }
        }
        due.truncate(PER_ROUND);
        self.fetch_features(&due, now)
    }

    /// Those of the space a board belongs to, and of the spaces its work items are in.
    pub(crate) fn fetch_features_of_board(
        &mut self,
        board: &str,
        spaces: &[String],
    ) -> Result<(), SyncError> {
        let mut all = spaces.to_vec();
        for reference in self.store.references(RefKind::Board)? {
            if reference.id == board
                && let Some(home) = reference.json["location"]["projectId"].as_u64()
                && !all.contains(&home.to_string())
            {
                all.insert(0, home.to_string());
            }
        }
        self.fetch_features(&all, Utc::now())
    }

    /// A space that Jira can't give is no error here, because its boards work without.
    fn fetch_features(&mut self, spaces: &[String], now: DateTime<Utc>) -> Result<(), SyncError> {
        for space in spaces {
            self.check_stop()?;
            let answer = self.client.features(space);
            let error = match answer {
                Ok(names) => {
                    // A dead token could get fewer.
                    self.check_sign_in()?;
                    if self.store.save_features(space, names, now)? {
                        self.send(SyncEvent::ReferencesChanged);
                    }
                    None
                }
                Err(error) => or_stop(Err(error.into()))?,
            };
            if error.is_some() {
                let later = Instant::now() + RETRY;
                self.features_later.insert(space.clone(), later);
            }
        }
        Ok(())
    }
}
