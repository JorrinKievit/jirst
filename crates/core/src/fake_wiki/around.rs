//! Everything around a page: labels, likes, stars, watching, status, tasks, properties, and who
//! may see and change it. Restrictions come from the documentation, because the test site is free.

use chrono::{DateTime, TimeZone, Utc};
use serde_json::{Value, json};

use super::{
    Answer, Ask, FakeWiki, Plan, State,
    pages::{Content, body, id_in, included},
    person, time,
};

#[derive(Clone)]
pub(super) struct Around {
    /// Id, prefix and name.
    pub labels: Vec<(u64, String, String)>,
    properties: Vec<Property>,
    likes: Vec<String>,
    pub stars: Vec<(String, DateTime<Utc>)>,
    pub watchers: Vec<String>,
    /// `OPEN`, `EDIT_RESTRICTED` or `VIEW_RESTRICTED`.
    pub state: &'static str,
    state_set: (String, DateTime<Utc>),
    pub permissions: Vec<Permission>,
    /// The id of its level.
    level: Option<String>,
}

#[derive(Clone)]
struct Property {
    id: u64,
    key: String,
    value: Value,
    number: usize,
    at: DateTime<Utc>,
    by: String,
}

#[derive(Clone, PartialEq)]
pub(super) struct Permission {
    /// `read` or `update`.
    operation: String,
    /// `user` or `group`, and which.
    who: (String, String),
    at: DateTime<Utc>,
    by: String,
}

pub(super) struct Task {
    pub page: u64,
    local: String,
    doc: Value,
    assigned: Option<String>,
    due: Option<DateTime<Utc>>,
    by: String,
    at: DateTime<Utc>,
    done: Option<(String, DateTime<Utc>)>,
}

/// What a list of tasks can be asked for.
pub(super) const TASK_FILTERS: [&str; 14] = [
    "status",
    "task-id",
    "space-id",
    "page-id",
    "blogpost-id",
    "created-by",
    "assigned-to",
    "completed-by",
    "created-at-from",
    "created-at-to",
    "due-at-from",
    "due-at-to",
    "completed-at-from",
    "completed-at-to",
];

/// The levels of a site that has classification, with the first one as the default.
const LEVELS: [(&str, &str); 2] = [("level-1", "Public"), ("level-2", "Secret")];

/// What Confluence refuses in a label.
pub(super) const NOT_IN_LABELS: &str = "!#&()*,.:;<>?@[]^";

/// What one can do with a page, in the order of the test site.
const OPERATIONS: [(&str, &str); 16] = [
    ("read", ""),
    ("update", ""),
    ("delete", ""),
    ("clear_permissions", ""),
    ("view_analytics", ""),
    ("set_reaction", ""),
    ("view_reaction", ""),
    ("create_public_link", ""),
    ("create", "database"),
    ("create", "folder"),
    ("create", "attachment"),
    ("create", "slide"),
    ("create", "comment"),
    ("create", "page"),
    ("create", "embed"),
    ("create", "whiteboard"),
];

impl Around {
    pub fn new(who: &str, now: DateTime<Utc>) -> Around {
        Around {
            labels: Vec::new(),
            properties: Vec::new(),
            likes: Vec::new(),
            stars: Vec::new(),
            watchers: vec![who.into()],
            state: "OPEN",
            state_set: (who.into(), now),
            // Also when it is open to all.
            permissions: vec![Permission {
                operation: "update".into(),
                who: ("user".into(), who.into()),
                at: now,
                by: who.into(),
            }],
            level: None,
        }
    }

    fn may_edit(&self, who: &str) -> bool {
        let is_own = |it: &Permission| it.operation == "update" && it.who.1 == who;
        self.state == "OPEN" || self.permissions.iter().any(is_own)
    }

    fn property(&self, key: &str) -> Option<&Property> {
        self.properties.iter().find(|it| it.key == key)
    }

    fn set_property(&mut self, id: u64, key: &str, value: Value, who: &str, at: DateTime<Utc>) {
        let number = self.property(key).map_or(1, |it| it.number + 1);
        let id = self.property(key).map_or(id, |it| it.id);
        self.properties.retain(|it| it.key != key);
        self.properties.push(Property {
            id,
            key: key.into(),
            value,
            number,
            at,
            by: who.into(),
        });
    }

