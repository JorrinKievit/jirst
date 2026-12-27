//! Which files the pages have, without their bytes.

use serde_json::Value;

use super::{V2, address, id_in, text_in, version_in};
use crate::wiki::FileOf;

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
