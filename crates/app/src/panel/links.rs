//! The linked work items, in a table with their relation first.

use gpui_kit::{AnyElement, App, Context, IntoElement, prelude::*};
use jirst_core::{facts::Facts, model::WorkItem};
use serde_json::Value;

use super::{
    Open, Panel, part,
    tables::{Filled, Which},
};
use crate::{
    board::card::shown_key,
    table::{ItemRow, Setup},
};

/// A linked work item as the open one describes it. If it's in the local copy, that is newer.
pub(crate) struct Linked {
    /// The id of the link.
    pub link: String,
    /// In the words of the site, such as "is blocked by".
    pub relation: String,
    pub id: Option<u64>,
    pub key: String,
    pub fields: Value,
}

/// Those with the same relation are together.
pub(crate) fn read(all: &Value) -> Vec<Linked> {
    let mut found: Vec<Linked> = Vec::new();
    let mut relations: Vec<String> = Vec::new();
    for link in all.as_array().into_iter().flatten() {
        // Each link has one of the two: the other end is the open work item itself.
        let ends = [("inwardIssue", "inward"), ("outwardIssue", "outward")];
        for (end, relation) in ends {
            let item = &link[end];
            let Some(key) = item["key"].as_str() else {
                continue;
            };
            let relation = link["type"][relation].as_str().unwrap_or("is linked to");
            if !relations.iter().any(|it| it == relation) {
                relations.push(relation.into());
            }
            found.push(Linked {
                link: link["id"].as_str().unwrap_or_default().into(),
                relation: relation.into(),
                id: item["id"].as_str().and_then(|id| id.parse().ok()),
                key: key.into(),
                fields: item["fields"].clone(),
            });
        }
    }
    found.sort_by_key(|it| relations.iter().position(|name| *name == it.relation));
    found
}

/// The links that Jira has, so they can go away again.
pub(crate) fn removable(item: &WorkItem) -> Vec<Linked> {
    let mut all = read(&item.fields["issuelinks"]);
    all.retain(|it| !it.link.is_empty());
    all
}

pub(super) fn rows(panel: &Panel, all: &[Linked], setup: &Setup, cx: &App) -> Option<Filled> {
    let (index, names) = panel.facts(cx)?;
    let may_link = panel.content().is_some_and(|it| it.may.link);
    let time = panel.work_time();
    let mut relations: Vec<&str> = Vec::new();
    let mut rows = Vec::new();
    for linked in all {
        let place = relations.iter().position(|it| *it == linked.relation);
        let place = place.unwrap_or_else(|| {
            relations.push(&linked.relation);
            relations.len() - 1
        });
        let here = linked.id.and_then(|id| index.item(id));
        let mut row = match here {
            Some(item) => ItemRow::new(item, setup, names, &time),
            None => {
                let item = Facts::of(&WorkItem {
                    id: linked.id.unwrap_or(0),
                    key: linked.key.clone(),
                    space_key: String::new(),
                    updated: Default::default(),
                    fields: linked.fields.clone(),
                });
                let mut row = ItemRow::new(&item, setup, names, &time);
                row.id = None;
                row
            }
        };
        row = row.relation(&linked.relation, place);
        if may_link && !linked.link.is_empty() {
            let label = format!("Remove the link to {}", shown_key(&linked.key));
            row.remove = Some((label.into(), linked.link.clone()));
        }
        rows.push((row, here));
    }
    Some(panel.with_rights(rows, names))
}

pub(super) fn render(panel: &Panel, open: &Open, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let content = open.content.as_ref()?;
    if content.links.is_empty() {
        return None;
    }
    let table = open.tables.as_ref()?.links.clone();
    let columns = panel.columns_button(Which::Links, cx);
    let links = part("Linked work items", Some(columns), cx).child(table);
    Some(links.into_any_element())
}
