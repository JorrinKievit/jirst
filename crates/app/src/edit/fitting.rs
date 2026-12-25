//! What a work item needs to fit in the form of another space or work type, and what doesn't fit.

use gpui_kit::{
    AnyElement, App, Entity, FocusHandle, Focusable, IntoElement, component::form, prelude::*,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    facts::Named,
    forms::{Form, Purpose},
    jql::Names,
    model::WorkItem,
};
use serde_json::{Map, Value};

use crate::{
    create::{fits, id_of, is_apart, is_empty},
    fields::{FieldEditor, can_edit},
    shell::Shell,
};

/// These have a place of their own in a dialog, or aren't something to lose.
const APART: &[&str] = &[
    "summary",
    "assignee",
    "reporter",
    "parent",
    "comment",
    "worklog",
    "resolution",
];

/// A field to fill in.
pub(super) struct Row {
    pub field: FormField,
    pub editor: Entity<FieldEditor>,
}

impl Row {
    pub fn render(&self) -> AnyElement {
        let field = form::field().label(self.field.name.clone());
        let field = field.required(self.field.required);
        field.child(self.editor.clone()).into_any_element()
    }
}

/// The values in these. `Err` has the first one that is wrong, and all of those say why.
pub(super) fn answers<'a>(
    rows: impl IntoIterator<Item = &'a Row>,
    cx: &mut App,
) -> Result<Map<String, Value>, FocusHandle> {
    let (mut all, mut wrong) = (Map::new(), None);
    for row in rows {
        let is_right = row.editor.update(cx, |editor, cx| {
            // A label that someone typed and didn't end counts too.
            editor.end(cx).is_ok() && editor.check(cx)
        });
        match row.editor.read(cx).value(cx) {
            Ok(value) if is_right => drop(all.insert(row.field.id.clone(), value)),
            _ => wrong = wrong.or_else(|| Some(row.editor.focus_handle(cx))),
        }
    }
    wrong.map_or(Ok(all), Err)
}

/// The required fields of a form that this work item has nothing for.
pub(super) fn missing(item: &WorkItem, form: &Form) -> Vec<FormField> {
    let fields = form.fields.iter().filter(|field| {
        let value = &item.fields[&field.id];
        field.required
            && field.default.is_none()
            && !is_apart(field)
            && !matches!(&*field.id, "summary" | "parent")
            && (is_empty(value) || !fits(&field.kind, value))
    });
    fields.cloned().collect()
}

/// Whether Jirst can fill this in for a move or a copy. Jira doesn't document how it takes an
/// amount of time in a move.
pub(super) fn can_fill(field: &FormField, is_subtask: bool) -> bool {
    can_edit(&field.kind, is_subtask) && field.kind != FieldKind::Time
}

/// What a work item has in the fields of `own` and can't keep in those of `takes`, by name.
pub(super) fn lost(
    item: &WorkItem,
    own: &[FormField],
    takes: &[FormField],
    names_of: Option<&Names>,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for field in own {
        let value = &item.fields[&field.id];
        let is_code = names_of.is_some_and(|names| names.is_code(&field.id));
        if is_code || is_apart(field) || APART.contains(&&*field.id) || is_empty(value) {
            continue;
        }
        let new = takes.iter().find(|it| it.id == field.id);
        if new.is_some_and(|new| fits(&new.kind, value)) {
            continue;
        }
        let name = match &field.kind {
            FieldKind::Versions(_) | FieldKind::Components(_) => {
                let left = value.as_array().into_iter().flatten();
                // Only those that aren't there.
                let left = left.filter(|it| new.is_none_or(|new| !fits(&new.kind, it)));
                let left: Vec<&str> = left.filter_map(|it| it["name"].as_str()).collect();
                format!("{}: {}", field.name, left.join(", "))
            }
            _ => field.name.clone(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A status, priority or space to choose, as Jira gives it.
pub(super) fn json_of(it: &Named) -> Value {
    serde_json::json!({"id": &*it.id, "name": &*it.name})
}

pub(super) fn chosen(editor: &Entity<FieldEditor>, cx: &App) -> Option<String> {
    editor.read(cx).value(cx).ok().as_ref().and_then(id_of)
}

/// A field that only a dialog has.
pub(super) fn field_for(id: &str, name: impl Into<String>, kind: FieldKind) -> FormField {
    FormField {
        id: id.into(),
        name: name.into(),
        required: true,
        kind,
        default: None,
        operations: Vec::new(),
    }
}

impl Shell {
    /// A form that is in the local copy. Both are ids.
    pub(super) fn form_of(&self, space: &str, kind: &str, purpose: Purpose) -> Option<Form> {
        let store = self.copy.store.borrow();
        store.as_ref()?.form(space, kind, purpose).ok()?
    }
}
