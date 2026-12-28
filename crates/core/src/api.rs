//! The Jira client. It makes one attempt per call; sync decides when to try again.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    io::Read,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ureq::{
    Agent, Body, SendBody, Timeout,
    config::Config,
    http::{Method, Request, Response, Uri},
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport},
    },
};

use crate::avatars;
use crate::edits::{Transition, new_mark};
use crate::model::{Account, Credentials, RefKind, Reference, WorkItem};
use crate::query::JqlWords;

/// What to ask for next to what Jira always gives.
const FILTER_PARTS: &str =
    "description,owner,jql,favourite,favouritedCount,sharePermissions,editPermissions,isWritable";
pub(crate) const DASHBOARDS: &str = "/rest/api/3/dashboard";
const VERSION_PARTS: &str = "driver,approvers";
/// How long to wait when Jira says to slow down without saying how long.
pub(crate) const DEFAULT_WAIT: Duration = Duration::from_secs(30);
/// A page of 100 work items with long descriptions can be tens of megabytes.
const MAX_ANSWER: u64 = 512 * 1024 * 1024;
/// An answer that sends us to another address has almost nothing in it.
const MAX_ADDRESS: u64 = 1024 * 1024;
/// The largest attachment that Jirst fetches.
pub const MAX_FILE: u64 = 100 * 1024 * 1024;
/// How long a file can take. The usual minute is too short for a large one on a slow line.
const FILE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// How long an upload goes on while no bytes go out.
const QUIET: Duration = Duration::from_secs(60);
/// How long Jira can take to answer after the last bytes. The system still has some of those then.
const UPLOAD_ANSWER: Duration = Duration::from_secs(5 * 60);
/// The most work items Jira gives in one bulk fetch.
pub(crate) const BATCH: usize = 100;
/// The most work items whose changes Jira gives in one bulk fetch.
pub(crate) const CHANGES_BATCH: usize = 1000;

#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    #[error("Jira didn't accept this email and token")]
    SignIn,
    #[error("Jira doesn't allow this")]
    NotAllowed,
    #[error("Jira can't find this")]
    NotFound,
    #[error("Jira asked us to wait {} s", wait.as_secs())]
    SlowDown { wait: Duration },
    #[error("Can't reach Jira")]
    Offline,
    /// The messages come from Jira. Show them, but keep them out of logs.
    #[error("Jira refused this ({status})")]
    Refused { status: u16, messages: Vec<String> },
    /// What was wrong with it is only for a log.
    #[error("Jira gave an answer that Jirst can't read. Try again later.")]
    Unexpected(String),
}

/// Without what Jira wrote, so it can't end up in a log.
impl fmt::Debug for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Unexpected(what) => write!(f, "ApiError({self} {what})"),
            _ => write!(f, "ApiError({self})"),
        }
    }
}

/// Why a request failed.
pub(crate) struct Failed {
    pub error: ApiError,
    /// Jira may have done what we asked anyway.
    pub may_have_arrived: bool,
    /// What Jira says about one field, by its name. The error has these messages too.
    pub fields: Vec<(String, String)>,
    /// The first code that the new API of Confluence gives, such as `FEATURE_NOT_ENABLED`.
    pub code: Option<String>,
}

impl Failed {
    pub fn new(error: ApiError, may_have_arrived: bool) -> Failed {
        Failed {
            error,
            may_have_arrived,
            fields: Vec::new(),
            code: None,
        }
    }
}

/// What everyone who talks to the same site shares.
#[derive(Default)]
struct Shared {
    /// When Jira wants to hear from us again.
    wait_until: Mutex<Option<Instant>>,
    /// How often a list was changed from here.
    changes: Mutex<HashMap<RefKind, u64>>,
    /// What Atlassian calls this site, outside of Jira.
    cloud_id: OnceLock<String>,
}

/// How often some lists were changed from here, at one moment.
pub(crate) type Seen = Vec<(RefKind, u64)>;

/// One page of search results.
#[derive(Clone)]
pub struct Page {
    pub items: Vec<Value>,
    pub next: Option<String>,
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Page({} items)", self.items.len())
    }
}

#[derive(Clone)]
pub struct Client {
    agent: Agent,
    base: String,
    authorization: String,
    /// All copies of a client have the same.
    shared: Arc<Shared>,
    quiet: Duration,
}

impl Client {
    pub fn new(credentials: Credentials) -> Client {
        Client::build(credentials, true)
    }

    #[cfg(test)]
    pub(crate) fn for_tests(credentials: Credentials) -> Client {
        Client::build(credentials, false)
    }

