//! What is in a database. The filters and sorts of Confluence stay unused, see `databases.rs`.

use serde_json::Value;

use super::{V2, address, whole};
use crate::api::{ApiError, Client};

/// The most in one answer.
pub(crate) const MOST: usize = 250;
/// The most entries that one request can add or change.
pub(crate) const MOST_CHANGED: usize = 100;

/// Also where entries are added and changed.
pub(crate) fn entries(id: u64) -> String {
    format!("{V2}/databases/{id}/entries")
}

/// The first part of a list of a database: `entries`, `fields` or `views`.
pub(crate) fn first(id: u64, list: &str) -> String {
    let limit = MOST.to_string();
    address(&format!("{V2}/databases/{id}/{list}"), &[("limit", &limit)])
}

pub(crate) fn entry(client: &Client, id: u64, entry: &str) -> Result<Value, ApiError> {
    // The id comes from Confluence, and may not lead to another address.
    let entry: String = url::form_urlencoded::byte_serialize(entry.as_bytes()).collect();
    client.get(&format!("{}/{entry}", entries(id)), &[])
}

/// About a minute later than the entries, see `confluence.md`.
pub(crate) fn fields(client: &Client, id: u64) -> Result<Vec<Value>, ApiError> {
    whole(client, first(id, "fields"))
}

/// Their names and types. Confluence doesn't give what is in them.
pub(crate) fn views(client: &Client, id: u64) -> Result<Vec<Value>, ApiError> {
    whole(client, first(id, "views"))
}
