//! Pages and blog posts: making, saving, drafts, versions, the trash.

use std::{collections::BTreeMap, sync::Arc};

use chrono::{DateTime, Datelike, Utc};
use serde_json::{Value, json};

use super::{Answer, Ask, FakeWiki, State, around::Around, saving, time};

/// Cheap to copy, for what search saw earlier.
pub(super) type Contents = BTreeMap<u64, Arc<Content>>;

#[derive(Clone)]
pub(super) struct Space {
    pub key: String,
    pub name: String,
    pub description: String,
    pub home: u64,
    pub created: DateTime<Utc>,
    pub owner: String,
    /// Who starred it, and who watches it.
    pub stars: Vec<String>,
    pub watchers: Vec<String>,
    pub archived: bool,
    /// Its labels with the prefix `team`.
    pub categories: Vec<String>,
    pub roles: Vec<super::spaces::HasRole>,
    pub theme: Option<String>,
    /// The classification of its new pages.
    pub level: Option<String>,
}

impl Space {
    pub fn status(&self) -> &'static str {
        match self.archived {
            true => "archived",
            false => "current",
        }
    }
}

#[derive(Clone)]
pub(super) struct Version {
    pub at: DateTime<Utc>,
    pub by: String,
    pub message: String,
    pub title: String,
    pub doc: Value,
}

/// A page, a blog post, or something else in the tree.
#[derive(Clone)]
pub(super) struct Content {
    pub kind: &'static str,
    pub space: u64,
    pub parent: Option<u64>,
    pub position: i64,
    pub status: &'static str,
    pub author: String,
    pub owner: String,
    pub created: DateTime<Utc>,
    /// The number of a version is its place, from 1.
    pub versions: Vec<Version>,
    /// Title and text of what isn't published.
    pub draft: Option<(String, Value)>,
    pub live: bool,
    /// Of a smart link.
    pub url: Option<String>,
    pub around: Around,
}

impl Content {
    pub fn last(&self) -> &Version {
        self.versions.last().unwrap()
    }

    pub fn title(&self) -> &str {
        &self.last().title
    }

    /// Another version with the same text.
    pub fn again(&mut self, who: &str, now: DateTime<Utc>) {
        let last = self.last().clone();
        self.versions.push(Version {
            at: now,
            by: who.into(),
            message: String::new(),
            ..last
        });
    }

    pub fn is_page(&self) -> bool {
        matches!(self.kind, "page" | "blogpost")
    }

    /// Where it is on the site.
    pub fn address(&self, id: u64, space: &Space) -> String {
        let key = &space.key;
        let title: String = url::form_urlencoded::byte_serialize(self.title().as_bytes()).collect();
        match self.kind {
            _ if self.status == "draft" => {
                format!("/pages/resumedraft.action?draftId={id}&draftShareId=made-up")
            }
            "page" if space.home == id => format!("/spaces/{key}/overview"),
            "page" => format!("/spaces/{key}/pages/{id}/{title}"),
            "blogpost" => {
                let (year, month, day) = (
                    self.created.year(),
                    self.created.month(),
                    self.created.day(),
                );
                format!("/spaces/{key}/blog/{year}/{month:02}/{day:02}/{id}/{title}")
            }
            kind => format!("/spaces/{key}/{kind}/{id}"),
        }
    }
}

pub(super) fn version(number: usize, it: &Version) -> Value {
    json!({"number": number, "message": it.message, "minorEdit": false, "authorId": it.by,
        "createdAt": time(it.at)})
}

/// The text, when the request asks for it.
pub(super) fn body(ask: &Ask, doc: &Value) -> Value {
    match ask.get("body-format") {
        Some(format) => {
            assert_eq!(format, "atlas_doc_format", "the fake only knows ADF");
            json!({format: {"representation": format, "value": doc.to_string()}})
        }
        None => json!({}),
    }
}

/// The text in a request. The fake only takes ADF.
pub(super) fn doc_in(body: &Value) -> Option<Value> {
    let text = match &body["body"]["atlas_doc_format"] {
        Value::Null => &body["body"],
        inner => inner,
    };
    if let Some(format) = text["representation"].as_str() {
        assert_eq!(format, "atlas_doc_format", "the fake only knows ADF");
    }
    serde_json::from_str(text["value"].as_str()?).ok()
}

