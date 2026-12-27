//! What a template asks before there is a page: one field for each of its variables.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Render, Role, SharedString, Subscription, Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::wiki::templates::{Kind, Variable};

use crate::theme::ActiveRoles;

/// The answers by the name of their variable. `None` when someone went back to the list.
pub struct Answered(pub Option<HashMap<String, String>>);

enum Field {
    Line(Entity<InputState>),
    Lines(Entity<TextareaState>),
    Choice {
        options: Rc<[SharedString]>,
        chosen: usize,
    },
}

pub struct TemplateForm {
    fields: Vec<(String, Field)>,
    focus: FocusHandle,
    _enter: Vec<Subscription>,
}

impl EventEmitter<Answered> for TemplateForm {}

impl Focusable for TemplateForm {
    /// Of the first field.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.fields.first().map(|it| &it.1) {
            Some(Field::Line(input)) => input.focus_handle(cx),
            Some(Field::Lines(input)) => input.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl TemplateForm {
    pub fn new(
        variables: Vec<Variable>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TemplateForm {
        let mut enter = Vec::new();
        let fields = variables.into_iter().map(|it| {
            let field = match it.kind {
                Kind::Line => {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    enter.push(cx.subscribe(&input, |this: &mut Self, _, event, cx| {
                        if let InputEvent::PressEnter { .. } = event {
                            this.done(cx);
                        }
                    }));
                    Field::Line(input)
                }
                Kind::Lines => {
                    Field::Lines(cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8)))
                }
                Kind::Choice(options) => Field::Choice {
                    options: options.into_iter().map(SharedString::from).collect(),
                    chosen: 0,
                },
            };
            (it.name, field)
        });
        TemplateForm {
            fields: fields.collect(),
            focus: cx.focus_handle(),
            _enter: enter,
        }
    }

    fn done(&mut self, cx: &mut Context<Self>) {
        let answers = self.fields.iter().map(|(name, field)| {
            let answer = match field {
                Field::Line(input) => input.read(cx).value().to_string(),
                Field::Lines(input) => input.read(cx).value().to_string(),
                Field::Choice { options, chosen } => options
                    .get(*chosen)
                    .map(|it| it.to_string())
                    .unwrap_or_default(),
            };
            (name.clone(), answer)
        });
        cx.emit(Answered(Some(answers.collect())));
    }
}

impl Render for TemplateForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let fields = self.fields.iter().enumerate().map(|(at, (name, field))| {
            let id = SharedString::from(format!("answer-{at}"));
            let control = match field {
                Field::Line(input) => Input::new(input)
                    .id(id)
                    .aria_label(name.clone())
                    .into_any_element(),
                Field::Lines(input) => Textarea::new(input)
                    .aria_label(name.clone())
                    .into_any_element(),
                Field::Choice { options, chosen } => {
                    let now = options.get(*chosen).cloned().unwrap_or_default();
                    let (weak, options, chosen) = (weak.clone(), options.clone(), *chosen);
                    Button::new(id)
                        .label(now.clone())
                        .dropdown_caret(true)
                        .when(at == 0, |it| it.track_focus(&self.focus))
                        .accessibility_label(format!("{name}: {now}"))
                        .dropdown_menu(move |menu, _, _| {
                            let all = options.iter().enumerate();
                            all.fold(menu.scrollable(true), |menu, (to, option)| {
                                let weak = weak.clone();
                                let item = PopupMenuItem::new(option.clone()).checked(to == chosen);
                                menu.item(item.on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        if let Field::Choice { chosen, .. } = &mut this.fields[at].1
                                        {
                                            *chosen = to;
                                        }
                                        cx.notify();
                                    });
                                }))
                            })
                        })
                        .into_any_element()
                }
            };
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name.clone()),
                )
                .child(control)
        });
        let fields: Vec<_> = fields.collect();
        let line = cx.roles().line;
        v_flex()
            .id("template-form")
            .role(Role::Form)
            .aria_label("What this template asks")
            .test_support()
            .size_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if key.key == "enter" && key.modifiers.secondary(cx) {
                    this.done(cx);
                } else if key.key == "escape" && !key.modifiers.modified() {
                    cx.emit(Answered(None));
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .child(
                v_flex()
                    .id("template-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.roles().text_muted)
                            .child("Each answer goes in every place of the page that asks for it."),
                    )
                    .children(fields),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .p_3()
                    .gap_2()
                    .justify_end()
                    .border_t_1()
                    .border_color(line)
                    .child(
                        Button::new("template-back")
                            .ghost()
                            .small()
                            .label("Back")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Answered(None)))),
                    )
                    .child(
                        Button::new("template-fill")
                            .primary()
                            .small()
                            .label("Fill the page")
                            .on_click(cx.listener(|this, _, _, cx| this.done(cx))),
                    ),
            )
    }
}
