//! Spaces.

use std::collections::HashSet;

use serde_json::Value;

use super::{V2, address, id_in, labels_in, operations_in, text_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::Space,
};

/// Whether this person has Confluence at all.
pub(crate) fn any(client: &Client) -> Result<(), ApiError> {
    let first = address(&format!("{V2}/spaces"), &[("limit", "1")]);
    client.get(&first, &[]).map(drop)
}

/// Every space, with whether `me` starred it.
pub(crate) fn all(client: &Client, me: &str) -> Result<Vec<Space>, ApiError> {
    let list = |more: &[(&str, &str)]| {
        let query = [&[("limit", "250"), ("description-format", "plain")], more].concat();
        whole(client, address(&format!("{V2}/spaces"), &query))
    };
    let starred = list(&[("favorited-by", me)])?;
    let starred: HashSet<u64> = starred.iter().filter_map(|it| id_in(&it["id"])).collect();
    let read = |it: &Value| {
        let mut space = read(it)?;
        space.starred = Some(starred.contains(&space.id));
        Some(space)
    };
    let all = list(&[])?;
    let read: Option<Vec<Space>> = all.iter().map(read).collect();
    // One that is left out would look like a space that this person lost.
    read.ok_or_else(|| ApiError::Unexpected("a space without what it needs".into()))
}

/// Those of these ids that are there.
pub(crate) fn by_id(client: &Client, ids: &[u64]) -> Result<Vec<u64>, ApiError> {
    let mut found = Vec::new();
    for ids in ids.chunks(200) {
        let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
        let query = ids.iter().map(|id| ("ids", &**id));
        let query: Vec<_> = query.chain([("limit", "250")]).collect();
        let all = whole(client, address(&format!("{V2}/spaces"), &query))?;
        found.extend(all.iter().filter_map(|it| id_in(&it["id"])));
    }
    Ok(found)
}

pub(crate) fn is_starred(client: &Client, id: u64, me: &str) -> Result<bool, ApiError> {
    let id = id.to_string();
    let query = [("ids", &*id), ("favorited-by", me), ("limit", "1")];
    let found = whole(client, address(&format!("{V2}/spaces"), &query))?;
    Ok(!found.is_empty())
}

/// One with its categories, and what this person may do in it.
pub(crate) fn one(client: &Client, id: u64) -> Result<Space, ApiError> {
    let query = [
        ("description-format", "plain"),
        ("include-labels", "true"),
        ("include-operations", "true"),
    ];
    let it = client.get(&address(&format!("{V2}/spaces/{id}"), &query), &[])?;
    let unreadable = || ApiError::Unexpected("a space without what it needs".into());
    let mut space = read(&it).ok_or_else(unreadable)?;
    space.categories = labels_in(&it, "team");
    space.operations = operations_in(&it, "space");
    Ok(space)
}

fn read(it: &Value) -> Option<Space> {
    Some(Space {
        id: id_in(&it["id"])?,
        key: text_in(&it["key"])?,
        name: text_in(&it["name"])?,
        personal: it["type"] == "personal",
        archived: it["status"] == "archived",
        description: text_in(&it["description"]["plain"]["value"]).unwrap_or_default(),
        home: id_in(&it["homepageId"]),
        categories: None,
        starred: None,
        operations: None,
    })
}
