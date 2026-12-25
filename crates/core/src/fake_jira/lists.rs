//! The part of the fake that changes sprints, versions, components, filters and boards.

use std::collections::HashMap;

use serde_json::{Value, json};
use tiny_http::Method;

use super::{ACCOUNT_ID, FakeJira, State, page};
use crate::model::RefKind;

impl FakeJira {
    /// One of the lists as it is in Jira now.
    pub fn list(&self, kind: RefKind) -> Vec<Value> {
        let state = self.state.lock().unwrap();
        state.references.get(&kind).cloned().unwrap_or_default()
    }

    /// Changes something in a list, as someone else would.
    pub fn set_in_list(&self, kind: RefKind, id: u64, name: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        let at = state.at(kind, &id.to_string()).unwrap();
        state.references.get_mut(&kind).unwrap()[at][name] = value;
    }

    pub fn remove_from_list(&self, kind: RefKind, id: u64) {
        let mut state = self.state.lock().unwrap();
        let at = state.at(kind, &id.to_string()).unwrap();
        state.references.get_mut(&kind).unwrap().remove(at);
    }

    /// From now on, every question about something fails, and changes still work.
    pub fn break_reading(&self, broken: bool) {
        self.state.lock().unwrap().reading_broken = broken;
    }

    pub fn forget_writes(&self) {
        self.state.lock().unwrap().writes.clear();
    }

    /// Runs `f` after the next answer about this kind is made up, and before it goes out.
    pub fn after_references(&self, kind: RefKind, f: impl FnOnce(&FakeJira) + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        state.after_references = Some((kind, Box::new(f)));
    }

    pub fn related_work(&self) -> Vec<Value> {
        self.state.lock().unwrap().related_work.clone()
    }
}

type Answer = (u16, Value);

fn wrong(field: &str, message: &str) -> Answer {
    (
        400,
        json!({"errorMessages": [], "errors": {field: message}}),
    )
}

fn gone() -> Answer {
    (
        404,
        json!({"errorMessages": ["It isn't there"], "errors": {}}),
    )
}

/// Sprints and boards have a number, and the others a text.
fn is(one: &Value, id: &str) -> bool {
    one["id"] == id || one["id"].as_u64().is_some_and(|it| it.to_string() == id)
}

/// Leaves out what is null, as Jira does when it gives something.
fn put(one: &mut Value, body: &Value) {
    for (name, value) in body.as_object().unwrap() {
        match value {
            Value::Null => drop(one.as_object_mut().unwrap().remove(name)),
            value => one[name] = value.clone(),
        }
    }
}

impl State {
    fn at(&self, kind: RefKind, id: &str) -> Option<usize> {
        let all = self.references.get(&kind)?;
        all.iter().position(|one| is(one, id))
    }

    fn add(&mut self, kind: RefKind, mut one: Value) -> Value {
        self.last_id += 1;
        let id = 500 + self.last_id;
        one["id"] = match kind {
            RefKind::Sprint | RefKind::Board => json!(id),
            _ => json!(id.to_string()),
        };
        self.references.entry(kind).or_default().push(one.clone());
        one
    }

    fn name_taken(&self, kind: RefKind, body: &Value, but: Option<&str>) -> bool {
        let name = |one: &Value| one["name"].as_str().unwrap_or_default().to_lowercase();
        let all = self.references.get(&kind).into_iter().flatten();
        let mut others = all.filter(|one| but.is_none_or(|id| !is(one, id)));
        !body["name"].is_null() && others.any(|one| name(one) == name(body))
    }

    /// Answers what changes a list, and questions about one thing in it. `None` for other paths.
    pub(super) fn lists(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        body: &Value,
        known: bool,
    ) -> Option<Answer> {
        // What a test set comes first.
        if self.answers.contains_key(path) {
            return None;
        }
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let ["rest", "agile" | "api", _, what, rest @ ..] = &parts[..] else {
            return None;
        };
        if let (Method::Get, "project", [id]) = (method, *what, rest)
            && *id != "search"
        {
            let at = self.at(RefKind::Space, id).filter(|_| known);
            return Some(at.map_or_else(gone, |at| {
                (200, self.references[&RefKind::Space][at].clone())
            }));
        }
        let kind = match *what {
            "sprint" => RefKind::Sprint,
            "board" => RefKind::Board,
            "version" => RefKind::Version,
            "component" => RefKind::Component,
            "filter" => RefKind::Filter,
            "user" if rest == ["columns"] && *method != Method::Get => {
                return Some(match known {
                    true => (200, Value::Null),
                    false => (401, json!({})),
                });
            }
            _ => return None,
        };
        // To a dead token, nothing is there.
        let shown = rest.first().filter(|_| known).copied();
        let at = shown.and_then(|id| self.at(kind, id));
        Some(match (method, rest) {
            (Method::Get, ["search"] | []) => return None,
            (Method::Post, []) if !known => (401, json!({})),
            (Method::Post, []) => self.make_in_list(kind, body),
            (Method::Get, [board, "sprint"]) if kind == RefKind::Board && at.is_some() => {
                let states = &query["state"];
                let mut all = self.references.get(&RefKind::Sprint).cloned();
                let all = all.get_or_insert_default();
                all.retain(|one| {
                    one["originBoardId"].as_u64() == board.parse().ok()
                        && states.split(',').any(|state| one["state"] == state)
                });
                // Active ones come first.
                all.sort_by_key(|one| one["state"] != "active");
                (200, page(all, query, 50))
            }
            // For the rest of a board, tests set the answers.
            (Method::Get, [_, _, ..]) if kind == RefKind::Board => return None,
            (Method::Delete, [_]) if kind == RefKind::Filter && at.is_none() => {
                (400, json!({"errorMessages": ["The filter isn't there"]}))
            }
            _ if at.is_none() => gone(),
            (method, [id, rest @ ..]) => self.one(method, kind, at.unwrap(), id, rest, body),
            (method, _) => panic!("the fake doesn't know {method} {path}"),
        })
    }

