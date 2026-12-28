//! Goals and Atlassian projects. They don't live in Jira: a work item has only their ids, and
//! Atlassian's GraphQL gives the rest. Jira itself takes a project like any other field. Goals go
//! through GraphQL, because Jira accepts them and then does nothing.

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::{
    api::{ApiError, Client, DEFAULT_WAIT, text},
    edits::Person,
    facts::{self, Named},
    model::{RefKind, Reference},
    store::{Store, StoreError, save_facts, save_references, work_item_in_jira},
    sync::{RETRY_PART, SyncError, SyncEvent, Syncer},
};

pub(crate) const GRAPHQL: &str = "/gateway/api/graphql";
/// What every id of a goal or project starts with. The id of the site comes next.
const OURS: &str = "ari:cloud:townsquare:";
/// What Atlassian says on a site where nobody opened Goals.
const NOT_ACTIVE: &str = "Could not find activation id record";
/// How many names Jirst asks for in one request.
const AT_ONCE: usize = 50;
/// How many a search gives.
const FOUND: u32 = 30;
/// When the names of all goals and projects in use came in.
const NAMES_AT: &str = "sync.homes_at";
const NAMES_EVERY: chrono::TimeDelta = chrono::TimeDelta::days(1);
/// The work items with a goal or a project.
const WITH_HOMES: &str = "SELECT id, fields FROM work_item WHERE instr(fields, ?1)";
/// How long Jirst leaves it when Atlassian refuses to give names.
const REFUSED_KEEP: Duration = Duration::from_secs(60 * 60);
/// What goals and projects both have.
const PARTS: &str = "id key name url owner { ... on AtlassianAccountUser { accountId name } }";

/// Which of the two something is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HomeKind {
    Goal,
    Project,
}

impl HomeKind {
    pub const ALL: [HomeKind; 2] = [HomeKind::Goal, HomeKind::Project];

    /// By the id of a goal or project. `None` for the id of anything else.
    pub fn of(id: &str) -> Option<HomeKind> {
        let kind = id.strip_prefix(OURS)?.split([':', '/']).nth(1)?;
        HomeKind::ALL.into_iter().find(|it| it.word() == kind)
    }

    /// What one is called that is gone, hidden from this person, or too new to have its name here.
    pub fn unknown(self) -> &'static str {
        match self {
            HomeKind::Goal => "Unknown goal",
            HomeKind::Project => "Unknown Atlassian project",
        }
    }

    /// What people see on a site without them.
    pub fn not_used(self) -> &'static str {
        match self {
            HomeKind::Goal => "Your site doesn't use Goals yet",
            HomeKind::Project => "Your site doesn't use Atlassian projects yet",
        }
    }

    pub fn list(self) -> RefKind {
        match self {
            HomeKind::Goal => RefKind::Goal,
            HomeKind::Project => RefKind::AtlassianProject,
        }
    }

    /// What people call one.
    pub fn word_for(self) -> &'static str {
        match self {
            HomeKind::Goal => "goal",
            HomeKind::Project => "Atlassian project",
        }
    }

    /// The type of the field, at the end of its full name.
    pub fn field_type(self) -> &'static str {
        match self {
            HomeKind::Goal => "goals",
            HomeKind::Project => "atlas-project",
        }
    }

    /// What its id and its address both have in them.
    fn word(self) -> &'static str {
        match self {
            HomeKind::Goal => "goal",
            HomeKind::Project => "project",
        }
    }

    /// The two APIs call the same things by other names.
    fn parts(self) -> String {
        match self {
            HomeKind::Goal => {
                format!("{PARTS} status {{ value }} targetDate {{ dateRange {{ end }} }}")
            }
            HomeKind::Project => {
                format!(
                    "{PARTS} status: state {{ value }} targetDate: dueDate {{ dateRange {{ end }} }}"
                )
            }
        }
    }
}

/// A goal, or an Atlassian project.
#[derive(Clone, PartialEq, Eq)]
pub struct Goal {
    pub id: String,
    /// Such as `ABC-12`.
    pub key: String,
    pub name: String,
    pub url: String,
    /// Such as `on_track`.
    pub status: Option<String>,
    pub target: Option<NaiveDate>,
    pub owner: Option<Person>,
}

