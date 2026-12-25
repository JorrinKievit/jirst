//! The summary of a space: how its work is going, in numbers and charts.

use gpui_kit::{Context, IntoElement, Render, Window, base::TestSupportExt, div, prelude::*};

/// Its tab is there once this is true.
pub const READY: bool = false;

pub struct Summary;

impl Render for Summary {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("summary")
            .aria_label("Summary")
            .size_full()
            .test_support()
    }
}
