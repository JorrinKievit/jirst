//! The linked work items, by relation.

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, SharedString, base::TestSupportExt, component::v_flex,
    div, prelude::*,
};
use jirst_core::jql::Names;
use serde_json::Value;

use super::{Content, Panel, part, related::Row};
use crate::{
    board::card::work_type_of,
    theme::ActiveRoles,
    ui::{Priority, StatusCategory, WorkType},
};

/// Linked work items with the same relation to the open one.
pub(super) struct Group {
    /// In the words of the site, such as "is blocked by".
    relation: SharedString,
    items: Vec<Linked>,
}

/// A linked work item as the open one describes it. If it's in the local copy, that is newer.
struct Linked {
    id: Option<u64>,
    key: String,
    fields: Value,
}

pub(super) fn read(all: &Value) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for link in all.as_array().into_iter().flatten() {
        // Each link has one of the two: the other end is the open work item itself.
        let ends = [("inwardIssue", "inward"), ("outwardIssue", "outward")];
        for (end, relation) in ends {
            let item = &link[end];
            let Some(key) = item["key"].as_str() else {
                continue;
            };
            let relation = link["type"][relation].as_str().unwrap_or("is linked to");
            let linked = Linked {
                id: item["id"].as_str().and_then(|id| id.parse().ok()),
                key: key.into(),
                fields: item["fields"].clone(),
            };
            match groups.iter_mut().find(|group| group.relation == relation) {
                Some(group) => group.items.push(linked),
                None => groups.push(Group {
                    relation: relation.to_string().into(),
                    items: vec![linked],
                }),
            }
        }
    }
    groups
}

impl Row {
    fn of_link(linked: &Linked, names: &Names) -> Row {
        let text = |value: &Value| {
            value
                .as_str()
                .map(|text| SharedString::from(text.to_string()))
        };
        let fields = &linked.fields;
        let category = StatusCategory::of(fields["status"]["statusCategory"]["key"].as_str());
        let level = fields["priority"]["id"].as_str();
        let level = level.and_then(|id| names.priority_level(id));
        let key = SharedString::from(linked.key.clone());
        let kind = fields["issuetype"]["id"].as_str();
        Row {
            summary: text(&fields["summary"]).unwrap_or(key.clone()),
            key,
            kind: kind.map_or(WorkType::Other, |id| work_type_of(id, names)),
            priority: level
                .zip(text(&fields["priority"]["name"]))
                .map(|(level, name)| (Priority::ALL[level], name)),
            // Jira doesn't say who has it.
            assignee: None,
            status: text(&fields["status"]["name"]).map(|name| (name, category)),
            is_done: category == StatusCategory::Done,
        }
    }
}

pub(super) fn render(
    panel: &Panel,
    content: &Content,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    if content.links.is_empty() {
        return None;
    }
    let groups: Vec<_> = {
        let (index, names) = panel.facts(cx)?;
        let groups = content.links.iter().map(|group| {
            let rows = group.items.iter().map(|linked| {
                let here = linked.id.and_then(|id| index.item(id));
                match here {
                    Some(item) => (Row::of(item, names), true),
                    None => (Row::of_link(linked, names), false),
                }
            });
            (group.relation.clone(), rows.collect::<Vec<_>>())
        });
        groups.collect()
    };
    let groups = groups.into_iter().map(|(relation, rows)| {
        let rows = rows.into_iter();
        let rows: Vec<_> = rows
            .map(|(row, is_here)| panel.row(row, is_here, cx))
            .collect();
        let title = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(relation.clone());
        v_flex()
            .id(relation.clone())
            .role(Role::Group)
            .aria_label(relation)
            .test_support()
            .child(title)
            .child(v_flex().mx_neg_2().children(rows))
    });
    let groups: Vec<_> = groups.collect();
    let links = part("Linked work items", None, cx);
    Some(
        links
            .child(v_flex().gap_3().children(groups))
            .into_any_element(),
    )
}
