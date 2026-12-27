//! Who goes with an account id.

use serde_json::json;

use super::{V1, V2, address, text_in};
use crate::api::{ApiError, Client, list};

/// Account ids with their names, of at most 250. It leaves out those that nobody has.
pub fn names(client: &Client, ids: &[String]) -> Result<Vec<(String, String)>, ApiError> {
    let mut answer = client.post(&format!("{V2}/users-bulk"), &json!({"accountIds": ids}))?;
    let all = list(&mut answer, "results")?;
    let name = |it: &serde_json::Value| {
        let name = text_in(&it["displayName"]).or_else(|| text_in(&it["publicName"]));
        Some((text_in(&it["accountId"])?, name?))
    };
    Ok(all.iter().filter_map(name).collect())
}

/// The name of a group by its id.
pub fn group(client: &Client, id: &str) -> Result<String, ApiError> {
    let it = client.get(&address(&format!("{V1}/group/by-id"), &[("id", id)]), &[])?;
    text_in(&it["name"]).ok_or_else(|| ApiError::Unexpected("a group without a name".into()))
}
