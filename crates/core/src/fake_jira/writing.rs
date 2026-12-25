//! The part of the fake that knows one work item at a time: its status, person, rank and comments.

use std::collections::HashMap;

use chrono::Utc;
use serde_json::{Value, json};
use tiny_http::Method;

use super::{ACCOUNT_ID, FakeJira, State, Trouble, page};

/// The fields that the fake knows as the sprint, and as the estimate of every board.
pub const SPRINT: &str = "customfield_10020";
pub const ESTIMATE: &str = "customfield_10041";
/// The board that estimates in time.
pub const TIME_BOARD: &str = "70";

impl FakeJira {
    /// The moves that the workflow allows from a status.
    pub fn set_transitions(&self, status: &str, all: Vec<Value>) {
        let mut state = self.state.lock().unwrap();
        state.transitions.insert(status.into(), all);
    }

    /// What a new work item has when nobody fills it in. Its status always comes from here.
    pub fn set_defaults(&self, fields: Value) {
        self.state.lock().unwrap().defaults = fields;
    }

    /// Whether search doesn't know yet what was made here.
    pub fn search_is_behind(&self, behind: bool) {
        self.state.lock().unwrap().search_is_behind = behind;
    }

    /// Every work item that was made here.
    pub fn made(&self) -> Vec<Value> {
        let mut items = self.state.lock().unwrap().items.clone();
        items.retain(|item| !item["made_here"].is_null());
        items
    }

    /// For the next request that changes something.
    pub fn trouble(&self, trouble: Trouble) {
        self.state.lock().unwrap().troubles.push_back(trouble);
    }

    /// From now on, every path with this in it answers with an error. `None` ends it.
    pub fn break_path(&self, part: Option<(&str, u16)>) {
        self.state.lock().unwrap().broken = part.map(|(part, status)| (part.into(), status));
    }

    /// Runs `f` just before the next request that changes something is answered.
    pub fn before_write(&self, f: impl FnOnce(&FakeJira) + Send + 'static) {
        self.state.lock().unwrap().write_hook = Some(Box::new(f));
    }

    /// What a path of one work item answers when you are signed in, for what the fake doesn't
    /// make itself.
    pub fn set_full_answer(&self, path: &str, answer: Value) {
        let mut state = self.state.lock().unwrap();
        state.full_answers.insert(path.into(), answer);
    }

    /// The key a work item had before it moved to another space.
    pub fn set_old_key(&self, old: &str, id: u64) {
        let mut state = self.state.lock().unwrap();
        state.old_keys.insert(old.into(), id.to_string());
    }

    /// Method, path and body of every request that wanted to change something.
    pub fn writes(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().writes.clone()
    }

    /// A work item as it is in Jira now.
    pub fn get_item(&self, id: u64) -> Value {
        let state = self.state.lock().unwrap();
        state.items[state.place(&id.to_string()).unwrap()].clone()
    }

    /// Changes a field, as someone else would.
    pub fn set_field(&self, id: u64, field: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        let at = state.place(&id.to_string()).unwrap();
        state.items[at]["fields"][field] = value;
        state.touch(at);
    }

    /// Changes a field in a way that leaves no trace, as a change to a workflow does.
    pub fn set_field_quietly(&self, id: u64, field: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        let at = state.place(&id.to_string()).unwrap();
        state.items[at]["fields"][field] = value;
    }

    /// Saves what the last request asked for after all, as a slow Jira does.
    pub fn do_last_write(&self) {
        let mut state = self.state.lock().unwrap();
        let (line, body) = state.writes.last().unwrap().clone();
        let (method, path) = line.split_once(' ').unwrap();
        let method: Method = method.parse().unwrap();
        state
            .issue(&method, path, &HashMap::new(), &body, true)
            .unwrap();
    }
}

impl State {
    fn place(&self, id_or_key: &str) -> Option<usize> {
        let id_or_key = self.old_keys.get(id_or_key).map_or(id_or_key, |id| id);
        let mut items = self.items.iter();
        items.position(|item| item["id"] == id_or_key || item["key"] == id_or_key)
    }

    fn touch(&mut self, at: usize) {
        let now = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string();
        self.items[at]["fields"]["updated"] = json!(now);
    }

