//! What is in databases. Reading is as the test site does it. Writing comes from the documentation,
//! because that site takes no part in the early access.

use std::collections::{HashSet, VecDeque};

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{Answer, Ask, FakeWiki, State, pages::doc};

/// What can be written, and what an empty one looks like.
const WRITABLE: [&str; 5] = ["text", "number", "checkbox", "date", "select"];

#[derive(Default)]
pub(super) struct Database {
    /// `None` until Confluence gives them.
    fields: Option<Vec<Value>>,
    /// What Confluence knows of them.
    all_fields: Vec<Value>,
    entries: Vec<Value>,
    /// What reading saw at which moment, from old to new. Empty when it isn't behind.
    seen: VecDeque<(DateTime<Utc>, Vec<Value>)>,
}

impl FakeWiki {
    /// One that someone opened in a browser, with fields such as `("name", "text")`.
    pub fn database(&self, under: u64, title: &str, fields: &[(&str, &str)]) -> u64 {
        let id = self.closed_database(under, title);
        let fields: Vec<Value> = fields
            .iter()
            .map(|(id, kind)| {
                let settings = match *kind {
                    "select" => {
                        json!({"options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}]})
                    }
                    "date" => json!({"includesTime": false}),
                    _ => json!({}),
                };
                json!({"id": id, "name": id, "description": "", "type": kind, "settings": settings})
            })
            .collect();
        let new = Database {
            fields: Some(fields.clone()),
            all_fields: fields,
            ..Database::default()
        };
        self.state().databases.insert(id, new);
        id
    }

    /// One that nobody ever opened in a browser.
    pub fn closed_database(&self, under: u64, title: &str) -> u64 {
        self.add("database", under, title, doc(&[]))
    }

    /// The site takes part in the early access for changing entries.
    pub fn takes_entries(&self) {
        self.state().takes_entries = true;
    }

    /// Whether Confluence gives the fields already.
    pub fn gives_fields(&self, id: u64, gives: bool) {
        let mut state = self.state();
        let it = state.databases.get_mut(&id).unwrap();
        it.fields = gives.then(|| it.all_fields.clone());
    }

    /// Someone takes a field out of the database, with what is in it.
    pub fn remove_field(&self, id: u64, field: &str) {
        let mut state = self.state();
        let it = state.databases.get_mut(&id).unwrap();
        it.all_fields.retain(|it| it["id"] != field);
        it.fields = Some(it.all_fields.clone());
        for entry in &mut it.entries {
            entry["values"].as_object_mut().unwrap().remove(field);
        }
    }

    /// Someone adds an entry at this place, and gives cells such as `("name", json!("Oak"))`.
    pub fn entry(&self, id: u64, place: usize, cells: &[(&str, Value)]) -> String {
        let mut state = self.state();
        let entry = state.new_entry(id);
        let it = state.databases.get_mut(&id).unwrap();
        let mut json = it.blank(&entry);
        for (field, value) in cells {
            json["values"][field] = it.cell(field, value.clone());
        }
        let place = place.min(it.entries.len());
        it.entries.insert(place, json);
        state.remember_entries(id);
        entry
    }

    /// Someone else changes a cell in the browser.
    pub fn set_cell(&self, id: u64, entry: &str, field: &str, value: Value) {
        let mut state = self.state();
        let it = state.databases.get_mut(&id).unwrap();
        let cell = it.cell(field, value);
        let mut entries = it.entries.iter_mut();
        let entry = entries.find(|it| it["id"] == entry).unwrap();
        entry["values"][field] = cell;
        state.remember_entries(id);
    }

    pub fn move_entry(&self, id: u64, from: usize, to: usize) {
        let mut state = self.state();
        let it = state.databases.get_mut(&id).unwrap();
        let entry = it.entries.remove(from);
        it.entries.insert(to, entry);
        state.remember_entries(id);
    }

    pub fn remove_entry(&self, id: u64, entry: &str) {
        let mut state = self.state();
        let it = state.databases.get_mut(&id).unwrap();
        it.entries.retain(|it| it["id"] != entry);
        state.remember_entries(id);
    }

    /// What is in this field, from top to bottom, whatever reading still gives.
    pub fn cells(&self, id: u64, field: &str) -> Vec<Value> {
        let state = self.state();
        let entries = state.databases[&id].entries.iter();
        let cells = entries.map(|it| &it["values"][field]);
        cells
            .map(|it| it.get("plain").unwrap_or(&it["value"]).clone())
            .collect()
    }

    /// Reading entries is this much behind from now on.
    pub fn entries_lag(&self, lag: std::time::Duration) {
        let mut state = self.state();
        state.entries_lag = chrono::Duration::from_std(lag).unwrap();
        for it in state.databases.values_mut() {
            it.seen = [(DateTime::<Utc>::MIN_UTC, it.entries.clone())].into();
        }
    }
}

impl Database {
    fn kind(&self, field: &str) -> Option<&str> {
        let field = self.all_fields.iter().find(|it| it["id"] == field)?;
        field["type"].as_str()
    }

    fn cell(&self, field: &str, value: Value) -> Value {
        let kind = self.kind(field).unwrap();
        match kind {
            "text" => json!({"type": kind, "plain": value, "rich": null}),
            _ => json!({"type": kind, "value": value}),
        }
    }

    fn blank(&self, id: &str) -> Value {
        let ids = self.all_fields.iter().map(|it| it["id"].as_str().unwrap());
        let cells = ids.map(|it| (it.to_string(), self.cell(it, Value::Null)));
        let cells: serde_json::Map<_, _> = cells.collect();
        json!({"id": id, "databaseId": "1", "values": cells})
    }

    /// What a value of a request becomes, or the code of what is wrong with it.
    fn written(&self, field: &str, value: &Value) -> Result<Value, &'static str> {
        let kind = self.kind(field).ok_or("UNKNOWN_FIELD")?;
        if !WRITABLE.contains(&kind) {
            return Err("FIELD_NOT_WRITABLE");
        }
        let name = if kind == "text" { "plain" } else { "value" };
        let object = value.as_object().ok_or("INVALID_REQUEST")?;
        if object.keys().any(|it| it != "type" && it != name) || !object.contains_key(name) {
            return Err("INVALID_REQUEST");
        }
        let it = &value[name];
        let is_right = match kind {
            _ if value["type"] != kind => false,
            _ if it.is_null() => true,
            "text" => it
                .as_str()
                .is_some_and(|it| it.encode_utf16().count() <= 100_000),
            "number" => it.as_str().is_some_and(is_number),
            "checkbox" => it.is_boolean(),
            "date" => it.is_string(),
            _ => it.as_array().is_some_and(|all| {
                all.iter().all(|it| {
                    let is_bare = it.as_object().is_some_and(|it| it.len() == 1);
                    is_bare && self.option(field, &it["id"]).is_some()
                })
            }),
        };
        if !is_right {
            return Err("INVALID_FIELD_VALUE");
        }
        let it = match kind {
            "select" if !it.is_null() => {
                let all = it.as_array().unwrap().iter();
                all.filter_map(|it| self.option(field, &it["id"])).collect()
            }
            _ => it.clone(),
        };
        Ok(self.cell(field, if it == "" { Value::Null } else { it }))
    }

    fn option(&self, field: &str, id: &Value) -> Option<Value> {
        let field = self.all_fields.iter().find(|it| it["id"] == field)?;
        let mut all = field["settings"]["options"].as_array()?.iter();
        all.find(|it| it["id"] == *id).cloned()
    }
}

/// `^-?(0|[1-9][0-9]*)(\.[0-9]+)?$`
fn is_number(text: &str) -> bool {
    let text = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let is_digits = |it: &str| !it.is_empty() && it.bytes().all(|it| it.is_ascii_digit());
    is_digits(whole) && is_digits(part) && (whole == "0" || !whole.starts_with('0'))
}

fn refusal(status: u16, code: &str, title: &str, detail: &str) -> Answer {
    let one = json!({"status": status, "code": code, "title": title, "detail": detail});
    (status, json!({"errors": [one]}))
}

impl State {
    fn new_entry(&mut self, database: u64) -> String {
        let id = self.new_id();
        format!("{id:08x}-0000-4000-8000-{database:012x}")
    }

