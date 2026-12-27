//! Databases of Confluence: entries with typed fields. The API gives neither the filters nor the
//! sorts of Confluence's own views, so Jirst has views of its own and works everything out here.

pub(super) mod edits;
mod export;
pub(super) mod fetch;
mod read;
mod sums;
#[cfg(test)]
mod tests;
mod view;

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use chrono::{DateTime, FixedOffset, NaiveDate};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use url::Url;

pub use edits::{CantChange, CellChange, EntryEdit, is_formatted};
pub use export::{csv, html};
pub use fetch::{DatabaseCopy, TheirView};
pub use sums::{SumKind, Total, sum};
pub use view::{
    CardSize, Filter, Layout, LeftOut, On, Part, Rule, Shown, Sort, Test, View, Wanted, Why,
    can_sort,
};

/// What a link in a database goes to, besides the database itself.
pub fn entry_in(url: &str) -> Option<String> {
    in_link(url, "entryId")
}

/// The id of one of Confluence's own views in a link.
pub fn view_in(url: &str) -> Option<String> {
    in_link(url, "savedViewId")
}

fn in_link(url: &str, name: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let mut pairs = url.query_pairs();
    let id = pairs.find(|it| it.0 == name)?.1.into_owned();
    (!id.is_empty()).then_some(id)
}

/// The link to a database with one entry or one of Confluence's own views open. Measured on the
/// test site on 2026-12-27.
pub fn link_in(database: &Url, entry: Option<&str>, view: Option<&str>) -> Url {
    let mut url = database.clone();
    let pairs = [("entryId", entry), ("savedViewId", view)];
    for (name, id) in pairs {
        if let Some(id) = id {
            url.query_pairs_mut().append_pair(name, id);
        }
    }
    url
}

/// What Jirst says for something that the API doesn't give.
pub const HIDDEN: &str = "Open in Confluence to see this";

#[derive(Clone, Debug, Default)]
pub struct Database {
    /// In the order that people gave them in Confluence.
    pub fields: Vec<Arc<Field>>,
    /// Confluence gives the entries about a minute before the fields. Until then their names are
    /// "Field 1" and so on.
    pub has_fields: bool,
    pub entries: Vec<Arc<Entry>>,
    /// How many entries Jirst couldn't read at all.
    pub unread: usize,
    pub unread_fields: usize,
    /// What people, pages and so on are called. The API only gives ids.
    pub names: HashMap<Ref, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Of a tag field, in the order that people gave them.
    pub options: Vec<Tag>,
    pub format: NumberFormat,
    /// Of a date field: whether people give a time too.
    pub has_time: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Summary,
    Number,
    Checkbox,
    Date,
    Tags,
    Links,
    People,
    Files,
    WorkItems,
    Pages,
    Entries,
    /// These six look something up elsewhere, and the API never gives what they find.
    EntryDetails,
    Backlinks,
    PageDetails,
    PageLabels,
    PageStatus,
    WorkItemDetails,
    /// Newer than this version of Jirst.
    Unknown(String),
}

/// How a number looks. A percentage is stored as a part of one, so 5% is `0.05`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NumberFormat {
    pub is_percent: bool,
    pub prefix: String,
    pub suffix: String,
    pub decimals: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub values: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Text {
        plain: String,
        rich: Option<serde_json::Value>,
    },
    Number {
        value: f64,
        /// As Confluence wrote it, because it can have more digits.
        text: String,
    },
    Checked(bool),
    Day(NaiveDate),
    Time(DateTime<FixedOffset>),
    Tags(Vec<Tag>),
    Links(Vec<Link>),
    Refs(Vec<Ref>),
    /// There may be something, but the API doesn't say what. Never the same as empty.
    Hidden,
    /// Something that this version of Jirst can't read.
    Unknown(serde_json::Value),
}

/// Something to choose, with what it was called when someone chose it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ref {
    /// An account id.
    Person(String),
    /// A media id.
    File(String),
    Page(String),
    WorkItem {
        key: String,
        /// The cloud or server id of its Jira.
        site: Option<String>,
    },
    Entry {
        id: String,
        /// `None` is this database.
        database: Option<String>,
    },
}

impl NumberFormat {
    /// Whether what people chose to stand around a number can't make a formula of it.
    fn is_plain(&self) -> bool {
        let is_plain = |c: char| c.is_alphabetic() || c.is_whitespace() || "%€$£¥°".contains(c);
        self.prefix.chars().chain(self.suffix.chars()).all(is_plain)
    }
}

