//! Folders and the others in the tree, what is below what, moving, copying and archiving.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    Answer, Ask, FakeWiki, Plan, State,
    pages::{Content, doc, id_in, included, version},
    time,
};

impl FakeWiki {
    /// In a space, or below what has this id.
    pub fn folder(&self, under: u64, title: &str) -> u64 {
        self.add("folder", under, title, doc(&[]))
    }
}

fn kind_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "folders" => "folder",
        "whiteboards" => "whiteboard",
        "databases" => "database",
        "embeds" => "embed",
        _ => return None,
    })
}

impl State {
    /// Those directly below it, in order.
    pub(super) fn children(&self, id: u64) -> Vec<u64> {
        let all = self.contents.iter();
        let all = all.filter(|(_, it)| it.parent == Some(id) && it.status == "current");
        let mut all: Vec<_> = all.map(|(id, it)| (it.position, *id)).collect();
        all.sort();
        all.into_iter().map(|(_, id)| id).collect()
    }

    /// Whether something is this, or below it.
    pub(super) fn is_below(&self, id: u64, top: u64) -> bool {
        let mut up = std::iter::successors(Some(id), |id| self.contents.get(id)?.parent);
        up.any(|it| it == top)
    }

    pub(super) fn children_json(&self, id: u64, who: &str) -> Vec<Value> {
        let all = self.children(id).into_iter();
        let all = all.filter(|id| self.can_see(*id, who)).map(|id| {
            let it = &self.contents[&id];
            json!({"id": id.to_string(), "status": it.status, "title": it.title(),
                "childPosition": it.position, "type": it.kind})
        });
        all.collect()
    }

    /// Something that isn't a page.
    fn other_json(&self, id: u64) -> Value {
        let it = &self.contents[&id];
        let parent = it.parent.filter(|_| it.status != "trashed");
        let mut answer = json!({
            "id": id.to_string(), "type": it.kind, "title": it.title(), "status": it.status,
            "parentId": parent.map(|it| it.to_string()), "position": it.position,
            "authorId": it.author, "ownerId": it.owner,
            // Unlike a page.
            "createdAt": it.created.timestamp_millis(),
            "version": version(it.versions.len(), it.last()), "spaceId": it.space.to_string(),
            "_links": {"webui": it.address(id, &self.spaces[&it.space]), "base": self.base()},
        });
        if let Some(parent) = parent {
            answer["parentType"] = json!(self.kind(parent));
        }
        if let Some(url) = &it.url {
            answer["embedUrl"] = json!(url);
        }
        answer
    }

