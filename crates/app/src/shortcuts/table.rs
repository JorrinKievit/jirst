use super::{
    CloseRow, ColumnMenu, CopyRows, EditCell, Group, OpenTreeRow, Place, Shortcut, TickAll, TickRow,
};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Lists of work items",
    shortcuts: &[
        Shortcut {
            name: "Change the cell",
            side: Some(Side::Jira),
            place: Place::Table,
            keys: &["enter"],
            action: || Box::new(EditCell),
        },
        Shortcut {
            name: "Select the row",
            side: Some(Side::Jira),
            place: Place::Table,
            keys: &["space"],
            action: || Box::new(TickRow),
        },
        Shortcut {
            name: "Open the row",
            side: Some(Side::Jira),
            place: Place::Tree,
            keys: &["right"],
            action: || Box::new(OpenTreeRow),
        },
        Shortcut {
            name: "Close the row",
            side: Some(Side::Jira),
            place: Place::Tree,
            keys: &["left"],
            action: || Box::new(CloseRow),
        },
        Shortcut {
            name: "Select everything",
            side: Some(Side::Jira),
            place: Place::Table,
            keys: &["secondary-a"],
            action: || Box::new(TickAll),
        },
        Shortcut {
            name: "Copy the selected rows",
            side: Some(Side::Jira),
            place: Place::Table,
            keys: &["secondary-c"],
            action: || Box::new(CopyRows),
        },
        Shortcut {
            name: "Menu of the column",
            side: Some(Side::Jira),
            place: Place::Table,
            keys: &["alt-down"],
            action: || Box::new(ColumnMenu),
        },
    ],
};
