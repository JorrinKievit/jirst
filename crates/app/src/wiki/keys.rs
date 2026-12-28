//! The keyboard shortcuts of Confluence.

use gpui_kit::{Context, Div};

use crate::{
    shell::Shell,
    shortcuts::Group,
    wiki::{
        comparison, create, database, edit, inline, links, page_files, present, side, tree_drag,
        usual_keys, watching,
    },
};

/// The shortcuts of a feature, below a heading of their own in the list.
pub struct Keys {
    pub group: Group,
    /// Says with `on_action` what they do, anywhere in the window. A view can do that itself for
    /// what only works in there.
    pub act: fn(Div, &mut Context<Shell>) -> Div,
}

/// A feature adds a line.
pub const KEYS: &[Keys] = &[
    side::KEYS,
    usual_keys::SCREENS,
    links::KEYS,
    edit::KEYS,
    page_files::KEYS,
    present::KEYS,
    inline::KEYS,
    super::make_item::KEYS,
    comparison::KEYS,
    create::KEYS,
    watching::KEYS,
    usual_keys::PAGE,
    tree_drag::KEYS,
    database::KEYS,
];
