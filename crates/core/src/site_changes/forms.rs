//! What someone fills in for a sprint, version, component, filter or board, how it is read from
//! what Jira gives, and how Jira wants it back.

use chrono::{DateTime, NaiveDate, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::edits::Person;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SprintForm {
    pub name: String,
    pub goal: String,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

/// Where the open work of a completed sprint goes.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum OpenWork {
    Backlog,
    Sprint(u64),
    New(SprintForm),
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VersionForm {
    pub name: String,
    pub description: String,
    pub start: Option<NaiveDate>,
    pub release: Option<NaiveDate>,
    /// From Jira it comes with an empty name, because Jira gives only the id.
    pub driver: Option<Person>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RelatedWork {
    pub id: Option<String>,
    pub category: String,
    pub title: String,
    pub url: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentForm {
    pub name: String,
    pub description: String,
    pub lead: Option<Person>,
    pub assignee: DefaultAssignee,
}

/// Who gets new work items of a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefaultAssignee {
    /// As the space says.
    #[serde(rename = "PROJECT_DEFAULT")]
    Space,
    #[serde(rename = "PROJECT_LEAD")]
    Owner,
    #[serde(rename = "COMPONENT_LEAD")]
    Lead,
    #[serde(rename = "UNASSIGNED")]
    Nobody,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterForm {
    pub name: String,
    pub description: String,
    pub jql: String,
    pub viewers: Vec<Share>,
    pub editors: Vec<Share>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardForm {
    pub name: String,
    pub description: String,
    pub viewers: Vec<Share>,
    pub editors: Vec<Share>,
}

/// Who can see or change something. All by id.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Share {
    /// Everyone who can sign in to this site.
    Everyone,
    /// Anyone, also without signing in.
    Public,
    Space {
        id: String,
    },
    Role {
        space: String,
        role: String,
    },
    Group {
        id: String,
    },
    Person {
        id: String,
    },
    /// Something that Jirst can't send back, such as a space that this person can't see.
    Hidden,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardForm {
    pub name: String,
    pub scrum: bool,
    pub from: BoardFrom,
    /// The id of the space it goes under. `None` puts it under yourself.
    pub space: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum BoardFrom {
    /// The id of a filter.
    Filter(String),
    /// Ids of spaces. A filter for them is made first, unless there is one already.
    Spaces {
        ids: Vec<String>,
        filter: Option<String>,
    },
}

fn text(json: &Value, name: &str) -> String {
    json[name].as_str().unwrap_or_default().trim().into()
}

fn time(json: &Value) -> Option<DateTime<Utc>> {
    json.as_str()?.parse().ok()
}

/// The names in the answers of [`Form::json`] are those of the fields above.
pub(super) trait Form: Serialize + Clone {
    /// What Jira would have after saving it.
    fn tidy(&self) -> Self;
    fn of(json: &Value) -> Self;
    /// How Jira calls a field and wants its value.
    fn sent(name: &str, value: &Value) -> (&'static str, Value);

    fn json(&self) -> Map<String, Value> {
        match serde_json::to_value(self.tidy()) {
            Ok(Value::Object(fields)) => fields,
            _ => Map::new(),
        }
    }

    /// Everything that is filled in, for a new one.
    fn body(&self) -> Value {
        let fields = self.json().into_iter();
        let filled = fields.filter(|(_, value)| !value.is_null() && value != "");
        body::<Self>(filled)
    }
}

pub(super) fn body<F: Form>(fields: impl IntoIterator<Item = (String, Value)>) -> Value {
    let sent = |(name, value): (String, Value)| {
        let (name, value) = F::sent(&name, &value);
        (name.to_string(), value)
    };
    Value::Object(fields.into_iter().map(sent).collect())
}

impl SprintForm {
    /// From a sprint in the lists.
    pub fn of(json: &Value) -> SprintForm {
        SprintForm {
            name: text(json, "name"),
            goal: text(json, "goal"),
            start: time(&json["startDate"]),
            end: time(&json["endDate"]),
        }
    }
}

impl Form for SprintForm {
    fn tidy(&self) -> SprintForm {
        let whole = |time: Option<DateTime<Utc>>| time.map(|time| time.trunc_subsecs(3));
        SprintForm {
            name: self.name.trim().into(),
            goal: self.goal.trim().into(),
            start: whole(self.start),
            end: whole(self.end),
        }
    }

    fn of(json: &Value) -> SprintForm {
        SprintForm::of(json)
    }

    fn sent(name: &str, value: &Value) -> (&'static str, Value) {
        let name = match name {
            "name" => "name",
            "goal" => "goal",
            "start" => "startDate",
            _ => "endDate",
        };
        (name, value.clone())
    }
}

impl VersionForm {
    /// From a version in the lists.
    pub fn of(json: &Value) -> VersionForm {
        let date = |name: &str| json[name].as_str()?.parse().ok();
        let driver = json["driver"].as_str().map(|id| Person {
            id: id.into(),
            name: String::new(),
            email: None,
        });
        VersionForm {
            name: text(json, "name"),
            description: text(json, "description"),
            start: date("startDate"),
            release: date("releaseDate"),
            driver,
        }
    }
}

impl Form for VersionForm {
    fn tidy(&self) -> VersionForm {
        VersionForm {
            name: self.name.trim().into(),
            description: self.description.trim().into(),
            ..self.clone()
        }
    }

    fn of(json: &Value) -> VersionForm {
        VersionForm::of(json)
    }

    fn sent(name: &str, value: &Value) -> (&'static str, Value) {
        match name {
            "name" => ("name", value.clone()),
            "description" => ("description", value.clone()),
            "start" => ("startDate", value.clone()),
            "release" => ("releaseDate", value.clone()),
            _ => ("driver", value["id"].clone()),
        }
    }
}

impl RelatedWork {
    /// From the list of a version. One that was made in Jira for a work item has no address.
    pub fn of(json: &Value) -> RelatedWork {
        RelatedWork {
            id: json["relatedWorkId"].as_str().map(String::from),
            category: text(json, "category"),
            title: text(json, "title"),
            url: text(json, "url"),
        }
    }
}

impl ComponentForm {
    /// From a component in the lists.
    pub fn of(json: &Value) -> ComponentForm {
        ComponentForm {
            name: text(json, "name"),
            description: text(json, "description"),
            lead: Person::of(&json["lead"]),
            assignee: serde_json::from_value(json["assigneeType"].clone())
                .unwrap_or(DefaultAssignee::Space),
        }
    }
}

impl Form for ComponentForm {
    fn tidy(&self) -> ComponentForm {
        ComponentForm {
            name: self.name.trim().into(),
            description: self.description.trim().into(),
            ..self.clone()
        }
    }

    fn of(json: &Value) -> ComponentForm {
        ComponentForm::of(json)
    }

    fn sent(name: &str, value: &Value) -> (&'static str, Value) {
        match name {
            "name" => ("name", value.clone()),
            "description" => ("description", value.clone()),
            "assignee" => ("assigneeType", value.clone()),
            // Jira does nothing with `null` here, and an empty one takes the lead away.
            _ if value.is_null() => ("leadAccountId", json!("")),
            _ => ("leadAccountId", value["id"].clone()),
        }
    }
}

impl FilterForm {
    /// From a filter in the lists.
    pub fn of(json: &Value) -> FilterForm {
        let (viewers, editors) = shares(json);
        FilterForm {
            name: text(json, "name"),
            description: text(json, "description"),
            jql: text(json, "jql"),
            viewers,
            editors,
        }
    }
}

impl FilterForm {
    /// Whether Jira would store these viewers the same as the ones in here.
    pub fn has_viewers(&self, viewers: &[Share]) -> bool {
        let other = FilterForm {
            viewers: viewers.to_vec(),
            ..self.clone()
        };
        let (ours, theirs) = (self.tidy().viewers, other.tidy().viewers);
        ours.iter().all(|it| theirs.contains(it)) && theirs.iter().all(|it| ours.contains(it))
    }
}

impl Form for FilterForm {
    fn tidy(&self) -> FilterForm {
        let mut viewers = self.viewers.clone();
        // Who may change it may see it, so Jira keeps those only there.
        viewers.retain(|share| *share == Share::Hidden || !self.editors.contains(share));
        let has_more = viewers.contains(&Share::Hidden) || viewers.contains(&Share::Public);
        if viewers.contains(&Share::Everyone) && !has_more {
            viewers = vec![Share::Everyone];
        }
        FilterForm {
            name: self.name.trim().into(),
            description: self.description.trim().into(),
            jql: self.jql.trim().into(),
            viewers,
            editors: self.editors.clone(),
        }
    }

    fn of(json: &Value) -> FilterForm {
        FilterForm::of(json)
    }

    fn sent(name: &str, value: &Value) -> (&'static str, Value) {
        match name {
            "jql" => ("jql", value.clone()),
            name => DashboardForm::sent(name, value),
        }
    }
}

impl DashboardForm {
    /// From a dashboard in the lists.
    pub fn of(json: &Value) -> DashboardForm {
        let (viewers, editors) = shares(json);
        DashboardForm {
            name: text(json, "name"),
            description: text(json, "description"),
            viewers,
            editors,
        }
    }
}

impl Form for DashboardForm {
    fn tidy(&self) -> DashboardForm {
        let mut viewers = self.viewers.clone();
        // Then Jira drops the others. What Jirst can't send back stays, so saving can say so.
        if viewers.contains(&Share::Everyone) {
            viewers.retain(|share| {
                matches!(share, Share::Everyone | Share::Public) || share.json().is_none()
            });
        }
        DashboardForm {
            name: self.name.trim().into(),
            description: self.description.trim().into(),
            viewers,
            editors: self.editors.clone(),
        }
    }

    fn of(json: &Value) -> DashboardForm {
        DashboardForm::of(json)
    }

    fn sent(name: &str, value: &Value) -> (&'static str, Value) {
        let shares = || {
            let shares: Vec<Share> = serde_json::from_value(value.clone()).unwrap_or_default();
            json!(shares.iter().filter_map(Share::json).collect::<Vec<_>>())
        };
        match name {
            "name" => ("name", value.clone()),
            "description" => ("description", value.clone()),
            "viewers" => ("sharePermissions", shares()),
            _ => ("editPermissions", shares()),
        }
    }
}

/// Who can see a filter or dashboard, and who can change it.
fn shares(json: &Value) -> (Vec<Share>, Vec<Share>) {
    let shares = |name: &str| {
        let all = json[name].as_array().into_iter().flatten();
        all.map(Share::of).collect::<Vec<_>>()
    };
    let mut editors = shares("editPermissions");
    for share in &mut editors {
        // Jira can only add a role to those who see it.
        if matches!(share, Share::Role { .. }) {
            *share = Share::Hidden;
        }
    }
    (shares("sharePermissions"), editors)
}

impl Share {
    /// From one of the shares of a filter or dashboard.
    pub fn of(json: &Value) -> Share {
        let id = |value: &Value| value.as_str().map(String::from);
        let share = match json["type"].as_str() {
            Some("authenticated" | "loggedin") => Some(Share::Everyone),
            Some("global") => Some(Share::Public),
            Some("project") => id(&json["project"]["id"]).and_then(|space| {
                Some(match &json["role"] {
                    Value::Null => Share::Space { id: space },
                    role => Share::Role {
                        space,
                        role: match &role["id"] {
                            Value::Number(id) => id.to_string(),
                            other => id(other)?,
                        },
                    },
                })
            }),
            Some("group") => id(&json["group"]["groupId"]).map(|id| Share::Group { id }),
            Some("user") => id(&json["user"]["accountId"]).map(|id| Share::Person { id }),
            _ => None,
        };
        share.unwrap_or(Share::Hidden)
    }

    /// `None` for what can't go in a list. Jira would store a role as everyone in its space.
    pub(super) fn json(&self) -> Option<Value> {
        Some(match self {
            Share::Everyone => json!({"type": "authenticated"}),
            Share::Public => json!({"type": "global"}),
            Share::Space { id } => json!({"type": "project", "project": {"id": id}}),
            Share::Group { id } => json!({"type": "group", "group": {"groupId": id}}),
            Share::Person { id } => json!({"type": "user", "user": {"accountId": id}}),
            Share::Role { .. } | Share::Hidden => return None,
        })
    }

    /// How Jira wants it when it is added on its own, which also works for a role.
    pub(super) fn alone(&self) -> Option<Value> {
        Some(match self {
            Share::Everyone => json!({"type": "authenticated"}),
            Share::Public => json!({"type": "global"}),
            Share::Space { id } => json!({"type": "project", "projectId": id}),
            Share::Role { space, role } => {
                json!({"type": "projectRole", "projectId": space, "projectRoleId": role})
            }
            Share::Group { id } => json!({"type": "group", "groupId": id}),
            Share::Person { id } => json!({"type": "user", "accountId": id}),
            Share::Hidden => return None,
        })
    }
}

/// Whether two values of a field mean the same.
pub(super) fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        // The order of shares means nothing.
        (Value::Array(a), Value::Array(b)) => {
            a.iter().all(|it| b.contains(it)) && b.iter().all(|it| a.contains(it))
        }
        // People, whose names and addresses can change.
        (Value::Object(a), Value::Object(b)) if a.contains_key("id") => a.get("id") == b.get("id"),
        _ => a == b,
    }
}
