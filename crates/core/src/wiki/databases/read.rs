//! From the answers of `/databases/{id}/fields` and `/entries`.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use chrono::DateTime;
use serde_json::Value as Json;

use super::{Database, Entry, Field, Kind, Link, NumberFormat, Ref, Tag, Value};
use crate::adf;

/// More than this only makes a number unreadable.
const MOST_DECIMALS: u64 = 15;

impl Database {
    /// `fields` is `None` or empty while Confluence doesn't give them yet.
    pub fn read(fields: Option<&[Json]>, entries: &[Json], names: HashMap<Ref, String>) -> Self {
        let (read, unread) = each(entries, entry, |it| &it.id);
        let given = fields.unwrap_or_default();
        let has_values = read.iter().any(|it| !it.values.is_empty());
        let has_fields = fields.is_some() && (!given.is_empty() || !has_values);
        let (fields, unread_fields) = match has_fields {
            true => each(given, field, |it| &it.id),
            false => (guessed(entries), 0),
        };
        Database {
            fields,
            has_fields,
            entries: read,
            unread,
            unread_fields,
            names,
        }
    }
}

/// Reads all of them, and counts those that can't be read. One that comes twice is there once, with
/// what was said last: the pages of Confluence overlap when someone changes the database meanwhile.
fn each<T>(
    all: &[Json],
    one: fn(&Json) -> Option<T>,
    id: fn(&T) -> &String,
) -> (Vec<Arc<T>>, usize) {
    let mut places = HashMap::<String, usize>::new();
    let mut read = Vec::<Arc<T>>::new();
    let (mut nameless, mut unread) = (0, HashSet::new());
    for json in all {
        let Some(it) = one(json) else {
            match json["id"].as_str() {
                Some(id) => _ = unread.insert(id),
                None => nameless += 1,
            }
            continue;
        };
        match places.get(id(&it)) {
            Some(at) => read[*at] = Arc::new(it),
            None => {
                places.insert(id(&it).clone(), read.len());
                read.push(Arc::new(it));
            }
        }
    }
    // The other copy of these is there.
    unread.retain(|id| !places.contains_key(*id));
    let unread = nameless + unread.len();
    (read, unread)
}

fn text(json: &Json) -> Option<String> {
    json.as_str().map(String::from)
}

pub(super) fn kind(name: &str) -> Kind {
    match name {
        "text" => Kind::Text,
        "aiSummary" => Kind::Summary,
        "number" => Kind::Number,
        "checkbox" => Kind::Checkbox,
        "date" => Kind::Date,
        "select" => Kind::Tags,
        "hyperlink" => Kind::Links,
        "user" => Kind::People,
        "attachment" => Kind::Files,
        "jiraIssue" => Kind::WorkItems,
        "pageLink" => Kind::Pages,
        "entryLink" => Kind::Entries,
        "entryDetails" => Kind::EntryDetails,
        "backlink" => Kind::Backlinks,
        "pageDetails" => Kind::PageDetails,
        "pageLabels" => Kind::PageLabels,
        "pageStatus" => Kind::PageStatus,
        "jiraIssueDetails" => Kind::WorkItemDetails,
        other => Kind::Unknown(other.into()),
    }
}

fn field(json: &Json) -> Option<Field> {
    let settings = &json["settings"];
    let format = &settings["format"];
    let options = settings["options"].as_array();
    let decimals = format["decimalPlaces"].as_u64();
    Some(Field {
        id: text(&json["id"])?,
        // Someone who filters on it may not hear that it is gone.
        name: text(&json["name"]).unwrap_or_else(|| "Field without a name".into()),
        kind: kind(json["type"].as_str().unwrap_or_default()),
        options: options.into_iter().flatten().filter_map(tag).collect(),
        format: NumberFormat {
            is_percent: format["type"] == "percent",
            prefix: text(&format["prefix"]).unwrap_or_default(),
            suffix: text(&format["suffix"]).unwrap_or_default(),
            decimals: decimals.map(|it| it.min(MOST_DECIMALS) as usize),
        },
        has_time: settings["includesTime"] == true,
    })
}

