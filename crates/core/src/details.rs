//! Which fields of a work item the panel lists as its details, and in which order.

use std::collections::BTreeSet;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use crate::{
    adf::{self, Block},
    ask::FormField,
    edits::Person,
    facts::{date, time},
    model::{Reference, WorkItem},
};

/// The value of a field, in the shape it is drawn.
#[derive(Clone, PartialEq)]
pub enum Shown {
    Text(String),
    Number(f64),
    Date(NaiveDate),
    Time(DateTime<Utc>),
    /// When a service goal has to be met. It can be past.
    Due(DateTime<Utc>),
    Person(Person),
    People(Vec<Person>),
    Tags(Vec<String>),
    /// Rich text, for [`adf::read`].
    Rich(Value),
    /// Always one that is safe to open.
    Link(String),
    WorkItem {
        key: String,
        summary: String,
    },
    /// There is a value, but Jirst can't show it.
    Unknown,
}

#[derive(Clone, PartialEq)]
pub struct Detail {
    /// The id, such as `customfield_10019`.
    pub field: String,
    pub name: String,
    /// `None` for an empty field of the form.
    pub value: Option<Shown>,
}

/// Shown elsewhere in the panel, or not at all. Everything else with a value is a detail.
const LEFT_OUT: [&str; 23] = [
    "aggregateprogress",
    "aggregatetimeestimate",
    "aggregatetimeoriginalestimate",
    "aggregatetimespent",
    "attachment",
    "comment",
    "description",
    "issuelinks",
    "issuetype",
    "lastViewed",
    "progress",
    "project",
    "softArchived",
    "status",
    "statusCategory",
    "statuscategorychangedate",
    "subtasks",
    "summary",
    "timetracking",
    "votes",
    "watches",
    "worklog",
    "workratio",
];

/// The same for types of custom fields. The parent and the status took the place of the epic
/// fields, and the others hold codes that only Jira reads.
pub(crate) const LEFT_OUT_TYPES: [&str; 10] = [
    "agent-sessions",
    "devsummarycf",
    "firstresponsedate",
    "gh-epic-color",
    "gh-epic-link",
    "gh-epic-status",
    "gh-lexo-rank",
    "jpo-custom-field-parent",
    "jsw-issue-color",
    "timeinstatus",
];

/// Jira's order. Fields that aren't here come in between, by name.
const FIRST: [&str; 13] = [
    "assignee",
    "parent",
    "priority",
    "labels",
    "sprint",
    "fixVersions",
    "components",
    "duedate",
    "estimate",
    "timeoriginalestimate",
    "timeestimate",
    "timespent",
    "reporter",
];
const LAST: [&str; 3] = ["created", "updated", "resolutiondate"];

/// What is pinned until someone pins or unpins a field.
const PINNED: [&str; 8] = [
    "assignee", "parent", "priority", "labels", "sprint", "duedate", "estimate", "reporter",
];

/// The ids of the fields that are pinned until someone chooses, in order. `fields` are the site's,
/// and `estimate` is the field that the board of the work item uses for that.
pub fn pinned_at_first(fields: &[Reference], estimate: Option<&str>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for key in PINNED {
        let is_it = |field: &&Reference| {
            let custom = type_of(&field.json["schema"]);
            key_of(&field.id, &field.name, custom) == key
        };
        let found = fields.iter().filter(is_it).map(|field| field.id.as_str());
        match key {
            "sprint" => all.extend(found.map(String::from)),
            // A site can have one per kind of space. The form decides which of them shows.
            "estimate" => {
                let more =
                    estimate.filter(|id| !fields.iter().any(|it| it.id == *id && is_it(&it)));
                all.extend(more.into_iter().chain(found).map(String::from));
            }
            _ => all.push(key.into()),
        }
    }
    all
}

/// Whether the panel shows a field as a detail, and not elsewhere or not at all.
pub fn is_detail(id: &str, schema: &Value) -> bool {
    !LEFT_OUT.contains(&id) && !LEFT_OUT_TYPES.contains(&type_of(schema))
}

