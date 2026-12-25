//! What is different in a scenario, as words and as a corner on what changed.

use std::collections::{HashMap, HashSet};

use chrono::DateTime;
use gpui_kit::{App, IntoElement, SharedString, div, prelude::*, px};
use jirst_core::{
    board::CardColour,
    edits::{Change, Step},
    model::{RefKind, Reference, WorkItem},
    plan::Reviewed,
};
use serde_json::{Value, json};

use crate::{all_work::cell, fields::Help, theme::ActiveRoles, ui::card_colour};

/// These have no column of their own, so the first one shows that they changed.
const IN_WORK: [&str; 4] = ["summary", "parent", RANK, NEW];
const RANK: &str = "rank";
const NEW: &str = "new";

/// One thing that changed on a work item.
#[derive(Clone)]
pub struct Mark {
    /// The id of the field.
    field: String,
    name: SharedString,
    /// Such as "Was 12 Jan".
    was: SharedString,
}

/// What the rows and bars of a plan show more than those of another list.
#[derive(Clone, Default)]
pub struct Marks {
    colour: Option<CardColour>,
    changed: HashMap<u64, Vec<Mark>>,
    /// What is wrong with a work item.
    pub wrong: HashMap<u64, SharedString>,
    /// The place of each in the order.
    pub places: HashMap<u64, usize>,
    /// The text in the columns that only a plan has, by column and work item. Also that of another
    /// column, when the plan knows better than its field.
    pub cells: HashMap<String, HashMap<u64, SharedString>>,
    /// The column with the team, which a scenario can change without a field.
    pub team_column: Option<String>,
}

/// Whether this column is one that only a plan has. Nobody changes those in their place.
pub fn is_own(column: &str) -> bool {
    column.starts_with("plan:")
}

/// The id of the field that a step changes, for the column that shows it.
fn field_of(change: &Change) -> &str {
    match change {
        Change::Status { .. } => "status",
        Change::Assignee { .. } => "assignee",
        Change::Field { field, .. }
        | Change::Items { field, .. }
        | Change::Estimate { field, .. } => field,
        Change::Link { .. } | Change::Unlink { .. } => "issuelinks",
        Change::Rank { .. } => RANK,
        _ => NEW,
    }
}

/// A value of a field, as a cell shows it. "Nothing" when it is empty.
pub fn text_of(field: &str, value: &Value, help: &Help) -> String {
    let reference = Reference {
        kind: RefKind::Field,
        id: field.into(),
        name: String::new(),
        json: json!({}),
    };
    let item = WorkItem {
        id: 0,
        key: String::new(),
        space_key: String::new(),
        updated: DateTime::UNIX_EPOCH,
        fields: json!({field: value}),
    };
    match cell::words(&item, &reference, help) {
        text if text.is_empty() => "nothing".into(),
        text => text,
    }
}

/// What is there now and what someone wants, as text.
pub fn both(reviewed: &Reviewed, steps: &[Step], help: &Help) -> (String, String, String) {
    let change = reviewed
        .step
        .and_then(|at| steps.get(at))
        .map(|it| &it.change);
    let text = |value: &Value| match change {
        Some(Change::Link { .. } | Change::Unlink { .. }) => match value["key"].as_str() {
            Some(key) => crate::board::card::shown_key(key).to_string(),
            None => "nothing".into(),
        },
        Some(Change::Create(_)) | None => {
            let name = value["name"].as_str().or(value["id"].as_str());
            name.unwrap_or("nothing").to_string()
        }
        Some(Change::Rank { .. }) => String::new(),
        Some(change) => text_of(field_of(change), value, help),
    };
    (
        text(&reviewed.was),
        text(&reviewed.now),
        text(&reviewed.wanted),
    )
}

