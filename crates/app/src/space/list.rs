//! The list of a space: its work items in rows, below their parent and in groups.

use gpui_kit::{Context, IntoElement, Render, Window, base::TestSupportExt, div, prelude::*};

/// Its tab is there once this is true.
pub const READY: bool = false;

pub struct List;

impl Render for List {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("list")
            .aria_label("List")
            .size_full()
            .test_support()
    }
}
