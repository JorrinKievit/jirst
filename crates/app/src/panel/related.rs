//! A work item on one line, for the lists of child items and linked work items.

use gpui_kit::{
    AnyElement, App, Context, ElementId, FontWeight, Hsla, IntoElement, Role, SharedString,
    base::{A11yDisabledExt, TestSupportExt},
    component::{ActiveTheme, h_flex, tooltip::Tooltip},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    facts::{Facts, Index},
    jql::Names,
};

use super::Panel;
use crate::{
    board::card::{browse_url, is_done, shown_key, summary, work_type},
    theme::{ActiveRoles, ring},
    ui::{Lozenge, Priority, StatusCategory, WorkType, name, person},
};

/// A work item on one line.
pub(super) struct Row {
    pub key: SharedString,
    pub summary: SharedString,
    pub kind: WorkType,
    pub priority: Option<(Priority, SharedString)>,
    pub assignee: Option<SharedString>,
    pub status: Option<(SharedString, StatusCategory)>,
    pub is_done: bool,
}

impl Row {
    pub fn of(item: &Facts, names: &Names) -> Row {
        let status = item.first("status").map(|status| {
            let category = StatusCategory::of(names.status_category(&status.id));
            (status.name.to_string().into(), category)
        });
        let priority = item.first("priority").and_then(|priority| {
            let level = Priority::ALL[names.priority_level(&priority.id)?];
            Some((level, priority.name.to_string().into()))
        });
        Row {
            key: item.key.to_string().into(),
            summary: summary(item),
            kind: work_type(item, names),
            priority,
            assignee: item.first("assignee").map(|it| it.name.to_string().into()),
            status,
            is_done: is_done(item, names),
        }
    }

    fn label(&self) -> String {
        let status = self.status.iter().map(|(status, _)| status.to_string());
        let priority = self
            .priority
            .iter()
            .map(|(_, name)| format!("{name} priority"));
        let about = [format!("{} {}", shown_key(&self.key), self.summary)].into_iter();
        let about = about.chain(status).chain(priority);
        let about = about.chain(self.assignee.iter().map(ToString::to_string));
        about.collect::<Vec<_>>().join(", ")
    }
}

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

    pub(super) fn row(&self, row: Row, has_people: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let key = row.key.to_string();
        let label = row.label();
        let priority = row.priority.map(|(level, name)| {
            let icon = div().id("priority").flex_shrink_0().child(level.icon(cx));
            icon.tooltip(move |window, cx| {
                Tooltip::new(format!("{name} priority")).build(window, cx)
            })
        });
        let who = row.assignee.clone().unwrap_or("Unassigned".into());
        let who = has_people.then(|| {
            let icon = div().id("assignee").flex_shrink_0();
            icon.child(person(row.assignee, cx))
                .tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx))
        });
        let status = row.status.map(|(name, category)| {
            let status = Lozenge::new(name, category);
            let cell = h_flex().flex_shrink_0().child(status);
            match self.is_wide {
                // Below each other.
                true => cell.w(px(112.)),
                false => cell.max_w(px(80.)),
            }
        });
        let title = row.summary.clone();
        let summary = div()
            .id("summary")
            .flex_1()
            .min_w_0()
            .truncate()
            .child(row.summary)
            // Also for a short one, because there is little room here.
            .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx));
        pressable(SharedString::from(format!("item-{}", row.key)), cx)
            .aria_label(label)
            .test_support()
            .h_8()
            .px_2()
            .gap_2()
            .text_sm()
            .on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
            .child(row.kind.icon(cx).flex_shrink_0())
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .when(row.is_done, |key| key.line_through())
                    .child(shown_key(&row.key)),
            )
            .child(summary)
            .children(priority)
            .children(who)
            .children(status)
            .a11y_disabled(false)
            .into_any_element()
    }

    pub(super) fn open_by_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let url = browse_url(&self.session.credentials.site, key);
        self.open_key(key.into(), url, cx);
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
        line.on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
            .child(h_flex().w_6().flex_shrink_0().justify_center().child(icon))
            .child(name("value", summary))
            .a11y_disabled(false)
            .into_any_element()
    }
}
