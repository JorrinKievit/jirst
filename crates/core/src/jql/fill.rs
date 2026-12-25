//! What a new work item needs for a query to find it.

use serde_json::{Map, Value as Json, json};

use super::{Clause, Names, Op, Query, Value};
use crate::{
    ask::{FieldKind, FormField},
    edits::Person,
    facts::Named,
};

/// The fields that a query asks for in so many words, such as `labels = web AND assignee =
/// currentUser()`, with values as Jira gives them. Only what is on the form, and nothing for what
/// can be right in several ways.
pub fn fill_in(query: &Query, names: &Names, form: &[FormField], me: &Person) -> Map<String, Json> {
    let mut all = Map::new();
    if let Some(clause) = &query.clause {
        fill(clause, names, form, me, &mut all);
    }
    all
}

fn fill(
    clause: &Clause,
    names: &Names,
    form: &[FormField],
    me: &Person,
    all: &mut Map<String, Json>,
) {
    let (name, value) = match clause {
        Clause::And(clauses) => {
            return clauses.iter().for_each(|it| fill(it, names, form, me, all));
        }
        Clause::Term {
            field,
            op: Op::Equal,
            value,
        } => (field, value),
        Clause::Term {
            field,
            op: Op::In,
            value: Value::List(values),
        } if values.len() == 1 => (field, &values[0]),
        _ => return,
    };
    let id = names.field_id(name).map_or(&**name, |(id, _)| id);
    let Some(field) = form.iter().find(|it| it.id == id) else {
        return;
    };
    let Some(one) = value_of(field, value, me) else {
        return;
    };
    match all.get_mut(id) {
        // `labels = a AND labels = b` needs both.
        Some(Json::Array(more)) => more.extend(one.as_array().into_iter().flatten().cloned()),
        Some(_) => {}
        None => drop(all.insert(id.into(), one)),
    }
}

fn value_of(field: &FormField, value: &Value, me: &Person) -> Option<Json> {
    let text = match value {
        Value::Function { name, .. } => {
            let is_me = field.kind == FieldKind::Person && name.eq_ignore_ascii_case("currentUser");
            return is_me.then(|| me.json());
        }
        Value::Word(text) | Value::Quoted(text) => text,
        Value::Empty | Value::List(_) => return None,
    };
    let called = match field.id.starts_with("customfield_") {
        true => "value",
        false => "name",
    };
    let one = |all: &[Named]| {
        let is_it = |it: &&Named| *it.id == **text || it.name.eq_ignore_ascii_case(text);
        let it = all.iter().find(is_it)?;
        Some(json!({"id": &*it.id, called: &*it.name}))
    };
    match &field.kind {
        FieldKind::Labels => Some(json!([text])),
        FieldKind::Person if *text == me.id => Some(me.json()),
        FieldKind::Choice(all) => one(all),
        FieldKind::Choices(all) => one(all).map(|it| json!([it])),
        FieldKind::Versions(all) | FieldKind::Components(all) => {
            one(all).map(|it| json!([{"id": it["id"], "name": it[called]}]))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jql::{
        parse,
        tests::{ME, Site},
    };

    fn field(id: &str, kind: FieldKind) -> FormField {
        FormField {
            id: id.into(),
            name: id.into(),
            required: false,
            kind,
            default: None,
            operations: vec!["set".into()],
        }
    }

    #[test]
    fn a_query_fills_in_a_new_work_item() {
        let site = Site::new();
        let named = |id: &str, name: &str| Named {
            id: id.into(),
            name: name.into(),
        };
        let form = [
            field("labels", FieldKind::Labels),
            field("assignee", FieldKind::Person),
            field("priority", FieldKind::Choice(vec![named("2", "High")])),
            field(
                "components",
                FieldKind::Components(vec![named("7", "Web app")]),
            ),
        ];
        let me = Person {
            id: ME.into(),
            name: "Kim".into(),
            email: None,
        };
        let kim = json!({"accountId": ME, "displayName": "Kim"});
        let web = json!([{"id": "7", "name": "Web app"}]);
        let high = json!({"id": "2", "name": "High"});
        for (jql, expected) in [
            ("labels = web", json!({"labels": ["web"]})),
            (
                "project = X AND (labels = a AND labels in (b)) ORDER BY Rank",
                json!({"labels": ["a", "b"]}),
            ),
            ("assignee = currentUser()", json!({"assignee": kim})),
            (
                "priority = high AND component = \"web app\"",
                json!({"priority": high, "components": web}),
            ),
            // Any of these could be right, or none.
            ("labels = a OR labels = b", json!({})),
            ("labels in (a, b)", json!({})),
            ("labels != a AND NOT labels = b", json!({})),
            ("assignee is EMPTY AND priority = Unheard", json!({})),
            ("status = Done", json!({})),
            ("", json!({})),
        ] {
            let query = parse(jql).unwrap();
            let filled = fill_in(&query, &site.names, &form, &me);
            assert_eq!(Json::Object(filled), expected, "{jql}");
        }
    }
}
