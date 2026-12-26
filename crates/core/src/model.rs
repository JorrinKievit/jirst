//! Types shared by the Jira client, the local copy and the app.

use std::fmt;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::site::SiteUrl;

/// An API token. It never shows up in debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(token: impl AsRef<str>) -> Token {
        Token(token.as_ref().trim().to_string())
    }

    pub(crate) fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub site: SiteUrl,
    pub email: String,
    pub token: Token,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub account_id: String,
    pub display_name: String,
}

#[derive(Clone, PartialEq)]
pub struct WorkItem {
    pub id: u64,
    pub key: String,
    pub space_key: String,
    pub updated: DateTime<Utc>,
    /// Jira's fields as they came in, without the empty ones.
    pub fields: Value,
}

/// Without the fields, so Jira content can't end up in a log.
impl fmt::Debug for WorkItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WorkItem({}, {})", self.key, self.updated)
    }
}

/// The kinds of things work items refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    Space,
    Board,
    Filter,
    Status,
    Field,
    WorkType,
    Priority,
    /// Of one space. Its JSON has `projectId` and `released`.
    Version,
    /// Of one space. Its JSON has `projectId`.
    Component,
    /// Its JSON has `state`: `future`, `active` or `closed`.
    Sprint,
    /// How work items can be linked. Its JSON has `inward` and `outward`, such as "blocks".
    LinkType,
    /// Its JSON has `systemDashboard` and `isWritable`.
    Dashboard,
    /// Only those that a work item here has, or that someone looked for. Its JSON is
    /// [`Goal::json`](crate::goals::Goal::json), also for the next one.
    Goal,
    AtlassianProject,
}

impl RefKind {
    /// The kinds that Jira gives as one list for the whole site.
    pub const OF_SITE: [RefKind; 9] = [
        RefKind::Space,
        RefKind::Board,
        RefKind::Filter,
        RefKind::Status,
        RefKind::Field,
        RefKind::WorkType,
        RefKind::Priority,
        RefKind::LinkType,
        RefKind::Dashboard,
    ];

    /// The kinds that Jira gives per space, or one by one.
    pub const OF_SPACES: [RefKind; 3] = [RefKind::Version, RefKind::Component, RefKind::Sprint];
}

#[derive(Clone, PartialEq)]
pub struct Reference {
    pub kind: RefKind,
    pub id: String,
    pub name: String,
    pub json: Value,
}

/// Without the name and the rest, so Jira content can't end up in a log.
impl fmt::Debug for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reference({:?} {})", self.kind, self.id)
    }
}
