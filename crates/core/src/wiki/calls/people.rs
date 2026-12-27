//! Who goes with an account id.

use serde_json::json;

use super::{V2, text_in};
use crate::api::{ApiError, Client, list};

/// Account ids with their names, of at most 250. It leaves out those that nobody has.
pub(crate) fn names(client: &Client, ids: &[String]) -> Result<Vec<(String, String)>, ApiError> {
    let mut answer = client.post(&format!("{V2}/users-bulk"), &json!({"accountIds": ids}))?;
    let all = list(&mut answer, "results")?;
    let name = |it: &serde_json::Value| {
        let name = text_in(&it["displayName"]).or_else(|| text_in(&it["publicName"]));
        Some((text_in(&it["accountId"])?, name?))
    };
    Ok(all.iter().filter_map(name).collect())
}
