//! The fields, functions and operators of CQL, as Confluence takes them.

use crate::jql::Op;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Ancestor,
    Contributor,
    Created,
    Creator,
    Favourite,
    Id,
    Label,
    LastModified,
    Mention,
    Owner,
    Parent,
    SiteSearch,
    Space,
    SpaceCategory,
    SpaceTitle,
    SpaceType,
    Subtype,
    Text,
    Title,
    Type,
    Watcher,
}

/// With every name it has. The first is the one to suggest.
const FIELDS: [(Field, &[&str]); 21] = [
    (Field::Ancestor, &["ancestor"]),
    (Field::Contributor, &["contributor"]),
    (Field::Created, &["created"]),
    (Field::Creator, &["creator"]),
    (Field::Favourite, &["favourite", "favorite"]),
    (Field::Id, &["id", "content"]),
    (Field::Label, &["label"]),
    (Field::LastModified, &["lastmodified"]),
    (Field::Mention, &["mention"]),
    (Field::Owner, &["owner"]),
    (Field::Parent, &["parent"]),
    (Field::SiteSearch, &["siteSearch"]),
    (Field::Space, &["space", "space.key"]),
    (Field::SpaceCategory, &["space.category"]),
    (Field::SpaceTitle, &["space.title"]),
    (Field::SpaceType, &["space.type"]),
    (Field::Subtype, &["subtype"]),
    (Field::Text, &["text"]),
    (Field::Title, &["title"]),
    (Field::Type, &["type"]),
    (Field::Watcher, &["watcher"]),
];

/// What `type` can be, for [`suggest`](super::suggest).
pub(super) const TYPES: [&str; 10] = [
    "page",
    "blogpost",
    "comment",
    "attachment",
    "folder",
    "whiteboard",
    "database",
    "embed",
    "slide",
    "space",
];

pub(super) const DATE_FUNCTIONS: [&str; 9] = [
    "now",
    "startOfDay",
    "endOfDay",
    "startOfWeek",
    "endOfWeek",
    "startOfMonth",
    "endOfMonth",
    "startOfYear",
    "endOfYear",
];

const PICK: &[Op] = &[Op::Equal, Op::NotEqual, Op::In, Op::NotIn];
const LIKE: &[Op] = &[Op::Like, Op::NotLike];
const TITLE: &[Op] = &[
    Op::Equal,
    Op::NotEqual,
    Op::Like,
    Op::NotLike,
    Op::In,
    Op::NotIn,
];
const DATE: &[Op] = &[
    Op::Equal,
    Op::NotEqual,
    Op::Less,
    Op::More,
    Op::AtMost,
    Op::AtLeast,
];

impl Field {
    pub fn named(name: &str) -> Option<Field> {
        let is = |it: &&str| it.eq_ignore_ascii_case(name);
        let found = FIELDS.iter().find(|(_, names)| names.iter().any(is));
        found.map(|(field, _)| *field)
    }

    pub fn all() -> impl Iterator<Item = (Field, &'static str)> {
        FIELDS.iter().map(|(field, names)| (*field, names[0]))
    }

    pub fn is_date(self) -> bool {
        matches!(self, Field::Created | Field::LastModified)
    }

    pub fn is_person(self) -> bool {
        use Field::*;
        matches!(
            self,
            Contributor | Creator | Favourite | Mention | Owner | Watcher
        )
    }

    pub fn operators(self) -> &'static [Op] {
        match self {
            _ if self.is_date() => DATE,
            Field::SiteSearch | Field::SpaceTitle | Field::Text => LIKE,
            Field::Title => TITLE,
            _ => PICK,
        }
    }

    /// Confluence takes these after `order by`. For the last ones it isn't known what the order
    /// is, so [`sorts`](Self::sorts) leaves them out.
    pub fn can_order(self) -> bool {
        use Field::*;
        self.sorts() || matches!(self, Contributor | Creator | Favourite | Type | Watcher)
    }

    pub fn sorts(self) -> bool {
        self.is_date() || matches!(self, Field::Id | Field::Title)
    }
}
