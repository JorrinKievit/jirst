//! One text of the document on screen, and where its letters are.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use gpui_kit::{
    A11ySubtreeBuilder, App, Bounds, CursorStyle, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, LayoutId, Pixels, Point, Role, StyledText, TextAlign,
    TextLayout, Window, WrappedLineLayout, accesskit, component::ActiveTheme, fill, point, px,
    size,
};
use jirst_core::editor::{ATOM, Spot, TextKind, TextNode};
use unicode_segmentation::UnicodeSegmentation;

use super::look::Shown;
use crate::{
    panel::rich_text::{AROUND, Around},
    theme::{ActiveRoles, selection},
};

const CARET: Pixels = px(1.5);
/// Shows that a selection goes on after the end of a line.
const LINE_END: Pixels = px(5.);

/// Where everything is on screen, in the last frame. Only what was drawn is in it.
#[derive(Default)]
pub struct Geometry {
    pub leaves: HashMap<u64, Leaf>,
    /// The cells of tables.
    pub cells: HashMap<u64, Bounds<Pixels>>,
    /// The blocks of a page that have a handle.
    pub blocks: HashMap<u64, Bounds<Pixels>>,
    /// For screen readers: the parts of each text.
    runs: HashMap<u64, Vec<A11yRun>>,
}

pub type Places = Rc<RefCell<Geometry>>;

/// A part of a text, as screen readers get it.
struct A11yRun {
    id: accesskit::NodeId,
    /// Where each letter starts on screen, and the end.
    letters: Vec<usize>,
}

pub struct Leaf {
    pub bounds: Bounds<Pixels>,
    pub cell: Option<u64>,
    line_height: Pixels,
    /// `None` for a block that is one piece.
    text: Option<(Rc<Shown>, Vec<Row>)>,
}

/// One row of letters. A long line has several.
struct Row {
    /// On screen, see [`Shown`]. In text from right to left it can end before it starts. Such a row
    /// is never the one of a caret, because the row above it has its letters too.
    // ponytail: when such text wraps, the caret can be drawn off to the side, and a click or a
    // selection in such a row is wrong. Typing works. GPUI has no places for those letters either:
    // work them out from its glyphs when somebody writes Hebrew or Arabic.
    letters: Range<usize>,
    top: Pixels,
    line: Arc<WrappedLineLayout>,
    line_start: usize,
    /// The same line goes on in the next row.
    wraps: bool,
    /// How far it is from the left, in a text that is in the middle or at the end.
    shift: Pixels,
}

impl Row {
    fn x(&self, left: Pixels, at: usize) -> Pixels {
        let layout = &self.line.unwrapped_layout;
        let x = |at: usize| layout.x_for_index(at - self.line_start);
        left + self.shift + x(at.clamp(self.letters.start, self.letters.end))
            - x(self.letters.start)
    }

    /// The nearest place between two letters.
    fn at(&self, left: Pixels, x: Pixels) -> usize {
        let layout = &self.line.unwrapped_layout;
        let start = layout.x_for_index(self.letters.start - self.line_start);
        let x = x - left - self.shift + start;
        let glyphs = layout.runs.iter().flat_map(|run| run.glyphs.iter());
        let mut near = (Pixels::MAX, self.letters.end);
        let places = glyphs.map(|glyph| (glyph.index, glyph.position.x));
        for (index, place) in places.chain([(layout.len, layout.width)]) {
            let index = self.line_start + index;
            let far = (place - x).abs();
            if self.letters.start <= index && index <= self.letters.end && far < near.0 {
                near = (far, index);
            }
        }
        near.1
    }
}

