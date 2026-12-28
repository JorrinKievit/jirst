//! A table of a page. It has the widths that someone gave it, and scrolls sideways alone when it
//! doesn't fit. Its headings stay in view.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, LayoutId, ListState, Pixels, Point, Role, ScrollHandle, SharedString, Size,
    Window,
    base::TestSupportExt,
    canvas,
    component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarHandle},
    div, point,
    prelude::*,
    px,
};
use jirst_core::adf::{self, Align, Block};

use super::{Draw, cell, places, reader::Reader, scale};
use crate::theme::{ActiveRoles, chosen_background};

/// The narrowest column, unless someone made it narrower.
const NARROW: f32 = 100.;
/// The column with the numbers of the rows.
pub(crate) const NUMBERS: f32 = 42.;
/// A table that is a little too wide is made smaller, at most until this part of its widths.
const SMALLEST: f32 = 0.6;

/// The width of each column. `given` has 0 for one without a width. With `is_fixed` they stay as
/// they are when there is less room.
pub(crate) fn widths(given: &[f32], room: f32, is_fixed: bool) -> Vec<f32> {
    let is_given = |width: &&f32| width.is_finite() && **width > 0.;
    let taken: f32 = given.iter().filter(is_given).sum();
    let open = given.len() - given.iter().filter(is_given).count();
    let share = ((room - taken) / open.max(1) as f32).max(NARROW);
    let wide = |width: &f32| if is_given(&width) { *width } else { share };
    let all: Vec<f32> = given.iter().map(wide).collect();
    let sum: f32 = all.iter().sum();
    let fits = sum < room || (open == 0 && !is_fixed && sum * SMALLEST <= room);
    let factor = if fits { room / sum } else { 1. };
    all.into_iter().map(|width| width * factor).collect()
}

/// Which edges of the view a cell stays at.
#[derive(Clone, Copy)]
enum Stays {
    No,
    Left,
    Top,
    Corner,
}