/// The fields as far as the entries tell.
fn guessed(entries: &[Json]) -> Vec<Arc<Field>> {
    let mut fields = BTreeMap::<&str, (Kind, Vec<Tag>)>::new();
    for (id, cell) in entries
        .iter()
        .flat_map(|it| it["values"].as_object())
        .flatten()
    {
        let known = fields.entry(id).or_insert_with(|| {
            let kind = kind(cell["type"].as_str().unwrap_or_default());
            (kind, Vec::new())
        });
        if known.0 == Kind::Tags {
            for tag in cell["value"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(tag)
            {
                if !known.1.iter().any(|it| it.id == tag.id) {
                    known.1.push(tag);
                }
            }
        }
    }
    let fields = fields.into_iter().enumerate();
    let fields = fields.map(|(at, (id, (kind, options)))| Field {
        id: id.into(),
        name: format!("Field {}", at + 1),
        kind,
        options,
        format: NumberFormat::default(),
        has_time: false,
    });
    fields.map(Arc::new).collect()
}

fn entry(json: &Json) -> Option<Entry> {
    let values = json["values"].as_object()?.iter();
    Some(Entry {
        id: text(&json["id"])?,
        values: values.map(|(id, cell)| (id.clone(), value(cell))).collect(),
    })
}

pub(super) fn value(cell: &Json) -> Value {
    let kind = kind(cell["type"].as_str().unwrap_or_default());
    known(&kind, cell).unwrap_or_else(|| match cell.get("value") {
        // A field that looks something up says this about everything.
        Some(Json::Null) => Value::Hidden,
        _ => Value::Unknown(cell.clone()),
    })
}

/// `None` is for what isn't as the documentation says.
fn known(kind: &Kind, cell: &Json) -> Option<Value> {
    let value = match kind {
        Kind::Text | Kind::Summary => return words(cell),
        Kind::Number | Kind::Checkbox | Kind::Date | Kind::Tags | Kind::Links => {
            cell.get("value")?
        }
        Kind::People | Kind::Files | Kind::WorkItems | Kind::Pages | Kind::Entries => {
            cell.get("value")?
        }
        _ => return None,
    };
    if value.is_null() {
        return Some(match kind {
            // Confluence shows one that nobody touched as "Not checked", and filters it like that.
            Kind::Checkbox => Value::Checked(false),
            _ => Value::Empty,
        });
    }
    Some(match kind {
        Kind::Number => number(value.as_str()?)?,
        Kind::Checkbox => Value::Checked(value.as_bool()?),
        Kind::Date => date(value.as_str()?)?,
        Kind::Tags => list(value, tag, Value::Tags)?,
        Kind::Links => list(value, link, Value::Links)?,
        _ => list(value, |it| reference(kind, it), Value::Refs)?,
    })
}

/// All of them, because a part would look like everything.
fn list<T>(
    json: &Json,
    one: impl Fn(&Json) -> Option<T>,
    all: fn(Vec<T>) -> Value,
) -> Option<Value> {
    let items: Vec<T> = json.as_array()?.iter().map(one).collect::<Option<_>>()?;
    Some(if items.is_empty() {
        Value::Empty
    } else {
        all(items)
    })
}

fn words(cell: &Json) -> Option<Value> {
    let (plain, rich) = (cell.get("plain")?, cell.get("rich").unwrap_or(&Json::Null));
    let mut plain = match plain {
        Json::Null => String::new(),
        plain => text(plain)?,
    };
    if plain.trim().is_empty() {
        plain = adf::plain(rich);
    }
    // Such as only a picture.
    if plain.is_empty() && !has_more(rich) {
        return Some(Value::Empty);
    }
    let rich = (!rich.is_null()).then(|| rich.clone());
    Some(Value::Text { plain, rich })
}

/// Whether there is anything but empty paragraphs.
pub(super) fn has_more(node: &Json) -> bool {
    let is_plain = |kind| matches!(kind, "doc" | "paragraph" | "hardBreak" | "text");
    let is_more = node["type"].as_str().is_some_and(|kind| !is_plain(kind));
    let mut content = node["content"].as_array().into_iter().flatten();
    is_more || content.any(has_more)
}

fn number(text: &str) -> Option<Value> {
    // This goes into files as it is, so nothing that Rust would also read, such as "+1" or "inf".
    let is_plain = |c: char| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-');
    let starts_right = text.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if !starts_right || !text.chars().all(is_plain) {
        return None;
    }
    let value: f64 = text.parse().ok()?;
    let text = text.into();
    value.is_finite().then_some(Value::Number { value, text })
}

fn date(text: &str) -> Option<Value> {
    if let Ok(day) = text.parse() {
        return Some(Value::Day(day));
    }
    // Confluence can leave out the seconds.
    let written = text.replace('Z', "+00:00");
    let time = DateTime::parse_from_rfc3339(&written)
        .or_else(|_| DateTime::parse_from_str(&written, "%Y-%m-%dT%H:%M%:z"));
    time.ok().map(Value::Time)
}

fn tag(json: &Json) -> Option<Tag> {
    Some(Tag {
        id: text(&json["id"])?,
        label: text(&json["label"])?,
    })
}

fn link(json: &Json) -> Option<Link> {
    let label = text(&json["label"]).filter(|it| !it.trim().is_empty());
    let url = text(&json["url"])?;
    Some(Link { url, label })
}

fn reference(kind: &Kind, json: &Json) -> Option<Ref> {
    let id = |name: &str| text(&json[name]);
    Some(match kind {
        Kind::People => Ref::Person(id("accountId")?),
        Kind::Files => Ref::File(id("mediaId")?),
        Kind::Pages => Ref::Page(id("contentId")?),
        Kind::WorkItems => Ref::WorkItem {
            key: id("key")?,
            site: id("cloudId").or_else(|| id("serverId")),
        },
        Kind::Entries => Ref::Entry {
            id: id("entryId")?,
            database: id("databaseContentId"),
        },
        _ => return None,
    })
}