fn rows(layout: &TextLayout, align: TextAlign) -> Vec<Row> {
    let room = layout.bounds().size.width;
    let height = layout.line_height();
    let (mut top, mut line_start) = (layout.bounds().top(), 0);
    let mut rows = Vec::new();
    for line in layout.line_layouts() {
        let text = &line.unwrapped_layout;
        let ends = line.wrap_boundaries.iter();
        let ends = ends.map(|end| text.runs[end.run_ix].glyphs[end.glyph_ix].index);
        let mut start = 0;
        for (end, wraps) in ends.map(|end| (end, true)).chain([(line.len(), false)]) {
            let width = text.x_for_index(end) - text.x_for_index(start);
            rows.push(Row {
                shift: match align {
                    TextAlign::Left => px(0.),
                    TextAlign::Center => (room - width) / 2.,
                    TextAlign::Right => room - width,
                },
                letters: line_start + start..line_start + end,
                top,
                line: line.clone(),
                line_start,
                wraps,
            });
            start = end;
            top += height;
        }
        line_start += line.len() + 1;
    }
    rows
}

impl Leaf {
    /// A block that is one piece.
    pub fn whole(bounds: Bounds<Pixels>, cell: Option<u64>) -> Leaf {
        Leaf {
            line_height: bounds.size.height,
            bounds,
            cell,
            text: None,
        }
    }

    fn row(&self, at: usize, upstream: bool) -> usize {
        let Some((shown, rows)) = &self.text else {
            return 0;
        };
        let at = shown.shown_at(at);
        let is_in = |row: &Row| {
            let end_counts = !row.wraps || upstream;
            at < row.letters.end || (at == row.letters.end && end_counts)
        };
        let found = rows.iter().position(is_in);
        found.unwrap_or(rows.len().saturating_sub(1))
    }

    #[cfg(test)]
    pub fn has_row_back(&self) -> bool {
        let rows = self.text.iter().flat_map(|(_, rows)| rows);
        rows.into_iter()
            .any(|row| row.letters.start > row.letters.end)
    }

    /// Where the caret is drawn. At the place where a line wraps there are two:
    /// `upstream` is the one at the end of the row.
    pub fn caret(&self, at: usize, upstream: bool) -> Bounds<Pixels> {
        let (left, top) = match &self.text {
            None if at == 0 => (self.bounds.left() - CARET * 2., self.bounds.top()),
            None => (self.bounds.right() + CARET, self.bounds.top()),
            Some((shown, rows)) => match rows.get(self.row(at, upstream)) {
                Some(row) => (row.x(self.bounds.left(), shown.shown_at(at)), row.top),
                None => (self.bounds.left(), self.bounds.top()),
            },
        };
        Bounds::new(point(left, top), size(CARET, self.line_height))
    }

    /// The nearest place to a point, and whether it's at the end of a row that wraps.
    pub fn nearest(&self, to: Point<Pixels>) -> (usize, bool) {
        let Some((shown, rows)) = &self.text else {
            return (usize::from(to.x > self.bounds.center().x), false);
        };
        let row = rows.iter().rposition(|row| row.top <= to.y).unwrap_or(0);
        let Some(row) = rows.get(row) else {
            return (0, false);
        };
        let at = row.at(self.bounds.left(), to.x);
        (shown.document_at(at), row.wraps && at == row.letters.end)
    }

    /// Whether a point is on some letters.
    pub fn is_on(&self, letters: &Range<usize>, to: Point<Pixels>) -> bool {
        let Some((shown, _)) = &self.text else {
            return false;
        };
        let letters = shown.shown_at(letters.start)..shown.shown_at(letters.end);
        boxes(self, &letters, false)
            .iter()
            .any(|row| row.contains(&to))
    }

    /// The date, status and so on under a point.
    pub fn atom_at(&self, to: Point<Pixels>) -> Option<usize> {
        let (shown, _) = self.text.as_ref()?;
        let end = |at: usize| at + ATOM.len_utf8();
        let mut atoms = shown.atoms();
        atoms.find(|at| self.is_on(&(*at..end(*at)), to))
    }