    /// Adds what one part of `expand` asks for.
    pub fn expand(&self, id: u64, it: &Content, part: &str, who: &str, answer: &mut Value) {
        let empty = |all: Vec<Value>| {
            let size = all.len();
            json!({"results": all, "start": 0, "limit": 200, "size": size})
        };
        let parts: Vec<_> = part.split('.').collect();
        match parts.as_slice() {
            ["metadata", "labels"] => {
                let mut labels = empty(self.labels.iter().map(old_label).collect());
                let next = format!("/rest/api/content/{id}/label?next=true&limit=200&start=200");
                labels["_links"] = json!({"next": next});
                answer["metadata"]["labels"] = labels;
            }
            ["metadata", "properties", key] => {
                let key = key.replace('_', "-");
                let all = &mut answer["metadata"]["properties"];
                all["_links"] = json!({});
                if let Some(it) = self.property(&key) {
                    all[&key] = json!({"id": it.id.to_string(), "key": key, "value": it.value,
                        "version": {"when": time(it.at), "message": "", "number": it.number,
                            "minorEdit": false}, "_links": {}});
                }
            }
            ["metadata", "likes", rest @ ..] => {
                answer["metadata"]["likes"] = old_likes(&self.likes, who, rest == ["users"]);
            }
            ["metadata", "currentuser", "favourited"] => {
                if let Some((_, at)) = self.stars.iter().find(|(it, _)| it == who) {
                    answer["metadata"]["currentuser"]["favourited"] =
                        json!({"isFavourite": true, "favouritedDate": time(*at)});
                }
            }
            ["metadata", "currentuser", "lastcontributed"] => {
                if let Some(one) = it.versions.iter().rev().find(|it| it.by == who) {
                    answer["metadata"]["currentuser"]["lastcontributed"] =
                        json!({"status": "current", "when": time(one.at)});
                }
            }
            [
                "restrictions",
                operation @ ("read" | "update"),
                "restrictions",
                kind,
            ] => {
                let is_on = match *operation {
                    "read" => self.state == "VIEW_RESTRICTED",
                    _ => self.state != "OPEN",
                };
                let all = self.permissions.iter().filter(|it| {
                    is_on && it.who.0 == *kind && (*operation == "read" || it.operation == "update")
                });
                let all = all.map(|it| match *kind {
                    "user" => user(&it.who.1),
                    _ => json!({"type": "group", "id": it.who.1, "name": it.who.1}),
                });
                answer["restrictions"]["_links"] = json!({});
                let one = &mut answer["restrictions"][*operation];
                one["operation"] = json!(operation);
                one["_links"] = json!({});
                one["restrictions"][*kind] = empty(all.collect());
            }
            _ => panic!("the fake can't expand this yet: {part}"),
        }
    }
}

fn old_label((id, prefix, name): &(u64, String, String)) -> Value {
    json!({"prefix": prefix, "name": name, "id": id.to_string(), "label": name})
}

/// Likes as the old API gives them.
pub(super) fn old_likes(all: &[String], who: &str, with_users: bool) -> Value {
    let own = all.iter().any(|it| it == who);
    let mut likes = json!({"count": all.len(), "summary": "", "currentUser": own});
    if with_users {
        likes["users"] = all.iter().map(|it| user(it)).collect();
    }
    likes
}

/// Someone as the old API gives them.
/// Ids with their names.
pub const GROUPS: [(&str, &str); 3] = [
    ("g-1", "people"),
    ("g-2", "nobody"),
    (HIDDEN_GROUP, "secret people"),
];
/// Nobody may see who is in it.
pub const HIDDEN_GROUP: &str = "g-3";

fn app() -> Value {
    json!({"accountId": super::APP, "accountType": "app", "accountStatus": "active",
        "displayName": "Chat", "email": "", "timeZone": null})
}

fn user(account: &str) -> Value {
    let (_, name, email) = person(account);
    json!({"type": "known", "accountId": account, "accountType": "atlassian", "email": email,
        "publicName": name, "displayName": name, "timeZone": "Europe/Amsterdam",
        "isExternalCollaborator": false, "isGuest": false, "locale": "en",
        "accountStatus": "active", "profilePicture": {"path": format!("/wiki/aa-avatar/{account}"),
            "width": 48, "height": 48, "isDefault": false}, "_links": {}})
}

fn property_json(it: &Property) -> Value {
    json!({"id": it.id.to_string(), "key": it.key, "value": it.value,
        "version": {"number": it.number, "message": "", "minorEdit": false, "authorId": it.by,
            "createdAt": time(it.at)}})
}

impl FakeWiki {
    pub fn view(&self, page: u64) {
        let mut state = self.state();
        let one = (self.account.to_string(), state.now);
        state.views.entry(page).or_default().push(one);
    }

    pub fn label(&self, page: u64, name: &str) {
        let line = format!("POST /wiki/rest/api/content/{page}/label");
        let (status, answer) = self.send(&line, json!([{"prefix": "global", "name": name}]));
        assert_eq!(status, 200, "{answer}");
    }

    /// Only this person sees it from now on, or can change it, when there is a paid plan.
    pub fn restrict(&self, page: u64, state: &str) {
        let line = format!("PUT /wiki/api/v2/pages/{page}/restriction-state");
        let (status, answer) = self.send(&line, json!({"state": state}));
        assert_eq!(status, 200, "{answer}");
    }
}

impl State {
    /// People and groups.
    fn directory(&self, ask: &Ask, path: &[&str]) -> Option<Answer> {
        let group = |it: &(&str, &str)| json!({"id": it.0, "name": it.1, "type": "group"});
        let everyone = || super::PEOPLE.iter().map(|it| user(it.0)).chain([app()]);
        let all: Vec<Value> = match path {
            ["v1", "search", "user"] => {
                let cql = ask.get("cql").unwrap();
                let words = cql.strip_prefix("user.fullname ~ ").map(str::to_lowercase);
                assert!(words.is_some() || cql == "type = user", "{cql}");
                let words = words.unwrap_or_default();
                let words = words.trim_matches('"');
                let fits = |it: &Value| {
                    let name = it["displayName"].as_str().unwrap().to_lowercase();
                    words.split_whitespace().all(|word| name.contains(word))
                };
                let found = everyone().filter(fits);
                // It doesn't say whether someone can sign in.
                let found = found.map(|mut it| {
                    it.as_object_mut().unwrap().remove("accountStatus");
                    json!({"user": it, "title": it["displayName"], "entityType": "user"})
                });
                found.collect()
            }
            ["v1", "group"] => GROUPS.iter().map(group).collect(),
            ["v1", "group", "picker"] => {
                let typed = ask.get("query").unwrap().to_lowercase();
                let found = GROUPS.iter().filter(|it| it.1.contains(&typed));
                found.map(group).collect()
            }
            ["v1", "group", "by-id"] => {
                let found = GROUPS.iter().find(|it| Some(it.0) == ask.get("id"));
                return Some(found.map_or_else(|| ask.not_found(), |it| (200, group(it))));
            }
            ["v1", "group", HIDDEN_GROUP, "membersByGroupId"] => {
                return Some(ask.refusal(403, "User not permitted to view group"));
            }
            // One that isn't there has nobody in it.
            ["v1", "group", id, "membersByGroupId"] => match *id == GROUPS[0].0 {
                true => everyone().collect(),
                false => Vec::new(),
            },
            ["v1", "user", "memberof"] => match self.is_person(ask.get("accountId").unwrap()) {
                true => vec![group(&GROUPS[0])],
                false => return Some(ask.not_found()),
            },
            _ => return None,
        };
        Some(self.old_list(ask, all, 25))
    }

