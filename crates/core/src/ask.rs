//! Questions to Jira that someone waits for, and the transitions of the open board.

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use chrono::{TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use crate::{
    agents::sync::AgentsSlot,
    api::{ApiError, BATCH, Client, list, text, work_item_id},
    development::PullRequest,
    editor::attachments,
    edits::{Person, StatusRef, Transition, WebLink, is_new},
    facts::Named,
    forms::{Learned, LearnedSlot, Levels, May, Purpose, form_fields},
    goals::{Goal, HomeKind},
    history::{self, Event},
    item_layout::ItemLayout,
    model::{Account, RefKind},
    plan::Taken,
    query::{Columns, ColumnsFrom, Suggestion, SuggestionKind, suggest::without_tags},
    site_changes::{ChangeError, Changing, RelatedWork, SiteChange, related_work_of},
    sync::{IDS_PAGE, RETRY_PART, SyncError, Syncer, or_stop},
};

/// Jira refuses a new Atlassian project on a work item for 1.2 to 2 seconds, measured four times on
/// 2026-12-26.
const NEW_PROJECT: Duration = Duration::from_secs(3);

/// How many cards of a board keep their transitions.
const CARDS: usize = 1000;
/// Jira looks through this many people, and gives only those that fit. It takes no more.
const PEOPLE: &str = "1000";
const SETTINGS: &str = "/rest/api/3/mypreferences";
/// The role that Jira gives apps in every space.
const APP_ROLE: &str = "atlassian-addons-project-access";
const LEVELS_KEEP: TimeDelta = TimeDelta::days(1);

/// Blocking, so call it on a background thread. A trait, because the screen tests answer the
/// questions themselves.
pub trait Questions: Send + Sync {
    /// The moves that the workflow allows from the status a work item has now.
    fn transitions(&self, item: u64) -> Result<Vec<Transition>, ApiError>;
    /// What a move asks for, with what is required first. `NotFound` when the move isn't there
    /// any more.
    fn form(&self, item: u64, transition: &str) -> Result<Vec<FormField>, ApiError>;
    /// People who can be the assignee. An empty text gives everyone.
    fn assignable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError>;
    /// People who can see the work item. An empty text gives nobody.
    fn mentionable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError>;
    /// The first work items that a query finds.
    fn query(&self, jql: &str, max: u32) -> Result<Vec<u64>, ApiError>;
    /// Up to 5,000 work items that a query finds, in its order, and where the next page starts.
    /// `after` is what the page before it gave for that. Use [`ask_jira`](crate::query::ask_jira)
    /// for all of them.
    fn query_page(
        &self,
        jql: &str,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError>;
    /// What Jira says is wrong with a query, in the language of the account. Nothing when it
    /// can answer it.
    fn check(&self, jql: &str) -> Result<Vec<String>, ApiError>;
    /// Values of a field that fit what was typed, as [`Asked::ask`](crate::query::Asked) gives
    /// them.
    fn suggestions(
        &self,
        field: &str,
        typed: &str,
        predicate: Option<&str>,
    ) -> Result<Vec<Suggestion>, ApiError>;
    /// The columns of a filter, or those of the account when it has none.
    fn columns(&self, filter: Option<&str>) -> Result<Columns, ApiError>;
    /// The work item with this key, or that had it before it moved.
    fn find_key(&self, key: &str) -> Result<Option<u64>, ApiError>;
    /// Ids of the attachments in the description or in a comment, in order. Jira leaves out
    /// those in some tables, so compare the number with what the text has.
    fn pictures(&self, item: u64, comment: Option<&str>) -> Result<Vec<String>, ApiError>;
    /// Every comment, with the one it replies to. Work items come without that.
    fn threads(&self, item: u64) -> Result<Threads, ApiError>;
    /// An attachment, or a small picture of it. At most 100 MB.
    fn file(&self, attachment: &str, thumbnail: bool) -> Result<Vec<u8>, ApiError>;

    /// The picture at an address that [`allowed`](crate::avatars::allowed) says yes to.
    fn avatar(&self, _address: &str) -> Result<Vec<u8>, ApiError> {
        Err(ApiError::Offline)
    }

    // From here on, `space` and `work_type` are ids. The answers are stored too, a moment later.

    /// What someone can change on a work item, with what is required first.
    fn edit_form(&self, _item: u64) -> Result<Vec<FormField>, ApiError> {
        Err(ApiError::Offline)
    }
    /// What someone can fill in on a new work item, with what is required first.
    fn create_form(&self, _space: &str, _work_type: &str) -> Result<Vec<FormField>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The work types that someone can create.
    fn work_types(&self, _space: &str) -> Result<Vec<Named>, ApiError> {
        Err(ApiError::Offline)
    }
    /// All statuses, per work type.
    fn statuses(&self, _space: &str) -> Result<Vec<(Named, Vec<StatusRef>)>, ApiError> {
        Err(ApiError::Offline)
    }
    fn may(&self, _space: &str) -> Result<May, ApiError> {
        Err(ApiError::Offline)
    }
    /// Labels of the whole site that start with a text, or the first ones.
    fn labels(&self, _text: &str) -> Result<Vec<String>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Groups with this text in their name.
    fn groups(&self, _text: &str) -> Result<Vec<Named>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The roles of a space, to share something with.
    fn roles(&self, _space: &str) -> Result<Vec<Named>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Everyone on the site with this text in their name or address.
    fn people_on_site(&self, _text: &str) -> Result<Vec<Person>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Whether this person chose in Jira that everyone sees their new filters and dashboards.
    fn shares_new_ones(&self) -> Result<bool, ApiError> {
        Err(ApiError::Offline)
    }
    /// The active and future sprints of the boards of a space, also the ones without work items.
    fn sprints(&self, _space: &str) -> Result<Vec<SprintChoice>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The agents that start on a work item that moves to a column of this board, by the name of
    /// the column.
    fn column_agents(&self, _board: &str) -> Result<Vec<(String, Vec<Person>)>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The pull requests of a work item, the one that changed last first.
    fn pull_requests(&self, _item: u64) -> Result<Vec<PullRequest>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Which fields Jira shows on a work item, and where.
    fn item_layout(&self, _item: u64) -> Result<ItemLayout, ApiError> {
        Err(ApiError::Offline)
    }
    /// The classification levels of the site. None when it doesn't have any.
    fn levels(&self) -> Result<Vec<Level>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Goals or Atlassian projects with this text in their name, or the one with this address or
    /// key. The first ones by name for an empty text.
    fn goals(&self, _kind: HomeKind, _text: &str) -> Result<Vec<Goal>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The kinds of goals that someone can make. None for who can't.
    fn goal_types(&self) -> Result<Vec<Named>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Makes a goal at once, so it waits for Jira. `kind` is the id of its type.
    fn create_goal(&self, _name: &str, _kind: &str) -> Result<Goal, ApiError> {
        Err(ApiError::Offline)
    }
    /// Makes an Atlassian project at once, so it waits for Jira.
    fn create_project(&self, _name: &str) -> Result<Goal, ApiError> {
        Err(ApiError::Offline)
    }
    /// Changes something that isn't a work item, and stores what came of it. Gives the id of what
    /// was made. After [`ChangeError::Offline`] or [`ChangeError::Unsure`], Jira may have done it.
    /// The same change again finds that out first.
    fn change(&self, _change: &SiteChange) -> Result<Option<String>, ChangeError> {
        Err(ChangeError::Offline)
    }

    /// Takes a row of [`Store::unfinished`](crate::store::Store::unfinished) further that waits for
    /// the person: "Try again" and "Release anyway".
    fn go_on(&self, _unfinished: i64) -> Result<Option<String>, ChangeError> {
        Err(ChangeError::Offline)
    }

    /// What people linked to a version, with an address or without one.
    fn related_work(&self, _version: &str) -> Result<Vec<RelatedWork>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The web links that Jira has. The store has the waiting ones too.
    fn web_links(&self, _item: u64) -> Result<Vec<WebLink>, ApiError> {
        Err(ApiError::Offline)
    }
    /// What changed on a work item, the oldest first. The names of the fields are in English. The
    /// store has the ones of today.
    fn history(&self, _item: u64) -> Result<Vec<Event>, ApiError> {
        Err(ApiError::Offline)
    }

    /// The title of a page in the Confluence of this site. `None` when there is no such page, or
    /// this person can't read it.
    fn page_title(&self, _page: &str) -> Result<Option<String>, ApiError> {
        Err(ApiError::Offline)
    }

    // The answers from here on aren't stored.

    /// Pages in the Confluence of this site with these words in their title. Without words, the
    /// ones that changed last.
    fn find_pages(&self, _text: &str) -> Result<Vec<Page>, ApiError> {
        Err(ApiError::Offline)
    }

    /// The estimate that this board counts. Jira leaves it out of some work items when it isn't
    /// on their screen, and then the store has none.
    fn estimate(&self, _item: u64, _board: &str) -> Result<Option<f64>, ApiError> {
        Err(ApiError::Offline)
    }
    /// The plans in Jira. None for someone who may not see them, or on a site without plans.
    fn jira_plans(&self) -> Result<Vec<Named>, ApiError> {
        Err(ApiError::Offline)
    }
    /// A copy of one of those, with what Jira doesn't give or Jirst doesn't have.
    fn jira_plan(&self, _id: &str) -> Result<Taken, ApiError> {
        Err(ApiError::Offline)
    }
    fn watchers(&self, _item: u64) -> Result<Vec<Person>, ApiError> {
        Err(ApiError::Offline)
    }
    fn voters(&self, _item: u64) -> Result<Vec<Person>, ApiError> {
        Err(ApiError::Offline)
    }
    /// A personal setting, such as `user.autowatch.disabled`. `None` when nobody chose it.
    fn setting(&self, _key: &str) -> Result<Option<String>, ApiError> {
        Err(ApiError::Offline)
    }
    /// Changes a personal setting straight away. The one thing that sync doesn't send, because
    /// it isn't about a work item and the switch shows the answer.
    fn set_setting(&self, _key: &str, _value: &str) -> Result<(), ApiError> {
        Err(ApiError::Offline)
    }
}

/// A page in Confluence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub title: String,
    /// The name of the space it is in.
    pub space: String,
    pub url: String,
}

/// Ids of comments, each with the id of the comment it replies to.
pub type Threads = HashMap<String, Option<String>>;

/// Where to look for people. Both are keys. A new work item has no key, so it goes by its space.
#[derive(Clone, Copy)]
pub enum Among<'a> {
    Item(&'a str),
    Space(&'a str),
}

#[derive(Clone, PartialEq, Eq)]
pub struct SprintChoice {
    pub id: u64,
    pub name: String,
    pub active: bool,
    /// The name of its board.
    pub board: String,
    pub board_id: u64,
}

impl SprintChoice {
    /// As a work item has it, for a [`Change::Field`](crate::edits::Change::Field).
    pub fn json(&self) -> Value {
        let state = if self.active { "active" } else { "future" };
        json!({"id": self.id, "name": self.name, "state": state, "boardId": self.board_id})
    }
}

/// How sensitive the work is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level {
    pub id: String,
    pub name: String,
    /// Jira's name for it, such as `RED`.
    pub colour: Option<String>,
    pub description: Option<String>,
}

/// One field that someone can fill in, on a transition or on a work item itself.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct FormField {
    pub id: String,
    pub name: String,
    pub required: bool,
    pub kind: FieldKind,
    /// What Jira fills in when nobody does, as Jira gives it.
    pub default: Option<Value>,
    /// `set`, and for a list also `add` and `remove`.
    pub operations: Vec<String>,
}

