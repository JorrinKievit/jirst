//! Columns on a page: the layouts there are, and dragging blocks, also next to another one.

use std::cmp::Ordering;

use gpui_kit::{
    Bounds, Context, DragMoveEvent, IntoElement, Pixels, Point, Render, Role, SharedString, Window,
    assets::IconName, base::TestSupportExt, component::menu::PopupMenu, div, point, prelude::*, px,
    size,
};
use jirst_core::{
    adf::Width,
    editor::{Node, To},
};

use super::{
    Command, Do, RichText,
    block_menu::{PageAct, is_layout},
    insert::{Adds, Insert},
    table::chip,
};
use crate::{panel::rich_text::BETWEEN, theme::ActiveRoles};

pub(super) struct Columns {
    pub insert: Insert,
    pub widths: &'static [f32],
}

/// Every layout that Confluence offers.
pub(super) static LAYOUTS: [Columns; 9] = {
    const fn columns(at: usize, name: &'static str, widths: &'static [f32]) -> Columns {
        let words = "columns layout section sidebar";
        let adds = Adds::Run(Command::Page(PageAct::Layout(at)));
        Columns {
            insert: Insert::new(name, IconName::Columns2, words, adds),
            widths,
        }
    }
    [
        columns(0, "Two columns", &[50., 50.]),
        columns(1, "Three columns", &[33.33, 33.33, 33.33]),
        columns(2, "Four columns", &[25., 25., 25., 25.]),
        columns(3, "Five columns", &[20., 20., 20., 20., 20.]),
        columns(4, "Narrow column on the left", &[33.33, 66.66]),
        columns(5, "Narrow column on the right", &[66.66, 33.33]),
        columns(6, "Narrow columns on both sides", &[25., 50., 25.]),
        columns(7, "Two narrow columns on the left", &[25., 25., 50.]),
        columns(8, "Two narrow columns on the right", &[50., 25., 25.]),
    ]
};

/// Confluence rounds in its own ways.
fn is_same(now: &[f32], widths: &[f32]) -> bool {
    let mut each = now.iter().zip(widths);
    now.len() == widths.len() && each.all(|(a, b)| (a - b).abs() < 1.)
}

/// `now`: the widths of the columns that are there.
pub(super) fn columns_menu(menu: PopupMenu, now: Option<&[f32]>, width: Width) -> PopupMenu {
    let act = |act| Box::new(Do(Command::Page(act)));
    let menu = LAYOUTS.iter().enumerate().fold(menu, |menu, (at, it)| {
        let is_on = now.is_some_and(|now| is_same(now, it.widths));
        menu.menu_with_check(it.insert.name, is_on, act(PageAct::Layout(at)))
    });
    let Some(now) = now else {
        return menu;
    };
    let is_full = now.len() >= 5;
    let of_width = |menu: PopupMenu, name, to| {
        menu.menu_with_check(name, width == to, act(PageAct::LayoutWidth(to)))
    };
    let menu = menu
        .separator()
        .menu_with_disabled(
            "Insert column left",
            act(PageAct::AddColumn { right: false }),
            is_full,
        )
        .menu_with_disabled(
            "Insert column right",
            act(PageAct::AddColumn { right: true }),
            is_full,
        )
        .menu("Remove this column", act(PageAct::RemoveColumn))
        .separator();
    let menu = of_width(menu, "As wide as the text", Width::Text);
    let menu = of_width(menu, "Wide", Width::Wide);
    of_width(menu, "Full width", Width::Full)
        .separator()
        .menu("Delete all columns", act(PageAct::DeleteLayout))
}

/// Blocks that someone is dragging.
#[derive(Clone)]
pub(super) struct MovingBlocks {
    pub blocks: Vec<u64>,
    pub name: SharedString,
}

impl Render for MovingBlocks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        chip(self.name.clone(), cx)
    }
}

/// How far a point is from a box, down and sideways.
fn away(bounds: &Bounds<Pixels>, to: Point<Pixels>) -> (Pixels, Pixels) {
    let far = |from: Pixels, until: Pixels, at: Pixels| (from - at).max(at - until).max(px(0.));
    (
        far(bounds.top(), bounds.bottom(), to.y),
        far(bounds.left(), bounds.right(), to.x),
    )
}

impl RichText {
    /// The widths of the columns with the caret, and of all of them together.
    pub(super) fn columns_state(&self) -> Option<(Vec<f32>, Width)> {
        let key = self.editor.layout_here()?;
        let width = match self.block_node(key)? {
            Node::Holder(it) => it.look().width,
            _ => Width::Text,
        };
        Some((self.editor.columns_here()?, width))
    }

    pub(super) fn pick_up_blocks(&mut self, cx: &mut Context<Self>) {
        self.pick_up_lines(cx);
        self.drop_to = None;
        self.is_moving = true;
        self.popup = None;
        self.close_suggestions();
        cx.notify();
    }

    pub(super) fn drag_blocks(
        &mut self,
        event: &DragMoveEvent<MovingBlocks>,
        cx: &mut Context<Self>,
    ) {
        // Another text in the window hears of it too.
        if !self.is_moving {
            return;
        }
        const EDGE: Pixels = px(40.);
        let (blocks, at) = (event.drag(cx).blocks.clone(), event.event.position);
        // ponytail: scrolls only while the mouse moves, as with rows of a table.
        let view = self.list.viewport_bounds();
        if at.y < view.top() + EDGE {
            self.list.scroll_by((at.y - view.top() - EDGE) / 2.);
        } else if at.y > view.bottom() - EDGE {
            self.list.scroll_by((at.y - view.bottom() + EDGE) / 2.);
        }
        self.drop_to = self.landing_at(&blocks, at);
        cx.notify();
    }

