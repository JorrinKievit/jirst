//! Templates, and turning them into ADF and back. As measured by C43 on 2026-12-28.

use std::collections::HashMap;

use quick_xml::{
    Reader,
    escape::escape,
    events::{BytesStart, Event},
};
use serde_json::{Value, json};

use super::{Answer, Ask, FakeWiki, State};
use crate::adf::{content, kind};

/// What Confluence makes of a text that comes in.
pub(super) type Change = Box<dyn Fn(&str) -> String + Send>;

pub(super) struct Template {
    pub id: String,
    /// `None` for one of the site.
    space: Option<u64>,
    is_blueprint: bool,
    name: String,
    about: String,
    labels: Vec<String>,
    storage: String,
}

impl FakeWiki {
    /// Makes one of a space, or of the site, and gives its id.
    pub fn template(&self, space: Option<u64>, name: &str, storage: &str) -> String {
        self.state().add_template(space, false, name, storage)
    }

    /// One that comes with Confluence.
    pub fn blueprint(&self, name: &str, storage: &str) -> String {
        self.state().add_template(None, true, name, storage)
    }

    /// Someone else changes one.
    pub fn change_template(&self, id: &str, name: &str, storage: &str) {
        let mut state = self.state();
        let it = state.templates.iter_mut().find(|it| it.id == id).unwrap();
        (it.name, it.storage) = (name.into(), storage.into());
    }

    pub fn drop_template(&self, id: &str) {
        self.state().templates.retain(|it| it.id != id);
    }

    /// Name, description, labels and text of all that this space has, or the site.
    pub fn templates(&self, space: Option<u64>) -> Vec<(String, String, Vec<String>, String)> {
        let state = self.state();
        let all = state.templates.iter();
        let all = all.filter(|it| it.space == space && !it.is_blueprint);
        all.map(|it| {
            let (name, about) = (it.name.clone(), it.about.clone());
            (name, about, it.labels.clone(), it.storage.clone())
        })
        .collect()
    }

    /// What Confluence makes of a key in the words of a template.
    pub fn says(&self, key: &str, words: &str) {
        self.state().words.insert(key.into(), words.into());
    }

    /// Every text of a template that comes in later is stored like this.
    pub fn on_template(&self, f: impl Fn(&str) -> String + Send + 'static) {
        self.state().on_template = Some(Box::new(f));
    }

    /// No text can be converted from now on, or again.
    pub fn converting_fails(&self, fails: bool) {
        self.state().converting_fails = fails;
    }
}

impl State {
    fn add_template(
        &mut self,
        space: Option<u64>,
        is_blueprint: bool,
        name: &str,
        storage: &str,
    ) -> String {
        let id = self.new_id().to_string();
        self.templates.push(Template {
            id: id.clone(),
            space,
            is_blueprint,
            name: name.into(),
            about: String::new(),
            labels: Vec::new(),
            storage: storage.into(),
        });
        id
    }

    /// The answer to a text that should become storage format or ADF.
    pub(super) fn converted(&self, to: &str, value: &str) -> Value {
        if self.converting_fails {
            return json!({"status": "FAILED", "error": "Error converting"});
        }
        let value = match to {
            "storage" => {
                let doc: Value = serde_json::from_str(value).unwrap();
                match in_storage(&doc) {
                    Some(storage) => storage,
                    None => return json!({"status": "FAILED", "error": "NullPointerException"}),
                }
            }
            _ => in_adf(value, &self.words).to_string(),
        };
        json!({"status": "COMPLETED", "representation": to, "value": value})
    }

    fn space_by_key(&self, key: &str) -> Option<u64> {
        let mut all = self.spaces.iter();
        all.find(|(_, it)| it.key.eq_ignore_ascii_case(key))
            .map(|it| *it.0)
    }

    fn sees_template(&self, ask: &Ask, it: &Template) -> bool {
        let lost = |space| self.left.contains(&(ask.who().into(), space));
        it.space
            .is_none_or(|space| self.spaces.contains_key(&space) && !lost(space))
    }