/// Without the name, so it can't end up in a log.
impl std::fmt::Debug for Goal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Goal({})", self.key)
    }
}

impl Goal {
    fn of(node: &Value) -> Result<Goal, ApiError> {
        let end = node["targetDate"]["dateRange"]["end"].as_str();
        let owner = &node["owner"];
        Ok(Goal {
            id: text(node, "id")?,
            key: text(node, "key")?,
            name: text(node, "name")?,
            url: text(node, "url")?,
            status: node["status"]["value"].as_str().map(String::from),
            target: end.and_then(|end| facts::date(end.get(..10)?)),
            owner: owner["accountId"].as_str().map(|id| Person {
                id: id.into(),
                name: owner["name"].as_str().unwrap_or_default().into(),
                email: None,
            }),
        })
    }

    /// As a work item has it. Jira gives only the id, and the local copy adds the rest.
    pub fn json(&self) -> Value {
        json!({"id": self.id, "key": self.key, "name": self.name, "url": self.url,
            "status": self.status, "target": self.target,
            "owner": self.owner.as_ref().map(Person::json)})
    }

    /// Reads what [`Goal::json`] gives. `None` while its name isn't here yet.
    pub fn read(value: &Value) -> Option<Goal> {
        let text = |name: &str| value[name].as_str().map(String::from);
        is_id(value["id"].as_str()?).then_some(())?;
        Some(Goal {
            id: text("id")?,
            key: text("key")?,
            name: text("name")?,
            url: text("url")?,
            status: text("status"),
            target: value["target"].as_str().and_then(facts::date),
            owner: Person::of(&value["owner"]),
        })
    }

    fn reference(&self, kind: HomeKind) -> Reference {
        Reference {
            kind: kind.list(),
            id: self.id.clone(),
            name: self.name.clone(),
            json: self.json(),
        }
    }
}

/// Whether this is the id of a goal or an Atlassian project.
pub(crate) fn is_id(id: &str) -> bool {
    id.starts_with(OURS)
}

/// The ids of goals and projects in a value of a work item.
fn ids_in(value: &Value) -> impl Iterator<Item = &str> {
    let all = match value {
        Value::Array(all) => all.as_slice(),
        one => std::slice::from_ref(one),
    };
    let ids = all.iter().filter_map(|it| it["id"].as_str());
    ids.filter(|id| is_id(id))
}

/// The ids of the goals and projects in the stored fields of a work item.
fn homes_of(fields: &str) -> Vec<String> {
    // Sync brings a damaged one back when it changes.
    let fields: Value = serde_json::from_str(fields).unwrap_or_default();
    let fields = fields.as_object().into_iter().flatten();
    let ids = fields.flat_map(|it| ids_in(it.1)).map(String::from);
    ids.collect()
}

/// Adds the names and statuses that Jira leaves out.
pub(crate) fn fill_in(db: &Connection, fields: &mut Value) -> Result<(), StoreError> {
    for value in fields.as_object_mut().into_iter().flat_map(Map::values_mut) {
        if ids_in(value).next().is_none() {
            continue;
        }
        let all = match value {
            Value::Array(all) => all.as_mut_slice(),
            one => std::slice::from_mut(one),
        };
        for one in all {
            let sql = "SELECT json FROM reference WHERE kind IN ('goal', 'atlassian_project')
                       AND id = ?1";
            let id = one["id"].as_str().unwrap_or_default();
            let mut query = db.prepare_cached(sql)?;
            let known: Option<String> = query.query_row([id], |row| row.get(0)).optional()?;
            if let Some(known) = known {
                *one = serde_json::from_str(&known).map_err(|_| StoreError::Damaged)?;
            }
        }
    }
    Ok(())
}

/// The fields that hold goals. A site has one.
pub(crate) fn is_goals(db: &Connection, field: &str) -> Result<bool, StoreError> {
    let sql = "SELECT 1 FROM reference WHERE kind = 'field' AND id = ?1
               AND json_extract(json, '$.schema.custom') LIKE '%:goals'";
    Ok(db.prepare_cached(sql)?.exists([field])?)
}

