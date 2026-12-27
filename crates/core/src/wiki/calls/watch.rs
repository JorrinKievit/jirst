//! Who watches what.

use serde_json::Value;

use super::{V1, address, id_in, text_in, whole};
use crate::api::{ApiError, Client};

/// Something whose changes one can hear about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Watched {
    Content(u64),
    Space(u64),
    Label(String),
}

/// Where watching it is on or off, for this person or for someone else.
pub(crate) fn path(kind: &str, which: &str, person: Option<&str>) -> String {
    let which: String = url::form_urlencoded::byte_serialize(which.as_bytes()).collect();
    let path = format!("{V1}/user/watch/{kind}/{which}");
    match person {
        Some(person) => address(&path, &[("accountId", person)]),
        None => path,
    }
}

pub(crate) fn is_on(client: &Client, path: &str) -> Result<bool, ApiError> {
    let answer = client.get(path, &[])?;
    let on = answer["watching"].as_bool();
    on.ok_or_else(|| ApiError::Unexpected("whether someone watches".into()))
}

/// Whether this person watches this page, or anything else in the tree.
pub fn content(client: &Client, id: u64) -> Result<bool, ApiError> {
    is_on(client, &path("content", &id.to_string(), None))
}

/// The same for a space, by its key.
pub fn space(client: &Client, key: &str) -> Result<bool, ApiError> {
    is_on(client, &path("space", key, None))
}

/// The same for a label. Not allowed when nothing has it.
pub fn label(client: &Client, name: &str) -> Result<bool, ApiError> {
    is_on(client, &path("label", name, None))
}

/// The account ids of those who watch this page. See
/// [`Store::watchers`](crate::wiki::Store::watchers).
pub fn watchers(client: &Client, id: u64) -> Result<Vec<String>, ApiError> {
    people(
        client,
        &format!("{V1}/content/{id}/notification/child-created"),
    )
}

pub fn watchers_of_space(client: &Client, key: &str) -> Result<Vec<String>, ApiError> {
    people(client, &format!("{V1}/space/{key}/watch"))
}

/// Everything that this person watches: content by its id, and spaces by their key. Search doesn't
/// name the pages of such a space, or those with a label that they watch.
pub(crate) fn mine(client: &Client) -> Result<(Vec<u64>, Vec<String>), ApiError> {
    let cql = "watcher = currentUser()";
    let query = [("cql", cql), ("limit", "200")];
    let content = whole(client, address(&format!("{V1}/content/search"), &query))?;
    let cql = format!("{cql} and type = space");
    let query = [("cql", &*cql), ("limit", "200")];
    let spaces = whole(client, address(&format!("{V1}/search"), &query))?;
    let key = |it: &Value| text_in(&it["space"]["key"]);
    Ok((
        content.iter().filter_map(|it| id_in(&it["id"])).collect(),
        spaces.iter().filter_map(key).collect(),
    ))
}

fn people(client: &Client, path: &str) -> Result<Vec<String>, ApiError> {
    let all = whole(client, address(path, &[("limit", "200")]))?;
    let all = all.iter();
    Ok(all
        .filter_map(|it| text_in(&it["watcher"]["accountId"]))
        .collect())
}
