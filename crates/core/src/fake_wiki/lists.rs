//! Lists of pages and spaces, and search.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    Answer, Ask, State,
    comments::plain,
    pages::{Content, Contents, id_in},
    time,
};

/// Where a list goes on. The order moves from the question into the cursor, as in reality.
fn next(ask: &Ask, cursor: &str) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    let old = ask.query.iter();
    let old = old.filter(|(name, _)| name != "cursor" && name != "sort");
    query.extend_pairs(old).append_pair("cursor", cursor);
    let (version, path) = ask.path.split_once('/').unwrap();
    match version {
        "v2" => format!("/wiki/api/v2/{path}?{}", query.finish()),
        _ => format!("/rest/api/{path}?{}", query.finish()),
    }
}

/// When something was made and changed, and its id.
type Times = (DateTime<Utc>, DateTime<Utc>, u64);

/// The order of a list, also when it goes on.
fn sort(ask: &Ask) -> &str {
    let rest = ask.get("cursor").and_then(|it| it.split('~').nth(2));
    rest.or(ask.get("sort"))
        .unwrap_or(match ask.path.ends_with("comments") {
            true => "created-date",
            false => "id",
        })
}

fn limit(ask: &Ask) -> Option<usize> {
    let limit = ask.get("limit").map_or(Some(25), |it| it.parse().ok());
    limit.filter(|it| (1..=250).contains(it))
}

fn wrong_limit(ask: &Ask) -> Answer {
    ask.refusal(400, "Provided value for 'limit' is not between 1 and 250")
}

impl State {
    /// A short list of the new API: 25 in one answer, or `limit` up to 250.
    pub(super) fn listed(&self, ask: &Ask, all: Vec<Value>) -> Answer {
        let Some(limit) = limit(ask) else {
            return wrong_limit(ask);
        };
        let (some, next) = part(ask, all, limit);
        self.new_list(some, next)
    }

    /// What is in a database: 50 in one answer. It goes on by number, so what comes in before that
    /// place makes something come twice.
    pub(super) fn numbered(&self, ask: &Ask, all: Vec<Value>) -> Answer {
        let limit = ask.get("limit").map_or(50, |it| it.parse().unwrap());
        assert!((1..=250).contains(&limit), "INVALID_PAGE_LIMIT");
        let (some, next) = part(ask, all, limit);
        let has_more = next.is_some();
        let (status, mut answer) = self.new_list(some, next);
        answer["meta"] = json!({"pageSize": limit, "hasMore": has_more});
        (status, answer)
    }

    fn new_list(&self, some: Vec<Value>, next: Option<String>) -> Answer {
        let mut links = json!({"base": self.base()});
        if let Some(next) = next {
            links["next"] = json!(next);
        }
        (200, json!({"results": some, "_links": links}))
    }

    /// A list that can change while someone reads it, from when each was made and changed, and its id. It
    /// goes on behind the last one it gave. So nothing comes twice, but what moves to the front of
    /// `-modified-date` meanwhile is left out. Only what goes out is written.
    pub(super) fn listed_by(
        &self,
        ask: &Ask,
        all: impl Iterator<Item = Times>,
        json: impl Fn(u64) -> Value,
    ) -> Answer {
        let Some(limit) = limit(ask) else {
            return wrong_limit(ask);
        };
        let order = sort(ask);
        let key = |(made, at, id): Times| -> (i64, i64) {
            let (made, at) = (made.timestamp_millis(), at.timestamp_millis());
            let id = id as i64;
            match order {
                "id" => (id, 0),
                "-id" => (-id, 0),
                "created-date" => (made, id),
                "-created-date" => (-made, -id),
                "modified-date" => (at, id),
                "-modified-date" => (-at, -id),
                other => panic!("the fake doesn't know this order: {other}"),
            }
        };
        let mut all: Vec<_> = all.map(|it| (key(it), it.2)).collect();
        all.sort();
        if let Some(cursor) = ask.get("cursor") {
            let mut parts = cursor.split('~').map(|it| it.parse().unwrap());
            let last = (parts.next().unwrap(), parts.next().unwrap());
            all.retain(|(key, _)| *key > last);
        }
        let more = all.len() > limit;
        all.truncate(limit);
        let last = all.last().filter(|_| more);
        let next = last.map(|((a, b), _)| next(ask, &format!("{a}~{b}~{order}")));
        self.new_list(all.into_iter().map(|(_, id)| json(id)).collect(), next)
    }

