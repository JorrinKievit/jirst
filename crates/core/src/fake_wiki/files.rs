//! Files of a page. Their bytes are on another server, as they are in reality.

use std::io::Cursor;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tiny_http::{Request, Response};

use super::{Answer, Ask, FakeWiki, State, header, time};

pub(super) struct File {
    pub page: u64,
    pub name: String,
    is_trashed: bool,
    created: DateTime<Utc>,
    versions: Vec<Bytes>,
    labels: Vec<(u64, String)>,
}

pub(super) struct Bytes {
    at: DateTime<Utc>,
    by: String,
    /// What a text calls it. Each version has its own.
    pub media: String,
    pub bytes: Vec<u8>,
    comment: String,
}

impl File {
    pub fn last(&self) -> &Bytes {
        self.versions.last().unwrap()
    }

    /// Also by the id of an older version.
    pub fn is(&self, media: &str) -> bool {
        self.versions.iter().any(|it| it.media == media)
    }

    fn status(&self) -> &'static str {
        if self.is_trashed {
            "trashed"
        } else {
            "current"
        }
    }

    /// Whether a text that has it under this name still shows it.
    pub fn shows_as(&self, name: &str) -> bool {
        !self.is_trashed && self.name == name
    }

    fn old_labels(&self) -> Vec<Value> {
        let all = self.labels.iter();
        all.map(|(id, name)| {
            json!({"prefix": "global", "name": name, "id": id.to_string(), "label": name})
        })
        .collect()
    }

    pub fn kind(&self) -> &'static str {
        match self.name.rsplit('.').next() {
            Some("png") => "image/png",
            Some("jpg") => "image/jpeg",
            Some("txt") => "text/plain",
            _ => "application/octet-stream",
        }
    }
}

/// The name and bytes in a form with one file. `None` when it isn't whole.
pub(super) fn in_form(body: &[u8], line: &str) -> Option<(String, Vec<u8>)> {
    let find = |from: usize, what: &str| {
        let mut windows = body[from..].windows(what.len());
        windows
            .position(|it| it == what.as_bytes())
            .map(|at| from + at)
    };
    let start = find(0, "\r\n\r\n")? + 4;
    let end = find(start, &format!("\r\n--{line}"))?;
    let head = String::from_utf8_lossy(&body[..start]);
    let name = head.split_once("name=\"file\"; filename=\"")?.1;
    Some((name.split('"').next()?.into(), body[start..end].to_vec()))
}

impl FakeWiki {
    /// Gives its id, as in `att12`.
    pub fn file(&self, page: u64, name: &str, bytes: &[u8]) -> String {
        let mut state = self.state();
        state.now += chrono::Duration::seconds(1);
        let id = state.add_file(page, name, bytes, self.account);
        format!("att{id}")
    }
}

fn file_id(text: &str) -> Option<u64> {
    text.strip_prefix("att")?.parse().ok()
}

impl State {
    /// As the next version when the page has this name.
    fn add_file(&mut self, page: u64, name: &str, bytes: &[u8], who: &str) -> u64 {
        let id = self.new_id();
        let media = format!("00000000-0000-4000-9000-{id:012}");
        let one = Bytes {
            at: self.now,
            by: who.into(),
            media,
            bytes: bytes.into(),
            comment: String::new(),
        };
        if let Some(id) = self.file_named(page, name) {
            let file = self.files.get_mut(&id).unwrap();
            file.versions.push(one);
            return id;
        }
        let file = File {
            page,
            name: name.into(),
            is_trashed: false,
            created: self.now,
            versions: vec![one],
            labels: Vec::new(),
        };
        self.files.insert(id, file);
        id
    }

    fn file_named(&self, page: u64, name: &str) -> Option<u64> {
        let mut all = self.files.iter();
        let same = |it: &File| {
            it.page == page && it.name.to_lowercase() == name.to_lowercase() && !it.is_trashed
        };
        Some(*all.find(|(_, it)| same(it))?.0)
    }

    fn file_links(&self, id: u64) -> (String, String) {
        let it = &self.files[&id];
        let page = it.page;
        let name: String = url::form_urlencoded::byte_serialize(it.name.as_bytes()).collect();
        (
            format!("/rest/api/content/{page}/child/attachment/att{id}/download"),
            format!(
                "/pages/viewpageattachments.action?pageId={page}&preview=%2F{page}%2F{id}%2F{name}"
            ),
        )
    }