    /// The start and end of the row that the caret is in.
    pub fn row_ends(&self, at: usize, upstream: bool) -> (usize, usize, bool) {
        let Some((shown, rows)) = &self.text else {
            return (0, 1, false);
        };
        let Some(row) = rows.get(self.row(at, upstream)) else {
            return (0, 0, false);
        };
        let place = |at| shown.document_at(at);
        (place(row.letters.start), place(row.letters.end), row.wraps)
    }
}

impl Geometry {
    fn cell_at(&self, to: Point<Pixels>) -> Option<u64> {
        let cells = self.cells.iter().filter(|(_, bounds)| bounds.contains(&to));
        // One in another one is smaller.
        let area =
            |bounds: &Bounds<Pixels>| f32::from(bounds.size.width) * f32::from(bounds.size.height);
        let smallest = cells.min_by(|(_, a), (_, b)| area(a).total_cmp(&area(b)));
        smallest.map(|(key, _)| *key)
    }

    /// The nearest place for the caret.
    pub fn nearest(&self, to: Point<Pixels>) -> Option<(Spot, bool)> {
        let cell = self.cell_at(to);
        let in_cell = |leaf: &Leaf| cell.is_none() || leaf.cell == cell;
        let away = |leaf: &Leaf| (away(leaf.bounds, to, true), away(leaf.bounds, to, false));
        let leaves = self.leaves.iter().filter(|(_, leaf)| in_cell(leaf));
        let (key, leaf) = leaves.min_by(|(_, a), (_, b)| {
            let ((ay, ax), (by, bx)) = (away(a), away(b));
            ay.total_cmp(&by).then(ax.total_cmp(&bx))
        })?;
        let (at, upstream) = leaf.nearest(to);
        Some((Spot { text: *key, at }, upstream))
    }

    /// One row up or down from a place, at the given x. `None` when nothing was drawn there.
    pub fn next_row(
        &self,
        from: Spot,
        upstream: bool,
        x: Pixels,
        down: bool,
    ) -> Option<(Spot, bool)> {
        let leaf = self.leaves.get(&from.text)?;
        if let Some((_, rows)) = &leaf.text {
            let row = leaf.row(from.at, upstream);
            let next = if down {
                Some(row + 1)
            } else {
                row.checked_sub(1)
            };
            if let Some(row) = next.and_then(|next| rows.get(next)) {
                let (at, upstream) = leaf.nearest(point(x, row.top + px(1.)));
                return Some((Spot { at, ..from }, upstream));
            }
        }
        // Half a pixel, because of rounding.
        const NEAR: Pixels = px(0.5);
        let mut best: Option<((bool, Pixels, f32), u64, &Leaf)> = None;
        for (key, other) in &self.leaves {
            let far = if down {
                other.bounds.top() - leaf.bounds.bottom()
            } else {
                leaf.bounds.top() - other.bounds.bottom()
            };
            if *key == from.text || far < -NEAR {
                continue;
            }
            // Down in a table stays in its column.
            let cell = other.cell.and_then(|cell| self.cells.get(&cell));
            let beside = cell.is_some_and(|cell| x < cell.left() || x >= cell.right());
            let aside = away(other.bounds, point(x, other.bounds.top()), false);
            let order = (beside, far, aside);
            if best.as_ref().is_none_or(|(least, ..)| {
                (order.0, order.1, order.2)
                    .partial_cmp(least)
                    .is_some_and(std::cmp::Ordering::is_lt)
            }) {
                best = Some((order, *key, other));
            }
        }
        let (_, key, leaf) = best?;
        let y = if down {
            leaf.bounds.top() + px(1.)
        } else {
            leaf.bounds.bottom() - px(1.)
        };
        let (at, upstream) = leaf.nearest(point(x, y));
        Some((Spot { text: key, at }, upstream))
    }

