//! The part of sync that fetches the log.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;

use super::{Entry, Fetched, Fields, Logged, Wanted};
use crate::{
    api::{ApiError, CHANGES_BATCH, Client},
    edits::Person,
    sync::{RETRY_PART, SyncError, SyncEvent, Syncer, is_copied, or_stop},
};

/// The most changes that Jira gives per page.
const CHANGES_PAGE: usize = 10_000;
/// The most work items per request for descriptions. An answer has both texts of every change: ten
/// changes of a long one are 225 KB, and a request that takes a minute fails.
const TEXTS_BATCH: usize = 50;
/// The most fields that Jira takes in one request.
const FIELDS: usize = 10;
/// How long a work item waits whose history Jira refuses.
const RETRY_ONE: Duration = Duration::from_secs(60 * 60);
/// After so many refusals in a row the rest of the request waits too. Finding one work item in
/// 1,000 takes ten.
const REFUSALS: usize = 25;
/// How long that rest waits. Shorter than [`RETRY_ONE`], so the ones that were found are left out
/// the next time, and it gets further.
const RETRY_REST: Duration = Duration::from_secs(30 * 60);

/// Where a screen leaves the work items of which it wants to show the whole history.
pub(crate) type HistorySlot = Arc<Mutex<Vec<u64>>>;

/// What sync remembers about histories.
pub(crate) struct Histories {
    pub slot: HistorySlot,
    /// What was in there last.
    on_screen: Vec<u64>,
    /// Something changed, so there can be some to fetch.
    pub look: bool,
    /// After a failure.
    pub not_before: Option<Instant>,
    /// The halves of a request that Jira refused.
    halves: Vec<Request>,
    /// How many requests Jira refused in a row.
    refusals: usize,
    /// The work items that Jira refuses, and when to try them again.
    pub(super) refused: HashMap<u64, Instant>,
}

impl Default for Histories {
    fn default() -> Histories {
        Histories {
            slot: HistorySlot::default(),
            on_screen: Vec::new(),
            look: true,
            not_before: None,
            halves: Vec::new(),
            refusals: 0,
            refused: HashMap::new(),
        }
    }
}

impl Histories {
    /// Whether Jira didn't refuse all of these.
    pub fn can_come(&self, items: &[u64]) -> bool {
        items.iter().any(|item| !self.refused.contains_key(item))
    }
}

/// With when each work item was updated in the version that is here.
struct Request {
    fields: Vec<String>,
    items: Vec<(u64, DateTime<Utc>)>,
}

/// One page of Jira's answer, with only what the log keeps.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    issue_change_logs: Vec<ItemChanges>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemChanges {
    issue_id: String,
    #[serde(default)]
    change_histories: Vec<OneChange>,
}

