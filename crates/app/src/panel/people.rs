//! How many people watch the work item. A press shows who.

use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    assets::IconName,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
    },
    div,
    prelude::*,
};
use jirst_core::edits::is_new;

use super::{Content, Panel};
use crate::{shell::Shell, ui::chosen};

/// The eye at the top. Not there when nobody can change it.
pub(super) fn eye(panel: &Panel, content: &Content, cx: &mut Context<Panel>) -> Option<AnyElement> {
    if !content.has_watchers || content.closed.is_some() || is_new(content.item.id) {
        return None;
    }
    let watches = &content.item.fields["watches"];
    let count = watches["watchCount"].as_u64().unwrap_or(0);
    let is_on = watches["isWatching"] == true;
    let others = match count {
        0 => "nobody watches this".to_string(),
        1 if is_on => "only you watch this".into(),
        1 => "1 person watches this".into(),
        count if is_on => format!("you and {} more watch this", count - 1),
        count => format!("{count} people watch this"),
    };
    let label = SharedString::from(format!("Watchers: {others}"));
    let button = Button::new("watchers")
        .ghost()
        .small()
        .icon(IconName::Eye)
        .when(count > 0, |button| button.label(count.to_string()))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.menu_here(
                &this.watchers_at.clone(),
                Shell::toggle_watchers,
                window,
                cx,
            );
        }));
    let place = panel.watchers_at.clone();
    let button = div()
        .on_prepaint(move |bounds, _, _| place.set(bounds))
        .child(chosen(button, is_on, cx));
    Some(button.into_any_element())
}
