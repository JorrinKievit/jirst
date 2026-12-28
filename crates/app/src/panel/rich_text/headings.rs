//! Headings with the button that copies their link, lines that stand elsewhere, tasks and expands
//! of a page.

use gpui_kit::{
    AnyElement, App, Bounds, Pixels, Role, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::adf::{self, Align, Block, Inline, Look, Task};

use crate::theme::{seen, unseen};

use super::{
    Around, Draw, TextKind, Turn, said, text_style, with_titles,
    words::{Extra, Line, Words},
};

/// One step of an indent, as in a list.
const INDENT: f32 = 24.;

impl Draw<'_> {
    /// A paragraph where the writer put it.
    pub(super) fn aligned(&mut self, text: &[Inline], look: &Look) -> AnyElement {
        let line = self.text(text).align(look.align);
        aligned(div().child(line), look)
            .when(look.small, |text| text.text_xs())
            .into_any_element()
    }

    pub(super) fn heading(&mut self, level: u8, text: &[Inline], look: &Look) -> AnyElement {
        let id = ("heading", self.next());
        self.near(text);
        let words = adf::heading_words(text);
        let line = match self.page {
            Some(_) => {
                let line = said(text, &self.around, self.cx);
                self.own_line(line, text, true).align(look.align)
            }
            None => self.text(text),
        };
        let heading = text_style(div(), TextKind::Heading(level), self.cx)
            .id(id)
            .role(Role::Heading)
            .aria_level(usize::from(level));
        // A copy has headings of another page.
        let Some(page) = self.page.as_mut().filter(|_| !self.in_copy) else {
            return heading.child(line).into_any_element();
        };
        let heading = heading.test_support();
        let Some(words) = words else {
            return heading.child(line).into_any_element();
        };
        let nth = page.heading;
        page.heading += 1;
        let name = page.reader.read(self.cx).name_of(page.block, nth);
        let (reader, at) = (page.reader.clone(), (page.block, nth));
        let tell = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            reader.read(cx).heading_is_at(at, bounds.top());
        };
        let tell = canvas(tell, |_, _, _, _| ()).absolute().size_0();
        let copy = self.around.on_heading.clone().zip(name);
        let button = copy.map(|(copy, name)| {
            let button = Button::new("copy-link")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Link))
                .tooltip("Copy link")
                .accessibility_label(format!("Copy link to {words}"))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    copy(&name, window, cx);
                });
            // It takes no height, or a small heading would be higher than its text.
            let middle = match level {
                0 | 1 => 2.5,
                2 => 1.,
                3 | 4 => 0.,
                _ => -1.5,
            };
            let button = unseen(button)
                .group_hover("heading", seen)
                .focus_visible(seen);
            let button = div().h_0().mt(px(middle)).flex_none().child(button);
            // It moves a heading that isn't at the start, unless it takes no width either.
            match look.align {
                Align::Center => button.absolute().top_0().left(relative(1.)).ml_1(),
                Align::End => button.absolute().top_0().right(relative(1.)).mr_1(),
                _ => button,
            }
        });
        let line = aligned(div().flex_initial().min_w_0().child(line), look);
        let (line, button) = match look.align {
            Align::Center | Align::End => (line.relative().children(button), None),
            _ => (line, button),
        };
        heading
            .aria_label(words)
            .group("heading")
            .child(tell)
            .flex()
            .items_start()
            .gap_1()
            .when(look.align == Align::Center, |it| it.justify_center())
            .when(look.align == Align::End, |it| it.justify_end())
            .child(line)
            .children(button)
            .into_any_element()
    }

    /// The text of a task. Its day is red when it is late.
    pub(super) fn task(&mut self, task: &Task) -> Line {
        self.near(&task.text);
        let (words, is_late) = task_words(task, &self.around, self.cx);
        self.own_line(words, &task.text, false).late(is_late)
    }

    /// Whether an expand of a page is open, and what turns it. The page remembers it, also when it
    /// scrolls away.
    pub(super) fn is_open_on_page(&mut self, blocks: &[Block]) -> (bool, Turn) {
        let goal = self.goal();
        let Some(page) = &mut self.page else {
            return (true, Box::new(|_| ()));
        };
        // Its title counts, so two empty ones after each other differ.
        let here = (page.block, page.line);
        page.line += 1;
        let reader = page.reader.read(self.cx);
        // Someone goes to a heading or comment in it.
        if goal.is_some_and(|goal| goal.is_in(blocks, page.heading))
            && reader.is_coming()
            && !reader.is_open(here)
        {
            reader.turn(here);
        }
        let is_open = reader.is_open(here);
        let reader = page.reader.clone();
        let turn = move |cx: &mut App| {
            reader.update(cx, |reader, cx| {
                reader.turn(here);
                cx.notify();
            });
        };
        (is_open, Box::new(turn))
    }
}

/// The words of a task, and whether it is late: its day has passed and it isn't done.
pub(super) fn task_words(task: &Task, around: &Around, cx: &App) -> (Words, bool) {
    let today = (around.today)().filter(|_| !task.done);
    let named = with_titles(&task.text, around, cx);
    let extra = Extra {
        comments: &*around.comments,
        is_missing: &*around.is_missing,
        late_before: today,
        has_profiles: around.has_profiles,
    };
    let is_late = |it: &Inline| matches!(it, Inline::Date(date) if Some(*date) < today);
    let words = Words::new(named.as_deref().unwrap_or(&task.text), &extra, cx);
    (words, task.text.iter().any(is_late))
}

/// Where the writer put a paragraph or heading.
pub(crate) fn aligned(text: gpui_kit::Div, look: &Look) -> gpui_kit::Div {
    let text = text.when(look.indent > 0, |text| {
        text.pl(px(f32::from(look.indent.min(6)) * INDENT))
    });
    match look.align {
        Align::Center => text.text_center(),
        Align::End => text.text_right(),
        _ => text,
    }
}
