//! The part of the fake that moves, archives and deletes work items.

use serde_json::{Value, json};
use tiny_http::Method;

use super::{FakeJira, State};
use crate::model::RefKind;

#[derive(Default)]
pub(super) struct Moves {
    /// By task: the work item, where it goes, and what Jira says at the end.
    tasks: Vec<(u64, String, Value)>,
    /// How often Jira says that it is busy.
    busy: usize,
    /// The next move fails for this work item, with this reason.
    fails: Option<(u64, &'static str)>,
    forgets: bool,
}

impl FakeJira {
    /// The next questions about a move get "not yet".
    pub fn move_takes(&self, looks: usize) {
        self.state.lock().unwrap().moves.busy = looks;
    }

    /// The next move leaves this work item where it is.
    pub fn fail_move(&self, id: u64, reason: &'static str) {
        self.state.lock().unwrap().moves.fails = Some((id, reason));
    }

    /// Whether Jira doesn't know its tasks any more.
    pub fn forget_moves(&self, forgets: bool) {
        self.state.lock().unwrap().moves.forgets = forgets;
    }

    pub fn has_item(&self, id: u64) -> bool {
        self.state.lock().unwrap().place(&id.to_string()).is_some()
    }
}

pub(super) fn is_archived(item: &Value) -> bool {
    item["fields"]["softArchived"]["isArchived"] == true
}

impl State {
    /// Answers about tasks and archiving. `None` for other paths.
    pub(super) fn lifecycle(
        &mut self,
        method: &Method,
        path: &str,
        body: &Value,
    ) -> Option<(u16, Value)> {
        if path == "/rest/api/3/bulk/issues/move" {
            return Some(self.start_move(body));
        }
        if let Some(task) = path.strip_prefix("/rest/api/3/bulk/queue/") {
            return Some(self.task(task));
        }
        let archive = match path {
            "/rest/api/3/issue/archive" => true,
            "/rest/api/3/issue/unarchive" => false,
            _ => return None,
        };
        assert_eq!(*method, Method::Put);
        let id = body["issueIdsOrKeys"][0].as_str().unwrap().to_string();
        let refused = json!({"errorMessages": ["Nothing here to archive"], "errors": {}});
        let Some(at) = self.place(&id) else {
            return Some((400, refused));
        };
        let is_subtask = self.items[at]["fields"]["issuetype"]["subtask"] == true;
        if is_subtask || is_archived(&self.items[at]) == archive {
            return Some((400, refused));
        }
        let family = self.with_subtasks(at);
        for at in &family {
            // Like the real one, this doesn't count as a change.
            self.items[*at]["fields"]["softArchived"] = json!({"isArchived": archive});
        }
        Some((
            200,
            json!({"numberOfIssuesUpdated": family.len(), "errors": {}}),
        ))
    }

    fn with_subtasks(&self, at: usize) -> Vec<usize> {
        let id = &self.items[at]["id"];
        let is_below = |item: &Value| {
            item["fields"]["issuetype"]["subtask"] == true && item["fields"]["parent"]["id"] == *id
        };
        let below = (0..self.items.len()).filter(|other| is_below(&self.items[*other]));
        [at].into_iter().chain(below).collect()
    }

    fn start_move(&mut self, body: &Value) -> (u16, Value) {
        let all = body["targetToSourcesMapping"].as_object().unwrap();
        let (target, how) = all.iter().next().unwrap();
        let id = how["issueIdsOrKeys"][0].as_str().unwrap();
        let Some(at) = self.place(id) else {
            return (400, json!({"errors": [{"message": "No such work item"}]}));
        };
        let target: Vec<&str> = target.split(',').collect();
        let mut done = Vec::new();
        let mut failed = json!({});
        let fails = self.moves.fails.take();
        for at in self.with_subtasks(at) {
            let its: u64 = self.items[at]["id"].as_str().unwrap().parse().unwrap();
            if let Some((_, reason)) = fails.filter(|(id, _)| *id == its) {
                failed[its.to_string()] = json!([reason]);
                continue;
            }
            done.push(its);
            let spaces = &self.references[&RefKind::Space];
            let space = spaces.iter().find(|it| it["id"] == target[0]).unwrap();
            let (space, key) = (space.clone(), space["key"].as_str().unwrap().to_string());
            let old = self.items[at]["key"].as_str().unwrap().to_string();
            self.old_keys.insert(old, its.to_string());
            self.items[at]["key"] = json!(format!("{key}-{its}"));
            let same = json!(its.to_string());
            for item in &mut self.items {
                let all = item["fields"]["subtasks"].as_array_mut();
                for subtask in all.into_iter().flatten() {
                    if subtask["id"] == same {
                        subtask["key"] = json!(format!("{key}-{its}"));
                    }
                }
            }
            let fields = &mut self.items[at]["fields"];
            fields["project"] = space;
            if its.to_string() == id {
                fields["issuetype"] = json!({"id": target[1], "subtask": target.len() > 2});
                match target.get(2) {
                    Some(parent) => fields["parent"] = json!({"id": parent}),
                    None => fields["parent"] = Value::Null,
                }
            }
            let statuses = how["targetStatus"][0]["statuses"].as_object();
            for (to, from) in statuses.into_iter().flatten() {
                if from.as_array().unwrap().contains(&fields["status"]["id"]) {
                    fields["status"] = json!({"id": to, "name": format!("Status {to}")});
                }
            }
            self.touch(at);
        }
        self.last_id += 1;
        let task = self.last_id;
        let answer = json!({"status": "COMPLETE", "processedAccessibleIssues": done,
            "failedAccessibleIssues": failed, "invalidOrInaccessibleIssueCount": 0});
        self.moves.tasks.push((task, id.into(), answer));
        (201, json!({"taskId": task.to_string()}))
    }

    fn task(&mut self, id: &str) -> (u16, Value) {
        let task = self.moves.tasks.iter().find(|it| it.0.to_string() == id);
        let Some((_, _, answer)) = task.filter(|_| !self.moves.forgets) else {
            return (404, json!({"errors": [{"message": "No such task"}]}));
        };
        if self.moves.busy > 0 {
            self.moves.busy -= 1;
            return (200, json!({"status": "RUNNING", "progressPercent": 10}));
        }
        (200, answer.clone())
    }

    /// Deletes a work item. Its children stay, and don't count as changed.
    pub(super) fn delete_item(&mut self, at: usize, with_subtasks: bool) -> (u16, Value) {
        let family = self.with_subtasks(at);
        if family.len() > 1 && !with_subtasks {
            return (400, json!({"errorMessages": ["It has sub-tasks"]}));
        }
        let ids: Vec<Value> = family
            .iter()
            .map(|at| self.items[*at]["id"].clone())
            .collect();
        self.items.retain(|item| !ids.contains(&item["id"]));
        for item in &mut self.items {
            if ids.contains(&item["fields"]["parent"]["id"]) {
                item["fields"]["parent"] = Value::Null;
            }
        }
        (204, Value::Null)
    }
}
