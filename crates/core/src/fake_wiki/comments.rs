//! Comments below a page and on words in it.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    Answer, Ask, FakeWiki, State,
    pages::{Content, body, doc, doc_in, id_in},
    time,
};

pub(super) struct Comment {
    pub page: u64,
    parent: Option<u64>,
    number: usize,
    created: DateTime<Utc>,
    at: DateTime<Utc>,
    by: String,
    doc: Value,
    pub likes: Vec<String>,
    /// Of one on words.
    about: Option<About>,
}

struct About {
    mark: String,
    words: String,
    status: &'static str,
    changed: Option<(String, DateTime<Utc>)>,
}

impl FakeWiki {
    /// Below a page or a blog post. Gives its id.
    pub fn comment(&self, page: u64, text: &str) -> u64 {
        let body = json!({self.id_name(page): page.to_string(), "body": adf(text)});
        let (status, answer) = self.send("POST /wiki/api/v2/footer-comments", body);
        assert_eq!(status, 201, "{answer}");
        id_in(&answer["id"]).unwrap()
    }

    fn id_name(&self, page: u64) -> &'static str {
        match self.state().contents[&page].kind {
            "blogpost" => "blogPostId",
            _ => "pageId",
        }
    }

    /// On the first place where a page has these words. Gives its id.
    pub fn inline_comment(&self, page: u64, words: &str, text: &str) -> u64 {
        let count = places(&self.text(page), words).len();
        let body = json!({self.id_name(page): page.to_string(), "body": adf(text),
            "inlineCommentProperties": {"textSelection": words, "textSelectionMatchCount": count,
                "textSelectionMatchIndex": 0}});
        let (status, answer) = self.send("POST /wiki/api/v2/inline-comments", body);
        assert_eq!(status, 201, "{answer}");
        id_in(&answer["id"]).unwrap()
    }
}

fn adf(text: &str) -> Value {
    json!({"representation": "atlas_doc_format", "value": doc(&[text]).to_string()})
}

impl State {
    fn comment_json(&self, id: u64, ask: &Ask) -> Value {
        let it = &self.comments[&id];
        let page = &self.contents[&it.page];
        let webui = page.address(it.page, &self.spaces[&page.space]);
        let mut answer = json!({
            "id": id.to_string(), "status": "current", "title": format!("Re: {}", page.title()),
            "version": {"number": it.number, "message": "", "minorEdit": false,
                "authorId": it.by, "createdAt": time(it.at), "contributorIds": []},
            "_links": {"webui": format!("{webui}?focusedCommentId={id}")},
        });
        let name = if page.kind == "page" {
            "pageId"
        } else {
            "blogPostId"
        };
        answer[name] = json!(it.page.to_string());
        match it.parent {
            Some(parent) => answer["parentCommentId"] = json!(parent.to_string()),
            // A reply has none.
            None => answer["resolutionStatus"] = json!("open"),
        }
        if ask.get("body-format").is_some() {
            answer["body"] = body(ask, &it.doc);
        }
        if let Some(about) = &it.about {
            answer["resolutionStatus"] = json!(about.status);
            answer["properties"] = json!({
                "inlineMarkerRef": about.mark, "inline-marker-ref": about.mark,
                "inlineOriginalSelection": about.words, "inline-original-selection": about.words,
            });
            if let Some((who, at)) = &about.changed {
                answer["resolutionLastModifierId"] = json!(who);
                answer["resolutionLastModifiedAt"] = time(*at);
            }
        }
        answer
    }

    /// One that was just made or changed. It has its text unasked.
    fn changed_comment(&self, id: u64, ask: &Ask, with_text: bool) -> Value {
        let mut answer = self.comment_json(id, ask);
        answer["_links"]["base"] = self.base();
        if with_text {
            let doc = self.comments[&id].doc.to_string();
            answer["body"] =
                json!({"atlas_doc_format": {"representation": "atlas_doc_format", "value": doc}});
        }
        answer
    }

    /// The page of what a new comment answers.
    pub(super) fn page_of_reply(&self, body: &Value) -> Option<u64> {
        let parent = id_in(&body["parentCommentId"])?;
        Some(self.comments.get(&parent)?.page)
    }

