//! A page in the editor: how wide its blocks are, what scrolls along above them, and staying in the
//! same place when reading becomes writing.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Bounds, Context, FocusHandle, ListOffset, ListState, MouseButton, Pixels, Window,
    div, prelude::*, px,
};
use jirst_core::{
    adf::Width,
    editor::{Node, Selection, Spot},
};

use super::{RichText, add_leaves, block_menu::group, look};
use crate::panel::rich_text::{EdgeFn, Widths};

/// A row of a list on its way to a place in the window. What is above it may be drawn for the first
/// time, so that takes a few frames.
#[derive(Clone, Copy)]
pub struct Bring {
    row: usize,
    /// In the window.
    top: Pixels,
    frames: u8,
}

impl Bring {
    pub fn new(list: &ListState, row: usize, top: Pixels) -> Bring {
        list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        Bring {
            row,
            top,
            frames: 0,
        }
    }

    /// Before each frame. `None` when it is there, or can't come closer.
    pub fn next(mut self, list: &ListState) -> Option<Bring> {
        const MOST_FRAMES: u8 = 6;
        self.frames += 1;
        if self.frames > MOST_FRAMES {
            return None;
        }
        // A row of a new text has no place yet.
        let Some(now) = list.bounds_for_item(self.row) else {
            return Some(self);
        };
        let away = now.top() - self.top;
        if away.abs() < px(0.5) {
            return None;
        }
        list.scroll_by(away);
        Some(self)
    }
}

/// The first row whose text shows, and where its top is in the window.
pub fn first_in_view(list: &ListState, first: usize) -> Option<(usize, Pixels)> {
    let view = list.viewport_bounds();
    let from = list.logical_scroll_top().item_ix.max(first);
    let mut rows =
        (from..list.item_count()).map_while(|row| Some((row, list.bounds_for_item(row)?)));
    let found = rows.find(|(_, it)| it.bottom() > view.top() + px(1.))?;
    (found.1.top() < view.bottom()).then_some((found.0, found.1.top()))
}

impl RichText {
    /// What stands above the text of a page, and scrolls with it. It has a field, which gets the
    /// keyboard with `focus`, also when it is scrolled away.
    pub fn set_above(&mut self, above: Rc<EdgeFn>, focus: FocusHandle) {
        if self.above.replace(above).is_none() {
            self.list.splice_focusable(0..0, [Some(focus)]);
        }
    }

    /// It looks different now.
    pub fn above_changed(&mut self, cx: &mut Context<Self>) {
        if self.above.is_some() {
            self.list.remeasure_items(0..1);
        }
        cx.notify();
    }

