//! What the local copy of Confluence has. Nothing here has a `Debug` outside tests, so Confluence
//! content can't end up in a log.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    adf::{Media, MediaFile},
    files::is_picture,
};

/// The number and the moment together. Only the moment tells which of two is newer: when someone
/// deletes a version, the numbers of the later ones go down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub number: u64,
    /// `createdAt` in Confluence.
    pub at: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Page,
    Blog,
    Folder,
    Whiteboard,
    Database,
    Link,
    Slides,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Page,
        Kind::Blog,
        Kind::Folder,
        Kind::Whiteboard,
        Kind::Database,
        Kind::Link,
        Kind::Slides,
    ];

    /// How the local copy writes it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Blog => "blog",
            Kind::Folder => "folder",
            Kind::Whiteboard => "whiteboard",
            Kind::Database => "database",
            Kind::Link => "link",
            Kind::Slides => "slides",
        }
    }
}

/// Where a content is in its life. The status that people give a page is [`PageStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Life {
    Current,
    /// Never published.
    Draft,
    Archived,
    Trashed,
}

impl Life {
    pub const ALL: [Life; 4] = [Life::Current, Life::Draft, Life::Archived, Life::Trashed];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Life::Current => "current",
            Life::Draft => "draft",
            Life::Archived => "archived",
            Life::Trashed => "trashed",
        }
    }
}

/// Anything in the content tree or the blog of a space. People are account ids, see
/// [`Store::person`](super::Store::person).
///
/// The last four fields come later than the rest. `None` means that Jirst doesn't know yet, and
/// storing `None` keeps what the copy has.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Content {
    /// Also a temporary one, see [`is_new`](crate::edits::is_new).
    pub id: u64,
    pub kind: Kind,
    pub space: u64,
    /// Can be something that isn't in the copy, because this person may not see it.
    pub parent: Option<u64>,
    pub position: Option<i64>,
    pub title: String,
    pub status: Life,
    /// `None` for something that was never published.
    pub version: Option<Version>,
    pub live: bool,
    pub made: Option<DateTime<Utc>>,
    pub made_by: Option<String>,
    pub owner: Option<String>,
    pub changed_by: Option<String>,
    pub extras: Option<Extras>,
    pub limits: Option<Limits>,
    /// When this person last changed it.
    pub contributed: Option<DateTime<Utc>>,
    /// What this person may do with it, in Confluence's words: `update`, and `create comment` when it
    /// is about something else than itself.
    pub operations: Option<Vec<String>>,
}

impl Content {
    /// When someone changed it last.
    pub fn changed(&self) -> Option<DateTime<Utc>> {
        self.version.map(|it| it.at).or(self.made)
    }
}

/// What changes without a new version.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Extras {
    pub emoji: Option<String>,
    pub labels: Vec<String>,
    pub likes: u64,
    /// Whether this person likes it. `None` when Jirst doesn't know, and storing that keeps what
    /// the copy has.
    #[serde(default)]
    pub liked: Option<bool>,
    pub starred: bool,
    pub status: Option<PageStatus>,
    /// Its text has the whole width of the window. `None` in a copy from before Jirst kept this and
    /// the cover.
    #[serde(default)]
    pub wide: Option<bool>,
    #[serde(default)]
    pub cover: Option<Cover>,
}

/// The picture above a page. The names are those of Confluence.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Cover {
    /// The `fileId` of a file of the page, or the address of a picture elsewhere.
    pub id: String,
    /// How far down the part is that shows, in percent.
    pub position: f64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct PageStatus {
    pub name: String,
    pub colour: String,
}

/// Who may see and edit it. What a parent restricts isn't in here.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Limits {
    pub view: Who,
    pub edit: Who,
}

/// Nobody in it means that there is no restriction.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Who {
    pub people: Vec<String>,
    pub groups: Vec<String>,
}

impl Who {
    pub fn is_everyone(&self) -> bool {
        self.people.is_empty() && self.groups.is_empty()
    }
}

/// Who may see and edit something, for a screen that changes it. [`Limits`] is what the copy has
/// of it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Restrictions {
    pub access: Access,
    /// Confluence keeps this list too when everyone may see and edit.
    pub all: Vec<Allowed>,
}

/// What people that aren't on the list may do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    #[default]
    #[serde(rename = "OPEN")]
    Everyone,
    #[serde(rename = "EDIT_RESTRICTED")]
    OnlySee,
    #[serde(rename = "VIEW_RESTRICTED")]
    Nothing,
}

impl Access {
    pub(crate) const ALL: [Access; 3] = [Access::Everyone, Access::OnlySee, Access::Nothing];

    /// How Confluence writes it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Access::Everyone => "OPEN",
            Access::OnlySee => "EDIT_RESTRICTED",
            Access::Nothing => "VIEW_RESTRICTED",
        }
    }
}

/// Someone on the list. They may always see it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Allowed {
    pub who: Principal,
    pub may_edit: bool,
}

/// By account id, or the id of a group.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub enum Principal {
    Person(String),
    Group(String),
}

impl Principal {
    /// The kind in Confluence's words, and the id.
    pub(crate) fn parts(&self) -> (&'static str, &str) {
        match self {
            Principal::Person(id) => ("user", id),
            Principal::Group(id) => ("group", id),
        }
    }