    /// Answers anything about one work item or its comments. `None` for other paths.
    pub(super) fn issue(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        body: &Value,
        known: bool,
    ) -> Option<(u16, Value)> {
        let not_found = (
            404,
            json!({"errorMessages": ["Issue does not exist or you do not have permission to see it."]}),
        );
        if path == "/rest/agile/1.0/issue/rank" {
            return Some(match known {
                true => self.rank(body),
                false => (401, json!({})),
            });
        }
        if path == "/rest/api/3/comment/list" {
            let ids = body["ids"].as_array().unwrap();
            assert!(!ids.is_empty() && ids.len() <= 1000);
            let found = ids.iter().filter_map(|id| {
                let id = id.to_string();
                let properties = self.properties.get(&id).cloned().unwrap_or(json!([]));
                known.then(|| json!({"id": id, "properties": properties}))
            });
            return Some((200, json!({"values": found.collect::<Vec<_>>()})));
        }
        if let Some(id) = path.strip_prefix("/rest/agile/1.0/issue/") {
            let id = id.strip_suffix("/estimation").unwrap();
            let in_time = query["boardId"] == TIME_BOARD;
            let Some(at) = self.place(id).filter(|_| known) else {
                return Some(not_found);
            };
            if in_time {
                if *method == Method::Put {
                    let value = json!({"originalEstimate": body["value"]});
                    self.put_field(at, "timetracking", &value);
                    self.touch(at);
                }
                let value = &self.items[at]["fields"]["timeoriginalestimate"];
                return Some((200, json!({"value": value})));
            }
            if *method == Method::Put {
                let value = body["value"]
                    .as_str()
                    .map(|text| text.parse::<f64>().unwrap());
                self.items[at]["fields"][ESTIMATE] = json!(value);
                self.touch(at);
            }
            let value = self.items[at]["fields"][ESTIMATE].clone();
            return Some((200, json!({"fieldId": ESTIMATE, "value": value})));
        }
        if path == "/rest/api/3/issue" {
            return Some(match known {
                true => self.make(body),
                false => (401, json!({})),
            });
        }
        let rest = path.strip_prefix("/rest/api/3/issue/")?;
        // About forms, not about a work item.
        if rest.starts_with("createmeta/") {
            return None;
        }
        if rest == "bulkfetch" {
            return None;
        }
        if let Some(answer) = self.full_answers.get(path).filter(|_| known) {
            return Some((200, answer.clone()));
        }
        let parts: Vec<&str> = rest.split('/').collect();
        let Some(at) = self.place(parts[0]).filter(|_| known) else {
            return Some(not_found);
        };
        let answer = match (method, &parts[1..]) {
            (Method::Get, []) => {
                let item = &self.items[at];
                let mut answer = json!({"id": item["id"], "key": item["key"]});
                for field in query["fields"].split(',') {
                    answer["fields"][field] = item["fields"][field].clone();
                }
                if query.get("expand").is_some_and(|it| it == "transitions") {
                    answer["transitions"] = self.moves(at);
                }
                (200, answer)
            }
            (Method::Get, ["editmeta"]) => (200, self.items[at]["editmeta"].clone()),
            (Method::Put, []) => {
                for (field, value) in body["fields"].as_object().into_iter().flatten() {
                    self.put_field(at, field, value);
                }
                for (field, acts) in body["update"].as_object().into_iter().flatten() {
                    let list = &mut self.items[at]["fields"][field];
                    let mut all = list.as_array().cloned().unwrap_or_default();
                    let is = |a: &Value, b: &Value| {
                        a == b || (a["id"] == b["id"] && a["id"] != Value::Null)
                    };
                    for act in acts.as_array().unwrap() {
                        let (name, value) = act.as_object().unwrap().iter().next().unwrap();
                        all.retain(|it| !is(it, value));
                        if name == "add" {
                            all.push(value.clone());
                        }
                    }
                    *list = json!(all);
                }
                self.touch(at);
                (204, Value::Null)
            }
            (Method::Get, ["transitions"]) => (200, json!({"transitions": self.moves(at)})),
            (Method::Post, ["transitions"]) => {
                let status = self.items[at]["fields"]["status"]["id"].clone();
                let all = self.transitions.get(status.as_str().unwrap());
                let mut all = all.into_iter().flatten();
                let Some(chosen) = all.find(|it| it["id"] == body["transition"]["id"]) else {
                    return Some((400, json!({"errorMessages": ["This move isn't there"]})));
                };
                let to = chosen["to"].clone();
                self.items[at]["fields"]["status"] = to;
                for (field, value) in body["fields"].as_object().into_iter().flatten() {
                    self.items[at]["fields"][field] = value.clone();
                }
                self.touch(at);
                (204, Value::Null)
            }
            (Method::Put, ["assignee"]) => {
                let id = body["accountId"].as_str();
                self.items[at]["fields"]["assignee"] = id.map_or(
                    Value::Null,
                    |id| json!({"accountId": id, "displayName": id}),
                );
                self.touch(at);
                (204, Value::Null)
            }
            (Method::Get, ["comment"]) => {
                let comments = &self.items[at]["fields"]["comment"]["comments"];
                let mut comments = comments.as_array().unwrap().clone();
                if query
                    .get("orderBy")
                    .is_some_and(|order| order == "-created")
                {
                    comments.reverse();
                }
                let mut answer = page(&comments, query, 100);
                answer["comments"] = answer["values"].take();
                (200, answer)
            }
            (Method::Post, ["comment"]) => {
                self.last_id += 1;
                let id = (100_000 + self.last_id).to_string();
                let comment = comment(&id, ACCOUNT_ID, body["body"].clone());
                self.properties.insert(id, body["properties"].clone());
                self.comments(at).push(comment.clone());
                self.touch(at);
                (201, comment)
            }
            (_, ["comment", id]) => {
                let all = self.comments(at);
                let Some(place) = all.iter().position(|comment| comment["id"] == *id) else {
                    return Some((404, json!({"errorMessages": ["Can not find a comment"]})));
                };
                match method {
                    Method::Get => (200, all[place].clone()),
                    Method::Put => {
                        let visibility = &body["visibility"];
                        if visibility["value"].is_string() && visibility["identifier"].is_string() {
                            return Some((400, json!({"errorMessages": ["One of them"]})));
                        }
                        all[place]["body"] = body["body"].clone();
                        // Like the real one: what isn't sent is gone.
                        all[place]["visibility"] = body["visibility"].clone();
                        let comment = all[place].clone();
                        self.touch(at);
                        (200, comment)
                    }
                    Method::Delete => {
                        all.remove(place);
                        self.touch(at);
                        (204, Value::Null)
                    }
                    other => panic!("the fake doesn't know {other} for a comment"),
                }
            }
            (method, _) => panic!("the fake doesn't know {method} {path}"),
        };
        Some(answer)
    }

