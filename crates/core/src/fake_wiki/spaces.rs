//! Making, changing and deleting spaces, and who has which role. The test site is free and refuses
//! to change roles, themes and classification, so what those do comes from the documentation.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    Answer, Ask, FakeWiki, Plan, State,
    pages::{Space, doc, id_in},
};

pub const ADMINISTRATOR: &str = "role-administrator";
pub const MEMBER: &str = "role-member";
/// Every space has one that can do everything.
pub const APP: &str = "app:chat";

const KEY_TAKEN: &str = "A space already exists with the provided key. Space keys must be unique.";

/// Kind, id and role.
pub(super) type HasRole = (String, String, String);

pub(super) fn first_roles(who: &str, private: bool) -> Vec<HasRole> {
    let everyone = [
        ("ACCESS_CLASS", "all-licensed-users", MEMBER),
        ("ACCESS_CLASS", "all-product-admins", ADMINISTRATOR),
    ];
    let own = [("USER", APP, ADMINISTRATOR), ("USER", who, ADMINISTRATOR)];
    let all = own
        .into_iter()
        .chain(everyone.into_iter().filter(|_| !private));
    all.map(|(kind, id, role)| (kind.into(), id.into(), role.into()))
        .collect()
}

impl FakeWiki {
    /// The site has the permissions from before there were roles.
    pub fn old_permissions(&self) {
        self.state().role_mode = "PRE_ROLES";
    }

    /// The site is changing over, and has both.
    pub fn roles_transition(&self) {
        self.state().role_mode = "ROLES_TRANSITION";
    }

    /// Confluence is done with deleting spaces.
    pub fn finish_deleting(&self) {
        let mut state = self.state();
        for (_, space) in std::mem::take(&mut state.deleting) {
            state.space_is_gone(space);
        }
    }
}

/// What the old API gives for something that is wrong.
fn wrong(ask: &Ask, status: u16, why: &str) -> Answer {
    let (status, mut answer) = ask.refusal(status, why);
    answer["data"] = json!({"authorized": status != 403, "valid": false, "successful": false,
        "errors": [{"message": {"translation": why, "args": []}}]});
    (status, answer)
}

impl State {
    pub(super) fn add_space(&mut self, who: &str, key: &str, name: &str, private: bool) -> u64 {
        let (id, home) = (self.new_id(), self.new_id());
        let space = Space {
            key: key.into(),
            name: name.into(),
            description: String::new(),
            home,
            created: self.now,
            owner: who.into(),
            stars: Vec::new(),
            watchers: Vec::new(),
            archived: false,
            categories: Vec::new(),
            roles: first_roles(who, private),
            theme: None,
            level: None,
        };
        self.spaces.insert(id, space);
        let title = format!("{name} Home");
        let content = self.content("page", id, None, who, &title, doc(&[]));
        self.contents.insert(home, Arc::new(content));
        id
    }

    fn space_is_gone(&mut self, id: u64) {
        self.spaces.remove(&id);
        let inside = self.contents.iter().filter(|(_, it)| it.space == id);
        for page in inside.map(|(id, _)| *id).collect::<Vec<_>>() {
            self.forget(page);
        }
    }

    /// Someone asked for this task, and then it is done.
    pub(super) fn task_is_done(&mut self, task: &str) {
        let done = self.deleting.extract_if(.., |it| it.0 == task);
        for (_, space) in done.collect::<Vec<_>>() {
            self.space_is_gone(space);
        }
    }

    fn make_space(&mut self, ask: &Ask, private: bool) -> Result<u64, Answer> {
        let text = |name: &str| ask.body[name].as_str().unwrap_or_default().to_string();
        let (key, name) = (text("key"), text("name"));
        let refuse = |why: &str| match ask.is_new() {
            true => ask.refusal(400, why),
            false => wrong(ask, 400, why),
        };
        if !self.is_allowed(0, ask.who(), "create space") {
            return Err(match ask.is_new() {
                true => ask.not_found(),
                false => wrong(ask, 403, "Not permitted to create a space"),
            });
        }
        if key.is_empty() || !key.chars().all(|it| it.is_ascii_alphanumeric()) {
            return Err(refuse(
                "Invalid space key. Space keys may be up to 255 alphanumeric characters.",
            ));
        }
        // Also one that this person can't see.
        if self
            .spaces
            .values()
            .any(|it| it.key.eq_ignore_ascii_case(&key))
        {
            return Err(refuse(KEY_TAKEN));
        }
        let id = self.add_space(ask.who(), &key, &name, private);
        let description = &ask.body["description"];
        let description = [&description["value"], &description["plain"]["value"]];
        let description = description.into_iter().find_map(Value::as_str);
        self.spaces.get_mut(&id).unwrap().description = description.unwrap_or_default().into();
        Ok(id)
    }