    pub(crate) fn key(&self) -> String {
        let (kind, id) = self.parts();
        format!("{kind}:{id}")
    }

    pub(crate) fn read(key: &str) -> Option<Principal> {
        match key.split_once(':')? {
            ("user", id) => Some(Principal::Person(id.into())),
            ("group", id) => Some(Principal::Group(id.into())),
            _ => None,
        }
    }
}

impl Restrictions {
    pub fn limits(&self) -> Limits {
        let who = |is_limited: bool, fits: fn(&Allowed) -> bool| {
            let mut who = Who::default();
            for it in self.all.iter().filter(|it| is_limited && fits(it)) {
                match &it.who {
                    Principal::Person(id) => who.people.push(id.clone()),
                    Principal::Group(id) => who.groups.push(id.clone()),
                }
            }
            who
        };
        Limits {
            view: who(self.access == Access::Nothing, |_| true),
            edit: who(self.access != Access::Everyone, |it| it.may_edit),
        }
    }
}

/// A space of Confluence. For the last three `None` means the same as in [`Content`].
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Space {
    pub id: u64,
    pub key: String,
    pub name: String,
    pub personal: bool,
    pub archived: bool,
    pub description: String,
    /// The page that is its overview.
    pub home: Option<u64>,
    pub categories: Option<Vec<String>>,
    pub starred: Option<bool>,
    pub operations: Option<Vec<String>>,
}

impl Space {
    /// Whether this person may change who watches what in it. Also when Jirst doesn't know yet, and
    /// then Confluence can refuse it.
    pub fn may_administer(&self) -> bool {
        let all = self.operations.as_ref();
        all.is_none_or(|it| it.iter().any(|it| it == "administer"))
    }
}

/// The title and the text of a page together, because both are published at once.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Text {
    pub title: String,
    /// ADF.
    pub doc: Value,
    /// When this is a version that Confluence has.
    pub version: Option<Version>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    /// Waits to be published.
    Publish,
    Draft,
    /// Was published, but a conflict above it still needs to know what arrived.
    Done,
    Editor,
}

impl LayerKind {
    pub(crate) const ALL: [LayerKind; 4] = [
        LayerKind::Publish,
        LayerKind::Draft,
        LayerKind::Done,
        LayerKind::Editor,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            LayerKind::Publish => "publish",
            LayerKind::Draft => "draft",
            LayerKind::Done => "done",
            LayerKind::Editor => "editor",
        }
    }
}

/// Something that this person wrote and Confluence doesn't have, with the text it was written on.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Layer {
    pub content: u64,
    pub kind: LayerKind,
    /// `None` for the first text of a new page.
    pub on: Option<Text>,
    pub text: Text,
    pub changed: DateTime<Utc>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Comment {
    pub id: u64,
    pub page: u64,
    /// The comment it answers.
    pub parent: Option<u64>,
    pub by: Option<String>,
    pub at: DateTime<Utc>,
    pub version: Version,
    /// ADF.
    pub doc: Value,
    /// `None` when Jirst doesn't know yet. Storing that keeps what the copy has.
    pub likes: Option<u64>,
    /// Whether this person likes it. The same goes for that.
    pub liked: Option<bool>,
    /// For an inline comment. Its replies don't have it.
    pub about: Option<About>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct About {
    /// The id of the `annotation` mark in the text.
    pub mark: String,
    pub words: String,
    pub resolved: bool,
    /// Who resolved or reopened it last, and when.
    pub by: Option<String>,
    pub at: Option<DateTime<Utc>>,
}

/// A file of a page, without its bytes.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct FileOf {
    /// Such as `att123`.
    pub id: String,
    pub page: u64,
    pub name: String,
    /// Such as `image/png`.
    pub kind: String,
    /// The `fileId`, which is what a text has.
    pub media: String,
    pub version: Version,
    pub about: AboutFile,
}

impl FileOf {
    pub fn is_picture(&self) -> bool {
        match &*self.kind {
            // Confluence doesn't always know.
            "" | "application/octet-stream" => is_picture(&self.name),
            kind => kind.starts_with("image/"),
        }
    }

    /// As a text has it.
    pub fn as_media(&self) -> Media {
        Media {
            media_id: Some(self.media.clone()),
            name: Some(self.name.clone()),
            file: Some(MediaFile {
                name: Some(self.name.clone()),
                size: self.about.size,
                kind: Some(self.kind.clone()),
                page: Some(self.page),
            }),
            ..Media::default()
        }
    }
}

/// What only a list of files shows.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct AboutFile {
    /// `None` when the copy doesn't have it yet.
    pub size: Option<u64>,
    /// Who made this version.
    pub by: Option<String>,
    pub comment: String,
}

/// Whose files a list has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilesOf {
    Page(u64),
    Space(u64),
}

/// An action item. Its page is the one that has it in its text.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Task {
    pub id: u64,
    pub page: u64,
    /// The `localId` in the text.
    pub local: String,
    /// ADF.
    pub doc: Value,
    pub done: bool,
    /// People are account ids.
    pub assigned: Option<String>,
    /// The start of that day where the account is.
    pub due: Option<DateTime<Utc>>,
    pub by: Option<String>,
    pub at: DateTime<Utc>,
    pub done_by: Option<String>,
    pub done_at: Option<DateTime<Utc>>,
}
