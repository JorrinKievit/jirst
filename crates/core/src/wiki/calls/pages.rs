//! Saving a page or blog post, its versions, and what someone has in the browser.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    V2, address, doc_in, id_in,
    lists::{plural, read, statuses},
    part, text_in, version_in,
};
use crate::{
    api::{ApiError, Client},
    wiki::{Content, Kind, Text, Version},
};

const ADF: (&str, &str) = ("body-format", "atlas_doc_format");
/// How many lists of versions with their texts to read, of 50 each.
const MOST_LISTS: usize = 4;

/// A version without its text.
pub(crate) struct Made {
    pub version: Version,
    pub by: Option<String>,
}

/// Where it is in the new API.
pub(crate) fn place(kind: Kind, id: u64) -> Result<String, ApiError> {
    let plural = plural(kind).filter(|_| matches!(kind, Kind::Page | Kind::Blog));
    let plural = plural.ok_or_else(|| ApiError::Unexpected("something without a text".into()))?;
    Ok(format!("{V2}/{plural}/{id}"))
}

/// What a request has that publishes a text, or brings a page back from the trash.
pub(crate) fn save_body(
    page: &Content,
    title: &str,
    doc: &Value,
    number: u64,
    message: &str,
) -> Value {
    body(page.id, "current", title, doc, number, message)
}

/// The same for what someone has in the browser. That always has version 1.
pub(crate) fn draft_body(page: &Content, text: &Text) -> Value {
    body(page.id, "draft", &text.title, &text.doc, 1, "")
}

fn body(id: u64, status: &str, title: &str, doc: &Value, number: u64, message: &str) -> Value {
    json!({
        "id": id.to_string(),
        "status": status,
        "title": title,
        "body": {"representation": "atlas_doc_format", "value": doc.to_string()},
        "version": {"number": number, "message": message},
    })
}

/// Where and what to send to make a page. Without a text it is an empty draft.
pub(crate) fn make(page: &Content, text: Option<&Text>) -> Result<(String, Value), ApiError> {
    let plural = plural(page.kind).ok_or_else(|| ApiError::Unexpected("an unknown kind".into()))?;
    let mut body = json!({"spaceId": page.space.to_string(), "status": "draft"});
    if let Some(parent) = page.parent {
        body["parentId"] = parent.to_string().into();
    }
    if page.live {
        body["subtype"] = "live".into();
    }
    if let Some(Text { title, doc, .. }) = text {
        body["status"] = "current".into();
        body["title"] = json!(title);
        body["body"] = json!({"representation": "atlas_doc_format", "value": doc.to_string()});
    }
    Ok((format!("{V2}/{plural}"), body))
}

pub(crate) fn read_made(kind: Kind, answer: &Value) -> Option<Content> {
    read(kind, answer)
}

/// The pages or blog posts with this title in a space, whatever its capitals are. That is how
/// Confluence compares them too.
pub(crate) fn with_title(
    client: &Client,
    kind: Kind,
    space: u64,
    title: &str,
) -> Result<Vec<u64>, ApiError> {
    let space = space.to_string();
    let mut query = vec![("space-id", &*space), ("title", title)];
    query.extend(statuses(plural(kind).unwrap_or_default()));
    let all = part(client, &list(kind, &query)?)?;
    Ok(all.items.iter().filter_map(|it| id_in(&it["id"])).collect())
}

/// Contents of one part of a list, and where it goes on.
pub(crate) struct Contents {
    pub items: Vec<Content>,
    pub next: Option<String>,
}

/// What was made last in a space, also when it is in the trash by now.
pub(crate) fn newest_made(client: &Client, kind: Kind, space: u64) -> Result<Contents, ApiError> {
    let space = space.to_string();
    let mut query = vec![("space-id", &*space), ("sort", "-created-date")];
    query.extend(statuses(plural(kind).unwrap_or_default()));
    query.extend([("status", "trashed"), ("limit", "50")]);
    more_made(client, kind, &list(kind, &query)?)
}

pub(crate) fn more_made(client: &Client, kind: Kind, at: &str) -> Result<Contents, ApiError> {
    let all = part(client, at)?;
    Ok(Contents {
        items: all.items.iter().filter_map(|it| read(kind, it)).collect(),
        next: all.next,
    })
}

fn list(kind: Kind, query: &[(&str, &str)]) -> Result<String, ApiError> {
    let plural = plural(kind).ok_or_else(|| ApiError::Unexpected("an unknown kind".into()))?;
    Ok(address(&format!("{V2}/{plural}"), query))
}

