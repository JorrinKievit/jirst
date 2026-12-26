//! Goals and Atlassian projects, which Jira answers about with GraphQL.

use serde_json::{Value, json};

use super::{FakeJira, State};

/// The fields that hold them.
pub const GOALS: &str = "customfield_10030";
pub const PROJECT: &str = "customfield_10027";
const SITE: &str = "ari:cloud:townsquare::site/cloud";

#[derive(Default)]
pub struct FakeHomes {
    /// As GraphQL gives them. The id says which are goals.
    all: Vec<Value>,
    /// Goes instead of the next answers about them.
    instead: Option<Value>,
    /// The last link of a request goes wrong like this.
    refuses: Option<(u16, &'static str)>,
    /// Links that Jira doesn't show yet: the work item, the goal and whether it is linked.
    late: Option<Vec<(String, String, bool)>>,
}

/// The id of a goal or a project.
pub fn home_id(kind: &str, number: u64) -> String {
    format!("ari:cloud:townsquare:cloud:{kind}/{number}")
}

pub fn goal(kind: &str, number: u64, name: &str) -> Value {
    json!({
        "id": home_id(kind, number), "key": format!("ABC-{number}"), "name": name,
        "url": format!("https://home.example.com/o/1/s/2/{kind}/ABC-{number}"),
        "status": {"value": "on_track"}, "owner": {"accountId": "70121:kim", "name": "Kim"},
        "targetDate": {"dateRange": {"end": "2027-03-31T00:00:00Z"}}, "isArchived": false,
    })
}

impl FakeJira {
    pub fn set_homes(&self, all: Vec<Value>) {
        self.state.lock().unwrap().homes.all = all;
    }

    /// Answers every question about them with this.
    pub fn answer_homes_with(&self, answer: Option<Value>) {
        self.state.lock().unwrap().homes.instead = answer;
    }

    pub fn refuse_links(&self, how: Option<(u16, &'static str)>) {
        self.state.lock().unwrap().homes.refuses = how;
    }

    /// Whether Jira still has to hear about links. Those that waited come in when it goes off.
    pub fn links_come_late(&self, late: bool) {
        let mut state = self.state.lock().unwrap();
        match late {
            true => state.homes.late = Some(Vec::new()),
            false => {
                for (item, goal, on) in state.homes.late.take().unwrap_or_default() {
                    state.link_goal(&item, &goal, on);
                }
            }
        }
    }
}

impl State {
    fn link_goal(&mut self, item: &str, goal: &str, on: bool) {
        let item = self.items.iter_mut().find(|it| it["id"] == *item).unwrap();
        let value = &mut item["fields"][GOALS];
        let mut all = value.as_array().cloned().unwrap_or_default();
        all.retain(|it| it["id"] != *goal);
        all.extend(on.then(|| json!({"id": goal})));
        // Jira has no empty list here.
        *value = if all.is_empty() {
            Value::Null
        } else {
            json!(all)
        };
    }

    pub(super) fn graphql(
        &mut self,
        path: &str,
        body: &Value,
        known: bool,
    ) -> Option<(u16, Value)> {
        if path != "/gateway/api/graphql" {
            return None;
        }
        if !known {
            return Some((401, json!({"code": 401, "message": "Unauthorized"})));
        }
        let query = body["query"].as_str().unwrap();
        let name = body["operationName"].as_str().unwrap();
        let variables = &body["variables"];
        if name == "Site" {
            assert!(variables["h"][0].as_str().unwrap().starts_with("127.0.0.1"));
            let site = json!({"tenantContexts": [{"cloudId": "cloud"}]});
            return Some((200, json!({ "data": site })));
        }
        if let Some(instead) = &self.homes.instead {
            return Some((200, instead.clone()));
        }
        let kind = match query.contains("projects_") {
            true => "project",
            false => "goal",
        };
        let is_kind = |it: &&Value| it["id"].as_str().unwrap().contains(&format!(":{kind}/"));
        let all = self.homes.all.iter().filter(is_kind).cloned();
        let mut all: Vec<Value> = all.collect();
        let data = match name {
            "Find" => {
                assert_eq!(variables["c"], SITE);
                let search = variables["s"].as_str().unwrap();
                // What is between the quotes, with the text in it as someone typed it.
                let words = search
                    .strip_prefix("name LIKE ")
                    .map_or(String::new(), |it| serde_json::from_str(it).unwrap());
                let words = words.to_lowercase();
                all.retain(|it| it["name"].as_str().unwrap().to_lowercase().contains(&words));
                let edges: Vec<Value> = all.iter().map(|it| json!({"node": it})).collect();
                json!({"found": {"edges": edges}})
            }
            "One" => match all.into_iter().find(|it| it["key"] == variables["k"]) {
                Some(one) => json!({"one": one}),
                None => {
                    let error = json!({"message": "It does not exist",
                        "extensions": {"statusCode": 404}});
                    return Some((200, json!({"errors": [error], "data": {"one": null}})));
                }
            },
            "Named" => {
                all.retain(|it| variables["ids"].as_array().unwrap().contains(&it["id"]));
                json!({"found": all})
            }
            "Types" => {
                let kind = |id: &str, name: Value, below: bool| {
                    json!({"node": {"id": id,
                    "state": "ENABLED", "requiresParentGoal": below, "name": name}})
                };
                json!({"goals_goalTypes": {"edges": [
                    kind("type-1", json!({"defaultValue": "Objective"}), false),
                    kind("type-2", json!({"defaultValue": "Key result"}), true),
                    kind("type-3", json!({"value": "Dream"}), false),
                ]}})
            }
            "Make" => {
                let made = goal("goal", 900, variables["n"].as_str().unwrap());
                self.homes.all.push(made.clone());
                json!({"made": {"success": true, "errors": [], "goal": made}})
            }
            "Link" => {
                assert!(query.contains("createRelationships(input: $add)"));
                assert!(query.contains("deleteRelationships(input: $remove)"));
                let links = |name: &str| variables[name]["relationships"].as_array().unwrap();
                let (add, remove) = (links("add"), links("remove"));
                let last = (add.len() + remove.len()).checked_sub(1).unwrap();
                let (mut number, mut data) = (0, json!({}));
                for (name, all) in [("add", add), ("remove", remove)] {
                    let (mut done, mut errors) = (Vec::new(), Vec::new());
                    for link in all {
                        let refused = self.homes.refuses.filter(|_| number == last);
                        number += 1;
                        if let Some((status, kind)) = refused {
                            errors.push(json!({"message": "It failed",
                                "extensions": {"statusCode": status, "errorType": kind}}));
                            continue;
                        }
                        let item = link["from"].as_str().unwrap();
                        let item = item.strip_prefix("ari:cloud:jira:cloud:issue/").unwrap();
                        let goal = link["to"].as_str().unwrap();
                        match &mut self.homes.late {
                            Some(late) => late.push((item.into(), goal.into(), name == "add")),
                            None => self.link_goal(item, goal, name == "add"),
                        }
                        done.push(json!({"to": goal}));
                    }
                    data[name] = json!({"success": errors.is_empty(), "errors": errors,
                        "relationships": done});
                }
                json!({"townsquare": data})
            }
            other => panic!("{other}"),
        };
        Some((200, json!({ "data": data })))
    }
}
