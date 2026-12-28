//! Columns next to each other, and how wide each block of a page is.

use gpui_kit::{
    AnyElement, Pixels,
    base::TestSupportExt,
    component::{ElementExt, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::adf::{Block, Column, Look, Width};

use super::{Draw, gap};

/// A line of text that reads well, as wide as in Confluence.
pub const TEXT: Pixels = px(760.);
/// What Confluence calls "wide" and "full width".
pub(crate) const WIDE: Pixels = px(1011.);
pub(crate) const FULL: Pixels = px(1800.);
/// Between the text and the edge of the window.
const MARGIN: Pixels = px(24.);
/// Narrower than this, columns are below each other.
pub(crate) const COLUMNS_FROM: Pixels = px(640.);
pub(crate) const BETWEEN: Pixels = px(24.);

/// The widths on a page, for the room that there is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Widths {
    pub text: Pixels,
    pub room: Pixels,
    page: Width,
    /// How much larger everything is than usual.
    scale: f32,
}

impl Widths {
    pub fn new(view: Pixels, page: Width) -> Widths {
        let room = (view - MARGIN * 2.).max(px(0.));
        let text = match page {
            Width::Text => TEXT,
            Width::Wide => WIDE,
            Width::Full => FULL,
        };
        Widths {
            text: text.min(room),
            room,
            page,
            scale: 1.,
        }
    }

    /// For a text that is drawn larger, in the same view.
    pub fn scaled(self, scale: f32) -> Widths {
        let usual = Widths::new(Pixels::MAX, self.page).text;
        Widths {
            text: (usual * scale).min(self.room),
            scale,
            ..self
        }
    }

    /// The width of a block of the page itself. One can be wider than the text.
    pub fn of(self, block: &Block) -> Pixels {
        let wanted = match block {
            // A picture says how wide it is itself, and stays in the middle of its room.
            Block::Media(all) => {
                let look = all.first().map(|it| &it.look);
                return look.map_or(self.text, |look| self.of_look(look));
            }
            Block::Table { look, .. } | Block::Layout { look, .. } => {
                let size = look.size.filter(|size| *size >= 1.);
                size.map_or_else(|| self.of_look(look), |it| px(it * self.scale))
            }
            Block::Code { look, .. } | Block::Expand { look, .. } | Block::Card { look, .. } => {
                self.of_look(look)
            }
            Block::Macro(it) | Block::Chart(it) => self.of_look(&it.look),
            _ => return self.text,
        };
        // A narrow table stands at the edge of the text.
        wanted.min(self.room).max(self.text)
    }

    pub fn of_look(self, look: &Look) -> Pixels {
        let wanted = match look.width {
            Width::Text => self.text,
            Width::Wide => WIDE * self.scale,
            Width::Full => FULL * self.scale,
        };
        wanted.min(self.room).max(self.text)
    }
}

/// What part of the room each column gets. Their widths don't always add up to 100.
pub(crate) fn shares(widths: impl Iterator<Item = f32>) -> Vec<f32> {
    let usable = |width: f32| match width.is_finite() && width > 0. {
        true => width,
        false => 1.,
    };
    let widths: Vec<_> = widths.map(usable).collect();
    let all: f32 = widths.iter().sum();
    widths.into_iter().map(|width| width / all).collect()
}

impl Draw<'_> {
    pub(super) fn columns(&mut self, columns: &[Column], depth: usize) -> AnyElement {
        // Only a page knows its width while it draws. Elsewhere it is that of the last frame.
        let seen = match self.page {
            Some(_) => None,
            None => {
                let index = self.next_of("columns");
                Some(self.state(format!("columns-{index}"), |_| px(0.)))
            }
        };
        let width = match (&self.page, &seen) {
            (Some(page), _) => page.width,
            (None, Some(seen)) => *seen.read(self.cx),
            (None, None) => px(0.),
        };
        let drawn = match width >= COLUMNS_FROM && columns.len() > 1 {
            true => self.beside(columns, width, depth),
            false => self.below(columns, depth),
        };
        let Some(seen) = seen else {
            return drawn.into_any_element();
        };
        let measured = drawn.w_full().on_prepaint(move |bounds, window, cx| {
            let was = *seen.read(cx);
            if was != bounds.size.width {
                // Without a notice: that is for a next frame, and only when it changes something.
                seen.update(cx, |seen, _| *seen = bounds.size.width);
                if (was >= COLUMNS_FROM) != (bounds.size.width >= COLUMNS_FROM) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            }
        });
        measured.into_any_element()
    }

    fn beside(&mut self, columns: &[Column], width: Pixels, depth: usize) -> gpui_kit::Div {
        let room = width - BETWEEN * (columns.len() - 1) as f32;
        let shares = shares(columns.iter().map(|it| it.width));
        let columns = columns.iter().zip(shares).enumerate();
        let columns = columns.map(|(index, (column, share))| {
            let own = room * share;
            let blocks = self.narrower(width - own, |draw| draw.blocks(&column.blocks, depth));
            div()
                .id(("column", index))
                .flex_none()
                .w(own)
                .child(blocks)
                .test_support()
        });
        let columns: Vec<_> = columns.collect();
        div()
            .relative()
            .flex()
            .items_start()
            .gap(BETWEEN)
            .children(columns)
    }

    fn below(&mut self, columns: &[Column], depth: usize) -> gpui_kit::Div {
        let mut all = v_flex().relative();
        let mut above: Option<&Block> = None;
        for column in columns {
            let Some(first) = column.blocks.first() else {
                continue;
            };
            let room = gap(above, first);
            all = all.child(self.blocks(&column.blocks, depth).pt(room));
            above = column.blocks.last();
        }
        all
    }
}