    fn show_template(&self, it: &Template) -> Value {
        let labels = it
            .labels
            .iter()
            .map(|name| json!({"prefix": "global", "name": name, "id": "1", "label": name}));
        let mut json = json!({"templateId": it.id, "name": it.name, "description": it.about,
            "labels": labels.collect::<Vec<_>>(), "editorVersion": "v2",
            "templateType": if it.is_blueprint { "blueprint" } else { "page" },
            "body": {"storage": {"value": it.storage, "representation": "storage"}}});
        if let Some(space) = it.space {
            json["space"] = json!({"id": space, "key": self.spaces[&space].key});
        }
        json
    }

    pub(super) fn templates(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        Some(match (method, path.as_slice()) {
            ("GET", ["v1", "user", "current"]) => {
                let administers = self.is_allowed(0, ask.who(), "administer application");
                let all = administers
                    .then(|| json!({"operation": "administer", "targetType": "application"}));
                let own = json!({"operation": "use", "targetType": "application"});
                let all: Vec<_> = [own].into_iter().chain(all).collect();
                (200, json!({"accountId": ask.who(), "operations": all}))
            }
            ("GET", ["v1", "template", of @ ("page" | "blueprint")]) => {
                let space = match ask.get("spaceKey") {
                    None => None,
                    Some(key) => match self.space_by_key(key) {
                        Some(space) if !self.left.contains(&(ask.who().into(), space)) => {
                            Some(space)
                        }
                        _ => return Some(ask.bad(&format!("Cannot find the space. {key}"))),
                    },
                };
                let is_it = |it: &&Template| {
                    it.is_blueprint == (*of == "blueprint")
                        && (it.is_blueprint || it.space == space)
                };
                let all = self.templates.iter().filter(is_it);
                let all: Vec<_> = all.map(|it| self.show_template(it)).collect();
                (200, json!({"results": all, "_links": {}}))
            }
            ("GET", ["v1", "template", id]) => {
                let found = self.templates.iter().find(|it| it.id == *id);
                match found.filter(|it| self.sees_template(ask, it)) {
                    Some(it) => (200, self.show_template(it)),
                    None => ask.missing(&format!("Cannot get template with id: {id}")),
                }
            }
            ("DELETE", ["v1", "template", id]) => {
                let may = self.is_allowed(0, ask.who(), "manage_templates");
                let at = self.templates.iter().position(|it| it.id == *id);
                match at.filter(|_| may) {
                    Some(at) => {
                        self.templates.remove(at);
                        (204, Value::Null)
                    }
                    None => ask.bad(&format!("Cannot delete contentTemplateId: {id}")),
                }
            }
            ("POST" | "PUT", ["v1", "template"]) => self.write_template(ask),
            _ => return None,
        })
    }

    fn write_template(&mut self, ask: &Ask) -> Answer {
        let text = |name: &str| ask.body[name].as_str().unwrap_or_default().to_string();
        let (name, id) = (text("name"), text("templateId"));
        let key = ask.body["space"]["key"].as_str();
        let given = key.map(|key| self.space_by_key(key).unwrap());
        if !self.is_allowed(0, ask.who(), "manage_templates") {
            return ask.refusal(403, "Not permitted");
        }
        let at = match ask.method == "PUT" {
            true => match self.templates.iter().position(|it| it.id == id) {
                Some(at) => Some(at),
                None => return ask.missing("Cannot update contentTemplate"),
            },
            false => None,
        };
        // The real one makes a changed copy of its own for the whole site.
        assert!(
            at.is_none_or(|at| !self.templates[at].is_blueprint),
            "a template of Confluence itself was changed"
        );
        let space = at.map_or(given, |at| self.templates[at].space);
        let has_name = |it: &Template| it.space == space && it.name == name && it.id != id;
        if name.is_empty() {
            return ask.bad("Template title cannot be null or empty string.");
        }
        if name.chars().count() >= 255 {
            return ask.bad("Template title must be less than 255 characters.");
        }
        if self.templates.iter().any(has_name) {
            return ask.bad("Template title already used, please use a different name.");
        }
        let storage = ask.body["body"]["storage"]["value"].as_str().unwrap();
        let storage = match &self.on_template {
            Some(change) => change(storage),
            None => storage.into(),
        };
        let labels = ask.body["labels"].as_array().into_iter().flatten();
        let labels = labels.map(|it| it["name"].as_str().unwrap().to_string());
        let (about, labels) = (text("description"), labels.collect());
        let at = at.unwrap_or_else(|| {
            self.add_template(space, false, &name, "");
            self.templates.len() - 1
        });
        let it = &mut self.templates[at];
        (it.name, it.about, it.labels, it.storage) = (name, about, labels, storage);
        // It did it all the same.
        if given != space {
            return ask.refusal(
                500,
                "java.lang.NullPointerException: updatedTemplate is null",
            );
        }
        (200, self.show_template(&self.templates[at]))
    }
}