/// Every field that the panel doesn't show elsewhere: those with a value, and those of `form`, what
/// someone can fill in. `fields` are the site's.
pub fn details(item: &WorkItem, fields: &[Reference], form: &[FormField]) -> Vec<Detail> {
    let filled = item.fields.as_object().into_iter().flatten();
    let filled = filled.filter(|(id, value)| !is_empty(id, value));
    let ids: BTreeSet<&String> = filled
        .map(|(id, _)| id)
        .chain(form.iter().map(|field| &field.id))
        .collect();
    let mut all = Vec::new();
    for id in ids {
        let field = fields.iter().find(|field| field.id == *id);
        let schema = field.map_or(&Value::Null, |field| &field.json["schema"]);
        if !is_detail(id, schema) {
            continue;
        }
        let custom = type_of(schema);
        let in_form = || form.iter().find(|field| field.id == *id);
        let name = field.map(|field| &field.name);
        let name = name.or_else(|| Some(&in_form()?.name)).unwrap_or(id);
        let detail = Detail {
            field: id.clone(),
            name: name.clone(),
            value: read(item, id, schema),
        };
        all.push((place(id, name, custom), name.to_lowercase(), detail));
    }
    all.sort_by(|(a, a_name, a_detail), (b, b_name, b_detail)| {
        (a, a_name, &a_detail.field).cmp(&(b, b_name, &b_detail.field))
    });
    all.into_iter().map(|(_, _, detail)| detail).collect()
}

/// The value of any field, also of one that the panel shows elsewhere. `None` when it is empty.
pub(crate) fn value(item: &WorkItem, field: &Reference) -> Option<Shown> {
    read(item, &field.id, &field.json["schema"])
}

fn read(item: &WorkItem, id: &str, schema: &Value) -> Option<Shown> {
    let value = &item.fields[id];
    if is_empty(id, value) {
        return None;
    }
    Some(match time_text(id) {
        // Only Jira knows how many hours a day has here, so it says it best.
        Some(text) => match item.fields["timetracking"][text].as_str() {
            Some(text) => Shown::Text(text.into()),
            None => Shown::Unknown,
        },
        None => shown(value, schema["type"].as_str(), type_of(schema)),
    })
}

/// Such as `textarea`. Empty for a field that every site has.
pub(crate) fn type_of(schema: &Value) -> &str {
    let custom = schema["custom"].as_str().unwrap_or_default();
    custom.rsplit(':').next().unwrap_or_default()
}

/// The name in the lists above. The sprint and the estimate have another id on every site.
fn key_of<'a>(id: &'a str, name: &str, custom: &str) -> &'a str {
    match custom {
        "gh-sprint" => "sprint",
        "jsw-story-points" => "estimate",
        // The estimate of company-managed spaces is a plain number field with this name.
        "float" if name.eq_ignore_ascii_case("story points") => "estimate",
        _ => id,
    }
}

fn place(id: &str, name: &str, custom: &str) -> usize {
    let key = key_of(id, name, custom);
    let at = |list: &[&str]| list.iter().position(|field| *field == key);
    match (at(&FIRST), at(&LAST)) {
        (Some(at), _) => at,
        (_, Some(at)) => FIRST.len() + 1 + at,
        _ => FIRST.len(),
    }
}

/// Whether a field with a number holds seconds.
pub(crate) fn is_time(id: &str) -> bool {
    time_text(id).is_some()
}

/// Where `timetracking` has the text for a field with a number of seconds.
fn time_text(id: &str) -> Option<&'static str> {
    Some(match id {
        "timeoriginalestimate" => "originalEstimate",
        "timeestimate" => "remainingEstimate",
        "timespent" => "timeSpent",
        _ => return None,
    })
}

pub(crate) fn is_empty(id: &str, value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(_) if is_rich(value) => adf::read(value)
            .iter()
            .all(|block| matches!(block, Block::Paragraph { text, .. } if text.is_empty())),
        // It is always there, and only has something in it for a restricted work item.
        Value::Object(fields) if id == "issuerestriction" => {
            let restrictions = fields.get("issuerestrictions").and_then(Value::as_object);
            restrictions.is_some_and(|all| all.is_empty())
        }
        // A service goal that doesn't count for this request.
        Value::Object(fields) if fields.contains_key("completedCycles") => {
            fields["completedCycles"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && !fields.get("ongoingCycle").is_some_and(Value::is_object)
        }
        // Such as a field of a request after a move out of its service space.
        Value::Object(fields) => fields.keys().all(|key| key == "errorMessage"),
        _ => false,
    }
}

