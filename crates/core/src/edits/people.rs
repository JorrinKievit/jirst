//! Watching, voting and sharing.

use serde_json::{Value, json};

use super::{Change, Edit, Person};
use crate::model::WorkItem;

/// Shows whether this person watches or voted, and how many people do. Nothing shows that
/// something was shared.
pub(super) fn apply(item: &mut WorkItem, edit: &Edit, me: &Person) {
    let (field, count, mine, on) = match &edit.change {
        Change::Watch { person, on } => {
            let mine = (person.id == me.id).then_some("isWatching");
            ("watches", "watchCount", mine, *on)
        }
        Change::Vote { on } => ("votes", "votes", Some("hasVoted"), *on),
        _ => return,
    };
    let all = &mut item.fields[field];
    if let Some(mine) = mine {
        if all[mine].as_bool().unwrap_or(false) == on {
            return;
        }
        all[mine] = json!(on);
    }
    // Whether someone else watches isn't here, so for them this is what the person expects.
    let more = if on { 1 } else { -1 };
    all[count] = json!((all[count].as_i64().unwrap_or(0) + more).max(0));
}

/// The body that shares a work item. The note goes along as plain text only, or Jira would read
/// what someone typed as HTML.
pub(super) fn share_body(to: &[Person], note: &str) -> Value {
    let users: Vec<Value> = to.iter().map(|it| json!({"accountId": it.id})).collect();
    let mut body = json!({"to": {"users": users}});
    if !note.trim().is_empty() {
        body["textBody"] = json!(note);
    }
    body
}

pub(super) fn names(people: &[Person]) -> String {
    let names: Vec<&str> = people.iter().map(|it| &*it.name).collect();
    names.join(", ")
}
