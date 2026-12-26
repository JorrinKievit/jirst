//! How the value of a field is shown, compared and sent. Goes by the shape of the value, as Jira
//! gives it.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::{
    adf,
    details::{self, name_of},
    duration::{self, WorkTime},
    facts,
    jql::Names,
    model::WorkItem,
    store::StoreError,
};

/// The two fields with a number of seconds that can be changed, and what [`TIME`] calls them.
const TIMES: [(&str, &str); 2] = [
    (ORIGINAL, "originalEstimate"),
    (REMAINING, "remainingEstimate"),
];
pub(crate) const ORIGINAL: &str = "timeoriginalestimate";
pub(crate) const REMAINING: &str = "timeestimate";
/// Jira takes both in here, and forms have only this one.
pub(crate) const TIME: &str = "timetracking";

/// Longer texts don't fit in a line about an edit.
const LONGEST: usize = 60;

/// What [`TIME`] calls this field, if it is one of time.
pub(super) fn time_name(field: &str) -> Option<&'static str> {
    let mut times = TIMES.into_iter();
    times.find(|(id, _)| *id == field).map(|(_, name)| name)
}

/// The sprint a work item is in now: the one that isn't closed. Goes by the list of sprints,
/// because Jira doesn't mark a work item as changed when its sprint is closed.
pub fn open_sprint(item: &WorkItem, names: &Names) -> Option<u64> {
    let sprints = &item.fields[names.sprint_field()?];
    let is_closed = |sprint: &Value| match names.is_closed(&sprint["id"].to_string()) {
        Some(closed) => closed,
        None => sprint["state"] == "closed",
    };
    let mut open = list(sprints).iter().filter(|sprint| !is_closed(sprint));
    open.next_back()?["id"].as_u64()
}

/// A value with several, or the only one.
pub(super) fn list(value: &Value) -> &[Value] {
    match value {
        Value::Null => &[],
        Value::Array(all) => all,
        one => std::slice::from_ref(one),
    }
}

/// Whether this is a sprint, or the sprints of a work item.
pub(super) fn is_sprint(value: &Value) -> bool {
    let sprint = list(value).first();
    sprint.is_some_and(|it| it["id"].is_number() && it["state"].is_string())
}

/// Whether the list of sprints, or without it the sprint itself, says that it's over.
fn is_closed(db: &Connection, sprint: &Value) -> Result<bool, StoreError> {
    let sql =
        "SELECT json_extract(json, '$.state') FROM reference WHERE kind = 'sprint' AND id = ?1";
    let state: Option<Option<String>> = db
        .prepare_cached(sql)?
        .query_row([sprint["id"].to_string()], |row| row.get(0))
        .optional()?;
    Ok(state.flatten().as_deref().or(sprint["state"].as_str()) == Some("closed"))
}

/// Of the sprints of a work item only the one it is in now. Every other value stays as it is.
pub(super) fn only_open(db: &Connection, value: &Value) -> Result<Value, StoreError> {
    if !is_sprint(value) {
        return Ok(value.clone());
    }
    for sprint in list(value).iter().rev() {
        if !is_closed(db, sprint)? {
            return Ok(sprint.clone());
        }
    }
    Ok(Value::Null)
}

/// The work item whose sprint this one is in, when it is a sub-task.
pub(super) fn parent_of_subtask(item: &WorkItem) -> Option<u64> {
    let is_subtask = item.fields["issuetype"]["subtask"] == true;
    is_subtask.then(|| super::create::item_in(&item.fields["parent"]))?
}

/// The ids that Jira gives for the sub-tasks of a work item.
pub(crate) fn subtasks(item: &WorkItem) -> impl Iterator<Item = u64> {
    let all = item.fields["subtasks"].as_array().into_iter().flatten();
    all.filter_map(super::create::item_in)
}

/// Whether two versions of a work item are in other sprints.
pub(crate) fn moved_sprint(old: &WorkItem, new: &WorkItem) -> bool {
    let ids = |item: &WorkItem, field: &str| -> Vec<Value> {
        let all = list(&item.fields[field]).iter();
        all.map(|sprint| sprint["id"].clone()).collect()
    };
    let both = [old, new]
        .into_iter()
        .filter_map(|it| it.fields.as_object());
    let mut sprints = both.flatten().filter(|(_, value)| is_sprint(value));
    sprints.any(|(field, _)| ids(old, field) != ids(new, field))
}

/// The same for what Jira just gave.
pub(super) fn open_in_jira(sprints: &Value) -> Value {
    let mut open = list(sprints).iter().filter(|it| it["state"] != "closed");
    open.next_back().cloned().unwrap_or_default()
}

/// Whether the work item was in this sprint, and it was closed since.
pub(super) fn has_closed(sprints: &Value, sprint: &Value) -> bool {
    let mut all = list(sprints).iter();
    all.any(|it| it["id"] == sprint["id"] && it["state"] == "closed")
}