    pub(super) fn tree(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        Some(match (method, path.as_slice()) {
            ("POST", ["v2", name]) => self.make_other(ask, kind_of(name)?),
            (
                "GET",
                [
                    "v2",
                    "databases",
                    id,
                    part @ ("entries" | "fields" | "views"),
                ],
            ) => {
                // Until someone opened it in a browser. `answer_with` is for after that.
                let why = match *part {
                    "entries" => format!(
                        "No database with id \"{id}\" exists, or you do not have permission to view it."
                    ),
                    _ => "The requested database was not found.".into(),
                };
                let (status, mut answer) = ask.refusal(404, "Database not found");
                answer["errors"][0]["code"] = json!("DATABASE_NOT_FOUND");
                answer["errors"][0]["detail"] = json!(why);
                (status, answer)
            }
            (_, ["v2", name, id]) if kind_of(name).is_some() => {
                let id = id.parse().ok();
                let is_it = |id: &u64| {
                    self.contents
                        .get(id)
                        .is_some_and(|it| Some(it.kind) == kind_of(name))
                };
                let Some(id) = id.filter(is_it) else {
                    return Some(ask.not_found());
                };
                match method {
                    "GET" => {
                        let mut answer = self.other_json(id);
                        if ask.is("include-operations") {
                            answer["operations"] = included(self.may(id, ask.who()));
                        }
                        (200, answer)
                    }
                    "DELETE" if self.contents[&id].status != "current" => {
                        let why = format!(
                            "No content found with id : {id} and status [current, archived]"
                        );
                        ask.refusal(404, &why)
                    }
                    "DELETE" => {
                        self.trash(id);
                        (204, Value::Null)
                    }
                    _ => return None,
                }
            }
            (
                "GET",
                [
                    "v2",
                    _,
                    id,
                    part @ ("direct-children" | "descendants" | "ancestors"),
                ],
            ) => {
                let id = id.parse().ok().filter(|it| self.contents.contains_key(it));
                let Some(id) = id else {
                    return Some(ask.not_found());
                };
                let all = match *part {
                    "direct-children" => self.children_json(id, ask.who()),
                    "ancestors" => {
                        let parent = self.contents[&id].parent;
                        let up = std::iter::successors(parent, |it| self.contents.get(it)?.parent);
                        let up = up.map(|id| json!({"id": id.to_string(), "type": self.kind(id)}));
                        let mut up: Vec<_> = up.collect();
                        up.reverse();
                        up
                    }
                    _ => {
                        let depth = ask.get("depth").map_or(2, |it| it.parse().unwrap());
                        if depth > 5 {
                            return Some(ask.refusal(400, "depth is at most 5"));
                        }
                        self.descendants(id, depth, ask.who())
                    }
                };
                self.listed(ask, all)
            }
            ("PUT", ["v1", "content", id, "move", place, target]) => {
                self.move_to(ask, id.parse().ok()?, place, target.parse().ok()?)
            }
            ("POST", ["v1", "content", id, "copy"]) => self.copy(ask, id.parse().ok()?),
            ("POST", ["v1", "content", id, "pagehierarchy", "copy"]) => {
                self.copy_tree(ask, id.parse().ok()?)
            }
            ("POST", ["v1", "content", "archive"]) => self.archive(ask),
            ("GET", ["v1", "longtask"]) => {
                // The newest first.
                let mut all: Vec<_> = self.long_tasks.values().cloned().collect();
                all.sort_by_key(|it| std::cmp::Reverse(it["at"].as_i64()));
                self.old_list(ask, all, 100)
            }
            ("GET", ["v1", "longtask", id]) => {
                let Some(task) = self.long_tasks.get_mut(*id) else {
                    return Some(ask.not_found());
                };
                // It is still busy when someone looks for the first time.
                let answer = task.clone();
                task["finished"] = json!(true);
                task["successful"] = json!(true);
                task["percentageComplete"] = json!(100);
                self.task_is_done(id);
                (200, answer)
            }
            _ => return None,
        })
    }

    fn make_other(&mut self, ask: &Ask, kind: &'static str) -> Answer {
        let space = id_in(&ask.body["spaceId"]).filter(|it| self.spaces.contains_key(it));
        let Some(space) = space else {
            return ask.not_found();
        };
        let title = ask.body["title"].as_str().unwrap_or_default();
        if kind == "folder" && self.has_title(space, kind, title, 0) {
            return ask.refusal(400, "A folder exists with the same title in this space");
        }
        let home = self.spaces[&space].home;
        let parent = id_in(&ask.body["parentId"]).unwrap_or(home);
        if !self.can_be_parent(parent, ask.who()) {
            return ask.not_found();
        }
        let mut content = self.content(kind, space, Some(parent), ask.who(), title, doc(&[]));
        content.url = ask.body["embedUrl"].as_str().map(String::from);
        let id = self.new_id();
        self.contents.insert(id, Arc::new(content));
        (200, self.other_json(id))
    }

    /// In the order of the tree, each followed by what is below it.
    fn descendants(&self, top: u64, most: usize, who: &str) -> Vec<Value> {
        let mut all = Vec::new();
        let mut next = vec![(top, 0)];
        while let Some((id, depth)) = next.pop() {
            let it = &self.contents[&id];
            if depth > 0 {
                let parent = it.parent.map(|it| it.to_string());
                all.push(json!({"id": id.to_string(), "status": it.status,
                    "title": it.title(), "parentId": parent, "depth": depth,
                    "childPosition": it.position, "type": it.kind,
                    "lastModified": time(it.last().at)}));
            }
            if depth < most {
                let below = self.children(id).into_iter().rev();
                let below = below.filter(|it| self.can_see(*it, who));
                next.extend(below.map(|it| (it, depth + 1)));
            }
        }
        all
    }