    pub(super) fn comments(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        let of_kind = |name: &str| match name {
            "footer-comments" => Some(false),
            "inline-comments" => Some(true),
            _ => None,
        };
        let (is_inline, rest) = match path.as_slice() {
            ["v2", "pages" | "blogposts", page, name] if method == "GET" => {
                let is_inline = of_kind(name)?;
                let page: u64 = page.parse().unwrap();
                // On a page only the first of each talk.
                let all = |it: &Comment| it.page == page && it.parent.is_none();
                return Some(self.comment_list(ask, is_inline, all));
            }
            ["v2", name, rest @ ..] => (of_kind(name)?, rest),
            _ => return None,
        };
        let kind = if is_inline { "inline" } else { "footer" };
        let id: Option<u64> = rest.first().and_then(|it| it.parse().ok());
        if let Some(id) = id
            && self
                .comments
                .get(&id)
                .is_none_or(|it| self.is_inline(it) != is_inline)
        {
            let why = format!("{kind} comment with id: [{id}] not found");
            return Some(ask.refusal(404, &why));
        }
        Some(match (method, rest) {
            ("GET", []) => self.comment_list(ask, is_inline, |_| true),
            ("POST", []) => self.make_comment(ask, is_inline),
            ("GET", [_]) => (200, self.changed_comment(id?, ask, false)),
            ("GET", [_, "children"]) => self.comment_list(ask, is_inline, |it| it.parent == id),
            ("PUT", [_]) => self.change_comment(ask, id?),
            ("DELETE", [_]) => {
                // Its replies stay, and move up.
                self.comments.remove(&id?);
                for it in self.comments.values_mut().filter(|it| it.parent == id) {
                    it.parent = None;
                    // One on words stays one, on none.
                    it.about = is_inline.then(|| About {
                        mark: String::new(),
                        words: String::new(),
                        status: "open",
                        changed: None,
                    });
                }
                (204, Value::Null)
            }
            _ => return None,
        })
    }

    /// Also a reply to one on words.
    fn is_inline(&self, it: &Comment) -> bool {
        let up = it.parent.and_then(|it| self.comments.get(&it));
        it.about.is_some() || up.is_some_and(|it| self.is_inline(it))
    }

    fn comment_list(&self, ask: &Ask, is_inline: bool, fits: impl Fn(&Comment) -> bool) -> Answer {
        let status: Vec<_> = ask.all("resolution-status").collect();
        let has_status = |it: &Comment| {
            let own = it.about.as_ref().map(|it| it.status);
            status.is_empty() || own.is_some_and(|it| status.contains(&it))
        };
        let all = self.comments.iter().filter(|(_, it)| {
            self.is_inline(it) == is_inline
                && has_status(it)
                && fits(it)
                && self.contents[&it.page].status != "trashed"
                && self.can_see(it.page, ask.who())
        });
        let all = all.map(|(id, it)| (it.created, it.at, *id));
        self.listed_by(ask, all, |id| self.comment_json(id, ask))
    }

    fn make_comment(&mut self, ask: &Ask, is_inline: bool) -> Answer {
        let parent = id_in(&ask.body["parentCommentId"]);
        let page = match parent {
            Some(_) => self.page_of_reply(&ask.body),
            None => super::lists::parent_in(&ask.body),
        };
        let page = page.unwrap_or_default();
        let kind = match &ask.body["blogPostId"] {
            Value::Null => "page",
            _ => "blogpost",
        };
        let is_there =
            |it: &Content| it.status == "current" && (parent.is_some() || it.kind == kind);
        if !self.contents.get(&page).is_some_and(|it| is_there(it)) {
            let why = format!(
                "Could not find container with id [{page}], type [{kind}], and status [current]"
            );
            return ask.refusal(404, &why);
        }
        let Some(doc) = doc_in(&ask.body) else {
            return ask.refusal(400, "Must provide a body");
        };
        let Some(doc) = self.save(doc) else {
            return unknown_node(ask);
        };
        let id = self.new_id();
        let about = &ask.body["inlineCommentProperties"];
        let about = match is_inline && parent.is_none() {
            true => {
                let words = about["textSelection"].as_str().unwrap_or_default();
                let places = places(&self.contents[&page].last().doc, words);
                let index = about["textSelectionMatchIndex"].as_u64().unwrap_or(0) as usize;
                let count = about["textSelectionMatchCount"].as_u64();
                if count != Some(places.len() as u64) || index >= places.len() {
                    return ask.refusal(400, "Can not create inline comment");
                }
                let mark = format!("00000000-0000-4000-8000-{id:012}");
                // In the same version.
                let last = self.content_mut(page).versions.last_mut().unwrap();
                annotate(&mut last.doc, places[index], words.chars().count(), &mark);
                Some(About {
                    mark,
                    words: words.trim().into(),
                    status: "open",
                    changed: None,
                })
            }
            false => None,
        };
        let has_text = about.is_some();
        let comment = Comment {
            page,
            parent,
            number: 1,
            created: self.now,
            at: self.now,
            by: ask.who().into(),
            doc,
            likes: Vec::new(),
            about,
        };
        self.comments.insert(id, comment);
        let mut answer = self.changed_comment(id, ask, has_text);
        if !has_text {
            answer["body"] = json!({});
            answer.as_object_mut().unwrap().remove("resolutionStatus");
        }
        (201, answer)
    }