    /// For screen readers: the part of a text that a place is in.
    pub fn a11y_position(&self, spot: Spot) -> Option<accesskit::TextPosition> {
        let runs = self.runs.get(&spot.text)?;
        let (shown, _) = self.leaves.get(&spot.text)?.text.as_ref()?;
        let at = shown.shown_at(spot.at);
        let run = runs
            .iter()
            .rev()
            .find(|run| run.letters.first().is_some_and(|start| *start <= at))?;
        Some(accesskit::TextPosition {
            node: run.id,
            character_index: run.letters.iter().take_while(|start| **start < at).count(),
        })
    }
}

/// How far a point is from a box, up and down or sideways.
fn away(bounds: Bounds<Pixels>, to: Point<Pixels>, vertical: bool) -> f32 {
    let (from, until, at) = if vertical {
        (bounds.top(), bounds.bottom(), to.y)
    } else {
        (bounds.left(), bounds.right(), to.x)
    };
    f32::from((from - at).max(at - until).max(px(0.)))
}

/// What the selection does in one text, as places in the document.
#[derive(Clone, Default)]
pub struct Marked {
    pub selected: Option<Range<usize>>,
    /// The selection goes on in the next text.
    pub goes_on: bool,
    pub composing: Option<Range<usize>>,
    /// The words that someone looks for.
    pub found: Vec<Range<usize>>,
    /// And whether it's at the end of a row that wraps.
    pub caret: Option<(usize, bool)>,
    /// Scroll to the caret. It can be there without being drawn.
    pub reveal: Option<(usize, bool)>,
}

pub struct LeafText {
    key: u64,
    kind: TextKind,
    cell: Option<u64>,
    shown: Rc<Shown>,
    styled: StyledText,
    marked: Marked,
    places: Places,
}

impl LeafText {
    pub fn new(
        node: &TextNode,
        cell: Option<u64>,
        marked: Marked,
        places: Places,
        around: Option<&Around>,
        cx: &App,
    ) -> LeafText {
        let shown = Shown::new(&node.line, around, cx);
        LeafText {
            key: node.key,
            kind: node.kind.clone(),
            cell,
            styled: StyledText::new(shown.text.clone())
                .with_highlights(shown.styles())
                .with_font_family_overrides(shown.fonts(cx)),
            shown: Rc::new(shown),
            marked,
            places,
        }
    }
}

/// The boxes of some letters, one for each row.
fn boxes(leaf: &Leaf, letters: &Range<usize>, goes_on: bool) -> Vec<Bounds<Pixels>> {
    let Some((_, rows)) = &leaf.text else {
        return Vec::new();
    };
    let left = leaf.bounds.left();
    let mut boxes = Vec::new();
    for row in rows {
        let start = letters.start.max(row.letters.start);
        let end = letters.end.min(row.letters.end);
        let line_ends = !row.wraps
            && row.letters.end >= letters.start
            && (letters.end > row.letters.end || (goes_on && letters.end == row.letters.end));
        if start > end || (start == end && !line_ends) {
            continue;
        }
        let from = row.x(left, start);
        let to = row.x(left, end) + if line_ends { LINE_END } else { px(0.) };
        boxes.push(Bounds::new(
            point(from, row.top),
            size(to - from, leaf.line_height),
        ));
    }
    boxes
}

impl Element for LeafText {
    type RequestLayoutState = ();
    /// Of the text, and of what opens in it.
    type PrepaintState = (Hitbox, Vec<Hitbox>);

