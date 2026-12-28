//! Who goes with an account id.

use chrono_tz::Tz;
use serde_json::{Value, json};

use super::{V1, V2, address, id_in, part, text_in, whole};
use crate::api::{ApiError, Client, list};

/// What someone is called whose account is gone.
pub const FORMER: &str = "Former user";

/// Who an account id stands for.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Account {
    pub id: String,
    /// [`FORMER`] when the account is gone, and when it is missing.
    pub name: String,
    pub is_app: bool,
    /// Confluence left it out. It is gone, or we may not see it, so a name from before is better:
    /// [`Store::names_of`](crate::wiki::Store::names_of).
    pub is_missing: bool,
}

/// At most 250 accounts. One that Confluence gives without a name isn't in the answer.
pub fn accounts(client: &Client, ids: &[String]) -> Result<Vec<Account>, ApiError> {
    let mut answer = client.post(&format!("{V2}/users-bulk"), &json!({"accountIds": ids}))?;
    let all = list(&mut answer, "results")?;
    let is_missing = |id: &&String| all.iter().all(|it| it["accountId"] != **id);
    let missing = ids.iter().filter(is_missing).map(|id| Account {
        id: id.clone(),
        name: FORMER.into(),
        is_app: false,
        is_missing: true,
    });
    let found = all.iter().filter_map(|it| {
        Some(Account {
            id: text_in(&it["accountId"])?,
            name: name_in(it)?,
            is_app: it["accountType"] == "app",
            is_missing: false,
        })
    });
    Ok(found.chain(missing).collect())
}

/// Which of these people don't work here any more: their account is closed or gone. Ask at most 250.
pub fn left(client: &Client, ids: &[String]) -> Result<Vec<String>, ApiError> {
    let mut answer = client.post(&format!("{V2}/users-bulk"), &json!({"accountIds": ids}))?;
    let all = list(&mut answer, "results")?;
    let is_here = |id: &String| {
        let mut found = all.iter().filter(|it| it["accountId"] == **id);
        // Without a status, or with "unknown", nobody knows. Then someone didn't leave.
        let is_out =
            |it: &Value| matches!(it["accountStatus"].as_str(), Some("closed" | "inactive"));
        found.any(|it| !is_out(it))
    };
    Ok(ids.iter().filter(|it| !is_here(it)).cloned().collect())
}

/// The name of a group by its id.
pub fn group(client: &Client, id: &str) -> Result<String, ApiError> {
    let it = client.get(&address(&format!("{V1}/group/by-id"), &[("id", id)]), &[])?;
    text_in(&it["name"]).ok_or_else(|| ApiError::Unexpected("a group without a name".into()))
}

/// Someone, as far as Confluence tells.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// `None` when this person doesn't share it.
    pub email: Option<String>,
    pub zone: Option<Tz>,
    pub standing: Standing,
    pub is_app: bool,
    /// Of their own.
    pub space: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Standing {
    Active,
    /// They can't sign in now.
    Inactive,
    /// The account is gone.
    Former,
    /// Confluence doesn't know the account, or doesn't show it to us.
    Missing,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Group {
    pub id: String,
    pub name: String,
}

/// Some of a list, and where it goes on.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Found<T> {
    pub all: Vec<T>,
    pub next: Option<String>,
}

/// How many come at a time.
const MANY: &str = "50";
/// How often it goes on by itself when an answer has only apps.
const MOST_EMPTY: usize = 10;

fn filled(value: &Value) -> Option<String> {
    text_in(value).filter(|it| !it.trim().is_empty())
}

fn is_closed(it: &Value) -> bool {
    it["accountStatus"] == "closed"
}

fn name_in(it: &Value) -> Option<String> {
    match is_closed(it) {
        true => Some(FORMER.into()),
        false => filled(&it["displayName"]).or_else(|| filled(&it["publicName"])),
    }
}