fn is_rich(value: &Value) -> bool {
    value["type"] == "doc" && value["content"].is_array()
}

/// How a request does against a service goal, such as "Time to resolution". While the clock runs that
/// is the moment it has to be done, because the time that is left changes by itself.
fn goal(value: &Value) -> Shown {
    let text = |text: &str| Shown::Text(text.into());
    let late = |cycle: &Value| cycle["breached"] == true;
    if let Some(now) = value.get("ongoingCycle").filter(|it| it.is_object()) {
        let until = now["breachTime"]["jira"].as_str().and_then(time);
        return match until {
            _ if now["paused"] == true && !late(now) => text("Paused"),
            Some(until) => Shown::Due(until),
            None if late(now) => text("Overdue"),
            None => text("Running"),
        };
    }
    match value["completedCycles"].as_array().and_then(|it| it.last()) {
        Some(done) if late(done) => text("Missed"),
        Some(_) => text("Met"),
        None => Shown::Unknown,
    }
}

/// Goes by the shape of the value. The type of the field only tells what a text is.
fn shown(value: &Value, kind: Option<&str>, custom: &str) -> Shown {
    match value {
        _ if custom == "sd-sla-field" => goal(value),
        // Its name says nothing about the decision.
        _ if custom == "sd-approvals" => Shown::Unknown,
        _ if custom == "vp-origin" => {
            name_of(&value["requestType"]).map_or(Shown::Unknown, Shown::Text)
        }
        Value::Number(number) => number.as_f64().map_or(Shown::Unknown, Shown::Number),
        Value::String(text) if custom == "url" && adf::is_safe_link(text) => {
            Shown::Link(text.clone())
        }
        Value::String(text) => {
            let read = |text| date(text).map(Shown::Date).or(time(text).map(Shown::Time));
            // What someone typed can look like a date.
            let known = if kind == Some("string") {
                None
            } else {
                read(text)
            };
            known.unwrap_or_else(|| Shown::Text(text.clone()))
        }
        Value::Array(list) => {
            let people: Option<Vec<Person>> = list.iter().map(Person::of).collect();
            let tags = || list.iter().map(name_of).collect::<Option<Vec<String>>>();
            match people {
                Some(people) => Shown::People(people),
                None => tags().map_or(Shown::Unknown, Shown::Tags),
            }
        }
        Value::Object(_) if is_rich(value) => Shown::Rich(value.clone()),
        Value::Object(_) => {
            if let Some(person) = Person::of(value) {
                return Shown::Person(person);
            }
            if let (Some(key), Some(summary)) =
                (value["key"].as_str(), value["fields"]["summary"].as_str())
            {
                return Shown::WorkItem {
                    key: key.into(),
                    summary: summary.into(),
                };
            }
            name_of(value).map_or(Shown::Unknown, Shown::Text)
        }
        Value::Null | Value::Bool(_) => Shown::Unknown,
    }
}