pub(super) fn id_in(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// A text with these paragraphs.
pub fn doc(paragraphs: &[&str]) -> Value {
    let one = |it: &&str| json!({"type": "paragraph", "content": [{"type": "text", "text": it}]});
    json!({"type": "doc", "version": 1, "content": paragraphs.iter().map(one).collect::<Vec<_>>()})
}

impl FakeWiki {
    /// Gives its id. It has a home page.
    pub fn space(&self, key: &str, name: &str) -> u64 {
        self.state().add_space(self.account, key, name, false)
    }

    pub fn archive(&self, space: u64) {
        self.state().spaces.get_mut(&space).unwrap().archived = true;
    }

    pub fn categorize(&self, space: u64, name: &str) {
        let mut state = self.state();
        let space = state.spaces.get_mut(&space).unwrap();
        space.categories.push(name.into());
    }

    /// A page below the home page of a space, or below what has this id. Two can have one title,
    /// so that many go fast.
    pub fn page(&self, under: u64, title: &str, text: Value) -> u64 {
        self.add("page", under, title, text)
    }

    pub fn blog(&self, space: u64, title: &str, text: Value) -> u64 {
        self.add("blogpost", space, title, text)
    }

    pub(super) fn add(&self, kind: &'static str, under: u64, title: &str, text: Value) -> u64 {
        let mut state = self.state();
        state.now += chrono::Duration::seconds(1);
        let (space, parent) = match state.spaces.get(&under) {
            Some(space) => (under, space.home),
            None => (state.contents[&under].space, under),
        };
        let parent = (kind != "blogpost").then_some(parent);
        // As if it had come in, so that sending it back changes nothing.
        let text = saving::save(&state, text).expect("Confluence doesn't know a node in this text");
        let content = state.content(kind, space, parent, self.account, title, text);
        let id = state.new_id();
        state.contents.insert(id, Arc::new(content));
        state.find_tasks(id);
        state.remember();
        id
    }

    /// The published text, as it is on the site.
    pub fn text(&self, id: u64) -> Value {
        self.state().contents[&id].last().doc.clone()
    }

    /// Publishes a text as this person, whatever the version is.
    pub fn publish(&self, id: u64, text: Value) {
        let (kind, title, number) = {
            let state = self.state();
            let it = &state.contents[&id];
            (it.kind, it.title().to_string(), it.versions.len() + 1)
        };
        let body = json!({"id": id.to_string(), "status": "current", "title": title,
            "version": {"number": number},
            "body": {"representation": "atlas_doc_format", "value": text.to_string()}});
        let (status, answer) = self.send(&format!("PUT /wiki/api/v2/{kind}s/{id}"), body);
        assert_eq!(status, 200, "{answer}");
    }
}

impl State {
    /// A text has a file by its name, so it loses one that gets another name.
    fn body(&self, ask: &Ask, doc: &Value) -> Value {
        let mut doc = doc.clone();
        self.files_now(&mut doc);
        body(ask, &doc)
    }

    pub(super) fn content(
        &self,
        kind: &'static str,
        space: u64,
        parent: Option<u64>,
        who: &str,
        title: &str,
        doc: Value,
    ) -> Content {
        Content {
            kind,
            space,
            parent,
            // After everything that is there, because ids go up.
            position: self.last_id as i64 * 1000,
            status: "current",
            author: who.into(),
            owner: who.into(),
            created: self.now,
            versions: vec![Version {
                at: self.now,
                by: who.into(),
                message: String::new(),
                title: title.into(),
                doc,
            }],
            draft: None,
            live: false,
            url: None,
            around: Around::new(who, self.now),
        }
    }

    pub(super) fn content_mut(&mut self, id: u64) -> &mut Content {
        Arc::make_mut(self.contents.get_mut(&id).unwrap())
    }

    pub(super) fn has_title(&self, space: u64, kind: &str, title: &str, except: u64) -> bool {
        self.contents.iter().any(|(id, it)| {
            *id != except
                && it.space == space
                && it.kind == kind
                && matches!(it.status, "current" | "archived")
                && it.title().to_lowercase() == title.to_lowercase()
        })
    }

    pub(super) fn save(&self, doc: Value) -> Option<Value> {
        let mut doc = saving::save(self, doc)?;
        if let Some(change) = &self.on_save {
            change(&mut doc);
        }
        Some(doc)
    }

    /// Adds a version. Gives whether there was a difference.
    pub(super) fn add_version(
        &mut self,
        id: u64,
        who: &str,
        title: &str,
        doc: Value,
        message: &str,
    ) -> bool {
        let last = self.contents[&id].last();
        if last.title == title && last.doc == doc {
            return false;
        }
        self.add_same_version(id, who, title, doc, message);
        true
    }

    /// Also when nothing is different, as restoring does.
    fn add_same_version(&mut self, id: u64, who: &str, title: &str, doc: Value, message: &str) {
        let now = self.now;
        self.content_mut(id).versions.push(Version {
            at: now,
            by: who.into(),
            message: message.into(),
            title: title.into(),
            doc,
        });
        self.find_tasks(id);
    }

    /// A page as the new API gives it.
    pub(super) fn page_json(&self, id: u64, ask: &Ask) -> Value {
        let it = &self.contents[&id];
        let mut page = json!({
            "id": id.to_string(), "status": it.status, "title": it.title(),
            "spaceId": it.space.to_string(), "authorId": it.author, "createdAt": time(it.created),
            "version": version(it.versions.len(), it.last()), "body": self.body(ask, &it.last().doc),
            "_links": {"webui": it.address(id, &self.spaces[&it.space])},
        });
        if it.kind == "page" {
            let parent = it.parent.filter(|_| it.status != "trashed");
            page["parentId"] = json!(parent.map(|it| it.to_string()));
            page["parentType"] = json!(parent.map(|it| self.kind(it)));
            page["position"] = match it.status {
                "trashed" => Value::Null,
                _ => json!(it.position),
            };
            page["ownerId"] = json!(it.owner);
            page["lastOwnerId"] = Value::Null;
        }
        if it.live {
            page["subtype"] = json!("live");
        }
        page
    }

    /// Of a parent. A page that was copied to the trash keeps its parent when that is gone for good.
    pub(super) fn kind(&self, id: u64) -> &'static str {
        self.contents.get(&id).map_or("page", |it| it.kind)
    }

    /// Whether this person can put something below it.
    pub(super) fn can_be_parent(&self, id: u64, who: &str) -> bool {
        let it = self.contents.get(&id);
        it.is_some_and(|it| it.status != "trashed") && self.can_see(id, who)
    }

    /// The same for one page, which also says where the site is.
    fn whole(&self, id: u64, ask: &Ask) -> Answer {
        let mut page = self.page_json(id, ask);
        page["_links"]["base"] = self.base();
        (200, page)
    }

    pub(super) fn base(&self) -> Value {
        json!(format!("{}/wiki", self.address))
    }

    pub(super) fn pages(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        let (kind, rest) = match path.as_slice() {
            ["v2", "pages", rest @ ..] => ("page", rest),
            ["v2", "blogposts", rest @ ..] => ("blogpost", rest),
            ["v1", "content", id, "version", rest @ ..] => {
                return Some(self.old_versions(ask, id.parse().ok()?, rest));
            }
            _ => return None,
        };
        if let ("POST", []) = (method, rest) {
            return Some(self.make_page(ask, kind));
        }
        let id: u64 = rest.first()?.parse().ok()?;
        let it = self.contents.get(&id);
        // Only a new property may have the address of the other kind.
        let is_property = method != "GET" && rest.get(1) == Some(&"properties");
        if it.is_none_or(|it| it.kind != kind && !is_property) {
            return Some(no_page(ask, kind, id, rest.get(1).copied()));
        }
        let it = it?;
        Some(match (method, &rest[1..]) {
            ("GET", []) => self.one_page(ask, id),
            ("PUT", []) => self.save_page(ask, id),
            ("DELETE", []) => self.delete_page(ask, id),
            ("PUT", ["title"]) => {
                let title = ask.body["title"].as_str().unwrap();
                if self.has_title(it.space, kind, title, id) {
                    return Some(title_exists(ask));
                }
                let doc = it.last().doc.clone();
                self.add_version(id, ask.who(), title, doc, "");
                let (status, mut page) = self.whole(id, ask);
                for name in ["parentId", "parentType", "ownerId", "body"] {
                    page[name] = Value::Null;
                }
                page["version"]["message"] = Value::Null;
                (status, page)
            }
            ("GET", ["versions"]) => {
                let all = it.versions.iter().enumerate().rev();
                let all = all.map(|(at, one)| self.version_json(ask, id, at, one));
                self.listed(ask, all.collect())
            }
            ("GET", ["versions", number]) => {
                let at = number.parse::<usize>().unwrap().wrapping_sub(1);
                match it.versions.get(at) {
                    Some(one) => (200, version(at + 1, one)),
                    None => ask.not_found(),
                }
            }
            _ => return None,
        })
    }

    fn version_json(&self, ask: &Ask, id: u64, at: usize, one: &Version) -> Value {
        let mut answer = version(at + 1, one);
        let kind = self.contents[&id].kind;
        answer[kind] =
            json!({"id": id.to_string(), "title": one.title, "body": body(ask, &one.doc)});
        answer
    }

    fn make_page(&mut self, ask: &Ask, kind: &'static str) -> Answer {
        let space = id_in(&ask.body["spaceId"]).filter(|it| self.spaces.contains_key(it));
        let Some(space) = space else {
            return ask.not_found();
        };
        if ask.is("private") && self.plan == super::Plan::Free {
            return ask.not_found();
        }
        let is_live = ask.body["subtype"] == "live";
        // A live doc is never a draft.
        let is_draft = ask.body["status"] == "draft" && !is_live;
        let title = ask.body["title"].as_str().unwrap_or_default().trim();
        let untitled = format!("Untitled live doc {}", self.now.format("%Y-%m-%d"));
        let title = match is_live && title.is_empty() {
            true => &untitled,
            false => title,
        };
        if !is_draft && title.is_empty() {
            let why = format!("Could not create content with type {kind}");
            return ask.refusal(400, &why);
        }
        if !is_draft && self.has_title(space, kind, title, 0) {
            return title_exists(ask);
        }
        let parent = match &ask.body["parentId"] {
            Value::Null if ask.is("root-level") => None,
            Value::Null => Some(self.spaces[&space].home),
            parent => match id_in(parent) {
                Some(parent) if self.can_be_parent(parent, ask.who()) => Some(parent),
                parent => return no_parent(ask, parent.unwrap_or_default()),
            },
        };
        let empty = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph"}]});
        let doc = doc_in(&ask.body).unwrap_or(empty);
        let Some(doc) = self.save(doc) else {
            return unknown_node(ask);
        };
        let parent = parent.filter(|_| kind == "page");
        let mut content = self.content(kind, space, parent, ask.who(), title, doc);
        content.live = is_live;
        if is_draft {
            content.status = "draft";
        }
        if ask.is("private") {
            content.around.state = "VIEW_RESTRICTED";
        }
        let id = self.new_id();
        self.contents.insert(id, Arc::new(content));
        self.find_tasks(id);
        self.whole(id, ask)
    }

    fn one_page(&self, ask: &Ask, id: u64) -> Answer {
        let it = &self.contents[&id];
        let (status, mut page) = self.whole(id, ask);
        if ask.is("get-draft") && it.status != "draft" {
            // Someone who opened the editor in a browser leaves one without changes. Nobody did here.
            let Some((title, doc)) = &it.draft else {
                return ask.refusal(404, &format!("Draft for page with id [{id}] not found"));
            };
            page = self.draft_json(ask, id, page, title, doc);
        } else if let Some(number) = ask.get("version") {
            let at = number.parse::<usize>().unwrap().wrapping_sub(1);
            let Some(one) = it.versions.get(at) else {
                let why = format!("Cannot find version [{number}] for page with id [{id}]");
                return ask.refusal(404, &why);
            };
            if at + 1 < it.versions.len() {
                page["status"] = json!("historical");
                (page["parentId"], page["parentType"]) = (Value::Null, Value::Null);
                // It has an id of its own.
                page["_links"]["webui"] = json!("/pages/viewpage.action?pageId=1");
            }
            page["title"] = json!(one.title);
            page["version"] = version(at + 1, one);
            page["body"] = body(ask, &one.doc);
        }
        self.add_around(ask, id, &mut page);
        if ask.is("include-versions") {
            let all = it.versions.iter().enumerate().rev();
            let all = all.map(|(at, one)| self.version_json(ask, id, at, one));
            page["versions"] = included(all.collect());
        }
        (status, page)
    }

    fn draft_json(&self, ask: &Ask, id: u64, mut page: Value, title: &str, doc: &Value) -> Value {
        page["status"] = json!("draft");
        page["title"] = json!(title);
        page["body"] = self.body(ask, doc);
        page["version"]["number"] = json!(1);
        page["version"]["message"] = json!("");
        page["_links"]["webui"] = json!(format!("/pages/resumedraft.action?draftId={id}"));
        page
    }

    fn save_page(&mut self, ask: &Ask, id: u64) -> Answer {
        let it = self.contents[&id].clone();
        let Some(number) = ask.body["version"]["number"].as_u64() else {
            let why = "Must provide a version";
            let (status, mut answer) = ask.refusal(400, why);
            answer["errors"][0]["code"] = json!("INVALID_REQUEST_BODY");
            return (status, answer);
        };
        let title = ask.body["title"].as_str().unwrap_or_default();
        let current = it.versions.len() as u64;
        if it.status == "trashed" {
            // Back below the home page, with what it had. The rest of the request is ignored.
            if number != current + 1 {
                return outdated(ask, current, number);
            }
            // Whatever title the request has.
            if self.has_title(it.space, it.kind, it.title(), id) {
                let why = format!("Unable to restore content with id: ContentId{{id={id}}}");
                return ask.refusal(409, &why);
            }
            let home = self.spaces[&it.space].home;
            let content = self.content_mut(id);
            (content.status, content.parent) = ("current", Some(home));
            let (status, mut page) = self.whole(id, ask);
            for name in ["parentId", "parentType", "ownerId"] {
                page[name] = Value::Null;
            }
            return (status, page);
        }
        let Some(doc) = doc_in(&ask.body) else {
            return ask.refusal(400, "Must provide a body");
        };
        let Some(doc) = self.save(doc) else {
            return unknown_node(ask);
        };
        let is_draft = ask.body["status"] == "draft";
        if (is_draft || it.status == "draft") && number != 1 {
            return ask.refusal(
                400,
                &format!(
                    "DRAFT pages do not support multiple versions. Expected version: [1]. \
                     Provided version: [{number}]"
                ),
            );
        }
        if is_draft && it.status != "draft" {
            self.content_mut(id).draft = Some((title.into(), doc.clone()));
            let (status, page) = self.whole(id, ask);
            return (status, self.draft_json(ask, id, page, title, &doc));
        }
        if !is_draft && self.has_title(it.space, it.kind, title, id) {
            return title_exists(ask);
        }
        if !is_draft && it.status != "draft" && number != current + 1 {
            return outdated(ask, current, number);
        }
        // Before anything changes.
        let parent = &ask.body["parentId"];
        let parent = match id_in(parent) {
            Some(up) if !self.can_be_parent(up, ask.who()) || self.is_below(up, id) => {
                return no_parent(ask, up);
            }
            parent => parent,
        };
        let message;
        if it.status == "draft" {
            let now = self.now;
            let content = self.content_mut(id);
            let one = content.versions.last_mut().unwrap();
            (one.title, one.doc, one.at) = (title.trim().into(), doc, now);
            one.message = ask.body["version"]["message"]
                .as_str()
                .unwrap_or_default()
                .into();
            message = json!(one.message);
            content.status = if is_draft { "draft" } else { "current" };
            self.find_tasks(id);
        } else {
            let sent = &ask.body["version"]["message"];
            let is_new =
                self.add_version(id, ask.who(), title, doc, sent.as_str().unwrap_or_default());
            message = match is_new {
                true => sent.clone(),
                false => json!(it.last().message),
            };
            // The draft stays, also with this same text. The site merges them, so words come twice.
        }
        if let Some(owner) = ask.body["ownerId"].as_str()
            && self.contents[&id].owner != owner
        {
            let is_same = self.contents[&id].versions.len() == current as usize;
            let now = self.now;
            let content = self.content_mut(id);
            content.owner = owner.into();
            // Also when the text stays as it was.
            if is_same && content.status == "current" {
                content.again(ask.who(), now);
            }
        }
        if let Some(parent) = parent {
            self.content_mut(id).parent = Some(parent);
        }
        let (status, mut page) = self.whole(id, ask);
        page["version"]["message"] = message;
        (status, page)
    }

    fn delete_page(&mut self, ask: &Ask, id: u64) -> Answer {
        let status = self.contents[&id].status;
        if ask.is("purge") || ask.is("draft") {
            let wanted = if ask.is("draft") { "draft" } else { "trashed" };
            if status != wanted {
                return ask.not_found();
            }
            if wanted == "draft" {
                self.leave(id, wanted);
            }
            self.forget(id);
            return (204, Value::Null);
        }
        if !matches!(status, "current" | "archived") {
            let why = format!("No content found with id : {id} and status [current, archived]");
            return ask.refusal(404, &why);
        }
        self.trash(id);
        (204, Value::Null)
    }

    pub(super) fn trash(&mut self, id: u64) {
        self.leave(id, "trashed");
    }

    /// Takes something out of the tree. All that is below it moves up, drafts too.
    pub(super) fn leave(&mut self, id: u64, status: &'static str) {
        let parent = self.contents[&id].parent;
        let below = self.contents.iter().filter(|(_, it)| it.parent == Some(id));
        for child in below.map(|(id, _)| *id).collect::<Vec<_>>() {
            self.content_mut(child).parent = parent;
        }
        self.content_mut(id).status = status;
    }

    pub(super) fn forget(&mut self, id: u64) {
        self.contents.remove(&id);
        self.comments.retain(|_, it| it.page != id);
        self.files.retain(|_, it| it.page != id);
        self.tasks.retain(|_, it| it.page != id);
    }

    /// Restoring and deleting one, which only the old API can.
    fn old_versions(&mut self, ask: &Ask, id: u64, rest: &[&str]) -> Answer {
        let Some(it) = self.contents.get(&id).cloned() else {
            return ask.not_found();
        };
        let at = |number: Option<u64>| {
            let at = usize::try_from(number?).ok()?.checked_sub(1)?;
            it.versions.get(at).map(|one| (at, one.clone()))
        };
        match (&*ask.method, rest) {
            ("POST", []) => {
                assert_eq!(ask.body["operationKey"], "restore");
                let how = &ask.body["params"];
                let number = how["versionNumber"].as_u64();
                let old = at(number).filter(|(at, _)| at + 1 < it.versions.len());
                let Some((_, old)) = old else {
                    return no_version(ask, number, "restore", it.versions.len());
                };
                let title = match how["restoreTitle"] == true {
                    true => old.title,
                    false => it.title().into(),
                };
                let message = how["message"].as_str().unwrap_or_default();
                self.add_same_version(id, ask.who(), &title, old.doc, message);
                let it = &self.contents[&id];
                let answer = json!({"number": it.versions.len(), "message": it.last().message,
                    "minorEdit": false, "when": time(it.last().at)});
                (200, answer)
            }
            ("DELETE", [number]) => {
                let number = number.parse().ok();
                let old = at(number).filter(|(at, _)| at + 1 < it.versions.len());
                let Some((at, _)) = old else {
                    return no_version(ask, number, "delete", it.versions.len());
                };
                self.content_mut(id).versions.remove(at);
                (204, Value::Null)
            }
            _ => ask.not_found(),
        }
    }
}