fn read(it: &Value) -> Option<Profile> {
    let is_closed = is_closed(it);
    Some(Profile {
        id: text_in(&it["accountId"])?,
        name: name_in(it).unwrap_or_else(|| "Someone".into()),
        email: filled(&it["email"]).filter(|_| !is_closed),
        zone: it["timeZone"].as_str().and_then(|it| it.parse().ok()),
        standing: match it["accountStatus"].as_str() {
            _ if is_closed => Standing::Former,
            Some("inactive") => Standing::Inactive,
            // Search doesn't say.
            _ => Standing::Active,
        },
        is_app: it["accountType"] == "app",
        space: id_in(&it["personalSpaceId"]),
    })
}

pub fn profile(client: &Client, id: &str) -> Result<Profile, ApiError> {
    let body = json!({"accountIds": [id]});
    let mut answer = client.post(&format!("{V2}/users-bulk"), &body)?;
    let all = list(&mut answer, "results")?;
    let found = all.iter().filter_map(read).find(|it| it.id == id);
    Ok(found.unwrap_or_else(|| Profile {
        id: id.into(),
        name: FORMER.into(),
        email: None,
        zone: None,
        standing: Standing::Missing,
        is_app: false,
        space: None,
    }))
}

/// The people in a list, without apps. `at` says where in an item the person is.
fn people(client: &Client, first: String, at: &str) -> Result<Found<Profile>, ApiError> {
    let mut from = first;
    for _ in 0..MOST_EMPTY {
        let part = part(client, &from)?;
        let all = part.items.iter().filter_map(|it| read(it.pointer(at)?));
        let all: Vec<Profile> = all.filter(|it| !it.is_app).collect();
        match part.next {
            Some(next) if all.is_empty() => from = next,
            next => return Ok(Found { all, next }),
        }
    }
    Ok(Found {
        all: Vec::new(),
        next: Some(from),
    })
}

/// People whose name has these words, or everyone. `next` is where a list goes on.
pub fn search(
    client: &Client,
    typed: &str,
    next: Option<&str>,
) -> Result<Found<Profile>, ApiError> {
    let typed = typed.trim().replace('\\', "\\\\").replace('"', "\\\"");
    let cql = match typed.is_empty() {
        true => "type = user".into(),
        false => format!("user.fullname ~ \"{typed}\""),
    };
    let path = format!("{V1}/search/user");
    let first = || address(&path, &[("cql", &cql), ("limit", MANY)]);
    people(client, next.map_or_else(first, String::from), "/user")
}

/// Groups whose name has this in it, or all.
pub fn groups(client: &Client, typed: &str, next: Option<&str>) -> Result<Found<Group>, ApiError> {
    let first = || match typed.trim() {
        "" => address(&format!("{V1}/group"), &[("limit", MANY)]),
        typed => address(
            &format!("{V1}/group/picker"),
            &[("query", typed), ("limit", MANY)],
        ),
    };
    let part = part(client, &next.map_or_else(first, String::from))?;
    Ok(Found {
        all: part.items.iter().filter_map(read_group).collect(),
        next: part.next,
    })
}

fn read_group(it: &Value) -> Option<Group> {
    Some(Group {
        id: text_in(&it["id"])?,
        name: text_in(&it["name"])?,
    })
}

/// The groups that someone is in.
pub fn groups_of(client: &Client, person: &str) -> Result<Vec<Group>, ApiError> {
    let query = [("accountId", person), ("limit", "200")];
    let all = whole(client, address(&format!("{V1}/user/memberof"), &query))?;
    Ok(all.iter().filter_map(read_group).collect())
}

/// Who is in a group.
pub fn members(
    client: &Client,
    group: &str,
    next: Option<&str>,
) -> Result<Found<Profile>, ApiError> {
    // It also comes from an address of a screen, and may not lead somewhere else.
    let id: String = url::form_urlencoded::byte_serialize(group.as_bytes()).collect();
    let path = format!("{V1}/group/{id}/membersByGroupId");
    let first = || address(&path, &[("limit", MANY)]);
    let found = people(client, next.map_or_else(first, String::from), "")?;
    if next.is_none() && found.all.is_empty() {
        // A group that is gone gives an empty list too, and only this says so.
        self::group(client, group)?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
