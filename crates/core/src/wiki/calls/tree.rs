//! What is below and above something in the tree, who may see it, and the long tasks.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{
    V1, V2, address,
    content::{around, read_around},
    id_in,
    lists::{plural, read, type_of},
    part, text_in, whole,
};
use crate::{
    api::{ApiError, Client},
    wiki::{Content, Kind, Who},
};

const MOST: &str = "250";
/// How deep one list of descendants goes.
const DEPTH: u64 = 5;

/// Something below something else.
#[derive(Clone, PartialEq)]
pub(crate) struct Child {
    pub id: u64,
    pub kind: Kind,
    pub title: String,
    pub parent: u64,
    pub position: Option<i64>,
}

/// Its address in the new API. `None` for slides, of which that only has the restrictions.
pub(crate) fn place(kind: Kind, id: u64) -> Result<String, ApiError> {
    let plural = plural(kind).ok_or_else(|| ApiError::Unexpected("slides".into()))?;
    Ok(format!("{V2}/{plural}/{id}"))
}

fn kind_in(it: &Value) -> Result<Kind, ApiError> {
    let kind = Kind::ALL
        .into_iter()
        .find(|kind| it["type"] == type_of(*kind));
    kind.ok_or_else(|| ApiError::Unexpected("an unknown kind in the tree".into()))
}

/// Without what this person can't see, because Confluence leaves that out.
pub(crate) fn children(client: &Client, kind: Kind, id: u64) -> Result<Vec<Child>, ApiError> {
    if matches!(kind, Kind::Blog | Kind::Slides) {
        return Ok(Vec::new());
    }
    let at = format!("{}/direct-children", place(kind, id)?);
    let all = whole(client, address(&at, &[("limit", MOST)]))?;
    all.iter().map(|it| child(it, Some(id))).collect()
}

fn child(it: &Value, parent: Option<u64>) -> Result<Child, ApiError> {
    let parent = parent.or_else(|| id_in(&it["parentId"]));
    let ids = id_in(&it["id"]).zip(parent);
    let (id, parent) = ids.ok_or_else(|| ApiError::Unexpected("a child without an id".into()))?;
    Ok(Child {
        id,
        kind: kind_in(it)?,
        title: text_in(&it["title"]).unwrap_or_default(),
        parent,
        position: it["childPosition"].as_i64(),
    })
}

/// Everything below it, each after its parent.
pub(crate) fn below(client: &Client, kind: Kind, id: u64) -> Result<Vec<Child>, ApiError> {
    if matches!(kind, Kind::Blog | Kind::Slides) {
        return Ok(Vec::new());
    }
    let (mut found, mut seen) = (Vec::new(), HashSet::from([id]));
    let mut tops = vec![(kind, id)];
    let depth = DEPTH.to_string();
    while let Some((kind, id)) = tops.pop() {
        let at = format!("{}/descendants", place(kind, id)?);
        for it in whole(client, address(&at, &[("depth", &depth), ("limit", MOST)]))? {
            let one = child(&it, None)?;
            // Someone can move something while we read.
            if !seen.insert(one.id) {
                continue;
            }
            if it["depth"].as_u64() == Some(DEPTH) && !matches!(one.kind, Kind::Slides) {
                tops.push((one.kind, one.id));
            }
            found.push(one);
        }
    }
    Ok(found)
}

/// Everything above it, from the top.
pub(crate) fn above(client: &Client, kind: Kind, id: u64) -> Result<Vec<(Kind, u64)>, ApiError> {
    if matches!(kind, Kind::Blog | Kind::Slides) {
        return Ok(Vec::new());
    }
    let at = format!("{}/ancestors", place(kind, id)?);
    let all = part(client, &address(&at, &[("limit", MOST)]))?.items;
    let one = |it: &Value| {
        let id = id_in(&it["id"]);
        let id = id.ok_or_else(|| ApiError::Unexpected("a parent without an id".into()))?;
        Ok((kind_in(it)?, id))
    };
    let mut all: Vec<(Kind, u64)> = all.iter().map(one).collect::<Result<_, ApiError>>()?;
    // It gives the nearest ones when there are more.
    if all.len() == 250
        && let Some((kind, top)) = all.first().copied()
    {
        let mut more = above(client, kind, top)?;
        more.append(&mut all);
        return Ok(more);
    }
    Ok(all)
}