    fn change_comment(&mut self, ask: &Ask, id: u64) -> Answer {
        let now = self.now;
        let doc = match doc_in(&ask.body).map(|doc| self.save(doc)) {
            Some(None) => return unknown_node(ask),
            doc => doc.flatten(),
        };
        let it = self.comments.get_mut(&id).unwrap();
        if ask.body["version"]["number"] != it.number + 1 {
            let current = it.number;
            let why =
                format!("Version must be incremented on update. Current version is: {current}");
            return ask.refusal(409, &why);
        }
        if let (Some(resolved), Some(about)) = (ask.body["resolved"].as_bool(), &mut it.about) {
            about.status = if resolved { "resolved" } else { "reopened" };
            about.changed = Some((ask.who().into(), now));
        }
        let has_text = doc.is_some();
        if let Some(doc) = doc {
            (it.doc, it.number, it.at) = (doc, it.number + 1, now);
        }
        (200, self.changed_comment(id, ask, has_text))
    }
}

fn unknown_node(ask: &Ask) -> Answer {
    ask.refusal(400, "Could not create content with type comment")
}

fn lines(doc: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    walk(&mut doc.clone(), &mut |line| {
        let texts = line.iter().filter_map(|it| it["text"].as_str());
        lines.push(texts.collect());
    });
    lines
}

/// The words of a text.
pub(super) fn plain(doc: &Value) -> String {
    lines(doc).join(" ")
}

/// Every place in a text that has these words, counted in letters. All text is one piece without
/// anything in between, and text in a code block isn't there. See the recording `counting`.
fn places(doc: &Value, words: &str) -> Vec<usize> {
    let mut all = Vec::new();
    texts(&mut doc.clone(), &mut |pieces, at| {
        let text = pieces[at]["text"].as_str().unwrap().replace('\u{a0}', " ");
        all.extend(text.chars());
        at + 1
    });
    let words: Vec<char> = words.chars().collect();
    let starts = 0..(all.len() + 1).saturating_sub(words.len());
    let starts = starts.filter(|at| !words.is_empty() && all[*at..].starts_with(&words));
    starts.collect()
}

/// Puts the mark of a comment on words.
fn annotate(doc: &mut Value, start: usize, length: usize, mark: &str) {
    let mark = json!({"type": "annotation",
        "attrs": {"annotationType": "inlineComment", "id": mark}});
    let mut before = 0;
    texts(doc, &mut |pieces, n| {
        let piece = pieces.remove(n);
        let text: Vec<char> = piece["text"].as_str().unwrap().chars().collect();
        // Before the words, the words, and after them.
        let cut = |to: usize| to.clamp(before, before + text.len()) - before;
        let cuts = [0, cut(start), cut(start + length), text.len()];
        before += text.len();
        let mut next = n;
        for (part, cut) in cuts.windows(2).enumerate().filter(|(_, it)| it[0] < it[1]) {
            let mut new = piece.clone();
            new["text"] = json!(text[cut[0]..cut[1]].iter().collect::<String>());
            if part == 1 {
                match new["marks"].as_array_mut() {
                    Some(marks) => marks.insert(0, mark.clone()),
                    None => new["marks"] = json!([mark]),
                }
            }
            pieces.insert(next, new);
            next += 1;
        }
        next
    });
}

/// Every piece of text outside code blocks, in order. `f` gets the list that it is in and its place,
/// and gives the place behind it.
fn texts(one: &mut Value, f: &mut dyn FnMut(&mut Vec<Value>, usize) -> usize) {
    if one["type"] == "codeBlock" {
        return;
    }
    let Some(all) = one.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    let mut at = 0;
    while at < all.len() {
        if all[at]["type"] == "text" {
            at = f(all, at);
        } else {
            texts(&mut all[at], f);
            at += 1;
        }
    }
}

/// Every list of pieces of text in a document, in order.
fn walk(one: &mut Value, f: &mut dyn FnMut(&mut Vec<Value>)) {
    let Some(all) = one.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    if all.iter().any(|it| it["type"] == "text") {
        f(all);
        return;
    }
    all.iter_mut().for_each(|it| walk(it, f));
}
