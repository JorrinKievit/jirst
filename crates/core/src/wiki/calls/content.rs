//! One content with everything around it, and what is around many at once.

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{
    V1, V2, address, doc_in, id_in, labels_in,
    lists::{plural, read, type_of},
    operations_in, text_in, time_in,
};
use crate::{
    api::{ApiError, Client},
    wiki::{Content, Extras, Kind, Limits, PageStatus, Text, Who},
};

const EMOJI: &str = "emoji-title-published";
const STATUS: &str = "content-state-published";

/// What changes without a new version, and what this person did.
pub(crate) struct Around {
    pub id: u64,
    pub extras: Option<Extras>,
    pub limits: Option<Limits>,
    pub contributed: Option<DateTime<Utc>>,
}

/// One content and its text, when it has one that Jirst can read. Tries every kind when it isn't
/// known. `None` when there is nothing with this id, or with a login that doesn't work.
pub(crate) fn one(
    client: &Client,
    kind: Option<Kind>,
    id: u64,
) -> Result<Option<(Content, Option<Text>)>, ApiError> {
    let kinds = match kind {
        Some(kind) => vec![kind],
        None => Kind::ALL.to_vec(),
    };
    for kind in kinds {
        let Some(plural) = plural(kind) else {
            continue;
        };
        let has_text = matches!(kind, Kind::Page | Kind::Blog);
        let query: &[_] = match has_text {
            true => &[
                ("body-format", "atlas_doc_format"),
                ("include-labels", "true"),
                ("include-properties", "true"),
                ("include-operations", "true"),
                ("include-likes", "true"),
                ("include-favorited-by-current-user-status", "true"),
            ],
            false => &[("include-operations", "true")],
        };
        let it = match client.get(&address(&format!("{V2}/{plural}/{id}"), query), &[]) {
            Err(ApiError::NotFound) => continue,
            answer => answer?,
        };
        let unreadable = || ApiError::Unexpected("a content without what it needs".into());
        let mut content = read(kind, &it).ok_or_else(unreadable)?;
        content.operations = operations_in(&it, type_of(kind));
        content.extras = has_text.then(|| extras(&it)).flatten();
        let text = text(&it, &content);
        return Ok(Some((content, text)));
    }
    Ok(None)
}

/// Where a smart link in the tree goes. `None` when it has no address yet.
pub fn link_address(client: &Client, id: u64) -> Result<Option<String>, ApiError> {
    let it = client.get(&format!("{V2}/embeds/{id}"), &[])?;
    Ok(text_in(&it["embedUrl"]))
}

/// The text that came along with a content.
pub(crate) fn text(it: &Value, content: &Content) -> Option<Text> {
    Some(Text {
        title: content.title.clone(),
        doc: doc_in(it)?,
        version: Some(content.version?),
    })
}

/// From one page in the new API. `None` when a part of it isn't there.
fn extras(it: &Value) -> Option<Extras> {
    let properties = it["properties"]["results"].as_array()?;
    let property = |key: &str| {
        let found = properties.iter().find(|it| it["key"] == key);
        found.map(|it| &it["value"])
    };
    Some(Extras {
        emoji: property(EMOJI).and_then(text_in),
        labels: labels_in(it, "global")?,
        likes: it["likes"]["meta"]["count"].as_u64()?,
        starred: it["isFavoritedByCurrentUser"].as_bool()?,
        status: property(STATUS).and_then(status),
    })
}

/// The value is JSON in a text.
fn status(value: &Value) -> Option<PageStatus> {
    let inner: Value = match value.as_str() {
        Some(text) => serde_json::from_str(text).ok()?,
        None => value.clone(),
    };
    let state = &inner["contentState"];
    Some(PageStatus {
        name: text_in(&state["name"])?,
        colour: text_in(&state["color"])?,
    })
}

/// What is around these, at most 200. Search is up to half a minute behind.
pub(crate) fn around(ids: &[u64]) -> String {
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
    let cql = format!("id in ({})", ids.join(", "));
    let who =
        |what: &str| ["user", "group"].map(|it| format!("restrictions.{what}.restrictions.{it}"));
    let property = |key: &str| format!("metadata.properties.{}", key.replace('-', "_"));
    let expand = [
        vec!["metadata.labels".into(), property(EMOJI), property(STATUS)],
        [
            "likes",
            "currentuser.favourited",
            "currentuser.lastcontributed",
        ]
        .map(|it| format!("metadata.{it}"))
        .to_vec(),
        who("read").to_vec(),
        who("update").to_vec(),
    ];
    let expand = expand.concat().join(",");
    let query = [("cql", &*cql), ("expand", &*expand), ("limit", "200")];
    address(&format!("{V1}/content/search"), &query)
}

/// One of those.
pub(crate) fn read_around(it: &Value) -> Option<Around> {
    let about = &it["metadata"];
    let property = |key: &str| &about["properties"][key]["value"];
    let own = &about["currentuser"];
    Some(Around {
        id: id_in(&it["id"])?,
        extras: Some(Extras {
            emoji: text_in(property(EMOJI)),
            labels: labels_in(about, "global")?,
            likes: about["likes"]["count"].as_u64().unwrap_or(0),
            starred: own["favourited"]["isFavourite"] == true,
            status: status(property(STATUS)),
        }),
        limits: limits(&it["restrictions"]),
        contributed: time_in(&own["lastcontributed"]["when"]),
    })
}

fn limits(it: &Value) -> Option<Limits> {
    let who = |operation: &str| {
        let all = |kind: &str, id: &str| {
            let all = it[operation]["restrictions"][kind]["results"].as_array()?;
            Some(all.iter().filter_map(|it| text_in(&it[id])).collect())
        };
        Some(Who {
            people: all("user", "accountId")?,
            groups: all("group", "id")?,
        })
    };
    Some(Limits {
        view: who("read")?,
        edit: who("update")?,
    })
}