    fn build(credentials: Credentials, https_only: bool) -> Client {
        let Credentials { site, email, token } = credentials;
        let login = BASE64_STANDARD.encode(format!("{email}:{}", token.secret()));
        let config = Agent::config_builder()
            .https_only(https_only)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("Jirst/", env!("CARGO_PKG_VERSION")))
            .build();
        Client {
            agent: Agent::with_parts(
                config,
                Connecting(DefaultConnector::default()),
                Connecting(DefaultResolver::default()),
            ),
            base: site.to_string(),
            authorization: format!("Basic {login}"),
            shared: Arc::default(),
            quiet: QUIET,
        }
    }

    /// With this limit in place of a minute, for a whole request and for an upload without bytes.
    #[cfg(test)]
    pub(crate) fn in_a_hurry(mut self, limit: Duration) -> Client {
        self.agent = Agent::with_parts(
            Agent::config_builder()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(limit))
                .build(),
            Connecting(DefaultConnector::default()),
            Connecting(DefaultResolver::default()),
        );
        self.quiet = limit;
        self
    }

    pub(crate) fn cloud_id(&self) -> &OnceLock<String> {
        &self.shared.cloud_id
    }

    /// Such as `example.atlassian.net`.
    pub(crate) fn host(&self) -> &str {
        self.base.split_once("://").map_or(&*self.base, |it| it.1)
    }

    /// Asks again at once, although Jira wanted us to wait.
    #[cfg(test)]
    pub(crate) fn forget_wait(&self) {
        *self.lock_wait() = None;
    }

    /// The account the token belongs to. The only call that reports a bad token:
    /// searches answer it with an empty list.
    pub fn myself(&self) -> Result<Account, ApiError> {
        Ok(self.myself_and_time_zone()?.0)
    }

    /// Also gives the name of the time zone in which Jira reads dates in JQL.
    pub fn myself_and_time_zone(&self) -> Result<(Account, Option<String>), ApiError> {
        let answer = self.get("/rest/api/3/myself", &[])?;
        let account = Account {
            account_id: text(&answer, "accountId")?,
            display_name: text(&answer, "displayName")?,
        };
        Ok((account, answer["timeZone"].as_str().map(String::from)))
    }

    pub fn search(
        &self,
        jql: &str,
        fields: &str,
        max: u32,
        next: Option<&str>,
    ) -> Result<Page, ApiError> {
        let max = max.to_string();
        let mut query = vec![("jql", jql), ("fields", fields), ("maxResults", &max)];
        query.extend(next.map(|token| ("nextPageToken", token)));
        let mut answer = self.get("/rest/api/3/search/jql", &query)?;
        Ok(Page {
            items: list(&mut answer, "issues")?,
            next: answer["nextPageToken"].as_str().map(String::from),
        })
    }

    /// Leaves out work items that are gone or not visible.
    pub fn work_items(&self, ids: &[u64]) -> Result<Vec<WorkItem>, ApiError> {
        let mut items = Vec::with_capacity(ids.len());
        for batch in ids.chunks(BATCH) {
            let ids: Vec<String> = batch.iter().map(u64::to_string).collect();
            let body = json!({"issueIdsOrKeys": ids, "fields": ["*all"]});
            let mut answer = self.post("/rest/api/3/issue/bulkfetch", &body)?;
            for raw in list(&mut answer, "issues")? {
                items.push(self.complete(raw)?);
            }
        }
        Ok(items)
    }

    /// Turns a work item from a search into ours. Jira includes only the 20 newest comments and
    /// the first 20 entries of the work log, so this fetches the list when some are missing.
    pub fn complete(&self, mut raw: Value) -> Result<WorkItem, ApiError> {
        let key = text(&raw, "key")?;
        let mut fields = raw["fields"].take();
        for (field, name, max) in [("comment", "comments", 100), ("worklog", "worklogs", 5000)] {
            let included = fields[field][name].as_array().map_or(0, Vec::len);
            if fields[field]["total"].as_u64().unwrap_or(0) <= included as u64 {
                continue;
            }
            match self.all_of(&key, field, name, max) {
                Ok(all) => fields[field] = json!({"total": all.len(), name: all}),
                // Deleted or hidden since the search, and the next check for removals handles it.
                // Or the token just stopped working. Then this must not be saved.
                Err(ApiError::NotFound | ApiError::NotAllowed) => drop(self.myself()?),
                Err(error) => return Err(error),
            }
        }
        drop_empty(&mut fields);

        let unexpected = |what: &str| ApiError::Unexpected(format!("a work item without {what}"));
        let updated = fields["updated"].as_str().unwrap_or_default();
        let updated = DateTime::parse_from_str(updated, "%Y-%m-%dT%H:%M:%S%.f%z")
            .map_err(|_| unexpected("a valid updated time"))?;
        let space_key = match fields["project"]["key"].as_str() {
            Some(space) => space.to_string(),
            None => key
                .rsplit_once('-')
                .ok_or_else(|| unexpected("a space"))?
                .0
                .into(),
        };
        let id = text(&raw, "id")?;
        Ok(WorkItem {
            id: id.parse().map_err(|_| unexpected("a valid id"))?,
            key,
            space_key,
            updated: updated.to_utc(),
            fields,
        })
    }

    /// The moves that the workflow allows from the status a work item has now.
    pub fn transitions(&self, id: u64) -> Result<Vec<Transition>, ApiError> {
        let mut answer = self.get(&format!("/rest/api/3/issue/{id}/transitions"), &[])?;
        let all = list(&mut answer, "transitions")?;
        Ok(all.iter().filter_map(Transition::of).collect())
    }

    /// The status of each of these work items, and the moves from there. Takes at most [`BATCH`]
    /// ids, and leaves out work items that are gone or not visible.
    pub(crate) fn transitions_of(&self, ids: &[u64]) -> Result<Vec<Moves>, ApiError> {
        let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
        let body = json!({"issueIdsOrKeys": ids, "fields": ["status"], "expand": ["transitions"]});
        let mut answer = self.post("/rest/api/3/issue/bulkfetch", &body)?;
        let mut all = Vec::new();
        for item in list(&mut answer, "issues")? {
            let status = item["fields"]["status"]["id"].as_str();
            let (Some(status), Some(moves)) = (status, item["transitions"].as_array()) else {
                continue;
            };
            all.push(Moves {
                item: work_item_id(&item)?,
                status: status.into(),
                all: moves.iter().filter_map(Transition::of).collect(),
            });
        }
        Ok(all)
    }

    pub(crate) fn comments(&self, key: &str) -> Result<Vec<Value>, ApiError> {
        self.all_of(key, "comment", "comments", 100)
    }

    /// All comments or all logged time of a work item.
    fn all_of(
        &self,
        key: &str,
        field: &str,
        name: &str,
        max: usize,
    ) -> Result<Vec<Value>, ApiError> {
        let mut seen = HashSet::new();
        let path = format!("/rest/api/3/issue/{key}/{field}");
        let mut all = self.pages(&path, name, max, &[])?;
        all.retain(|one| seen.insert(one["id"].to_string()));
        Ok(all)
    }

    /// The web links of a work item, as Jira gives them.
    pub(crate) fn web_links(&self, item: u64) -> Result<Vec<Value>, ApiError> {
        self.whole_list(&format!("/rest/api/3/issue/{item}/remotelink"))
    }

    /// About how many work items a query finds.
    pub fn count(&self, jql: &str) -> Result<u64, ApiError> {
        let path = "/rest/api/3/search/approximate-count";
        let answer = self.post(path, &json!({"jql": jql}))?;
        let missing = || ApiError::Unexpected("no count".into());
        answer["count"].as_u64().ok_or_else(missing)
    }

    /// Which of these work items each query finds. A query that Jira can't read finds nothing.
    /// Jira takes at most 50 work items and 10 queries.
    pub fn matches(&self, ids: &[u64], queries: &[String]) -> Result<Vec<Vec<u64>>, ApiError> {
        let body = json!({"issueIds": ids, "jqls": queries});
        let mut answer = self.post("/rest/api/3/jql/match", &body)?;
        let answers = list(&mut answer, "matches")?;
        if answers.len() != queries.len() {
            return Err(ApiError::Unexpected("not one answer per query".into()));
        }
        let ids = |found: Value| {
            let found = found["matchedIssues"].as_array()?;
            found.iter().map(Value::as_u64).collect()
        };
        let answers: Option<_> = answers.into_iter().map(ids).collect();
        answers.ok_or_else(|| ApiError::Unexpected("no matches".into()))
    }

    /// A list of the whole site, one of [`RefKind::OF_SITE`].
    pub fn references(&self, kind: RefKind) -> Result<Vec<Reference>, ApiError> {
        let all = match kind {
            RefKind::Space => {
                let query = [("expand", "lead,favourite")];
                self.pages("/rest/api/3/project/search", "values", 50, &query)?
            }
            RefKind::Board => self.pages("/rest/agile/1.0/board", "values", 50, &[])?,
            RefKind::Filter => {
                let query = [("expand", FILTER_PARTS)];
                self.pages("/rest/api/3/filter/search", "values", 50, &query)?
            }
            RefKind::Status => self.whole_list("/rest/api/3/status")?,
            RefKind::Field => self.whole_list("/rest/api/3/field")?,
            RefKind::WorkType => self.whole_list("/rest/api/3/issuetype")?,
            RefKind::Priority => self.whole_list("/rest/api/3/priority")?,
            RefKind::LinkType => {
                let mut answer = self.get("/rest/api/3/issueLinkType", &[])?;
                list(&mut answer, "issueLinkTypes")?
            }
            // The only list that says which one is the default.
            RefKind::Dashboard => self.pages(DASHBOARDS, "dashboards", 100, &[])?,
            RefKind::Version
            | RefKind::Component
            | RefKind::Sprint
            | RefKind::Goal
            | RefKind::AtlassianProject => {
                return Err(ApiError::Unexpected("not a list of the whole site".into()));
            }
        };
        all.into_iter().map(|json| reference(kind, json)).collect()
    }

    pub fn versions(&self, space_id: &str) -> Result<Vec<Reference>, ApiError> {
        let path = format!("/rest/api/3/project/{space_id}/version");
        let all = self.pages(&path, "values", 50, &[("expand", VERSION_PARTS)])?;
        let version = |json| reference(RefKind::Version, json);
        all.into_iter().map(version).collect()
    }

    pub fn components(&self, space_id: &str) -> Result<Vec<Reference>, ApiError> {
        let all = self.whole_list(&format!("/rest/api/3/project/{space_id}/components"))?;
        let component = |json| reference(RefKind::Component, json);
        all.into_iter().map(component).collect()
    }

    pub fn sprint(&self, id: &str) -> Result<Reference, ApiError> {
        let json = self.get(&format!("/rest/agile/1.0/sprint/{id}"), &[])?;
        reference(RefKind::Sprint, json)
    }

    /// One of those that can be changed from here. `None` when it's gone or hidden.
    pub(crate) fn one(&self, kind: RefKind, id: &str) -> Result<Option<Reference>, ApiError> {
        let (path, parts) = match kind {
            RefKind::Sprint => ("/rest/agile/1.0/sprint", ""),
            RefKind::Board => ("/rest/agile/1.0/board", ""),
            RefKind::Version => ("/rest/api/3/version", VERSION_PARTS),
            RefKind::Component => ("/rest/api/3/component", ""),
            RefKind::Filter => ("/rest/api/3/filter", FILTER_PARTS),
            RefKind::Dashboard => (DASHBOARDS, ""),
            _ => {
                return Err(ApiError::Unexpected(
                    "not something that changes here".into(),
                ));
            }
        };
        let query = [("expand", parts)];
        let query = if parts.is_empty() { &[][..] } else { &query };
        match self.get(&format!("{path}/{id}"), query) {
            Ok(json) => reference(kind, json).map(Some),
            Err(ApiError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The names of what a space has turned on, and with a `-` in front of what it turned off.
    pub(crate) fn features(&self, space: &str) -> Result<Vec<String>, ApiError> {
        let path = format!("/rest/api/3/project/{space}/features");
        let all = list(&mut self.get(&path, &[])?, "features")?;
        let name = |it: &Value| {
            let name = it["feature"].as_str()?;
            match it["state"].as_str()? {
                "ENABLED" => Some(name.to_string()),
                "DISABLED" => Some(format!("-{name}")),
                _ => None,
            }
        };
        Ok(all.iter().filter_map(name).collect())
    }

    /// Every gadget that someone can add on this site.
    pub(crate) fn gadget_kinds(&self) -> Result<Vec<Value>, ApiError> {
        list(
            &mut self.get(&format!("{DASHBOARDS}/gadgets"), &[])?,
            "gadgets",
        )
    }

    /// The gadgets of a dashboard, as Jira gives them.
    pub(crate) fn gadgets(&self, dashboard: &str) -> Result<Vec<Value>, ApiError> {
        let path = format!("{DASHBOARDS}/{dashboard}/gadget");
        list(&mut self.get(&path, &[])?, "gadgets")
    }

    /// What is stored with a gadget under this name. `None` when nothing is.
    pub(crate) fn gadget_property(
        &self,
        dashboard: &str,
        gadget: u64,
        name: &str,
    ) -> Result<Option<Value>, ApiError> {
        let path = format!("{DASHBOARDS}/{dashboard}/items/{gadget}/properties/{name}");
        match self.get(&path, &[]) {
            Ok(mut property) => Ok(Some(property["value"].take())),
            Err(ApiError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Ask for this before fetching lists, so [`unless_changed`](Client::unless_changed) can
    /// tell whether they are old by the time they are here.
    pub(crate) fn seen(&self, kinds: &[RefKind]) -> Seen {
        let changes = self.lock_changes();
        let count = |kind| changes.get(kind).copied().unwrap_or(0);
        kinds.iter().map(|kind| (*kind, count(kind))).collect()
    }

    /// Stores lists that were fetched, unless something in them was changed from here since.
    pub(crate) fn unless_changed<T>(&self, seen: &Seen, store: impl FnOnce() -> T) -> Option<T> {
        // Held while storing, so nobody can store a change in between.
        let changes = self.lock_changes();
        let same = |(kind, count): &(RefKind, u64)| changes.get(kind).unwrap_or(&0) == count;
        seen.iter().all(same).then(store)
    }

    /// Stores what came of a change, so older lists don't take its place.
    pub(crate) fn after_change<T>(&self, kind: RefKind, store: impl FnOnce() -> T) -> T {
        let mut changes = self.lock_changes();
        *changes.entry(kind).or_default() += 1;
        store()
    }

    /// Both at once: for a change of which the result was fetched again.
    pub(crate) fn change_unless_changed<T>(
        &self,
        seen: &Seen,
        kind: RefKind,
        store: impl FnOnce() -> T,
    ) -> Option<T> {
        let mut changes = self.lock_changes();
        let same = |(kind, count): &(RefKind, u64)| changes.get(kind).unwrap_or(&0) == count;
        if !seen.iter().all(same) {
            return None;
        }
        *changes.entry(kind).or_default() += 1;
        Some(store())
    }

    fn lock_changes(&self) -> std::sync::MutexGuard<'_, HashMap<RefKind, u64>> {
        let changes = self.shared.changes.lock();
        changes.unwrap_or_else(PoisonError::into_inner)
    }

    /// The fields and functions of JQL on this site.
    pub(crate) fn jql_words(&self) -> Result<JqlWords, ApiError> {
        let answer = self.get("/rest/api/3/jql/autocompletedata", &[])?;
        JqlWords::of(&answer).ok_or_else(|| ApiError::Unexpected("no words of JQL".into()))
    }

    /// The kind, filter, columns and limits of a board.
    pub(crate) fn board_configuration(&self, id: &str) -> Result<Value, ApiError> {
        self.get(&format!("/rest/agile/1.0/board/{id}/configuration"), &[])
    }

    pub(crate) fn custom_filters(&self, board_id: &str) -> Result<Vec<Value>, ApiError> {
        let path = format!("/rest/agile/1.0/board/{board_id}/quickfilter");
        self.pages(&path, "values", 50, &[])
    }

    /// What a team-managed space has turned on. Jira gives an error for other boards.
    pub(crate) fn board_features(&self, id: &str) -> Result<Vec<Value>, ApiError> {
        let mut answer = self.get(&format!("/rest/agile/1.0/board/{id}/features"), &[])?;
        list(&mut answer, "features")
    }

    /// The sprints of a board in these states, such as `active,future`.
    pub(crate) fn sprints_of(
        &self,
        board_id: &str,
        states: &str,
    ) -> Result<Vec<Reference>, ApiError> {
        let path = format!("/rest/agile/1.0/board/{board_id}/sprint");
        let all = self.pages(&path, "values", 50, &[("state", states)])?;
        let sprint = |json| reference(RefKind::Sprint, json);
        all.into_iter().map(sprint).collect()
    }

    /// Ids of the work items in the backlog of a team-managed board.
    pub(crate) fn backlog(&self, board_id: &str) -> Result<Vec<u64>, ApiError> {
        let path = format!("/rest/agile/1.0/board/{board_id}/backlog");
        let all = self.pages(&path, "issues", 1000, &[("fields", "id")])?;
        all.iter().map(work_item_id).collect()
    }

    /// The query of a saved filter.
    pub(crate) fn filter_jql(&self, id: &str) -> Result<String, ApiError> {
        text(&self.get(&format!("/rest/api/3/filter/{id}"), &[])?, "jql")
    }

    /// Ids of the work items that the filter of a board finds, and `jql` too when it's not
    /// empty. Also gives where the next page starts.
    pub fn board_items(
        &self,
        board_id: &str,
        jql: &str,
        next: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        self.items_in(board_id, "issue", jql, next)
    }

    /// The same for a list of the board, such as `backlog` or `sprint/5/issue`.
    pub fn items_in(
        &self,
        board_id: &str,
        part: &str,
        jql: &str,
        next: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        let path = format!("/rest/software/1.0/board/{board_id}/{part}");
        let mut query = vec![("fields", "id"), ("maxResults", "5000")];
        query.extend((!jql.is_empty()).then_some(("jql", jql)));
        query.extend(next.map(|token| ("nextPageToken", token)));
        let mut answer = self.get(&path, &query)?;
        let ids = list(&mut answer, "issues")?;
        let ids = ids.iter().map(work_item_id).collect::<Result<_, _>>()?;
        Ok((ids, answer["nextPageToken"].as_str().map(String::from)))
    }

    /// The open epics of a board. They aren't among its work items.
    pub(crate) fn board_epics(&self, board_id: &str) -> Result<Vec<u64>, ApiError> {
        let path = format!("/rest/agile/1.0/board/{board_id}/epic");
        let all = self.pages(&path, "values", 50, &[("done", "false")])?;
        Ok(all.iter().filter_map(|it| it["id"].as_u64()).collect())
    }

    pub(crate) fn whole_list(&self, path: &str) -> Result<Vec<Value>, ApiError> {
        match self.get(path, &[])? {
            Value::Array(all) => Ok(all),
            _ => Err(ApiError::Unexpected("no list".into())),
        }
    }

    pub(crate) fn pages(
        &self,
        path: &str,
        name: &str,
        max: usize,
        query: &[(&str, &str)],
    ) -> Result<Vec<Value>, ApiError> {
        let mut all = Vec::new();
        loop {
            let (start, max) = (all.len().to_string(), max.to_string());
            let mut query = query.to_vec();
            query.extend([("startAt", &*start), ("maxResults", &*max)]);
            let mut answer = self.get(path, &query)?;
            let page = list(&mut answer, name)?;
            let empty = page.is_empty();
            all.extend(page);
            let total = answer["total"].as_u64();
            let last = answer["isLast"].as_bool().unwrap_or(false)
                || total.is_some_and(|total| all.len() as u64 >= total);
            if empty || last {
                return Ok(all);
            }
        }
    }

    pub(crate) fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, ApiError> {
        let request = self
            .agent
            .get(format!("{}{path}", self.base))
            .query_pairs(query.iter().copied())
            .header("Authorization", &self.authorization)
            .header("Accept", "application/json");
        for_reading(self.ask(|| request.call()))
    }

    /// The whole address of a path on the site.
    pub(crate) fn address(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The bytes behind a path. It has to come from the site itself, because we follow no
    /// redirects.
    pub(crate) fn file(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let request = self
            .agent
            .get(format!("{}{path}", self.base))
            .query("redirect", "false")
            .header("Authorization", &self.authorization)
            .config()
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_global(Some(FILE_TIMEOUT))
            .build();
        self.ask_up_to(MAX_FILE, || request.call())
            .map_err(reading_error)
    }

    /// The bytes behind a path that sends us to another server for them, as Confluence does. The
    /// login doesn't go along to that one.
    pub(crate) fn file_elsewhere(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let request = self
            .agent
            .get(format!("{}{path}", self.base))
            .header("Authorization", &self.authorization);
        let mut there = None;
        let answer = self.ask_up_to(MAX_ADDRESS, || {
            let answer = request.call();
            if let Ok(answer) = &answer
                && answer.status().is_redirection()
            {
                let address = answer.headers().get("Location");
                there = address.and_then(|it| it.to_str().ok()).map(String::from);
            }
            answer
        });
        let Some(there) = there else {
            return match answer {
                Ok(_) => Err(ApiError::Unexpected("a file without its address".into())),
                Err(failed) => Err(reading_error(failed)),
            };
        };
        let is_safe = there.starts_with("https://") || !self.agent.config().https_only();
        if !is_safe {
            return Err(ApiError::Unexpected("a file at an unsafe address".into()));
        }
        let request = self
            .agent
            .get(&there)
            .config()
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_global(Some(FILE_TIMEOUT))
            .build();
        // Another server, so when it is busy, that says nothing about the site.
        read(request.call(), MAX_FILE).map_err(reading_error)
    }

    /// A profile picture. Follows no redirect, because that can go to another company.
    pub(crate) fn avatar(&self, address: &str) -> Result<Vec<u8>, ApiError> {
        if !avatars::may_ask(address, &self.base) {
            return Err(ApiError::NotAllowed);
        }
        let mut request = self.agent.get(address);
        let answer = match self.login_for(address) {
            Some(login) => {
                request = request.header("Authorization", login);
                self.ask_up_to(avatars::LARGEST, || request.call())
            }
            // Another server, so when it is busy, that says nothing about Jira.
            None => read(request.call(), avatars::LARGEST),
        };
        answer.map_err(reading_error)
    }

    /// The token, for an address on the site itself.
    fn login_for(&self, address: &str) -> Option<&str> {
        avatars::is_on_site(address, &self.base).then_some(&*self.authorization)
    }

    /// Adds a file at the address of a list of files, and gives what the site says of it. `bytes`
    /// has to give exactly `size` of them. Takes as long as it needs, while bytes go out.
    pub(crate) fn upload(
        &self,
        path: &str,
        name: &str,
        size: u64,
        bytes: &mut dyn Read,
    ) -> Result<Value, Failed> {
        // Random, because the file can hold any text.
        let line = format!("jirst-{}", new_mark());
        // Jira finds out by itself what kind of file it is.
        let head = format!(
            "--{line}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        );
        let tail = format!("\r\n--{line}--\r\n");
        let length = head.len() as u64 + size + tail.len() as u64;
        let mut body = head.as_bytes().chain(bytes).chain(tail.as_bytes());
        let request = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Authorization", &self.authorization)
            .header("Accept", "application/json")
            .header("X-Atlassian-Token", "no-check")
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={line}"),
            )
            .header("Content-Length", length)
            .config()
            .timeout_global(None)
            .timeout_per_write(Some(self.quiet))
            .timeout_recv_response(Some(UPLOAD_ANSWER))
            .build();
        let answer = self.ask(|| request.send(SendBody::from_reader(&mut body)))?;
        serde_json::from_slice(&answer)
            .map_err(|_| Failed::new(ApiError::Unexpected("not JSON".into()), true))
    }

    /// The id that Atlassian's media store has for an attachment, for a picture in a text. Jira
    /// tells it only in the address that it sends us to, and nobody promises what that looks like.
    /// So this doesn't go there, and gives `None` when it can't read it.
    pub(crate) fn media_id(&self, attachment: &str) -> Result<Option<String>, ApiError> {
        let path = format!("/rest/api/3/attachment/content/{attachment}");
        let request = self
            .agent
            .get(format!("{}{path}", self.base))
            .header("Authorization", &self.authorization);
        let mut media = None;
        let answer = self.ask_up_to(MAX_ADDRESS, || {
            let answer = request.call();
            if let Ok(answer) = &answer {
                let address = answer.headers().get("Location");
                media = address.and_then(|it| media_in(it.to_str().ok()?));
            }
            answer
        });
        match answer.map_err(|failed| failed.error) {
            Err(error @ (ApiError::SignIn | ApiError::SlowDown { .. } | ApiError::Offline)) => {
                Err(error)
            }
            _ => Ok(media),
        }
    }

    /// A question that is too long for an address.
    pub(crate) fn post(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.post_for(path, body)
    }

    /// The same for a long answer, of which only a part is needed.
    pub(crate) fn post_for<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<T, ApiError> {
        let request = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Authorization", &self.authorization)
            .header("Accept", "application/json");
        for_reading(self.ask(|| request.send_json(body)))
    }

    /// A request that changes something. The answer can be empty. Any 4xx is `Refused`, with
    /// what Jira says about it.
    pub(crate) fn change(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        let request = Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header("Authorization", &self.authorization)
            .header("Accept", "application/json");
        let not_sent = |_| {
            Failed::new(
                ApiError::Unexpected("a request we can't send".into()),
                false,
            )
        };
        let answer = match body {
            Some(body) => {
                let request = request.header("Content-Type", "application/json");
                let request = request.body(body.to_string()).map_err(not_sent)?;
                self.ask(|| self.agent.run(request))?
            }
            None => {
                let request = request.body(()).map_err(not_sent)?;
                self.ask(|| self.agent.run(request))?
            }
        };
        if answer.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        let not_json = |_| Failed::new(ApiError::Unexpected("not JSON".into()), true);
        serde_json::from_slice(&answer).map_err(not_json)
    }

    fn ask(
        &self,
        send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Vec<u8>, Failed> {
        self.ask_up_to(MAX_ANSWER, send)
    }

    /// Sends a request, unless Jira asked us to wait, and reads the answer.
    fn ask_up_to(
        &self,
        max: u64,
        send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Vec<u8>, Failed> {
        let until = *self.lock_wait();
        let left = until.map(|until| until.saturating_duration_since(Instant::now()));
        if let Some(wait) = left.filter(|wait| !wait.is_zero()) {
            return Err(Failed::new(ApiError::SlowDown { wait }, false));
        }
        let answer = read(send(), max);
        if let Err(Failed {
            error: ApiError::SlowDown { wait },
            ..
        }) = &answer
        {
            *self.lock_wait() = Instant::now().checked_add(*wait);
        }
        answer
    }

    fn lock_wait(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.shared
            .wait_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The moves that the workflow allows from this status.
pub(crate) struct Moves {
    pub item: u64,
    pub status: String,
    pub all: Vec<Transition>,
}

/// The id in `/file/<id>/binary`, when it looks like one.
fn media_in(address: &str) -> Option<String> {
    let path = address.split(['?', '#']).next()?;
    let id = path.split_once("/file/")?.1.split('/').next()?;
    let parts: Vec<&str> = id.split('-').collect();
    let is_hex = |part: &&str| part.bytes().all(|c| c.is_ascii_hexdigit());
    let lengths: Vec<usize> = parts.iter().map(|part| part.len()).collect();
    (lengths == [8, 4, 4, 4, 12] && parts.iter().all(is_hex)).then(|| id.into())
}

fn reading_error(failed: Failed) -> ApiError {
    match failed.error {
        ApiError::Refused { status: 403, .. } => ApiError::NotAllowed,
        ApiError::Refused { status: 404, .. } => ApiError::NotFound,
        error => error,
    }
}

fn for_reading<T: DeserializeOwned>(answer: Result<Vec<u8>, Failed>) -> Result<T, ApiError> {
    let answer = answer.map_err(reading_error)?;
    serde_json::from_slice(&answer).map_err(|_| ApiError::Unexpected("not JSON".into()))
}

/// Jira says how many seconds, and GraphQL until when, with or without the seconds in it.
fn wait_in(text: &str, now: DateTime<Utc>) -> Option<Duration> {
    if let Ok(seconds) = text.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let until = DateTime::parse_from_rfc3339(text).map(|it| it.to_utc());
    let until = until
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%MZ").map(|it| it.and_utc()));
    // Clocks differ, so it can be over already here.
    let wait = (until.ok()? - now).to_std().unwrap_or_default();
    Some(wait.max(Duration::from_secs(1)))
}

fn read(answer: Result<Response<Body>, ureq::Error>, max: u64) -> Result<Vec<u8>, Failed> {
    let mut answer = answer.map_err(connection_error)?;
    let status = answer.status().as_u16();
    let wait = answer.headers().get("Retry-After");
    let wait = wait.and_then(|value| wait_in(value.to_str().ok()?.trim(), Utc::now()));
    let mut body = || {
        let body = answer.body_mut();
        if body.content_length().is_some_and(|length| length > max) {
            return Err(ureq::Error::BodyExceedsLimit(max));
        }
        body.with_config().limit(max).read_to_vec()
    };
    let (mut fields, mut code) = (Vec::new(), None);
    let code_in = |body: &Value| body["errors"][0]["code"].as_str().map(String::from);
    let error = match (status, wait) {
        (200..=299, _) => {
            return body().map_err(|error| Failed {
                may_have_arrived: true,
                ..connection_error(error)
            });
        }
        (401, _) => ApiError::SignIn,
        (429, wait) => ApiError::SlowDown {
            wait: wait.unwrap_or(DEFAULT_WAIT),
        },
        (503, Some(wait)) => ApiError::SlowDown { wait },
        (500..=599, _) => {
            let body = body().unwrap_or_default();
            code = serde_json::from_slice(&body)
                .ok()
                .as_ref()
                .and_then(code_in);
            ApiError::Offline
        }
        (400..=499, _) => {
            let body = body().unwrap_or_default();
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            code = code_in(&body);
            let per_field = body["errors"].as_object().into_iter().flatten();
            fields = per_field
                .filter_map(|(field, message)| Some((field.clone(), message.as_str()?.into())))
                .collect();
            ApiError::Refused {
                status,
                messages: messages(&body),
            }
        }
        _ => ApiError::Unexpected(format!("status {status}")),
    };
    Err(Failed {
        error,
        may_have_arrived: !(400..=499).contains(&status),
        fields,
        code,
    })
}

/// What Jira says is wrong, in general and per field.
pub(crate) fn messages(answer: &Value) -> Vec<String> {
    let general = answer["errorMessages"].as_array().into_iter().flatten();
    let errors = &answer["errors"];
    let per_field = errors.as_object().into_iter().flat_map(|it| it.values());
    // Requests for many work items at once have a list, or one of these per kind of error.
    let bulk = errors.as_array().into_iter().flatten();
    let bulk = bulk.chain(per_field.clone());
    // Confluence calls it a title.
    let bulk = bulk.flat_map(|it| [&it["message"], &it["title"]]);
    // The old API of Confluence has these, or one message behind the name of a class.
    let said = answer["data"]["errors"].as_array().into_iter().flatten();
    let said: Vec<_> = said
        .map(|it| &it["message"]["translation"])
        .filter(|it| it.as_str().is_some_and(|it| !it.is_empty()))
        .collect();
    let is_old = answer["statusCode"].is_u64() && said.is_empty();
    let old = said.into_iter().chain(is_old.then_some(&answer["message"]));
    let all = general.chain(per_field).chain(bulk).chain(old);
    let mut messages = Vec::new();
    for message in all.filter_map(Value::as_str) {
        let class = message.split_once("Exception: ");
        let class = class.filter(|(name, _)| name.contains('.') && !name.contains(' '));
        let message = class.map_or(message, |it| it.1);
        // Jira can say the same about two fields, such as `parent` and `parentId`.
        if !messages.iter().any(|it| it == message) {
            messages.push(message.to_string());
        }
    }
    messages
}

/// Gives everything that goes wrong before there is a connection its own error. Otherwise it
/// looks the same as a connection that was lost while Jira was at work.
#[derive(Debug)]
struct Connecting<T>(T);

fn no_connection(error: ureq::Error) -> ureq::Error {
    match error {
        ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound => {
            ureq::Error::ConnectionFailed
        }
        error => error,
    }
}

impl Resolver for Connecting<DefaultResolver> {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        self.0.resolve(uri, config, timeout).map_err(no_connection)
    }
}

impl Connector for Connecting<DefaultConnector> {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        self.0.connect(details, chained).map_err(no_connection)
    }
}

fn connection_error(error: ureq::Error) -> Failed {
    let never_connected = matches!(
        error,
        ureq::Error::ConnectionFailed
            | ureq::Error::ConnectProxyFailed(_)
            | ureq::Error::Tls(_)
            | ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect)
    );
    let (error, never_sent) = match error {
        ureq::Error::BodyExceedsLimit(_) => (ApiError::Unexpected("too much data".into()), false),
        ureq::Error::RequireHttpsOnly(_) | ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            (ApiError::Unexpected("a request we can't send".into()), true)
        }
        _ => (ApiError::Offline, never_connected),
    };
    Failed::new(error, !never_sent)
}

pub(crate) fn reference(kind: RefKind, json: Value) -> Result<Reference, ApiError> {
    let id = match &json["id"] {
        Value::Number(id) => id.to_string(),
        _ => text(&json, "id")?,
    };
    let name = text(&json, "name")?;
    Ok(Reference {
        kind,
        id,
        name,
        json,
    })
}

pub(crate) fn text(value: &Value, name: &str) -> Result<String, ApiError> {
    let missing = || ApiError::Unexpected(format!("no {name}"));
    value[name].as_str().map(String::from).ok_or_else(missing)
}

pub(crate) fn work_item_id(item: &Value) -> Result<u64, ApiError> {
    let id = item["id"].as_str().and_then(|id| id.parse().ok());
    id.ok_or_else(|| ApiError::Unexpected("a work item without id".into()))
}

pub(crate) fn list(value: &mut Value, name: &str) -> Result<Vec<Value>, ApiError> {
    match value[name].take() {
        Value::Array(list) => Ok(list),
        _ => Err(ApiError::Unexpected(format!("no {name}"))),
    }
}

/// Removes empty fields, and every size of someone's picture but one.
pub(crate) fn drop_empty(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if let Some(Value::Object(sizes)) = fields.get_mut("avatarUrls") {
                sizes.retain(|size, _| size == "48x48");
            }
            fields.retain(|_, value| !value.is_null());
            fields.values_mut().for_each(drop_empty);
        }
        Value::Array(list) => list.iter_mut().for_each(drop_empty),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::Duration as Age;
    use serde_json::json;

    use super::*;
    use crate::{
        fake_jira::{ACCOUNT_ID, FakeJira, TOKEN, item},
        model::{RefKind, Reference},
        site::SiteUrl,
    };

    #[test]
    fn sends_basic_auth() {
        let account = FakeJira::start().client().myself().unwrap();
        assert_eq!(account.account_id, ACCOUNT_ID);
        assert_eq!(account.display_name, "Sam Sample");
    }

    #[test]
    fn bad_token_is_sign_in_error() {
        let fake = FakeJira::start();
        fake.set_token_valid(false);
        assert_eq!(fake.client().myself(), Err(ApiError::SignIn));
    }

    #[test]
    fn rate_limit_gives_wait_time() {
        let fake = FakeJira::start();
        for (headers, seconds) in [(&[("Retry-After", "7")][..], 7), (&[][..], 30)] {
            fake.fail_next(429, headers);
            let wait = Duration::from_secs(seconds);
            assert_eq!(fake.client().myself(), Err(ApiError::SlowDown { wait }));
        }
    }

    #[test]
    fn server_error_is_offline() {
        let fake = FakeJira::start();
        fake.fail_next(503, &[]);
        assert_eq!(fake.client().myself(), Err(ApiError::Offline));

        // A port that was free a moment ago. Low ports can hang instead of refusing.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let mut credentials = fake.credentials();
        credentials.site = SiteUrl::for_tests(&address);
        let nobody = Client::for_tests(credentials);
        assert_eq!(nobody.myself(), Err(ApiError::Offline));
    }

    #[test]
    fn refusal_keeps_jiras_reason() {
        let fake = FakeJira::start();
        let body = r#"{"errorMessages":["No such field"],"errors":{"duedate":"Not a date","due":"Not a date"}}"#;
        fake.fail_next_with(400, &[], body);
        let messages = vec!["No such field".to_string(), "Not a date".to_string()];
        let old = json!({"statusCode": 400, "message": "com.example.BadException: Not here"});
        assert_eq!(super::messages(&old), ["Not here"]);
        let translated = json!({"message": {"translation": "The key is taken"}});
        let old = json!({"statusCode": 400, "message": "com.example.BadException: No",
            "data": {"errors": [translated]}});
        assert_eq!(super::messages(&old), ["The key is taken"]);
        let expected = ApiError::Refused {
            status: 400,
            messages,
        };
        assert_eq!(fake.client().myself(), Err(expected));
    }

    #[test]
    fn does_not_follow_redirects() {
        let (fake, elsewhere) = (FakeJira::start(), FakeJira::start());
        let target = format!("{}/rest/api/3/myself", elsewhere.address());
        fake.fail_next(302, &[("Location", &target)]);
        assert!(matches!(
            fake.client().myself(),
            Err(ApiError::Unexpected(_))
        ));
        assert_eq!(elsewhere.requests(), Vec::<String>::new());
    }

    #[test]
    fn gets_all_comments() {
        let fake = FakeJira::start();
        let mut raw = item(1, Age::zero());
        let comments: Vec<_> = (1..=120).map(|id| json!({"id": id.to_string()})).collect();
        raw["fields"]["comment"] = json!({"comments": comments});
        fake.set_items(vec![raw]);

        let items = fake.client().work_items(&[1]).unwrap();
        let comments = items[0].fields["comment"]["comments"].as_array().unwrap();
        let ids: Vec<_> = comments.iter().map(|c| c["id"].as_str().unwrap()).collect();
        let expected: Vec<_> = (1..=120).map(|id| id.to_string()).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn missing_comments_are_only_accepted_while_signed_in() {
        let fake = FakeJira::start();
        let mut raw = item(1, Age::zero());
        raw["fields"]["comment"] = json!({"comments": [{"id": "9"}], "total": 50});
        // Deleted since the search: nothing more to get.
        let short = fake.client().complete(raw.clone()).unwrap();
        assert_eq!(
            short.fields["comment"]["comments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // A dead token gets the same 404.
        fake.set_token_valid(false);
        assert_eq!(fake.client().complete(raw), Err(ApiError::SignIn));
    }

    #[test]
    fn jira_content_never_in_debug() {
        let fake = FakeJira::start();
        let item = fake.client().complete(item(1, Age::zero())).unwrap();
        let reference = Reference {
            kind: RefKind::Space,
            id: "1".into(),
            name: "Made-up space".into(),
            json: json!({"name": "Made-up space"}),
        };
        let page = Page {
            items: vec![item.fields.clone()],
            next: None,
        };
        let refused = ApiError::Refused {
            status: 400,
            messages: vec!["Made-up reason".into()],
        };
        let text = format!("{item:?} {reference:?} {page:?} {refused:?}");
        assert!(!text.contains("Made-up"), "{text}");
        assert!(text.contains("AB-1") && text.contains("400"), "{text}");
    }

    #[test]
    fn no_token_goes_along() {
        let fake = FakeJira::start();
        let client = fake.client();
        let own = format!("{}/avatar/1", fake.address());
        assert_eq!(client.login_for(&own), Some(&*client.authorization));
        // The site only answers this with the token.
        let me = client.avatar(&format!("{}/rest/api/3/myself", fake.address()));
        assert!(String::from_utf8(me.unwrap()).unwrap().contains(ACCOUNT_ID));
        for other in [
            "https://x.atl-paas.net/1".to_string(),
            format!("{}.example.com/1", fake.address()),
            format!("{}@example.com/1", fake.address()),
        ] {
            assert_eq!(client.login_for(&other), None, "{other}");
        }
    }

    #[test]
    fn drops_empty_fields() {
        let mut raw = item(1, Age::zero());
        raw["fields"]["duedate"] = json!(null);
        raw["fields"]["assignee"] = json!({
            "displayName": "Kim", "timeZone": null,
            "avatarUrls": {"16x16": "small", "48x48": "big"},
        });
        let item = FakeJira::start().client().complete(raw).unwrap();
        assert!(item.fields.get("duedate").is_none());
        assert_eq!(
            item.fields["assignee"],
            json!({"displayName": "Kim", "avatarUrls": {"48x48": "big"}})
        );
    }

    #[test]
    fn reads_all_pages_of_boards() {
        let fake = FakeJira::start();
        let boards = (1..=120).map(|id| json!({"id": id, "name": format!("Board {id}")}));
        fake.set_references(RefKind::Board, boards.collect());
        let boards = fake.client().references(RefKind::Board).unwrap();
        assert_eq!(boards.len(), 120);
        assert_eq!((&*boards[119].id, &*boards[119].name), ("120", "Board 120"));
        assert_eq!(fake.requests().len(), 3);
    }

    #[test]
    fn fetches_work_items_per_hundred() {
        let fake = FakeJira::start();
        fake.set_items((1..=250).map(|id| item(id, Age::zero())).collect());
        let ids: Vec<u64> = (1..=250).collect();
        assert_eq!(fake.client().work_items(&ids).unwrap().len(), 250);
        assert_eq!(fake.requests().len(), 3);
    }

    #[test]
    fn token_never_in_debug() {
        let text = format!("{:?}", FakeJira::start().credentials());
        assert!(!text.contains(TOKEN), "{text}");
    }
}