/// The name of an option, version, group and so on. An option can have one below it.
pub fn name_of(value: &Value) -> Option<String> {
    let names = [
        value,
        &value["name"],
        &value["displayName"],
        &value["value"],
    ];
    let name = names.into_iter().find_map(Value::as_str)?;
    Some(match name_of(&value["child"]) {
        Some(child) => format!("{name} - {child}"),
        None => name.into(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::RefKind;

    fn item(fields: Value) -> WorkItem {
        WorkItem {
            id: 1,
            key: "AB-1".into(),
            space_key: "AB".into(),
            updated: DateTime::from_timestamp(0, 0).unwrap(),
            fields,
        }
    }

    fn field(id: &str, name: &str, kind: &str, custom: &str) -> Reference {
        Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"schema": {"type": kind, "custom": format!("com.example:{custom}")}}),
        }
    }

    /// The value of a custom field with this type.
    fn value(kind: &str, custom: &str, value: Value) -> Option<Shown> {
        let field = field("customfield_1", "Field", kind, custom);
        let all = details(&item(json!({"customfield_1": value})), &[field], &[]);
        all.into_iter().next()?.value
    }

    fn text(text: &str) -> Option<Shown> {
        Some(Shown::Text(text.into()))
    }

    fn tags(tags: &[&str]) -> Option<Shown> {
        Some(Shown::Tags(
            tags.iter().map(|tag| tag.to_string()).collect(),
        ))
    }

    #[test]
    fn pinned_until_someone_chooses() {
        let site = [
            field("labels", "Labels", "array", ""),
            field("customfield_3", "Sprint", "array", "gh-sprint"),
            field("customfield_5", "Story Points", "number", "float"),
            field(
                "customfield_4",
                "Story point estimate",
                "number",
                "jsw-story-points",
            ),
            field("customfield_6", "Boats", "number", "float"),
        ];
        let first = [
            "assignee",
            "parent",
            "priority",
            "labels",
            "customfield_3",
            "duedate",
        ];
        let expected = |estimates: &[&'static str]| [&first[..], estimates, &["reporter"]].concat();
        let own = ["customfield_5", "customfield_4"];
        assert_eq!(pinned_at_first(&site, None), expected(&own));
        assert_eq!(pinned_at_first(&site, Some(own[1])), expected(&own));
        let boats = pinned_at_first(&site, Some("customfield_6"));
        assert_eq!(boats, expected(&["customfield_6", own[0], own[1]]));
    }

    #[test]
    fn details_in_jiras_order() {
        let person = json!({"accountId": "70121:kim", "displayName": "Kim"});
        let named = json!({"id": "1", "name": "One"});
        let time = "2026-12-24T20:59:18.731+0100";
        let item = item(json!({
            "created": time, "updated": time, "resolutiondate": time,
            "customfield_1": "x", "customfield_2": "y", "environment": "z", "resolution": named,
            "reporter": person, "assignee": person, "priority": named, "labels": ["a"],
            "customfield_20": [named], "customfield_16": 3.0, "customfield_41": 2.0,
            "timeoriginalestimate": 5400, "timetracking": {"originalEstimate": "1h 30m"},
            "fixVersions": [named], "components": [named], "duedate": "2026-12-24",
            "parent": {"id": "9", "key": "AB-9", "fields": {"summary": "Epic"}},
        }));
        let fields = [
            field("customfield_1", "zebra", "string", "textfield"),
            field("customfield_2", "Apple", "string", "textfield"),
            field("environment", "Omgeving", "string", ""),
            field("resolution", "Resolutie", "resolution", ""),
            field("customfield_20", "Sprint", "array", "gh-sprint"),
            field(
                "customfield_16",
                "Story point estimate",
                "number",
                "jsw-story-points",
            ),
            field("customfield_41", "Story Points", "number", "float"),
        ];
        let all = details(&item, &fields, &[]);
        let order: Vec<&str> = all.iter().map(|detail| &*detail.field).collect();
        assert_eq!(
            order,
            [
                "assignee",
                "parent",
                "priority",
                "labels",
                "customfield_20",
                "fixVersions",
                "components",
                "duedate",
                "customfield_16",
                "customfield_41",
                "timeoriginalestimate",
                "reporter",
                "customfield_2",
                "environment",
                "resolution",
                "customfield_1",
                "created",
                "updated",
                "resolutiondate",
            ]
        );
        let parent = Shown::WorkItem {
            key: "AB-9".into(),
            summary: "Epic".into(),
        };
        assert!(all[1].value == Some(parent));
        // As Jira writes it, because it knows how many hours a day has.
        assert!(all[10].value == Some(Shown::Text("1h 30m".into())));
    }

    #[test]
    fn every_value_is_there() {
        // The shapes that the test site gives.
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        assert!(value("date", "datepicker", json!("2026-12-24")) == Some(Shown::Date(date)));
        let time = Shown::Time("2026-12-24T19:59:18.731Z".parse().unwrap());
        let written = json!("2026-12-24T20:59:18.731+0100");
        assert!(value("datetime", "datetime", written) == Some(time));
        assert!(value("number", "float", json!(-2.0)) == Some(Shown::Number(-2.0)));
        let option = json!({"self": "x", "id": "1", "value": "Green"});
        assert!(value("option", "select", option.clone()) == text("Green"));
        let child = json!({"id": "1", "value": "Green", "child": {"id": "2", "value": "Dark"}});
        assert!(value("option-with-child", "cascadingselect", child) == text("Green - Dark"));
        assert!(value("array", "multiselect", json!([option])) == tags(&["Green"]));
        let versions = json!([{"id": "1", "name": "1.0"}, {"id": "2", "name": "2.0"}]);
        assert!(value("array", "multiversion", versions) == tags(&["1.0", "2.0"]));
        assert!(value("array", "labels", json!(["x", "y"])) == tags(&["x", "y"]));
        let group = json!({"name": "admins", "groupId": "a-b", "self": "x"});
        assert!(value("group", "grouppicker", group) == text("admins"));
        let kim = json!({"accountId": "70121:kim", "displayName": "Kim", "avatarUrls": {}});
        let named = Person {
            id: "70121:kim".into(),
            name: "Kim".into(),
            email: None,
        };
        let person = Shown::Person(named.clone());
        assert!(value("user", "userpicker", kim.clone()) == Some(person));
        let people = Shown::People(vec![named]);
        assert!(value("array", "multiuserpicker", json!([kim])) == Some(people));
        let rich = json!({"type": "doc", "version": 1, "content": [{"type": "rule"}]});
        assert!(value("string", "textarea", rich.clone()) == Some(Shown::Rich(rich)));

        // Someone typed this, so it stays as they typed it.
        assert!(value("string", "textfield", json!("2026-12-24")) == text("2026-12-24"));
        let link = Shown::Link("https://example.com".into());
        assert!(value("string", "url", json!("https://example.com")) == Some(link));
        assert!(value("string", "url", json!("file:///c:/x")) == text("file:///c:/x"));

        for odd in [
            json!({"links": {}}),
            json!([{"id": 1}]),
            json!([["x"]]),
            json!([{"name": "One"}, null]),
            json!(true),
        ] {
            assert!(
                value("any", "made-up", odd.clone()) == Some(Shown::Unknown),
                "{odd}"
            );
        }
        // Its name says nothing about the decision.
        let more = json!({"id": "1", "name": "Approval"});
        assert!(value("sd-approvals", "sd-approvals", json!([more])) == Some(Shown::Unknown));
        let goal = |cycles: Value| {
            let mut all = json!({"id": "1", "name": "Time to resolution", "completedCycles": []});
            all.as_object_mut()
                .unwrap()
                .extend(cycles.as_object().unwrap().clone());
            value("sd-servicelevelagreement", "sd-sla-field", all)
        };
        let until = "2026-12-28T17:00:00.000+0100";
        let now = |breached, paused| {
            let until = json!({"jira": until});
            goal(json!({"ongoingCycle": {
                "breachTime": until, "breached": breached, "paused": paused,
            }}))
        };
        let due = Some(Shown::Due(crate::facts::time(until).unwrap()));
        assert!(now(false, false) == due);
        assert!(now(true, false) == due && now(true, true) == due);
        assert!(now(false, true) == text("Paused"));
        assert!(goal(json!({"ongoingCycle": {"breached": true}})) == text("Overdue"));
        assert!(goal(json!({"completedCycles": [{"breached": false}]})) == text("Met"));
        assert!(goal(json!({"completedCycles": [{"breached": true}]})) == text("Missed"));
        assert!(goal(json!({})).is_none());
        assert!(goal(json!({"ongoingCycle": null})).is_none());
        assert!(goal(json!({"ongoingCycle": {}})) == text("Running"));
        let kind = json!({"requestType": {"id": "1", "name": "Get IT help"}, "_links": {}});
        assert!(value("sd-customerrequesttype", "vp-origin", kind) == text("Get IT help"));
        for empty in [
            json!({"type": "doc", "version": 1, "content": [{"type": "paragraph"}]}),
            json!(null),
            json!(""),
            json!(" "),
            json!([]),
            json!({}),
            json!({"type": "doc", "version": 1, "content": []}),
        ] {
            assert!(value("any", "made-up", empty.clone()).is_none(), "{empty}");
        }

        // A field that isn't in the list of fields yet.
        let all = details(&item(json!({"customfield_7": "x"})), &[], &[]);
        assert_eq!(all[0].name, "customfield_7");
        assert!(all[0].value == Some(Shown::Text("x".into())));
    }

    #[test]
    fn leaves_out_what_is_shown_elsewhere_or_not_at_all() {
        let mut fields = json!({});
        for id in [
            "aggregateprogress",
            "aggregatetimeestimate",
            "aggregatetimeoriginalestimate",
            "aggregatetimespent",
            "attachment",
            "comment",
            "description",
            "issuelinks",
            "issuetype",
            "lastViewed",
            "progress",
            "project",
            "softArchived",
            "status",
            "statusCategory",
            "statuscategorychangedate",
            "subtasks",
            "summary",
            "timetracking",
            "votes",
            "watches",
            "worklog",
            "workratio",
        ] {
            fields[id] = json!("x");
        }
        fields["issuerestriction"] = json!({"issuerestrictions": {}, "shouldDisplay": true});
        let types = [
            "devsummarycf",
            "gh-epic-color",
            "gh-epic-link",
            "gh-epic-status",
            "gh-lexo-rank",
            "jpo-custom-field-parent",
            "jsw-issue-color",
            "firstresponsedate",
            "timeinstatus",
        ];
        let references = types.map(|custom| {
            fields[custom] = json!("x");
            field(custom, custom, "any", custom)
        });
        let left: Vec<String> = details(&item(fields), &references, &[])
            .into_iter()
            .map(|detail| detail.field)
            .collect();
        assert_eq!(left, Vec::<String>::new());

        // Who may see it is worth knowing, also when Jirst can't say who.
        let roles = json!({"issuerestrictions": {"projectrole": [{"id": "1"}]}});
        let all = details(&item(json!({"issuerestriction": roles})), &[], &[]);
        assert!(all[0].value == Some(Shown::Unknown));
    }

    #[test]
    fn same_name_twice() {
        let fields = [
            field("customfield_2", "Team", "team", "atlassian-team"),
            field("customfield_1", "Team", "string", "textfield"),
        ];
        let item = item(json!({
            "customfield_1": "Blue", "customfield_2": {"id": "a-b", "name": "Red"},
        }));
        let all = details(&item, &fields, &[]);
        let shown: Vec<_> = all.iter().map(|d| (&*d.field, &*d.name)).collect();
        assert_eq!(
            shown,
            [("customfield_1", "Team"), ("customfield_2", "Team")]
        );
        assert!(all[0].value == Some(Shown::Text("Blue".into())));
        assert!(all[1].value == Some(Shown::Text("Red".into())));
    }

    #[test]
    fn empty_fields_of_the_form() {
        let empty = |id: &str, name: &str| FormField {
            id: id.into(),
            name: name.into(),
            required: false,
            kind: crate::ask::FieldKind::Text,
            default: None,
            operations: Vec::new(),
        };
        let form = [
            empty("summary", "Summary"),
            empty("duedate", "Due date"),
            empty("labels", "Labels"),
            empty("customfield_1", "Not on the site"),
        ];
        let item = item(
            json!({"duedate": "2026-12-24", "environment": null, "labels": [],
            "customfield_1": {"errorMessage": "Not a request"}}),
        );
        let site = [field("labels", "Etiketten", "array", "")];
        let all = details(&item, &site, &form);
        let all: Vec<_> = all
            .iter()
            .map(|it| (&*it.name, it.value.is_some()))
            .collect();
        let expected = [
            ("Etiketten", false),
            ("Due date", true),
            ("Not on the site", false),
        ];
        assert_eq!(all, expected);
    }
}