    /// Makes a work item. A field that isn't a real value is the mistake of whoever sent it.
    fn make(&mut self, body: &Value) -> (u16, Value) {
        self.last_id += 1;
        let id = (1000 + self.last_id).to_string();
        let mut item = super::item(1000 + self.last_id, chrono::Duration::zero());
        item["made_here"] = json!(true);
        item["fields"]["created"] = item["fields"]["updated"].clone();
        item["fields"]["creator"] = json!({"accountId": ACCOUNT_ID, "displayName": "Sam Sample"});
        for (field, value) in self.defaults.as_object().into_iter().flatten() {
            item["fields"][field] = value.clone();
        }
        let answer = json!({"id": id, "key": item["key"]});
        self.items.push(item);
        let at = self.items.len() - 1;
        for (field, value) in body["fields"].as_object().unwrap() {
            match &**field {
                "project" => assert_eq!(value["id"], "1"),
                _ => self.put_field(at, field, value),
            }
        }
        self.properties.insert(id, body["properties"].clone());
        (201, answer)
    }

    /// Does what Jira does besides keeping the value.
    fn put_field(&mut self, at: usize, field: &str, value: &Value) {
        let fields = &mut self.items[at]["fields"];
        match field {
            SPRINT => {
                let old = fields[SPRINT].as_array().cloned().unwrap_or_default();
                let mut sprints = old;
                sprints.retain(|sprint| sprint["state"] == "closed");
                if let Some(id) = value.as_u64() {
                    sprints.push(sprint(id, "active"));
                }
                fields[SPRINT] = json!(sprints);
            }
            "timetracking" => {
                let seconds = |name: &str| {
                    let minutes = value[name].as_str()?.strip_suffix('m').unwrap();
                    Some(minutes.parse::<i64>().unwrap() * 60)
                };
                if let Some(original) = seconds("originalEstimate") {
                    fields["timeoriginalestimate"] = json!(original);
                    if fields["timeestimate"].is_null() {
                        fields["timeestimate"] = json!(original);
                    }
                }
                if let Some(left) = seconds("remainingEstimate") {
                    fields["timeestimate"] = json!(left);
                    if fields["timeoriginalestimate"].is_null() {
                        fields["timeoriginalestimate"] = json!(left);
                    }
                }
            }
            _ => fields[field] = value.clone(),
        }
    }

    /// The transitions of a work item in the status it has now.
    pub(super) fn moves(&self, at: usize) -> Value {
        let status = &self.items[at]["fields"]["status"]["id"];
        json!(self.transitions.get(status.as_str().unwrap_or_default()))
    }

    fn comments(&mut self, at: usize) -> &mut Vec<Value> {
        let comments = &mut self.items[at]["fields"]["comment"]["comments"];
        comments.as_array_mut().unwrap()
    }

    /// The rank says next to which work item it was put.
    fn rank(&mut self, body: &Value) -> (u16, Value) {
        let place = ["rankBeforeIssue", "rankAfterIssue"]
            .iter()
            .find_map(|side| Some(format!("{side} {}", body[side].as_str()?)));
        let place = place.unwrap();
        let next_to = place.split_once(' ').unwrap().1;
        if self.place(next_to).is_none() {
            return (
                400,
                json!({"errorMessages": ["The issue to rank by is gone"]}),
            );
        }
        let field = format!("customfield_{}", body["rankCustomFieldId"]);
        for id in body["issues"].as_array().unwrap() {
            let id = id.as_str().unwrap();
            let Some(at) = self.place(id) else {
                let entry = json!({"issueId": id, "status": 404, "errors": ["It can't be ranked"]});
                return (207, json!({"entries": [entry]}));
            };
            self.items[at]["fields"][&field] = json!(place);
            self.touch(at);
        }
        (204, Value::Null)
    }
}

/// A sprint as work items have it.
pub fn sprint(id: u64, state: &str) -> Value {
    json!({"id": id, "name": format!("Sprint {id}"), "state": state, "boardId": 7})
}

/// A comment made now.
pub fn comment(id: &str, author: &str, body: Value) -> Value {
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string();
    json!({
        "id": id, "body": body, "created": now, "updated": now,
        "author": {"accountId": author, "displayName": author},
    })
}
