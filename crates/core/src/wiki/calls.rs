//! What Jirst asks Confluence, one file per feature. A screen sends these through [`WikiAsk::ask`],
//! so that a login that stopped working never looks like something that is gone.

pub mod classification;
pub mod comments;
pub mod content;
pub(crate) mod databases;
pub mod files;
pub mod lists;
pub mod pages;
pub mod people;
pub mod restrictions;
pub mod search;
pub mod space_people;
pub mod spaces;
pub mod states;
pub mod tasks;
pub mod templates;
pub mod tree;
pub mod versions;
pub mod views;
pub mod watch;

use std::{fmt, time::Duration};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{
    api::{ApiError, Client, list},
    model::Account,
    wiki::Version,
};

/// The new API.
pub(crate) const V2: &str = "/wiki/api/v2";
/// The old one.
pub(crate) const V1: &str = "/wiki/rest/api";

/// Why there is no answer.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum Asked {
    #[error("Atlassian didn't accept this email and token")]
    SignIn,
    /// Confluence doesn't tell these two apart.
    #[error("This is gone, or you can't see it")]
    Gone,
    #[error("Confluence doesn't allow this")]
    NotAllowed,
    #[error("Confluence asked us to wait {} s", wait.as_secs())]
    SlowDown { wait: Duration },
    #[error("Can't reach Confluence")]
    Offline,
    /// The messages come from Confluence. Show them, but keep them out of logs.
    #[error("Confluence refused this ({status})")]
    Refused { status: u16, messages: Vec<String> },
    /// What was wrong with it is only for a log.
    #[error("Confluence gave an answer that Jirst can't read. Try again later")]
    Unexpected(String),
}

/// Without what Confluence wrote, so it can't end up in a log.
impl fmt::Debug for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Asked::Unexpected(what) => write!(f, "Asked({self} {what})"),
            _ => write!(f, "Asked({self})"),
        }
    }
}

/// Asks the Confluence that sync uses, and waits when Atlassian asked sync to wait. It blocks, so
/// use it on a background thread.
#[derive(Clone)]
pub struct WikiAsk {
    /// `None` in tests of the app: then nothing can be reached.
    client: Option<Client>,
    account_id: String,
}

impl WikiAsk {
    pub fn new(client: Client, account: &Account) -> WikiAsk {
        WikiAsk {
            client: Some(client),
            account_id: account.account_id.clone(),
        }
    }

    pub(crate) fn nobody() -> WikiAsk {
        WikiAsk {
            client: None,
            account_id: String::new(),
        }
    }

    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Sends one of the calls in this module. With a login that stopped working Confluence says
    /// that something isn't there or isn't allowed, so that counts only after a look at who we are.
    pub fn ask<T>(&self, call: impl FnOnce(&Client) -> Result<T, ApiError>) -> Result<T, Asked> {
        let client = self.client.as_ref().ok_or(Asked::Offline)?;
        let refused = match call(client) {
            Ok(answer) => return Ok(answer),
            Err(ApiError::NotFound) => Asked::Gone,
            // Confluence says 401 for its own reasons too.
            Err(ApiError::SignIn | ApiError::NotAllowed) => Asked::NotAllowed,
            Err(error) => return Err(other(error)),
        };
        self.check_sign_in()?;
        Err(refused)
    }

    /// Fails when the token isn't that of this account any more.
    pub fn check_sign_in(&self) -> Result<(), Asked> {
        match self.client.as_ref().ok_or(Asked::Offline)?.myself() {
            Ok(it) if it.account_id == self.account_id => Ok(()),
            Ok(_) | Err(ApiError::SignIn) => Err(Asked::SignIn),
            Err(error) => Err(other(error)),
        }
    }
}

fn other(error: ApiError) -> Asked {
    match error {
        ApiError::SignIn => Asked::SignIn,
        ApiError::NotAllowed => Asked::NotAllowed,
        ApiError::NotFound => Asked::Gone,
        ApiError::SlowDown { wait } => Asked::SlowDown { wait },
        ApiError::Offline => Asked::Offline,
        ApiError::Refused { status, messages } => Asked::Refused { status, messages },
        ApiError::Unexpected(what) => Asked::Unexpected(what),
    }
}

/// One answer of a list.
pub struct Part {
    pub(crate) items: Vec<Value>,
    /// Where the list goes on, for [`part`]. `None` when this was the last one.
    pub(crate) next: Option<String>,
}

/// An address with what goes behind the `?`.
pub(crate) fn address(path: &str, query: &[(&str, &str)]) -> String {
    let mut words = url::form_urlencoded::Serializer::new(String::new());
    words.extend_pairs(query);
    format!("{path}?{}", words.finish())
}

/// Asks for a part of a list, from an address or the `next` of the part before it.
pub(crate) fn part(client: &Client, at: &str) -> Result<Part, ApiError> {
    let mut answer = client.get(at, &[])?;
    let items = list(&mut answer, "results")?;
    let next = match answer["_links"]["next"].as_str() {
        None => None,
        // The old API leaves out the first part of its address.
        Some(next) if next.starts_with("/rest/api/") => Some(format!("/wiki{next}")),
        Some(next) if next.starts_with("/wiki/") => Some(next.into()),
        Some(_) => return Err(ApiError::Unexpected("a list that goes on elsewhere".into())),
    };
    Ok(Part { items, next })
}

/// All parts of a short list.
pub(crate) fn whole(client: &Client, at: String) -> Result<Vec<Value>, ApiError> {
    let (mut all, mut next) = (Vec::new(), Some(at));
    while let Some(at) = next {
        let part = part(client, &at)?;
        all.extend(part.items);
        next = part.next;
    }
    Ok(all)
}

/// Ids are texts in most answers, and numbers in some.
pub(crate) fn id_in(value: &Value) -> Option<u64> {
    let text = || value.as_str()?.parse().ok();
    value.as_u64().or_else(text)
}

/// A time is a text, or milliseconds for a folder that is asked for by its id.
pub(crate) fn time_in(value: &Value) -> Option<DateTime<Utc>> {
    match value.as_i64() {
        Some(at) => DateTime::from_timestamp_millis(at),
        None => Some(DateTime::parse_from_rfc3339(value.as_str()?).ok()?.to_utc()),
    }
}

pub(crate) fn text_in(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

/// The version in the new API.
pub(crate) fn version_in(value: &Value) -> Option<Version> {
    Some(Version {
        number: value["number"].as_u64()?,
        at: time_in(&value["createdAt"])?,
    })
}

/// The text of a page, comment or task. It is JSON in JSON. `None` when it isn't there or Jirst
/// can't read it.
pub(crate) fn doc_in(value: &Value) -> Option<Value> {
    let text = value["body"]["atlas_doc_format"]["value"].as_str()?;
    serde_json::from_str(text).ok()
}

/// What someone may do: `update`, or `create comment` when it is about something else than
/// `own`.
pub(crate) fn operations_in(value: &Value, own: &str) -> Option<Vec<String>> {
    let all = value["operations"]["results"].as_array()?;
    let one = |it: &Value| {
        let (what, about) = (it["operation"].as_str()?, it["targetType"].as_str()?);
        Some(match about == own {
            true => what.into(),
            false => format!("{what} {about}"),
        })
    };
    Some(all.iter().filter_map(one).collect())
}

/// Names of the labels with this prefix.
pub(crate) fn labels_in(value: &Value, prefix: &str) -> Option<Vec<String>> {
    let all = value["labels"]["results"].as_array()?.iter();
    let all = all.filter(|it| it["prefix"] == prefix);
    Some(all.filter_map(|it| text_in(&it["name"])).collect())
}
