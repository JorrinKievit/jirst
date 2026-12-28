//! Lines in the panel that open another work item.

use gpui_kit::{
    AnyElement, App, Context, ElementId, Hsla, IntoElement, Role, SharedString, Window,
    base::{A11yDisabledExt, TestSupportExt},
    component::{ActiveTheme, h_flex},
    prelude::*,
};
use jirst_core::{facts::Index, jql::Names};

use super::Panel;
use crate::{
    board::card::{browse_url, shown_key, work_type},
    theme::{ActiveRoles, ring},
    ui::{WorkType, name},
    window_tabs::opens::*,
};

/// What every line that opens a work item looks like. End it with `a11y_disabled(false)`: with
/// that, Tab scrolls to it.
pub(super) fn pressable(id: impl Into<ElementId>, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    pressable_with(id, cx.roles().raised_hover, cx)
}

/// The same, with this under the pointer.
pub(super) fn pressable_with(
    id: impl Into<ElementId>,
    hover: Hsla,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let roles = cx.roles();
    h_flex()
        .id(id)
        .role(Role::Link)
        .tab_index(0)
        .min_w_0()
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
        .active(|row| row.bg(roles.pressed))
        // The ring is a shadow, which would show through.
        .focus_visible(|row| {
            row.bg(roles.raised)
                .shadow(vec![ring(roles.accent_text, 2.)])
        })
}

impl Panel {
    pub(super) fn facts<'a>(&self, cx: &'a App) -> Option<(&'a Index, &'a Names)> {
        let area = self.board_area.read(cx);
        area.index().zip(area.names())
    }

    pub(super) fn open_by_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let url = browse_url(&self.session.credentials.site, key);
        self.open_key(key.into(), None, url, window, cx);
    }

    /// A work item in the details, by its summary.
    pub(super) fn link_to(
        &self,
        id: SharedString,
        key: String,
        summary: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = format!("{} {summary}", shown_key(&key));
        let facts = self.facts(cx);
        let kind = facts.and_then(|(index, names)| Some(work_type(index.by_key(&key)?, names)));
        let icon = kind.unwrap_or(WorkType::Other).icon(cx);
        let line = pressable(id, cx).aria_label(label).test_support().gap_2();
        line.on_open(cx.listener(move |this, _, window, cx| this.open_by_key(&key, window, cx)))
            .child(h_flex().w_6().flex_shrink_0().justify_center().child(icon))
            .child(name("value", summary))
            .a11y_disabled(false)
            .into_any_element()
    }
}
