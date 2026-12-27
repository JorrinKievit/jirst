use super::{
    FirstRow, FoldRow, Group, LastRow, OpenRow, Place, RowDown, RowUp, Shortcut, StarBoard,
    UnfoldRow,
};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Sidebar",
    shortcuts: &[
        Shortcut {
            name: "Next row",
            side: None,
            place: Place::Sidebar,
            keys: &["down"],
            action: || Box::new(RowDown),
        },
        Shortcut {
            name: "Previous row",
            side: None,
            place: Place::Sidebar,
            keys: &["up"],
            action: || Box::new(RowUp),
        },
        Shortcut {
            name: "First row",
            side: None,
            place: Place::Sidebar,
            keys: &["home"],
            action: || Box::new(FirstRow),
        },
        Shortcut {
            name: "Last row",
            side: None,
            place: Place::Sidebar,
            keys: &["end"],
            action: || Box::new(LastRow),
        },
        Shortcut {
            name: "Open what the keyboard is on",
            side: None,
            place: Place::Sidebar,
            keys: &["enter"],
            action: || Box::new(OpenRow),
        },
        Shortcut {
            name: "Star the row",
            side: Some(Side::Jira),
            place: Place::Sidebar,
            keys: &["s", "space"],
            action: || Box::new(StarBoard),
        },
        Shortcut {
            name: "Hide the boards of a space",
            side: Some(Side::Jira),
            place: Place::Sidebar,
            keys: &["left"],
            action: || Box::new(FoldRow),
        },
        Shortcut {
            name: "Show the boards of a space",
            side: Some(Side::Jira),
            place: Place::Sidebar,
            keys: &["right"],
            action: || Box::new(UnfoldRow),
        },
    ],
};
