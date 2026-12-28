//! What the palette can do in Confluence.

use gpui_kit::App;

use crate::{
    palette::Command,
    shell::Shell,
    space::docs,
    wiki::{
        actions, create, database, details, drafts, edit, inline, page, page_files, present,
        profile, search, side, space, space_shortcuts, tasks, templates, tree_view, versions,
    },
};

/// Asked when the palette opens and when something changed, and only with a Confluence. A feature
/// adds a line, and gives nothing for what can't be done now.
pub const COMMANDS: &[fn(&Shell, &App) -> Vec<Command>] = &[
    side::commands,
    create::commands,
    edit::commands,
    drafts::commands,
    page::commands,
    page_files::commands,
    present::commands,
    details::commands,
    inline::commands,
    super::make_item::commands,
    versions::commands,
    database::commands,
    actions::commands,
    tree_view::commands,
    search::commands,
    space_shortcuts::commands,
    space::commands,
    tasks::commands,
    templates::commands,
    profile::commands,
    docs::commands,
];