    /// A list of the old API. Whatever it is asked, it gives at most 200.
    pub(super) fn old_list(&self, ask: &Ask, all: Vec<Value>, usual: usize) -> Answer {
        let limit = ask.get("limit").map_or(usual, |it| it.parse().unwrap());
        let limit = limit.min(200);
        let (some, next) = part(ask, all, limit);
        let size = some.len();
        let (status, mut answer) = self.new_list(some, next);
        (answer["start"], answer["limit"], answer["size"]) = (json!(0), json!(limit), json!(size));
        (status, answer)
    }

    pub(super) fn lists(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        if method != "GET" {
            return None;
        }
        Some(match path.as_slice() {
            ["v2", "pages"] => self.list_of(ask, "page", None),
            ["v2", "blogposts"] => self.list_of(ask, "blogpost", None),
            ["v2", "spaces"] => {
                let all = self.spaces.keys().filter(|id| {
                    let space = &self.spaces[id];
                    let fits = |name, value: &str| {
                        let mut all = ask.all(name);
                        ask.get(name).is_none() || all.any(|it| it.eq_ignore_ascii_case(value))
                    };
                    let who = ask.get("favorited-by");
                    !self.has_left(**id, ask.who())
                        && fits("keys", &space.key)
                        && fits("ids", &id.to_string())
                        && fits("type", "global")
                        && fits("status", space.status())
                        && who.is_none_or(|who| space.stars.iter().any(|it| it == who))
                });
                let all: Vec<_> = all.map(|id| self.space_json(*id, ask)).collect();
                self.listed(ask, all)
            }
            ["v2", "spaces", id, rest @ ..] => {
                let id = id.parse().ok().filter(|it| self.spaces.contains_key(it));
                let id = id.filter(|it| !self.has_left(*it, ask.who()));
                let Some(id) = id else {
                    return Some(ask.not_found());
                };
                match rest {
                    [] => {
                        let mut space = self.space_json(id, ask);
                        space["_links"]["base"] = self.base();
                        (200, space)
                    }
                    ["pages"] => self.list_of(ask, "page", Some(id)),
                    ["blogposts"] => self.list_of(ask, "blogpost", Some(id)),
                    _ => return None,
                }
            }
            // For `files.rs`.
            ["v1", "content", "search"]
                if ask
                    .get("cql")
                    .is_some_and(|it| it.starts_with("type=attachment")) =>
            {
                return None;
            }
            ["v1", "content", "search"] if self.asks_comments(ask).is_some() => {
                let all = self.asks_comments(ask)?;
                self.old_list(ask, all, 25)
            }
            ["v1", "content", "search"] => {
                let found = self.find(ask);
                let all = found.iter().map(|(id, it)| self.old_json(*id, it, ask));
                self.old_list(ask, all.collect(), 25)
            }
            ["v1", "search"]
                if ask.get("cql") == Some("watcher = currentUser() and type = space") =>
            {
                let all = self.spaces.values();
                let all = all.filter(|it| it.watchers.iter().any(|it| it == ask.who()));
                let all = all.map(|it| {
                    json!({"space": {"key": it.key, "name": it.name, "type": "global",
                            "status": it.status(), "_links": {}},
                        "title": html(&it.name), "excerpt": "", "entityType": "space",
                        "url": format!("/spaces/{}", it.key), "breadcrumbs": [], "score": 0.0})
                });
                self.old_list(ask, all.collect(), 25)
            }
            ["v1", "search"] => {
                let found = self.find(ask);
                let all = found.iter().map(|(id, it)| {
                    let space = &self.spaces[&it.space];
                    let mut content = self.old_json(*id, it, ask);
                    (content["childTypes"], content["restrictions"]) = (json!({}), json!({}));
                    json!({"content": content, "title": html(it.title()), "excerpt": plain(&it.last().doc),
                        "url": it.address(*id, space), "entityType": "content",
                        "resultGlobalContainer": {"title": space.name,
                            "displayUrl": format!("/spaces/{}", space.key)},
                        "breadcrumbs": [], "iconCssClass": format!("aui-icon content-type-{}", it.kind),
                        "lastModified": time(it.last().at), "score": 0.0})
                });
                let all: Vec<_> = all.collect();
                let total = all.len();
                let (status, mut answer) = self.old_list(ask, all, 25);
                answer["totalSize"] = json!(total);
                answer["cqlQuery"] = json!(ask.get("cql"));
                answer["archivedResultCount"] = json!(0);
                answer["searchDuration"] = json!(1);
                (status, answer)
            }
            _ => return None,
        })
    }