fn request(name: &str, query: &str, variables: &Value) -> Value {
    json!({"operationName": name, "query": query, "variables": variables})
}

/// Links and unlinks goals in one request. Doing it again changes nothing. `None` when one of them
/// isn't a goal.
// ponytail: Jira takes 50 of each at once and refuses more. Split them when someone has that many.
pub(crate) fn link_body(item: u64, add: &[Value], remove: &[Value]) -> Option<Value> {
    let links = |goals: &[Value]| {
        let link = |goal: &Value| {
            let id = goal["id"].as_str().filter(|id| is_id(id))?;
            let site = id.strip_prefix(OURS)?.split(':').next()?;
            Some(json!({"from": format!("ari:cloud:jira:{site}:issue/{item}"), "to": id}))
        };
        let all: Option<Vec<Value>> = goals.iter().map(link).collect();
        Some(json!({"relationships": all?}))
    };
    let query = "mutation Link($add: TownsquareCreateRelationshipsInput!, \
                 $remove: TownsquareDeleteRelationshipsInput!) { townsquare { \
                 add: createRelationships(input: $add) { ...Done } \
                 remove: deleteRelationships(input: $remove) { ...Gone } } } \
                 fragment Done on TownsquareCreateRelationshipsPayload { success relationships { to } \
                 errors { message extensions { statusCode errorType } } } \
                 fragment Gone on TownsquareDeleteRelationshipsPayload { success relationships { to } \
                 errors { message extensions { statusCode errorType } } }";
    let variables = json!({"add": links(add)?, "remove": links(remove)?});
    Some(request("Link", query, &variables))
}

/// What went wrong in an answer that looks fine from the outside.
fn trouble(error: &Value) -> ApiError {
    let message = error["message"].as_str().unwrap_or_default();
    let extensions = &error["extensions"];
    let status = extensions["statusCode"].as_u64().unwrap_or(400) as u16;
    let ours = match extensions["errorType"].as_str() {
        _ if message.contains(NOT_ACTIVE) => Some(HomeKind::Goal.not_used()),
        Some("PERMISSION_DENIED") => Some("You can't link goals to this work item"),
        // Jira says the same for a goal that is gone and for one that they can't see.
        Some("INVALID_USER_PERMISSIONS") => Some("This goal is gone, or you can't see it any more"),
        _ => None,
    };
    match (status, ours) {
        (_, Some(ours)) => ApiError::Refused {
            status,
            messages: vec![ours.into()],
        },
        // The token itself is fine, or there was no answer like this.
        (401, _) => ApiError::NotAllowed,
        (429, _) => ApiError::SlowDown { wait: DEFAULT_WAIT },
        (404, _) => ApiError::NotFound,
        (500.., _) => ApiError::Offline,
        _ => ApiError::Refused {
            status,
            messages: Vec::from_iter((!message.is_empty()).then(|| message.into())),
        },
    }
}

/// Why an answer to a change says that not all of it was done. `None` when it was.
pub(crate) fn not_done(answer: &Value) -> Option<ApiError> {
    if let Some(error) = answer["errors"].as_array().and_then(|all| all.first()) {
        return Some(trouble(error));
    }
    let data = &answer["data"];
    let parts = data.get("townsquare").unwrap_or(data).as_object();
    let Some(parts) = parts.filter(|parts| !parts.is_empty()) else {
        return Some(ApiError::Unexpected("no data".into()));
    };
    let failed = parts.values().find(|part| part["success"] != true)?;
    Some(trouble(&failed["errors"][0]))
}

/// The ids of the goals that were linked or unlinked, whatever happened to the others.
pub(crate) fn done(answer: &Value) -> Vec<String> {
    let parts = answer["data"]["townsquare"].as_object();
    let links = parts.into_iter().flatten();
    let links = links.filter_map(|(_, part)| part["relationships"].as_array());
    let ids = links.flatten().filter_map(|link| link["to"].as_str());
    ids.map(String::from).collect()
}

