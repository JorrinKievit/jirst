//! Links between work items, and links to addresses outside the site.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    Change, Edit, EditError, LinkEnd, OWN, WebLink,
    create::{NOT_IN_JIRA, is_new, item_in},
    stored::{delete, edits_of, read_edit},
};
use crate::{
    model::WorkItem,
    store::{Store, StoreError, work_item_in_jira},
};

/// What the ids start with that we give to web links. Jira keeps one link for each.
const OURS: &str = "jirst:";

/// The place of the other work item in a link.
fn side(outward: bool) -> &'static str {
    match outward {
        true => "outwardIssue",
        false => "inwardIssue",
    }
}

impl Change {
    /// The kind of a link, whether it goes outward, and the other end.
    pub(super) fn link(&self) -> Option<(&Value, bool, &LinkEnd)> {
        match self {
            Change::Link {
                kind,
                outward,
                other,
            }
            | Change::Unlink {
                kind,
                outward,
                other,
                ..
            } => Some((kind, *outward, other)),
            _ => None,
        }
    }

    pub(super) fn is_web_link(&self) -> bool {
        matches!(self, Change::WebLink { .. } | Change::RemoveWebLink { .. })
    }
}

/// A line such as "blocks AB-2".
pub(super) fn words(kind: &Value, outward: bool, other: &LinkEnd) -> String {
    let relation = &kind[if outward { "outward" } else { "inward" }];
    let name = match is_new(other.id) {
        true => &other.shown["fields"]["summary"],
        false => &other.shown["key"],
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    format!("{} {}", text(relation), text(name))
}

/// The body that makes a link. Jira has it the other way round: the inward one is the one that
/// "blocks".
pub(super) fn body(item: u64, kind: &Value, outward: bool, other: u64) -> Value {
    let (inward, outward) = match outward {
        true => (item, other),
        false => (other, item),
    };
    json!({
        "type": {"id": kind["id"]},
        "inwardIssue": {"id": inward.to_string()},
        "outwardIssue": {"id": outward.to_string()},
    })
}

/// Shows a link, or takes it away, on either of its two work items.
pub(super) fn apply(db: &Connection, item: &mut WorkItem, edit: &Edit) -> Result<(), StoreError> {
    if let Change::Unlink { id, .. } = &edit.change {
        if let Some(links) = item.fields["issuelinks"].as_array_mut() {
            links.retain(|link| link["id"] != **id);
        }
        return Ok(());
    }
    let Some((kind, outward, other)) = edit.change.link() else {
        return Ok(());
    };
    let (outward, id, shown) = match edit.item == item.id {
        true => (outward, other.id, other.shown.clone()),
        false => (!outward, edit.item, as_other(db, edit)?),
    };
    if !has_link(&item.fields, kind, outward, id) {
        let link = json!({"id": format!("{OWN}{}", edit.id), "type": kind, side(outward): shown});
        match item.fields["issuelinks"].as_array_mut() {
            Some(links) => links.push(link),
            None => item.fields["issuelinks"] = json!([link]),
        }
    }
    Ok(())
}

fn has_link(fields: &Value, kind: &Value, outward: bool, other: u64) -> bool {
    find_link(fields, kind, outward, other).is_some()
}

fn find_link<'a>(fields: &'a Value, kind: &Value, outward: bool, other: u64) -> Option<&'a Value> {
    let mut links = fields["issuelinks"].as_array().into_iter().flatten();
    links.find(|link| {
        link["type"]["id"] == kind["id"] && item_in(&link[side(outward)]) == Some(other)
    })
}

/// Whether the work item of a step has the link that the step is about.
pub(super) fn is_there(fields: &Value, item: u64, change: &Change) -> bool {
    link_of(fields, item, item, change).is_some()
}

/// The link that a change on work item `of` is about, on work item `item`.
fn link_of<'a>(fields: &'a Value, item: u64, of: u64, change: &Change) -> Option<&'a Value> {
    let (kind, outward, other) = change.link()?;
    match item == of {
        true => find_link(fields, kind, outward, other.id),
        false => find_link(fields, kind, !outward, of),
    }
}

