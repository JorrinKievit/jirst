//! Macros: what the screen makes of them, and otherwise a box with their name.

use gpui_kit::{
    AnyElement, App, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::adf::Macro;

use super::{Draw, Open, TextKind, reader, text_style, words::Words};
use crate::theme::ActiveRoles;

/// Works out the macros of a page.
pub trait Macros {
    /// What to show for this one, for every frame that it is in view. `None` leaves it to the text.
    fn view(&self, one: &Macro, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
}

/// What people call it. The title is in the language of whoever saved the page.
pub(super) fn name(one: &Macro) -> Option<String> {
    let key = Some(&one.key).filter(|key| !key.is_empty());
    one.title.clone().or_else(|| key.cloned())
}

impl Draw<'_> {
    pub(super) fn a_macro(&mut self, one: &Macro, depth: usize) -> AnyElement {
        let around = self.around.clone();
        if let Some(macros) = around.macros.as_ref().filter(|_| !self.still)
            && let Some(view) = macros.view(one, self.window, self.cx)
        {
            if let Some(page) = self.page.as_mut().filter(|_| !self.in_copy) {
                page.line += usize::from(one.plain.is_some());
            }
            one.bodies.iter().for_each(|body| self.skip(body));
            return view;
        }
        // It is only a place to go to.
        if one.anchor().is_some() && self.page.is_some() {
            let is_goal = self.goal().is_some_and(|goal| goal.is_macro(one));
            let page = self.page.as_ref().filter(|_| is_goal);
            let reader = page.map(|page| page.reader.clone());
            return div()
                .children(reader.map(|reader| reader::finds(&reader)))
                .into_any_element();
        }
        let Some(name) = name(one) else {
            let kind = match one.bodies.is_empty() {
                true => "extension",
                false => "bodiedExtension",
            };
            one.bodies.iter().for_each(|body| self.skip(body));
            return self.unknown(kind).into_any_element();
        };
        let roles = self.cx.roles();
        let index = self.next_of("macro");
        let title = self.line(Words::plain(&name));
        if one.bodies.is_empty() && one.plain.is_none() {
            // As high as in the editor.
            return self
                .elsewhere_only(title, &name)
                .id(("macro", index))
                .role(Role::Group)
                .aria_label(SharedString::from(name))
                .test_support()
                .into_any_element();
        }
        let open = Words::link("Open in browser", Open::Browser(None), self.cx).about(&name);
        let open = self.line(open);
        let icon = Icon::new(IconName::Puzzle).size_3().flex_shrink_0();
        let head = h_flex()
            .flex_wrap()
            .gap_x_3()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(icon)
                    .child(div().min_w_0().child(title)),
            )
            .child(div().flex_1())
            .child(open);
        let plain = one.plain.as_ref().map(|plain| {
            let words = Words::plain(plain);
            let line = self.own_line(words, &[], false);
            let line = self.sideways("code", name.clone(), div().flex().child(line));
            text_style(div(), TextKind::Code, self.cx).child(line)
        });
        // The tabs of a macro with several are below each other, with a line between them.
        let bodies = one.bodies.iter().enumerate().map(|(at, body)| {
            let body = self.narrower(gpui_kit::px(26.), |draw| {
                draw.apart(format!("macro-{index}-{at}"), body, depth)
            });
            let body = div().id(("body", at)).child(body);
            body.when(at > 0, |body| {
                body.pt_2().border_t_1().border_color(roles.line)
            })
        });
        let bodies: Vec<_> = bodies.collect();
        v_flex()
            .id(("macro", index))
            .role(Role::Group)
            .aria_label(SharedString::from(name))
            .gap_1()
            .px_3()
            .py_2()
            .rounded(self.cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .child(head)
            .children(plain)
            .children(bodies)
            .test_support()
            .into_any_element()
    }
}
