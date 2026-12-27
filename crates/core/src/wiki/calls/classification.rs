//! How secret a page is, by the levels of the organisation. Only some paid plans have it.

use serde_json::Value;

use super::{V2, lists::plural, text_in};
use crate::{
    api::{ApiError, Client},
    wiki::Kind,
};

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Level {
    pub id: String,
    pub name: String,
    /// What it means, and what one has to do with such a page.
    pub description: String,
    pub guideline: String,
    /// In Confluence's words, such as `RED`.
    pub colour: String,
}

/// Those to choose from. None when the site doesn't have it.
pub fn levels(client: &Client) -> Result<Vec<Level>, ApiError> {
    let all = client.get(&format!("{V2}/classification-levels"), &[])?;
    let all = all.as_array().into_iter().flatten();
    let all = all.filter(|it| it["status"] == "PUBLISHED");
    Ok(all.filter_map(read).collect())
}

/// The level of a content. Not found when it has none, or when the site doesn't have it.
pub fn of(client: &Client, kind: Kind, id: u64) -> Result<Level, ApiError> {
    let it = client.get(&path(kind, id)?, &[])?;
    read(&it).ok_or_else(|| ApiError::Unexpected("a level without a name".into()))
}

/// The level that a space gives new pages, with the same answers as [`of`].
pub fn default_of(client: &Client, space: u64) -> Result<Level, ApiError> {
    let it = client.get(&default_path(space), &[])?;
    read(&it).ok_or_else(|| ApiError::Unexpected("a level without a name".into()))
}

pub(crate) fn default_path(space: u64) -> String {
    format!("{V2}/spaces/{space}/classification-level/default")
}

pub(crate) fn path(kind: Kind, id: u64) -> Result<String, ApiError> {
    let plural = plural(kind).ok_or(ApiError::NotFound)?;
    Ok(format!("{V2}/{plural}/{id}/classification-level"))
}

fn read(it: &Value) -> Option<Level> {
    Some(Level {
        id: text_in(&it["id"])?,
        name: text_in(&it["name"])?,
        description: text_in(&it["description"]).unwrap_or_default(),
        guideline: text_in(&it["guideline"]).unwrap_or_default(),
        colour: text_in(&it["color"]).unwrap_or_default(),
    })
}
