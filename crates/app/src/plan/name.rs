//! A dialog that asks for a name, and nothing else.

use std::rc::Rc;

use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Render, Role, SharedString, Subscription, Window,
    base::TestSupportExt,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::*,
};

use crate::{
    edit::many::show_dialog,
    theme::ActiveRoles,
    ui::{problem, wrong},
};

type Send = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct NameForm {
    input: Entity<InputState>,
    text: SharedString,
    button: &'static str,
    /// Only this name will do, because what it is about goes for good.
    must_be: Option<String>,
    problem: Option<&'static str>,
    send: Send,
    _typing: Subscription,
}

/// What the dialog says.
pub struct Ask {
    pub title: SharedString,
    pub text: SharedString,
    pub button: &'static str,
    /// What is in the field.
    pub now: String,
    pub must_be: Option<String>,
}

/// Asks for a name, and gives it to `send`.
pub fn ask(
    ask: Ask,
    send: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx: &mut Context<NameForm>| {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(ask.now));
        let typing = cx.subscribe(&input, |this: &mut NameForm, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.problem = None;
                cx.notify();
            }
        });
        NameForm {
            input,
            text: ask.text,
            button: ask.button,
            must_be: ask.must_be,
            problem: None,
            send: Rc::new(send),
            _typing: typing,
        }
    });
    let done = |form: &mut NameForm, window: &mut Window, cx: &mut Context<NameForm>| {
        form.send(window, cx);
    };
    show_dialog(ask.title, "", &form, |_, _| false, done, window, cx);
    let input = form.read(cx).input.clone();
    input.update(cx, |input, cx| input.select_all(window, cx));
    input.focus_handle(cx).focus(window, cx);
}

impl NameForm {
    fn can_send(&self, cx: &App) -> bool {
        let name = self.input.read(cx).value();
        let must_be = self.must_be.as_ref();
        must_be.is_none_or(|it| it.trim() == name.trim())
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let name = self.input.read(cx).value().trim().to_string();
        if name.is_empty() && self.must_be.is_none() {
            self.problem = Some("Fill this in");
            return cx.notify();
        }
        let send = self.send.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| send(name, window, cx));
    }
}

impl Render for NameForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.input.focus_handle(cx).is_focused(window);
        let input = Input::new(&self.input).id("name").aria_label("Name");
        let input = match self.problem {
            Some(_) => wrong(input, is_focused, cx).into_any_element(),
            None => input.into_any_element(),
        };
        let send = Button::new("save-name")
            .label(self.button)
            .disabled(!self.can_send(cx))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let send = match self.must_be {
            Some(_) => send.danger(),
            None => send.primary(),
        };
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_3()
            .when(!self.text.is_empty(), |form| {
                let text = div().text_sm().text_color(cx.roles().text_muted);
                form.child(text.child(self.text.clone()))
            })
            .child(input)
            .children(self.problem.map(|text| {
                let line = problem(text, cx).id("problem").role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .child(h_flex().justify_end().gap_2().child(cancel).child(send))
    }
}