    /// Keeps this free at the top, for what floats there. What someone reads stays where it is, as
    /// far as there is something to scroll.
    pub fn keep_free(&mut self, room: Pixels, cx: &mut Context<Self>) {
        let more = room - self.free;
        if more == px(0.) || self.above.is_none() {
            return;
        }
        self.free = room;
        self.above_changed(cx);
        let top = self.list.logical_scroll_top();
        if top.item_ix == 0 {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: (top.offset_in_item + more).max(px(0.)),
            });
        }
    }

    pub fn free(&self) -> Pixels {
        self.free
    }

    /// The first line in view is that of this block.
    pub fn bring_to_top(&mut self, block: usize, cx: &mut Context<Self>) {
        let top = self.list.viewport_bounds().top() + self.free;
        self.reveal = false;
        self.put(block, top, cx);
    }

    pub fn go_to_top(&mut self, cx: &mut Context<Self>) {
        self.bring = None;
        self.reveal = false;
        self.list.scroll_to(ListOffset::default());
        cx.notify();
    }

    /// For keys that scroll while the caret isn't in the text.
    pub fn scroll_by(&mut self, screens: f32, more: Pixels, cx: &mut Context<Self>) {
        let height = self.list.viewport_bounds().size.height;
        self.list.scroll_by(height * screens + more);
        cx.notify();
    }

    /// The first block in view, and where its top is in the window.
    pub fn place(&self) -> Option<(usize, Pixels)> {
        let first = self.row(0);
        first_in_view(&self.list, first).map(|(row, top)| (row - first, top))
    }

    /// Nothing is scrolled away, except the free room.
    pub fn is_at_top(&self) -> bool {
        let top = self.list.logical_scroll_top();
        top.item_ix == 0 && top.offset_in_item < self.free + px(1.)
    }

    #[cfg(test)]
    pub fn top_of(&self, block: usize) -> Option<Pixels> {
        Some(self.list.bounds_for_item(self.row(block))?.top())
    }

    /// Scrolls this block to a height in the window.
    pub fn put(&mut self, block: usize, top: Pixels, cx: &mut Context<Self>) {
        let block = block.min(self.listed.len().saturating_sub(1));
        self.bring = Some(Bring::new(&self.list, self.row(block), top));
        cx.notify();
    }

    /// Shows this block at the top, with the caret in it.
    pub fn go_to_block(&mut self, block: usize, cx: &mut Context<Self>) {
        let top = self.list.viewport_bounds().top() + self.free;
        self.stand_at(block, cx);
        self.put(block, top, cx);
    }

    /// The caret at the start of this block, without scrolling to it.
    pub fn stand_at(&mut self, block: usize, cx: &mut Context<Self>) {
        let block = block.min(self.listed.len().saturating_sub(1));
        let mut leaves = Vec::new();
        add_leaves(&self.listed[block..], &mut leaves);
        if let Some(Node::Text(it)) = leaves.iter().find(|it| matches!(it, Node::Text(_))) {
            let start = Spot {
                text: it.key,
                at: 0,
            };
            self.editor.select(Selection {
                anchor: start,
                head: start,
            });
            self.reveal = false;
            cx.notify();
        }
    }

    pub(super) fn come_closer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bring) = self.bring.take() {
            self.bring = bring.next(&self.list);
            if self.bring.is_some() {
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
        }
    }

    /// How wide the page is, for the next frame. In the first one that is the width of the screen
    /// around it.
    pub(super) fn measure(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = bounds.size.width;
        // Of a table inside something else.
        let is_other = std::mem::take(&mut self.rooms.borrow_mut().changed);
        if is_other {
            self.list.remeasure();
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        if self.about.page && !self.about.plain && self.room.replace(now) != now {
            self.list.remeasure();
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    #[cfg(test)]
    pub fn page_width(&self) -> Width {
        self.about.width
    }

    /// How wide the lines of the page are from now on.
    pub fn set_width(&mut self, width: Width, cx: &mut Context<Self>) {
        if self.about.width != width {
            self.about.width = width;
            self.list.remeasure();
            cx.notify();
        }
    }

    /// So that the first frame has the right width.
    pub fn set_room(&mut self, room: Pixels) {
        self.room.set(room);
    }

    /// One row of the list.
    pub(super) fn draw_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let widths = self
            .about
            .page
            .then(|| Widths::new(self.room.get(), self.about.width));
        let centred = |width: Pixels, inside: AnyElement| {
            let inside = div().w(width).flex_none().child(inside);
            let row = div().w_full().flex().justify_center().child(inside);
            row.into_any_element()
        };
        if let (0, Some(above)) = (row, self.above.clone()) {
            // A press there isn't one in the text, which would take the keyboard back.
            let above = div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .pt(self.free)
                .child(above(window, cx));
            let above = above.into_any_element();
            return widths.map_or_else(|| div().into_any_element(), |it| centred(it.text, above));
        }
        let index = row - self.row(0);
        let width = widths.map(|widths| match self.listed.get(index) {
            Some(node) => {
                let dragged = self.dragged_width(node, widths);
                dragged.unwrap_or_else(|| look::width(node, widths))
            }
            None => widths.text,
        });
        let block = self.item(index, width, window, cx);
        let key = self.listed.get(index).map(Node::key);
        match width {
            // Also with the mouse beside the text.
            Some(width) => div()
                .w_full()
                .when_some(key, |row, key| row.group(group(key)))
                .child(centred(width, block))
                .into_any_element(),
            None => block,
        }
    }
}