    fn file_json(&self, id: u64) -> Value {
        let it = &self.files[&id];
        let (download, webui) = self.file_links(id);
        let owner = match self.contents[&it.page].kind {
            "blogpost" => "blogPostId",
            _ => "pageId",
        };
        json!({
            "id": format!("att{id}"), "title": it.name, owner: it.page.to_string(),
            "status": it.status(),
            "fileId": it.last().media, "mediaType": it.kind(), "comment": it.last().comment,
            "fileSize": it.last().bytes.len(), "createdAt": time(it.created),
            "downloadLink": download, "_links": {"download": download, "webui": webui},
            "version": {"number": it.versions.len(), "message": it.last().comment,
                "minorEdit": false, "authorId": it.last().by, "createdAt": time(it.last().at)},
        })
    }

    /// The same as the old API gives it.
    fn old_file_json(&self, id: u64) -> Value {
        let it = &self.files[&id];
        let page = &self.contents[&it.page];
        let (download, webui) = self.file_links(id);
        let next = format!("/rest/api/content/att{id}/label?next=true&limit=200&start=200");
        json!({
            "id": format!("att{id}"), "type": "attachment", "status": it.status(),
            "title": it.name, "extensions": {"fileId": it.last().media, "mediaType": it.kind(),
                "fileSize": it.last().bytes.len()},
            "version": {"when": time(it.last().at), "number": it.versions.len(),
                "minorEdit": false, "_links": {}},
            "container": {"id": it.page.to_string(), "type": page.kind, "status": page.status,
                "title": page.title(),
                "_links": {"webui": page.address(it.page, &self.spaces[&page.space])}},
            "metadata": {"mediaType": it.kind(), "labels": {"results": it.old_labels(), "start": 0,
                "limit": 200, "size": it.labels.len(), "_links": {"next": next}}},
            "_links": {"webui": webui, "download": download},
        })
    }