/// The unpublished changes that someone made in the browser, and who that was. `None` when there
/// are none that Confluence tells about.
pub(crate) fn browser_draft(
    client: &Client,
    kind: Kind,
    id: u64,
) -> Result<Option<(Text, Option<String>)>, ApiError> {
    let at = address(&place(kind, id)?, &[("get-draft", "true"), ADF]);
    let it = match client.get(&at, &[]) {
        Err(ApiError::NotFound) => return Ok(None),
        answer => answer?,
    };
    let text = Text {
        title: text_in(&it["title"]).unwrap_or_default(),
        doc: doc_in(&it).ok_or_else(|| ApiError::Unexpected("changes without a text".into()))?,
        version: None,
    };
    Ok(Some((text, text_in(&it["version"]["authorId"]))))
}

/// The versions that came after this moment, the oldest first.
pub(crate) fn versions_after(
    client: &Client,
    kind: Kind,
    id: u64,
    after: DateTime<Utc>,
) -> Result<Vec<Made>, ApiError> {
    let mut found = Vec::new();
    let mut next = Some(versions(kind, id, &[])?);
    while let Some(at) = next {
        let list = part(client, &at)?;
        let count = found.len();
        let all = list.items.iter().filter_map(|it| {
            Some(Made {
                version: version_in(it)?,
                by: text_in(&it["authorId"]),
            })
        });
        found.extend(all.filter(|it| it.version.at > after));
        // The newest comes first.
        next = list
            .next
            .filter(|_| found.len() == count + list.items.len());
    }
    found.sort_by_key(|it| it.version.at);
    Ok(found)
}

/// The texts of the versions, the newest first and at most 200.
pub(crate) fn old_texts(client: &Client, kind: Kind, id: u64) -> Result<Vec<Text>, ApiError> {
    let mut found = Vec::new();
    let mut next = Some(versions(kind, id, &[ADF])?);
    for _ in 0..MOST_LISTS {
        let Some(at) = next else { break };
        let list = part(client, &at)?;
        found.extend(list.items.iter().filter_map(text_in_version));
        next = list.next;
    }
    Ok(found)
}

/// The text of one of a list of versions.
pub(super) fn text_in_version(it: &Value) -> Option<Text> {
    // By the name of its kind.
    let of = [&it["page"], &it["blogpost"]];
    let of = of.into_iter().find(|it| it.is_object())?;
    Some(Text {
        title: text_in(&of["title"]).unwrap_or_default(),
        doc: doc_in(of)?,
        version: version_in(it),
    })
}

fn versions(kind: Kind, id: u64, more: &[(&str, &str)]) -> Result<String, ApiError> {
    let query = [&[("limit", "50")], more].concat();
    Ok(address(&format!("{}/versions", place(kind, id)?), &query))
}

/// The text of a version. Its number can have changed since, because someone deleted an older one.
/// `None` when it isn't there, which Confluence also says for a moment after it was made.
pub(crate) fn text_at(
    client: &Client,
    kind: Kind,
    id: u64,
    version: Version,
) -> Result<Option<Text>, ApiError> {
    if let Some(text) = text_of(client, kind, id, version.number)?
        && text.version.is_some_and(|it| it.at == version.at)
    {
        return Ok(Some(text));
    }
    let before = version.at - chrono::TimeDelta::milliseconds(1);
    let all = versions_after(client, kind, id, before)?;
    let Some(now) = all.iter().find(|it| it.version.at == version.at) else {
        return Ok(None);
    };
    let text = text_of(client, kind, id, now.version.number)?;
    Ok(text.filter(|it| it.version.is_some_and(|it| it.at == version.at)))
}

fn text_of(client: &Client, kind: Kind, id: u64, number: u64) -> Result<Option<Text>, ApiError> {
    let number = number.to_string();
    let at = address(&place(kind, id)?, &[("version", &number), ADF]);
    let it = match client.get(&at, &[]) {
        Err(ApiError::NotFound) => return Ok(None),
        answer => answer?,
    };
    let is_it = id_in(&it["id"]) == Some(id);
    Ok(doc_in(&it).filter(|_| is_it).map(|doc| Text {
        title: text_in(&it["title"]).unwrap_or_default(),
        doc,
        version: version_in(&it["version"]),
    }))
}
