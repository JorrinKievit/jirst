//! The calendar of a space: its work items, sprints and versions on the days of a month.

use gpui_kit::{Context, IntoElement, Render, Window, base::TestSupportExt, div, prelude::*};

/// Its tab is there once this is true.
pub const READY: bool = false;

pub struct Calendar;

impl Render for Calendar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("calendar")
            .aria_label("Calendar")
            .size_full()
            .test_support()
    }
}