/// Without the name, so Jira content can't end up in a log.
impl fmt::Debug for FormField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FormField({})", self.id)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    /// One of these.
    Choice(Vec<Named>),
    /// Any number of these.
    Choices(Vec<Named>),
    Person,
    Text,
    /// Takes rich text.
    LongText,
    Number,
    Date,
    DateTime,
    Labels,
    People,
    /// One of these, and then one of those below it.
    Cascade(Vec<(Named, Vec<Named>)>),
    Group,
    Groups,
    Versions(Vec<Named>),
    Components(Vec<Named>),
    Sprint,
    Team,
    Parent,
    WorkType(Vec<Named>),
    /// An amount of time, in seconds.
    Time,
    Url,
    /// Who can see the work item.
    Security(Vec<Named>),
    /// The same in a team-managed space, by role.
    Restriction,
    Classification,
    Goals,
    AtlassianProject,
    /// Jirst can't fill it in yet.
    Unknown,
}

impl FormField {
    pub(crate) fn of(id: &str, field: &Value) -> FormField {
        let operations = field["operations"].as_array().into_iter().flatten();
        FormField {
            id: id.into(),
            name: field["name"].as_str().unwrap_or(id).into(),
            required: field["required"].as_bool().unwrap_or(false),
            kind: FieldKind::of(field).unwrap_or(FieldKind::Unknown),
            default: Some(&field["defaultValue"])
                .filter(|default| !default.is_null())
                .cloned(),
            operations: operations
                .filter_map(|it| it.as_str().map(String::from))
                .collect(),
        }
    }
}

