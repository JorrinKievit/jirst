//! Spaces.

use std::collections::HashSet;

use serde_json::Value;

use super::{V1, V2, address, id_in, labels_in, operations_in, text_in, whole};
use crate::{
    api::{ApiError, Client},
    search::fold,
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

/// The one with this key, whatever its capitals, and who made it.
pub(crate) fn by_key(
    client: &Client,
    key: &str,
) -> Result<Option<(Space, Option<String>)>, ApiError> {
    let query = [("keys", key), ("description-format", "plain")];
    let found = whole(client, address(&format!("{V2}/spaces"), &query))?;
    let Some(it) = found.first() else {
        return Ok(None);
    };
    let space =
        read(it).ok_or_else(|| ApiError::Unexpected("a space without what it needs".into()))?;
    Ok(Some((space, text_in(&it["authorId"]))))
}

/// How many keys it tries for one name.
const TRIES: usize = 50;

/// A key for a new space, made from its name, that no space has which this person can see.
/// `None` when all that it can think of are taken.
pub fn free_key(client: &Client, name: &str) -> Result<Option<String>, ApiError> {
    free_key_but(client, name, &[])
}

/// The same, without these.
pub(crate) fn free_key_but(
    client: &Client,
    name: &str,
    taken: &[String],
) -> Result<Option<String>, ApiError> {
    let first = key_of(name);
    let more = (2..=TRIES).map(|n| format!("{first}{n}"));
    let all: Vec<String> = [first.clone()].into_iter().chain(more).collect();
    let query = all.iter().map(|it| ("keys", &**it));
    let query: Vec<_> = query.chain([("limit", "250")]).collect();
    let found = whole(client, address(&format!("{V2}/spaces"), &query))?;
    let found: Vec<&str> = found.iter().filter_map(|it| it["key"].as_str()).collect();
    let is_free =
        |key: &String| !taken.contains(key) && !found.iter().any(|it| it.eq_ignore_ascii_case(key));
    Ok(all.into_iter().find(is_free))
}

/// The first letters of the words, or the start of a single one.
fn key_of(name: &str) -> String {
    let name = fold(name);
    let words = name.split(|it: char| !it.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|it| !it.is_empty()).collect();
    let key: String = match words.as_slice() {
        [] => "space".into(),
        [one] => one.chars().take(10).collect(),
        all => all
            .iter()
            .filter_map(|it| it.chars().next())
            .take(10)
            .collect(),
    };
    key.to_ascii_uppercase()
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Theme {
    pub key: String,
    pub name: String,
}

/// Those to choose from, without Confluence's own look. Many sites have none.
pub fn themes(client: &Client) -> Result<Vec<Theme>, ApiError> {
    let all = whole(client, format!("{V1}/settings/theme"))?;
    let read = |it: &Value| {
        let key = text_in(&it["themeKey"])?;
        let name = text_in(&it["name"]).unwrap_or_else(|| key.clone());
        Some(Theme { key, name })
    };
    Ok(all.iter().filter_map(read).collect())
}

/// The key of the theme of a space, by the key of that space. `None` is Confluence's own look. Also
/// for a space that is gone. A login that stopped working is not allowed, so that isn't `None`.
pub fn theme(client: &Client, space: &str) -> Result<Option<String>, ApiError> {
    match client.get(&theme_path(space), &[]) {
        Ok(it) => text_in(&it["themeKey"])
            .map(Some)
            .ok_or_else(|| ApiError::Unexpected("a theme without a key".into())),
        Err(ApiError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn theme_path(space: &str) -> String {
    format!("{V1}/space/{space}/theme")
}

pub(crate) fn read(it: &Value) -> Option<Space> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_from_names() {
        for (name, key) in [
            ("Team plans", "TP"),
            ("Één twee-drie", "ETD"),
            ("Documentation", "DOCUMENTAT"),
            ("  2026  ", "2026"),
            ("計画", "SPACE"),
            ("", "SPACE"),
        ] {
            assert_eq!(key_of(name), key, "{name}");
        }
    }
}
