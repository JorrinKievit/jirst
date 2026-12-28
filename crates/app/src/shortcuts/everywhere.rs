use super::{
    Back, Close, Create, Forward, Group, PasteFiles, Place, Shortcut, ShowPalette, ShowShortcuts,
    ToggleSidebar,
};
use crate::wiki::side::Side;

pub const KEYS: Group = Group {
    name: "Everywhere",
    shortcuts: &[
        Shortcut {
            name: "Search and commands",
            side: None,
            place: Place::Everywhere,
            // The last one is Confluence's.
            keys: match cfg!(target_os = "macos") {
                true => &["/", "secondary-k", "ctrl-alt-z"],
                false => &["/", "secondary-k", "alt-shift-z"],
            },
            action: || Box::new(ShowPalette),
        },
        Shortcut {
            name: "Create work item",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["c"],
            action: || Box::new(Create),
        },
        Shortcut {
            name: "Show or hide the sidebar",
            side: None,
            place: Place::Main,
            keys: &["[", "ctrl-["],
            action: || Box::new(ToggleSidebar),
        },
        Shortcut {
            name: "Keyboard shortcuts",
            side: None,
            place: Place::Main,
            keys: &["?", "ctrl-?"],
            action: || Box::new(ShowShortcuts),
        },
        Shortcut {
            name: "Back",
            side: None,
            place: Place::Main,
            keys: &["alt-left"],
            action: || Box::new(Back),
        },
        Shortcut {
            name: "Forward",
            side: None,
            place: Place::Main,
            keys: &["alt-right"],
            action: || Box::new(Forward),
        },
        Shortcut {
            name: "Close what is on top",
            side: None,
            place: Place::AlsoWhileTyping,
            keys: &["escape"],
            action: || Box::new(Close),
        },
        Shortcut {
            name: "Attach what you copied",
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["secondary-v"],
            action: || Box::new(PasteFiles),
        },
    ],
};