fn restrictions_at(kind: Kind, id: u64) -> Result<String, ApiError> {
    match kind {
        Kind::Slides => Ok(format!("{V2}/slides/{id}")),
        kind => place(kind, id),
    }
}

/// What a content restricts itself.
pub(crate) struct Restricted {
    /// `None` when everyone who can see what is above it can see it.
    pub view: Option<Who>,
    /// `None` when everyone who can see it can change it.
    pub edit: Option<Who>,
}

pub(crate) fn restricted(client: &Client, kind: Kind, id: u64) -> Result<Restricted, ApiError> {
    // A smart link has none.
    let open = Restricted {
        view: None,
        edit: None,
    };
    if kind == Kind::Link {
        return Ok(open);
    }
    let at = restrictions_at(kind, id)?;
    let state = client.get(&format!("{at}/restriction-state"), &[])?;
    let is_hidden = match state["state"].as_str() {
        Some("OPEN") => return Ok(open),
        Some("EDIT_RESTRICTED") => false,
        Some("VIEW_RESTRICTED") => true,
        _ => return Err(ApiError::Unexpected("an unknown restriction".into())),
    };
    let at = address(&format!("{at}/permissions"), &[("limit", MOST)]);
    let (mut view, mut edit) = (Who::default(), Who::default());
    for it in whole(client, at)? {
        let who = &it["principal"];
        let id = text_in(&who["principalId"]).unwrap_or_default();
        let kind = who["principalType"].as_str().unwrap_or_default();
        let put = |to: &mut Who| match kind {
            "user" => to.people.push(id.clone()),
            "group" => to.groups.push(id.clone()),
            // Something that Jirst doesn't know is only the same as itself.
            other => to.groups.push(format!("{other}:{id}")),
        };
        put(&mut view);
        if it["operation"] == "update" {
            put(&mut edit);
        }
    }
    Ok(Restricted {
        view: is_hidden.then_some(view),
        edit: Some(edit),
    })
}

/// Who may see each of these themselves. Those that search doesn't have are asked one by one.
pub(crate) fn views(client: &Client, all: &[Child]) -> Result<Vec<Option<Who>>, ApiError> {
    let mut found = std::collections::HashMap::new();
    for some in all.chunks(200) {
        let ids: Vec<u64> = some.iter().map(|it| it.id).collect();
        for it in whole(client, around(&ids))? {
            if let Some(it) = read_around(&it)
                && let Some(limits) = it.limits
            {
                found.insert(it.id, limits.view);
            }
        }
    }
    let one = |it: &Child| match found.remove(&it.id) {
        Some(who) => Ok(Some(who).filter(|it| !it.is_everyone())),
        None => Ok(restricted(client, it.kind, it.id)?.view),
    };
    all.iter().map(one).collect()
}

/// The two requests that let only these see something. The list goes first, so that nobody sees it
/// in between who shouldn't, and this person keeps it.
pub(crate) fn restrict(
    kind: Kind,
    id: u64,
    view: &Who,
    edit: &Who,
) -> Result<[(String, Value); 2], ApiError> {
    let at = restrictions_at(kind, id)?;
    let all = |who: &Who, leave: Option<&Who>| {
        let person = |it: &&String| leave.is_none_or(|no| !no.people.contains(it));
        let group = |it: &&String| leave.is_none_or(|no| !no.groups.contains(it));
        let people = who.people.iter().filter(person).map(|it| ("user", &**it));
        let groups = who
            .groups
            .iter()
            .filter(group)
            .map(|it| match it.split_once(':') {
                Some(it) => it,
                None => ("group", &**it),
            });
        let one = |(kind, id)| json!({"principalType": kind, "principalId": id});
        people.chain(groups).map(one).collect::<Vec<_>>()
    };
    let mut permissions = vec![json!({"operation": "update", "principals": all(edit, None)})];
    let read = all(view, Some(edit));
    if !read.is_empty() {
        permissions.push(json!({"operation": "read", "principals": read}));
    }
    Ok([
        (
            format!("{at}/permissions"),
            json!({"permissions": permissions}),
        ),
        (
            format!("{at}/restriction-state"),
            json!({"state": "VIEW_RESTRICTED"}),
        ),
    ])
}