impl FieldKind {
    fn of(field: &Value) -> Option<FieldKind> {
        let operations = field["operations"].as_array()?;
        let schema = &field["schema"];
        let system = schema["system"].as_str().unwrap_or_default();
        // Jira lists no operations for a work type, and takes it all the same.
        if system != "issuetype" && !operations.iter().any(|it| it == "set") {
            return None;
        }
        // Such as `com.atlassian.jira.plugin.system.customfieldtypes:textarea`.
        let custom = schema["custom"].as_str().unwrap_or_default();
        let custom = custom.rsplit(':').next().unwrap_or_default();
        let kind = schema["type"].as_str()?;
        // Atlassian documents the levels, and not what a field with one looks like.
        if [kind, system, custom]
            .iter()
            .any(|it| it.contains("classification"))
        {
            return Some(FieldKind::Classification);
        }
        Some(match kind {
            _ if custom == HomeKind::Goal.field_type() => FieldKind::Goals,
            _ if custom == HomeKind::Project.field_type() => FieldKind::AtlassianProject,
            "resolution" | "priority" | "option" | "version" | "component" => {
                FieldKind::Choice(choices(field)?)
            }
            "array" => match schema["items"].as_str()? {
                "option" => FieldKind::Choices(choices(field)?),
                "version" => FieldKind::Versions(choices(field)?),
                "component" => FieldKind::Components(choices(field)?),
                "user" => FieldKind::People,
                "group" => FieldKind::Groups,
                "json" if custom == "gh-sprint" => FieldKind::Sprint,
                "string" if system == "labels" || custom == "labels" => FieldKind::Labels,
                _ => return None,
            },
            "user" => FieldKind::Person,
            "group" => FieldKind::Group,
            "team" => FieldKind::Team,
            "option-with-child" => FieldKind::Cascade(cascade(field)?),
            "issuelink" if system == "parent" => FieldKind::Parent,
            "issuetype" => FieldKind::WorkType(choices(field)?),
            "timetracking" => FieldKind::Time,
            "securitylevel" => FieldKind::Security(choices(field)?),
            "issuerestriction" => FieldKind::Restriction,
            "string" if matches!(system, "description" | "environment") => FieldKind::LongText,
            "string" if custom == "textarea" => FieldKind::LongText,
            "string" if custom == "url" => FieldKind::Url,
            "string" => FieldKind::Text,
            "number" => FieldKind::Number,
            "date" => FieldKind::Date,
            "datetime" => FieldKind::DateTime,
            _ => return None,
        })
    }
}

/// `None` when there is something in it that isn't a simple choice.
fn choices(field: &Value) -> Option<Vec<Named>> {
    // The second half of the choice would get lost.
    let simple = |value: &Value| value["children"].is_null().then(|| choice(value))?;
    field["allowedValues"]
        .as_array()?
        .iter()
        .map(simple)
        .collect()
}

fn cascade(field: &Value) -> Option<Vec<(Named, Vec<Named>)>> {
    let with_children = |value: &Value| {
        let children = value["children"].as_array().into_iter().flatten();
        let children: Option<_> = children.map(choice).collect();
        Some((choice(value)?, children?))
    };
    let all = field["allowedValues"].as_array()?;
    all.iter().map(with_children).collect()
}

fn choice(value: &Value) -> Option<Named> {
    let name = value["name"].as_str().or(value["value"].as_str())?;
    Some(Named {
        id: value["id"].as_str()?.into(),
        name: name.into(),
    })
}

/// Asks the site that sync uses, and waits when Jira asked sync to wait.
#[derive(Clone)]
pub struct Ask {
    /// `None` in tests of the app: then nothing can be reached.
    client: Option<Client>,
    account_id: String,
    learned: LearnedSlot,
    levels: Arc<Mutex<Option<Levels>>>,
    goal_types: Arc<OnceLock<Vec<Named>>>,
    /// The agents that sync knows.
    agents: AgentsSlot,
    pub(crate) changing: Changing,
}