    pub(super) fn is_person(&self, account: &str) -> bool {
        super::PEOPLE.iter().any(|it| it.0 == account)
    }

    /// Also when something above it is only for some.
    pub(super) fn can_see(&self, id: u64, who: &str) -> bool {
        let up = std::iter::successors(Some(id), |id| self.contents.get(id)?.parent);
        let hides = |it: &Around| {
            it.state == "VIEW_RESTRICTED" && !it.permissions.iter().any(|it| it.who.1 == who)
        };
        let mut up = up.filter_map(|id| self.contents.get(&id));
        let space = self.contents.get(&id).map(|it| it.space);
        !space.is_some_and(|it| self.has_left(it, who))
            && !up.any(|it| hides(&it.around))
            && self.is_allowed(id, who, "read")
    }

    pub(super) fn has_left(&self, space: u64, who: &str) -> bool {
        self.left.iter().any(|it| it.0 == who && it.1 == space)
    }

    pub(super) fn is_administrator(&self, space: u64, who: &str) -> bool {
        self.spaces.get(&space).is_some_and(|it| it.owner == who)
    }

    pub(super) fn is_allowed(&self, id: u64, who: &str, operation: &str) -> bool {
        let first = operation.split(' ').next().unwrap();
        let is_same = |it: &str| it == operation || it == first;
        let is_edit = matches!(
            operation,
            "update" | "delete" | "archive" | "create attachment"
        );
        let content = self.contents.get(&id);
        !self
            .forbidden
            .iter()
            .any(|(account, it)| account == who && is_same(it))
            && (!is_edit || content.is_none_or(|it| it.around.may_edit(who)))
    }

    /// What this person may do with it.
    pub(super) fn may(&self, id: u64, who: &str) -> Vec<Value> {
        let own = self.contents[&id].kind;
        let all = OPERATIONS.iter().filter(|(operation, target)| {
            self.is_allowed(id, who, format!("{operation} {target}").trim_end())
        });
        all.map(|(operation, target)| {
            let target = if target.is_empty() { own } else { target };
            json!({"operation": operation, "targetType": target})
        })
        .collect()
    }

    /// The answer to someone who can't do this, or can't see what it is about.
    pub(super) fn refused(&self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        let number = |text: &str| text.parse::<u64>().ok();
        let subject = match path.as_slice() {
            ["v2", "footer-comments" | "inline-comments", id, ..] => {
                self.comments.get(&number(id)?).map(|it| it.page)
            }
            ["v2", "attachments", id, ..] => self
                .files
                .get(&number(id.strip_prefix("att")?)?)
                .map(|it| it.page),
            ["v2", "tasks", id] => self.tasks.get(&number(id)?).map(|it| it.page),
            ["v2", "spaces", ..] => None,
            // A like can be of a comment.
            ["v1", "relation" | "user", .., id] => {
                let id = number(id)?;
                Some(self.comments.get(&id).map_or(id, |it| it.page))
            }
            // Its number says nothing about content.
            ["v1", "template", ..] => None,
            ["v2" | "v1", _, id, ..] => number(id),
            ["v2", _] if method == "POST" => {
                let parent = self.page_of_reply(&ask.body);
                let space = || self.spaces.get(&id_in(&ask.body["spaceId"])?);
                let parent = parent.or_else(|| super::lists::parent_in(&ask.body));
                parent.or_else(|| Some(space()?.home))
            }
            _ => None,
        }?;
        if self.contents.contains_key(&subject) && !self.can_see(subject, ask.who()) {
            return Some(ask.not_found());
        }
        let need = match (method, path.as_slice()) {
            ("GET", _) | (_, ["v1", "user", ..]) => return None,
            // One's own, or the page's owner cleans up. The fake lets everyone.
            ("PUT" | "DELETE", ["v2", "footer-comments" | "inline-comments", ..]) => return None,
            (
                "DELETE",
                [
                    "v2",
                    "pages" | "blogposts" | "folders" | "whiteboards" | "databases" | "embeds",
                    _,
                ],
            ) => "delete",
            ("POST", ["v2", "footer-comments" | "inline-comments"]) => "create comment",
            ("POST", ["v2", kind]) => &format!("create {}", kind.strip_suffix('s').unwrap()),
            (_, ["v1", "content", _, "child", "attachment", ..]) => "create attachment",
            ("POST", ["v1", "content", _, .., "copy"]) => "create page",
            (_, ["v1", "relation", "like", ..]) => "set_reaction",
            (_, ["v1", "relation", ..]) => return None,
            _ => "update",
        };
        if self.is_allowed(subject, ask.who(), need) {
            return None;
        }
        // By the documentation. The new API doesn't tell it from something that isn't there.
        Some(match ask.is_new() {
            true => ask.not_found(),
            false => ask.refusal(403, "The user does not have permission to do this"),
        })
    }

