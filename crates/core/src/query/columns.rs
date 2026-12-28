//! The columns of a list of work items, and what is in a cell.

use serde_json::Value;

use crate::{
    agents,
    details::{self, Shown},
    development,
    model::{Reference, WorkItem},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Columns {
    /// Ids of fields, such as `issuekey` or `customfield_10019`.
    pub fields: Vec<String>,
    pub from: ColumnsFrom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnsFrom {
    /// The defaults of the account, or those of the site.
    Mine,
    /// The id of a filter with columns of its own.
    Filter(String),
}

/// An empty text when there is nothing in the field.
pub fn cell(item: &WorkItem, field: &Reference) -> Shown {
    let empty = || Shown::Text(String::new());
    let value = &item.fields[&*field.id];
    let count = |name: &str| value[name].as_f64().map_or_else(empty, Shown::Number);
    let names = |list: &Value, name: &dyn Fn(&Value) -> Option<String>| {
        let names: Vec<_> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(name)
            .collect();
        if names.is_empty() {
            empty()
        } else {
            Shown::Tags(names)
        }
    };
    let text = |value: &Value| value.as_str().map(String::from);
    match &*field.id {
        "issuekey" => Shown::Text(item.key.clone()),
        "aggregatetimespent" | "aggregatetimeoriginalestimate" | "aggregatetimeestimate" => value
            .as_u64()
            .map_or_else(empty, |seconds| Shown::Text(hours(seconds))),
        "progress" | "aggregateprogress" => match value["percent"].as_f64() {
            Some(percent) => Shown::Text(format!("{percent}%")),
            None => empty(),
        },
        // Without an estimate it is -1.
        "workratio" => match value.as_i64() {
            Some(percent @ 0..) => Shown::Text(format!("{percent}%")),
            _ => empty(),
        },
        "votes" => count("votes"),
        "watches" => count("watchCount"),
        "comment" | "worklog" => count("total"),
        "attachment" => names(value, &|it| text(&it["filename"])),
        "subtasks" => names(value, &|it| text(&it["key"])),
        "issuelinks" => names(value, &|it| {
            text(&it["outwardIssue"]["key"]).or(text(&it["inwardIssue"]["key"]))
        }),
        _ if details::type_of(&field.json["schema"]) == development::FIELD_TYPE => {
            match development::read(value) {
                Some(it) => Shown::Text(it.words()),
                None if development::has_some(value) => Shown::Unknown,
                None => empty(),
            }
        }
        _ if details::type_of(&field.json["schema"]) == agents::FIELD_TYPE => {
            let all = agents::read(value).unwrap_or_default();
            all.first()
                .map_or_else(empty, |it| Shown::Text(it.state.words().into()))
        }
        _ => details::value(item, field).unwrap_or_else(empty),
    }
}

/// Never in days, because only Jira knows how many hours a day has here.
fn hours(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{edits::Person, model::RefKind};

    #[test]
    fn cells() {
        let person = json!({"accountId": "70121:kim", "displayName": "Kim"});
        let rich = json!({"type": "doc", "version": 1, "content": [{"type": "rule"}]});
        let item = WorkItem {
            id: 1,
            key: "AB-1".into(),
            space_key: "AB".into(),
            updated: "2026-12-24T10:00:00Z".parse().unwrap(),
            fields: json!({
                "summary": "One", "status": {"id": "1", "name": "Done"}, "assignee": person,
                "labels": ["a", "b"], "duedate": "2026-12-24", "description": rich,
                "created": "2026-12-24T20:59:18.731+0100", "environment": {"type": "doc", "content": []},
                "parent": {"id": "9", "key": "AB-9", "fields": {"summary": "Epic"}},
                "customfield_1": -2.5, "customfield_2": "https://example.com",
                "customfield_3": [person], "customfield_4": {"links": {}},
                "customfield_5": "{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}}",
                "customfield_6": "{}", "customfield_7": [{"sessionId": "s", "state": "WORKING",
                    "agentAccountId": "robin", "startTime": "2026-12-24T10:00:00Z",
                    "lastStateChangeAt": "2026-12-24T10:00:00Z"}], "timespent": 5400, "timetracking": {"timeSpent": "1h 30m"},
                "aggregatetimespent": 108_000, "aggregatetimeestimate": 5400,
                "aggregatetimeoriginalestimate": 1800, "workratio": -1,
                "aggregateprogress": {"progress": 1, "total": 2, "percent": 50},
                "votes": {"votes": 0}, "watches": {"watchCount": 3}, "comment": {"total": 21},
                "subtasks": [{"key": "AB-2"}], "attachment": [{"filename": "a.png"}],
                "issuelinks": [{"inwardIssue": {"key": "AB-3"}}, {"outwardIssue": {"key": "AB-4"}}],
            }),
        };
        let kim = Person::of(&person).unwrap();
        let text = |text: &str| Shown::Text(text.into());
        let tags = |tags: &[&str]| Shown::Tags(tags.iter().map(|tag| tag.to_string()).collect());
        for (id, kind, custom, shown) in [
            ("issuekey", "", "", text("AB-1")),
            ("summary", "string", "", text("One")),
            ("status", "status", "", text("Done")),
            ("assignee", "user", "", Shown::Person(kim.clone())),
            ("labels", "array", "", tags(&["a", "b"])),
            (
                "duedate",
                "date",
                "",
                Shown::Date("2026-12-24".parse().unwrap()),
            ),
            (
                "created",
                "datetime",
                "",
                Shown::Time("2026-12-24T19:59:18.731Z".parse().unwrap()),
            ),
            ("description", "string", "", Shown::Rich(rich.clone())),
            (
                "parent",
                "",
                "",
                Shown::WorkItem {
                    key: "AB-9".into(),
                    summary: "Epic".into(),
                },
            ),
            ("customfield_1", "number", "float", Shown::Number(-2.5)),
            (
                "customfield_2",
                "string",
                "url",
                Shown::Link("https://example.com".into()),
            ),
            (
                "customfield_3",
                "array",
                "multiuserpicker",
                Shown::People(vec![kim]),
            ),
            ("customfield_4", "any", "", Shown::Unknown),
            ("timespent", "number", "", text("1h 30m")),
            // Only Jira knows whether these 30 hours are 3 or 4 days.
            ("aggregatetimespent", "number", "", text("30h")),
            ("aggregatetimeestimate", "number", "", text("1h 30m")),
            ("aggregatetimeoriginalestimate", "number", "", text("30m")),
            ("aggregateprogress", "progress", "", text("50%")),
            ("workratio", "number", "", text("")),
            ("votes", "votes", "", Shown::Number(0.0)),
            ("watches", "watches", "", Shown::Number(3.0)),
            ("comment", "comments-page", "", Shown::Number(21.0)),
            ("subtasks", "array", "", tags(&["AB-2"])),
            ("attachment", "array", "", tags(&["a.png"])),
            ("issuelinks", "array", "", tags(&["AB-3", "AB-4"])),
            ("environment", "string", "", text("")),
            (
                "customfield_5",
                "any",
                "devsummarycf",
                text("2 pull requests, merged"),
            ),
            ("customfield_6", "any", "devsummarycf", text("")),
            ("customfield_7", "array", "agent-sessions", text("Working")),
            ("customfield_8", "array", "agent-sessions", text("")),
            ("resolution", "resolution", "", text("")),
            ("customfield_9", "string", "textfield", text("")),
        ] {
            let field = Reference {
                kind: RefKind::Field,
                id: id.into(),
                name: id.into(),
                json: json!({"schema": {"type": kind, "custom": format!("com.example:{custom}")}}),
            };
            assert!(cell(&item, &field) == shown, "{id}");
        }
    }
}
