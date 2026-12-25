//! The part of the fake that has dashboards and their gadgets.

use std::collections::HashMap;

use serde_json::{Value, json};
use tiny_http::Method;

use super::{ACCOUNT_ID, FakeJira, State};
use crate::model::RefKind;

/// How many columns a dashboard has here.
const COLUMNS: u64 = 2;

#[derive(Default)]
pub(super) struct FakeDashboards {
    /// By the id of their dashboard, in the order in which they were added.
    gadgets: HashMap<String, Vec<Value>>,
    /// By the id of the gadget and the name.
    properties: HashMap<(u64, String), Value>,
    /// The ones that this site has.
    kinds: Vec<Value>,
    last_id: u64,
    /// How many questions about properties are going on, and how many ever did at once.
    pub(super) asking: (usize, usize),
}

impl FakeJira {
    pub fn set_gadget_kinds(&self, kinds: Vec<Value>) {
        self.state.lock().unwrap().dashboards.kinds = kinds;
    }

    pub fn set_gadgets(&self, dashboard: &str, all: Vec<Value>) {
        let mut state = self.state.lock().unwrap();
        state.dashboards.gadgets.insert(dashboard.into(), all);
    }

    pub fn gadgets(&self, dashboard: &str) -> Vec<Value> {
        let state = self.state.lock().unwrap();
        let all = state.dashboards.gadgets.get(dashboard);
        all.cloned().unwrap_or_default()
    }

    pub fn set_gadget_property(&self, gadget: u64, name: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        let properties = &mut state.dashboards.properties;
        properties.insert((gadget, name.into()), value);
    }

    pub fn gadget_property(&self, gadget: u64, name: &str) -> Option<Value> {
        let state = self.state.lock().unwrap();
        let properties = &state.dashboards.properties;
        properties.get(&(gadget, name.into())).cloned()
    }

    /// How many questions about properties went on at the same time.
    pub fn most_at_once(&self) -> usize {
        self.state.lock().unwrap().dashboards.asking.1
    }
}

type Answer = (u16, Value);

fn wrong(message: &str) -> Answer {
    (400, json!({"errorMessages": [message], "errors": {}}))
}

fn gone() -> Answer {
    (404, json!({"errorMessages": ["It isn't there"]}))
}

/// What Jira has after someone sent this.
fn stored(body: &Value) -> Value {
    let mut one = body.clone();
    if one["description"].is_null() {
        one["description"] = json!("");
    }
    for share in one["sharePermissions"].as_array_mut().unwrap() {
        if share["type"] == "authenticated" {
            share["type"] = json!("loggedin");
        }
    }
    let editors = one["editPermissions"].as_array_mut().unwrap();
    editors.retain(|share| share["type"] != "authenticated");
    one
}

impl State {
    /// Answers everything but the list itself.
    pub(super) fn dashboard(
        &mut self,
        method: &Method,
        rest: &[&str],
        body: &Value,
        known: bool,
    ) -> Option<Answer> {
        if let (Method::Get, []) = (method, rest) {
            return None;
        }
        if !known {
            return Some(match method {
                Method::Post if rest.is_empty() => (401, json!({})),
                _ => gone(),
            });
        }
        if let (Method::Get, ["gadgets"]) = (method, rest) {
            return Some((200, json!({"gadgets": self.dashboards.kinds})));
        }
        let kind = RefKind::Dashboard;
        let at = rest.first().and_then(|id| self.at(kind, id));
        if at.is_none() && !rest.is_empty() {
            return Some(match (method, rest) {
                (Method::Delete, [_]) => wrong("The dashboard doesn't exist"),
                _ => gone(),
            });
        }
        let is_mine = |one: &Value| one["owner"]["accountId"] == ACCOUNT_ID;
        let taken = |all: &[Value], but: Option<&Value>| {
            let mut others = all
                .iter()
                .filter(|one| is_mine(one) && Some(&one["id"]) != but);
            others.any(|one| one["name"] == body["name"])
        };
        let all = self.references.entry(kind).or_default();
        Some(match (method, rest) {
            (Method::Get, [_]) => (200, all[at.unwrap()].clone()),
            (Method::Post, []) | (Method::Post, [_, "copy"]) => {
                if taken(all, None) {
                    return Some((400, json!({"errors": {"name": "This name is taken"}})));
                }
                let mut one = stored(body);
                one["owner"] = json!({"accountId": ACCOUNT_ID, "displayName": "Sam Sample"});
                one["isFavourite"] = json!(true);
                one["isWritable"] = json!(true);
                let made = self.add(kind, one);
                let id = made["id"].as_str().unwrap().to_string();
                let dashboards = &mut self.dashboards;
                let copied = rest.first().and_then(|from| dashboards.gadgets.get(*from));
                let mut new = Vec::new();
                for mut gadget in copied.cloned().unwrap_or_default() {
                    dashboards.last_id += 1;
                    let old = gadget["id"].as_u64().unwrap();
                    let id = 900 + dashboards.last_id;
                    gadget["id"] = json!(id);
                    // Measured: ours only comes along with a module.
                    let is_module = gadget["moduleKey"].is_string();
                    let names = ["config", "jirst.setup"];
                    for name in &names[..if is_module { 2 } else { 1 }] {
                        if let Some(value) = dashboards.properties.get(&(old, (*name).into())) {
                            let value = value.clone();
                            dashboards.properties.insert((id, (*name).into()), value);
                        }
                    }
                    new.push(gadget);
                }
                dashboards.gadgets.insert(id, new);
                (200, made)
            }
            (Method::Put, [_]) => {
                let at = at.unwrap();
                if taken(all, Some(&all[at]["id"])) {
                    return Some((400, json!({"errors": {"name": "This name is taken"}})));
                }
                let new = stored(body);
                for name in ["name", "description", "sharePermissions", "editPermissions"] {
                    all[at][name] = new[name].clone();
                }
                (200, all[at].clone())
            }
            (Method::Delete, [id]) => {
                all.remove(at.unwrap());
                self.dashboards.gadgets.remove(*id);
                (204, Value::Null)
            }
            (method, [id, rest @ ..]) => self.dashboards.gadget(method, id, rest, body),
            (method, rest) => panic!("the fake doesn't know {method} {rest:?}"),
        })
    }
}