impl Ask {
    pub(crate) fn new(client: Client, account: &Account) -> Ask {
        Ask {
            client: Some(client),
            account_id: account.account_id.clone(),
            learned: LearnedSlot::default(),
            levels: Arc::default(),
            goal_types: Arc::default(),
            agents: AgentsSlot::default(),
            changing: Changing::default(),
        }
    }

    /// Leaves what it learns here, for sync to store. `levels` are the ones stored before.
    pub(crate) fn leaving(mut self, learned: LearnedSlot, levels: Option<Levels>) -> Ask {
        self.learned = learned;
        self.levels = Arc::new(Mutex::new(levels));
        self
    }

    pub(crate) fn knowing(mut self, agents: AgentsSlot) -> Ask {
        self.agents = agents;
        self
    }

    fn learn(&self, learned: Learned) {
        let slot = self.learned.lock();
        slot.unwrap_or_else(PoisonError::into_inner).push(learned);
    }

    pub(crate) fn nobody() -> Ask {
        Ask {
            client: None,
            account_id: String::new(),
            learned: LearnedSlot::default(),
            levels: Arc::default(),
            goal_types: Arc::default(),
            agents: AgentsSlot::default(),
            changing: Changing::default(),
        }
    }

    pub(crate) fn account_id(&self) -> &str {
        &self.account_id
    }

    pub(crate) fn client(&self) -> Result<&Client, ApiError> {
        self.client.as_ref().ok_or(ApiError::Offline)
    }

    /// With a token that stopped working, Jira finds nothing, says that it isn't there or
    /// doesn't know a field. So an answer like that counts only after a look at who we are.
    fn sure<T>(&self, answer: Result<Vec<T>, ApiError>) -> Result<Vec<T>, ApiError> {
        let doubtful = match &answer {
            Ok(all) => all.is_empty(),
            Err(error) => matches!(
                error,
                ApiError::NotFound | ApiError::NotAllowed | ApiError::Refused { .. }
            ),
        };
        if doubtful && self.client()?.myself()?.account_id != self.account_id {
            return Err(ApiError::SignIn);
        }
        answer
    }

    /// Fails when the token isn't that of this account any more.
    pub(crate) fn check_sign_in(&self) -> Result<(), ApiError> {
        self.sure::<()>(Ok(Vec::new())).map(drop)
    }

    /// One page of a query, and where the next one starts.
    fn page(
        &self,
        client: &Client,
        jql: &str,
        max: u32,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        let mut next = None;
        let page = client.search(jql, "id", max, after);
        // Also for a later page, because the token can stop working halfway.
        let ids = self.sure(page.and_then(|page| {
            next = page.next;
            page.items.iter().map(work_item_id).collect()
        }))?;
        if next.is_none() && !ids.is_empty() {
            // With a dead token, a public space still gives some. Then these aren't all.
            self.sure::<()>(Ok(Vec::new()))?;
        }
        Ok((ids, next))
    }

    /// The same for a question about one work item. Jira doesn't know a new one yet.
    fn client_for(&self, item: u64) -> Result<&Client, ApiError> {
        match is_new(item) {
            true => Err(ApiError::Offline),
            false => self.client(),
        }
    }

    /// Who watches a work item or voted for it.
    fn people_of(&self, item: u64, part: &str, name: &str) -> Result<Vec<Person>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}/{part}");
        let answer = self.client_for(item)?.get(&path, &[]);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, name)))?;
        Ok(all.iter().filter_map(Person::of).collect())
    }

    /// `place` is the name of the key and the key itself.
    fn people(&self, path: &str, place: (&str, &str), text: &str) -> Result<Vec<Value>, ApiError> {
        // The key of a new one. People ask with its space instead.
        if place.1.contains(':') {
            return Err(ApiError::Offline);
        }
        let query = [place, ("query", text), ("maxResults", PEOPLE)];
        let answer = self.client()?.get(path, &query);
        self.sure(answer.and_then(whole))
    }
}

/// An answer that is a list.
fn whole(answer: Value) -> Result<Vec<Value>, ApiError> {
    match answer {
        Value::Array(all) => Ok(all),
        _ => Err(ApiError::Unexpected("no list".into())),
    }
}

impl Questions for Ask {
    fn transitions(&self, item: u64) -> Result<Vec<Transition>, ApiError> {
        self.sure(self.client_for(item)?.transitions(item))
    }

