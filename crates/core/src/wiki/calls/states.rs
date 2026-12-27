//! The status that people give a page.

use serde_json::{Value, json};

use super::{V1, text_in};
use crate::{
    api::{ApiError, Client},
    wiki::PageStatus,
};

/// The statuses that someone can choose from. Their names are in the language of the space.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Choices {
    /// Those that the space suggests.
    pub suggested: Vec<PageStatus>,
    /// Those that this person made.
    pub own: Vec<PageStatus>,
}

pub fn choices(client: &Client, content: u64) -> Result<Choices, ApiError> {
    let it = client.get(&format!("{V1}/content/{content}/state/available"), &[])?;
    let all = |name: &str| {
        let all = it[name].as_array().into_iter().flatten();
        all.filter_map(read).collect()
    };
    Ok(Choices {
        suggested: all("spaceContentStates"),
        own: all("customContentStates"),
    })
}

pub(crate) fn read(it: &Value) -> Option<PageStatus> {
    Some(PageStatus {
        name: text_in(&it["name"])?,
        colour: text_in(&it["color"])?,
    })
}

/// A page that was never published has one of its own.
pub(crate) fn path(content: u64, is_draft: bool) -> String {
    let status = if is_draft { "draft" } else { "current" };
    format!("{V1}/content/{content}/state?status={status}")
}

pub(crate) fn body(status: &PageStatus) -> Value {
    json!({"name": status.name, "color": status.colour})
}