impl Draw<'_> {
    pub(super) fn table_on_page(&mut self, block: &Block, depth: usize) -> AnyElement {
        let Block::Table {
            rows,
            numbered,
            widths: given,
            look,
            ..
        } = block
        else {
            return div().into_any_element();
        };
        let (places, columns) = places(rows);
        if places.is_empty() {
            return div().into_any_element();
        }
        let Some((room, reader)) = self.page.as_ref().map(|it| (it.width, it.reader.clone()))
        else {
            return div().into_any_element();
        };
        let scale = scale(self.window);
        let room = match look.size.filter(|size| *size >= 1.) {
            Some(size) => room.min(px(size * scale)),
            None => room,
        };
        let before = if *numbered { NUMBERS } else { 0. };
        let given = columns
            .iter()
            .map(|at| given.get(*at).copied().unwrap_or(0.));
        // Larger letters need wider columns, but not so wide that the table has to scroll.
        let taken: f32 = given.clone().filter(|it| it.is_finite() && *it > 0.).sum();
        let scale = scale.min((f32::from(room) - before - 1.) / taken).max(1.);
        let given: Vec<_> = given.map(|width| width * scale).collect();
        // The line at the left is one pixel.
        let widths = widths(
            &given,
            (f32::from(room) - before - 1.).max(1.),
            look.is_fixed,
        );
        // The left edge of each column, and of what comes after the last.
        let mut edges = vec![before];
        edges.extend(widths.iter().scan(before, |at, width| {
            *at += width;
            Some(*at)
        }));
        let whole = px(edges[edges.len() - 1] + 1.);

        let is_header = |row: &Vec<adf::Cell>| row.iter().all(|cell| cell.header);
        let headers = usize::from(rows.first().is_some_and(is_header));
        let cells = rows.iter().flatten().zip(&places);
        let mut first_column = cells.clone().filter(|(_, place)| place.column == 0);
        let fixed = first_column.all(|(cell, _)| cell.header);
        // Otherwise there is no room left for what scrolls.
        let fixed = fixed && edges[1] <= f32::from(room) / 2.;
        // A heading over more columns would cover those that scroll.
        let stays = |column: usize, columns: usize, row: usize| match (
            fixed && column == 0 && columns == 1,
            row < headers,
        ) {
            (true, true) => Stays::Corner,
            (true, false) => Stays::Left,
            (false, true) => Stays::Top,
            (false, false) => Stays::No,
        };

        let roles = self.cx.roles();
        let mut drawn = Vec::new();
        if *numbered {
            for row in 0..rows.len() {
                let number = (row >= headers).then(|| (row + 1 - headers).to_string());
                let number = cell(true, self.cx)
                    .id(("number", row))
                    .size_full()
                    .px_1()
                    .text_xs()
                    .text_center()
                    .text_color(roles.text_muted)
                    .children(number)
                    .test_support()
                    .into_any_element();
                let place = (0., before, row, 1);
                drawn.push((stays(0, 1, row), place, 0..1, number));
            }
        }
        for (content, place) in cells {
            let (left, right) = (edges[place.column], edges[place.column + place.columns]);
            let width = right - left;
            let index = self.next();
            // Its padding and its line.
            let outside = room - px(width - 17.);
            let blocks = self.narrower(outside, |draw| draw.blocks(&content.blocks, depth));
            let colour = content.colour.as_deref();
            let colour = colour.and_then(|colour| chosen_background(colour, self.cx));
            let role = match (content.header, place.row < headers) {
                (true, true) => Role::ColumnHeader,
                (true, false) => Role::RowHeader,
                _ => Role::Cell,
            };
            let content = cell(content.header, self.cx)
                .when_some(colour, |cell, colour| cell.bg(colour))
                .id(("cell", index))
                .size_full()
                .role(role)
                .aria_row_index(place.row)
                .aria_column_index(place.column)
                .child(blocks)
                .test_support()
                .into_any_element();
            let stays = stays(place.column, place.columns, place.row);
            let columns = place.column + 1..place.column + 1 + place.columns;
            drawn.push((
                stays,
                (left, width, place.row, place.rows),
                columns,
                content,
            ));
        }
        // As people read, for Tab and a screen reader: the number, and then the cells of the row.
        drawn.sort_by_key(|it| it.1.2);

        let words = |count: usize, one: &str| match count {
            1 => format!("1 {one}"),
            count => format!("{count} {one}s"),
        };
        let label = format!(
            "table, {}, {}",
            words(rows.len(), "row"),
            words(columns.len(), "column")
        );
        let label = SharedString::from(label);
        let scrolls = self.scroll_of("table");
        let scroll = scrolls.1.read(self.cx).0.clone();
        let list = reader.read(self.cx).list().clone();
        let table = Rc::new(Table {
            area: Cell::default(),
            heads: RefCell::default(),
            pins: Cell::default(),
            fixed: px(if fixed { edges[1] } else { 0. }),
            scroll,
            reader,
        });
        let measure = {
            let table = table.clone();
            let measure = move |bounds, _: &mut Window, _: &mut App| {
                table.area.set(bounds);
                table.heads.borrow_mut().clear();
            };
            canvas(measure, |_, _, _, _| ())
        };
        let mut grid = div()
            .relative()
            .grid()
            .grid_cols(1)
            .flex_none()
            .w(whole)
            .border_t_1()
            .border_l_1()
            .border_color(roles.line)
            // The first, so that the cells know where the table is.
            .child(measure.absolute().inset_0());
        if headers > 0 {
            // As high as the highest heading of the first row.
            let height = places.iter().filter(|it| it.row == 0).map(|it| it.rows);
            let height = i16::try_from(height.max().unwrap_or(1) + 1).unwrap_or(i16::MAX);
            let table = table.clone();
            let decide = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
                let room = table.reader.read(cx).height.get() / 2.;
                table.pins.set(bounds.size.height <= room);
            };
            let measure = div().col_start(1).col_end(2).row_start(1).row_end(height);
            let measure = measure.child(canvas(decide, |_, _, _, _| ()).w_0().h_full());
            grid = grid.child(measure);
        }
        for (stays, (left, width, row, height), columns, content) in drawn {
            let line = |at: usize| i16::try_from(at + 1).unwrap_or(i16::MAX);
            // All cells are in one column of the grid, so that each can have its own width.
            let seen = Rc::<Cell<Bounds<Pixels>>>::default();
            let scroll = CellScroll {
                seen: seen.clone(),
                scroll: table.scroll.clone(),
                list: list.clone(),
            };
            let place = div()
                .col_start(1)
                .col_end(2)
                .row_start(line(row))
                .row_end(line(row + height))
                .ml(px(left))
                .w(px(width))
                .flex()
                .child(content);
            let place = Scrollbar::bind_scroll_parent(place, Rc::new(scroll), ScrollbarAxis::Both);
            // The first column can't lie over itself, only over the numbers.
            let beside = match columns.start {
                0 => px(0.),
                1 => table.fixed.min(px(before)),
                _ => table.fixed,
            };
            grid = grid.child(InView {
                cell: place.into_any_element(),
                stays,
                columns,
                beside,
                is_head: row < headers,
                table: table.clone(),
                seen,
            });
        }
        let index = self.next_of("grid");
        let grid = div().flex().child(grid);
        let grid = self.sideways_in(scrolls, "table", label.clone(), grid);
        div()
            .id(("grid", index))
            .role(Role::Table)
            .aria_label(label)
            .aria_row_count(rows.len())
            .aria_column_count(columns.len())
            .w(room.min(whole))
            .max_w_full()
            .when(look.align == Align::Center, |table| table.mx_auto())
            .when(look.align == Align::End, |table| table.ml_auto())
            .child(grid)
            .test_support()
            .into_any_element()
    }
}

