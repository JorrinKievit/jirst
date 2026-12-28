//! What opens a place. A click does what it says, and so do a middle click and Ctrl+Enter, as a click
//! with Ctrl. Those don't press a button that is inside it.

use std::rc::Rc;

use gpui_kit::{
    App, ClickEvent, Modifiers, MouseButton, MouseClickEvent, MouseDownEvent, MouseUpEvent, Pixels,
    Point, Window, component::button::Button, prelude::*,
};

use super::EnterInTab;

/// For everything but a [`Button`].
pub trait PlaceOpens: StatefulInteractiveElement + Sized {
    fn on_open(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let act = Rc::new(act);
        let this = with_ctrl(self, act.clone());
        this.on_click(move |click, window, cx| act(click, window, cx))
    }
}

impl<E: StatefulInteractiveElement> PlaceOpens for E {}

/// The same for a [`Button`], which isn't such an element.
pub trait ButtonOpens {
    fn on_open(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self;
}

impl ButtonOpens for Button {
    fn on_open(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let act = Rc::new(act);
        let this = with_ctrl(self, act.clone());
        this.on_click(move |click, window, cx| act(click, window, cx))
    }
}

fn with_ctrl<E: InteractiveElement>(
    element: E,
    act: Rc<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
) -> E {
    let enter = act.clone();
    element
        .on_mouse_up(MouseButton::Middle, move |event, window, cx| {
            cx.stop_propagation();
            let click = ctrl_click(event.position, event.modifiers.shift, cx);
            act(&click, window, cx);
        })
        .on_action(move |_: &EnterInTab, window, cx| {
            enter(&ctrl_click(window.mouse_position(), false, cx), window, cx);
        })
}

fn ctrl_click(position: Point<Pixels>, has_shift: bool, cx: &App) -> ClickEvent {
    let modifiers = Modifiers {
        shift: has_shift,
        ..Modifiers::secondary_key(cx)
    };
    ClickEvent::Mouse(MouseClickEvent {
        down: MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        },
        up: MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        },
    })
}