/// Gives a change that removes a link the id that the link has now, whatever the change says.
pub(super) fn find_again(fields: &Value, item: u64, of: u64, change: &mut Change) {
    let now = link_of(fields, item, of, change).and_then(|link| link["id"].as_str());
    if let (Change::Unlink { id, .. }, Some(now)) = (change, now) {
        *id = now.into();
    }
}

/// The work item of an edit, the way Jira shows it in a link of another one.
fn as_other(db: &Connection, edit: &Edit) -> Result<Value, StoreError> {
    let mut fields = json!({"summary": edit.summary});
    if let Some(item) = work_item_in_jira(db, edit.item)? {
        for field in ["summary", "status", "priority", "issuetype"] {
            if let Some(value) = item.fields.get(field) {
                fields[field] = value.clone();
            }
        }
    }
    Ok(json!({"id": edit.item.to_string(), "key": edit.key, "fields": fields}))
}

/// Whether Jira had this link the last time we looked.
pub(super) fn is_in_jira(db: &Connection, item: u64, change: &Change) -> Result<bool, StoreError> {
    let (Change::Link { .. }, Some((kind, outward, other))) = (change, change.link()) else {
        return Ok(false);
    };
    let item = work_item_in_jira(db, item)?;
    Ok(item.is_some_and(|item| has_link(&item.fields, kind, outward, other.id)))
}

/// The id that makes Jira keep one web link per address. An address can be longer than Jira allows
/// for it.
pub(super) fn global_id(url: &str) -> String {
    let hash = Sha256::digest(url.as_bytes());
    let hash: Vec<String> = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{OURS}{}", hash.concat())
}

/// A web link of Jira with another address and title. `None` when it has those already. Whatever
/// isn't sent back would be gone.
pub(super) fn changed(mut link: Value, url: &str, title: &str) -> Option<Value> {
    if link["object"]["url"] == url && link["object"]["title"] == title {
        return None;
    }
    if (link["globalId"].as_str()).is_some_and(|id| id.starts_with(OURS)) {
        link["globalId"] = json!(global_id(url));
    }
    link["object"]["url"] = json!(url);
    link["object"]["title"] = json!(title);
    if let Some(link) = link.as_object_mut() {
        link.retain(|name, _| name != "id" && name != "self");
    }
    Some(link)
}

/// What a web link is called while Jira doesn't have it.
fn own_id(edit: i64) -> u64 {
    NOT_IN_JIRA | edit as u64
}

/// The edit that made this web link, when Jira doesn't have it yet.
pub(super) fn own_edit(id: u64) -> Option<i64> {
    is_new(id).then_some((id & !NOT_IN_JIRA) as i64)
}

/// Tidies up a web link that someone typed, and finds the one that is there already with the same
/// address. `false` when nothing changes.
pub(super) fn prepare(
    saving: &Transaction,
    item: u64,
    change: &mut Change,
) -> Result<bool, EditError> {
    let Change::WebLink { id, url, title } = change else {
        return Ok(true);
    };
    *url = url.trim().into();
    *title = title.trim().into();
    let start = url.to_ascii_lowercase();
    if !["https://", "http://"]
        .iter()
        .any(|it| start.starts_with(it))
    {
        return Err(EditError::Address);
    }
    // Jira wants one.
    if title.is_empty() {
        title.clone_from(url);
    }
    let all = web_links(saving, item)?;
    let same = all.iter().find(|it| it.url == *url).map(|it| it.id);
    match id.and_then(own_edit) {
        None if id.is_none() => *id = same,
        // One that isn't sent yet gets another address. It starts again at the end, because an
        // earlier edit can take that address away from another link.
        // ponytail: it no longer waits for what `add_chain` was told. Only a new work item counts,
        // and nobody has a web link wait for something else.
        Some(own) if same != *id => {
            read_edit(saving, own)?
                .filter(Edit::is_untouched)
                .ok_or(EditError::BeingSent)?;
            delete(saving, own)?;
            *id = same;
        }
        _ => {}
    }
    if id.is_none() {
        // Someone wants it back that they just removed.
        *id = edits_of(saving, item)?
            .iter()
            .find_map(|edit| match &edit.change {
                Change::RemoveWebLink { id, url: old, .. } if old == url && edit.is_untouched() => {
                    Some(*id)
                }
                _ => None,
            });
    }
    let old = all.iter().find(|it| Some(it.id) == *id);
    Ok(!old.is_some_and(|old| old.url == *url && old.title == *title))
}

