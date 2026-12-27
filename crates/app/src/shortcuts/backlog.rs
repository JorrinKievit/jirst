use super::{Group, Place, Shortcut, ToggleEpics, ToggleVersions};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Backlog",
    shortcuts: &[
        // After "Edit description", so the backlog wins.
        Shortcut {
            name: "Show or hide epics",
            side: Some(Side::Jira),
            place: Place::Backlog,
            keys: &["e"],
            action: || Box::new(ToggleEpics),
        },
        Shortcut {
            name: "Show or hide versions",
            side: Some(Side::Jira),
            place: Place::Backlog,
            keys: &["v"],
            action: || Box::new(ToggleVersions),
        },
    ],
};