    fn move_to(&mut self, ask: &Ask, id: u64, place: &str, target: u64) -> Answer {
        let is_there = |id: &u64| {
            let it = self.contents.get(id);
            it.is_some_and(|it| it.status == "current")
        };
        // A draft can move too, but not one of a blog post.
        let is_draft = |it: &Content| it.status == "draft" && it.kind == "page";
        if !is_there(&id) && !self.contents.get(&id).is_some_and(|it| is_draft(it)) {
            return ask.missing("The source content provided does not exist.");
        }
        if !is_there(&target) || !self.can_see(target, ask.who()) {
            return ask.missing("The target content provided does not exist.");
        }
        let parent = match place {
            "append" => Some(target),
            _ => self.contents[&target].parent,
        };
        let is_loop = parent.is_some_and(|it| self.is_below(it, id)) || target == id;
        if is_loop {
            return ask.bad("Cannot move the content here as it creates a parent-child loop.");
        }
        let mut order = parent.map_or_else(|| vec![target], |it| self.children(it));
        order.retain(|it| *it != id);
        let at = order.iter().position(|it| *it == target);
        order.insert(
            match place {
                "before" => at.unwrap(),
                "after" => at.unwrap() + 1,
                "append" => order.len(),
                _ => return ask.bad(&format!("Unknown position {place}")),
            },
            id,
        );
        let space = self.contents[&target].space;
        let moved = self.contents.keys().copied();
        let moved: Vec<u64> = moved.filter(|it| self.is_below(*it, id)).collect();
        let taken = moved.iter().map(|it| &self.contents[it]);
        let taken = taken.filter(|it| it.space != space && it.status == "current");
        let taken = taken.filter(|it| self.has_title(space, it.kind, it.title(), 0));
        let taken: Vec<_> = taken.map(|it| it.title()).collect();
        if !taken.is_empty() {
            let (names, key) = (taken.join(", "), &self.spaces[&space].key);
            return ask.bad(&format!(
                "A content with the name(s) {names} already exist(s) in the space {key} pages. You \
                 must rename the content title before moving it."
            ));
        }
        for below in self.contents.keys().copied().collect::<Vec<_>>() {
            if self.contents[&below].space != space && self.is_below(below, id) {
                self.content_mut(below).space = space;
            }
        }
        self.content_mut(id).parent = parent;
        for (at, one) in order.into_iter().enumerate() {
            self.content_mut(one).position = (at as i64 + 1) * 1000;
        }
        (200, json!({"pageId": id.to_string()}))
    }

    /// Makes another one. A page has no version, comment or like of the first.
    fn copy_to(&mut self, id: u64, parent: Option<u64>, space: u64, title: &str, ask: &Ask) -> u64 {
        let who = ask.who();
        let old = self.contents[&id].clone();
        let doc = old.last().doc.clone();
        let mut content = self.content(old.kind, space, parent, who, title, doc);
        content.live = old.live;
        content.url = old.url.clone();
        if ask.body["copyLabels"] == true {
            content.around.labels = old.around.labels.clone();
        }
        if ask.body["copyPermissions"] == true {
            content.around.state = old.around.state;
            content.around.permissions = old.around.permissions.clone();
        }
        let new = self.new_id();
        self.contents.insert(new, Arc::new(content));
        self.find_tasks(new);
        new
    }

    fn copy(&mut self, ask: &Ask, id: u64) -> Answer {
        let place = &ask.body["destination"];
        let target = place["value"].as_str().unwrap_or_default();
        let parent = match place["type"].as_str() {
            Some("parent_page" | "parent_content") => target.parse().ok(),
            Some("space") => {
                let mut all = self.spaces.values();
                all.find(|it| it.key == target).map(|it| it.home)
            }
            other => panic!("the fake can't copy to this yet: {other:?}"),
        };
        // Also when one of them is in the trash.
        let known = |it: &u64| self.contents.contains_key(it) && self.can_see(*it, ask.who());
        let Some(parent) = parent.filter(|it| known(it) && known(&id)) else {
            return ask.not_found();
        };
        if self.contents[&id].kind == "blogpost" {
            return ask.missing("Source hierarchical not found");
        }
        if !self.contents[&id].is_page() {
            let (status, mut answer) = ask.bad("");
            answer["message"] = json!(
                "com.atlassian.confluence.api.service.exceptions.\
                contenttypes.ContentTypeNotSupportedException: source content type is not supported"
            );
            return (status, answer);
        }
        let space = self.contents[&parent].space;
        let wanted = ask.body["pageTitle"]
            .as_str()
            .unwrap_or(self.contents[&id].title());
        let mut title = wanted.to_string();
        let mut number = 2;
        while self.has_title(space, "page", &title, 0) {
            title = format!("{wanted} ({number})");
            number += 1;
        }
        let new = self.copy_to(id, Some(parent), space, &title, ask);
        (200, self.old_json(new, &self.contents[&new], ask))
    }