impl Ref {
    /// The one that a filter looks for. Two sites can have the same key.
    pub fn id(&self) -> Cow<'_, str> {
        match self {
            Ref::Person(id) | Ref::File(id) | Ref::Page(id) => id.into(),
            Ref::WorkItem { key, site: None } => key.into(),
            Ref::WorkItem {
                key,
                site: Some(site),
            } => format!("{key}@{site}").into(),
            Ref::Entry { id, .. } => id.into(),
        }
    }

    fn unnamed(&self) -> &str {
        match self {
            Ref::Person(_) => "Unknown person",
            Ref::File(_) => "Unknown file",
            Ref::Page(_) => "Unknown page",
            Ref::WorkItem { key, .. } => key,
            Ref::Entry { .. } => "Unknown entry",
        }
    }
}

impl Link {
    pub fn text(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.url)
    }
}

impl Entry {
    pub fn value(&self, field: &str) -> &Value {
        // The API gives every field, so this one is newer than the entry.
        self.values.get(field).unwrap_or(&Value::Hidden)
    }
}

impl Field {
    /// A number as people type it: 5 for 5%.
    pub fn shown_number(&self, number: f64) -> f64 {
        match self.format.is_percent {
            true => tidy(number * 100.0),
            false => number,
        }
    }

    /// The value for a number that someone typed.
    pub fn typed_number(&self, number: f64) -> Value {
        let value = match self.format.is_percent {
            true => tidy(number / 100.0),
            false => number,
        };
        Value::Number {
            value,
            text: value.to_string(),
        }
    }

    /// A number of this field, or a sum of several.
    pub fn number(&self, number: f64) -> String {
        let format = &self.format;
        let number = self.shown_number(number);
        let size = match format.decimals {
            Some(decimals) => format!("{:.decimals$}", number.abs()),
            None => number.abs().to_string(),
        };
        // Something that is rounded to nothing isn't less than nothing.
        let is_zero = !size.contains(|c| matches!(c, '1'..='9'));
        let minus = if number < 0.0 && !is_zero { "-" } else { "" };
        let percent = format.is_percent && format.suffix.is_empty();
        let suffix = if percent { "%" } else { &format.suffix };
        format!("{minus}{}{size}{suffix}", format.prefix)
    }
}

impl Database {
    /// What something is called, or `None` while Jirst doesn't know.
    pub fn name<'a>(&'a self, it: &'a Ref) -> Option<&'a str> {
        let name = self.names.get(it).map(String::as_str);
        name.or(match it {
            Ref::WorkItem { key, .. } => Some(key),
            _ => None,
        })
    }

    /// A value in words, also for what can't be read. Times are in this time zone.
    pub fn text<'a>(&'a self, field: &Field, value: &'a Value, zone: Tz) -> Cow<'a, str> {
        let joined = |all: Vec<&str>| all.join(", ").into();
        match value {
            Value::Empty => "".into(),
            // There is something without words, such as a picture.
            Value::Text { plain, .. } if plain.is_empty() => HIDDEN.into(),
            Value::Text { plain, .. } => plain.into(),
            Value::Number { text, .. } if field.format == NumberFormat::default() => text.into(),
            Value::Number { value, .. } => field.number(*value).into(),
            Value::Checked(true) => "Yes".into(),
            Value::Checked(false) => "No".into(),
            Value::Day(day) => day.to_string().into(),
            Value::Time(time) => {
                let time = time.with_timezone(&zone);
                time.format("%Y-%m-%d %H:%M:%S %:z").to_string().into()
            }
            Value::Tags(tags) => joined(tags.iter().map(|it| &*it.label).collect()),
            Value::Links(links) => joined(links.iter().map(Link::text).collect()),
            Value::Refs(refs) => {
                let name = |it: &'a Ref| self.name(it).unwrap_or_else(|| it.unnamed());
                joined(refs.iter().map(name).collect())
            }
            Value::Hidden => HIDDEN.into(),
            // Better unreadable than gone.
            Value::Unknown(json) => match json["value"].as_str() {
                Some(text) => text.into(),
                None => json.to_string().into(),
            },
        }
    }
}

/// Without the last digits, where computers are wrong: 0.1 + 0.2 is 0.3.
fn tidy(number: f64) -> f64 {
    format!("{number:.14e}").parse().unwrap_or(number)
}