/// The key in the address of a goal, or a text that can only be a key.
fn key_in(kind: HomeKind, typed: &str) -> Option<&str> {
    let typed = typed.trim();
    let key = match typed.split_once("://") {
        Some((_, address)) => {
            let path = address.split(['?', '#']).next()?;
            let mut parts = path.split('/').skip_while(|part| *part != kind.word());
            parts.nth(1)?
        }
        None => typed,
    };
    let (space, number) = key.rsplit_once('-')?;
    let is_key = !space.is_empty()
        && space.bytes().all(|it| it.is_ascii_alphanumeric())
        && !number.is_empty()
        && number.bytes().all(|it| it.is_ascii_digit());
    is_key.then_some(key)
}

/// A search for these words in the name. What someone types stays text.
fn search_for(words: &str) -> String {
    let words = words.trim().replace('\\', "\\\\").replace('"', "\\\"");
    match words.is_empty() {
        true => String::new(),
        false => format!("name LIKE \"{words}\""),
    }
}

impl Client {
    /// Asks Atlassian's GraphQL, at the address of the site. An error in an answer that is fine
    /// otherwise is an error here too.
    pub(crate) fn graphql(
        &self,
        name: &str,
        query: &str,
        variables: &Value,
    ) -> Result<Value, ApiError> {
        let mut answer: Value = self.post(GRAPHQL, &request(name, query, variables))?;
        match answer["errors"].as_array().and_then(|all| all.first()) {
            Some(error) => Err(trouble(error)),
            None => Ok(answer["data"].take()),
        }
    }

    /// How goals and projects call this site.
    fn home_site(&self) -> Result<String, ApiError> {
        Ok(format!("{OURS}:site/{}", self.cloud()?))
    }

    /// The id of the site.
    pub(crate) fn cloud(&self) -> Result<&str, ApiError> {
        if let Some(known) = self.cloud_id().get() {
            return Ok(known);
        }
        let query = "query Site($h: [String!]!) { tenantContexts(hostNames: $h) { cloudId } }";
        let answer = self.graphql("Site", query, &json!({"h": [self.host()]}))?;
        let found = text(&answer["tenantContexts"][0], "cloudId")?;
        Ok(self.cloud_id().get_or_init(|| found))
    }

    pub(crate) fn goals(&self, kind: HomeKind, typed: &str) -> Result<Vec<Goal>, ApiError> {
        let mut found = self.find_homes(kind, typed);
        // The answer is the same for both.
        if let Err(ApiError::Refused { messages, .. }) = &mut found
            && *messages == [HomeKind::Goal.not_used()]
        {
            *messages = vec![kind.not_used().into()];
        }
        found
    }