    /// What one page has with it, for each `include-` in the request.
    pub(super) fn add_around(&self, ask: &Ask, id: u64, page: &mut Value) {
        let it = &self.contents[&id];
        let around = &it.around;
        let is_starred = around.stars.iter().any(|(it, _)| it == ask.who());
        if ask.is("include-favorited-by-current-user-status") {
            page["isFavoritedByCurrentUser"] = json!(is_starred);
        }
        if ask.is("include-labels") {
            page["labels"] = included(self.labels(id, ask.who()));
        }
        if ask.is("include-likes") {
            let likes = around.likes.iter().take(self.named_likers);
            let likes = likes.map(|it| json!({"accountId": it}));
            page["likes"] = included(likes.collect());
            page["likes"]["meta"]["count"] = json!(around.likes.len());
        }
        if ask.is("include-operations") {
            page["operations"] = included(self.may(id, ask.who()));
        }
        if ask.is("include-properties") {
            page["properties"] = included(around.properties.iter().map(property_json).collect());
        }
        if ask.is("include-direct-children") {
            page["directChildren"] = included(self.children_json(id, ask.who()));
        }
        if ask.is("include-collaborators") {
            let mut all: Vec<_> = it.versions.iter().map(|it| &it.by).collect();
            all.sort();
            all.dedup();
            page["collaborators"] = all
                .iter()
                .map(|it| json!({"accountId": it}))
                .collect::<Vec<_>>()
                .into();
        }
    }

    /// A star is a label too, which only its owner sees.
    fn labels(&self, id: u64, who: &str) -> Vec<Value> {
        let around = &self.contents[&id].around;
        let own = around.stars.iter().filter(|(it, _)| it == who);
        let own = own.map(|_| json!({"prefix": "my", "name": "favourite", "id": "1"}));
        let all = around.labels.iter().map(
            |(id, prefix, name)| json!({"prefix": prefix, "name": name, "id": id.to_string()}),
        );
        all.chain(own).collect()
    }

    pub(super) fn around(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        if let [
            "v1",
            "relation",
            name,
            "from",
            "user",
            "current",
            "to",
            kind,
            target,
        ] = path.as_slice()
        {
            return self.relation(ask, name, kind, target);
        }
        if let ["v1", "user", "watch", kind, target] = path.as_slice() {
            return self.watching(ask, kind, target);
        }
        if let ("GET", ["v1", "analytics", "content", id, what]) = (method, path.as_slice()) {
            return Some(self.count_views(ask, id, what));
        }
        if let ("GET", ["v1", "space", key, "watch"]) = (method, path.as_slice()) {
            let Some(space) = self.spaces.values().find(|it| it.key == *key) else {
                return Some(ask.not_found());
            };
            let all = space.watchers.iter();
            let all =
                all.map(|it| json!({"type": "space-watch", "watcher": user(it), "spaceKey": key}));
            return Some(self.old_list(ask, all.collect(), 200));
        }
        if let ("GET", ["v2", "classification-levels"]) = (method, path.as_slice()) {
            let all = LEVELS.iter().filter(|_| self.plan == Plan::Paid);
            return Some((200, all.map(level).collect()));
        }
        if let ["v2", "tasks", rest @ ..] = path.as_slice() {
            return self.tasks(ask, rest);
        }
        if let ("POST", ["v2", "users-bulk"]) = (method, path.as_slice()) {
            let ids = ask.body["accountIds"].as_array().unwrap().iter();
            let ids = ids
                .filter_map(Value::as_str)
                .filter(|it| self.is_person(it));
            let mut all: Vec<_> = ids.map(user).collect();
            let has_app = |it: &Value| *it == super::APP;
            if ask.body["accountIds"]
                .as_array()
                .unwrap()
                .iter()
                .any(has_app)
            {
                all.push(app());
            }
            return Some((200, json!({"results": all})));
        }
        if method == "GET"
            && let Some(answer) = self.directory(ask, &path)
        {
            return Some(answer);
        }
        let (_, id, rest) = match path.as_slice() {
            [version, _, id, rest @ ..] => (version, id.parse::<u64>().ok()?, rest),
            _ => return None,
        };
        let now = self.now;
        let who = ask.who();
        let Some(around) = self.contents.get(&id).map(|it| it.around.clone()) else {
            return match path.as_slice() {
                ["v2", _, _, "likes", rest] => self.likes_of_comment(ask, id, rest),
                _ => Some(ask.not_found()),
            };
        };
        Some(match (method, rest) {
            ("GET", ["labels"]) => self.listed(ask, self.labels(id, who)),
            ("POST", ["label"]) => {
                let names = ask.body.as_array()?.iter();
                let is_wrong = |it: &Value| {
                    let name = it["name"].as_str().unwrap();
                    name.contains(|it| NOT_IN_LABELS.contains(it))
                };
                if names.clone().any(is_wrong) {
                    return Some(ask.bad("Could not add labels to content"));
                }
                // A space makes two of one.
                let names = names.flat_map(|it| it["name"].as_str().unwrap().split_whitespace());
                for name in names.map(str::to_lowercase) {
                    let label = (self.new_id(), "global".to_string(), name);
                    let all = &mut self.content_mut(id).around.labels;
                    if !all.iter().any(|it| it.2 == label.2) {
                        all.push(label);
                    }
                }
                let all = self.contents[&id].around.labels.iter().map(old_label);
                let all: Vec<_> = all.collect();
                let size = all.len();
                (
                    200,
                    json!({"results": all, "start": 0, "limit": 200, "size": size}),
                )
            }
            ("DELETE", ["label", ..]) => {
                let name = ask.get("name").or(rest.get(1).copied()).unwrap_or_default();
                let name = percent(name);
                if !around.labels.iter().any(|it| it.2 == name) {
                    return Some(ask.missing(&format!("No label found with name: {name}")));
                }
                self.content_mut(id).around.labels.retain(|it| it.2 != name);
                (204, Value::Null)
            }
            ("GET", ["likes", rest]) => likes(self, ask, &around.likes, rest)?,
            ("GET", ["operations"]) => (200, json!({"operations": self.may(id, who)})),
            ("GET", ["notification", "child-created"]) => {
                let all = around.watchers.iter().map(|it| {
                    json!({"type": "content-watch", "watcher": user(it),
                        "contentId": id.to_string()})
                });
                self.old_list(ask, all.collect(), 200)
            }
            (_, ["state"]) => return self.page_status(ask, id),
            (_, ["properties", rest @ ..]) => return self.properties(ask, id, rest),
            (_, ["classification-level", rest @ ..]) => {
                if self.plan == Plan::Free {
                    return Some(ask.refusal(404, "Feature is disabled"));
                }
                match (method, rest) {
                    ("GET", []) => {
                        let mut all = LEVELS.iter();
                        let wanted = around.level.as_deref().unwrap_or(LEVELS[0].0);
                        (200, level(all.find(|it| it.0 == wanted)?))
                    }
                    ("PUT", []) => {
                        let wanted = ask.body["id"].as_str().map(String::from);
                        self.content_mut(id).around.level = wanted;
                        (204, Value::Null)
                    }
                    ("POST", ["reset"]) => {
                        self.content_mut(id).around.level = None;
                        (204, Value::Null)
                    }
                    _ => return None,
                }
            }
            (_, ["restriction-state" | "permissions"]) => {
                return self.restrictions(ask, id, rest[0], around, now);
            }
            _ => return None,
        })
    }

