//! A list of buttons that is one stop for Tab. The arrows, Home and End go through it.

use gpui_kit::{
    AnyElement, App, FocusHandle, KeyDownEvent, Pixels, SharedString, Window,
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};

use crate::ui::LONG_NAME;

/// What a row has beside its icon. A list that is this much wider at both ends has its icons below
/// its heading.
pub const EDGE: Pixels = px(8.);

/// A row with a title, at the left. `kind` is for a screen reader.
pub fn row(button: Button, icon: IconName, title: SharedString, kind: &str) -> Button {
    row_with(button, icon, title, kind, None)
}

/// The same with something below the title.
pub fn row_with(
    button: Button,
    icon: IconName,
    title: SharedString,
    kind: &str,
    below: Option<AnyElement>,
) -> Button {
    let name = div().w_full().truncate().child(title.clone());
    // In the middle of the first line.
    let icon = Icon::new(icon).size_3p5().mt(px(3.)).flex_shrink_0();
    button
        .ghost()
        .small()
        .w_full()
        .px(EDGE)
        .justify_start()
        .accessibility_label(format!("{title}, {kind}"))
        .when(title.len() >= LONG_NAME, |it| it.tooltip(title))
        .when(below.is_some(), |it| it.h_auto().py_1())
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap_2()
                .line_height(px(20.))
                .child(icon)
                .child(v_flex().min_w_0().flex_1().child(name).children(below)),
        )
}

#[derive(Default)]
pub struct Rows {
    /// By what a row is about, so the keyboard stays with that when others come and go.
    all: Vec<(SharedString, FocusHandle)>,
    /// The one that Tab goes to.
    at: usize,
}

impl Rows {
    /// These are the rows now. Gives those that left, because the keyboard can be on one.
    pub fn fit(
        &mut self,
        keys: impl IntoIterator<Item = SharedString>,
        cx: &mut App,
    ) -> Vec<FocusHandle> {
        let mut old = std::mem::take(&mut self.all);
        let now = old.get(self.at).map(|it| it.0.clone());
        for key in keys {
            let was = old.iter().position(|it| it.0 == key);
            let focus = was.map_or_else(|| cx.focus_handle(), |at| old.swap_remove(at).1);
            self.all.push((key, focus));
        }
        let still = now.and_then(|now| self.all.iter().position(|it| it.0 == now));
        self.at = still.unwrap_or(self.at.min(self.all.len().saturating_sub(1)));
        old.into_iter().map(|it| it.1).collect()
    }

    pub fn button(&self, at: usize, button: Button) -> Button {
        let button = button.tab_stop(at == self.at);
        match self.focus(at) {
            Some(focus) => button.track_focus(focus),
            None => button,
        }
    }

    /// The row that Tab goes to.
    pub fn at(&self) -> usize {
        self.at
    }

    pub fn focus(&self, at: usize) -> Option<&FocusHandle> {
        self.all.get(at).map(|it| &it.1)
    }

    /// Tab goes to this one from now on, or to the last. Gives what to focus for that.
    pub fn go_to(&mut self, at: usize) -> Option<FocusHandle> {
        self.at = at.min(self.all.len().checked_sub(1)?);
        self.focus(self.at).cloned()
    }

    /// Whether the key was for this list.
    pub fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        let now = self.all.iter().position(|it| it.1.is_focused(window));
        let (Some(now), false) = (now, event.keystroke.modifiers.modified()) else {
            return false;
        };
        let last = self.all.len() - 1;
        self.at = match event.keystroke.key.as_str() {
            "down" => (now + 1).min(last),
            "up" => now.saturating_sub(1),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.all[self.at].1.focus(window, cx);
        cx.stop_propagation();
        true
    }
}