    pub(super) fn space_json(&self, id: u64, ask: &Ask) -> Value {
        let it = &self.spaces[&id];
        let mut space = json!({
            "id": id.to_string(), "key": it.key, "name": it.name, "type": "global",
            "status": it.status(), "homepageId": it.home.to_string(), "authorId": it.owner,
            "spaceOwnerId": it.owner, "createdAt": time(it.created), "icon": null,
            "description": null, "currentActiveAlias": it.key,
            "_links": {"webui": format!("/spaces/{}", it.key)},
        });
        if ask.is("include-operations") && ask.path != "v2/spaces" {
            let mut all = self.may(it.home, ask.who());
            if self.is_administrator(id, ask.who()) {
                all.push(json!({"operation": "administer", "targetType": "space"}));
            }
            space["operations"] = super::pages::included(all);
        }
        if ask.get("description-format").is_some() {
            space["description"] =
                json!({"plain": {"representation": "plain", "value": it.description}});
        }
        if ask.is("include-labels") {
            let all = it.categories.iter();
            let all = all.map(|it| json!({"prefix": "team", "name": it, "id": "1"}));
            space["labels"] = super::pages::included(all.collect());
        }
        space
    }

    fn list_of(&self, ask: &Ask, kind: &str, space: Option<u64>) -> Answer {
        let known = ["archived", "current", "deleted", "trashed"];
        // Only pages can be archived.
        let (known, name) = match kind {
            "blogpost" => (&known[1..], "BlogPost"),
            _ => (&known[..], "Page"),
        };
        if let Some(other) = ask.all("status").find(|it| !known.contains(it)) {
            let why = format!(
                "Provided value {{{other}}} for 'status' is not the correct type. Expected type is \
                 BulkFetchAllowed{name}Status"
            );
            let (status, mut answer) = ask.refusal(400, &why);
            answer["errors"][0]["code"] = json!("INVALID_REQUEST_PARAMETER");
            let known = known.join(", ").to_uppercase();
            answer["errors"][0]["detail"] =
                json!(format!("BulkFetchAllowed{name}Status is one of [{known}]."));
            return (status, answer);
        }
        let ids: Vec<u64> = ask.all("id").filter_map(|it| it.parse().ok()).collect();
        let spaces: Vec<u64> = ask
            .all("space-id")
            .filter_map(|it| it.parse().ok())
            .collect();
        let statuses: Vec<_> = match ask.get("status") {
            // The documentation says that a list without it has both.
            None => vec!["current", "archived"],
            Some(_) => ask.all("status").collect(),
        };
        let all = self.contents.iter().filter(|(id, it)| {
            it.kind == kind
                && statuses.contains(&it.status)
                && (ids.is_empty() || ids.contains(id))
                && space.is_none_or(|space| it.space == space)
                && (spaces.is_empty() || spaces.contains(&it.space))
                && ask
                    .get("title")
                    .is_none_or(|title| it.title().to_lowercase() == title.to_lowercase())
                && ask
                    .get("subtype")
                    .is_none_or(|sub| (sub == "live") == it.live)
                && self.can_see(**id, ask.who())
        });
        let all = all.map(|(id, it)| (it.created, it.last().at, *id));
        self.listed_by(ask, all, |id| self.page_json(id, ask))
    }