    fn likes_of_comment(&self, ask: &Ask, id: u64, rest: &str) -> Option<Answer> {
        likes(self, ask, &self.comments.get(&id)?.likes, rest)
    }

    fn count_views(&self, ask: &Ask, id: &str, what: &str) -> Answer {
        let id: u64 = id.parse().unwrap();
        if !self.contents.contains_key(&id) || !self.can_see(id, ask.who()) {
            return ask.missing(&format!("No content found with id : {id}"));
        }
        let from = match ask.get("fromDate").map(DateTime::parse_from_rfc3339) {
            Some(Err(_)) => return ask.bad("Invalid value at 'fromDate'"),
            Some(Ok(from)) => from.to_utc(),
            None => DateTime::<Utc>::MIN_UTC,
        };
        let all = self.views.get(&id).into_iter().flatten();
        let all: Vec<_> = all.filter(|it| it.1 >= from).map(|it| &it.0).collect();
        let count = match what {
            "views" => all.len(),
            _ => all.iter().collect::<std::collections::HashSet<_>>().len(),
        };
        (200, json!({"id": id, "count": count}))
    }

    fn relation(&mut self, ask: &Ask, name: &str, kind: &str, target: &str) -> Option<Answer> {
        let (now, who) = (self.now, ask.who().to_string());
        let is_on = match &*ask.method {
            "PUT" => true,
            "DELETE" => false,
            _ => return None,
        };
        let mut shown = json!({"title": target});
        match (name, kind) {
            ("favourite", "space") => {
                let mut all = self.spaces.values_mut();
                let Some(space) = all.find(|it| it.key == target) else {
                    return Some(ask.not_found());
                };
                set(&mut space.stars, who.clone(), is_on);
            }
            ("like", "content") if self.comments.contains_key(&target.parse().ok()?) => {
                let comment = self.comments.get_mut(&target.parse().ok()?)?;
                set(&mut comment.likes, who.clone(), is_on);
            }
            ("like" | "favourite", "content") => {
                let id = target.parse().ok()?;
                if self
                    .contents
                    .get(&id)
                    .is_none_or(|it| it.status != "current")
                {
                    return Some(ask.missing("Could not find content with status current"));
                }
                let around = &mut self.content_mut(id).around;
                match name {
                    "like" => set(&mut around.likes, who.clone(), is_on),
                    _ => {
                        around.stars.retain(|(it, _)| *it != who);
                        around.stars.extend(is_on.then(|| (who.clone(), now)));
                    }
                }
                shown = self.old_json(id, &self.contents[&id], &Ask::new("GET", "/"));
            }
            _ => return None,
        }
        Some(match is_on {
            true => (
                200,
                json!({"name": name, "source": user(&who), "target": shown,
                "_links": {"base": self.base()}}),
            ),
            false => (204, Value::Null),
        })
    }

    fn watching(&mut self, ask: &Ask, kind: &str, target: &str) -> Option<Answer> {
        let who = ask.get("accountId").unwrap_or(ask.who()).to_string();
        let space = match kind {
            "content" => target
                .parse()
                .ok()
                .and_then(|it| self.contents.get(&it))
                .map(|it| it.space),
            "space" => {
                let mut all = self.spaces.iter();
                all.find(|(_, it)| it.key == target).map(|it| *it.0)
            }
            _ => None,
        };
        // For someone else.
        if who != ask.who() && !space.is_some_and(|it| self.is_administrator(it, ask.who())) {
            return Some(ask.refusal(403, "Only an administrator can do this"));
        }
        if !self.is_person(&who) {
            return Some(ask.missing("No user found with accountId"));
        }
        let all = match kind {
            "label" => {
                let mut labels = self.contents.values().flat_map(|it| &it.around.labels);
                if !labels.any(|it| it.2 == percent(target)) {
                    return Some(ask.refusal(403, "Requested label doesn't exist"));
                }
                self.label_watchers.entry(percent(target)).or_default()
            }
            "content" => {
                let id = target
                    .parse()
                    .ok()
                    .filter(|it| self.contents.contains_key(it));
                let Some(id) = id else {
                    return Some(ask.not_found());
                };
                &mut self.content_mut(id).around.watchers
            }
            "space" => {
                &mut self
                    .spaces
                    .values_mut()
                    .find(|it| it.key == target)?
                    .watchers
            }
            _ => return None,
        };
        Some(match &*ask.method {
            "GET" => (200, json!({"watching": all.contains(&who)})),
            method => {
                set(all, who, method == "POST");
                (204, Value::Null)
            }
        })
    }

