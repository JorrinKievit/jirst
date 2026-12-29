//! The part of the fake that knows one work item at a time: its status, person, rank and comments.

use std::collections::HashMap;

use chrono::Utc;
use serde_json::{Value, json};
use tiny_http::Method;

use super::{ACCOUNT_ID, FakeJira, State, Trouble, page};
use crate::model::RefKind;

/// The fields that the fake knows as the sprint, and as the estimate of every board.
pub const SPRINT: &str = "customfield_10020";
pub const ESTIMATE: &str = "customfield_10041";
/// The colour and "Epic Status" of an epic.
pub const COLOUR: &str = "customfield_10017";
pub const EPIC_STATUS: &str = "customfield_10012";
/// The request type, which only a request from a customer has.
pub const REQUEST: &str = "customfield_10010";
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

    /// Jira gives internal notes back as if the customer can see them.
    pub fn show_notes(&self) {
        self.state.lock().unwrap().shows_notes = true;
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
            .issue(
                &method,
                path,
                &HashMap::from([("adjustEstimate".into(), "auto".into())]),
                &body,
                true,
            )
            .unwrap();
    }
}

impl State {
    pub(super) fn place(&self, id_or_key: &str) -> Option<usize> {
        let id_or_key = self.old_keys.get(id_or_key).map_or(id_or_key, |id| id);
        let mut items = self.items.iter();
        items.position(|item| item["id"] == id_or_key || item["key"] == id_or_key)
    }

