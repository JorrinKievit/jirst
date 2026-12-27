//! Which files the pages have, and where new ones go.

use serde_json::Value;

use super::{V1, V2, address, id_in, pages, text_in, time_in, version_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::{FileOf, Kind, Version},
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
    })
}

/// A file of a page, with what tells whether it is ours.
pub(crate) struct Found {
    pub file: FileOf,
    pub size: u64,
    pub by: Option<String>,
}

pub(crate) fn of_page(client: &Client, kind: Kind, id: u64) -> Result<Vec<Found>, ApiError> {
    let path = format!("{}/attachments", pages::place(kind, id)?);
    let all = whole(client, address(&path, &[("limit", "250")]))?;
    let found = all.iter().map(|it| {
        Some(Found {
            file: read(it)?,
            size: it["fileSize"].as_u64()?,
            by: text_in(&it["version"]["authorId"]),
        })
    });
    // Leaving one out could give a new file its name.
    let found: Option<Vec<Found>> = found.collect();
    found.ok_or_else(|| ApiError::Unexpected("a file without what it needs".into()))
}

/// Where a new file goes. Only the old API takes them.
pub(crate) fn place(page: u64, query: &str) -> String {
    format!("{V1}/content/{page}/child/attachment{query}")
}

/// What the old API answers to a new file.
pub(crate) fn read_new(page: u64, answer: &Value) -> Option<FileOf> {
    let it = &answer["results"][0];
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
    })
}