    /// Such as "In progress". It makes a version of the page.
    fn page_status(&mut self, ask: &Ask, id: u64) -> Option<Answer> {
        let now = self.now;
        let is_draft = self.contents[&id].status == "draft";
        // The first publish doesn't take the one of the draft along.
        let key = match ask.get("status") {
            Some("draft") => "content-state-draft",
            _ if is_draft && ask.method != "GET" => return Some(ask.not_found()),
            _ => "content-state-published",
        };
        let value = |state: &State| -> Option<Value> {
            let it = state.contents[&id].around.property(key)?;
            serde_json::from_str(it.value.as_str()?).ok()
        };
        let old = value(self).map_or(Value::Null, |it| it["contentState"].clone());
        match &*ask.method {
            "GET" => {}
            "PUT" | "DELETE" => {
                let name = ask.body["name"].as_str().unwrap_or_default();
                if name.chars().count() > 20 {
                    return Some(ask.bad("Name must be between no more than 20 characters."));
                }
                let new = self.new_id();
                let state = match &*ask.method {
                    "PUT" => json!({"id": new, "color": ask.body["color"],
                        "restrictionLevel": "NONE", "name": name}),
                    _ => Value::Null,
                };
                let is_same = ["name", "color"].iter().all(|it| old[it] == state[it]);
                let content = self.content_mut(id);
                if !is_same && key == "content-state-published" {
                    content.again(ask.who(), now);
                }
                if !is_same {
                    let value = json!({"contentState": state, "version": content.versions.len(),
                        "isSpaceState": false, "isNewState": true, "setterAAID": ask.who()});
                    let value = value.to_string().into();
                    content.around.set_property(new, key, value, ask.who(), now);
                }
            }
            _ => return None,
        }
        let Some(it) = self.contents[&id].around.property(key) else {
            return Some((200, json!({})));
        };
        let state = &value(self)?["contentState"];
        if state.is_null() {
            return Some((200, json!({"lastUpdated": time(it.at)})));
        }
        let state = json!({"id": state["id"], "name": state["name"], "color": state["color"]});
        Some((
            200,
            json!({"contentState": state, "lastUpdated": time(it.at)}),
        ))
    }

    fn properties(&mut self, ask: &Ask, id: u64, rest: &[&str]) -> Option<Answer> {
        let (now, who) = (self.now, ask.who());
        let key = ask.body["key"].as_str().unwrap_or_default();
        let all = &self.contents[&id].around.properties;
        if rest.is_empty() {
            if ask.method == "GET" {
                let all = all
                    .iter()
                    .filter(|it| ask.get("key").is_none_or(|key| it.key == key));
                return Some(self.listed(ask, all.map(property_json).collect()));
            }
            if all.iter().any(|it| it.key == key) {
                let why = format!("A property with key {key} already exists");
                return Some(ask.refusal(409, &why));
            }
            let new = self.new_id();
            let around = &mut self.content_mut(id).around;
            around.set_property(new, key, ask.body["value"].clone(), who, now);
            let mut answer = property_json(around.property(key)?);
            if key.ends_with("-published") {
                // One of Confluence's own. The list has its real id.
                answer["id"] = json!(format!("{key}{id}"));
                answer["version"]["createdAt"] = Value::Null;
                answer["version"]["message"] = Value::Null;
                answer["version"]["authorId"] = json!("");
            }
            return Some((200, answer));
        }
        let Ok(number) = rest[0].parse::<u64>() else {
            let why = format!(
                "Provided value {{{}}} for 'property-id' is not the correct type. Expected type is long.",
                rest[0]
            );
            let (status, mut answer) = ask.refusal(400, &why);
            answer["errors"][0]["code"] = json!("INVALID_REQUEST_PARAMETER");
            return Some((status, answer));
        };
        let Some(it) = all.iter().find(|it| it.id == number).cloned() else {
            return Some(ask.not_found());
        };
        Some(match &*ask.method {
            "GET" => (200, property_json(&it)),
            "PUT" if ask.body["version"]["number"] != it.number + 1 => {
                let why = format!(
                    "You're trying to edit an outdated version of that ContentProperty. Latest \
                     version is {}",
                    it.number
                );
                ask.refusal(409, &why)
            }
            "PUT" => {
                let around = &mut self.content_mut(id).around;
                around.set_property(number, &it.key, ask.body["value"].clone(), who, now);
                (200, property_json(around.property(&it.key)?))
            }
            "DELETE" => {
                self.content_mut(id)
                    .around
                    .properties
                    .retain(|it| it.id != number);
                (204, Value::Null)
            }
            _ => return None,
        })
    }