    /// Where blocks would go from here. `None` where they can't be or are already.
    fn landing_at(&mut self, blocks: &[u64], at: Point<Pixels>) -> Option<To> {
        let (outer, near, bounds) = {
            let places = self.places.borrow();
            let place = |node: &Node| Some((node.key(), *places.blocks.get(&node.key())?));
            let near = |a: (Pixels, Pixels), b: (Pixels, Pixels)| {
                a.partial_cmp(&b).unwrap_or(Ordering::Equal)
            };
            let outer = self.listed.iter().filter_map(|it| Some((it, place(it)?.1)));
            let (outer, bounds) = outer.min_by(|(_, a), (_, b)| near(away(a, at), away(b, at)))?;
            let is_on = (bounds.top()..=bounds.bottom()).contains(&at.y);
            let columns = outer
                .children()
                .iter()
                .filter(|_| is_layout(outer) && is_on);
            let inside = columns.flat_map(Node::children).filter_map(place);
            // First the column, and then the block in it.
            let sideways = |(down, aside)| (aside, down);
            let inside =
                inside.min_by(|(_, a), (_, b)| near(sideways(away(a, at)), sideways(away(b, at))));
            let (key, bounds) = inside.unwrap_or((outer.key(), bounds));
            (outer.key(), key, bounds)
        };
        if blocks.contains(&near) || blocks.contains(&outer) {
            return None;
        }
        let half = |bounds: &Bounds<Pixels>, key| match at.y < bounds.center().y {
            true => To::Before(key),
            false => To::After(key),
        };
        let zone = (bounds.size.width * 0.15).clamp(px(24.), px(80.));
        let is_on = (bounds.top()..=bounds.bottom()).contains(&at.y);
        // What is left of a block has its handle, so that is the way up and down.
        let side = match at.x {
            _ if !is_on => None,
            x if x >= bounds.right() - zone => Some(To::RightOf(near)),
            x if x >= bounds.left() && x < bounds.left() + zone => Some(To::LeftOf(near)),
            _ => None,
        };
        if let Some(side) = side
            && self.editor.can_move(blocks, side)
        {
            return Some(side);
        }
        let to = half(&bounds, near);
        if self.editor.can_move(blocks, to) {
            return Some(to);
        }
        // Columns can't be in a column, so next to all of them.
        let fits = [To::Before(near), To::After(near)];
        if near == outer || fits.iter().any(|to| self.editor.can_move(blocks, *to)) {
            return None;
        }
        let bounds = *self.places.borrow().blocks.get(&outer)?;
        let to = half(&bounds, outer);
        self.editor.can_move(blocks, to).then_some(to)
    }

    pub(super) fn drop_blocks(
        &mut self,
        moving: &MovingBlocks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._drag_keys = None;
        self.is_moving = false;
        self.focus.focus(window, cx);
        let Some(to) = self.drop_to.take() else {
            return cx.notify();
        };
        // It was tried where the line showed, so there is nothing to say.
        let _ = self.change_page(window, cx, |it| it.move_block(&moving.blocks, to));
        self.reveal = false;
    }

    /// The line where the blocks go when they are dropped now, from the places of the last frame.
    /// A new column has one as high as the columns next to it.
    pub(super) fn draw_landing(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        const THICK: Pixels = px(2.);
        let to = self.drop_to.filter(|_| self.is_moving)?;
        let places = self.places.borrow();
        let (To::Before(key) | To::After(key) | To::LeftOf(key) | To::RightOf(key)) = to else {
            return None;
        };
        let bounds = *places.blocks.get(&key)?;
        let is_beside = matches!(to, To::LeftOf(_) | To::RightOf(_));
        let line = if is_beside {
            let mut layouts = self.listed.iter().filter(|it| is_layout(it));
            let column = layouts.find_map(|layout| {
                let is_in = |it: &&Node| it.children().iter().any(|it| it.key() == key);
                let column = layout.children().iter().find(is_in)?;
                let all = places.blocks.get(&layout.key())?;
                Some((places.cells.get(&column.key())?, all))
            });
            let (sides, all, room) = match column {
                Some((column, all)) => (*column, *all, BETWEEN / 2.),
                None => (bounds, bounds, px(4.)),
            };
            let x = match to {
                To::LeftOf(_) => sides.left() - room,
                _ => sides.right() + room,
            };
            Bounds::new(point(x, all.top()), size(THICK, all.size.height))
        } else {
            let y = match to {
                To::Before(_) => bounds.top() - px(5.),
                _ => bounds.bottom() + px(3.),
            };
            Bounds::new(point(bounds.left(), y), size(bounds.size.width, THICK))
        };
        let from = self.list.viewport_bounds().origin;
        let name = match is_beside {
            true => "A new column here",
            false => "Here",
        };
        let line = div()
            .id("block-drop")
            .role(Role::Status)
            .aria_label(name)
            .absolute()
            .left(line.left() - from.x)
            .top(line.top() - from.y)
            .w(line.size.width)
            .h(line.size.height)
            .rounded(THICK / 2.)
            .bg(cx.roles().accent_text)
            .test_support();
        Some(line)
    }
}