    fn remember_entries(&mut self, id: u64) {
        let now = self.now;
        if !self.entries_lag.is_zero()
            && let Some(it) = self.databases.get_mut(&id)
        {
            it.seen.push_back((now, it.entries.clone()));
        }
    }

    /// As reading has them now.
    fn entries_seen(&self, id: u64) -> &[Value] {
        let it = &self.databases[&id];
        let until = self.now - self.entries_lag;
        let seen = it.seen.iter().rfind(|(at, _)| *at <= until);
        seen.map_or(&it.entries, |(_, all)| all)
    }

    pub(super) fn databases(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        let ["v2", "databases", id, part, rest @ ..] = path.as_slice() else {
            return None;
        };
        if method != "GET" && *part == "entries" && !self.takes_entries {
            return Some(refusal(
                403,
                "FEATURE_NOT_ENABLED",
                "Feature not enabled",
                "The Database Write API is currently in early access and is not enabled for this site.",
            ));
        }
        let id: u64 = id.parse().ok()?;
        // `tree.rs` answers for one that nobody opened.
        self.databases.get(&id)?;
        let is_current = self
            .contents
            .get(&id)
            .is_some_and(|it| it.status == "current");
        let not_found = || {
            refusal(
                404,
                "DATABASE_NOT_FOUND",
                "Database not found",
                "The requested database does not exist or you do not have permission to view it.",
            )
        };
        if !is_current || !self.can_see(id, ask.who()) {
            return Some(not_found());
        }
        Some(match (method, *part, rest) {
            ("GET", "fields", []) => match self.databases[&id].fields.clone() {
                Some(fields) => self.numbered(ask, fields),
                None => not_found(),
            },
            ("GET", "views", []) => self.numbered(
                ask,
                vec![json!({"id": "v", "name": "View 1", "type": "table"})],
            ),
            ("GET", "entries", []) => self.numbered(ask, self.entries_seen(id).to_vec()),
            ("GET", "entries", [entry]) => {
                let mut all = self.entries_seen(id).iter();
                match all.find(|it| it["id"] == *entry) {
                    Some(it) => (200, it.clone()),
                    None => refusal(
                        404,
                        "ENTRY_NOT_FOUND",
                        "Entry not found",
                        &format!("Entry \"{entry}\" does not exist in database \"{id}\"."),
                    ),
                }
            }
            ("POST" | "PATCH", "entries", []) => {
                if !self
                    .may(id, ask.who())
                    .iter()
                    .any(|it| it["operation"] == "update")
                {
                    return Some(not_found());
                }
                match self.write_entries(id, method == "POST", &ask.body) {
                    Ok(answer) => {
                        self.remember_entries(id);
                        (200, answer)
                    }
                    Err("ENTRY_NOT_FOUND") => {
                        refusal(404, "ENTRY_NOT_FOUND", "Entry not found", "")
                    }
                    Err(code) => refusal(400, code, "Invalid request", ""),
                }
            }
            _ => return None,
        })
    }

