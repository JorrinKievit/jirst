//! Comments below a page and on words in it.

use serde_json::{Value, json};

use super::{V1, V2, address, doc_in, id_in, lists::plural, text_in, time_in, version_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::{About, Comment, Kind},
};

/// Both lists, as an address has them.
pub(crate) const BOTH: [&str; 2] = ["footer-comments", "inline-comments"];

/// All of the site, in an order that doesn't shift while we read.
pub(crate) fn all(list: &str, with_text: bool) -> String {
    let mut query = vec![("sort", "created-date"), ("limit", "250")];
    if with_text {
        query.push(("body-format", "atlas_doc_format"));
    }
    address(&format!("{V2}/{list}"), &query)
}

/// Those of one page, without the answers to them.
pub(crate) fn of_page(client: &Client, kind: Kind, page: u64) -> Result<Vec<Comment>, ApiError> {
    let Some(kind) = plural(kind).filter(|_| matches!(kind, Kind::Page | Kind::Blog)) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for list in BOTH {
        found.extend(texts(client, &format!("{V2}/{kind}/{page}/{list}"))?);
    }
    Ok(found)
}

/// The same from one of both lists.
pub(crate) fn first_ones(
    client: &Client,
    kind: Kind,
    page: u64,
    list: &str,
) -> Result<Vec<Comment>, ApiError> {
    let kind = plural(kind).ok_or_else(|| ApiError::Unexpected("an unknown kind".into()))?;
    texts(client, &format!("{V2}/{kind}/{page}/{list}"))
}

/// The answers to a comment, without those to them.
pub(crate) fn children(client: &Client, list: &str, id: u64) -> Result<Vec<Comment>, ApiError> {
    texts(client, &format!("{V2}/{list}/{id}/children"))
}

/// How a request has the text of a comment.
pub(crate) fn body(doc: &Value) -> Value {
    json!({"representation": "atlas_doc_format", "value": doc.to_string()})
}

/// Every answer to a comment, also to those answers. `is_inline` is of the first one.
pub(crate) fn answers(
    client: &Client,
    comment: u64,
    is_inline: bool,
) -> Result<Vec<Comment>, ApiError> {
    let list = BOTH[usize::from(is_inline)];
    let (mut found, mut left) = (Vec::new(), vec![comment]);
    while let Some(id) = left.pop() {
        let more = children(client, list, id)?;
        left.extend(more.iter().map(|it| it.id));
        found.extend(more);
    }
    Ok(found)
}

/// One with its text. `None` when it is gone.
pub(crate) fn one(client: &Client, list: &str, id: u64) -> Result<Option<Comment>, ApiError> {
    let query = [("body-format", "atlas_doc_format")];
    match client.get(&address(&format!("{V2}/{list}/{id}"), &query), &[]) {
        Err(ApiError::NotFound) => Ok(None),
        answer => Ok(read(&answer?)),
    }
}

/// A comment, how many like it, and whether this person does.
pub(crate) type Likes = (u64, Option<u64>, Option<bool>);

/// The likes of all comments of a page, also of answers: how many, and whether this person does.
/// Search doesn't know a new comment for a while, but what it has of the others is new.
pub(crate) fn likes(client: &Client, page: u64) -> Result<Vec<Likes>, ApiError> {
    let cql = format!("type = comment and container = {page}");
    let query = [
        ("cql", &*cql),
        ("expand", "metadata.likes"),
        ("limit", "200"),
    ];
    let all = whole(client, address(&format!("{V1}/content/search"), &query))?;
    let read = |it: &Value| {
        let likes = &it["metadata"]["likes"];
        let liked = likes["currentUser"].as_bool();
        Some((id_in(&it["id"])?, Some(likes["count"].as_u64()?), liked))
    };
    Ok(all.iter().filter_map(read).collect())
}

/// The accounts and names of those who like a page, blog post or comment.
pub fn who_likes(client: &Client, id: u64) -> Result<Vec<(String, String)>, ApiError> {
    let cql = format!("id = {id}");
    let query = [("cql", &*cql), ("expand", "metadata.likes.users")];
    let answer = client.get(&address(&format!("{V1}/content/search"), &query), &[])?;
    let all = answer["results"][0]["metadata"]["likes"]["users"].as_array();
    let name = |it: &Value| {
        let name = text_in(&it["displayName"]).or_else(|| text_in(&it["publicName"]));
        Some((text_in(&it["accountId"])?, name?))
    };
    Ok(all.into_iter().flatten().filter_map(name).collect())
}

fn texts(client: &Client, path: &str) -> Result<Vec<Comment>, ApiError> {
    let query = [("body-format", "atlas_doc_format"), ("limit", "250")];
    let all = whole(client, address(path, &query))?;
    Ok(all.iter().filter_map(read).collect())
}

/// `None` for one that isn't on a page or blog post. Its text is empty when it didn't come along.
pub(crate) fn read(it: &Value) -> Option<Comment> {
    let version = version_in(&it["version"])?;
    let about = &it["properties"];
    let has_words = about["inlineMarkerRef"].is_string();
    Some(Comment {
        id: id_in(&it["id"])?,
        page: id_in(&it["pageId"]).or_else(|| id_in(&it["blogPostId"]))?,
        parent: id_in(&it["parentCommentId"]),
        by: text_in(&it["version"]["authorId"]),
        at: time_in(&it["createdAt"]).unwrap_or(version.at),
        version,
        doc: doc_in(it).unwrap_or_else(|| json!({"type": "doc", "version": 1, "content": []})),
        likes: None,
        liked: None,
        about: has_words.then(|| About {
            mark: text_in(&about["inlineMarkerRef"]).unwrap_or_default(),
            words: text_in(&about["inlineOriginalSelection"]).unwrap_or_default(),
            resolved: it["resolutionStatus"] == "resolved",
            by: text_in(&it["resolutionLastModifierId"]),
            at: time_in(&it["resolutionLastModifiedAt"]),
        }),
    })
}