/// Puts a new value in a work item. The closed sprints stay, as in Jira.
pub(super) fn put(
    db: &Connection,
    fields: &mut Value,
    field: &str,
    was: &Value,
    to: &Value,
    time: &WorkTime,
) -> Result<(), StoreError> {
    let old = &fields[field];
    let to = if is_sprint(to) || is_sprint(was) || is_sprint(old) {
        let mut sprints = Vec::new();
        for sprint in list(old) {
            // It can be the chosen one, reopened.
            if is_closed(db, sprint)? && !has(list(to), sprint) {
                sprints.push(sprint.clone());
            }
        }
        sprints.extend(list(to).iter().cloned());
        json!(sprints)
    } else {
        to.clone()
    };
    if let Some(name) = time_name(field) {
        put_time(fields, name, to.as_f64().unwrap_or(0.0) as i64, time);
    }
    set(fields, field, to);
    Ok(())
}

/// Puts an amount of time where Jira has it as a text too.
pub(super) fn put_time(fields: &mut Value, name: &str, seconds: i64, time: &WorkTime) {
    if !fields[TIME].is_object() {
        fields[TIME] = json!({});
    }
    fields[TIME][name] = json!(duration::write(seconds, time));
    fields[TIME][format!("{name}Seconds")] = json!(seconds);
}

/// Work items don't have their empty fields.
fn set(fields: &mut Value, field: &str, value: Value) {
    match &value {
        Value::Null => drop(fields.as_object_mut().map(|all| all.remove(field))),
        Value::Array(all) if all.is_empty() => set(fields, field, Value::Null),
        _ => fields[field] = value,
    }
}

/// Adds and removes some values of a list.
pub(super) fn put_items(fields: &mut Value, field: &str, add: &[Value], remove: &[Value]) {
    let mut all = list(&fields[field]).to_vec();
    all.retain(|value| !has(remove, value));
    for value in add {
        if !has(&all, value) {
            all.push(value.clone());
        }
    }
    set(fields, field, json!(all));
}

pub(super) fn has(all: &[Value], value: &Value) -> bool {
    all.iter().any(|it| same("", it, value))
}

/// Of a change to a list, what the list doesn't have yet.
pub(super) fn still_to_do(
    now: &Value,
    add: &[Value],
    remove: &[Value],
) -> (Vec<Value>, Vec<Value>) {
    let now = list(now);
    let add = add.iter().filter(|it| !has(now, it)).cloned();
    let remove = remove.iter().filter(|it| has(now, it)).cloned();
    (add.collect(), remove.collect())
}

/// Puts a second change of a list in the first one. What the second takes back is gone, unless
/// `before`, the list without either, needs it: someone else can have done the same as the first.
pub(super) fn merge(
    (add, remove): (&mut Vec<Value>, &mut Vec<Value>),
    (then_add, then_remove): (&[Value], &[Value]),
    before: &Value,
) {
    let put = |all: &mut Vec<Value>, opposite: &mut Vec<Value>, value: &Value, is_done: bool| {
        let was_opposite = has(opposite, value);
        opposite.retain(|it| !same("", it, value));
        if !(was_opposite && is_done || has(all, value)) {
            all.push(value.clone());
        }
    };
    let before = list(before);
    for value in then_add {
        put(add, remove, value, has(before, value));
    }
    for value in then_remove {
        put(remove, add, value, !has(before, value));
    }
}

/// Whether two values of a field are equal, whatever else Jira says about them.
pub(super) fn same(field: &str, a: &Value, b: &Value) -> bool {
    if time_name(field).is_some() {
        // Jira can't take an original estimate away, only make it nothing.
        return a.as_f64().unwrap_or(0.0) == b.as_f64().unwrap_or(0.0);
    }
    let empty = (details::is_empty(field, a), details::is_empty(field, b));
    if empty.0 || empty.1 {
        return empty.0 && empty.1;
    }
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        // Jira gives a time in the time zone of whoever asks.
        (Value::String(x), Value::String(y)) => {
            let times = facts::time(x).zip(facts::time(y));
            x == y || times.is_some_and(|(x, y)| x == y)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().all(|a| b.iter().any(|b| same(field, a, b)))
        }
        (Value::Object(_), Value::Object(_)) => match (identity(a), identity(b)) {
            (Some(x), Some(y)) => x == y && identity(&a["child"]) == identity(&b["child"]),
            _ if a["type"] == "doc" => adf::same(a, b),
            _ => for_jira(a, false) == for_jira(b, false),
        },
        _ => a == b,
    }
}

/// What Jira calls the id of a value, and that id.
fn identity(value: &Value) -> Option<(&'static str, &Value)> {
    let names = ["accountId", "groupId", "id"];
    names.into_iter().find_map(|name| match &value[name] {
        id @ (Value::String(_) | Value::Number(_)) => Some((name, id)),
        _ => None,
    })
}

