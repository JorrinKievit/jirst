//! A plan as a file, for a colleague. What it says about names doesn't count, only the ids.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde_json::{Value, json};

use super::{
    Plan, PlanError, PlanState, Scenario, Taken, fresh, is_circle, is_create, parents, plan_in,
};
use crate::{
    ask::{FieldKind, FormField, SprintChoice},
    details::type_of,
    edits::{Change, LinkEnd, NewItem, Person, StatusRef, Step, is_new, new_key},
    facts::{Index, Named},
    jql::{Kind, Names},
    model::RefKind,
    site::SiteUrl,
    store::{Store, StoreError},
    timeline::link_end,
};

/// More than this isn't from a person.
const MOST_STEPS: usize = 10_000;
/// The fields of every site that someone can change. Those of a site itself can all be changed,
/// except [`LOCKED`].
const FIELDS: [&str; 15] = [
    "assignee",
    "components",
    "description",
    "duedate",
    "environment",
    "fixVersions",
    "issuetype",
    "labels",
    "parent",
    "priority",
    "reporter",
    "summary",
    "timeestimate",
    "timeoriginalestimate",
    "versions",
];
/// The types of fields that Jira fills in itself.
const LOCKED: [&str; 3] = ["gh-lexo-rank", "devsummary", "devsummarycf"];
const ORDER: &str = "gh-lexo-rank";
const TEAM: &str = "atlassian-team";

/// The whole plan with all its scenarios, without encryption.
pub fn to_file(plan: &Plan, site: &SiteUrl) -> Vec<u8> {
    let file = json!({"jirst": "plan", "site": site.host(), "version": super::VERSION,
        "plan": plan});
    file.to_string().into_bytes()
}

/// The text of a plan file, for [`from_file`]. It can be large, so this isn't for the thread of the
/// screen.
pub fn read_file(bytes: &[u8]) -> Result<Value, PlanError> {
    serde_json::from_slice(bytes).map_err(|_| PlanError::Damaged)
}

/// Reads such a file. The plan gets an id of its own, and so do the new work items in it. What
/// isn't on this site is left out, with what needs it.
pub fn from_file(
    file: Value,
    site: &SiteUrl,
    store: &Store,
    index: &Index,
    names: &Names,
) -> Result<Taken, PlanError> {
    if file["jirst"] != "plan" {
        return Err(PlanError::Damaged);
    }
    match file["site"].as_str() {
        Some(its) if its == site.host() => {}
        Some(other) => return Err(PlanError::OtherSite(other.into())),
        None => return Err(PlanError::Damaged),
    }
    let plan = plan_in(file)?.checked().ok_or(PlanError::Damaged)?;
    let count: usize = plan.scenarios.iter().map(|it| it.steps.len()).sum();
    if count > MOST_STEPS || !plan.scenarios.iter().all(is_sound) {
        return Err(PlanError::Damaged);
    }
    let mut plan = plan;
    let (boards, too_long): (Vec<_>, Vec<_>) = std::mem::take(&mut plan.boards)
        .into_iter()
        .partition(|board| board.trouble().is_none());
    plan.boards = boards;
    let mut here = Here {
        db: &store.db,
        index,
        names,
        choices: HashMap::new(),
        nested: HashMap::new(),
        news: HashMap::new(),
        left_out: too_long.into_iter().map(|board| board.name).collect(),
    };
    for scenario in &mut plan.scenarios {
        here.scenario(scenario)?;
    }
    for team in &mut plan.teams {
        for person in &mut team.people {
            *person = here
                .person(&person.id)
                .unwrap_or_else(|| nameless(&person.id));
        }
        let field = names.field_of_type(TEAM).unwrap_or_default();
        let known = index.named_in(field).find(|it| *it.id == *team.id);
        if let Some(known) = known {
            team.name = known.name.to_string();
        }
    }
    // Two that looked different can be the same by now.
    if !plan.scenarios.iter().all(is_sound) {
        return Err(PlanError::Damaged);
    }
    plan.state = PlanState::Active;
    let left_out = here.left_out;
    fresh(&mut plan);
    Ok(Taken { plan, left_out })
}