/// Only what the tests have in their templates. `None` where the real one stops.
fn in_storage(doc: &Value) -> Option<String> {
    fn variables(node: &Value, all: &mut Vec<Value>) {
        let it = &node["attrs"]["parameters"];
        let is_new = |all: &Vec<Value>| all.iter().all(|other| other["name"] != it["name"]);
        if node["attrs"]["extensionKey"] == "variable" && is_new(all) {
            all.push(it.clone());
        }
        content(node).iter().for_each(|it| variables(it, all));
    }
    fn write(node: &Value, out: &mut String) {
        let inner = |out: &mut String| content(node).iter().for_each(|it| write(it, out));
        let text = |it: &Value| escape(it.as_str().unwrap()).into_owned();
        match kind(node) {
            "text" => out.push_str(&text(&node["text"])),
            "hardBreak" => out.push_str("<br />"),
            "placeholder" => {
                let text = text(&node["attrs"]["text"]);
                out.push_str(&format!("<ac:placeholder>{text}</ac:placeholder>"));
            }
            "inlineExtension" => {
                let name = text(&node["attrs"]["parameters"]["name"]);
                out.push_str(&format!(r#"<at:var at:name="{name}" />"#));
            }
            "doc" => inner(out),
            "paragraph" | "heading" => {
                let tag = match node["attrs"]["level"].as_u64() {
                    Some(level) => format!("h{level}"),
                    None => "p".into(),
                };
                out.push_str(&format!("<{tag}>"));
                inner(out);
                out.push_str(&format!("</{tag}>"));
            }
            other => panic!("the fake can't write a {other} yet"),
        }
    }
    let (mut all, mut declared) = (Vec::new(), String::new());
    variables(doc, &mut all);
    for it in &all {
        let name = escape(it["name"].as_str().unwrap());
        declared.push_str(&match it["type"].as_str().unwrap() {
            "text" => format!(r#"<at:string at:name="{name}" />"#),
            "textarea" => {
                let (rows, columns) = (it["params"]["rows"].as_u64()?, &it["params"]["columns"]);
                format!(
                    r#"<at:textarea at:columns="{columns}" at:name="{name}" at:rows="{rows}" />"#
                )
            }
            _ => {
                let options = it["params"]["options"].as_array()?.iter();
                let options = options.map(|it| {
                    let value = escape(it.as_str().unwrap());
                    format!(r#"<at:option at:value="{value}" />"#)
                });
                let options: String = options.collect();
                format!(r#"<at:list at:name="{name}">{options}</at:list>"#)
            }
        });
    }
    let mut out = String::new();
    if !all.is_empty() {
        out = format!("<at:declarations>{declared}</at:declarations>");
    }
    write(doc, &mut out);
    Some(out)
}

fn in_adf(storage: &str, words: &HashMap<String, String>) -> Value {
    let get = |tag: &BytesStart, name: &str| {
        let found = tag
            .attributes()
            .flatten()
            .find(|it| it.key.as_ref() == name.as_bytes());
        found.map(|it| {
            let value = String::from_utf8(it.value.into_owned()).unwrap();
            quick_xml::escape::unescape(&value).unwrap().into_owned()
        })
    };
    let mut reader = Reader::from_str(storage);
    let mut declared: HashMap<String, Value> = HashMap::new();
    let (mut blocks, mut inside) = (Vec::<Value>::new(), Vec::<Value>::new());
    let (mut list, mut asks) = (String::new(), None::<String>);
    let say = |inside: &mut Vec<Value>, asks: &mut Option<String>, text: &str| {
        if let Some(asks) = asks {
            return asks.push_str(text);
        }
        match inside.last_mut().filter(|it| it["type"] == "text") {
            Some(last) => last["text"] = format!("{}{text}", last["text"].as_str().unwrap()).into(),
            None => inside.push(json!({"type": "text", "text": text})),
        }
    };
    loop {
        match reader.read_event().unwrap() {
            Event::Eof => break,
            Event::Start(tag) | Event::Empty(tag) => {
                let name = get(&tag, "at:name").unwrap_or_default();
                match tag.name().as_ref() {
                    b"at:string" => {
                        declared.insert(name, json!({"type": "text"}));
                    }
                    b"at:textarea" => {
                        let params = json!({"rows": 5, "columns": 100});
                        declared.insert(name, json!({"type": "textarea", "params": params}));
                    }
                    b"at:list" => {
                        list = name.clone();
                        let params = json!({"options": []});
                        declared.insert(name, json!({"type": "select", "params": params}));
                    }
                    b"at:option" => {
                        let options = &mut declared.get_mut(&list).unwrap()["params"]["options"];
                        let value = get(&tag, "at:value").unwrap();
                        options.as_array_mut().unwrap().push(value.into());
                    }
                    // Without a declaration it disappears.
                    b"at:var" => {
                        if let Some(it) = declared.get(&name) {
                            let mut parameters = it.clone();
                            parameters["name"] = name.into();
                            inside.push(json!({"type": "inlineExtension", "attrs": {
                                "extensionType": "com.atlassian.confluence.template",
                                "extensionKey": "variable", "parameters": parameters}}));
                        }
                    }
                    b"at:i18n" => {
                        let key = get(&tag, "at:key").unwrap();
                        let words = words.get(&key).unwrap_or(&key).clone();
                        say(&mut inside, &mut asks, &words);
                    }
                    b"time" => {
                        let day = get(&tag, "datetime").unwrap();
                        let day: chrono::NaiveDate = day.parse().unwrap();
                        let start = day.and_time(chrono::NaiveTime::MIN).and_utc();
                        let at = start.timestamp_millis().to_string();
                        inside.push(json!({"type": "date", "attrs": {"timestamp": at}}));
                    }
                    b"br" => inside.push(json!({"type": "hardBreak"})),
                    b"ac:placeholder" => asks = Some(String::new()),
                    _ => {}
                }
            }
            Event::Text(text) => {
                let text = String::from_utf8(text.into_inner().into_owned()).unwrap();
                let text = quick_xml::escape::unescape(&text).unwrap().into_owned();
                say(&mut inside, &mut asks, &text);
            }
            Event::GeneralRef(it) => {
                let name = String::from_utf8(it.into_inner().into_owned()).unwrap();
                let text = quick_xml::escape::unescape(&format!("&{name};"))
                    .unwrap()
                    .into_owned();
                say(&mut inside, &mut asks, &text);
            }
            Event::End(tag) => match tag.name().as_ref() {
                b"ac:placeholder" => {
                    let text = asks.take().unwrap();
                    inside.push(json!({"type": "placeholder", "attrs": {"text": text}}));
                }
                b"p" => {
                    let inside = std::mem::take(&mut inside);
                    blocks.push(json!({"type": "paragraph", "content": inside}));
                }
                [b'h', level @ b'1'..=b'6'] => {
                    let inside = std::mem::take(&mut inside);
                    blocks.push(json!({"type": "heading", "attrs": {"level": level - b'0'},
                        "content": inside}));
                }
                _ => {}
            },
            _ => {}
        }
    }
    json!({"type": "doc", "version": 1, "content": blocks})
}
