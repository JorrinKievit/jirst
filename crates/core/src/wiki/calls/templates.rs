//! Templates. The API gives and takes them in the storage format.

use serde_json::{Value, json};
use ureq::http::Method;

use super::{V1, address, part};
use crate::{
    api::{ApiError, Client, Failed},
    wiki::templates::{Listed, Template, read, template},
};

/// Which list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListOf<'a> {
    /// By the key of the space.
    Space(&'a str),
    Site,
    /// Those that come with Confluence.
    Blueprints,
}

pub(crate) fn all(client: &Client, of: ListOf) -> Result<Listed, ApiError> {
    let mut query = vec![("limit", "200"), ("expand", "body")];
    let kind = match of {
        ListOf::Space(key) => {
            query.push(("spaceKey", key));
            "page"
        }
        ListOf::Site => "page",
        ListOf::Blueprints => "blueprint",
    };
    let mut listed = Listed {
        templates: Vec::new(),
        unreadable: 0,
    };
    let mut next = Some(address(&format!("{V1}/template/{kind}"), &query));
    while let Some(at) = next {
        let part = part(client, &at)?;
        let unreadable = || ApiError::Unexpected("a list of templates".into());
        let some = read(&json!({"results": part.items})).ok_or_else(unreadable)?;
        listed.templates.extend(some.templates);
        listed.unreadable += some.unreadable;
        next = part.next;
    }
    Ok(listed)
}

/// `NotFound` for one that is gone, or that this person can't see.
pub(crate) fn one(client: &Client, id: &str) -> Result<Template, ApiError> {
    let path = address(&format!("{V1}/template/{id}"), &[("expand", "body")]);
    let found = template(&client.get(&path, &[])?);
    found
        .flatten()
        .ok_or_else(|| ApiError::Unexpected("a template without what it needs".into()))
}

/// Whether this person may change those of the whole site.
pub fn may_change_site(client: &Client) -> Result<bool, ApiError> {
    let path = address(&format!("{V1}/user/current"), &[("expand", "operations")]);
    let me = client.get(&path, &[])?;
    let all = me["operations"].as_array();
    let all = all.ok_or_else(|| ApiError::Unexpected("a person without operations".into()))?;
    let is_it = |it: &Value| it["operation"] == "administer" && it["targetType"] == "application";
    Ok(all.iter().any(is_it))
}

/// Makes one, or changes the one with this id. It takes the place of all of it: what is left out is
/// emptied. Without the space of a template of a space, Confluence changes it and answers with 500.
pub(crate) fn send(
    client: &Client,
    id: Option<&str>,
    space: Option<&str>,
    (name, about, labels, storage): (&str, &str, &[String], &str),
) -> Result<(), Failed> {
    let labels: Vec<Value> = labels
        .iter()
        .map(|it| json!({"prefix": "global", "name": it}))
        .collect();
    let mut body = json!({"name": name, "templateType": "page", "description": about,
        "labels": labels, "body": {"storage": {"value": storage, "representation": "storage"}}});
    if let Some(key) = space {
        body["space"] = json!({"key": key});
    }
    let method = match id {
        Some(id) => {
            body["templateId"] = id.into();
            Method::PUT
        }
        None => Method::POST,
    };
    let path = format!("{V1}/template");
    client.change(method, &path, Some(&body)).map(drop)
}

/// One that is gone gives 400.
pub(crate) fn delete(client: &Client, id: &str) -> Result<(), Failed> {
    let path = format!("{V1}/template/{id}");
    client.change(Method::DELETE, &path, None).map(drop)
}
