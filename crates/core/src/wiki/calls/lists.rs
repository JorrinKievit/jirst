//! Lists of everything in the content tree and the blogs, without what is around it.

use serde_json::Value;

use super::{V1, V2, address, id_in, text_in, time_in, version_in};
use crate::wiki::{Content, Kind, Life, Version};

/// Everything in the tree that only search has a list of.
pub(crate) const OTHERS: &str = "folder, whiteboard, database, embed, slide";
/// The most that the new API gives at once.
const MOST: &str = "250";

/// What the new API calls it in an address. `None` for slides, which it doesn't have.
pub(crate) fn plural(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Page => "pages",
        Kind::Blog => "blogposts",
        Kind::Folder => "folders",
        Kind::Whiteboard => "whiteboards",
        Kind::Database => "databases",
        Kind::Link => "embeds",
        Kind::Slides => return None,
    })
}

pub(crate) fn type_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Page => "page",
        Kind::Blog => "blogpost",
        Kind::Folder => "folder",
        Kind::Whiteboard => "whiteboard",
        Kind::Database => "database",
        Kind::Link => "embed",
        Kind::Slides => "slide",
    }
}

/// With the archive. Confluence refuses that word for blog posts, which can't be archived.
pub(super) fn statuses(plural: &str) -> Vec<(&'static str, &'static str)> {
    let mut all = vec![("status", "current")];
    if plural == "pages" {
        all.push(("status", "archived"));
    }
    all
}

/// All pages or blog posts, also archived ones, in an order that doesn't shift while we read.
pub(crate) fn all(plural: &str, space: Option<u64>) -> String {
    let space = space.map(|it| it.to_string());
    let mut query = vec![("sort", "id"), ("limit", MOST)];
    query.extend(statuses(plural));
    query.extend(space.as_deref().map(|it| ("space-id", it)));
    address(&format!("{V2}/{plural}"), &query)
}

/// The last changed first.
pub(crate) fn newest(plural: &str, with_text: bool) -> String {
    let mut query = vec![("sort", "-modified-date"), ("limit", "50")];
    if with_text {
        query.push(("body-format", "atlas_doc_format"));
    }
    if matches!(plural, "pages" | "blogposts") {
        query.extend(statuses(plural));
    }
    address(&format!("{V2}/{plural}"), &query)
}

/// These pages or blog posts, also in the trash. It leaves out what is gone. At most 250.
pub(crate) fn by_id(plural: &str, ids: &[u64], with_text: bool) -> String {
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();
    let mut query: Vec<(&str, &str)> = ids.iter().map(|id| ("id", &**id)).collect();
    query.extend(statuses(plural));
    query.extend([("status", "trashed"), ("limit", MOST)]);
    if with_text {
        query.push(("body-format", "atlas_doc_format"));
    }
    address(&format!("{V2}/{plural}"), &query)
}

/// Everything else in the tree. Search is up to half a minute behind.
pub(crate) fn others(space: Option<&str>) -> String {
    let mut cql = format!("type in ({OTHERS})");
    if let Some(key) = space {
        cql += &format!(" and space = \"{key}\"");
    }
    let expand = "space,ancestors,extensions,version,history,history.createdBy,history.ownedBy";
    let query = [("cql", &*cql), ("expand", expand), ("limit", "200")];
    address(&format!("{V1}/content/search"), &query)
}

/// From the new API. `None` when it misses something that Jirst can't do without.
pub(crate) fn read(kind: Kind, it: &Value) -> Option<Content> {
    Some(Content {
        id: id_in(&it["id"])?,
        kind,
        space: id_in(&it["spaceId"])?,
        parent: id_in(&it["parentId"]),
        position: it["position"].as_i64(),
        title: text_in(&it["title"]).unwrap_or_default(),
        status: life(it)?,
        version: version_in(&it["version"]),
        live: it["subtype"] == "live",
        made: time_in(&it["createdAt"]),
        made_by: text_in(&it["authorId"]),
        owner: text_in(&it["ownerId"]),
        changed_by: text_in(&it["version"]["authorId"]),
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    })
}

/// From search.
pub(crate) fn read_old(it: &Value) -> Option<Content> {
    let kind = it["type"].as_str()?;
    let kind = Kind::ALL.into_iter().find(|it| type_of(*it) == kind)?;
    let (version, history) = (&it["version"], &it["history"]);
    let parent = it["ancestors"].as_array()?.last();
    Some(Content {
        id: id_in(&it["id"])?,
        kind,
        space: id_in(&it["space"]["id"])?,
        parent: parent.and_then(|it| id_in(&it["id"])),
        position: it["extensions"]["position"].as_i64(),
        title: text_in(&it["title"]).unwrap_or_default(),
        status: life(it)?,
        version: version["number"]
            .as_u64()
            .zip(time_in(&version["when"]))
            .map(|(number, at)| Version { number, at }),
        live: false,
        made: time_in(&history["createdDate"]),
        made_by: text_in(&history["createdBy"]["accountId"]),
        owner: text_in(&history["ownedBy"]["accountId"]),
        changed_by: text_in(&version["by"]["accountId"]),
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    })
}

fn life(it: &Value) -> Option<Life> {
    let name = it["status"].as_str()?;
    Life::ALL.into_iter().find(|it| it.name() == name)
}