    fn make_in_list(&mut self, kind: RefKind, body: &Value) -> Answer {
        let mut one = body.clone();
        if body["name"].as_str().is_none_or(str::is_empty) {
            return wrong("name", "Give it a name");
        }
        let unique = !matches!(kind, RefKind::Sprint | RefKind::Board);
        if unique && self.name_taken(kind, body, None) {
            let field = match kind {
                RefKind::Filter => "filterName",
                _ => "name",
            };
            return wrong(field, "This name is taken");
        }
        match kind {
            RefKind::Sprint => one["state"] = json!("future"),
            RefKind::Version => (one["released"], one["archived"]) = (json!(false), json!(false)),
            RefKind::Component => {
                let key = one.as_object_mut().unwrap().remove("project");
                let mut spaces = self.references[&RefKind::Space].iter();
                let Some(space) = spaces.find(|it| Some(&it["key"]) == key.as_ref()) else {
                    return (400, json!({"errorMessages": ["Give it a space"]}));
                };
                let id = space["id"].as_str().unwrap().parse::<u64>().unwrap();
                one["projectId"] = json!(id);
                lead(&mut one);
            }
            RefKind::Filter => {
                one["owner"] = json!({"accountId": ACCOUNT_ID});
                one["favourite"] = json!(false);
            }
            _ => {}
        }
        let made = self.add(kind, one);
        if kind == RefKind::Version {
            let at = self.at(kind, made["id"].as_str().unwrap()).unwrap();
            let address = format!(
                "https://x/rest/api/3/version/{}",
                made["id"].as_str().unwrap()
            );
            self.references.get_mut(&kind).unwrap()[at]["self"] = json!(address);
        }
        (201, made)
    }

    fn one(
        &mut self,
        method: &Method,
        kind: RefKind,
        at: usize,
        id: &str,
        rest: &[&str],
        body: &Value,
    ) -> Answer {
        if matches!((method, rest), (Method::Put, []))
            && kind != RefKind::Sprint
            && self.name_taken(kind, body, Some(id))
        {
            return wrong("name", "This name is taken");
        }
        let all = self.references.get_mut(&kind).unwrap();
        match (method, rest) {
            (Method::Get, []) => (200, all[at].clone()),
            (Method::Delete, []) => {
                all.remove(at);
                (204, Value::Null)
            }
            (Method::Post, []) if kind == RefKind::Sprint => {
                let mut new = all[at].clone();
                let mut body = body.clone();
                // It does nothing with these.
                body.as_object_mut()
                    .unwrap()
                    .retain(|_, value| !value.is_null());
                put(&mut new, &body);
                if new["state"] == "active" && new["startDate"].is_null() {
                    return wrong("startDate", "Give it a start date");
                }
                all[at] = new;
                (200, all[at].clone())
            }
            (Method::Put, []) => {
                if kind == RefKind::Sprint {
                    // Everything that isn't sent goes away.
                    all[at] = json!({"id": all[at]["id"]});
                }
                put(&mut all[at], body);
                if kind == RefKind::Component {
                    lead(&mut all[at]);
                }
                (200, all[at].clone())
            }
            (Method::Post, ["swap"]) => {
                let other = body["sprintToSwapWith"].to_string();
                let other = all.iter().position(|one| is(one, &other)).unwrap();
                all.swap(at, other);
                (204, Value::Null)
            }
            (Method::Post, ["move"]) => {
                let one = all.remove(at);
                let place = match body["after"].as_str() {
                    Some(after) => {
                        let after = after.rsplit('/').next().unwrap();
                        all.iter().position(|one| is(one, after)).unwrap() + 1
                    }
                    None => {
                        assert_eq!(body["position"], "First");
                        0
                    }
                };
                all.insert(place, one.clone());
                (200, one)
            }
            (Method::Put | Method::Delete, ["favourite"]) => {
                all[at]["favourite"] = json!(*method == Method::Put);
                (200, all[at].clone())
            }
            (Method::Put, ["owner"]) => {
                all[at]["owner"] = json!({"accountId": body["accountId"]});
                (204, Value::Null)
            }
            (Method::Put | Method::Delete, ["columns"]) => (200, Value::Null),
            (Method::Get, ["relatedwork"]) => (200, json!(self.related_work)),
            (Method::Post, ["relatedwork"]) => {
                self.last_id += 1;
                let mut work = body.clone();
                work["relatedWorkId"] = json!(format!("work-{}", self.last_id));
                self.related_work.push(work.clone());
                (201, work)
            }
            (Method::Put, ["relatedwork"]) => {
                let mut works = self.related_work.iter_mut();
                let work = works.find(|it| it["relatedWorkId"] == body["relatedWorkId"]);
                *work.unwrap() = body.clone();
                (200, body.clone())
            }
            (Method::Delete, ["relatedwork", id]) => {
                let before = self.related_work.len();
                self.related_work.retain(|it| it["relatedWorkId"] != **id);
                match self.related_work.len() == before {
                    true => (500, json!({"errorMessages": ["No such link"]})),
                    false => (204, Value::Null),
                }
            }
            (method, _) => panic!("the fake doesn't know {method} for {kind:?} {rest:?}"),
        }
    }
}

/// Jira takes only the id of the lead, and gives the whole person.
fn lead(one: &mut Value) {
    let Some(id) = one.as_object_mut().unwrap().remove("leadAccountId") else {
        return;
    };
    let person = json!({"accountId": id, "displayName": "Someone"});
    let person = if id == "" { Value::Null } else { person };
    put(one, &json!({"lead": person}));
}
