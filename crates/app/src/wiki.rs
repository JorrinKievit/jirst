//! Confluence, next to Jira in the same window.
//!
//! A feature has a file of its own in here. It adds a line to [`screens::make`] for a screen, to
//! [`keys::KEYS`] for its shortcuts and to [`commands::COMMANDS`] for the palette. The main window
//! asks the functions below for everything else, so it doesn't change with a new feature.

pub mod commands;
mod copy;
pub mod keys;
pub mod screens;
pub mod side;

#[cfg(test)]
mod tests;

use gpui_kit::{AnyElement, Context, SharedString};

use crate::shell::Shell;

impl Shell {
    /// Above the open screen of Confluence.
    pub(crate) fn wiki_title(&self) -> Option<SharedString> {
        self.screens.wiki().map(|it| it.name().into())
    }

    /// The buttons at the right above it, where Jira has "Create".
    pub(crate) fn wiki_buttons(&self, _: &mut Context<Self>) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Below the screens in the sidebar, in the room that they leave.
    pub(crate) fn wiki_sidebar(&self, _: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}