    /// The comments that a query finds, when it is about those: of a page, or one by its id.
    fn asks_comments(&self, ask: &Ask) -> Option<Vec<Value>> {
        let cql = ask.get("cql")?;
        let page = cql.strip_prefix("type = comment and container = ");
        let one = cql.strip_prefix("id = ").and_then(|it| it.parse().ok());
        let one = one.filter(|it| self.comments.contains_key(it));
        if page.is_none() && one.is_none() {
            return None;
        }
        let page: Option<u64> = page.and_then(|it| it.parse().ok());
        let all = self.comments.iter().filter(|(id, it)| {
            (one == Some(**id) || page == Some(it.page)) && self.can_see(it.page, ask.who())
        });
        let with_users = ask.get("expand") == Some("metadata.likes.users");
        let all = all.map(|(id, it)| {
            let likes = super::around::old_likes(&it.likes, ask.who(), with_users);
            json!({"id": id.to_string(), "type": "comment", "status": "current",
                "metadata": {"likes": likes}, "_links": {}})
        });
        Some(all.collect())
    }

    /// What a query finds, which is what it saw a while ago.
    fn find(&mut self, ask: &Ask) -> Vec<(u64, std::sync::Arc<Content>)> {
        let from = self.now - self.lag;
        while self.seen.get(1).is_some_and(|(at, _)| *at <= from) {
            self.seen.pop_front();
        }
        let contents: &Contents = self.seen.front().map_or(&self.contents, |(_, it)| it);
        let cql = ask.get("cql").unwrap_or_default();
        let (cql, order) = match cql.to_lowercase().find(" order by ") {
            Some(at) => (&cql[..at], &cql[at + 10..]),
            None => (cql, ""),
        };
        let mut found = Vec::new();
        for (id, it) in contents {
            let with_archived = ask.get("includeArchivedSpaces") == Some("true");
            let mut fits =
                it.status == "current" && (with_archived || !self.spaces[&it.space].archived);
            for one in split_and(cql) {
                fits &= self
                    .matches(one, *id, it, contents, ask.who())
                    .unwrap_or_else(|| panic!("the fake doesn't know this condition: {one}"));
            }
            // Whoever can't see it any more doesn't find it either.
            let is_there = self.contents.contains_key(id);
            if fits && (!is_there || self.can_see(*id, ask.who())) {
                found.push((*id, it.clone()));
            }
        }
        match &*order.to_lowercase() {
            "" => {}
            "lastmodified desc" => found.sort_by_key(|(_, it)| std::cmp::Reverse(it.last().at)),
            other => panic!("the fake doesn't know this order: {other}"),
        }
        found
    }

    /// `None` when the fake can't read it.
    fn matches(
        &self,
        one: &str,
        id: u64,
        it: &Content,
        contents: &Contents,
        who: &str,
    ) -> Option<bool> {
        if let Some(words) = one.trim().strip_prefix("siteSearch ~ ") {
            // Any of them, which is what Confluence does without `AND`.
            let text = format!("{} {}", it.title(), plain(&it.last().doc)).to_lowercase();
            let words = bare(words).to_lowercase();
            return Some(words.split_whitespace().any(|it| text.contains(it)));
        }
        let (name, values) = match one.split_once(" in ") {
            Some((name, values)) => {
                let values = values.trim().strip_prefix('(')?.strip_suffix(')')?;
                (name, values.split(',').map(bare).collect::<Vec<_>>())
            }
            None => {
                let (name, value) = one.split_once('=')?;
                (name, vec![bare(value)])
            }
        };
        let is_me = || (values == ["currentUser()"]).then_some(());
        let has = |value: &str| values.contains(&value);
        let around = &it.around;
        Some(match name.trim() {
            "type" => has(it.kind),
            "id" | "content" => has(&id.to_string()),
            "space" | "space.key" => has(&self.spaces[&it.space].key),
            "title" => has(it.title()),
            "label" => around
                .labels
                .iter()
                .any(|(_, prefix, name)| prefix == "global" && has(name)),
            "parent" => it.parent.is_some_and(|it| has(&it.to_string())),
            "ancestor" => {
                let mut up = std::iter::successors(it.parent, |it| contents.get(it)?.parent);
                up.any(|it| has(&it.to_string()))
            }
            "watcher" => is_me().map(|_| around.watchers.iter().any(|it| it == who))?,
            "favourite" => is_me().map(|_| around.stars.iter().any(|(it, _)| it == who))?,
            "creator" => is_me().map(|_| it.author == who)?,
            _ => return None,
        })
    }