/// What the cells of one table know of each other.
struct Table {
    area: Cell<Bounds<Pixels>>,
    /// The headings that stay at the top: their columns, where they end now, and how high they are.
    /// They come first, so it is known when the cells below them are drawn.
    heads: RefCell<Vec<(Range<usize>, Pixels, Pixels)>>,
    /// Whether its first row stays in view. Not when it would fill most of it.
    pins: Cell<bool>,
    /// The width of the columns that stay at the left.
    fixed: Pixels,
    scroll: ScrollHandle,
    reader: Entity<Reader>,
}

/// A cell that goes along with the view as far as its table goes, or that shows only in what the
/// cells that do so leave free. So nothing lies below them that can be pressed.
struct InView {
    cell: AnyElement,
    stays: Stays,
    /// With the numbers of the rows as the first one.
    columns: Range<usize>,
    /// What stays in view at the left of this one.
    beside: Pixels,
    is_head: bool,
    table: Rc<Table>,
    /// Where it can be seen.
    seen: Rc<Cell<Bounds<Pixels>>>,
}

impl Element for InView {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.cell.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let table = self.table.clone();
        let area = table.area.get();
        let view = window.content_mask().bounds;
        let go = |by: Pixels, most: Pixels| by.min(most).max(px(0.));
        let mut by = Point::default();
        let (mut top, mut left) = (view.top(), view.left());
        if matches!(self.stays, Stays::Left | Stays::Corner) {
            by.x = go(view.left() - area.left(), area.right() - bounds.right());
        } else {
            let edge = area.left() + self.beside;
            left = left.max(edge + go(view.left() - area.left(), area.right() - edge));
        }
        let mut covered = px(0.);
        if matches!(self.stays, Stays::Top | Stays::Corner) {
            if table.pins.get() {
                by.y = go(view.top() - area.top(), area.bottom() - bounds.bottom());
            }
            // It goes along, so scrolling further doesn't bring it closer.
            covered = by.y;
            let head = (
                self.columns.clone(),
                bounds.bottom() + by.y,
                bounds.size.height,
            );
            if table.pins.get() {
                table.heads.borrow_mut().push(head);
            }
        } else if !self.is_head {
            let here = &self.columns;
            for (columns, bottom, height) in table.heads.borrow().iter() {
                if columns.start < here.end && here.start < columns.end {
                    top = top.max(*bottom);
                    covered = covered.max(*height);
                }
            }
        }
        let corner = point(left.min(view.right()), top.min(view.bottom()));
        let seen = Bounds::from_corners(corner, view.bottom_right());
        self.seen.set(seen);

