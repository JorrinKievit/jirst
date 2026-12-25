//! The teams of a plan and how much they can do.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Source;
use crate::edits::Person;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanTeam {
    /// Of the team at Atlassian, or `plan:` with something random for one of this plan only.
    pub id: String,
    /// Empty when Jira gave only the id. Work items have the name too.
    pub name: String,
    pub people: Vec<Person>,
    pub style: Style,
    /// Its sprints are those of this board, and work that this finds is for this team.
    pub source: Option<Source>,
    /// How long its sprints are.
    pub weeks: u8,
    /// Points per sprint, or else hours or days per week.
    pub capacity: f64,
    /// Another capacity, by the id of a period.
    pub other: BTreeMap<String, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    Sprints,
    Weeks,
}