    pub(super) fn files(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        Some(match (method, path.as_slice()) {
            ("GET", ["v2", "attachments"]) => self.file_list(ask, None),
            ("GET", ["v2", "pages" | "blogposts", page, "attachments"]) => {
                self.file_list(ask, Some(page.parse().unwrap()))
            }
            (_, ["v2", "attachments", id]) => {
                let id = file_id(id).filter(|it| self.files.contains_key(it));
                let Some(id) = id else {
                    return Some(ask.not_found());
                };
                match method {
                    "GET" => {
                        let mut answer = self.file_json(id);
                        answer["_links"]["base"] = self.base();
                        (200, answer)
                    }
                    "DELETE" => {
                        self.files.get_mut(&id).unwrap().is_trashed = true;
                        (204, Value::Null)
                    }
                    _ => return None,
                }
            }
            ("GET", ["v2", "attachments", id, part @ ("versions" | "labels")]) => {
                let Some(it) = file_id(id).and_then(|it| self.files.get(&it)) else {
                    return Some(ask.not_found());
                };
                let all = match *part {
                    "labels" => {
                        let mut all = it.old_labels();
                        for one in &mut all {
                            one.as_object_mut().unwrap().remove("label");
                        }
                        all
                    }
                    _ => {
                        let numbered = it.versions.iter().enumerate().rev();
                        let of = json!({"body": {}, "title": it.name, "id": id});
                        numbered
                            .map(|(before, one)| {
                                json!({"number": before + 1, "message": one.comment,
                                    "minorEdit": false, "authorId": one.by,
                                    "createdAt": time(one.at), "attachment": of})
                            })
                            .collect()
                    }
                };
                self.listed(ask, all)
            }
            (_, ["v1", "content", id, "label"]) if id.starts_with("att") => {
                self.label_of_file(ask, file_id(id)?)
            }
            ("GET", ["v1", "content", "search"]) => self.find_files(ask),
            ("PUT", ["v1", "content", _, "child", "attachment", id]) => {
                self.change_file(ask, file_id(id)?)
            }
            ("POST", ["v1", "content", _, "child", "attachment", id, "data"]) => {
                let id = file_id(id)?;
                let media = format!("00000000-0000-4000-9000-{:012}", self.new_id());
                let (now, who) = (self.now, ask.who().to_string());
                let Some(it) = self.files.get_mut(&id) else {
                    let why = format!("Can't find attachment with id: ContentId{{id={id}}}");
                    return Some(ask.missing(&why));
                };
                let (name, bytes) = ask.file.clone().unwrap();
                // For one in the trash it does nothing, and doesn't say so.
                if !it.is_trashed {
                    it.name = name;
                    it.versions.push(Bytes {
                        at: now,
                        by: who,
                        media,
                        bytes,
                        comment: String::new(),
                    });
                }
                (200, self.one_old_file(id, false))
            }
            ("GET", ["v2", "attachments", id, "thumbnail", "download"]) => {
                self.download(ask, file_id(id))
            }
            ("GET", ["v1", "content", page, "child", "attachment", id, "download"]) => {
                // Only on its own page, and one of a draft has to say so.
                let id = file_id(id).filter(|it| {
                    let page_of = self.files.get(it).map(|it| it.page);
                    let status = page_of.map(|it| self.contents[&it].status);
                    page_of == page.parse().ok() && status == ask.get("status").or(Some("current"))
                });
                self.download(ask, id)
            }
            ("POST" | "PUT", ["v1", "content", page, "child", "attachment"]) => {
                let page = page.parse().unwrap();
                let why = match self.contents.get(&page).map(|it| it.status) {
                    None => format!("No content found with id: ContentId{{id={page}}}"),
                    Some("trashed") => format!(
                        "No content found with id : ContentId{{id={page}}} and status [current], \
                         there is a content object with status : trashed"
                    ),
                    // One of a draft has to say so, and one of a published page may not.
                    Some(now) if now != ask.get("status").unwrap_or("current") => {
                        let asked = ask.get("status").unwrap_or("current");
                        format!(
                            "No content found with id : ContentId{{id={page}}} and status \
                             [{asked}], there is a content object with status : {now}"
                        )
                    }
                    Some(_) => String::new(),
                };
                if !why.is_empty() {
                    return Some(ask.missing(&why));
                }
                let Some((name, bytes)) = &ask.file else {
                    return Some(ask.bad("At least one file is required"));
                };
                let there = self.file_named(page, name);
                // With other capitals it takes the place of the one that is there.
                if method == "POST" && there.is_some_and(|it| self.files[&it].name == *name) {
                    let why = "Cannot add a new attachment with same file name as an existing \
                               attachment: ";
                    return Some(ask.bad(&format!("{why}{name}")));
                }
                let id = self.add_file(page, name, bytes, ask.who());
                let answer = json!({"results": [self.old_file_json(id)], "size": 1,
                    "_links": {"base": self.base()}});
                (200, answer)
            }
            _ => return None,
        })
    }

    /// `with_words` after a change of what is around it.
    fn one_old_file(&self, id: u64, with_words: bool) -> Value {
        let mut answer = self.old_file_json(id);
        let comment = &self.files[&id].last().comment;
        if with_words {
            answer["version"]["message"] = json!(comment);
        }
        if !comment.is_empty() {
            answer["metadata"]["comment"] = json!(comment);
        }
        answer["_links"]["collection"] = json!("/rest/api/content");
        answer["_links"]["base"] = self.base();
        answer
    }

    /// The name, the comment and the page of a file. It never looks whether the page has the name.
    fn change_file(&mut self, ask: &Ask, id: u64) -> Answer {
        let Some(it) = self.files.get(&id) else {
            return ask.missing("null");
        };
        let last = it.versions.len() as u64;
        match ask.body["version"]["number"].as_u64() {
            None => return ask.bad("Could not update attachment"),
            Some(number) if number != last && number != last + 1 => {
                return ask.refusal(409, "Could not update attachment");
            }
            Some(_) if it.is_trashed => return ask.bad("Unable to restore content"),
            Some(_) => {}
        }
        let to = super::pages::id_in(&ask.body["container"]["id"]);
        if to.is_some_and(|it| !self.contents.contains_key(&it)) {
            return ask.refusal(500, "java.lang.NullPointerException");
        }
        let now = self.now;
        let it = self.files.get_mut(&id).unwrap();
        it.page = to.unwrap_or(it.page);
        if let Some(name) = ask.body["title"].as_str().filter(|it| !it.is_empty()) {
            it.name = name.into();
        }
        let last = it.versions.last_mut().unwrap();
        last.at = now;
        if let Some(comment) = ask.body["metadata"]["comment"].as_str() {
            last.comment = comment.into();
        }
        (200, self.one_old_file(id, true))
    }

