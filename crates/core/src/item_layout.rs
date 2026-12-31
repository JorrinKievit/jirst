//! Which fields Jira shows on a work item and in which order, as an admin arranged them.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    api::{ApiError, Client},
    details::type_of,
    model::{Reference, WorkItem},
};

/// Where Jira shows a field, from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Part {
    /// Below the description.
    Text,
    /// In the details, also without a value.
    Always,
    /// In the details, and behind "Show more fields" without a value.
    WhenFilled,
}

/// The fields that Jira shows, from top to bottom. It hides all others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemLayout(Vec<(String, Part)>);

/// Jira has one panel for all service goals.
const SERVICE_GOALS: &str = "SLA_PANEL";

// `edges` and `totalCount`, because `nodes` is going away.
const QUERY: &str = "query ItemLayout($i: ID!) { jira { issueContainersByType(input: { \
    issueId: $i, supportDefaultTab: true, systemContainerTypes: \
    [CONTENT, REQUEST, REQUEST_PORTAL, PRIMARY, CONTEXT, CUSTOMER_CONTEXT, SECONDARY]}) { \
    ... on JiraIssueItemContainers { containers { containerType items { totalCount edges { node { \
    ... on JiraIssueItemFieldItem { fieldItemId } ... on JiraIssueItemPanelItem { panelItemId } \
    ... on JiraIssueItemGroupContainer { items { totalCount edges { node { \
    ... on JiraIssueItemFieldItem { fieldItemId } ... on JiraIssueItemPanelItem { panelItemId } } } } } \
    ... on JiraIssueItemTabContainer { items { totalCount edges { node { \
    ... on JiraIssueItemFieldItem { fieldItemId } } } } } \
    } } } } } } } }";

impl ItemLayout {
    /// The first place counts for a field that comes twice.
    pub fn new(fields: impl IntoIterator<Item = (String, Part)>) -> ItemLayout {
        let mut all: Vec<(String, Part)> = Vec::new();
        for (id, part) in fields {
            if !all.iter().any(|(known, _)| *known == id) {
                all.push((id, part));
            }
        }
        all.sort_by_key(|(_, part)| *part);
        ItemLayout(all)
    }

    /// `None` when Jira doesn't say everything, because a field that isn't in it gets hidden.
    fn read(answer: &Value) -> Option<ItemLayout> {
        let mut all = Vec::new();
        for container in answer["containers"].as_array()? {
            let part = match container["containerType"].as_str()? {
                "PRIMARY" | "CONTEXT" | "CUSTOMER_CONTEXT" => Part::Always,
                "SECONDARY" => Part::WhenFilled,
                "CONTENT" | "REQUEST" | "REQUEST_PORTAL" => Part::Text,
                _ => continue,
            };
            let mut ids = Vec::new();
            read_items(&container["items"], &mut ids)?;
            all.extend(ids.into_iter().map(|id| (id, part)));
        }
        // What a request form has can be in the details too, and belongs there.
        all.sort_by_key(|(_, part)| *part == Part::Text);
        (!all.is_empty()).then(|| ItemLayout::new(all))
    }

    /// The part and place of a field. `None` when Jira hides it.
    pub fn place(&self, id: &str, schema: &Value) -> Option<(Part, usize)> {
        let id = match type_of(schema) {
            "sd-sla-field" => SERVICE_GOALS,
            _ => id,
        };
        let at = self.0.iter().position(|(known, _)| known == id)?;
        Some((self.0[at].1, at))
    }

    /// The fields that show without a value too.
    pub fn always(&self) -> impl Iterator<Item = &str> {
        let all = self.0.iter().filter(|(_, part)| *part != Part::WhenFilled);
        all.map(|(id, _)| id.as_str())
    }

    /// The setting that keeps the layout for this work item: each space, work type and request type
    /// has its own. `None` when Jira left out what the work item is.
    pub fn setting(item: &WorkItem, site: &[Reference]) -> Option<String> {
        let id = |field: &str| item.fields[field]["id"].as_str();
        let (space, work_type) = (id("project")?, id("issuetype")?);
        let request = site
            .iter()
            .find(|field| type_of(&field.json["schema"]) == "vp-origin")
            .and_then(|field| item.fields[&field.id]["requestType"]["id"].as_str());
        let request = request.map(|id| format!(".{id}")).unwrap_or_default();
        Some(format!("app.layout.{space}.{work_type}{request}"))
    }
}

/// Adds the ids of the fields in a list and in the groups and tabs in it.
fn read_items(items: &Value, ids: &mut Vec<String>) -> Option<()> {
    let edges = items["edges"].as_array()?;
    if items["totalCount"].as_u64()? > edges.len() as u64 {
        return None;
    }
    for edge in edges {
        let node = &edge["node"];
        if node["items"].is_object() {
            read_items(&node["items"], ids)?;
            continue;
        }
        match (node["fieldItemId"].as_str(), node["panelItemId"].as_str()) {
            // One field to Jira, and the original estimate has a place of its own.
            (Some("timetracking"), _) => ids.extend(["timeestimate", "timespent"].map(Into::into)),
            (Some(id), _) | (None, Some(id)) => ids.push(id.into()),
            (None, None) => {}
        }
    }
    Some(())
}