    fn restrictions(
        &mut self,
        ask: &Ask,
        id: u64,
        what: &str,
        mut around: Around,
        now: DateTime<Utc>,
    ) -> Option<Answer> {
        if ask.method != "GET" && self.plan == Plan::Free {
            let why =
                "User must have permissions to update restrictions on the content for contentId: ";
            return Some(ask.refusal(404, &format!("{why}{id}")));
        }
        let given = |around: &mut Around, first: &str| {
            for group in ask.body["permissions"].as_array().into_iter().flatten() {
                for who in group["principals"].as_array().into_iter().flatten() {
                    let who = [&who["principalType"], &who["principalId"]];
                    let [kind, account] = who.map(|it| it.as_str().unwrap().to_string());
                    let operation = group["operation"].as_str().unwrap();
                    if operation != first {
                        continue;
                    }
                    // One of the two each, so the new one takes the old one away.
                    let who = (kind, account);
                    around.permissions.retain(|it| it.who != who);
                    around.permissions.push(Permission {
                        operation: operation.into(),
                        who,
                        at: now,
                        by: ask.who().into(),
                    });
                }
            }
        };
        match (&*ask.method, what) {
            ("GET", _) => {}
            ("PUT", "restriction-state") => {
                let states = ["OPEN", "EDIT_RESTRICTED", "VIEW_RESTRICTED"];
                let state = states.into_iter().find(|it| ask.body["state"] == *it);
                let Some(state) = state else {
                    return Some(ask.refusal(400, "Invalid state"));
                };
                around.state = state;
                around.state_set = (ask.who().into(), now);
            }
            ("PUT" | "POST", _) => {
                if ask.method == "PUT" {
                    around.permissions.clear();
                }
                // `update` last, because it wins within one request.
                given(&mut around, "read");
                given(&mut around, "update");
            }
            ("DELETE", _) => {
                let filters = ["principal-type", "principal-id", "operation"].map(|it| ask.get(it));
                if let [Some(_), None, _] | [None, Some(_), _] | [None, None, Some(_)] = filters {
                    return Some(ask.refusal(400, "Unsupported filter combination"));
                }
                around.permissions.retain(|it| {
                    let own = [&it.who.0, &it.who.1, &it.operation];
                    let mut pairs = filters.iter().zip(own);
                    !pairs.all(|(filter, own)| filter.is_none_or(|it| it == own))
                });
            }
            _ => return None,
        }
        let could = self.contents[&id].around.may_edit(ask.who());
        if could && !around.may_edit(ask.who()) && !ask.is("allow-self-lockout") {
            let why = "This change would remove your own edit access to this content. Set \
                       'allow-self-lockout=true' to override.";
            return Some(ask.refusal(400, why));
        }
        if ask.method != "GET" {
            self.content_mut(id).around = around.clone();
        }
        if ask.method == "DELETE" {
            return Some((204, Value::Null));
        }
        if what == "restriction-state" {
            let mut answer = json!({"state": around.state});
            if around.state != "OPEN" {
                answer["createdAt"] = time(around.state_set.1);
                answer["createdBy"] = json!(around.state_set.0);
                answer["createdByAaid"] = json!(around.state_set.0);
            }
            return Some((200, answer));
        }
        let all = around.permissions.iter();
        let all = all.filter(|it| {
            ask.method != "GET" || {
                let own = [&it.operation, &it.who.0, &it.who.1];
                let names = ["operation", "principal-type", "principal-id"];
                let mut pairs = names.iter().zip(own);
                pairs.all(|(name, own)| ask.get(name).is_none_or(|it| it == own))
            }
        });
        let all = all.map(|it| {
            json!({"operation": it.operation, "createdAt": time(it.at), "createdBy": it.by,
                "createdByAaid": it.by,
                "principal": {"principalType": it.who.0, "principalId": it.who.1}})
        });
        Some(self.listed(ask, all.collect()))
    }

    /// Keeps the list of tasks the same as what is in the text.
    pub(super) fn find_tasks(&mut self, page: u64) {
        let content = &self.contents[&page];
        if content.status == "draft" {
            return;
        }
        let last = content.last().clone();
        let mut found = Vec::new();
        items(&last.doc, &mut found);
        let is_there = |it: &Task| found.iter().any(|one| one["attrs"]["localId"] == *it.local);
        self.tasks.retain(|_, it| it.page != page || is_there(it));
        for one in found {
            let local = one["attrs"]["localId"].as_str().unwrap_or_default();
            let mut known = self.tasks.iter();
            let known = known.find(|(_, it)| it.page == page && it.local == local);
            let id = known.map(|(id, _)| *id).unwrap_or_else(|| self.new_id());
            let pieces = one["content"].as_array().cloned().unwrap_or_default();
            let of_kind = |kind: &str| pieces.iter().find(|it| it["type"] == kind);
            let due = of_kind("date").and_then(|it| {
                let at = it["attrs"]["timestamp"].as_str()?.parse().ok()?;
                let day = DateTime::from_timestamp_millis(at)?.date_naive();
                // Midnight where the account is.
                let zone = chrono_tz::Europe::Amsterdam;
                let start = zone.from_local_datetime(&day.and_hms_opt(0, 0, 0)?);
                Some(start.earliest()?.to_utc())
            });
            let is_done = one["attrs"]["state"] == "DONE";
            let old = self.tasks.get(&id);
            let done = old.and_then(|it| it.done.clone());
            let task = Task {
                page,
                local: local.into(),
                assigned: of_kind("mention")
                    .and_then(|it| Some(it["attrs"]["id"].as_str()?.to_string())),
                doc: json!({"type": "doc", "version": 1,
                    "content": [{"type": "paragraph", "content": pieces}]}),
                due,
                by: old.map_or_else(|| last.by.clone(), |it| it.by.clone()),
                at: old.map_or(last.at, |it| it.at),
                done: is_done.then(|| done.unwrap_or_else(|| (last.by.clone(), last.at))),
            };
            self.tasks.insert(id, task);
        }
    }