    pub(super) fn spaces(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        Some(match (method, path.as_slice()) {
            ("POST", ["v2", "spaces"]) => {
                let private = ask.body["createPrivateSpace"] == true;
                if self.role_mode == "PRE_ROLES" || private && self.plan == Plan::Free {
                    return Some(ask.not_found());
                }
                match self.make_space(ask, private) {
                    Ok(id) => {
                        let mut space = self.space_json(id, ask);
                        let text = &self.spaces[&id].description;
                        space["description"] =
                            json!({"plain": {"representation": "plain", "value": text}});
                        space.as_object_mut().unwrap().remove("spaceOwnerId");
                        space["_links"]["base"] = self.base();
                        (201, space)
                    }
                    Err(answer) => answer,
                }
            }
            ("POST", ["v1", "space"]) => self.made_the_old_way(ask, false),
            ("POST", ["v1", "space", "_private"]) => self.made_the_old_way(ask, true),
            ("GET", ["v2", "space-role-mode"]) => (200, json!({"mode": self.role_mode})),
            ("GET", ["v2", "space-roles"]) => {
                let role = |id: &str, name: &str, may: &[&str]| {
                    json!({"id": id, "type": "SYSTEM", "name": name, "description": "",
                        "spacePermissions": may})
                };
                let all = [
                    role(MEMBER, "Teamgenoot", &["read/space", "write/space"]),
                    role("role-manager", "Manager", &["read/space", "manage/users"]),
                    role(ADMINISTRATOR, "Beheerder", &["read/space", "manage/space"]),
                ];
                self.listed(ask, all.into())
            }
            ("GET", ["v1", "settings", "theme"]) => {
                let all = [json!({"themeKey": "theme:docs", "name": "Documentation"})];
                let all = all.into_iter().filter(|_| self.plan == Plan::Paid);
                self.old_list(ask, all.collect(), 100)
            }
            (_, ["v2", "spaces", id, "role-assignments"]) => {
                let Some(id) = self.seen_space(id.parse().ok(), ask) else {
                    return Some(ask.not_found());
                };
                self.role_assignments(ask, id)
            }
            ("GET", ["v2", "spaces", id, "permissions"]) => {
                let Some(id) = self.seen_space(id.parse().ok(), ask) else {
                    return Some(ask.not_found());
                };
                let owner = &self.spaces[&id].owner;
                let one = |id: &str, kind: &str, who: &str, key: &str, about: &str| {
                    json!({"id": id, "principal": {"type": kind, "id": who},
                        "operation": {"key": key, "targetType": about}})
                };
                let all = vec![
                    one("1", "user", owner, "administer", "space"),
                    one("2", "access-class", "ALL_LICENSED_USERS", "create", "page"),
                ];
                self.listed(ask, all)
            }
            (_, ["v2", "spaces", id, "classification-level", "default"]) => {
                let id = self.seen_space(id.parse().ok(), ask);
                let Some(id) = id.filter(|_| self.plan == Plan::Paid) else {
                    return Some(ask.refusal(404, "Feature is disabled"));
                };
                if method != "GET" && !self.is_administrator(id, ask.who()) {
                    return Some(ask.not_found());
                }
                let level = &mut self.spaces.get_mut(&id).unwrap().level;
                match method {
                    "GET" => match level {
                        Some(id) => (200, super::around::level_json(id)),
                        None => ask.not_found(),
                    },
                    "PUT" => {
                        *level = ask.body["id"].as_str().map(String::from);
                        (204, Value::Null)
                    }
                    _ => match level.take() {
                        Some(_) => (204, Value::Null),
                        None => ask.not_found(),
                    },
                }
            }
            (_, ["v1", "space", key, rest @ ..]) if rest != ["watch"] => {
                let mut all = self.spaces.iter();
                let id = all.find(|(_, it)| it.key == *key).map(|(id, _)| *id);
                return self.old_space(ask, self.seen_space(id, ask), key, rest);
            }
            _ => return None,
        })
    }

    fn seen_space(&self, id: Option<u64>, ask: &Ask) -> Option<u64> {
        id.filter(|id| self.spaces.contains_key(id) && !self.has_left(*id, ask.who()))
    }

    fn made_the_old_way(&mut self, ask: &Ask, private: bool) -> Answer {
        match self.make_space(ask, private) {
            Ok(id) => (200, self.old_space_json(id)),
            Err(answer) => answer,
        }
    }

    fn old_space_json(&self, id: u64) -> Value {
        let it = &self.spaces[&id];
        json!({"id": id, "key": it.key, "alias": it.key, "name": it.name, "type": "global",
            "status": it.status(), "homepage": {"id": it.home.to_string(), "type": "page"},
            "description": {"plain": {"value": it.description, "representation": "plain"}}})
    }

