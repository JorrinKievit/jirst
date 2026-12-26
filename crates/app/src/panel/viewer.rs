//! One picture of a work item, as large as the window allows.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, ObjectFit, Render,
    Role, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};

use super::{
    Panel,
    attachments::{Transfer, Wish},
    pictures::Pictures,
    rich_text::{Picture, picture},
};
use crate::{
    new_files,
    theme::ActiveRoles,
    ui::{Titled, title_lines},
};

pub(super) struct Viewer {
    panel: Entity<Panel>,
    pictures: Rc<RefCell<Pictures>>,
    /// Id and name of the attachments.
    all: Vec<(String, SharedString)>,
    at: usize,
    focus: FocusHandle,
    _following: Subscription,
}

impl Viewer {
    pub(super) fn open(
        panel: Entity<Panel>,
        pictures: Rc<RefCell<Pictures>>,
        all: Vec<(String, SharedString)>,
        at: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        if all.is_empty() {
            return;
        }
        // The panel is what opens this, and it can't be asked anything until it is done.
        window.defer(cx, move |window, cx| {
            let viewer = cx.new(|cx| Viewer {
                _following: cx.observe(&panel, |_, _, cx| cx.notify()),
                panel,
                pictures,
                all,
                at,
                focus: cx.focus_handle(),
            });
            viewer.update(cx, |viewer, cx| viewer.go(at, cx));
            let focus = viewer.read(cx).focus.clone();
            window.open_dialog(cx, move |dialog, window, cx| {
                let size = window.viewport_size();
                let title = viewer.read(cx).name();
                dialog
                    .bg(cx.roles().menu)
                    .entrance(DialogEntrance::None)
                    .titled(&title, size.width - px(64.), window, cx)
                    .max_w(size.width - px(64.))
                    .margin_top(px(24.))
                    .child(viewer.clone())
            });
            focus.focus(window, cx);
        });
    }

    fn name(&self) -> SharedString {
        self.all[self.at].1.clone()
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.all.len() {
            return;
        }
        self.at = at;
        // The next one too, so it's there when someone goes on.
        let files = self.all[at..].iter().take(2);
        let files = files.map(|(id, _)| (id.clone(), false)).collect();
        self.panel
            .update(cx, |panel, cx| panel.get(files, true, cx));
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let to = match forward {
            true => Some(self.at + 1),
            false => self.at.checked_sub(1),
        };
        if let Some(to) = to {
            self.go(to, cx);
        }
    }

    /// Instead of the picture.
    fn message(&self, text: SharedString, button: Option<Button>) -> AnyElement {
        v_flex()
            .id("instead")
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .text_sm()
            .child(text)
            .children(button)
            .into_any_element()
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let (id, name) = self.all[self.at].clone();
        let (state, next, is_busy) = self.panel.update(cx, |panel, cx| {
            let transfer = panel.transfers.get(&id);
            let state = transfer.map(|it| panel.state("large-state", it, &name, false, cx));
            let is_busy = matches!(transfer, Some(Transfer::Busy));
            (state, panel.next_step(&id, &name, cx), is_busy)
        });
        let button =
            |key: &'static str, label: &'static str, wish: Wish, cx: &mut Context<Self>| {
                let id = id.clone();
                Button::new(key)
                    .label(label)
                    .disabled(is_busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.panel
                            .update(cx, |panel, cx| panel.transfer(&id, wish, cx));
                    }))
            };
        let shown = match new_files::is_waiting(&id) {
            true => new_files::picture(&id, cx),
            false => self.pictures.borrow().file(&id, false),
        };
        let shown = match shown {
            Picture::Ready(image) => div()
                .id("large-picture")
                .role(Role::Image)
                .aria_label(name)
                .size_full()
                .child(picture(&image, ObjectFit::ScaleDown, cx))
                .test_support()
                .into_any_element(),
            // Nothing gets it any more.
            Picture::Loading | Picture::Missing(_)
                if !self.panel.read(cx).still_has(&self.pictures) =>
            {
                self.message("This work item is gone".into(), None)
            }
            Picture::Loading => self.message("Getting this picture…".into(), None),
            Picture::TooLarge => {
                let open = button("open-large", "Open", Wish::Open, cx);
                self.message("This picture is too large to show here".into(), Some(open))
            }
            Picture::File(_) => {
                let open = button("open-large", "Open", Wish::Open, cx);
                self.message("Jirst can't show this kind of picture".into(), Some(open))
            }
            Picture::Missing(why) => {
                let again = Button::new("picture-again").label("Try again");
                let again = again.on_click(cx.listener(|this, _, _, cx| this.go(this.at, cx)));
                self.message(why, Some(again))
            }
        };
        let step = |key: &'static str,
                    icon,
                    label: &'static str,
                    forward: bool,
                    cx: &mut Context<Self>| {
            let is_last = match forward {
                true => self.at + 1 == self.all.len(),
                false => self.at == 0,
            };
            Button::new(key)
                .ghost()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .disabled(is_last)
                .on_click(cx.listener(move |this, _, _, cx| this.step(forward, cx)))
        };
        let count = format!("{} of {}", self.at + 1, self.all.len());
        let steps = (self.all.len() > 1).then(|| {
            h_flex()
                .gap_1()
                .child(step(
                    "previous-picture",
                    IconName::ChevronLeft,
                    "Previous picture",
                    false,
                    cx,
                ))
                .child(
                    div()
                        .id("count")
                        .role(Role::Status)
                        .aria_label(count.clone())
                        .test_support()
                        .text_sm()
                        .text_color(roles.text_muted)
                        .child(count),
                )
                .child(step(
                    "next-picture",
                    IconName::ChevronRight,
                    "Next picture",
                    true,
                    cx,
                ))
        });
        let state = div()
            .min_w_0()
            .text_sm()
            .text_color(roles.text_muted)
            .children(state);
        // The dialog has a title above this, and room around it.
        let size = window.viewport_size();
        let lines = title_lines(&self.name(), size.width - px(64.), window, cx);
        let more_lines = window.rem_size() * 1.25 * lines.matches('\n').count();
        let height = (size.height - px(136.) - more_lines).max(px(160.));
        v_flex()
            .id("viewer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "left" => this.step(false, cx),
                    "right" => this.step(true, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .h(height)
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(cx.theme().radius)
                    .bg(roles.sunken)
                    .child(shown),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h_8()
                    .gap_2()
                    .children(steps)
                    .child(div().flex_1())
                    .child(state)
                    .children(next)
                    .child(button("save-picture", "Download", Wish::Save, cx)),
            )
    }
}
