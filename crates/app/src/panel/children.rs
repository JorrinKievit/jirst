//! The child items, with how many are done, and a line to add one.

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Role, SharedString, Subscription,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        progress::Progress,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::facts::{Facts, Named};

use super::{
    Open, Panel, part,
    tables::{Filled, Which},
};
use crate::{
    board::card::{is_done, work_type_of},
    shell::Shell,
    table::{ItemRow, Setup},
    ui::section,
};

/// The line where someone types the summary of a new child item.
pub(super) struct Adding {
    summary: Entity<InputState>,
    types: Vec<Named>,
    /// The id.
    work_type: String,
    _typing: Subscription,
}

pub(super) fn rows(panel: &Panel, id: u64, setup: &Setup, cx: &App) -> Option<Filled> {
    let (index, names) = panel.facts(cx)?;
    let time = panel.work_time();
    let all = index.children(id).iter().filter_map(|id| index.item(*id));
    let rows = all.map(|item| (ItemRow::new(item, setup, names, &time), Some(item)));
    Some(panel.with_rights(rows.collect(), names))
}

pub(super) fn render(panel: &Panel, open: &Open, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let (done, total) = {
        let (index, names) = panel.facts(cx)?;
        let all = index.children(open.view.id).iter();
        let all: Vec<&Facts> = all.filter_map(|id| index.item(*id)).collect();
        let done = all.iter().filter(|item| is_done(item, names)).count();
        (done, all.len())
    };
    if total == 0 && open.adding.is_none() {
        return None;
    }
    let count = format!("{done} of {total} done");
    let bar = Progress::new("children-done")
        .value(done as f32 / total.max(1) as f32 * 100.)
        .accessibility_label(count.clone());
    let beside = (total > 0).then(|| {
        h_flex()
            .gap_1()
            .child(section(count, cx))
            .child(panel.columns_button(Which::Children, cx))
            .into_any_element()
    });
    let table = open.tables.as_ref().filter(|_| total > 0);
    let table = table.map(|it| it.children.clone());
    let form = open.adding.as_ref().map(|it| panel.adding(open, it, cx));
    let children = part("Child items", beside, cx)
        .when(total > 0, |it| it.child(bar))
        .children(table)
        .children(form);
    Some(children.into_any_element())
}

impl Panel {
    /// Opens the line for a new child item, or the dialog when Jirst doesn't know the types yet.
    pub(super) fn start_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(item), Some(shell)) = (self.item(), self.shell.upgrade()) else {
            return;
        };
        self.finish(cx);
        if let Some(open) = &self.open
            && let Some(adding) = &open.adding
        {
            open.reveal_child.set(true);
            adding.summary.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        let types = self
            .content()
            .and_then(|it| shell.read(cx).types_below(&it.item));
        let Some((types, work_type)) = types else {
            window.defer(cx, move |window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.add_child(item, None, "", window, cx);
                });
            });
            return;
        };
        let hint = "What needs to be done?";
        let before = self.half_typed.get(&item).cloned().unwrap_or_default();
        let summary = cx.new(|cx| {
            let input = InputState::new(window, cx).placeholder(hint);
            input.default_value(before)
        });
        let typing = cx.subscribe_in(&summary, window, move |this, input, event, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.send_child(window, cx),
                // It's there again when someone comes back.
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    // A new parent can have its real id by now.
                    if let Some(item) = this.item() {
                        this.half_typed.insert(item, text);
                    }
                }
                _ => {}
            }
        });
        summary.focus_handle(cx).focus(window, cx);
        if let Some(open) = &mut self.open {
            open.reveal_child.set(true);
            open.adding = Some(Adding {
                summary,
                types,
                work_type,
                _typing: typing,
            });
        }
        cx.notify();
    }

    fn close_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            open.adding = None;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn send_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(adding) = &open.adding else { return };
        let summary = adding.summary.read(cx).value().trim().to_string();
        if summary.is_empty() {
            return;
        }
        let kind = adding.types.iter().find(|it| *it.id == *adding.work_type);
        let (item, kind, input) = (open.view.id, kind.cloned(), adding.summary.clone());
        let (shell, this) = (self.shell.clone(), cx.weak_entity());
        // The shell reads the panel again.
        window.defer(cx, move |window, cx| {
            let made = shell.update(cx, |shell, cx| {
                let made = shell.add_child(item, kind, &summary, window, cx);
                made.is_some()
            });
            if made.unwrap_or(false) {
                // Room for the next one.
                let _ = this.update(cx, |this, _| this.half_typed.remove(&item));
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        });
    }

    fn adding(&self, open: &Open, adding: &Adding, cx: &mut Context<Self>) -> AnyElement {
        let reveal = open.reveals(&open.reveal_child);
        let names = self.board_area.read(cx).names();
        let icon = |id: &str| names.map(|names| work_type_of(id, names).icon(cx));
        let chosen = adding.types.iter().find(|it| *it.id == *adding.work_type);
        let name = chosen.map_or(String::new(), |it| it.name.to_string());
        let button = Button::new("child-type")
            .ghost()
            .small()
            .flex_shrink_0()
            .dropdown_caret(true)
            .accessibility_label(format!("Work type: {name}"))
            .children(icon(&adding.work_type))
            .child(name);
        let (types, now) = (adding.types.clone(), adding.work_type.clone());
        let panel = cx.entity();
        let button = button.dropdown_menu(move |menu, _, _| {
            types.iter().fold(menu, |menu, it| {
                let (panel, id) = (panel.clone(), it.id.to_string());
                let item = PopupMenuItem::new(it.name.to_string()).checked(*it.id == *now);
                menu.item(item.on_click(move |_, window, cx| {
                    panel.update(cx, |panel, cx| {
                        let open = panel.open.as_mut();
                        if let Some(adding) = open.and_then(|open| open.adding.as_mut()) {
                            adding.work_type = id.clone();
                            adding.summary.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    });
                }))
            })
        });
        let tool = |id: &'static str, icon: IconName, label: &'static str| {
            let tool = Button::new(id).ghost().small().icon(icon);
            tool.tooltip(label).accessibility_label(label)
        };
        let existing = Button::new("existing-child")
            .ghost()
            .small()
            .label("Choose existing")
            .on_click(cx.listener(|this, _, window, cx| {
                this.menu_here(&this.existing_at.clone(), Shell::choose_child, window, cx);
            }));
        let place = self.existing_at.clone();
        let existing = div()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(existing);
        let input = Input::new(&adding.summary)
            .id("child-summary")
            .aria_label("Summary of the new child item");
        v_flex()
            .id("new-child")
            .role(Role::Form)
            .aria_label(SharedString::from("New child item"))
            .test_support()
            .on_prepaint(reveal)
            .pt_1()
            .gap_1()
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_child(window, cx);
            }))
            .child(input)
            .child(
                h_flex()
                    .gap_1()
                    .child(button)
                    .child(existing)
                    .child(div().flex_1().min_w(px(0.)))
                    .child(
                        tool("close-child", IconName::X, "Close").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.close_child(window, cx);
                            },
                        )),
                    )
                    .child(
                        tool("send-child", IconName::Check, "Create").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.send_child(window, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}
