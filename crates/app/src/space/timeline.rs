//! The timeline of a board or a business space: a bar for each work item.

use gpui_kit::{Context, IntoElement, Render, Window, base::TestSupportExt, div, prelude::*};

/// Its tab is there once this is true.
pub const READY: bool = false;

pub struct Timeline;

impl Render for Timeline {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("timeline")
            .aria_label("Timeline")
            .size_full()
            .test_support()
    }
}
