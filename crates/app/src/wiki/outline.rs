//! "On this page": the headings, beside the text or behind a button.

use std::ops::Range;

use gpui_kit::{
    AnyElement, Context, FocusHandle, KeyDownEvent, Pixels, Role, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, uniform_list,
};
use jirst_core::adf::Anchor;

use super::page::PageView;
use crate::{shortcuts, theme::ActiveRoles, ui::section};

/// Of the column beside the text.
pub const WIDTH: Pixels = px(220.);

/// The list, which is one stop for Tab.
pub struct Outline {
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The line that the keyboard is on.
    cursor: usize,
}

impl Outline {
    pub fn new(cx: &mut Context<PageView>) -> Outline {
        Outline {
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            cursor: 0,
        }
    }
}

/// The headings with their place in [`Reader::headings`](crate::panel::rich_text::Reader::headings)
/// and how far they are from the edge.
fn headings(page: &PageView, cx: &Context<PageView>) -> Vec<(usize, Anchor, usize)> {
    let all = page.reader.read(cx).headings().clone();
    let headings = all.iter().enumerate();
    let headings = headings.filter_map(|(at, it)| Some((at, it.clone(), usize::from(it.level?))));
    let mut headings: Vec<_> = headings.collect();
    // A page often starts at level 2.
    let least = headings.iter().map(|it| it.2).min().unwrap_or_default();
    headings.iter_mut().for_each(|it| it.2 -= least);
    headings
}

/// With only one heading there is nothing to choose.
fn is_useful(headings: &[(usize, Anchor, usize)]) -> bool {
    headings.len() > 1
}

impl PageView {
    /// The mark stays in view, and the keyboard starts there.
    pub(super) fn outline_follows(&mut self, cx: &mut Context<Self>) {
        let here = headings(self, cx)
            .iter()
            .position(|it| Some(it.0) == self.heading);
        if let Some(line) = here {
            self.outline.cursor = line;
            self.outline
                .scroll
                .scroll_to_item(line, ScrollStrategy::Nearest);
        }
    }

    fn go_to_heading(&mut self, name: &str, cx: &mut Context<Self>) {
        self.reader.update(cx, |reader, cx| {
            reader.scroll_to_heading(name, cx);
        });
    }

    fn press_in_outline(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let all = headings(self, cx);
        let last = all.len().saturating_sub(1);
        let now = self.outline.cursor.min(last);
        self.outline.cursor = match event.keystroke.key.as_str() {
            "down" => (now + 1).min(last),
            "up" => now.saturating_sub(1),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                if let Some((_, heading, _)) = all.get(now) {
                    let name = heading.name.clone();
                    self.go_to_heading(&name, cx);
                    // Reading goes on there.
                    self.focus(cx).focus(window, cx);
                }
                now
            }
            _ => return,
        };
        self.outline
            .scroll
            .scroll_to_item(self.outline.cursor, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
}

pub fn column(
    page: &PageView,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let all = headings(page, cx);
    if !is_useful(&all) {
        return None;
    }
    let has_keyboard = page.outline.focus.is_focused(window) && window.last_input_was_keyboard();
    let count = all.len();
    // Only what is in view, because all of it is drawn again for each step of the wheel.
    let lines = cx.processor(move |page: &mut PageView, range: Range<usize>, _, cx| {
        let roles = cx.roles();
        let cursor = page.outline.cursor.min(count - 1);
        let lines = range.filter_map(|line| Some((line, all.get(line)?.clone())));
        let lines = lines.map(|(line, (at, heading, depth))| {
            let is_here = page.heading == Some(at);
            let words = SharedString::from(heading.words);
            let (name, tip) = (heading.name, words.clone());
            div()
                .id(("outline", line))
                .role(Role::ListItem)
                .aria_label(match is_here {
                    true => format!("{words}, you are here").into(),
                    false => words.clone(),
                })
                .aria_selected(line == cursor)
                .when(line == cursor, |it| it.aria_active_descendant())
                .test_support()
                .relative()
                .w_full()
                .py_1()
                .pr_2()
                .pl(px(10. + 12. * depth.min(4) as f32))
                .rounded(cx.theme().radius)
                .text_sm()
                .cursor_pointer()
                .text_color(match is_here {
                    true => roles.accent_text,
                    false => roles.text_muted,
                })
                .hover(|it| it.bg(roles.hover).text_color(roles.text))
                .when(has_keyboard && line == cursor, |it| {
                    it.shadow(vec![crate::theme::inner_ring(roles.accent_text, 2.)])
                })
                // The colour alone says too little.
                .when(is_here, |it| {
                    let mark = div().absolute().left_0().top_1().bottom_1().w(px(2.));
                    it.child(mark.bg(roles.accent_text))
                })
                .child(div().truncate().child(words))
                .when(tip.len() >= crate::ui::LONG_NAME, |it| {
                    it.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                })
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.outline.cursor = line;
                    page.go_to_heading(&name, cx);
                }))
                .a11y_disabled(false)
        });
        lines.collect::<Vec<_>>()
    });
    let list = v_flex()
        .id("on-this-page")
        .role(Role::List)
        .aria_label(format!("On this page, {count} headings"))
        .test_support()
        .key_context(shortcuts::LIST)
        .track_focus(&page.outline.focus)
        .on_key_down(cx.listener(PageView::press_in_outline))
        .flex_1()
        .min_h_0()
        .child(
            uniform_list("outline-lines", count, lines)
                .size_full()
                .track_scroll(&page.outline.scroll),
        );
    let column = v_flex()
        .w(WIDTH)
        .flex_shrink_0()
        .h_full()
        .pt_4()
        .pr_3()
        .pb_4()
        .gap_1()
        .child(section("On this page", cx).px_2p5())
        .child(list)
        .vertical_scrollbar(&page.outline.scroll);
    Some(column.into_any_element())
}

pub fn button(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let all = headings(page, cx);
    // The details and comments take the place of the column.
    let has_column = page.is_wide() && !page.shows_details() && !page.has_comments_beside(cx);
    // The headings are those of the page, which isn't there while its history is.
    if has_column || page.history.is_some() || !is_useful(&all) {
        return None;
    }
    let this = cx.weak_entity();
    let here = page.heading;
    let button = Button::new("on-this-page-button")
        .ghost()
        .small()
        .icon(IconName::TableOfContents)
        .tooltip("On this page")
        .accessibility_label("On this page")
        .dropdown_menu(move |menu: PopupMenu, window, _| {
            let room = window.viewport_size().height * 0.6;
            let menu = menu.max_h(room).max_w(px(360.)).scrollable(true);
            all.iter().fold(menu, |menu, (at, heading, depth)| {
                let (this, name) = (this.clone(), heading.name.clone());
                let words = format!("{}{}", "    ".repeat((*depth).min(4)), heading.words);
                let line = PopupMenuItem::new(words)
                    .accessibility_label(heading.words.clone())
                    .checked(here == Some(*at));
                menu.item(line.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |page, cx| page.go_to_heading(&name, cx));
                }))
            })
        });
    Some(button.into_any_element())
}