impl FakeDashboards {
    fn gadget(&mut self, method: &Method, dashboard: &str, rest: &[&str], body: &Value) -> Answer {
        let all = self.gadgets.entry(dashboard.into()).or_default();
        let find = |id: &str| {
            let id: u64 = id.parse().unwrap();
            all.iter().position(|it| it["id"] == id).map(|at| (at, id))
        };
        match (method, rest) {
            (Method::Get, ["gadget"]) => (200, json!({"gadgets": all})),
            (Method::Post, ["gadget"]) => {
                self.last_id += 1;
                let mut one = body.clone();
                one["id"] = json!(900 + self.last_id);
                if one["title"].is_null() {
                    one["title"] = json!("Een gadget");
                }
                if !place(all, one.clone(), &body["position"]) {
                    return wrong("The selected row does not exist on the dashboard");
                }
                (200, one)
            }
            (method, ["gadget", id]) => {
                let Some((at, _)) = find(id) else {
                    return gone();
                };
                if *method == Method::Delete {
                    let one = all.remove(at);
                    close(all, &one["position"]);
                    return (204, Value::Null);
                }
                if body["title"] == "" {
                    return wrong("The title has to be provided.");
                }
                let mut one = all[at].clone();
                for name in ["title", "color"] {
                    if !body[name].is_null() {
                        one[name] = body[name].clone();
                    }
                }
                all[at] = one.clone();
                if !body["position"].is_null() {
                    let before = all.clone();
                    all.remove(at);
                    close(all, &one["position"]);
                    if !place(all, one, &body["position"]) {
                        *all = before;
                        return wrong("The selected row does not exist on the dashboard");
                    }
                }
                (204, Value::Null)
            }
            (method, ["items", id, "properties", name]) => {
                let Some((_, id)) = find(id) else {
                    return gone();
                };
                let place = (id, name.to_string());
                if *method == Method::Get {
                    return match self.properties.get(&place) {
                        Some(value) => (200, json!({"key": name, "value": value})),
                        None => gone(),
                    };
                }
                self.properties.insert(place, body.clone());
                (200, Value::Null)
            }
            (method, rest) => panic!("the fake doesn't know {method} {rest:?}"),
        }
    }
}

/// Moves up what was below this place.
fn close(all: &mut [Value], from: &Value) {
    for one in all.iter_mut().map(|it| &mut it["position"]) {
        let row = one["row"].as_u64().unwrap();
        if one["column"] == from["column"] && row > from["row"].as_u64().unwrap() {
            one["row"] = json!(row - 1);
        }
    }
}

/// Moves down what is there. `false` for a place that can't be.
fn place(all: &mut Vec<Value>, mut one: Value, to: &Value) -> bool {
    let (row, column) = (to["row"].as_u64().unwrap(), to["column"].as_u64().unwrap());
    let there = all.iter().filter(|it| it["position"]["column"] == column);
    if column >= COLUMNS || row > there.count() as u64 {
        return false;
    }
    for other in all.iter_mut().map(|it| &mut it["position"]) {
        let its = other["row"].as_u64().unwrap();
        if other["column"] == column && its >= row {
            other["row"] = json!(its + 1);
        }
    }
    one["position"] = to.clone();
    all.push(one);
    true
}
