//! Who has which role in a space.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{V2, address, text_in, whole};
use crate::{
    api::{ApiError, Client, list},
    wiki::Principal,
};

/// Who can have a role.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Member {
    One(Principal),
    /// Everyone of a kind, in Confluence's words, such as [`EVERYONE`].
    Class(String),
}

/// Everyone who uses Confluence on this site.
pub const EVERYONE: &str = "all-licensed-users";
/// The administrators of Confluence.
pub const ADMINISTRATORS: &str = "all-product-admins";

impl Member {
    /// The kind in Confluence's words, and the id.
    fn parts(&self) -> (&'static str, &str) {
        match self {
            Member::One(Principal::Person(id)) => ("USER", id),
            Member::One(Principal::Group(id)) => ("GROUP", id),
            Member::Class(id) => ("ACCESS_CLASS", id),
        }
    }

    fn from_parts(kind: &str, id: String) -> Option<Member> {
        // The older question writes them in another way.
        Some(match &*kind.to_ascii_uppercase().replace('-', "_") {
            "USER" => Member::One(Principal::Person(id)),
            "GROUP" => Member::One(Principal::Group(id)),
            "ACCESS_CLASS" => Member::Class(id.to_ascii_lowercase().replace('_', "-")),
            _ => return None,
        })
    }

    pub(crate) fn key(&self) -> String {
        let (kind, id) = self.parts();
        format!("{kind}:{id}")
    }

    pub fn read(key: &str) -> Option<Member> {
        let (kind, id) = key.split_once(':')?;
        Member::from_parts(kind, id.into())
    }
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Role {
    pub id: String,
    /// Name and description are in the language of the account.
    pub name: String,
    pub description: String,
    /// Who has it can change everything about the space, also who may use it.
    pub is_administrator: bool,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct HasRole {
    pub who: Member,
    /// The id of the [`Role`].
    pub role: String,
    /// `false` for an app, and for an account that can't sign in any more.
    pub is_someone: bool,
}

/// One thing that someone may do on a site with old permissions.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct OldPermission {
    pub who: Member,
    /// In Confluence's words, such as `create` and `page`.
    pub what: String,
    pub about: String,
}

/// Who may use a space.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct SpacePeople {
    /// Those to choose from. Empty on a site that only has old permissions. Those can't be changed
    /// here, so that is for the browser.
    pub roles: Vec<Role>,
    pub all: Vec<HasRole>,
    /// Empty on a site that only has roles.
    pub old: Vec<OldPermission>,
}

impl SpacePeople {
    pub fn role_of(&self, who: &Member) -> Option<&str> {
        let found = self.all.iter().find(|it| it.who == *who);
        found.map(|it| &*it.role)
    }

    pub fn is_administrator(&self, role: Option<&str>) -> bool {
        let mut all = self.roles.iter();
        all.any(|it| it.is_administrator && Some(&*it.id) == role)
    }

    /// Whether someone can still set up the space. A group counts, although it can be empty.
    pub(crate) fn has_administrator(&self) -> bool {
        let mut all = self.all.iter();
        all.any(|it| it.is_someone && self.is_administrator(Some(&it.role)))
    }

    /// As it is after someone got this role, or lost theirs.
    pub fn set(&mut self, who: &Member, role: Option<&str>) {
        let Some(role) = role else {
            return self.all.retain(|it| it.who != *who);
        };
        match self.all.iter_mut().find(|it| it.who == *who) {
            Some(it) => it.role = role.into(),
            None => self.all.push(HasRole {
                who: who.clone(),
                role: role.into(),
                is_someone: true,
            }),
        }
    }
}

/// Not found when the space is gone, or when this person can't see it.
pub fn of(client: &Client, space: u64) -> Result<SpacePeople, ApiError> {
    let mode = client.get(&format!("{V2}/space-role-mode"), &[])?;
    // While a site changes over, it has both.
    let (has_roles, has_old) = match mode["mode"].as_str() {
        Some("ROLES") => (true, false),
        Some("ROLES_TRANSITION") => (true, true),
        Some("PRE_ROLES") => (false, true),
        _ => return Err(unknown()),
    };
    let ask = |path: &str| {
        whole(
            client,
            address(&format!("{V2}/{path}"), &[("limit", "250")]),
        )
    };
    let mut people = SpacePeople {
        roles: Vec::new(),
        all: Vec::new(),
        old: Vec::new(),
    };
    // One that is left out could lose what it may do, or look like the last one.
    if has_roles {
        let roles: Option<_> = ask("space-roles")?.iter().map(read_role).collect();
        people.roles = roles.ok_or_else(unknown)?;
        let all = ask(&format!("spaces/{space}/role-assignments"))?;
        let all: Option<_> = all.iter().map(read_has_role).collect();
        people.all = all.ok_or_else(unknown)?;
        mark_someone(client, &mut people.all)?;
    }
    if has_old {
        let old = ask(&format!("spaces/{space}/permissions"))?;
        let old: Option<_> = old.iter().map(read_old).collect();
        people.old = old.ok_or_else(unknown)?;
    }
    Ok(people)
}

fn unknown() -> ApiError {
    ApiError::Unexpected("something unknown about who may use a space".into())
}

fn read_role(it: &Value) -> Option<Role> {
    let may = it["spacePermissions"].as_array()?;
    Some(Role {
        id: text_in(&it["id"])?,
        name: text_in(&it["name"])?,
        description: text_in(&it["description"]).unwrap_or_default(),
        is_administrator: may.iter().any(|it| it == "manage/space"),
    })
}

fn read_has_role(it: &Value) -> Option<HasRole> {
    let who = &it["principal"];
    Some(HasRole {
        who: Member::from_parts(
            who["principalType"].as_str()?,
            text_in(&who["principalId"])?,
        )?,
        role: text_in(&it["roleId"])?,
        is_someone: true,
    })
}

fn read_old(it: &Value) -> Option<OldPermission> {
    let who = &it["principal"];
    Some(OldPermission {
        who: Member::from_parts(who["type"].as_str()?, text_in(&who["id"])?)?,
        what: text_in(&it["operation"]["key"])?,
        about: text_in(&it["operation"]["targetType"])?,
    })
}

fn mark_someone(client: &Client, all: &mut [HasRole]) -> Result<(), ApiError> {
    let person = |it: &HasRole| match &it.who {
        Member::One(Principal::Person(id)) => Some(id.clone()),
        _ => None,
    };
    let ids: Vec<String> = all.iter().filter_map(person).collect();
    let mut someone = HashSet::new();
    for ids in ids.chunks(250) {
        let mut answer = client.post(&format!("{V2}/users-bulk"), &json!({"accountIds": ids}))?;
        let found = list(&mut answer, "results")?;
        let found = found
            .iter()
            .filter(|it| it["accountType"] == "atlassian" && it["accountStatus"] == "active");
        someone.extend(found.filter_map(|it| text_in(&it["accountId"])));
    }
    for it in all {
        it.is_someone = person(it).is_none_or(|id| someone.contains(&id));
    }
    Ok(())
}

/// Address and body that give someone this role, or take away the one they have.
pub(crate) fn assign(space: u64, who: &Member, role: Option<&str>) -> (String, Value) {
    let (kind, id) = who.parts();
    let mut one = json!({"principal": {"principalType": kind, "principalId": id}});
    if let Some(role) = role {
        one["roleId"] = role.into();
    }
    let path = format!("{V2}/spaces/{space}/role-assignments");
    (path, json!([one]))
}
