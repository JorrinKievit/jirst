//! The colour of an epic, and whether it is done. In a team-managed space the colour is a field of
//! the form. In a company-managed one Jira has another address for both.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use super::Change;
use crate::{
    forms::Purpose,
    model::WorkItem,
    store::{Store, StoreError},
};

/// The colours as Jira's field has them. The place of each, from 1, is its number in `color_1`.
const COLOURS: [&str; 14] = [
    "dark_grey",
    "dark_yellow",
    "yellow",
    "dark_blue",
    "dark_teal",
    "green",
    "purple",
    "dark_purple",
    "orange",
    "blue",
    "teal",
    "grey",
    "dark_green",
    "dark_orange",
];

/// What Jira calls the fields with the colour and with "Epic Status".
const COLOUR: &str = "jsw-issue-color";
const STATUS: &str = "gh-epic-status";

/// The id and name of one of those fields.
fn field(db: &Connection, custom: &str) -> Result<Option<(String, String)>, StoreError> {
    let sql = "SELECT id, name FROM reference WHERE kind = 'field'
               AND json_extract(json, '$.schema.custom') = 'com.pyxis.greenhopper.jira:' || ?1";
    let mut query = db.prepare_cached(sql)?;
    let row = query.query_row([custom], |row| Ok((row.get(0)?, row.get(1)?)));
    Ok(row.optional()?)
}

pub(super) fn colour_field(db: &Connection) -> Result<Option<String>, StoreError> {
    Ok(field(db, COLOUR)?.map(|(id, _)| id))
}

/// Shows it the way Jira will have it.
pub(super) fn apply(
    db: &Connection,
    item: &mut WorkItem,
    colour: Option<&str>,
    done: Option<bool>,
) -> Result<(), StoreError> {
    if let (Some(colour), Some(field)) = (colour, colour_field(db)?) {
        item.fields[field] = json!(colour);
    }
    if let (Some(done), Some((field, _))) = (done, field(db, STATUS)?) {
        match done {
            // Jira has this word on a site in any language. The id is its own, and comes with the
            // next version.
            true => item.fields[field] = json!({"id": "edit-done", "value": "Done"}),
            false => drop(item.fields.as_object_mut().map(|all| all.remove(&field))),
        }
    }
    Ok(())
}

/// `None` for a colour that Jira doesn't have.
pub(super) fn body(colour: Option<&str>, done: Option<bool>) -> Option<Value> {
    let mut body = json!({});
    if let Some(colour) = colour {
        let at = COLOURS.iter().position(|it| *it == colour)?;
        body["color"] = json!({"key": format!("color_{}", at + 1)});
    }
    if let Some(done) = done {
        body["done"] = json!(done);
    }
    Some(body)
}

/// A colour as people read it, such as "dark grey".
pub(super) fn words(colour: &str) -> String {
    match colour {
        "" => "None".into(),
        colour => colour.replace('_', " "),
    }
}

impl Store {
    /// The id of the field with the colour of an epic.
    pub(super) fn colour_field(&self) -> Result<Option<String>, StoreError> {
        colour_field(&self.db)
    }

    /// The change that gives an epic one of Jira's 14 colours, such as `dark_grey`. `None` when
    /// this site has no colours, or not this one.
    pub fn epic_colour(&self, epic: u64, to: &str) -> Result<Option<Change>, StoreError> {
        let Some(key) = self.key_of(epic)? else {
            return Ok(None);
        };
        let (Some(item), Some((field, name))) = (self.work_item(&key)?, field(&self.db, COLOUR)?)
        else {
            return Ok(None);
        };
        if !COLOURS.contains(&to) {
            return Ok(None);
        }
        let id = |field: &str| item.fields[field]["id"].as_str().unwrap_or_default();
        let form = self.form(id("project"), id("issuetype"), Purpose::Edit)?;
        let is_field = match form {
            Some(form) => form.fields.iter().any(|it| it.id == field),
            // Of a team-managed space.
            None => item.fields["project"]["simplified"] == true,
        };
        let from = item.fields[&field].clone();
        Ok(Some(match is_field {
            true => Change::Field {
                field,
                name,
                from,
                to: json!(to),
            },
            false => {
                let from = from.as_str().unwrap_or_default().into();
                Change::Epic {
                    colour: Some((from, to.into())),
                    done: None,
                }
            }
        }))
    }
}
