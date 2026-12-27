//! Which files the pages have, and where new ones go.

use serde_json::Value;

use super::{V1, V2, address, id_in, pages, text_in, time_in, version_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::{AboutFile, FileOf, Kind, Version},
};

/// All of the site, in an order that doesn't shift while we read.
pub(crate) fn all() -> String {
    let query = [("sort", "created-date"), ("limit", "250")];
    address(&format!("{V2}/attachments"), &query)
}

/// `None` for one that isn't on a page or blog post.
pub(crate) fn read(it: &Value) -> Option<FileOf> {
    Some(FileOf {
        id: text_in(&it["id"])?,
        page: id_in(&it["pageId"]).or_else(|| id_in(&it["blogPostId"]))?,
        name: text_in(&it["title"])?,
        kind: text_in(&it["mediaType"]).unwrap_or_default(),
        media: text_in(&it["fileId"]).unwrap_or_default(),
        version: version_in(&it["version"])?,
        about: AboutFile {
            size: it["fileSize"].as_u64(),
            by: text_in(&it["version"]["authorId"]),
            comment: text_in(&it["comment"]).unwrap_or_default(),
        },
    })
}

pub(crate) fn of_page(client: &Client, kind: Kind, id: u64) -> Result<Vec<FileOf>, ApiError> {
    let path = format!("{}/attachments", pages::place(kind, id)?);
    let all = whole(client, address(&path, &[("limit", "250")]))?;
    // Leaving one out could give a new file its name.
    let found: Option<Vec<FileOf>> = all.iter().map(read).collect();
    found.ok_or_else(|| ApiError::Unexpected("a file without what it needs".into()))
}

/// The files that a page has now, for a text that names one the copy doesn't know.
pub fn on_page(client: &Client, kind: Kind, id: u64) -> Result<Vec<FileOf>, ApiError> {
    of_page(client, kind, id)
}

/// `None` when it is gone or in the trash.
pub(crate) fn one(client: &Client, id: &str) -> Result<Option<FileOf>, ApiError> {
    let answer = match client.get(&format!("{V2}/attachments/{}", checked(id)?), &[]) {
        Err(ApiError::NotFound) => return Ok(None),
        answer => answer?,
    };
    if answer["status"] == "trashed" {
        return Ok(None);
    }
    let unreadable = || ApiError::Unexpected("a file without what it needs".into());
    read(&answer).map(Some).ok_or_else(unreadable)
}

/// An older version, without its size, which Confluence doesn't tell.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct FileVersion {
    pub version: Version,
    pub by: Option<String>,
    pub comment: String,
}

/// All versions of a file, the newest first.
pub fn versions(client: &Client, id: &str) -> Result<Vec<FileVersion>, ApiError> {
    let path = format!("{V2}/attachments/{}/versions", checked(id)?);
    let all = whole(client, address(&path, &[("limit", "250")]))?;
    let mut all: Vec<FileVersion> = all
        .iter()
        .filter_map(|it| {
            Some(FileVersion {
                version: version_in(it)?,
                by: text_in(&it["authorId"]),
                comment: text_in(&it["message"]).unwrap_or_default(),
            })
        })
        .collect();
    all.sort_by_key(|it| std::cmp::Reverse(it.version.number));
    Ok(all)
}

/// The labels of one file, without the delay of [`labels_of`].
pub(crate) fn labels(client: &Client, id: &str) -> Result<Vec<String>, ApiError> {
    let path = format!("{V2}/attachments/{}/labels", checked(id)?);
    let all = whole(client, address(&path, &[("limit", "250")]))?;
    Ok(all.iter().filter_map(|it| text_in(&it["name"])).collect())
}

/// The labels of every file of a page, or of the space with this key. A list of files never has
/// them, so this searches. That can be half a minute behind.
pub fn labels_of(
    client: &Client,
    of: Result<u64, &str>,
) -> Result<Vec<(String, Vec<String>)>, ApiError> {
    let of = match of {
        Ok(page) => format!("container={page}"),
        Err(key) => format!("space=\"{key}\""),
    };
    let cql = format!("type=attachment and {of}");
    let query = [
        ("cql", &*cql),
        ("expand", "metadata.labels"),
        ("limit", "200"),
    ];
    let all = whole(client, address(&format!("{V1}/content/search"), &query))?;
    let one = |it: &Value| {
        let labels = it["metadata"]["labels"]["results"].as_array()?;
        let labels = labels.iter().filter_map(|it| text_in(&it["name"]));
        Some((text_in(&it["id"])?, labels.collect()))
    };
    Ok(all.iter().filter_map(one).collect())
}

/// The bytes of this version of a file.
pub(crate) fn bytes(client: &Client, file: &FileOf, is_draft: bool) -> Result<Vec<u8>, ApiError> {
    let (page, id, version) = (file.page, id(file)?, file.version.number.to_string());
    let mut query = vec![("version", &*version)];
    // Without it, one of a draft isn't there.
    query.extend(is_draft.then_some(("status", "draft")));
    let path = format!("{V1}/content/{page}/child/attachment/{id}/download");
    client.file_elsewhere(&address(&path, &query))
}

/// A picture of what is in it, for a film or a document. For a picture Confluence gives the whole
/// file, whatever size someone asks for.
pub(crate) fn preview(client: &Client, file: &FileOf) -> Result<Vec<u8>, ApiError> {
    let version = file.version.number.to_string();
    let path = format!("{V2}/attachments/{}/thumbnail/download", id(file)?);
    let query = [("version", &*version), ("width", "1200")];
    client.file_elsewhere(&address(&path, &query))
}

fn id(file: &FileOf) -> Result<&str, ApiError> {
    checked(&file.id)
}

/// It goes in an address.
pub(crate) fn checked(id: &str) -> Result<&str, ApiError> {
    let number = id.strip_prefix("att").unwrap_or(id);
    let is_id = !number.is_empty() && number.bytes().all(|it| it.is_ascii_digit());
    is_id.then_some(id).ok_or(ApiError::NotFound)
}

/// Where a new file goes. Only the old API takes them.
pub(crate) fn place(page: u64, query: &str) -> String {
    format!("{V1}/content/{page}/child/attachment{query}")
}

/// Where a new version of a file goes.
pub(crate) fn place_of_version(page: u64, id: &str) -> Result<String, ApiError> {
    let id = checked(id)?;
    Ok(format!("{V1}/content/{page}/child/attachment/{id}/data"))
}

/// Where its name, comment and page change.
pub(crate) fn place_of(page: u64, id: &str) -> Result<String, ApiError> {
    let id = checked(id)?;
    Ok(format!("{V1}/content/{page}/child/attachment/{id}"))
}

/// What the old API answers to a new file, or to a new version of one. `by` sent it.
pub(crate) fn read_new(page: u64, by: &str, answer: &Value) -> Option<FileOf> {
    let it = match &answer["results"][0] {
        Value::Null => answer,
        first => first,
    };
    let about = &it["extensions"];
    Some(FileOf {
        id: text_in(&it["id"])?,
        page,
        name: text_in(&it["title"])?,
        kind: text_in(&about["mediaType"]).unwrap_or_default(),
        media: text_in(&about["fileId"])?,
        version: Version {
            number: it["version"]["number"].as_u64()?,
            at: time_in(&it["version"]["when"])?,
        },
        about: AboutFile {
            size: about["fileSize"].as_u64(),
            by: Some(by.into()),
            comment: text_in(&it["metadata"]["comment"]).unwrap_or_default(),
        },
    })
}