    fn find_homes(&self, kind: HomeKind, typed: &str) -> Result<Vec<Goal>, ApiError> {
        let site = self.home_site()?;
        let (word, parts) = (kind.word(), kind.parts());
        if let Some(key) = key_in(kind, typed) {
            let query = format!(
                "query One($c: ID!, $k: String!) \
                 {{ one: {word}s_byKey(containerId: $c, {word}Key: $k) {{ {parts} }} }}"
            );
            match self.graphql("One", &query, &json!({"c": site, "k": key})) {
                Ok(answer) if !answer["one"].is_null() => {
                    return Ok(vec![Goal::of(&answer["one"])?]);
                }
                // It can be part of a name.
                Ok(_) | Err(ApiError::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        if typed.contains("://") {
            return Ok(Vec::new());
        }
        // One takes an `ID` and the other a `String` for the same thing.
        let id = match kind {
            HomeKind::Goal => "ID",
            HomeKind::Project => "String",
        };
        let query = format!(
            "query Find($c: {id}!, $s: String!) {{ found: {word}s_search(containerId: $c, \
             searchString: $s, first: {FOUND}, sort: [NAME_ASC]) \
             {{ edges {{ node {{ {parts} }} }} }} }}"
        );
        let variables = json!({"c": site, "s": search_for(typed)});
        let answer = self.graphql("Find", &query, &variables)?;
        let edges = answer["found"]["edges"].as_array();
        let edges = edges.ok_or_else(|| ApiError::Unexpected("no goals".into()))?;
        edges.iter().map(|edge| Goal::of(&edge["node"])).collect()
    }

    /// Leaves out those that are gone or hidden.
    pub(crate) fn goals_by_id(
        &self,
        kind: HomeKind,
        ids: &[String],
    ) -> Result<Vec<Goal>, ApiError> {
        let (word, parts) = (kind.word(), kind.parts());
        let id = match kind {
            HomeKind::Goal => "ID",
            HomeKind::Project => "String",
        };
        let query = format!(
            "query Named($ids: [{id}!]!) {{ found: {word}s_byIds({word}Ids: $ids) {{ {parts} }} }}"
        );
        let mut all = Vec::new();
        for ids in ids.chunks(AT_ONCE) {
            let answer = self.graphql("Named", &query, &json!({"ids": ids}))?;
            let found = answer["found"].as_array().into_iter().flatten();
            let found = found.filter(|it| !it.is_null()).map(Goal::of);
            all.extend(found.collect::<Result<Vec<_>, _>>()?);
        }
        Ok(all)
    }

    /// The kinds of goals that someone can make without a goal above it.
    pub(crate) fn goal_types(&self) -> Result<Vec<Named>, ApiError> {
        let query = "query Types($c: ID!) { goals_goalTypes(containerId: $c, first: 50) \
             { edges { node { id state requiresParentGoal name { \
             ... on TownsquareGoalTypeCustomName { value } \
             ... on TownsquareLocalizationField { defaultValue } } } } } }";
        let answer = self.graphql("Types", query, &json!({"c": self.home_site()?}))?;
        let all = answer["goals_goalTypes"]["edges"].as_array();
        let all = all.into_iter().flatten().map(|edge| &edge["node"]);
        let usable = all.filter(|it| it["state"] == "ENABLED" && it["requiresParentGoal"] != true);
        let named = usable.filter_map(|it| {
            let name = &it["name"];
            let name = name["value"].as_str().or(name["defaultValue"].as_str())?;
            Some(Named {
                id: it["id"].as_str()?.into(),
                name: name.into(),
            })
        });
        Ok(named.collect())
    }

    pub(crate) fn create_goal(&self, name: &str, kind: &str) -> Result<Goal, ApiError> {
        let query = format!(
            "mutation Make($c: ID!, $n: String!, $t: ID!) {{ made: goals_create(input: \
             {{containerId: $c, name: $n, goalTypeId: $t}}) {{ success errors {{ message \
             extensions {{ statusCode errorType }} }} home: goal {{ {} }} }} }}",
            HomeKind::Goal.parts()
        );
        self.create_home(&query, name, Some(kind))
    }

    pub(crate) fn create_project(&self, name: &str) -> Result<Goal, ApiError> {
        let query = format!(
            "mutation Make($c: String!, $n: String!) {{ made: projects_create(input: \
             {{containerId: $c, name: $n}}) {{ success errors {{ message \
             extensions {{ statusCode errorType }} }} home: project {{ {} }} }} }}",
            HomeKind::Project.parts()
        );
        self.create_home(&query, name, None)
    }

    fn create_home(&self, query: &str, name: &str, kind: Option<&str>) -> Result<Goal, ApiError> {
        let mut variables = json!({"c": self.home_site()?, "n": name.trim()});
        if let Some(kind) = kind {
            variables["t"] = json!(kind);
        }
        let answer: Value = self.post(GRAPHQL, &request("Make", query, &variables))?;
        match not_done(&answer) {
            Some(error) => Err(error),
            None => Goal::of(&answer["data"]["made"]["home"]),
        }
    }
}

impl Store {
    /// The ids of the goals and projects that this work item has and Jirst has no name for.
    fn unnamed(&self, fields: &Value) -> Result<Vec<String>, StoreError> {
        let mut unnamed = Vec::new();
        let sql = "SELECT 1 FROM reference WHERE kind IN ('goal', 'atlassian_project') AND id = ?1";
        for id in fields
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|it| ids_in(it.1))
        {
            if !self.db.prepare_cached(sql)?.exists([id])? {
                unnamed.push(id.into());
            }
        }
        Ok(unnamed)
    }

    /// The ids of all goals and projects that a work item has.
    fn homes_in_use(&self) -> Result<Vec<String>, StoreError> {
        let mut query = self.db.prepare(WITH_HOMES)?;
        let mut rows = query.query([OURS])?;
        let mut all = std::collections::BTreeSet::new();
        while let Some(row) = rows.next()? {
            all.extend(homes_of(row.get_ref(1)?.as_str().unwrap_or_default()));
        }
        Ok(all.into_iter().collect())
    }

    /// Stores goals or projects, and gives the keys of the work items that look different with it.
    pub(crate) fn save_homes(
        &mut self,
        kind: HomeKind,
        all: &[Goal],
    ) -> Result<Vec<String>, StoreError> {
        let change = self.change()?;
        let mut keys = Vec::new();
        let mut changed = HashSet::new();
        for goal in all {
            if save_references(&change, &[goal.reference(kind)])? {
                changed.insert(&*goal.id);
            }
        }
        // Once for all of them, because it reads the whole table.
        let mut found = Vec::new();
        if !changed.is_empty() {
            let mut query = change.prepare(WITH_HOMES)?;
            let mut rows = query.query([OURS])?;
            while let Some(row) = rows.next()? {
                let fields = row.get_ref(1)?.as_str().unwrap_or_default();
                if homes_of(fields).iter().any(|id| changed.contains(&**id)) {
                    found.push(row.get::<_, i64>(0)? as u64);
                }
            }
        }
        for id in found {
            if let Some(item) = work_item_in_jira(&change, id)? {
                save_facts(&change, &item)?;
                keys.push(item.key);
            }
        }
        change.commit()?;
        Ok(keys)
    }
}

impl Syncer {
    /// Notes the goals and projects that came in without a name that Jirst knows.
    pub(crate) fn note_homes(&mut self, fields: &Value) -> Result<(), StoreError> {
        self.homes_unnamed.extend(self.store.unnamed(fields)?);
        Ok(())
    }

    fn waits_for_homes(&self, kind: HomeKind) -> bool {
        self.homes_not_before[kind as usize] > Instant::now()
    }

    /// Whether there are some without a name that Jirst can ask for now.
    pub(crate) fn has_new_homes(&self) -> bool {
        let mut kinds = self.homes_unnamed.iter().filter_map(|id| HomeKind::of(id));
        kinds.any(|kind| !self.waits_for_homes(kind))
    }

    /// Fetches the names of goals and projects: of new ones at once, and of all once a day.
    pub(crate) fn fetch_homes(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let recent = |at| (at..at + NAMES_EVERY).contains(&now);
        let all = !self.time(NAMES_AT)?.is_some_and(recent);
        let mut ids = Vec::from_iter(std::mem::take(&mut self.homes_unnamed));
        if all {
            ids = self.store.homes_in_use()?;
        }
        let (mut failed, mut is_all) = (None, all);
        for kind in HomeKind::ALL {
            let mut ids = ids.clone();
            ids.retain(|id| HomeKind::of(id) == Some(kind));
            if ids.is_empty() {
                continue;
            }
            if self.waits_for_homes(kind) {
                self.homes_unnamed.extend(ids);
                is_all = false;
                continue;
            }
            match self.client.goals_by_id(kind, &ids) {
                Ok(found) => self.keep_homes(kind, &found)?,
                Err(error) => {
                    self.homes_unnamed.extend(ids);
                    let wait = match error {
                        ApiError::Refused { .. } => REFUSED_KEEP,
                        _ => RETRY_PART,
                    };
                    self.homes_not_before[kind as usize] = Instant::now() + wait;
                    failed = failed.or(Some(error));
                }
            }
        }
        if let Some(error) = failed {
            return Err(error.into());
        }
        if is_all {
            self.store.set_setting(NAMES_AT, &now.to_rfc3339())?;
        }
        Ok(())
    }

    pub(crate) fn keep_homes(&mut self, kind: HomeKind, all: &[Goal]) -> Result<(), StoreError> {
        let known = |store: &Store| store.references(kind.list());
        let before = known(&self.store)?;
        let keys = self.store.save_homes(kind, all)?;
        if before != known(&self.store)? {
            self.send(SyncEvent::ReferencesChanged);
        }
        if !keys.is_empty() {
            self.send(SyncEvent::WorkItemsChanged { keys });
        }
        Ok(())
    }
}