    /// All of it or nothing.
    fn write_entries(
        &mut self,
        id: u64,
        is_new: bool,
        body: &Value,
    ) -> Result<Value, &'static str> {
        let all = body["entries"].as_array().ok_or("INVALID_REQUEST")?;
        if !(1..=100).contains(&all.len()) {
            return Err("INVALID_ENTRY_COUNT");
        }
        let mut entries = self.databases[&id].entries.clone();
        let (mut results, mut seen) = (Vec::new(), HashSet::new());
        for (index, one) in all.iter().enumerate() {
            let values = one["values"].as_object().filter(|it| !it.is_empty());
            let values = values.ok_or("INVALID_REQUEST")?;
            let entry = match is_new {
                true => self.new_entry(id),
                false => one["id"].as_str().ok_or("INVALID_REQUEST")?.to_string(),
            };
            if !seen.insert(entry.clone()) {
                return Err("DUPLICATE_ENTRY_ID");
            }
            let database = &self.databases[&id];
            if is_new {
                entries.push(database.blank(&entry));
            }
            let mut old = entries.iter_mut();
            let old = old.find(|it| it["id"] == *entry).ok_or("ENTRY_NOT_FOUND")?;
            for (field, value) in values {
                old["values"][field] = database.written(field, value)?;
            }
            results.push(json!({"index": index, "id": entry}));
        }
        self.databases.get_mut(&id).unwrap().entries = entries;
        Ok(json!({"results": results, "_links": {"base": self.base()}}))
    }
}
