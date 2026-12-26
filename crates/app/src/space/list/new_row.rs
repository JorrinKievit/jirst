//! The row in which someone types a new work item.

use gpui_kit::{
    Context, Entity, EventEmitter, Focusable, IntoElement, Render, Role, Subscription, Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::facts::Named;

use crate::{
    board::{BoardArea, card::work_type_of},
    ui::{too_long, wrong},
};

pub(crate) enum NewRowEvent {
    Create(Named, String),
    Close,
}

pub(crate) struct NewRow {
    area: Entity<BoardArea>,
    types: Vec<Named>,
    /// The id.
    work_type: String,
    summary: Entity<InputState>,
    _typing: Subscription,
}

impl EventEmitter<NewRowEvent> for NewRow {}

impl NewRow {
    pub fn new(
        area: Entity<BoardArea>,
        types: Vec<Named>,
        work_type: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NewRow {
        let hint = "What needs to be done?";
        let summary = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let typing = cx.subscribe(&summary, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.create(cx),
            // It can be too long now.
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        summary.focus_handle(cx).focus(window, cx);
        NewRow {
            area,
            types,
            work_type,
            summary,
            _typing: typing,
        }
    }

    fn create(&self, cx: &mut Context<Self>) {
        let summary = self.summary.read(cx).value().trim().to_string();
        let kind = self.types.iter().find(|it| *it.id == *self.work_type);
        if let Some(kind) = kind.filter(|_| !summary.is_empty()) {
            cx.emit(NewRowEvent::Create(kind.clone(), summary));
        }
    }

    /// It is made. Room for the next one.
    pub fn next(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.summary
            .update(cx, |input, cx| input.set_value("", window, cx));
    }
}

impl Render for NewRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names = self.area.read(cx).names();
        let icon = names.map(|names| work_type_of(&self.work_type, names).icon(cx));
        let chosen = self.types.iter().find(|it| *it.id == *self.work_type);
        let name = chosen.map_or(String::new(), |it| it.name.to_string());
        let button = Button::new("new-type")
            .ghost()
            .small()
            .flex_shrink_0()
            .dropdown_caret(true)
            .accessibility_label(format!("Work type: {name}"))
            .children(icon)
            .child(name);
        let (types, now) = (self.types.clone(), self.work_type.clone());
        let this = cx.entity();
        let button = button.dropdown_menu(move |menu, _, _| {
            types.iter().fold(menu, |menu, it| {
                let (this, id) = (this.clone(), it.id.to_string());
                let item = PopupMenuItem::new(it.name.to_string()).checked(*it.id == *now);
                menu.item(item.on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.work_type = id.clone();
                        this.summary.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    });
                }))
            })
        });
        let input = Input::new(&self.summary)
            .id("new-summary")
            .small()
            .aria_label("Summary of the new work item");
        let is_focused = self.summary.focus_handle(cx).is_focused(window);
        let too_long = too_long(&self.summary.read(cx).value(), cx);
        let input = match too_long {
            Some(_) => wrong(input, is_focused, cx).into_any_element(),
            None => input.into_any_element(),
        };
        h_flex()
            .id("new-item")
            .role(Role::Form)
            .aria_label("New work item")
            .size_full()
            .gap_1()
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(NewRowEvent::Close);
            }))
            .child(button)
            .child(div().flex_1().min_w(px(0.)).child(input))
            .children(too_long.map(|it| div().px_1().child(it)))
            .test_support()
    }
}