    fn copy_tree(&mut self, ask: &Ask, id: u64) -> Answer {
        let parent = id_in(&ask.body["destinationPageId"]).unwrap_or_default();
        for it in [id, parent] {
            if !self.can_be_parent(it, ask.who()) {
                let why = format!("No content found with id : {it} and status [current, archived]");
                return ask.missing(&why);
            }
        }
        let space = self.contents[&parent].space;
        let how = &ask.body["titleOptions"];
        let named = |title: &str| {
            let text = |name: &str| how[name].as_str().unwrap_or_default();
            let title = match text("search") {
                "" => title.into(),
                search => title.replace(search, text("replace")),
            };
            format!("{}{title}", text("prefix"))
        };
        // From top to bottom, each with the place of its parent in this list.
        let mut all = vec![(id, None)];
        let mut at = 0;
        while at < all.len() && ask.body["copyDescendants"] != false {
            let below = self.children(all[at].0).into_iter();
            let below = below.filter(|it| self.can_see(*it, ask.who()));
            all.extend(below.map(|it| (it, Some(at))));
            at += 1;
        }
        let titles: Vec<_> = all
            .iter()
            .map(|(id, _)| named(self.contents[id].title()))
            .collect();
        if titles.iter().any(|it| self.has_title(space, "page", it, 0)) {
            let why = "The copied content tree has conflicting titles. Please specify a title \
                       prefix to avoid conflict.";
            let (status, mut answer) = ask.bad(why);
            answer["data"] = json!({"authorized": true, "valid": false, "successful": false,
                "errors": [{"message": {"translation": why, "args": []}}]});
            return (status, answer);
        }
        let mut made: Vec<u64> = Vec::new();
        for ((old, up), title) in all.iter().zip(&titles) {
            let parent = up.map_or(parent, |at| made[at]);
            made.push(self.copy_to(*old, Some(parent), space, title, ask));
        }
        let more = json!({"destinationId": made[0].to_string(),
            "totalPageNeedToCopy": made.len()});
        self.long_task("STATUS_COPIED_PAGES", "BulkPageCopyTaskRunner", more)
    }

    pub(super) fn long_task(&mut self, status: &str, runner: &str, more: Value) -> Answer {
        let id = self.new_id().to_string();
        let runner = format!("com.atlassian.confluence.api.impl.service.longtasks.{runner}");
        let task = json!({"id": id, "name": {"key": runner, "args": []}, "elapsedTime": 1,
            "percentageComplete": 0, "successful": false, "finished": false, "messages": [],
            "status": status, "errors": [], "additionalDetails": more, "at": self.last_id,
            "_links": {"base": self.base()}});
        self.long_tasks.insert(id.clone(), task);
        let status = format!("/rest/api/longtask/{id}");
        (202, json!({"id": id, "links": {"status": status}}))
    }

    /// By the documentation, because a free site can't.
    fn archive(&mut self, ask: &Ask) -> Answer {
        if self.plan == Plan::Free {
            return ask.bad("This tenant is not entitled to archiving.");
        }
        let pages = ask.body["pages"].as_array().into_iter().flatten();
        let ids: Option<Vec<u64>> = pages.map(|it| id_in(&it["id"])).collect();
        let ids = ids.unwrap_or_default();
        let is_current = |id: &u64| {
            let it = self.contents.get(id);
            it.is_some_and(|it| it.kind == "page" && it.status == "current")
        };
        if ids.is_empty() || ids.len() > 300 || !ids.iter().all(is_current) {
            return ask.bad("Each id has to be of a page that isn't archived, at most 300");
        }
        if ids.iter().any(|id| !self.can_see(*id, ask.who())) {
            return ask.missing("No content found");
        }
        if ids
            .iter()
            .any(|id| !self.is_allowed(*id, ask.who(), "archive"))
        {
            return ask.refusal(403, "The user does not have permission to do this");
        }
        for id in ids {
            self.leave(id, "archived");
        }
        self.long_task("STATUS_ARCHIVED_PAGES", "BulkArchiveTaskRunner", json!({}))
    }
}