/// Whether someone can have made this in Jirst.
fn is_sound(scenario: &Scenario) -> bool {
    let mut seen = HashSet::new();
    let mut steps = scenario.steps.iter();
    let parents = parents(&scenario.steps);
    scenario.creates().all(is_new)
        // One step for each field.
        && steps.all(|step| step.clone().usual().about().is_none_or(|it| seen.insert(it)))
        && !parents.keys().any(|id| is_circle(*id, &parents, None))
}

/// A person of whom this site says nothing.
fn nameless(id: &str) -> Person {
    Person {
        id: id.into(),
        name: id.into(),
        email: None,
    }
}

fn id_of(value: &Value) -> Option<String> {
    match &value["id"] {
        Value::String(id) => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// What this site knows.
struct Here<'a> {
    db: &'a Connection,
    index: &'a Index,
    names: &'a Names,
    /// Per field, the choices that some form has.
    choices: HashMap<String, Vec<Named>>,
    /// Per field, the options with another below them that some work item has, by both ids. And
    /// the first ones alone, with an empty second id.
    nested: HashMap<String, HashMap<(String, String), Value>>,
    /// The new work items of the scenario, as another one shows them.
    news: HashMap<u64, Value>,
    left_out: Vec<String>,
}

impl Here<'_> {
    fn scenario(&mut self, scenario: &mut Scenario) -> Result<(), StoreError> {
        // Those that another scenario saved are on the computer it comes from.
        scenario.had.clear();
        self.news.clear();
        for step in scenario.steps.iter().filter(|it| is_create(it)) {
            if let Change::Create(new) = &step.change {
                let shown = json!({"id": step.item.to_string(), "key": new_key(step.item),
                    "fields": {"summary": new.title()}});
                self.news.insert(step.item, shown);
            }
        }
        let mut gone = Vec::new();
        for (at, step) in scenario.steps.iter_mut().enumerate() {
            match self.step(step)? {
                Some(change) => step.change = change,
                None => {
                    gone.push(at);
                    let key = self.index.item(step.item).map(|item| &*item.key);
                    let words = step.change.words();
                    self.left_out.push(match key {
                        Some(key) => format!("{key}: {words}"),
                        None => words,
                    });
                }
            }
        }
        let before: Vec<Step> = scenario.steps.clone();
        scenario.remove(&gone);
        // What needed one of those went along.
        let along = before.iter().enumerate();
        let along = along.filter(|(at, step)| {
            !gone.contains(at)
                && !scenario
                    .steps
                    .iter()
                    .any(|it| it.item == step.item && it.is_about(step))
        });
        self.left_out
            .extend(along.map(|(_, step)| step.change.words()));
        scenario
            .teams
            .retain(|id, _| self.index.item(*id).is_some() || self.news.contains_key(id));
        Ok(())
    }

    /// The change with the names of here. `None` when something in it isn't here.
    fn step(&mut self, step: &Step) -> Result<Option<Change>, StoreError> {
        if self.index.item(step.item).is_none() && !self.news.contains_key(&step.item) {
            return Ok(None);
        }
        Ok(match step.clone().usual().change {
            Change::Create(new) => self.new_item(new)?.map(Change::Create),
            Change::Status { from, to, .. } => {
                let from = self.status(&from.id).unwrap_or(StatusRef {
                    name: from.id.clone(),
                    json: json!({"id": from.id}),
                    id: from.id,
                });
                self.status(&to.id).map(|to| Change::Status {
                    from,
                    to,
                    // Sync finds the way there, and asks again what the move asks for.
                    transition: String::new(),
                    form: None,
                })
            }
            Change::Assignee { from, to } => {
                let from = from.map(|it| self.person(&it.id).unwrap_or_else(|| nameless(&it.id)));
                match to {
                    None => Some(Change::Assignee { from, to: None }),
                    Some(to) => self
                        .person(&to.id)
                        .map(|to| Change::Assignee { from, to: Some(to) }),
                }
            }
            Change::Field {
                field, from, to, ..
            } if self.can_change(&field) => {
                // When it isn't here, it differs from what is there now, and the review says so.
                let from = self.value(&field, &from)?.unwrap_or_default();
                self.value(&field, &to)?.map(|to| Change::Field {
                    name: self.names.field_name(&field).into(),
                    field,
                    from,
                    to,
                })
            }
            Change::Items {
                field, add, remove, ..
            } if field != "assignee" && self.can_change(&field) => {
                let add = self.value(&field, &json!(add))?;
                let remove = self.value(&field, &json!(remove))?;
                let all = |value: Value| match value {
                    Value::Array(all) => all,
                    _ => Vec::new(),
                };
                add.zip(remove).map(|(add, remove)| Change::Items {
                    name: self.names.field_name(&field).into(),
                    field,
                    add: all(add),
                    remove: all(remove),
                })
            }
            Change::Estimate {
                board,
                field,
                from,
                to,
            } => {
                let is_here = self.names.thing(RefKind::Board, &board).is_some()
                    && (self.names.kind_of(&field) == Some(Kind::Number)
                        || field.starts_with("time") && self.can_change(&field));
                is_here.then_some(Change::Estimate {
                    board,
                    field,
                    from,
                    to,
                })
            }
            Change::Rank { place, shown, .. } => {
                let named = step.change.names();
                let is_here = named.iter().all(|id| self.item(*id).is_some());
                let field = self.names.field_of_type(ORDER).filter(|_| is_here);
                field.map(|field| Change::Rank {
                    field: field.into(),
                    place,
                    shown,
                })
            }
            Change::Link {
                kind,
                outward,
                other,
            } => self
                .link(&kind, other.id)
                .map(|(kind, other)| Change::Link {
                    kind,
                    outward,
                    other,
                }),
            // Which link it is follows from the work items. The id in the file can be that of any
            // link, and a new work item has none to remove.
            Change::Unlink {
                outward,
                kind,
                other,
                ..
            } if !self.news.contains_key(&step.item) => {
                self.link(&kind, other.id)
                    .map(|(kind, other)| Change::Unlink {
                        id: String::new(),
                        outward,
                        kind,
                        other,
                    })
            }
            _ => None,
        })
    }

    fn new_item(&mut self, new: NewItem) -> Result<Option<NewItem>, StoreError> {
        let found = |kind, value: &Value| {
            let id = id_of(value)?;
            let (name, json) = self.names.thing(kind, &id)?;
            Some((id, name.to_string(), json.clone()))
        };
        let space = found(RefKind::Space, &new.space);
        let work_type = found(RefKind::WorkType, &new.work_type);
        let (Some(space), Some(work_type)) = (space, work_type) else {
            return Ok(None);
        };
        let Some(status) = self.status(&new.status.id) else {
            return Ok(None);
        };
        let mut fields = serde_json::Map::new();
        for (field, value) in &new.fields {
            let value = match self.can_change(field) {
                true => self.value(field, value)?,
                false => None,
            };
            match value {
                Some(value) => drop(fields.insert(field.clone(), value)),
                None => {
                    let name = self.names.field_name(field);
                    self.left_out.push(format!("{}: {name}", new.title()));
                }
            }
        }
        let (id, name, json) = space;
        let space = json!({"id": id, "name": name, "key": json["key"],
            "projectTypeKey": json["projectTypeKey"], "simplified": json["simplified"]});
        let (id, name, json) = work_type;
        let work_type = json!({"id": id, "name": name, "subtask": json["subtask"],
            "hierarchyLevel": json["hierarchyLevel"], "iconUrl": json["iconUrl"]});
        Ok(Some(NewItem {
            space,
            work_type,
            fields,
            status,
            chosen: new.chosen,
        }))
    }

    /// Whether it is a field that someone can change.
    fn can_change(&self, field: &str) -> bool {
        FIELDS.contains(&field)
            || field.starts_with("customfield_")
                && self.names.thing(RefKind::Field, field).is_some()
                && !LOCKED.contains(&type_of(self.names.field_schema(field)))
    }

    fn status(&self, id: &str) -> Option<StatusRef> {
        let (name, json) = self.names.thing(RefKind::Status, id)?;
        let mut json = json.clone();
        json["name"] = json!(name);
        Some(StatusRef {
            id: id.into(),
            name: name.into(),
            json,
        })
    }

    fn person(&self, id: &str) -> Option<Person> {
        let fields = ["assignee", "reporter", "creator"].into_iter();
        let mut all = fields.flat_map(|field| self.index.named_in(field));
        let known = all.find(|it| *it.id == *id)?;
        Some(Person {
            id: id.into(),
            name: known.name.to_string(),
            email: None,
        })
    }

    /// A work item the way another one shows it.
    fn item(&self, id: u64) -> Option<Value> {
        let new = self.news.get(&id).cloned();
        new.or_else(|| self.index.item(id).map(|_| link_end(id, self.index).shown))
    }

    fn link(&self, kind: &Value, other: u64) -> Option<(Value, LinkEnd)> {
        let (_, kind) = self.names.thing(RefKind::LinkType, &id_of(kind)?)?;
        let shown = self.item(other)?;
        Some((kind.clone(), LinkEnd { id: other, shown }))
    }

    /// The value of a field with the names of here. `None` when something in it isn't here.
    fn value(&mut self, field: &str, value: &Value) -> Result<Option<Value>, StoreError> {
        Ok(match value {
            Value::Array(all) => {
                let mut found = Vec::with_capacity(all.len());
                for value in all {
                    match self.value(field, value)? {
                        Some(value) => found.push(value),
                        None => return Ok(None),
                    }
                }
                Some(json!(found))
            }
            // In another field, or with an id, it would be shown as one thing and sent as another.
            Value::Object(_) if value["type"] == "doc" => {
                let is_rich = ["description", "environment"].contains(&field)
                    || type_of(self.names.field_schema(field)) == "textarea";
                let mut ids = ["id", "accountId", "groupId"].iter();
                (is_rich && ids.all(|id| value[*id].is_null())).then(|| {
                    let mut content = value["content"].clone();
                    self.name_mentions(&mut content);
                    json!({"type": "doc", "version": value["version"], "content": content})
                })
            }
            Value::Object(_) => match value["accountId"].as_str() {
                Some(id) => self.person(id).map(|person| person.json()),
                None => match id_of(value) {
                    Some(id) => self.thing(field, &id, value)?,
                    None => None,
                },
            },
            // Someone typed it, or chose a day. It says itself what it is.
            typed => Some(typed.clone()),
        })
    }

    /// Gives everyone that a text mentions the name of here.
    fn name_mentions(&self, content: &mut Value) {
        for node in content.as_array_mut().into_iter().flatten() {
            if node["type"] == "mention" {
                let id = id_of(&node["attrs"]).unwrap_or_default();
                let person = self.person(&id).unwrap_or_else(|| nameless(&id));
                node["attrs"]["text"] = json!(format!("@{}", person.name));
            }
            if let Some(content) = node.get_mut("content") {
                self.name_mentions(content);
            }
        }
    }

    fn thing(&mut self, field: &str, id: &str, old: &Value) -> Result<Option<Value>, StoreError> {
        if field == "parent" {
            return Ok(id.parse().ok().and_then(|id| self.item(id)));
        }
        let kind = match self.names.kind_of(field) {
            Some(Kind::Sprint) => {
                let mut all = self.names.sprints().into_iter();
                let sprint = all.find(|(it, is_closed)| it.id.to_string() == id && !is_closed);
                return Ok(sprint.map(|(sprint, _)| {
                    let choice = SprintChoice {
                        id: sprint.id,
                        name: sprint.name,
                        active: sprint.active,
                        board: String::new(),
                        board_id: sprint.board,
                    };
                    choice.json()
                }));
            }
            Some(Kind::Priority) => Some(RefKind::Priority),
            Some(Kind::WorkType) => Some(RefKind::WorkType),
            Some(Kind::Version { .. }) => Some(RefKind::Version),
            Some(Kind::Component) => Some(RefKind::Component),
            _ => None,
        };
        if let Some(kind) = kind {
            let known = self.names.thing(kind, id);
            return Ok(known.map(|(name, json)| {
                let mut json = json.clone();
                (json["id"], json["name"]) = (json!(id), json!(name));
                json
            }));
        }
        // An option, or a team.
        let child = match old["child"].is_null() {
            true => String::new(),
            false => match id_of(&old["child"]) {
                Some(child) => child,
                None => return Ok(None),
            },
        };
        // The index has both names as one, so that doesn't tell the name of the first.
        let known = self.nested_in(field)?.get(&(id.into(), child)).cloned();
        if known.is_some() || !old["child"].is_null() {
            return Ok(known);
        }
        let mut used = self.index.named_in(field).filter(|it| *it.id == *id);
        let found = match used.next() {
            Some(it) => Some(it.name.to_string()),
            None => {
                let choices = self.choices_of(field)?.iter();
                let mut choices = choices.filter(|it| *it.id == *id);
                choices.next().map(|it| it.name.to_string())
            }
        };
        let place = if old["value"].is_string() {
            "value"
        } else {
            "name"
        };
        Ok(found.map(|name| json!({"id": old["id"], place: name})))
    }

    fn nested_in(&mut self, field: &str) -> Result<&HashMap<(String, String), Value>, StoreError> {
        if !self.nested.contains_key(field) {
            // One that isn't valid counts as empty, as everywhere in the store.
            let sql = "SELECT DISTINCT json_extract(value, '$') FROM (SELECT
                iif(json_valid(fields), json_extract(fields, ?1), NULL) AS value FROM work_item)
                WHERE iif(json_valid(value), json_type(value, '$.child'), NULL) = 'object'";
            let mut query = self.db.prepare_cached(sql)?;
            let rows = query.query_map([format!("$.{field}")], |row| row.get::<_, String>(0))?;
            let mut all = HashMap::new();
            for value in rows {
                let value: Value = serde_json::from_str(&value?).unwrap_or_default();
                if let (Some(id), Some(child)) = (id_of(&value), id_of(&value["child"])) {
                    let alone = json!({"id": value["id"], "value": value["value"]});
                    all.insert((id.clone(), String::new()), alone);
                    all.insert((id, child), value);
                }
            }
            self.nested.insert(field.into(), all);
        }
        Ok(&self.nested[field])
    }

    /// The options of a field that some form has, also those that no work item has.
    fn choices_of(&mut self, field: &str) -> Result<&[Named], StoreError> {
        if !self.choices.contains_key(field) {
            let sql = "SELECT fields FROM form WHERE instr(fields, ?1)";
            let mut query = self.db.prepare_cached(sql)?;
            let rows = query.query_map([format!("\"{field}\"")], |row| row.get::<_, String>(0))?;
            let mut all = Vec::new();
            for fields in rows {
                let form: Vec<FormField> = serde_json::from_str(&fields?).unwrap_or_default();
                for one in form.into_iter().filter(|it| it.id == field) {
                    if let FieldKind::Choice(some) | FieldKind::Choices(some) = one.kind {
                        all.extend(some);
                    }
                }
            }
            self.choices.insert(field.into(), all);
        }
        Ok(self.choices.get(field).map_or(&[], Vec::as_slice))
    }
}