/// A value as Jira takes it: by id. A sprint and a team are only that id.
pub(super) fn for_jira(value: &Value, only_id: bool) -> Value {
    match value {
        Value::Array(all) => all.iter().map(|value| for_jira(value, only_id)).collect(),
        Value::Object(fields) => {
            if let Some((name, id)) = identity(value) {
                if only_id || is_sprint(value) {
                    return id.clone();
                }
                let mut ours = json!({name: id});
                if value["child"].is_object() {
                    ours["child"] = for_jira(&value["child"], false);
                }
                return ours;
            }
            if value["type"] == "doc" {
                return value.clone();
            }
            if let Some(known) = fields.get("issuerestrictions").and_then(restriction) {
                return known;
            }
            let fields = fields.iter().filter(|(name, _)| *name != "shouldDisplay");
            let fields: Map<_, _> = fields
                .map(|(name, value)| (name.clone(), for_jira(value, false)))
                .collect();
            fields.into()
        }
        value => value.clone(),
    }
}

/// The roles that a work item is restricted to. Jira takes them in another shape than it gives
/// them, and nothing at all for everyone. `None` for something that isn't a role: that must never
/// turn into "everyone".
// Measured on 2026-12-26: Jira wants `projectrole` on top, and takes `null`. The free test site
// refuses every role, so `restrictionValue` comes from Atlassian's community.
fn restriction(kinds: &Value) -> Option<Value> {
    let kinds = kinds.as_object()?;
    let is_empty = |all: &Value| all.as_array().is_some_and(Vec::is_empty);
    let mut used = kinds.iter().filter(|(_, all)| !is_empty(all));
    let Some((kind, roles)) = used.next() else {
        return Some(Value::Null);
    };
    if kind != "projectrole" || used.next().is_some() {
        return None;
    }
    let role = |role: &Value| match &role["id"] {
        Value::String(id) => Some(json!({"restrictionValue": id})),
        Value::Number(id) => Some(json!({"restrictionValue": id.to_string()})),
        _ => None,
    };
    let roles: Option<Vec<Value>> = roles.as_array()?.iter().map(role).collect();
    Some(json!({"projectrole": roles?}))
}

/// The body that gives a field this value.
pub(super) fn body(field: &str, to: &Value, only_id: bool) -> Value {
    match time_name(field) {
        // Without an original estimate, Jira would copy the time that is left into it.
        Some(name) => json!({"fields": {TIME: {name: minutes(to)}}}),
        None => json!({"fields": {field: for_jira(to, only_id)}}),
    }
}

/// Never hours, because in some languages Jira reads "1.5h" as 15 hours.
pub(super) fn minutes(seconds: &Value) -> String {
    let minutes = seconds.as_f64().unwrap_or(0.0) / 60.0;
    format!("{}m", minutes.round())
}

/// The body that adds these and removes those.
pub(super) fn items_body(field: &str, add: &[Value], remove: &[Value]) -> Value {
    let act = |name: &'static str, all: &[Value]| -> Vec<Value> {
        let act = |value| json!({name: for_jira(value, false)});
        all.iter().map(act).collect()
    };
    let all = [act("add", add), act("remove", remove)].concat();
    json!({"update": {field: all}})
}

/// A line such as "Priority: Low to High". Only the name for a long text.
pub(super) fn words(field: &str, name: &str, from: &Value, to: &Value) -> String {
    if is_long(field, from) || is_long(field, to) {
        return name.into();
    }
    let text = |value| one_line(field, value).unwrap_or_default();
    format!("{name}: {} to {}", text(from), text(to))
}

/// A value with all of its text, also when that is long.
pub(super) fn in_full(field: &str, value: &Value) -> String {
    match value {
        Value::String(text) if is_long(field, value) => text.clone(),
        value => one_line(field, value).unwrap_or_else(|| adf::plain(value)),
    }
}

/// Whether someone wrote this. A date is chosen.
pub(super) fn is_written(value: &Value) -> bool {
    match value {
        Value::String(text) => facts::date(text).is_none() && facts::time(text).is_none(),
        value => value["type"] == "doc",
    }
}

/// Whether it takes work to type this again.
pub(super) fn is_long(field: &str, value: &Value) -> bool {
    one_line(field, value).is_none_or(|text| text.chars().count() > LONGEST)
}

/// `None` for something that has no short text.
pub(super) fn one_line(field: &str, value: &Value) -> Option<String> {
    if time_name(field).is_some() {
        return Some(match value.as_f64() {
            None | Some(0.0) => "None".into(),
            Some(seconds) => duration::in_hours(seconds as i64),
        });
    }
    if details::is_empty(field, value) {
        return Some("None".into());
    }
    match value {
        Value::Number(number) => Some(number.as_f64()?.to_string()),
        Value::String(text) if text.contains('\n') => None,
        Value::String(text) if text.contains('T') && facts::time(text).is_some() => {
            Some(text.get(..16)?.replace('T', " "))
        }
        // ponytail: a text field of the site that has only a date in it reads as one too. Its kind
        // isn't known here.
        Value::String(text) if !matches!(field, "summary" | "labels") => {
            let day = facts::date(text).map(|day| day.format("%-d %b %Y").to_string());
            Some(day.unwrap_or_else(|| text.clone()))
        }
        Value::Array(all) => {
            let all: Option<Vec<String>> = all.iter().map(|value| one_line(field, value)).collect();
            Some(all?.join(", "))
        }
        // A parent has only its key.
        Value::Object(_) => name_of(value).or_else(|| Some(value["key"].as_str()?.into())),
        value => name_of(value),
    }
}