        let reader = table.reader.clone();
        let it = reader.read(cx);
        let had_come = it.has_come();
        // A table can stand in a cell of another one.
        let around = it.covers(px(0.));
        it.covers(around + covered);
        window.with_content_mask(Some(ContentMask { bounds: seen }), |window| {
            window.with_element_offset(by, |window| self.cell.prepaint(window, cx));
        });
        let it = reader.read(cx);
        it.covers(around);
        // Someone goes to something in this cell: sideways that is for the table.
        if it.has_come() && !had_come && !matches!(self.stays, Stays::Left | Stays::Corner) {
            let from = view.left() + self.beside;
            let to_left = from - bounds.left();
            let to_right = view.right() - bounds.right();
            let by = match (to_left > px(0.), to_right < px(0.)) {
                (true, _) => to_left,
                (_, true) => to_right.max(to_left),
                _ => return,
            };
            let at = table.scroll.offset();
            let x = (at.x + by).clamp(-table.scroll.max_offset().x, px(0.));
            table.scroll.set_offset(point(x, at.y));
            window.on_next_frame(|window, _| window.refresh());
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = self.seen.get();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.cell.paint(window, cx);
        });
    }
}

/// For Tab: scrolls to a link in a cell, out from below the cells that stay in view.
struct CellScroll {
    seen: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    list: ListState,
}

impl ScrollbarHandle for CellScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.seen.get()
    }

    fn offset(&self) -> Point<Pixels> {
        let down = self.list.scroll_px_offset_for_scrollbar().y;
        point(self.scroll.offset().x, down)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let across = point(offset.x, self.scroll.offset().y);
        self.scroll.set_offset(across);
        if offset.y != self.offset().y {
            self.list.set_offset_from_scrollbar(point(px(0.), offset.y));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let most = point(
            self.scroll.max_offset().x,
            self.list.max_offset_for_scrollbar().y,
        );
        self.seen.get().size + most.into()
    }
}

/// The scrollbar of something that can be higher than the view: at the bottom of what is in view.
pub struct AtBottom(pub AnyElement);

impl Element for AtBottom {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let below = bounds.bottom() - window.content_mask().bounds.bottom();
        // It doesn't leave at the top.
        let up = below.min(bounds.size.height - px(16.)).max(px(0.));
        let by = point(px(0.), -up);
        window.with_element_offset(by, |window| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::widths;

    #[test]
    fn widths_of_columns() {
        // Without a width they share what is left.
        assert_eq!(widths(&[0., 0.], 760., false), [380., 380.]);
        assert_eq!(widths(&[200., 0.], 760., false), [200., 560.]);
        // Narrower than their place: they fill it. A little too wide: they shrink.
        assert_eq!(widths(&[100., 300.], 800., false), [200., 600.]);
        assert_eq!(widths(&[500., 500.], 800., false), [400., 400.]);
        assert_eq!(widths(&[500., 500.], 800., true), [500., 500.]);
        // Far too wide, so it scrolls.
        assert_eq!(widths(&[0.; 40], 760., false), [100.; 40]);
        assert_eq!(widths(&[900., 900.], 760., false), [900., 900.]);
        assert_eq!(widths(&[f32::NAN, -5.], 760., false), [380., 380.]);
    }
}