    /// Something in the tree as the old API gives it, with what `expand` asks for.
    pub(super) fn old_json(&self, id: u64, it: &Content, ask: &Ask) -> Value {
        let space = &self.spaces[&it.space];
        let mut answer = json!({"id": id.to_string(), "type": it.kind, "status": it.status,
            "title": it.title(), "_links": {"webui": it.address(id, space)}});
        for part in ask.get("expand").unwrap_or_default().split(',') {
            // Search asks for what is in the content that it found.
            match part.strip_prefix("content.").unwrap_or(part) {
                "" => {}
                "container" => {
                    answer["container"] = json!({"id": it.space, "key": space.key,
                        "name": space.name, "type": "global", "status": "current", "_links": {}});
                }
                "version" => {
                    answer["version"] = json!({"number": it.versions.len(), "minorEdit": false,
                        "message": it.last().message, "when": time(it.last().at),
                        "by": {"accountId": it.last().by}, "_links": {}});
                }
                "ancestors" => {
                    let up = std::iter::successors(it.parent, |it| self.contents.get(it)?.parent);
                    let up = up.filter_map(|id| Some((id, self.contents.get(&id)?)));
                    let mut up: Vec<_> = up
                        .map(|(id, it)| {
                            json!({"id": id.to_string(), "type": it.kind, "status": it.status,
                                "title": it.title(), "_links": {"webui": it.address(id, space)}})
                        })
                        .collect();
                    up.reverse();
                    answer["ancestors"] = json!(up);
                }
                "space" => {
                    answer["space"] = json!({"id": it.space, "key": space.key, "name": space.name,
                        "type": "global", "status": "current", "_links": {}});
                }
                "extensions" => answer["extensions"] = json!({"position": it.position}),
                "history" => answer["history"]["createdDate"] = time(it.created),
                "history.createdBy" => {
                    answer["history"]["createdBy"] = json!({"accountId": it.author});
                }
                "history.ownedBy" => {
                    answer["history"]["ownedBy"] = json!({"accountId": it.owner});
                }
                part => it.around.expand(id, it, part, ask.who(), &mut answer),
            }
        }
        answer
    }
}

fn bare(value: &str) -> &str {
    value.trim().trim_matches('"')
}

/// On " and ", in capitals or not. The fake doesn't know texts with that in them.
fn split_and(cql: &str) -> Vec<&str> {
    let lower = cql.to_ascii_lowercase();
    let mut from = 0;
    let mut all = Vec::new();
    for (at, word) in lower.match_indices(" and ") {
        all.push(&cql[from..at]);
        from = at + word.len();
    }
    all.push(&cql[from..]);
    all
}

fn html(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

/// By place, for what doesn't change while someone reads it.
fn part(ask: &Ask, mut all: Vec<Value>, limit: usize) -> (Vec<Value>, Option<String>) {
    let start = ask
        .get("cursor")
        .map_or(0, |it| it.parse::<usize>().unwrap());
    let mut rest = all.split_off(start.min(all.len()));
    let next = (rest.len() > limit).then(|| next(ask, &(start + limit).to_string()));
    rest.truncate(limit);
    (rest, next)
}

/// The id of what a request makes something below.
pub(super) fn parent_in(body: &Value) -> Option<u64> {
    ["parentId", "pageId", "blogPostId"]
        .iter()
        .find_map(|name| id_in(&body[*name]))
}