    fn label_of_file(&mut self, ask: &Ask, id: u64) -> Answer {
        let new = self.new_id();
        let Some(it) = self.files.get_mut(&id).filter(|it| !it.is_trashed) else {
            return ask.missing("null");
        };
        if ask.method == "DELETE" {
            let name = ask.get("name").unwrap();
            let count = it.labels.len();
            it.labels.retain(|it| it.1 != name);
            return match it.labels.len() == count {
                true => ask.missing(&format!("No label found with name: {name}")),
                false => (204, Value::Null),
            };
        }
        let name = ask.body[0]["name"].as_str().unwrap().to_string();
        if !it.labels.iter().any(|it| it.1 == name) {
            it.labels.push((new, name));
        }
        let (all, size) = (it.old_labels(), it.labels.len());
        let answer = json!({"results": all, "start": 0, "limit": 200, "size": size});
        (200, answer)
    }

    /// For `type=attachment` and one more condition.
    fn find_files(&self, ask: &Ask) -> Answer {
        let cql = ask.get("cql").unwrap();
        let rest = cql.strip_prefix("type=attachment and ").unwrap();
        let (name, value) = rest.split_once('=').unwrap();
        let value = value.trim_matches('"');
        let fits = |it: &File| {
            let is_it = match name {
                "container" => it.page.to_string() == value,
                "space" => self.spaces[&self.contents[&it.page].space].key == value,
                _ => panic!("the fake doesn't know this condition: {name}"),
            };
            is_it && !it.is_trashed && self.can_see(it.page, ask.who())
        };
        let all = self.files.iter().filter(|(_, it)| fits(it));
        let all = all.map(|(id, _)| self.old_file_json(*id)).collect();
        self.old_list(ask, all, 25)
    }

    fn file_list(&self, ask: &Ask, page: Option<u64>) -> Answer {
        let all = self.files.iter().filter(|(_, it)| {
            page.is_none_or(|page| it.page == page)
                && match ask.get("status") {
                    None => !it.is_trashed,
                    Some(_) => ask.all("status").any(|status| status == it.status()),
                }
                && ask.get("mediaType").is_none_or(|kind| it.kind() == kind)
                && ask.get("filename").is_none_or(|name| it.name == name)
                && self.contents[&it.page].status != "trashed"
                && self.can_see(it.page, ask.who())
        });
        let all = all.map(|(id, it)| (it.created, it.last().at, *id));
        self.listed_by(ask, all, |id| self.file_json(id))
    }

    fn download(&self, ask: &Ask, id: Option<u64>) -> Answer {
        let is_here = |it: &File| !it.is_trashed && self.can_see(it.page, ask.who());
        let id = id.filter(|it| self.files.get(it).is_some_and(is_here));
        match id {
            Some(id) => {
                let last = self.files[&id].versions.len();
                let number = ask.get("version").map_or(last, |it| it.parse().unwrap());
                if number == 0 || number > last {
                    return ask.not_found();
                }
                let address = format!("{}/file/{id}/{number}?token=made-up", self.file_address);
                (302, json!({"location": address}))
            }
            None => ask.not_found(),
        }
    }

    /// The server with the bytes. It isn't Atlassian's site, so the login may not come here.
    pub(super) fn bytes(&mut self, request: &Request) -> Response<Cursor<Vec<u8>>> {
        if header(request, "Authorization").is_some() {
            let what = "the login went along to the server with the files";
            self.problems.push(what.into());
            return Response::from_data("").with_status_code(400);
        }
        let bytes = || {
            let path = request.url().strip_prefix("/file/")?;
            let (id, number) = path.strip_suffix("?token=made-up")?.split_once('/')?;
            let file = self.files.get(&id.parse().ok()?)?;
            file.versions.get(number.parse::<usize>().ok()? - 1)
        };
        match bytes() {
            Some(one) => Response::from_data(one.bytes.clone()),
            None => Response::from_data("").with_status_code(403),
        }
    }
}
