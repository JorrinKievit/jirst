use super::{GoToTab, Group, Place, Shortcut};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Tabs of a space",
    shortcuts: &[
        // The first three are Jira's own. It has none for the others.
        Shortcut {
            name: "Go to backlog",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["1"],
            action: || Box::new(GoToTab("Backlog")),
        },
        Shortcut {
            name: "Go to board",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["2"],
            action: || Box::new(GoToTab("Board")),
        },
        Shortcut {
            name: "Go to reports",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["3"],
            action: || Box::new(GoToTab("Reports")),
        },
        Shortcut {
            name: "Go to summary",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["4"],
            action: || Box::new(GoToTab("Summary")),
        },
        Shortcut {
            name: "Go to timeline",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["5"],
            action: || Box::new(GoToTab("Timeline")),
        },
        Shortcut {
            name: "Go to calendar",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["6"],
            action: || Box::new(GoToTab("Calendar")),
        },
        Shortcut {
            name: "Go to list",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["7"],
            action: || Box::new(GoToTab("List")),
        },
        Shortcut {
            name: "Go to releases",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["8"],
            action: || Box::new(GoToTab("Releases")),
        },
        Shortcut {
            name: "Go to components",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["9"],
            action: || Box::new(GoToTab("Components")),
        },
    ],
};