    /// Everything below `space/{key}`.
    fn old_space(
        &mut self,
        ask: &Ask,
        id: Option<u64>,
        key: &str,
        rest: &[&str],
    ) -> Option<Answer> {
        let method = &*ask.method;
        let Some(id) = id else {
            return Some(match (method, rest) {
                ("PUT", []) => wrong(ask, 400, &format!("Unknown space key: {key}")),
                ("DELETE", []) => wrong(ask, 404, "Cannot find space with specified key"),
                _ => ask.missing(&format!("No space found with key : {key}")),
            });
        };
        if method != "GET" && !self.is_administrator(id, ask.who()) {
            return Some(wrong(ask, 403, "Not permitted to do this"));
        }
        let paid = self.plan == Plan::Paid;
        let new_home = id_in(&ask.body["homepage"]["id"]);
        let is_home = new_home.is_none_or(|it| self.contents.contains_key(&it));
        let space = self.spaces.get_mut(&id).unwrap();
        Some(match (method, rest) {
            ("PUT", []) => {
                if !is_home {
                    let why = "Cannot update space homepage to unknown content";
                    return Some(wrong(ask, 400, why));
                }
                if let Some(name) = ask.body["name"].as_str() {
                    if name.is_empty() {
                        let why = "Name is blank. Cannot update space to have no name.";
                        return Some(wrong(ask, 400, why));
                    }
                    space.name = name.into();
                }
                if let Some(text) = ask.body["description"]["plain"]["value"].as_str() {
                    space.description = text.into();
                }
                space.home = new_home.unwrap_or(space.home);
                if let Some(status) = ask.body["status"].as_str() {
                    space.archived = status == "archived";
                }
                (200, self.old_space_json(id))
            }
            ("DELETE", []) => {
                // Asking twice gives the same task.
                if let Some((task, _)) = self.deleting.iter().find(|it| it.1 == id) {
                    let status = format!("/rest/api/longtask/{task}");
                    return Some((202, json!({"id": task, "links": {"status": status}})));
                }
                let (status, answer) = self.long_task("ENQUEUED", "RemoveSpaceAction", json!({}));
                let task = answer["id"].as_str().unwrap().to_string();
                self.deleting.push((task, id));
                (status, answer)
            }
            ("POST", ["label"]) => {
                let mut made = Vec::new();
                for it in ask.body.as_array().unwrap() {
                    let name = it["name"].as_str().unwrap().to_lowercase();
                    assert!(!name.contains(' '), "Confluence makes two of this");
                    if name.contains(|it| super::around::NOT_IN_LABELS.contains(it)) {
                        return Some(
                            ask.bad(&format!("Could not add labels to space with key {key}")),
                        );
                    }
                    made.push(json!({"prefix": it["prefix"], "name": name, "id": "1",
                        "label": name}));
                    if !space.categories.contains(&name) {
                        space.categories.push(name);
                    }
                }
                (200, json!({"size": made.len(), "results": made}))
            }
            ("DELETE", ["label"]) => {
                space.categories.retain(|it| Some(&**it) != ask.get("name"));
                (204, Value::Null)
            }
            ("GET", ["theme"]) => match &space.theme {
                Some(key) => (200, json!({"themeKey": key, "name": "Documentation"})),
                None => ask.missing("Theme for the Space cannot be found"),
            },
            ("PUT", ["theme"]) => {
                let key = ask.body["themeKey"].as_str().unwrap();
                if !paid || key != "theme:docs" {
                    let why = "java.lang.IllegalArgumentException: Invalid module key specified: ";
                    return Some(ask.refusal(400, why));
                }
                space.theme = Some(key.into());
                (200, json!({"themeKey": key}))
            }
            ("DELETE", ["theme"]) => match space.theme.take() {
                Some(_) => (204, Value::Null),
                None => wrong(
                    ask,
                    404,
                    &format!("Space <{key}> does not have a Theme set."),
                ),
            },
            _ => return None,
        })
    }

    fn role_assignments(&mut self, ask: &Ask, id: u64) -> Answer {
        if ask.method == "GET" {
            let all = self.spaces[&id].roles.iter().map(|(kind, who, role)| {
                json!({"roleId": role, "principal": {"principalType": kind, "principalId": who}})
            });
            return self.listed(ask, all.collect());
        }
        // Not a word about the plan.
        if self.plan == Plan::Free
            || self.role_mode == "PRE_ROLES"
            || !self.is_administrator(id, ask.who())
        {
            return ask.not_found();
        }
        let mut roles = self.spaces[&id].roles.clone();
        for it in ask.body.as_array().unwrap() {
            let text = |it: &Value| it.as_str().map(String::from);
            let kind = text(&it["principal"]["principalType"]).unwrap();
            let who = text(&it["principal"]["principalId"]).unwrap();
            roles.retain(|it| (&it.0, &it.1) != (&kind, &who));
            if let Some(role) = text(&it["roleId"]) {
                roles.push((kind, who, role));
            }
        }
        if !roles.iter().any(|it| it.2 == ADMINISTRATOR) {
            return ask.refusal(400, "At least one Admin role assignment must be specified");
        }
        self.spaces.get_mut(&id).unwrap().roles = roles;
        self.role_answer(id)
    }

    fn role_answer(&self, id: u64) -> Answer {
        let all = self.spaces[&id].roles.iter().map(|(kind, who, role)| {
            json!({"roleId": role, "principal": {"principalType": kind, "principalId": who}})
        });
        (200, json!({"results": all.collect::<Vec<_>>()}))
    }
}