    fn form(&self, item: u64, transition: &str) -> Result<Vec<FormField>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}/transitions");
        let query = [
            ("transitionId", transition),
            ("expand", "transitions.fields"),
        ];
        let answer = self.client_for(item)?.get(&path, &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "transitions")))?;
        let wanted = all.iter().find(|it| it["id"] == *transition);
        let fields = wanted.ok_or(ApiError::NotFound)?["fields"].as_object();
        let fields = fields.into_iter().flatten();
        Ok(form_fields(fields.map(|(id, field)| (id.as_str(), field))))
    }

    fn assignable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError> {
        let place = match among {
            Among::Item(key) => ("issueKey", key),
            Among::Space(key) => ("project", key),
        };
        let all = self.people("/rest/api/3/user/assignable/search", place, text)?;
        Ok(all.iter().filter_map(Person::of).collect())
    }

    fn mentionable(&self, among: Among, text: &str) -> Result<Vec<Person>, ApiError> {
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let place = match among {
            Among::Item(key) => ("issueKey", key),
            Among::Space(key) => ("projectKey", key),
        };
        let mut all = self.people("/rest/api/3/user/viewissue/search", place, text)?;
        // Apps such as Automation can see everything, and nobody reads there. An agent does.
        all.retain(|it| it["accountType"] != "app");
        let mut all: Vec<Person> = all.iter().filter_map(Person::of).collect();
        let agents = self.agents.lock();
        let agents = agents.unwrap_or_else(PoisonError::into_inner).clone();
        let typed = text.trim().to_lowercase();
        for agent in agents {
            if agent.name.to_lowercase().contains(&typed) && all.iter().all(|it| it.id != agent.id)
            {
                all.push(agent);
            }
        }
        Ok(all)
    }

    fn query(&self, jql: &str, max: u32) -> Result<Vec<u64>, ApiError> {
        let (client, wanted) = (self.client()?, max as usize);
        let mut ids = Vec::new();
        let mut next = None;
        while ids.len() < wanted {
            let size = max.min(IDS_PAGE);
            let (page, more) = self.page(client, jql, size, next.as_deref())?;
            ids.extend(page);
            next = more;
            if next.is_none() {
                break;
            }
        }
        ids.truncate(wanted);
        Ok(ids)
    }

    fn query_page(
        &self,
        jql: &str,
        after: Option<&str>,
    ) -> Result<(Vec<u64>, Option<String>), ApiError> {
        self.page(self.client()?, jql, IDS_PAGE, after)
    }

    fn check(&self, jql: &str) -> Result<Vec<String>, ApiError> {
        let path = "/rest/api/3/jql/parse?validation=warn";
        let answer = self.client()?.post(path, &json!({"queries": [jql]}))?;
        let query = &answer["queries"][0];
        if !query.is_object() {
            return Err(ApiError::Unexpected("no parsed query".into()));
        }
        let errors = query["errors"].as_array().into_iter().flatten();
        let errors: Vec<String> = errors.filter_map(Value::as_str).map(String::from).collect();
        // With a dead token, Jira doesn't know the fields either.
        if !errors.is_empty() {
            self.sure::<()>(Ok(Vec::new()))?;
        }
        Ok(errors)
    }

    fn suggestions(
        &self,
        field: &str,
        typed: &str,
        predicate: Option<&str>,
    ) -> Result<Vec<Suggestion>, ApiError> {
        let mut query = vec![("fieldName", field), ("fieldValue", typed)];
        if let Some(predicate) = predicate {
            query.extend([("predicateName", predicate), ("predicateValue", typed)]);
        }
        let path = "/rest/api/3/jql/autocompletedata/suggestions";
        let answer = self.client()?.get(path, &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "results")))?;
        let suggestion = |it: &Value| {
            let insert = it["value"].as_str()?;
            Some(Suggestion {
                text: without_tags(it["displayName"].as_str().unwrap_or(insert)),
                insert: insert.into(),
                kind: SuggestionKind::Value,
            })
        };
        Ok(all.iter().filter_map(suggestion).collect())
    }

    fn columns(&self, filter: Option<&str>) -> Result<Columns, ApiError> {
        let read = |path: &str| {
            let answer = self.client()?.get(path, &[]);
            let fields = answer.and_then(|answer| {
                let all = answer.as_array().map(|all| all.iter());
                let all =
                    all.and_then(|all| all.map(|it| Some(it["value"].as_str()?.into())).collect());
                all.ok_or_else(|| ApiError::Unexpected("no columns".into()))
            });
            self.sure::<String>(fields)
        };
        if let Some(id) = filter {
            match read(&format!("/rest/api/3/filter/{id}/columns")) {
                Err(ApiError::NotFound) => {}
                fields => {
                    let from = ColumnsFrom::Filter(id.into());
                    return fields.map(|fields| Columns { fields, from });
                }
            }
        }
        let from = ColumnsFrom::Mine;
        read("/rest/api/3/user/columns").map(|fields| Columns { fields, from })
    }

    fn find_key(&self, key: &str) -> Result<Option<u64>, ApiError> {
        // It can be anything that someone pasted, and it goes into an address.
        let is_key = key.split_once('-').is_some_and(|(space, number)| {
            let mut space = space.chars();
            space.next().is_some_and(|c| c.is_ascii_alphabetic())
                && space.all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !number.is_empty()
                && number.bytes().all(|c| c.is_ascii_digit())
        });
        if !is_key {
            return Ok(None);
        }
        let path = format!("/rest/api/3/issue/{key}");
        let answer = self.client()?.get(&path, &[("fields", "status")]);
        match self.sure(answer.and_then(|item| Ok(vec![work_item_id(&item)?]))) {
            Ok(ids) => Ok(ids.first().copied()),
            Err(ApiError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn pictures(&self, item: u64, comment: Option<&str>) -> Result<Vec<String>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}");
        let client = self.client_for(item)?;
        let answer = match comment {
            Some(id) => client.get(
                &format!("{path}/comment/{id}"),
                &[("expand", "renderedBody")],
            ),
            None => client.get(
                &path,
                &[("fields", "description"), ("expand", "renderedFields")],
            ),
        };
        self.sure(
            answer
                .and_then(|answer| match comment {
                    Some(_) => text(&answer, "renderedBody"),
                    // An empty description is `null` or isn't there.
                    None => Ok(answer["renderedFields"]["description"]
                        .as_str()
                        .unwrap_or_default()
                        .into()),
                })
                .map(|html| attachments(&html)),
        )
    }

    fn threads(&self, item: u64) -> Result<Threads, ApiError> {
        let all = self.sure(self.client()?.comments(&item.to_string()))?;
        let id = |value: &Value| match value {
            Value::String(id) => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        };
        let pairs = all.iter();
        let pairs = pairs.filter_map(|it| Some((id(&it["id"])?, id(&it["parentId"]))));
        Ok(pairs.collect())
    }

    fn estimate(&self, item: u64, board: &str) -> Result<Option<f64>, ApiError> {
        let path = format!("/rest/agile/1.0/issue/{item}/estimation");
        let answer = self.client()?.get(&path, &[("boardId", board)]);
        Ok(answer?["value"].as_f64())
    }

    fn file(&self, attachment: &str, thumbnail: bool) -> Result<Vec<u8>, ApiError> {
        let size = if thumbnail { "thumbnail" } else { "content" };
        let path = format!("/rest/api/3/attachment/{size}/{attachment}");
        self.sure(self.client()?.file(&path))
    }

    fn avatar(&self, address: &str) -> Result<Vec<u8>, ApiError> {
        self.client()?.avatar(address)
    }

    fn edit_form(&self, item: u64) -> Result<Vec<FormField>, ApiError> {
        let mut found = None;
        let fields = self.client_for(item)?.edit_form(item).map(|form| {
            found = Some((form.space, form.work_type));
            form.fields
        });
        let fields = self.sure(fields)?;
        if let Some((space, work_type)) = found {
            self.learn(Learned::Form {
                space,
                work_type,
                purpose: Purpose::Edit,
                fields: fields.clone(),
            });
        }
        Ok(fields)
    }

    fn create_form(&self, space: &str, work_type: &str) -> Result<Vec<FormField>, ApiError> {
        let fields = self.sure(self.client()?.create_form(space, work_type))?;
        self.learn(Learned::Form {
            space: space.into(),
            work_type: work_type.into(),
            purpose: Purpose::Create,
            fields: fields.clone(),
        });
        Ok(fields)
    }

    fn work_types(&self, space: &str) -> Result<Vec<Named>, ApiError> {
        self.sure(self.client()?.work_types_of(space))
    }

    fn statuses(&self, space: &str) -> Result<Vec<(Named, Vec<StatusRef>)>, ApiError> {
        let all = self.sure(self.client()?.statuses_of(space))?;
        self.learn(Learned::Statuses {
            space: space.into(),
            all: all.clone(),
        });
        Ok(all)
    }

    fn may(&self, space: &str) -> Result<May, ApiError> {
        let may = self.client()?.permissions(space);
        // In a public space, a dead token gives what everyone may do.
        if self.client()?.myself()?.account_id != self.account_id {
            return Err(ApiError::SignIn);
        }
        may
    }

    fn labels(&self, text: &str) -> Result<Vec<String>, ApiError> {
        let query = [("fieldName", "labels"), ("fieldValue", text)];
        let path = "/rest/api/3/jql/autocompletedata/suggestions";
        let answer = self.client()?.get(path, &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "results")))?;
        // As JQL takes them: in quotes when there is something special in one.
        let label = |label: &Value| {
            let label = label["value"].as_str()?;
            let inside = label.strip_prefix('"').and_then(|it| it.strip_suffix('"'));
            Some(match inside {
                Some(_) => serde_json::from_str(label).ok()?,
                None => label.to_string(),
            })
        };
        Ok(all.iter().filter_map(label).collect())
    }

    fn groups(&self, text: &str) -> Result<Vec<Named>, ApiError> {
        let query = [("query", text), ("maxResults", "50")];
        let answer = self.client()?.get("/rest/api/3/groups/picker", &query);
        let all = self.sure(answer.and_then(|mut answer| list(&mut answer, "groups")))?;
        let group = |group: &Value| {
            Some(Named {
                id: group["groupId"].as_str()?.into(),
                name: group["name"].as_str()?.into(),
            })
        };
        Ok(all.iter().filter_map(group).collect())
    }

    fn roles(&self, space: &str) -> Result<Vec<Named>, ApiError> {
        let path = format!("/rest/api/3/project/{space}/roledetails");
        let query = [("excludeOtherServiceRoles", "true")];
        let answer = self.client()?.get(&path, &query);
        let all = self.sure(answer.and_then(whole))?;
        let role = |role: &Value| {
            let name = role["translatedName"].as_str().or(role["name"].as_str())?;
            Some(Named {
                id: role["id"].to_string().trim_matches('"').into(),
                name: name.into(),
            })
        };
        // Apps have a role of their own, and nobody is in that one.
        let all = all.iter().filter(|it| it["name"] != APP_ROLE);
        Ok(all.filter_map(role).collect())
    }

    fn people_on_site(&self, text: &str) -> Result<Vec<Person>, ApiError> {
        let query = [("query", text), ("maxResults", "50")];
        let answer = self.client()?.get("/rest/api/3/user/search", &query);
        let mut all = self.sure(answer.and_then(whole))?;
        all.retain(|it| it["accountType"] == "atlassian" && it["active"] != false);
        Ok(all.iter().filter_map(Person::of).collect())
    }

    fn column_agents(&self, board: &str) -> Result<Vec<(String, Vec<Person>)>, ApiError> {
        self.client()?.column_agents(board)
    }

    fn pull_requests(&self, item: u64) -> Result<Vec<PullRequest>, ApiError> {
        self.client()?.pull_requests(item)
    }

    fn item_layout(&self, item: u64) -> Result<ItemLayout, ApiError> {
        self.client_for(item)?.item_layout(item)
    }

    fn shares_new_ones(&self) -> Result<bool, ApiError> {
        let answer = self
            .client()?
            .get("/rest/api/3/filter/defaultShareScope", &[])?;
        Ok(answer["scope"] != "PRIVATE")
    }

    fn sprints(&self, space: &str) -> Result<Vec<SprintChoice>, ApiError> {
        let client = self.client()?;
        let (mut choices, mut found) = (Vec::<SprintChoice>::new(), Vec::new());
        let seen = client.seen(&[RefKind::Sprint]);
        for (board_id, board) in self.sure(client.boards_of(space))? {
            let sprints = match client.sprints_of(&board_id.to_string(), "active,future") {
                Ok(sprints) => sprints,
                // It has none.
                Err(ApiError::Refused { status: 400, .. } | ApiError::NotFound) => continue,
                Err(error) => return self.sure(Err(error)),
            };
            for sprint in sprints {
                let Some(id) = sprint.json["id"].as_u64() else {
                    continue;
                };
                // Several boards can show the same one.
                if choices.iter().any(|choice| choice.id == id) {
                    continue;
                }
                choices.push(SprintChoice {
                    id,
                    name: sprint.name.clone(),
                    active: sprint.json["state"] == "active",
                    board: board.clone(),
                    board_id,
                });
                found.push(sprint);
            }
        }
        // So queries know a sprint before a work item has it.
        self.learn(Learned::Sprints(seen, found));
        self.sure(Ok(choices))
    }

    fn levels(&self) -> Result<Vec<Level>, ApiError> {
        let client = self.client()?;
        let known = || self.levels.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Utc::now();
        let old = known().clone();
        if let Some((at, levels)) = &old
            && (now - LEVELS_KEEP..=now).contains(at)
        {
            return Ok(levels.clone());
        }
        // Most sites don't have any, and not every plan can ask.
        match self.sure(client.levels()) {
            Ok(levels) => {
                *known() = Some((now, levels.clone()));
                self.learn(Learned::Levels(now, levels.clone()));
                Ok(levels)
            }
            Err(ApiError::SignIn) => Err(ApiError::SignIn),
            Err(_) => Ok(old.map(|(_, levels)| levels).unwrap_or_default()),
        }
    }

    fn goals(&self, kind: HomeKind, text: &str) -> Result<Vec<Goal>, ApiError> {
        let found = self.client()?.goals(kind, text)?;
        // So one that someone chooses keeps its name when Jira gives only the id.
        self.learn(Learned::Homes(kind, found.clone()));
        Ok(found)
    }

    fn goal_types(&self) -> Result<Vec<Named>, ApiError> {
        if let Some(known) = self.goal_types.get() {
            return Ok(known.clone());
        }
        let found = self.client()?.goal_types()?;
        if !found.is_empty() {
            let _ = self.goal_types.set(found.clone());
        }
        Ok(found)
    }

    fn create_goal(&self, name: &str, kind: &str) -> Result<Goal, ApiError> {
        let made = self.client()?.create_goal(name, kind)?;
        self.learn(Learned::Homes(HomeKind::Goal, vec![made.clone()]));
        Ok(made)
    }

    fn create_project(&self, name: &str) -> Result<Goal, ApiError> {
        let made = self.client()?.create_project(name)?;
        self.learn(Learned::Homes(HomeKind::Project, vec![made.clone()]));
        // ponytail: a fixed wait. A slower site refuses the edit, which then has "Try again".
        std::thread::sleep(NEW_PROJECT);
        Ok(made)
    }

    fn change(&self, change: &SiteChange) -> Result<Option<String>, ChangeError> {
        self.change_site(change)
    }

    fn go_on(&self, unfinished: i64) -> Result<Option<String>, ChangeError> {
        self.go_on_with(unfinished)
    }

    fn web_links(&self, item: u64) -> Result<Vec<WebLink>, ApiError> {
        let asked = Instant::now();
        let all = self.sure(self.client_for(item)?.web_links(item))?;
        let links = all.iter().filter_map(WebLink::of).collect();
        self.learn(Learned::WebLinks(item, all, asked));
        Ok(links)
    }

    fn related_work(&self, version: &str) -> Result<Vec<RelatedWork>, ApiError> {
        let all = self.client()?.whole_list(&related_work_of(version));
        Ok(self.sure(all)?.iter().map(RelatedWork::of).collect())
    }

    fn history(&self, item: u64) -> Result<Vec<Event>, ApiError> {
        let path = format!("/rest/api/3/issue/{item}/changelog");
        let changes = self.client_for(item)?.pages(&path, "values", 100, &[]);
        let events = history::read(&self.sure(changes)?);
        self.learn(Learned::History(item, events.clone()));
        Ok(events)
    }

    fn page_title(&self, page: &str) -> Result<Option<String>, ApiError> {
        if page.is_empty() || !page.bytes().all(|it| it.is_ascii_digit()) {
            return Ok(None);
        }
        let path = format!("/wiki/api/v2/pages/{page}");
        let title = match self.client()?.get(&path, &[]) {
            Ok(page) => Some(text(&page, "title")?),
            // Confluence also says this to someone who may use Jira and not Confluence.
            Err(
                ApiError::SignIn
                | ApiError::NotFound
                | ApiError::NotAllowed
                | ApiError::Refused { .. },
            ) => {
                self.check_sign_in()?;
                None
            }
            Err(error) => return Err(error),
        };
        self.learn(Learned::Page(page.into(), title.clone()));
        Ok(title)
    }

    fn find_pages(&self, text: &str) -> Result<Vec<Page>, ApiError> {
        let words = text.split(|it: char| !it.is_alphanumeric());
        let words = words.filter(|it| !it.is_empty());
        // Letters and digits only, so nothing in it can end the text.
        let words: Vec<String> = words.map(|it| format!(" and title ~ \"{it}*\"")).collect();
        let order = if words.is_empty() {
            " order by lastmodified desc"
        } else {
            ""
        };
        let cql = format!("type = page{}{order}", words.concat());
        let client = self.client()?;
        let query = [("cql", &*cql), ("limit", "20")];
        let mut answer = match client.get("/wiki/rest/api/search", &query) {
            Err(ApiError::SignIn) => {
                self.check_sign_in()?;
                return Err(ApiError::NotAllowed);
            }
            answer => answer?,
        };
        let page = |it: Value| {
            let content = &it["content"];
            let link = content["_links"]["webui"].as_str()?;
            Some(Page {
                id: content["id"].as_str()?.into(),
                title: content["title"].as_str()?.into(),
                space: it["resultGlobalContainer"]["title"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                // On our own site, whatever the answer says.
                url: link
                    .starts_with('/')
                    .then(|| client.address(&format!("/wiki{link}")))?,
            })
        };
        let all = list(&mut answer, "results")?;
        Ok(all.into_iter().filter_map(page).collect())
    }

    fn jira_plans(&self) -> Result<Vec<Named>, ApiError> {
        match self.sure(self.client()?.jira_plans()) {
            Err(ApiError::NotAllowed | ApiError::NotFound) => Ok(Vec::new()),
            plans => plans,
        }
    }

    fn jira_plan(&self, id: &str) -> Result<Taken, ApiError> {
        let plan = self.client()?.jira_plan(id).map(|plan| vec![plan]);
        self.sure(plan)?.pop().ok_or(ApiError::NotFound)
    }

    fn watchers(&self, item: u64) -> Result<Vec<Person>, ApiError> {
        self.people_of(item, "watchers", "watchers")
    }

    fn voters(&self, item: u64) -> Result<Vec<Person>, ApiError> {
        self.people_of(item, "votes", "voters")
    }

    fn setting(&self, key: &str) -> Result<Option<String>, ApiError> {
        let answer = self.client()?.get(SETTINGS, &[("key", key)]);
        let value = answer.map(|value| {
            let text = value.as_str().map(String::from);
            vec![text.unwrap_or_else(|| value.to_string())]
        });
        match self.sure(value) {
            Err(ApiError::NotFound) => Ok(None),
            value => value.map(|mut value| value.pop()),
        }
    }

    fn set_setting(&self, key: &str, value: &str) -> Result<(), ApiError> {
        let path = format!("{SETTINGS}?key={key}");
        // Jira answers 204 to the text "true" too, but only takes the value.
        let value = serde_json::from_str(value).unwrap_or_else(|_| json!(value));
        let answer = self.client()?.change(Method::PUT, &path, Some(&value));
        match answer {
            Ok(_) => Ok(()),
            Err(failed) => self.sure::<()>(Err(failed.error)).map(drop),
        }
    }
}