#[derive(Deserialize)]
struct OneChange {
    id: String,
    /// In milliseconds.
    created: i64,
    author: Option<Author>,
    #[serde(default)]
    items: Vec<FieldChange>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Author {
    account_id: Option<String>,
    #[serde(default)]
    display_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FieldChange {
    field_id: Option<String>,
    from: Option<String>,
    from_string: Option<String>,
    to: Option<String>,
    to_string: Option<String>,
}

impl OneChange {
    /// `None` for one that makes no sense.
    fn read(self, fields: &Fields, entries: &mut Vec<Entry>) -> Option<()> {
        let id = self.id.parse().ok()?;
        let at = DateTime::from_timestamp_millis(self.created)?;
        let by = self.author.and_then(|author| {
            Some(Arc::new(Person {
                id: author.account_id?,
                name: author.display_name,
                email: None,
            }))
        });
        for change in self.items {
            // One of a parent has no field id, and the parent says it too.
            let Some(field) = &change.field_id else {
                continue;
            };
            let field = fields.logged(field);
            // Jira has no ids for these.
            let (from, to) = match field {
                Logged::Estimate(_) | Logged::Summary | Logged::Labels => {
                    (change.from_string, change.to_string)
                }
                // Nobody reads them, and they can be long.
                Logged::Description => (None, None),
                _ => (change.from, change.to),
            };
            let filled = |text: &String| !text.is_empty();
            entries.push(Entry {
                id,
                at,
                by: by.clone(),
                field,
                from: from.filter(filled),
                to: to.filter(filled),
            });
        }
        Some(())
    }
}

impl Client {
    /// One page of the changes of these fields.
    fn changes(&self, items: &[u64], fields: &[String], next: &str) -> Result<Page, ApiError> {
        let ids: Vec<String> = items.iter().map(u64::to_string).collect();
        let mut body =
            json!({"issueIdsOrKeys": ids, "fieldIds": fields, "maxResults": CHANGES_PAGE});
        if !next.is_empty() {
            body["nextPageToken"] = json!(next);
        }
        self.post_for("/rest/api/3/changelog/bulkfetch", &body)
    }
}

impl Syncer {
    /// How long until there is history to fetch. `None` when all of it is here.
    pub(crate) fn history_due(&self) -> Option<Duration> {
        let left = |at: Instant| at.saturating_duration_since(Instant::now());
        let later = self.histories.not_before.map_or(Duration::ZERO, left);
        if self.histories.look || !self.histories.halves.is_empty() {
            return Some(later);
        }
        let retry = self.histories.refused.values().min();
        retry.map(|at| left(*at).max(later))
    }

    /// Fetches the history of at most 1,000 work items: first what changed on work of this
    /// person, then what reports need, with what is on the screen in front. An error is none
    /// here, because reports say what isn't complete.
    pub fn fetch_history(&mut self) -> Result<(), SyncError> {
        if self.cards.take_new() {
            (self.histories.not_before, self.histories.look) = (None, true);
        }
        let slot = self.histories.slot.lock();
        let wanted = std::mem::take(&mut *slot.unwrap_or_else(PoisonError::into_inner));
        if !wanted.is_empty() {
            self.store.want_more_history(&wanted)?;
            self.histories.on_screen = wanted;
            (self.histories.not_before, self.histories.look) = (None, true);
        }
        if self.history_due() != Some(Duration::ZERO) {
            return Ok(());
        }
        let request = match is_copied(&self.store)? {
            true => self.next_request()?,
            false => None,
        };
        let Some(request) = request else {
            // Until something changes.
            self.histories.look = false;
            return Ok(());
        };
        self.check_stop()?;
        match or_stop(self.fetch_histories(&request))? {
            None => self.histories.refusals = 0,
            Some(SyncError::Api(ApiError::Refused { status: 400, .. })) => self.halve(request)?,
            Some(error) => {
                if matches!(error, SyncError::Api(ApiError::Offline)) {
                    self.check_sign_in()?;
                }
                // It can be one that was refused before, and then nothing else brings it back.
                self.histories.look = true;
                self.histories.not_before = Some(Instant::now() + RETRY_PART);
            }
        }
        Ok(())
    }

    fn next_request(&mut self) -> Result<Option<Request>, SyncError> {
        while let Some(half) = self.histories.halves.pop() {
            // Something can have changed or gone since.
            let ids: Vec<u64> = half.items.iter().map(|(id, _)| *id).collect();
            let items = self.store.updated(&ids)?;
            if !items.is_empty() {
                let fields = half.fields;
                return Ok(Some(Request { fields, items }));
            }
        }
        let now = Instant::now();
        self.histories.refused.retain(|_, retry| *retry > now);
        let without: Vec<u64> = self.histories.refused.keys().copied().collect();
        let known = Fields::load(&self.store)?;
        let items = self.store.more_history_wanted(CHANGES_BATCH, &without)?;
        if !items.is_empty() {
            let fields = known.second();
            return Ok(Some(Request { fields, items }));
        }
        let items = self.store.texts_wanted(TEXTS_BATCH, &without)?;
        if !items.is_empty() {
            let fields = Fields::texts();
            return Ok(Some(Request { fields, items }));
        }
        let first = known.first();
        let mut others = self.store.estimate_fields()?;
        others.retain(|field| !first.contains(field));
        let first_items = [&*self.cards.ids, &*self.histories.on_screen].concat();
        // Every work item, because sync doesn't know which are on a board. The answer is small.
        for fields in [&*first].into_iter().chain(others.chunks(FIELDS)) {
            let items = self.store.history_wanted(&Wanted {
                fields,
                first: &first_items,
                without: &without,
                max: CHANGES_BATCH,
            })?;
            if !items.is_empty() {
                let fields = fields.to_vec();
                return Ok(Some(Request { fields, items }));
            }
        }
        Ok(None)
    }

    /// Jira doesn't say which work item it can't give, so this looks for it.
    fn halve(&mut self, mut request: Request) -> Result<(), SyncError> {
        self.histories.refusals += 1;
        if self.histories.refusals > REFUSALS {
            self.histories.refusals = 0;
            let mut rest = std::mem::take(&mut self.histories.halves);
            rest.push(request);
            for request in rest {
                self.refused(request, RETRY_REST)?;
            }
            return Ok(());
        }
        if request.items.len() == 1 {
            return self.refused(request, RETRY_ONE);
        }
        let items = request.items.split_off(request.items.len() / 2);
        let fields = request.fields.clone();
        self.histories.halves.push(Request { fields, items });
        self.histories.halves.push(request);
        Ok(())
    }

    /// Leaves these work items alone for a while.
    fn refused(&mut self, request: Request, wait: Duration) -> Result<(), SyncError> {
        let ids: Vec<u64> = request.items.iter().map(|(id, _)| *id).collect();
        if request.fields != Fields::texts() {
            let retry = Instant::now() + wait;
            let all = ids.into_iter().map(|id| (id, retry));
            self.histories.refused.extend(all);
            return Ok(());
        }
        // The other changes are worth telling without it.
        self.store.without_texts(&ids)?;
        let state = self.store.history_state()?;
        self.send(SyncEvent::HistoryChanged { items: ids, state });
        Ok(())
    }

    fn fetch_histories(&mut self, request: &Request) -> Result<(), SyncError> {
        let Request { fields, items } = request;
        let known = Fields::load(&self.store)?;
        let ids: Vec<u64> = items.iter().map(|(id, _)| *id).collect();
        let mut all: HashMap<u64, Vec<Entry>> = ids.iter().map(|id| (*id, Vec::new())).collect();
        let mut next = String::new();
        // One change can be spread over two pages, so nothing is saved before the last.
        loop {
            self.check_stop()?;
            let page = self.client.changes(&ids, fields, &next)?;
            for item in page.issue_change_logs {
                let Some(entries) = item.issue_id.parse().ok().and_then(|id| all.get_mut(&id))
                else {
                    continue;
                };
                for change in item.change_histories {
                    change.read(&known, entries);
                }
            }
            match page.next_page_token {
                Some(token) if !token.is_empty() => next = token,
                _ => break,
            }
        }
        if all.values().any(Vec::is_empty) {
            // A dead token looks the same as work items that never changed.
            self.check_sign_in()?;
        }
        let histories = items.iter().map(|(id, updated)| {
            let entries = all.remove(id).unwrap_or_default();
            (*id, *updated, entries)
        });
        let histories: Vec<Fetched> = histories.collect();
        self.store.save_log(&histories, fields)?;
        if *fields == known.second() {
            self.store.more_history_came(&ids)?;
        }
        let state = self.store.history_state()?;
        self.send(SyncEvent::HistoryChanged { items: ids, state });
        Ok(())
    }
}

/// For tests that compare an answer of Jira with the log.
#[cfg(test)]
pub(super) fn read(answer: &serde_json::Value, fields: &Fields) -> HashMap<u64, Vec<Entry>> {
    let page: Page = serde_json::from_value(answer.clone()).unwrap();
    let items = page.issue_change_logs.into_iter().map(|item| {
        let mut entries = Vec::new();
        for change in item.change_histories {
            change.read(fields, &mut entries).unwrap();
        }
        (item.issue_id.parse().unwrap(), entries)
    });
    items.collect()
}