/// Asks for the state that it has. That changes nothing, and Confluence refuses it when this person
/// can't restrict anything.
pub(crate) fn restrict_as_it_is(
    client: &Client,
    kind: Kind,
    id: u64,
) -> Result<(String, Value), ApiError> {
    let at = format!("{}/restriction-state", restrictions_at(kind, id)?);
    let state = client.get(&at, &[])?["state"].clone();
    Ok((at, json!({"state": state})))
}

/// `how` is `before`, `after` or `append`.
pub(crate) fn move_at(id: u64, how: &str, target: u64) -> String {
    format!("{V1}/content/{id}/move/{how}/{target}")
}

/// Where a smart link goes to.
pub(crate) fn link_of(client: &Client, id: u64) -> Result<Option<String>, ApiError> {
    let it = client.get(&place(Kind::Link, id)?, &[])?;
    Ok(text_in(&it["embedUrl"]))
}

/// What is in the trash of a space, of pages or blog posts. Nothing gives a list of the others.
pub fn trash(client: &Client, kind: Kind, space: u64) -> Result<Vec<Content>, ApiError> {
    let space = space.to_string();
    let Some(plural) = plural(kind).filter(|_| matches!(kind, Kind::Page | Kind::Blog)) else {
        return Ok(Vec::new());
    };
    let query = [
        ("status", "trashed"),
        ("space-id", &*space),
        ("limit", MOST),
    ];
    let all = whole(client, address(&format!("{V2}/{plural}"), &query))?;
    Ok(all.iter().filter_map(|it| read(kind, it)).collect())
}

/// Something that Confluence goes on with after its answer.
pub(crate) struct Task {
    pub id: String,
    /// The last word of the class that does it.
    pub what: String,
    pub finished: bool,
    pub successful: bool,
    pub percent: u64,
    /// How many there are to do, when Confluence says.
    pub of: Option<u64>,
    pub errors: Vec<String>,
    /// The top of what was copied.
    pub made: Option<u64>,
}

fn read_task(it: &Value) -> Option<Task> {
    let name = it["name"]["key"].as_str().unwrap_or_default();
    let more = &it["additionalDetails"];
    let error = |it: &Value| {
        let translation = text_in(&it["translation"]);
        translation.or_else(|| text_in(it))
    };
    Some(Task {
        id: text_in(&it["id"])?,
        what: name.rsplit('.').next()?.into(),
        finished: it["finished"].as_bool()?,
        successful: it["successful"] == true,
        percent: it["percentageComplete"].as_u64().unwrap_or(0).min(100),
        of: more["totalPageNeedToCopy"].as_u64().filter(|it| *it > 0),
        errors: it["errors"].as_array()?.iter().filter_map(error).collect(),
        made: id_in(&more["destinationId"]),
    })
}

pub(crate) fn task(client: &Client, id: &str) -> Result<Task, ApiError> {
    let it = client.get(&format!("{V1}/longtask/{id}"), &[])?;
    read_task(&it).ok_or_else(|| ApiError::Unexpected("a task that Jirst can't read".into()))
}

/// The newest ones.
pub(crate) fn tasks(client: &Client) -> Result<Vec<Task>, ApiError> {
    let at = address(&format!("{V1}/longtask"), &[("limit", "100")]);
    Ok(part(client, &at)?
        .items
        .iter()
        .filter_map(read_task)
        .collect())
}
