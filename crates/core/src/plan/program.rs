//! A program board: teams as rows, and periods of a few weeks as columns.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramBoard {
    pub name: String,
    pub start: NaiveDate,
    /// How long each column is.
    pub weeks: u8,
    pub columns: u8,
    /// The id of a field and that of a value in it. Other work isn't on the board.
    pub only: Option<(String, String)>,
    /// The ids of the sprints in each column, by the id of the team.
    pub sprints: BTreeMap<String, Vec<Vec<u64>>>,
}
