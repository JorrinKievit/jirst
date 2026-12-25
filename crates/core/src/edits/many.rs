//! What several work items have in common, so they can be changed at once.

use std::mem::discriminant;

use super::{
    StatusRef, Transition,
    fields::{ORIGINAL, REMAINING},
};
use crate::{
    ask::{FieldKind, FormField},
    facts::Named,
    forms::Form,
};

/// As in Jira. More would keep sync busy for an hour.
pub const MOST_AT_ONCE: usize = 1000;

/// Jira offers these for one work item at a time.
const ONE_BY_ONE: [&str; 7] = [
    "summary",
    "description",
    "environment",
    "attachment",
    "resolution",
    ORIGINAL,
    REMAINING,
];

/// A status that at least one of several work items can go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub to: StatusRef,
    pub can: Vec<(u64, Transition)>,
    pub cannot: Vec<u64>,
}

/// The fields that are in all of these forms, with only the choices they share.
pub fn shared_fields(forms: &[&Form]) -> Vec<FormField> {
    let Some((first, others)) = forms.split_first() else {
        return Vec::new();
    };
    let is_offered = |field: &&FormField| {
        field.kind != FieldKind::Unknown && !ONE_BY_ONE.contains(&field.id.as_str())
    };
    let in_all = |field: &FormField| {
        let mut shared = field.clone();
        for form in others {
            let other = form.fields.iter().find(|it| it.id == field.id)?;
            shared.kind = in_both(shared.kind, &other.kind)?;
            shared.required |= other.required;
            shared.operations.retain(|it| other.operations.contains(it));
        }
        Some(shared)
    };
    let offered = first.fields.iter().filter(is_offered);
    offered.filter_map(in_all).collect()
}

/// `None` when nobody could fill it in for both.
fn in_both(ours: FieldKind, theirs: &FieldKind) -> Option<FieldKind> {
    use FieldKind::{
        Cascade, Choice, Choices, Components, Security, Versions, WorkType as OfWorkType,
    };
    let both = |ours: Vec<Named>, theirs: &[Named]| -> Option<Vec<Named>> {
        let is_shared = |it: &Named| theirs.iter().any(|other| other.id == it.id);
        let both: Vec<Named> = ours.into_iter().filter(is_shared).collect();
        (!both.is_empty()).then_some(both)
    };
    Some(match (ours, theirs) {
        (Choice(a), Choice(b)) => Choice(both(a, b)?),
        (Choices(a), Choices(b)) => Choices(both(a, b)?),
        (Versions(a), Versions(b)) => Versions(both(a, b)?),
        (Components(a), Components(b)) => Components(both(a, b)?),
        (OfWorkType(a), OfWorkType(b)) => OfWorkType(both(a, b)?),
        (Security(a), Security(b)) => Security(both(a, b)?),
        (Cascade(a), Cascade(b)) => {
            let shared = a.into_iter().filter_map(|(above, below)| {
                let (_, theirs) = b.iter().find(|(it, _)| it.id == above.id)?;
                Some((above, both(below, theirs).unwrap_or_default()))
            });
            let shared: Vec<_> = shared.collect();
            (!shared.is_empty()).then_some(Cascade(shared))?
        }
        (a, b) if discriminant(&a) == discriminant(b) => a,
        _ => return None,
    })
}

/// Every status that at least one of these can go to, from the transitions of each.
pub fn shared_moves(items: &[(u64, &[Transition])]) -> Vec<Move> {
    let mut moves: Vec<Move> = Vec::new();
    for (_, all) in items {
        for transition in all.iter().filter(|it| !it.looped) {
            if !moves.iter().any(|it| it.to.id == transition.to.id) {
                moves.push(Move {
                    to: transition.to.clone(),
                    can: Vec::new(),
                    cannot: Vec::new(),
                });
            }
        }
    }
    for one in &mut moves {
        for (item, all) in items {
            // As for one card: the way without a form when there is one.
            let ways = all.iter().filter(|it| !it.looped && it.to.id == one.to.id);
            match ways.min_by_key(|it| it.has_form) {
                Some(way) => one.can.push((*item, way.clone())),
                None => one.cannot.push(*item),
            }
        }
    }
    moves
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;

    use super::*;

    fn named(ids: &[&str]) -> Vec<Named> {
        let named = |id: &&str| Named {
            id: (*id).into(),
            name: format!("Name {id}").into(),
        };
        ids.iter().map(named).collect()
    }

    fn field(id: &str, kind: FieldKind) -> FormField {
        FormField {
            id: id.into(),
            name: id.into(),
            required: false,
            kind,
            default: None,
            operations: vec!["add".into(), "set".into()],
        }
    }

    fn form(fields: Vec<FormField>) -> Form {
        Form {
            fields,
            statuses: Vec::new(),
            at: Utc::now(),
        }
    }

    #[test]
    fn fields_in_common() {
        let all = |versions: &[&str], priorities: &[&str]| {
            vec![
                field("summary", FieldKind::Text),
                field("description", FieldKind::LongText),
                field("environment", FieldKind::LongText),
                field("resolution", FieldKind::Choice(named(&["1"]))),
                field(ORIGINAL, FieldKind::Time),
                field("assignee", FieldKind::Person),
                field("labels", FieldKind::Labels),
                field("priority", FieldKind::Choice(named(priorities))),
                field("duedate", FieldKind::Date),
                field("fixVersions", FieldKind::Versions(named(versions))),
                field("customfield_1", FieldKind::Unknown),
            ]
        };
        let mut a = form(all(&["10", "11"], &["1", "2", "3"]));
        a.fields.push(field("customfield_2", FieldKind::Number));
        a.fields.push(field("customfield_3", FieldKind::Number));
        let mut b = form(all(&["20"], &["2", "3", "4"]));
        b.fields.push(field("customfield_3", FieldKind::Text));
        b.fields[6].operations = vec!["set".into()];
        b.fields[8].required = true;
        let shared = shared_fields(&[&a, &b]);
        let ids: Vec<_> = shared.iter().map(|it| &*it.id).collect();
        assert_eq!(ids, ["assignee", "labels", "priority", "duedate"]);
        assert_eq!(shared[1].operations, ["set"]);
        assert!(shared[2].kind == FieldKind::Choice(named(&["2", "3"])));
        assert!(shared[3].required);
        // One form has everything in common with itself, but for what goes one by one.
        assert_eq!(shared_fields(&[&a]).len(), 7);
        assert!(shared_fields(&[]).is_empty());
    }

    #[test]
    fn moves_in_common() {
        let way = |id: &str, to: &str, has_form: bool| Transition {
            id: id.into(),
            name: format!("To {to}"),
            to: StatusRef::of(&json!({"id": to, "name": to})).unwrap(),
            has_form,
            looped: false,
        };
        let mut again = way("9", "todo", false);
        again.looped = true;
        let one = [way("1", "doing", false), way("2", "done", true), again];
        // Another workflow with a status of the first one, and two ways to it.
        let other = [way("31", "done", true), way("32", "done", false)];
        let moves = shared_moves(&[(1, &one), (2, &one), (3, &other), (4, &[])]);
        let seen: Vec<_> = moves
            .iter()
            .map(|it| {
                let can: Vec<_> = it.can.iter().map(|(id, way)| (*id, &*way.id)).collect();
                (&*it.to.id, can, it.cannot.clone())
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("doing", vec![(1, "1"), (2, "1")], vec![3, 4]),
                ("done", vec![(1, "2"), (2, "2"), (3, "32")], vec![4]),
            ]
        );
    }
}