/// Where the screen leaves the cards of the board it shows.
pub(crate) type CardsSlot = Arc<Mutex<Option<Vec<u64>>>>;

/// The cards whose history goes before the rest, and the first of them whose transitions sync
/// keeps.
#[derive(Default)]
pub(crate) struct Cards {
    pub slot: CardsSlot,
    pub ids: Vec<u64>,
    /// Jira doesn't give these. They go away with the next check for removals.
    hidden: HashSet<u64>,
    /// After a failure.
    not_before: Option<Instant>,
    /// Nobody looked for their history yet.
    are_new: bool,
}

impl Cards {
    /// Whether there are other ones since the last time.
    pub fn take_new(&mut self) -> bool {
        self.look();
        std::mem::take(&mut self.are_new)
    }

    /// Takes over what the screen left in the slot.
    fn look(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut ids) = slot.take() else { return };
        ids.retain(|id| !is_new(*id));
        self.hidden.retain(|id| ids.contains(id));
        self.ids = ids;
        (self.not_before, self.are_new) = (None, true);
    }

    fn others_wait(&self) -> bool {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.is_some()
    }
}

impl Syncer {
    /// Fetches the transitions of the cards on the screen that aren't here or are old. An error
    /// of Jira is none here, because without them Jirst asks when someone needs them.
    pub(crate) fn fetch_transitions(&mut self) -> Result<(), SyncError> {
        loop {
            self.cards.look();
            if self.cards.not_before.is_some_and(|at| at > Instant::now()) {
                return Ok(());
            }
            let first = &self.cards.ids[..self.cards.ids.len().min(CARDS)];
            let mut due = self.store.without_transitions(first, Utc::now())?;
            due.retain(|id| !self.cards.hidden.contains(id));
            // Each only once, because a card can have another status in Jira than here.
            for ids in due.chunks(BATCH) {
                self.check_stop()?;
                if let Some(error) = or_stop(self.fetch_transitions_of(ids))? {
                    if matches!(error, SyncError::Api(ApiError::Offline)) {
                        // This fails too without a connection, and then the next round tries.
                        self.check_sign_in()?;
                    }
                    self.cards.not_before = Some(Instant::now() + RETRY_PART);
                    return Ok(());
                }
                self.do_what_someone_waits_for()?;
                if self.cards.others_wait() {
                    break;
                }
            }
            if !self.cards.others_wait() {
                return Ok(());
            }
        }
    }

    fn fetch_transitions_of(&mut self, ids: &[u64]) -> Result<(), SyncError> {
        let all = self.client.transitions_of(ids)?;
        let there: HashSet<u64> = all.iter().map(|moves| moves.item).collect();
        let hidden: Vec<_> = ids.iter().filter(|id| !there.contains(id)).collect();
        if !hidden.is_empty() || all.iter().any(|moves| moves.all.is_empty()) {
            // A dead token looks the same. In a public space it gives the work item, without
            // its moves.
            self.check_sign_in()?;
            self.cards.hidden.extend(hidden);
        }
        self.store.save_all_transitions(&all)?;
        // Jira has another status for these than we do. Someone just changed it, or changed the
        // workflow, which leaves no trace on the work item.
        let mut stale = self.store.without_transitions(ids, Utc::now())?;
        stale.retain(|id| there.contains(id));
        if !stale.is_empty() {
            let items = self.client.work_items(&stale)?;
            // In a public space, a dead token gives them with less in them.
            self.check_sign_in()?;
            self.save(items)?;
        }
        Ok(())
    }
}
