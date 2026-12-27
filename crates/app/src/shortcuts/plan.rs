use super::{Group, Place, PlanColumns, ReviewPlan, SearchPlan, Shortcut, UndoPlan};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Plan",
    shortcuts: &[
        Shortcut {
            name: "Undo a change in a plan",
            side: Some(Side::Jira),
            place: Place::OnPlan,
            keys: &["secondary-z"],
            action: || Box::new(UndoPlan),
        },
        Shortcut {
            name: "Search a plan",
            side: Some(Side::Jira),
            place: Place::OnPlan,
            keys: &["secondary-f"],
            action: || Box::new(SearchPlan),
        },
        Shortcut {
            name: "Add a column to a plan",
            side: Some(Side::Jira),
            place: Place::OnPlan,
            keys: &["a"],
            action: || Box::new(PlanColumns),
        },
        Shortcut {
            name: "Review the changes of a plan",
            side: Some(Side::Jira),
            place: Place::OnPlan,
            keys: &["r"],
            action: || Box::new(ReviewPlan),
        },
    ],
};