impl Client {
    pub(crate) fn item_layout(&self, item: u64) -> Result<ItemLayout, ApiError> {
        let id = format!("ari:cloud:jira:{}:issue/{item}", self.cloud()?);
        let answer = self.graphql("ItemLayout", QUERY, &json!({"i": id}))?;
        ItemLayout::read(&answer["jira"]["issueContainersByType"])
            .ok_or_else(|| ApiError::Unexpected("no layout of a work item".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RefKind;

    fn list(ids: &[&str]) -> Value {
        let edges = ids.iter().map(|id| match *id == SERVICE_GOALS {
            true => json!({"node": {"panelItemId": id}}),
            false => json!({"node": {"fieldItemId": id}}),
        });
        json!({"totalCount": ids.len(), "edges": edges.collect::<Vec<_>>()})
    }

    fn order(layout: &ItemLayout) -> Vec<(&str, Part)> {
        layout.0.iter().map(|(id, part)| (&**id, *part)).collect()
    }

    /// As the test site gives it for a company-managed space.
    #[test]
    fn in_jiras_order() {
        let answer = json!({"containers": [
            {"containerType": "SECONDARY", "items": list(&["timetracking", "priority"])},
            {"containerType": "PRIMARY", "items": list(&["labels", "assignee"])},
            {"containerType": "CONTENT", "items": list(&["description", "customfield_1"])},
            {"containerType": "HIDDEN_ITEMS", "items": list(&["environment"])},
        ]});
        let layout = ItemLayout::read(&answer).unwrap();
        let expected = [
            ("description", Part::Text),
            ("customfield_1", Part::Text),
            ("labels", Part::Always),
            ("assignee", Part::Always),
            ("timeestimate", Part::WhenFilled),
            ("timespent", Part::WhenFilled),
            ("priority", Part::WhenFilled),
        ];
        assert_eq!(order(&layout), expected);
        assert_eq!(layout.place("environment", &Value::Null), None);
        assert_eq!(
            layout.place("labels", &Value::Null),
            Some((Part::Always, 2))
        );
        let always: Vec<&str> = layout.always().collect();
        assert_eq!(
            always,
            ["description", "customfield_1", "labels", "assignee"]
        );
    }

    /// And for a service space, where the fields are in groups.
    #[test]
    fn groups_of_a_request() {
        let group = |ids: &[&str]| json!({"node": {"items": list(ids)}});
        let groups = [
            group(&["assignee"]),
            group(&[SERVICE_GOALS, "priority"]),
            group(&[]),
        ];
        let answer = json!({"containers": [
            {"containerType": "REQUEST_PORTAL", "items": list(&["description", "priority"])},
            {"containerType": "CONTEXT", "items": {"totalCount": 3, "edges": groups}},
        ]});
        let layout = ItemLayout::read(&answer).unwrap();
        let expected = [
            ("description", Part::Text),
            ("assignee", Part::Always),
            (SERVICE_GOALS, Part::Always),
            ("priority", Part::Always),
        ];
        assert_eq!(order(&layout), expected);
        let goal = json!({"custom": "com.atlassian.servicedesk:sd-sla-field"});
        let place = layout.place("customfield_9", &goal);
        assert_eq!(place, Some((Part::Always, 2)));
    }

    /// Half a layout would hide fields that Jira shows.
    #[test]
    fn nothing_from_half_an_answer() {
        let mut cut = list(&["assignee"]);
        cut["totalCount"] = json!(2);
        let of =
            |items: Value| json!({"containers": [{"containerType": "PRIMARY", "items": items}]});
        for odd in [
            of(cut.clone()),
            of(json!({"totalCount": 1, "edges": [{"node": {"items": cut}}]})),
            of(json!(null)),
            of(list(&[])),
            json!({"containers": []}),
            json!({"__typename": "QueryError"}),
            json!(null),
        ] {
            assert_eq!(ItemLayout::read(&odd), None, "{odd}");
        }
    }

    #[test]
    fn one_per_request_type() {
        let item = |fields: Value| WorkItem {
            id: 1,
            key: "AB-1".into(),
            space_key: "AB".into(),
            updated: Default::default(),
            fields,
        };
        let site = [Reference {
            kind: RefKind::Field,
            id: "customfield_5".into(),
            name: "Request type".into(),
            json: json!({"schema": {"custom": "com.atlassian.servicedesk:vp-origin"}}),
        }];
        let mut fields = json!({"project": {"id": "1"}, "issuetype": {"id": "11"}});
        let setting = |fields: &Value| ItemLayout::setting(&item(fields.clone()), &site);
        assert_eq!(setting(&fields).unwrap(), "app.layout.1.11");
        fields["customfield_5"] = json!({"requestType": {"id": "7"}});
        assert_eq!(setting(&fields).unwrap(), "app.layout.1.11.7");
        assert_eq!(setting(&json!({"project": {"id": "1"}})), None);
    }
}