    pub(super) fn touch(&mut self, at: usize) {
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
        if *method == Method::Post
            && let Some(path) = path.strip_prefix("/rest/agile/1.0/")
        {
            let answer = match path.split('/').collect::<Vec<_>>()[..] {
                ["sprint", id, "issue"] => {
                    Some(self.go_to_sprint(json!(id.parse::<u64>().ok()), body))
                }
                ["backlog", "issue"] => Some(self.go_to_sprint(Value::Null, body)),
                ["board" | "backlog", _, "issue"] => Some(match self.moved(body) {
                    Ok(_) => (204, Value::Null),
                    Err(refused) => refused,
                }),
                ["epic", id] => Some(self.epic(id, body)),
                _ => None,
            };
            if let Some(answer) = answer {
                return Some(if known { answer } else { (401, json!({})) });
            }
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
        if let Some(id) = path.strip_prefix("/rest/api/3/attachment/")
            && *method == Method::Delete
        {
            return Some(self.delete_file(id, known));
        }
        if let Some(refused) = self.check_pictures(path, body) {
            return Some(refused);
        }
        if path == "/rest/api/3/issue" {
            return Some(match known {
                true => self.make(body),
                false => (401, json!({})),
            });
        }
        if let Some(rest) = path.strip_prefix("/rest/api/3/issueLink") {
            // That is the list of kinds.
            if rest == "Type" {
                return None;
            }
            return Some(match known {
                true => self.link(method, rest.trim_start_matches('/'), body),
                false => not_found,
            });
        }
        if known && let Some(answer) = self.lifecycle(method, path, body) {
            return Some(answer);
        }
        if let Some(rest) = path.strip_prefix("/rest/servicedeskapi/request/") {
            let at = rest.strip_suffix("/comment").and_then(|id| self.place(id));
            let is_request = |at: &usize| !self.items[*at]["fields"][REQUEST].is_null();
            let Some(at) = at.filter(is_request).filter(|_| known) else {
                return Some((404, json!({"errorMessage": "No such request"})));
            };
            assert_eq!(*method, Method::Post);
            let text = body["body"].as_str().unwrap().replace('\\', "");
            let mut comment = self.new_comment(at, crate::service::as_document(&text));
            let is_public = body["public"].as_bool().unwrap() || self.shows_notes;
            comment["jsdPublic"] = json!(is_public);
            *self.comments(at).last_mut().unwrap() = comment.clone();
            return Some((201, json!({"id": comment["id"], "public": is_public})));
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
            (Method::Delete, []) => self.delete_item(at, query.contains_key("deleteSubtasks")),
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
            (Method::Post, ["attachments"]) => (200, json!([self.add_file(at, body)])),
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
                let parent = &body["parentId"];
                if !parent.is_null() {
                    let id = parent.to_string();
                    let is_first = |it: &Value| it["id"] == id && it["parentId"].is_null();
                    if !self.comments(at).iter().any(is_first) {
                        let gone = json!({"errorMessages": ["The parent comment isn't found"]});
                        return Some((400, gone));
                    }
                }
                let mut comment = self.new_comment(at, body["body"].clone());
                if !parent.is_null() {
                    comment["parentId"] = parent.clone();
                    *self.comments(at).last_mut().unwrap() = comment.clone();
                }
                let id = comment["id"].as_str().unwrap().to_string();
                self.properties.insert(id, body["properties"].clone());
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
            (Method::Get, ["changelog"]) => {
                let all = self.items[at]["changelog"].as_array().cloned();
                (200, page(&all.unwrap_or_default(), query, 100))
            }
            (_, ["worklog", ..]) => self.worklog(at, method, parts.get(2).copied(), query, body),
            (_, ["remotelink", ..]) => self.web_link(at, method, parts.get(2).copied(), body),
            (Method::Post, ["notify"]) => (204, Value::Null),
            (_, ["watchers" | "votes"]) => {
                let (field, mine, count) = match parts[1] {
                    "votes" => ("votes", "hasVoted", "votes"),
                    _ => ("watches", "isWatching", "watchCount"),
                };
                let id = body.as_str().or(query.get("accountId").map(|id| &**id));
                let id = id.unwrap_or(ACCOUNT_ID);
                let all = &mut self.items[at][parts[1]];
                let mut people = all.as_array().cloned().unwrap_or_default();
                if *method != Method::Get {
                    people.retain(|it| it["accountId"] != *id);
                }
                if *method == Method::Post {
                    people.push(json!({"accountId": id, "displayName": id}));
                }
                *all = json!(people);
                let is_mine = people.iter().any(|it| it["accountId"] == ACCOUNT_ID);
                // Like the real one, this doesn't count as a change.
                self.items[at]["fields"][field] = json!({count: people.len(), mine: is_mine});
                let name = if parts[1] == "votes" {
                    "voters"
                } else {
                    "watchers"
                };
                match method {
                    Method::Get => (200, json!({name: people})),
                    _ => (204, Value::Null),
                }
            }
            (method, _) => panic!("the fake doesn't know {method} {path}"),
        };
        Some(answer)
    }

    /// Links between two work items. Both have them, with the same id.
    fn link(&mut self, method: &Method, id: &str, body: &Value) -> (u16, Value) {
        if *method == Method::Post {
            let ends = ["inwardIssue", "outwardIssue"];
            let places = ends.map(|end| self.place(body[end]["id"].as_str().unwrap()));
            let [Some(inward), Some(outward)] = places else {
                return (404, json!({"errorMessages": ["The work item is gone"]}));
            };
            let kinds = &self.references[&RefKind::LinkType];
            let kind = kinds.iter().find(|it| it["id"] == body["type"]["id"]);
            let kind = kind.unwrap().clone();
            self.last_id += 1;
            let id = (200_000 + self.last_id).to_string();
            for (at, other, end) in [(inward, outward, ends[1]), (outward, inward, ends[0])] {
                let shown = json!({
                    "id": self.items[other]["id"], "key": self.items[other]["key"],
                    "fields": {"summary": self.items[other]["fields"]["summary"]},
                });
                let links = &mut self.items[at]["fields"]["issuelinks"];
                let mut all = links.as_array().cloned().unwrap_or_default();
                let is_there =
                    |it: &Value| it["type"]["id"] == kind["id"] && it[end]["id"] == shown["id"];
                if !all.iter().any(is_there) {
                    all.push(json!({"id": id, "type": kind, end: shown}));
                    *links = json!(all);
                    self.touch(at);
                }
            }
            return (201, Value::Null);
        }
        let mut found = false;
        for at in 0..self.items.len() {
            let Some(links) = self.items[at]["fields"]["issuelinks"].as_array_mut() else {
                continue;
            };
            if links.iter().any(|link| link["id"] == id) {
                found = true;
                if *method == Method::Delete {
                    links.retain(|link| link["id"] != id);
                    self.touch(at);
                }
            }
        }
        match found {
            true => (200, json!({"id": id})),
            false => (404, json!({"errorMessages": ["No such link"]})),
        }
    }

    fn web_link(
        &mut self,
        at: usize,
        method: &Method,
        id: Option<&str>,
        body: &Value,
    ) -> (u16, Value) {
        let all = self.items[at]["remotelink"].as_array().cloned();
        let mut all = all.unwrap_or_default();
        let place = match id {
            Some(id) => all
                .iter()
                .position(|it| it["id"].as_u64() == id.parse().ok()),
            None => {
                let same =
                    |it: &Value| !it["globalId"].is_null() && it["globalId"] == body["globalId"];
                all.iter().position(same)
            }
        };
        if id.is_some() && place.is_none() {
            return (404, json!({"errorMessages": ["No such web link"]}));
        }
        let global_id = body["globalId"].as_str().unwrap_or_default();
        if global_id.len() > 255 {
            return (400, json!({"errors": {"globalId": "Too long"}}));
        }
        let answer = match (method, place) {
            (Method::Get, None) => return (200, json!(all)),
            (Method::Get, Some(place)) => return (200, all[place].clone()),
            (Method::Delete, Some(place)) => {
                all.remove(place);
                (204, Value::Null)
            }
            (_, place) => {
                self.last_id += 1;
                let id = place.map_or(json!(300_000 + self.last_id), |at| all[at]["id"].clone());
                // Like the real one: what isn't sent is gone.
                let mut link = body.clone();
                link["id"] = id.clone();
                match place {
                    Some(place) => all[place] = link,
                    None => all.push(link),
                }
                (201, json!({"id": id}))
            }
        };
        self.items[at]["remotelink"] = json!(all);
        self.touch(at);
        answer
    }

    /// Counts the way Jira does.
    fn worklog(
        &mut self,
        at: usize,
        method: &Method,
        id: Option<&str>,
        query: &HashMap<String, String>,
        body: &Value,
    ) -> (u16, Value) {
        let fields = &mut self.items[at]["fields"];
        let all = fields["worklog"]["worklogs"].as_array().cloned();
        let mut all = all.unwrap_or_default();
        let place = id.map(|id| all.iter().position(|it| it["id"] == *id));
        if place == Some(None) {
            return (404, json!({"errorMessages": ["No such entry"]}));
        }
        let place = place.flatten();
        if *method == Method::Get {
            let Some(place) = place else {
                let mut answer = page(&all, query, 5000);
                answer["worklogs"] = answer["values"].take();
                return (200, answer);
            };
            return (200, all[place].clone());
        }
        let seconds = |entry: &Value| entry["timeSpentSeconds"].as_i64().unwrap();
        assert!(
            body["timeSpent"].is_null(),
            "in some languages 1.5h is 15 hours"
        );
        let (more, answer) = match place {
            Some(place) if *method == Method::Delete => {
                (-seconds(&all.remove(place)), (204, Value::Null))
            }
            Some(place) => {
                let more = seconds(body) - seconds(&all[place]);
                let entry = &mut all[place];
                for name in ["timeSpentSeconds", "started", "comment"] {
                    // Without a note, the old one stays.
                    if !body[name].is_null() {
                        entry[name] = body[name].clone();
                    }
                }
                entry["visibility"] = body["visibility"].clone();
                (more, (200, entry.clone()))
            }
            None => {
                self.last_id += 1;
                let id = (400_000 + self.last_id).to_string();
                let mut entry = comment(&id, ACCOUNT_ID, Value::Null);
                entry.as_object_mut().unwrap().remove("body");
                for name in ["timeSpentSeconds", "started", "comment", "properties"] {
                    if !body[name].is_null() {
                        entry[name] = body[name].clone();
                    }
                }
                all.push(entry.clone());
                (seconds(body), (201, entry))
            }
        };
        fields["worklog"] = json!({"worklogs": all, "total": all.len()});
        fields["timespent"] = json!(fields["timespent"].as_i64().unwrap_or(0) + more);
        let left = fields["timeestimate"].as_i64();
        fields["timeestimate"] = match &*query["adjustEstimate"] {
            "auto" => json!((left.unwrap_or(0) - more).max(0)),
            "leave" => json!(left),
            "new" => {
                let minutes = query["newEstimate"].strip_suffix('m').unwrap();
                json!(minutes.parse::<i64>().unwrap() * 60)
            }
            other => panic!("the fake doesn't know adjustEstimate={other}"),
        };
        self.touch(at);
        answer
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
            // Jira takes only the id, and gives it back in an object.
            super::PROJECT => {
                fields[field] = value.as_str().map_or(Value::Null, |id| json!({"id": id}));
            }
            SPRINT => {
                let old = fields[SPRINT].as_array().cloned().unwrap_or_default();
                let mut sprints = old;
                sprints.retain(|sprint| sprint["state"] == "closed");
                if let Some(id) = value.as_u64() {
                    let all = self.references.get(&RefKind::Sprint).into_iter().flatten();
                    let known = all.into_iter().find(|it| it["id"] == id);
                    let state = known.and_then(|it| it["state"].as_str());
                    sprints.push(sprint(id, state.unwrap_or("active")));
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

    fn new_comment(&mut self, at: usize, body: Value) -> Value {
        self.last_id += 1;
        let id = (100_000 + self.last_id).to_string();
        let mut comment = comment(&id, ACCOUNT_ID, body);
        comment["jsdPublic"] = json!(true);
        self.comments(at).push(comment.clone());
        self.touch(at);
        comment
    }

    fn comments(&mut self, at: usize) -> &mut Vec<Value> {
        let comments = &mut self.items[at]["fields"]["comment"]["comments"];
        comments.as_array_mut().unwrap()
    }

    /// The places of the work items to move. Like the real one, it does nothing when one is gone.
    fn moved(&self, body: &Value) -> Result<Vec<usize>, (u16, Value)> {
        let ids = body["issues"].as_array().unwrap();
        assert!(ids.len() <= 50, "Jira takes at most 50");
        let mut places = Vec::new();
        for id in ids {
            let id = id.as_str().unwrap();
            let gone = json!({"errorMessages": [], "errors": {id: "The issue does not exist"}});
            places.push(self.place(id).ok_or((400, gone))?);
        }
        Ok(places)
    }

    /// Sub-tasks go along, and don't count as changed.
    fn go_to_sprint(&mut self, sprint: Value, body: &Value) -> (u16, Value) {
        let places = match self.moved(body) {
            Ok(places) => places,
            Err(refused) => return refused,
        };
        for at in places {
            if self.items[at]["fields"]["issuetype"]["subtask"] == true {
                continue;
            }
            self.put_field(at, SPRINT, &sprint);
            self.touch(at);
            let id = self.items[at]["id"].clone();
            for other in 0..self.items.len() {
                let fields = &self.items[other]["fields"];
                if fields["issuetype"]["subtask"] == true && fields["parent"]["id"] == id {
                    self.put_field(other, SPRINT, &sprint);
                }
            }
        }
        (204, Value::Null)
    }

    fn epic(&mut self, id: &str, body: &Value) -> (u16, Value) {
        let Some(at) = self.place(id) else {
            return (404, json!({"errorMessages": ["The epic is gone"]}));
        };
        if let Some(colour) = body["color"]["key"].as_str() {
            // Only the two that the tests use.
            let name = match colour {
                "color_1" => "dark_grey",
                "color_7" => "purple",
                other => panic!("the fake doesn't know {other}"),
            };
            self.items[at]["fields"][COLOUR] = json!(name);
        }
        if let Some(done) = body["done"].as_bool() {
            let option = json!({"id": "10018", "value": "Done"});
            self.items[at]["fields"][EPIC_STATUS] = if done { option } else { Value::Null };
        }
        self.touch(at);
        (200, json!({"id": id}))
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
        let ids = body["issues"].as_array().unwrap();
        assert!(ids.len() <= 50, "Jira takes at most 50");
        let mut entries = Vec::new();
        for id in ids {
            let id = id.as_str().unwrap();
            let Some(at) = self.place(id) else {
                let id: u64 = id.parse().unwrap();
                let errors = ["It can't be ranked"];
                entries.push(json!({"issueId": id, "status": 404, "errors": errors}));
                continue;
            };
            self.items[at]["fields"][&field] = json!(place);
            self.touch(at);
            entries.push(json!({"issueId": id.parse::<u64>().unwrap(), "status": 200}));
        }
        match entries.iter().any(|entry| entry["status"] == 404) {
            true => (207, json!({"entries": entries})),
            false => (204, Value::Null),
        }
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