fn web_links(db: &Connection, item: u64) -> Result<Vec<WebLink>, StoreError> {
    let sql = "SELECT link FROM web_link WHERE item = ?1 ORDER BY id";
    let mut query = db.prepare_cached(sql)?;
    let rows = query.query_map([item as i64], |row| row.get::<_, String>(0))?;
    let mut all = Vec::new();
    for json in rows {
        let link: Value = serde_json::from_str(&json?).map_err(|_| StoreError::Damaged)?;
        all.extend(WebLink::of(&link));
    }
    with_waiting(db, item, all)
}

/// The web links that Jira has, with what waits.
fn with_waiting(
    db: &Connection,
    item: u64,
    mut all: Vec<WebLink>,
) -> Result<Vec<WebLink>, StoreError> {
    for edit in edits_of(db, item)? {
        if edit.is_refused() {
            continue;
        }
        match edit.change {
            Change::RemoveWebLink { id, .. } => all.retain(|link| link.id != id),
            Change::WebLink { id, url, title } => {
                let is_it = |link: &&mut WebLink| match id {
                    Some(id) => link.id == id,
                    None => link.url == url,
                };
                let old = all.iter_mut().find(is_it).map(|link| {
                    (link.url, link.title, link.waiting) = (url.clone(), title.clone(), true);
                });
                if old.is_none() {
                    all.push(WebLink {
                        id: id.unwrap_or(own_id(edit.id)),
                        url,
                        title,
                        waiting: true,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(all)
}

impl WebLink {
    /// Reads a web link as Jira gives it.
    pub(crate) fn of(link: &Value) -> Option<WebLink> {
        let object = &link["object"];
        Some(WebLink {
            id: link["id"].as_u64()?,
            url: object["url"].as_str()?.into(),
            title: object["title"].as_str().unwrap_or_default().into(),
            waiting: false,
        })
    }
}

impl Store {
    /// The web links of a work item, with the waiting ones. What Jira has is as old as the last
    /// [`Questions::web_links`](crate::ask::Questions::web_links).
    pub fn web_links(&self, item: u64) -> Result<Vec<WebLink>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        web_links(&now, item)
    }

    /// The same for what Jira just answered, because sync stores that a moment later.
    pub fn web_links_in(&self, item: u64, answer: &[WebLink]) -> Result<Vec<WebLink>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        with_waiting(&now, item, answer.to_vec())
    }

    /// Replaces the web links of a work item with those that Jira gave.
    pub fn save_web_links(&mut self, item: u64, all: &[Value]) -> Result<(), StoreError> {
        let saving = self.change()?;
        saving.execute("DELETE FROM web_link WHERE item = ?1", [item as i64])?;
        let known = "SELECT 1 FROM work_item WHERE id = ?1";
        let known = saving.query_row(known, [item as i64], |_| Ok(()));
        if known.optional()?.is_some() {
            let sql = "INSERT OR REPLACE INTO web_link (item, id, link) VALUES (?1, ?2, ?3)";
            for link in all {
                let id = link["id"].as_i64().ok_or(StoreError::Damaged)?;
                let values = params![item as i64, id, link.to_string()];
                saving.prepare_cached(sql)?.execute(values)?;
            }
        }
        Ok(saving.commit()?)
    }
}
