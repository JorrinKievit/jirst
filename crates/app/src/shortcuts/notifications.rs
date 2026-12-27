use super::{Group, Place, Shortcut, ToggleRead};

pub const KEYS: Group = Group {
    name: "Notifications",
    shortcuts: &[Shortcut {
        name: "Mark as read or unread",
        side: None,
        place: Place::Main,
        keys: &["u"],
        action: || Box::new(ToggleRead),
    }],
};