impl Marks {
    pub fn new(colour: CardColour, all: &[Reviewed], steps: &[Step], help: &Help) -> Marks {
        let mut changed: HashMap<u64, Vec<Mark>> = HashMap::new();
        let new = steps
            .iter()
            .filter(|it| matches!(it.change, Change::Create(_)));
        let new: HashSet<u64> = new.map(|it| it.item).collect();
        for reviewed in all {
            let change = reviewed.step.and_then(|at| steps.get(at));
            let field = change.map_or("team", |it| field_of(&it.change));
            // Everything about a new one is new.
            if new.contains(&reviewed.item) && field != NEW {
                continue;
            }
            // Jira can have it by now.
            if change.is_some() && field != RANK && reviewed.now == reviewed.wanted {
                continue;
            }
            let was = match field {
                NEW => "New in this scenario".into(),
                RANK => "Has another place in this scenario".into(),
                "issuelinks" => format!("{} changed", reviewed.name),
                _ => format!("Was {}", both(reviewed, steps, help).1),
            };
            changed.entry(reviewed.item).or_default().push(Mark {
                field: field.into(),
                name: reviewed.name.clone().into(),
                was: was.into(),
            });
        }
        Marks {
            colour: Some(colour),
            changed,
            ..Marks::default()
        }
    }

    fn of(&self, item: u64) -> impl Iterator<Item = &Mark> {
        self.changed.get(&item).into_iter().flatten()
    }

    /// The text of a cell that isn't in a field. `None` when the field has it.
    pub fn text(&self, item: u64, column: &str) -> Option<SharedString> {
        let text = self.cells.get(column).and_then(|all| all.get(&item));
        text.cloned()
            .or_else(|| is_own(column).then(SharedString::default))
    }

    /// What to say about a cell. `None` when it is as in Jira.
    pub fn on_cell(&self, item: u64, column: &str) -> Option<SharedString> {
        self.of(item)
            .find(|it| {
                let is_team = it.field == "team" && self.team_column.as_deref() == Some(column);
                is_team || it.field == column
            })
            .map(|it| it.was.clone())
    }

    /// The fields that changed. Those without a value of their own aren't in it.
    pub fn fields_of(&self, item: u64) -> impl Iterator<Item = String> {
        let own = |it: &&Mark| ![RANK, NEW, "issuelinks", "team"].contains(&&*it.field);
        self.of(item).filter(own).map(|it| it.field.clone())
    }

    /// The same about the first column, which shows what has no column.
    pub fn on_work(&self, item: u64) -> Option<SharedString> {
        let all = self.of(item);
        let all = all.filter(|it| IN_WORK.contains(&&*it.field) || it.field == "issuelinks");
        joined(all)
    }

    /// And about a bar, when one of these fields changed.
    pub fn on_bar(&self, item: u64, fields: &[String]) -> Option<SharedString> {
        let all = self.of(item);
        joined(all.filter(|it| it.field == NEW || fields.contains(&it.field)))
    }

    /// The colour of the scenario.
    fn fill(&self, cx: &App) -> gpui_kit::Hsla {
        card_colour(self.colour.unwrap_or(CardColour::Blue), cx).1
    }

    /// Beside a dot, which is too small for a corner.
    pub fn beside_dot(&self, cx: &App) -> impl IntoElement + use<> {
        let mark = div().absolute().top(px(-3.)).right(px(-3.)).size(px(7.));
        let mark = mark.rounded_full().bg(self.fill(cx));
        mark.border_1().border_color(cx.roles().page)
    }

    /// Top right on what changed.
    pub fn corner(&self, cx: &App) -> impl IntoElement + use<> {
        let corner = div().absolute().top_0().right_0().size(px(8.));
        let corner = corner.rounded_bl(px(8.)).bg(self.fill(cx));
        // A bar can have the same colour.
        let edge = cx.roles().page;
        corner.border_l_1().border_b_1().border_color(edge)
    }
}

/// Each on a line, with the name when there is more than one.
fn joined<'a>(marks: impl Iterator<Item = &'a Mark>) -> Option<SharedString> {
    let marks: Vec<&Mark> = marks.collect();
    match marks[..] {
        [] => None,
        [one] => Some(one.was.clone()),
        ref all => {
            let lines = all.iter().map(|it| match &*it.field {
                NEW | RANK | "issuelinks" => it.was.to_string(),
                _ => format!("{}: {}", it.name, it.was),
            });
            Some(lines.collect::<Vec<_>>().join("\n").into())
        }
    }
}
