//! Who may see and edit a content, as it says itself. What is above it can restrict it further.

use serde_json::{Value, json};
use ureq::http::Method;

use super::{V2, address, lists::plural, text_in, whole};
use crate::{
    api::{ApiError, Client},
    wiki::{Access, Allowed, Kind, Principal, Restrictions},
};

/// A request that changes something: method, address and body.
pub(crate) type Request = (Method, String, Value);

/// What the site has. The list is there too when everyone may see and edit.
pub fn of(client: &Client, kind: Kind, id: u64) -> Result<Restrictions, ApiError> {
    let path = path(kind, id)?;
    let state = client.get(&format!("{path}/restriction-state"), &[])?;
    let access = Access::ALL
        .into_iter()
        .find(|it| state["state"] == it.name());
    let access = access.ok_or_else(|| ApiError::Unexpected("an unknown restriction".into()))?;
    let all = whole(
        client,
        address(&format!("{path}/permissions"), &[("limit", "250")]),
    )?;
    let read = |it: &Value| {
        let id = text_in(&it["principal"]["principalId"])?;
        let who = match it["principal"]["principalType"].as_str()? {
            "user" => Principal::Person(id),
            "group" => Principal::Group(id),
            _ => return None,
        };
        let may_edit = match it["operation"].as_str()? {
            "read" => false,
            "update" => true,
            _ => return None,
        };
        Some(Allowed { who, may_edit })
    };
    let all: Option<Vec<Allowed>> = all.iter().map(read).collect();
    // One that is left out could lose what it may do.
    let all = all.ok_or_else(|| ApiError::Unexpected("someone unknown in a restriction".into()))?;
    Ok(Restrictions { access, all })
}

fn path(kind: Kind, id: u64) -> Result<String, ApiError> {
    let plural = match kind {
        Kind::Slides => "slides",
        kind => plural(kind).ok_or(ApiError::NotFound)?,
    };
    Ok(format!("{V2}/{plural}/{id}"))
}

/// Sends something about the restrictions of one content.
pub(crate) struct Requests {
    path: String,
    /// This person agreed that they lose the right to edit it.
    locks_out: bool,
}

impl Requests {
    pub fn new(kind: Kind, id: u64, locks_out: bool) -> Result<Requests, ApiError> {
        let path = path(kind, id)?;
        Ok(Requests { path, locks_out })
    }

    fn at(&self, name: &str, query: &[(&str, &str)]) -> String {
        let lockout = self.locks_out.then_some(("allow-self-lockout", "true"));
        let query: Vec<_> = query.iter().copied().chain(lockout).collect();
        match query.is_empty() {
            true => format!("{}/{name}", self.path),
            false => address(&format!("{}/{name}", self.path), &query),
        }
    }

    /// Adds these, or gives them another right. The others stay as they are.
    pub fn allow(&self, all: &[Allowed]) -> Request {
        let group = |may_edit: bool, operation: &str| {
            let all = all.iter().filter(|it| it.may_edit == may_edit);
            let all = all.map(|it| {
                let (kind, id) = it.who.parts();
                json!({"principalType": kind, "principalId": id})
            });
            let all: Vec<_> = all.collect();
            (!all.is_empty()).then(|| json!({"operation": operation, "principals": all}))
        };
        let groups = [group(false, "read"), group(true, "update")];
        let groups: Vec<_> = groups.into_iter().flatten().collect();
        let body = json!({"permissions": groups});
        (Method::POST, self.at("permissions", &[]), body)
    }

    pub fn remove(&self, who: &Principal) -> Request {
        let (kind, id) = who.parts();
        let query = [("principal-type", kind), ("principal-id", id)];
        (Method::DELETE, self.at("permissions", &query), Value::Null)
    }

    pub fn open_to(&self, access: Access) -> Request {
        let body = json!({"state": access.name()});
        (Method::PUT, self.at("restriction-state", &[]), body)
    }
}
