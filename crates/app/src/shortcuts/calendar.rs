use super::{Group, NextPage, Place, PreviousPage, Shortcut, Today};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Calendar",
    shortcuts: &[
        Shortcut {
            name: "Go to today",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["t"],
            action: || Box::new(Today),
        },
        Shortcut {
            name: "Next month",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["pagedown"],
            action: || Box::new(NextPage),
        },
        Shortcut {
            name: "Previous month",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["pageup"],
            action: || Box::new(PreviousPage),
        },
    ],
};