    fn id(&self) -> Option<ElementId> {
        Some(("text", self.key).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(match self.kind {
            TextKind::Heading(_) => Role::Heading,
            TextKind::Code { .. } => Role::Code,
            _ => Role::Paragraph,
        })
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        if let TextKind::Heading(level) = self.kind {
            node.set_level(level.into());
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        _: &mut (Hitbox, Vec<Hitbox>),
        builder: &mut A11ySubtreeBuilder,
    ) {
        // Each of these lists has room for 255 letters, of at most 255 bytes.
        const MOST: usize = 255;
        let text = format!("{}\n", self.shown.text);
        let letters: Vec<(usize, &str)> = text
            .grapheme_indices(true)
            .filter(|(_, letter)| letter.len() <= MOST)
            .collect();
        let mut runs = Vec::new();
        for line in letters.split_inclusive(|(_, letter)| *letter == "\n") {
            for part in line.chunks(MOST) {
                let id = builder.synthetic_node_id(("run", runs.len()));
                let mut node = accesskit::Node::new(Role::TextRun);
                let value: String = part.iter().map(|(_, letter)| *letter).collect();
                let lengths: Vec<u8> = part.iter().map(|(_, it)| it.len() as u8).collect();
                let is_space = |i: usize| part[i].1.trim().is_empty();
                let words = (1..part.len()).filter(|i| is_space(i - 1) && !is_space(*i));
                let words: Vec<u8> = words.map(|i| i as u8).collect();
                node.set_text_direction(accesskit::TextDirection::LeftToRight);
                node.set_value(value);
                node.set_character_lengths(lengths);
                node.set_word_starts(words);
                builder.push_child(id, node);
                runs.push(A11yRun {
                    id,
                    letters: part.iter().map(|(at, _)| *at).collect(),
                });
            }
        }
        self.places.borrow_mut().runs.insert(self.key, runs);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> (Hitbox, Vec<Hitbox>) {
        self.styled
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        let layout = self.styled.layout();
        let leaf = Leaf {
            bounds,
            cell: self.cell,
            line_height: layout.line_height(),
            text: Some((
                self.shown.clone(),
                rows(layout, window.text_style().text_align),
            )),
        };
        if let Some((at, upstream)) = self.marked.reveal {
            // In a table with room for the handles above its first row.
            let room = px(if self.cell.is_some() { 24. } else { 8. });
            window.request_autoscroll(leaf.caret(at, upstream).dilate(room));
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let opens = self.shown.opens();
        let opens = opens.flat_map(|letters| boxes(&leaf, letters, false));
        let opens = opens.map(|row| window.insert_hitbox(row, HitboxBehavior::Normal));
        let opens = opens.collect();
        self.places.borrow_mut().leaves.insert(self.key, leaf);
        (hitbox, opens)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (hitbox, opens): &mut (Hitbox, Vec<Hitbox>),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        for hitbox in opens {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        let places = self.places.clone();
        let places = places.borrow();
        let Some(leaf) = places.leaves.get(&self.key) else {
            return;
        };
        let corner = cx.theme().radius_tokens().sm;
        for (words, color) in self.shown.backgrounds() {
            for mut row in boxes(leaf, words, false) {
                row.origin.x -= AROUND;
                row.size.width += AROUND * 2.;
                // Room between the backgrounds of two rows.
                row.origin.y += px(1.);
                row.size.height -= px(2.);
                window.paint_quad(fill(row, color).corner_radii(corner));
            }
        }
        let shown =
            |range: &Range<usize>| self.shown.shown_at(range.start)..self.shown.shown_at(range.end);
        for found in &self.marked.found {
            for row in boxes(leaf, &shown(found), false) {
                window.paint_quad(fill(row, cx.roles().format_yellow).corner_radii(corner));
            }
        }
        if let Some(selected) = &self.marked.selected {
            for row in boxes(leaf, &shown(selected), self.marked.goes_on) {
                window.paint_quad(fill(row, selection(cx)));
            }
        }
        self.styled
            .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        let ink: Hsla = cx.roles().text;
        if let Some(composing) = &self.marked.composing {
            for row in boxes(leaf, &shown(composing), false) {
                let under = point(row.left(), row.bottom() - px(3.));
                window.paint_quad(fill(Bounds::new(under, size(row.size.width, px(1.))), ink));
            }
        }
        if let Some((at, upstream)) = self.marked.caret {
            window.paint_quad(fill(leaf.caret(at, upstream), ink));
        }
    }
}
