//! Macros: what the screen makes of them, and otherwise a box with their name.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ElementId, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    adf::{Inline, Macro},
    wiki::{edits::templates::variable_in, templates::Variable},
};

use super::{Around, Draw, Open, TextKind, reader, text_style, words::Words};
use crate::theme::ActiveRoles;

/// Works out the macros of a page.
pub trait Macros {
    /// What to show for this one, for every frame that it is near the view. `None` leaves it to the
    /// text.
    fn view(&self, one: &Macro, seat: Seat, window: &mut Window, cx: &mut App) -> Option<Shown>;

    /// A macro in a line is near the view.
    fn near(&self, _: &Macro, _: &mut App) {}

    /// What a macro in a line says, as far as it is there. Called for every frame.
    fn inline(&self, _: &Macro, _: &App) -> Option<Vec<Inline>> {
        None
    }

    /// Whether its result is more than its words, so that one alone in its paragraph shows as a block.
    fn is_block(&self, _: &Macro, _: &App) -> bool {
        false
    }

    /// A card that shows more than a link, such as a database. `embed` shows the page itself.
    fn card(&self, _url: &str, _embed: bool) -> Option<Macro> {
        None
    }
}

/// Where a macro is. Two of the same have each their own.
pub struct Seat {
    /// The block of the page, and which macro in there. It stays the same when the text changes
    /// above it.
    pub id: (Option<u64>, ElementId),
    pub around: Rc<Around>,
}

/// What a macro shows.
pub enum Shown {
    /// This, and not what is in it.
    Whole(AnyElement),
    /// What is in it is text of the page, with these above and below it.
    Around(Option<AnyElement>, Option<AnyElement>),
}

/// What people call it. The title is in the language of whoever saved the page.
pub fn name(one: &Macro) -> Option<String> {
    if let Some(it) = variable_of(one) {
        return Some(it.name);
    }
    let key = Some(&one.key).filter(|key| !key.is_empty());
    one.title.clone().or_else(|| key.cloned())
}

/// What a template asks, when this is that.
pub fn variable_of(one: &Macro) -> Option<Variable> {
    variable_in(&one.app, &one.key, &one.params.raw)
}

impl Draw<'_> {
    /// Tells the page about a press in here, before anything in here gets it.
    fn pressed_apart(&self, index: usize, view: AnyElement) -> AnyElement {
        let Some(reader) = self.page.as_ref().map(|it| it.reader.clone()) else {
            return view;
        };
        div()
            .id(("in-macro-view", index))
            .w_full()
            .min_w_0()
            .capture_any_mouse_down(move |_, _, cx| reader.read(cx).press_in_macro())
            .child(view)
            .into_any_element()
    }

    pub(super) fn a_macro(&mut self, one: &Macro, depth: usize) -> AnyElement {
        let around = self.around.clone();
        if let Some(macros) = around.macros.as_ref().filter(|_| self.has_macros) {
            let index = self.next_of("worked-out");
            let id = ElementId::from((self.id.clone(), format!("macro-{index}")));
            let seat = Seat {
                id: (self.page.as_ref().map(|it| it.block), id),
                around: around.clone(),
            };
            let shown = macros.view(one, seat, self.window, self.cx);
            if shown.is_some()
                && let Some(page) = self.page.as_mut().filter(|_| !self.in_copy)
            {
                page.line += usize::from(one.plain.is_some());
            }
            match shown {
                Some(Shown::Whole(view)) => {
                    one.bodies.iter().for_each(|body| self.skip(body));
                    return self.pressed_apart(index, view);
                }
                Some(Shown::Around(above, below)) => {
                    let bodies = one.bodies.iter().enumerate().map(|(at, body)| {
                        let body = self.apart(format!("in-macro-{index}-{at}"), body, depth);
                        div().id(("in-macro", at)).child(body)
                    });
                    let bodies: Vec<_> = bodies.collect();
                    let above = above.map(|it| self.pressed_apart(index * 2, it));
                    let below = below.map(|it| self.pressed_apart(index * 2 + 1, it));
                    return v_flex()
                        .id(("around-macro", index))
                        .gap_2()
                        .children(above)
                        .children(bodies)
                        .children(below)
                        .into_any_element();
                }
                None => {}
            }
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