    fn task_json(&self, id: u64, ask: &Ask) -> Value {
        let it = &self.tasks[&id];
        let page = &self.contents[&it.page];
        let name = if page.kind == "page" {
            "pageId"
        } else {
            "blogPostId"
        };
        json!({
            "id": id.to_string(), "localId": it.local, name: it.page.to_string(),
            "spaceId": page.space.to_string(),
            "status": if it.done.is_some() { "complete" } else { "incomplete" },
            "assignedTo": it.assigned, "dueAt": it.due.map(time), "createdBy": it.by,
            "createdAt": time(it.at), "updatedAt": null, "body": body(ask, &it.doc),
            "completedBy": it.done.as_ref().map(|it| &it.0),
            "completedAt": it.done.as_ref().map(|it| time(it.1)),
        })
    }

    fn tasks(&mut self, ask: &Ask, rest: &[&str]) -> Option<Answer> {
        let Some(id) = rest.first() else {
            let all = self.tasks.iter().filter(|(id, it)| {
                let page = &self.contents[&it.page];
                let fits = |name: &str, value: &str| {
                    ask.get(name).is_none() || ask.all(name).any(|it| it == value)
                };
                let status = if it.done.is_some() {
                    "complete"
                } else {
                    "incomplete"
                };
                // In milliseconds, both ends included.
                let within = |name: &str, at: Option<DateTime<Utc>>| {
                    let end =
                        |end| Some(ask.get(&format!("{name}-{end}"))?.parse::<i64>().unwrap());
                    let (from, to) = (end("from"), end("to"));
                    let at = at.map(|it| it.timestamp_millis());
                    from.is_none_or(|from| at.is_some_and(|at| at >= from))
                        && to.is_none_or(|to| at.is_some_and(|at| at <= to))
                };
                fits("status", status)
                    && fits("task-id", &id.to_string())
                    && fits("page-id", &it.page.to_string())
                    && fits("blogpost-id", &it.page.to_string())
                    && fits("space-id", &page.space.to_string())
                    && fits("assigned-to", it.assigned.as_deref().unwrap_or_default())
                    && fits("created-by", &it.by)
                    && fits("completed-by", it.done.as_ref().map_or("", |it| &it.0))
                    && within("created-at", Some(it.at))
                    && within("due-at", it.due)
                    && within("completed-at", it.done.as_ref().map(|it| it.1))
                    && page.status == "current"
                    && self.can_see(it.page, ask.who())
            });
            let all = all.map(|(id, it)| (it.at, it.at, *id));
            return Some(self.listed_by(ask, all, |id| self.task_json(id, ask)));
        };
        let id = id.parse().ok().filter(|it| self.tasks.contains_key(it));
        let Some(id) = id else {
            return Some(ask.not_found());
        };
        if ask.method == "PUT" {
            let state = match ask.body["status"].as_str() {
                Some("complete") => "DONE",
                Some("incomplete") => "TODO",
                _ => return Some(ask.refusal(400, "Invalid status")),
            };
            let (page, local) = (self.tasks[&id].page, self.tasks[&id].local.clone());
            let last = self.contents[&page].last().clone();
            let mut doc = last.doc;
            tick(&mut doc, &local, state);
            if !self.add_version(page, ask.who(), &last.title, doc, "") {
                // Ticking it again makes one too.
                let now = self.now;
                self.content_mut(page).again(ask.who(), now);
            }
        }
        let mut answer = self.task_json(id, ask);
        if ask.get("body-format").is_none() {
            answer["body"] = Value::Null;
        }
        Some((200, answer))
    }
}

fn level((id, name): &(&str, &str)) -> Value {
    json!({"id": id, "status": "PUBLISHED", "order": 1, "name": name, "description": "",
        "guideline": "", "color": "RED"})
}

pub(super) fn level_json(id: &str) -> Value {
    level(LEVELS.iter().find(|it| it.0 == id).unwrap())
}

fn likes(state: &State, ask: &Ask, all: &[String], rest: &str) -> Option<Answer> {
    Some(match rest {
        "count" => (200, json!({"count": all.len()})),
        "users" => state.listed(ask, all.iter().map(|it| json!({"accountId": it})).collect()),
        _ => return None,
    })
}

fn set(all: &mut Vec<String>, who: String, is_on: bool) {
    all.retain(|it| *it != who);
    all.extend(is_on.then_some(who));
}

/// A name in an address, as it was.
fn percent(name: &str) -> String {
    let query = format!("name={}", name.replace('+', "%2B"));
    let mut pairs = url::form_urlencoded::parse(query.as_bytes());
    pairs.next().unwrap().1.into_owned()
}

fn items(one: &Value, found: &mut Vec<Value>) {
    if matches!(one["type"].as_str(), Some("taskItem" | "blockTaskItem")) {
        found.push(one.clone());
    }
    let inner = one["content"].as_array().into_iter().flatten();
    inner.for_each(|it| items(it, found));
}

fn tick(one: &mut Value, local: &str, state: &str) {
    if matches!(one["type"].as_str(), Some("taskItem" | "blockTaskItem"))
        && one["attrs"]["localId"] == local
    {
        one["attrs"]["state"] = json!(state);
    }
    let inner = one.get_mut("content").and_then(Value::as_array_mut);
    inner
        .into_iter()
        .flatten()
        .for_each(|it| tick(it, local, state));
}