fn no_version(ask: &Ask, number: Option<u64>, what: &str, current: usize) -> Answer {
    let why = format!(
        "Version {} to {what} must be less than the current version {current} and greater than or \
         equal to 1.",
        number.unwrap_or_default()
    );
    let (status, mut answer) = ask.bad(&why);
    answer["data"] = json!({"authorized": false, "valid": false, "successful": false,
        "errors": [{"message": {"translation": why, "args": []}}]});
    (status, answer)
}

/// A list that comes along with a page.
pub(super) fn included(all: Vec<Value>) -> Value {
    json!({"results": all, "meta": {"hasMore": false}, "_links": {}})
}

/// Each part of a page says in its own way that the page isn't there, or is of the other kind.
fn no_page(ask: &Ask, kind: &str, id: u64, part: Option<&str>) -> Answer {
    let why = match part.unwrap_or_default() {
        "footer-comments" | "inline-comments" => return ask.refusal(400, "Invalid input"),
        "attachments" => format!("No content found with id: {id}"),
        "labels" => format!("Content with id: {id} and type: {kind} not found"),
        "likes" => format!("Cannot find a {kind} with id [{id}]."),
        "properties" => format!("Could not find {kind} with id [{id}]"),
        "operations" => format!("Cannot find entity with id:[{id}] and type:[{kind}]"),
        "versions" => "Content not found".into(),
        "restriction-state" | "permissions" => format!("Content not found: {id}"),
        "direct-children" | "ancestors" | "descendants" => {
            format!("Cannot find [{kind}] entity with id [{id}]")
        }
        _ => format!("Cannot find a page with id [{id}]"),
    };
    ask.refusal(404, &why)
}

pub(super) fn no_parent(ask: &Ask, id: u64) -> Answer {
    ask.refusal(404, &format!("Cannot find content with id [{id}]"))
}

fn title_exists(ask: &Ask) -> Answer {
    ask.refusal(
        400,
        "A page with this title already exists: A page already exists with the same TITLE in this space",
    )
}

fn unknown_node(ask: &Ask) -> Answer {
    ask.refusal(400, "Error converting ADF to storage format")
}

fn outdated(ask: &Ask, current: u64, number: u64) -> Answer {
    ask.refusal(
        409,
        &format!(
            "Version must be incremented when updating a page. Current Version: [{current}]. \
             Provided version: [{number}]"
        ),
    )
}
