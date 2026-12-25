//! The part of the fake that knows files, and the pictures in texts that are made of them.

use std::{
    collections::HashMap,
    io::{Cursor, Read},
    time::Duration,
};

use chrono::Utc;
use serde_json::{Value, json};
use tiny_http::{Header, Request, Response};

use super::{ACCOUNT_ID, FakeJira, State};

#[derive(Default)]
pub(super) struct FakeFiles {
    /// By the id of the attachment.
    bytes: HashMap<String, Vec<u8>>,
    /// How long it takes to read each 64 KB.
    pace: Duration,
    /// In place of the address that the content is at. An empty one is none at all.
    address: Option<String>,
}

/// The id that the media store has for an attachment.
pub fn media_id(attachment: &str) -> String {
    format!("00000000-0000-4000-8000-{attachment:0>12}")
}

impl FakeJira {
    /// Takes this long for each 64 KB of a file.
    pub fn set_pace(&self, pace: Duration) {
        self.state.lock().unwrap().files.pace = pace;
    }

    /// Where Jira sends whoever asks for a file. An empty address is an answer without one.
    pub fn set_file_address(&self, address: &str) {
        self.state.lock().unwrap().files.address = Some(address.into());
    }

    /// Attaches a file as someone else, or as the account of the tests. Gives its id.
    pub fn put_file(&self, item: u64, name: &str, content: &str, author: &str) -> String {
        let mut state = self.state.lock().unwrap();
        let at = state.place(&item.to_string()).unwrap();
        let body = json!({"filename": name, "content": content, "author": author});
        let file = state.add_file(at, &body);
        file["id"].as_str().unwrap().into()
    }

    /// Name and content of each file of a work item.
    pub fn files(&self, item: u64) -> Vec<(String, String)> {
        let item = self.get_item(item);
        let state = self.state.lock().unwrap();
        let all = item["fields"]["attachment"]
            .as_array()
            .into_iter()
            .flatten();
        all.map(|file| {
            let bytes = &state.files.bytes[file["id"].as_str().unwrap()];
            let name = file["filename"].as_str().unwrap();
            (name.into(), String::from_utf8_lossy(bytes).into())
        })
        .collect()
    }

    /// The name and content in a form with one file. `None` when it doesn't come in whole.
    pub(super) fn read_file(&self, request: &mut Request) -> Option<Value> {
        let headers = request.headers();
        let header = |name: &'static str| {
            let found = headers.iter().find(|it| it.field.equiv(name))?;
            Some(found.value.as_str().to_string())
        };
        assert_eq!(header("X-Atlassian-Token")?, "no-check");
        let kind = header("Content-Type")?;
        let length: usize = header("Content-Length")?.parse().unwrap();
        let mut body = Vec::new();
        while body.len() < length {
            let pace = self.state.lock().unwrap().files.pace;
            std::thread::sleep(pace);
            let mut part = request.as_reader().take(64 * 1024);
            match part.read_to_end(&mut body) {
                Ok(read) if read > 0 => {}
                _ => return None,
            }
        }
        let line = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let body = String::from_utf8_lossy(&body);
        let (head, rest) = body.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with(&format!("--{line}\r\n")), "{head}");
        let name = head.split_once("name=\"file\"; filename=\"").unwrap().1;
        let content = rest.strip_suffix(&format!("\r\n--{line}--\r\n")).unwrap();
        Some(json!({"filename": name.split('"').next().unwrap(), "content": content}))
    }
}

impl State {
    pub(super) fn add_file(&mut self, at: usize, body: &Value) -> Value {
        self.last_id += 1;
        let id = (20_000 + self.last_id).to_string();
        let content = body["content"].as_str().unwrap().as_bytes().to_vec();
        let changes = |c: char| if r#"<>:/\|?*"#.contains(c) { '_' } else { c };
        let name = body["filename"].as_str().unwrap();
        let author = body["author"].as_str().unwrap_or(ACCOUNT_ID);
        let file = json!({
            "id": id, "filename": name.chars().map(changes).collect::<String>(),
            "size": content.len(), "author": {"accountId": author, "displayName": author},
            "created": Utc::now().format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string(),
        });
        self.files.bytes.insert(id, content);
        let all = &mut self.items[at]["fields"]["attachment"];
        match all.as_array_mut() {
            Some(all) => all.push(file.clone()),
            None => *all = json!([file]),
        }
        self.touch(at);
        file
    }

    pub(super) fn delete_file(&mut self, id: &str, known: bool) -> (u16, Value) {
        let has = |item: &Value| {
            let mut all = item["fields"]["attachment"]
                .as_array()
                .into_iter()
                .flatten();
            all.any(|file| file["id"] == *id)
        };
        let Some(at) = self.items.iter().position(has).filter(|_| known) else {
            return (404, json!({"errorMessages": ["The attachment is gone"]}));
        };
        let all = &mut self.items[at]["fields"]["attachment"];
        all.as_array_mut().unwrap().retain(|file| file["id"] != *id);
        self.touch(at);
        (204, Value::Null)
    }

    /// The file itself, or where it is.
    pub(super) fn content(&self, id: &str, is_itself: bool) -> Response<Cursor<Vec<u8>>> {
        let there = |item: &Value| {
            let mut all = item["fields"]["attachment"]
                .as_array()
                .into_iter()
                .flatten();
            all.any(|file| file["id"] == *id)
        };
        let bytes = self.files.bytes.get(id);
        let Some(bytes) = bytes.filter(|_| self.items.iter().any(there)) else {
            return Response::from_data("{}").with_status_code(404);
        };
        if is_itself {
            return Response::from_data(bytes.clone());
        }
        let usual = format!("https://media.example/file/{}/binary?token=x", media_id(id));
        let address = self.files.address.clone().unwrap_or(usual);
        let answer = Response::from_data("").with_status_code(303);
        match address.is_empty() {
            true => answer,
            false => answer.with_header(Header::from_bytes("Location", address).unwrap()),
        }
    }

    /// Jira takes a picture only on the work item that has its file.
    pub(super) fn check_pictures(&self, path: &str, body: &Value) -> Option<(u16, Value)> {
        let mut used = Vec::new();
        pictures(body, &mut used);
        let rest = path.strip_prefix("/rest/api/3/issue/").unwrap_or_default();
        let at = self.place(rest.split('/').next().unwrap());
        let files = at.and_then(|at| self.items[at]["fields"]["attachment"].as_array());
        let known: Vec<String> = files
            .into_iter()
            .flatten()
            .map(|file| media_id(file["id"].as_str().unwrap()))
            .collect();
        let all_there = used.iter().all(|id| known.contains(id));
        (!all_there).then(|| {
            (
                400,
                json!({"errorMessages": ["ATTACHMENT_VALIDATION_ERROR"]}),
            )
        })
    }
}

fn pictures(value: &Value, out: &mut Vec<String>) {
    if let Some("media" | "mediaInline") = value["type"].as_str()
        && let Some(id) = value["attrs"]["id"].as_str()
    {
        out.push(id.into());
    }
    match value {
        Value::Array(all) => all.iter().for_each(|it| pictures(it, out)),
        Value::Object(all) => all.values().for_each(|it| pictures(it, out)),
        _ => {}
    }
}
