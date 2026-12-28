//! Tables in the editor: the cells, the handles of rows and columns, and dragging the widths. What
//! can be done with a table is in [`super::table_menu`].

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui_kit::{
    Anchor, AnyElement, App, Context, DefiniteLength, Div, DragMoveEvent, IntoElement,
    KeystrokeEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, Role,
    SharedString, Stateful, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{ActiveTheme, Icon, tooltip::Tooltip},
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    adf::{Align, Width},
    editor::{Act, Grid, Holder, HolderNode, Lines, Node, Spot, TableAct},
};

use super::{
    RichText, add_leaves,
    blocks::Inside,
    table_menu::{of_columns, of_rows},
};
use crate::{
    panel::rich_text::{COLUMN, FULL, NUMBERS, PARTS, TEXT, WIDE, Widths, cell, widths},
    theme::{ActiveRoles, chosen_background, lifted_shadow, seen, selection, unseen},
};

/// A column doesn't get narrower than this by hand.
pub const NARROWEST: f32 = 48.;
/// The room above and beside a table for its handles.
const OUTSIDE: Pixels = px(12.);
/// How wide the place is where a column can be dragged wider.
const EDGE: Pixels = px(8.);
/// This close to a width of the page, a table takes that one.
const SNAP: f32 = 8.;

/// The rooms of the tables that aren't blocks of the page itself, from the last frame.
#[derive(Default)]
pub struct Rooms {
    of: HashMap<u64, Pixels>,
    /// One is different now, so it has to be drawn again.
    pub changed: bool,
}

/// The widths of a table that someone is dragging.
pub struct Sizing {
    table: u64,
    /// The column that it is after.
    column: usize,
    /// Where the mouse was.
    from: Pixels,
    /// How many pixels of the page one on screen is. More than one when the table had to shrink.
    factor: f32,
    /// In pixels of the page.
    start: Vec<f32>,
    now: Vec<f32>,
    /// Of the whole table, when that is dragged.
    whole: Option<(Width, f32)>,
    /// The table stands in the middle.
    is_centred: bool,
    /// What isn't in a column.
    before: f32,
}

/// Rows or columns that someone is dragging.
#[derive(Clone)]
struct Moving {
    table: u64,
    lines: Lines,
    name: SharedString,
}

impl Render for Moving {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        chip(self.name.clone(), cx)
    }
}

/// What is dragged, at the mouse.
pub(super) fn chip(name: SharedString, cx: &App) -> Div {
    let roles = cx.roles();
    div()
        .px_3()
        .py_1p5()
        .rounded(cx.theme().radius)
        .bg(roles.raised)
        .shadow(lifted_shadow(cx))
        .text_sm()
        .text_color(roles.text)
        .child(name)
}

/// Where the rows or columns would go when they were dropped now.
#[derive(Clone, PartialEq)]
pub struct Landing {
    table: u64,
    is_row: bool,
    to: usize,
}

/// How a table is drawn: on a page with the width of each column, and otherwise with all of them
/// the same.
struct Drawn {
    columns: usize,
    is_numbered: bool,
    /// The left edge of each column in pixels, and of what comes after the last.
    edges: Option<Vec<f32>>,
}

impl Drawn {
    /// The left edge of a column, for what stands above the table.
    fn left(&self, column: usize) -> DefiniteLength {
        match &self.edges {
            Some(edges) => px(edges[column]).into(),
            None => {
                let before = usize::from(self.is_numbered);
                let all = self.columns * PARTS + before;
                relative((column * PARTS + before) as f32 / all.max(1) as f32)
            }
        }
    }

    fn width(&self, column: usize) -> DefiniteLength {
        match &self.edges {
            Some(edges) => px(edges[column + 1] - edges[column]).into(),
            None => {
                let all = self.columns * PARTS + usize::from(self.is_numbered);
                relative(PARTS as f32 / all.max(1) as f32)
            }
        }
    }

    /// The box of a cell. `None` is the column with the numbers.
    fn put(&self, cell: Div, columns: Option<Range<usize>>, rows: Range<usize>) -> Div {
        // Lines between the columns and rows, counted from 1. A span would forget the start.
        let line = |at: usize| i16::try_from(at + 1).unwrap_or(i16::MAX);
        let cell = cell.row_start(line(rows.start)).row_end(line(rows.end));
        match &self.edges {
            Some(edges) => {
                let (left, right) = match columns {
                    Some(columns) => (edges[columns.start], edges[columns.end]),
                    None => (0., edges[0]),
                };
                // All cells are in one column of the grid, so that each can have its own width.
                cell.col_start(1)
                    .col_end(2)
                    .ml(px(left))
                    .w(px(right - left))
            }
            None => {
                let before = usize::from(self.is_numbered);
                let columns = columns.map_or(0..before, |it| {
                    it.start * PARTS + before..it.end * PARTS + before
                });
                cell.col_start(line(columns.start))
                    .col_end(line(columns.end))
            }
        }
    }
}

fn is_table_wide(width: Width) -> f32 {
    f32::from(match width {
        Width::Text => TEXT,
        Width::Wide => WIDE,
        Width::Full => FULL,
    })
}

/// The width of what isn't in a column: the numbers, and the line at the left.
pub(super) fn before(node: &HolderNode) -> f32 {
    1. + if node.is_numbered() { NUMBERS } else { 0. }
}

impl RichText {
    pub fn table(
        &mut self,
        node: &HolderNode,
        inside: Inside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let grid = Grid::of(node);
        let key = node.key;
        let room = self.room_of(node, inside);
        let edges = self.about.page.then(|| {
            let first = before(node) - 1.;
            let mut edges = vec![first];
            for width in self.columns_on_screen(node, &grid, room) {
                edges.push(edges[edges.len() - 1] + width);
            }
            edges
        });
        let drawn = Drawn {
            columns: grid.columns,
            is_numbered: node.is_numbered(),
            edges,
        };
        let whole = drawn.edges.as_ref().map(|it| px(it[it.len() - 1] + 1.));
        let mut table = div()
            .relative()
            .grid()
            .border_t_1()
            .border_l_1()
            .border_color(roles.line)
            .map(|table| match whole {
                Some(whole) => table.grid_cols(1).flex_none().w(whole),
                None => {
                    let before = usize::from(node.is_numbered());
                    let least =
                        grid.columns as f32 * COLUMN + before as f32 * COLUMN / PARTS as f32;
                    table
                        .grid_cols(u16::try_from(grid.columns * PARTS + before).unwrap_or(u16::MAX))
                        .w_full()
                        .min_w(px(least))
                }
            });
        if node.is_numbered() {
            // Jira doesn't count the row with headers.
            let headers = usize::from(grid.is_header_row(0));
            for row in 0..grid.rows {
                let number = (row >= headers).then(|| (row + 1 - headers).to_string());
                let number = cell(true, cx)
                    .px_1()
                    .text_xs()
                    .text_center()
                    .text_color(roles.text_muted)
                    .children(number);
                table = table.child(drawn.put(number, None, row..row + 1));
            }
        }
        let around: Vec<u64> = self.around().iter().map(|node| node.key()).collect();
        let selected = self.cells.clone().filter(|it| it.0 == key);
        let cells = node.children.iter().flat_map(Node::children);
        for (content, area) in cells.zip(&grid.areas) {
            let key = content.key();
            let blocks = self.blocks(
                content.children(),
                Inside {
                    cell: Some(key),
                    ..inside
                },
                window,
                cx,
            );
            let places = self.places.clone();
            let place = canvas(
                move |bounds, _, _| _ = places.borrow_mut().cells.insert(key, bounds),
                |_, (), _, _| (),
            );
            let shows = around.contains(&key) && !self.is_typing;
            let menu = shows.then(|| self.cell_menu(key));
            let colour = match content {
                Node::Holder(it) => it.colour().and_then(|it| chosen_background(it, cx)),
                _ => None,
            };
            let is_selected = selected.as_ref().is_some_and(|(_, rows, columns)| {
                rows.contains(&area.rows.start) && columns.contains(&area.columns.start)
            });
            let content = cell(area.header, cx)
                .when_some(colour, |cell, colour| cell.bg(colour))
                .relative()
                .child(place.absolute().inset_0())
                .when(is_selected, |cell| {
                    cell.child(div().absolute().inset_0().bg(selection(cx)))
                })
                .child(blocks)
                .children(menu);
            let content = drawn.put(content, Some(area.columns.clone()), area.rows.clone());
            table = table.child(
                content
                    .id(("cell", key))
                    .role(if area.header {
                        Role::ColumnHeader
                    } else {
                        Role::Cell
                    })
                    .aria_selected(is_selected)
                    .test_support(),
            );
        }
        let is_page = self.about.page;
        if is_page {
            table = table.children(self.edges(node, &grid, &drawn, inside, cx));
        }
        let inner = self
            .around()
            .into_iter()
            .rev()
            .find(|it| super::is_table(it));
        let is_in = inner.is_some_and(|it| it.key() == key);
        // What they open takes the keyboard, and they stay as long as that is there.
        let is_here = self.focus.is_focused(window) || self.menu.is_some() || self.popup.is_some();
        let is_in = is_in && is_here;
        if is_in {
            table = self.handles(table, node, &grid, &drawn, cx);
        }
        let align = node.look().align;
        let content = match whole {
            Some(_) => div().flex().child(table),
            None => div().child(table),
        };
        let content = self.scroll_sideways_with(key, content, OUTSIDE);
        let bar = (is_in && is_page && !self.is_typing).then(|| self.table_bar(node, cx));
        let rooms = self.rooms.clone();
        let measure = canvas(
            move |bounds, _, _| {
                let mut rooms = rooms.borrow_mut();
                let width = bounds.size.width;
                if is_page && inside.width.is_none() && rooms.of.insert(key, width) != Some(width) {
                    rooms.changed = true;
                }
            },
            |_, (), _, _| (),
        );
        let listen = cx.listener(move |this, event: &DragMoveEvent<Moving>, _, cx| {
            this.drag_lines(key, event, cx);
        });
        div()
            .relative()
            .w_full()
            .child(measure.absolute().inset_0())
            .child(
                div()
                    .id(("table", key))
                    .relative()
                    .on_drag_move(listen)
                    .on_drop(cx.listener(Self::drop_lines))
                    .map(|it| match whole {
                        Some(whole) => it.w(whole.min(px(room))).max_w_full(),
                        None => it.w_full(),
                    })
                    .when(is_page && align == Align::Center, |it| it.mx_auto())
                    .when(is_page && align == Align::End, |it| it.ml_auto())
                    .child(content)
                    .children(bar)
                    .test_support(),
            )
            .into_any_element()
    }

    // How wide the columns are.

    /// What a table can take, in pixels on screen.
    fn room_of(&self, node: &HolderNode, inside: Inside) -> f32 {
        let room = match inside.width {
            Some(room) => room,
            None => self
                .rooms
                .borrow()
                .of
                .get(&node.key)
                .copied()
                .unwrap_or(TEXT),
        };
        let size = match &self.sizing {
            Some(it) if it.table == node.key => it.whole.map(|(_, size)| size),
            _ => None,
        };
        let size = size.or(node.look().size.filter(|size| *size >= 1.));
        let room = f32::from(room);
        size.map_or(room, |size| room.min(size))
    }

    /// As in the reading view.
    fn columns_on_screen(&self, node: &HolderNode, grid: &Grid, room: f32) -> Vec<f32> {
        let sizing = self.sizing.as_ref().filter(|it| it.table == node.key);
        let given = match sizing {
            Some(it) if it.now.len() == grid.columns => it.now.clone(),
            _ => grid.widths(node),
        };
        let room = (room - before(node)).max(1.);
        widths(&given, room, node.has_fixed_widths())
    }

    /// The widths as the page has them, also of the columns without one, and how many of its pixels
    /// one on screen is.
    pub(super) fn columns_of(&self, node: &HolderNode, inside: Inside) -> (Vec<f32>, f32) {
        let grid = Grid::of(node);
        let on_screen = self.columns_on_screen(node, &grid, self.room_of(node, inside));
        let given = grid.widths(node);
        let (shown, own): (f32, f32) = (on_screen.iter().sum(), given.iter().sum());
        let look = node.look();
        let wanted = match given.iter().all(|it| *it > 0.) {
            true => own,
            false if inside.width.is_none() => shown,
            false => {
                let whole = look.size.unwrap_or_else(|| is_table_wide(look.width));
                (whole - before(node)).max(shown)
            }
        };
        let factor = if shown > 0. { wanted / shown } else { 1. };
        (on_screen.iter().map(|it| it * factor).collect(), factor)
    }

    /// The width of a block while someone drags it.
    pub(super) fn dragged_width(&self, node: &Node, widths: Widths) -> Option<Pixels> {
        let sizing = self.sizing.as_ref().filter(|it| it.table == node.key())?;
        let (_, whole) = sizing.whole?;
        Some(px(whole).min(widths.room).max(widths.text))
    }

    /// What can be dragged to make columns wider, and at the right side the whole table.
    fn edges(
        &self,
        node: &HolderNode,
        grid: &Grid,
        drawn: &Drawn,
        inside: Inside,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (key, accent) = (node.key, cx.roles().accent_text);
        let sizing = self.sizing.as_ref().filter(|it| it.table == key);
        // Inside something else, that decides how wide the table is.
        let last = grid.columns + usize::from(inside.width.is_some());
        let edges = (1..last).map(|line| {
            let dragged = sizing.filter(|it| it.column + 1 == line);
            let group = SharedString::from(format!("edge-{key}-{line}"));
            let mark = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(EDGE / 2. - px(1.))
                .w(px(2.))
                .when(dragged.is_some(), |it| it.bg(accent))
                .group_hover(group.clone(), |it| it.bg(accent));
            let label = dragged.map(|it| {
                let is_last = line == grid.columns;
                let words: SharedString = match it.whole {
                    Some((Width::Wide, _)) => "Wide".into(),
                    Some((Width::Full, _)) => "Full width".into(),
                    Some((_, whole)) if whole == f32::from(TEXT) => "As wide as the text".into(),
                    Some((_, whole)) => format!("{} px", whole.round()).into(),
                    None => format!("{} px", it.now[it.column].round()).into(),
                };
                div()
                    .id("width-label")
                    .aria_label(words.clone())
                    .absolute()
                    .top_1()
                    .map(|it| match is_last {
                        true => it.right(EDGE + px(4.)),
                        false => it.left(EDGE + px(4.)),
                    })
                    .px_1p5()
                    .py_0p5()
                    .rounded(cx.theme().radius)
                    .bg(cx.roles().raised)
                    .shadow(lifted_shadow(cx))
                    .text_xs()
                    .whitespace_nowrap()
                    .child(words)
                    .test_support()
            });
            div()
                .id(("column-edge", line))
                .group(group)
                .absolute()
                .top_0()
                .bottom_0()
                .left(drawn.left(line))
                .ml(-EDGE / 2.)
                .w(EDGE)
                .when(line == grid.columns, |it| it.ml(-EDGE).w(EDGE))
                .cursor_col_resize()
                .occlude()
                .child(mark)
                .children(label)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.start_sizing(key, line - 1, inside, event, window, cx);
                    }),
                )
                .test_support()
                .into_any_element()
        });
        edges.collect()
    }

    fn start_sizing(
        &mut self,
        table: u64,
        column: usize,
        inside: Inside,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.prevent_default();
        self.focus.focus(window, cx);
        let Some(node) = self.table_node(table) else {
            return;
        };
        let (start, factor) = self.columns_of(&node, inside);
        self.popup = None;
        let is_whole = column + 1 == start.len();
        let before = before(&node);
        let size = start.iter().sum::<f32>() + before;
        self.sizing = Some(Sizing {
            table,
            column,
            from: event.position.x,
            factor,
            now: start.clone(),
            start,
            whole: is_whole.then_some((Width::Text, size)),
            is_centred: node.look().align == Align::Center,
            before,
        });
        cx.notify();
    }

    /// The mouse moved while someone drags a width.
    pub(super) fn size(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let widths = Widths::new(self.room.get(), Default::default());
        let middle = self.list.viewport_bounds().center().x;
        let Some(it) = &mut self.sizing else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.stop_sizing(cx);
        }
        let table = it.table;
        if it.whole.is_some() {
            // Wider than the text it grows to both sides, and so does one in the middle.
            let half = f32::from(event.position.x - middle);
            let text = f32::from(widths.text);
            let wide = match it.is_centred || half > text / 2. {
                true => half * 2.,
                false => half + text / 2.,
            };
            let least = it.start.len() as f32 * NARROWEST + it.before;
            let wide = wide.min(widths.room.into()).max(least).round();
            let of_page = [Width::Text, Width::Wide, Width::Full];
            let near = of_page
                .into_iter()
                .find(|of| (is_table_wide(*of) - wide).abs() <= SNAP);
            let (of, wide) = near.map_or((Width::Text, wide), |of| (of, is_table_wide(of)));
            let share = (wide - it.before) / it.start.iter().sum::<f32>().max(1.);
            it.now = it.start.iter().map(|width| width * share).collect();
            it.whole = Some((of, wide));
        } else {
            let (one, other) = (it.start[it.column], it.start[it.column + 1]);
            let both = one + other;
            let least = NARROWEST.min(one).min(other);
            let by = f32::from(event.position.x - it.from) * it.factor;
            let one = (one + by).clamp(least, both - least).round();
            it.now[it.column] = one;
            it.now[it.column + 1] = both - one;
        }
        self.remeasure(table);
        cx.notify();
    }

    /// Whether a width was dragged, which is over now.
    pub(super) fn end_sizing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(it) = self.sizing.take() else {
            return false;
        };
        self.remeasure(it.table);
        cx.notify();
        if it.now == it.start {
            return true;
        }
        self.change(window, cx, |editor| {
            _ = match it.whole {
                Some((of, size)) => {
                    let size = (of == Width::Text).then_some(size);
                    editor.size_table(it.table, &it.now, of, size)
                }
                None => editor.set_widths(it.table, &it.now),
            };
        });
        // The hand is on what it is about, also when the caret is far away.
        self.reveal = false;
        true
    }

    pub(super) fn stop_sizing(&mut self, cx: &mut Context<Self>) {
        if let Some(it) = self.sizing.take() {
            self.remeasure(it.table);
            cx.notify();
        }
    }

    /// The block that this is in can have another height now.
    pub(super) fn remeasure(&mut self, key: u64) {
        let at = self.listed.iter().position(|it| super::holds(it, key));
        if let Some(at) = at {
            let row = self.row(at);
            self.list.remeasure_items(row..row + 1);
        }
    }

    pub(super) fn table_node(&self, key: u64) -> Option<Arc<HolderNode>> {
        fn find(nodes: &[Node], key: u64) -> Option<Arc<HolderNode>> {
            nodes.iter().find_map(|node| match node {
                Node::Holder(it) if it.key == key => Some(it.clone()),
                node => find(node.children(), key),
            })
        }
        find(self.editor.nodes(), key)
    }

    // The handles of rows and columns.

    /// Bars above the columns and beside the rows. They stand outside the table, in the room that
    /// is free there.
    fn handles(
        &self,
        mut table: Div,
        node: &HolderNode,
        grid: &Grid,
        drawn: &Drawn,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = node.key;
        let selected = self.cells.as_ref().filter(|it| it.0 == key);
        let columns = selected.filter(|it| it.1 == (0..grid.rows)).map(|it| &it.2);
        let rows = selected
            .filter(|it| it.2 == (0..grid.columns))
            .map(|it| &it.1);
        let is_on = |of: Option<&Range<usize>>, at: usize| of.is_some_and(|it| it.contains(&at));
        for at in 0..grid.columns {
            let bar = self.handle(
                key,
                false,
                at,
                is_on(columns, at),
                at + 1 == grid.columns,
                cx,
            );
            let bar = bar
                .absolute()
                .top(-OUTSIDE)
                .h(OUTSIDE - px(2.))
                .left(drawn.left(at))
                .w(drawn.width(at));
            table = table.child(bar.test_support());
        }
        let line = |at: usize| i16::try_from(at + 1).unwrap_or(i16::MAX);
        for at in 0..grid.rows {
            let bar = self.handle(key, true, at, is_on(rows, at), at + 1 == grid.rows, cx);
            let bar = bar
                .relative()
                .col_start(1)
                .col_end(2)
                .row_start(line(at))
                .row_end(line(at + 1))
                .ml(-OUTSIDE)
                .w(OUTSIDE - px(2.));
            table = table.child(bar.test_support());
        }
        let to = self.landing.as_ref().filter(|it| it.table == key);
        let to = to.filter(|_| cx.has_active_drag());
        let accent = cx.roles().accent_text;
        match to {
            Some(Landing {
                is_row: false, to, ..
            }) => table.child(
                div()
                    .id("drop-line")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(drawn.left(*to))
                    .ml(px(-1.))
                    .w(px(2.))
                    .bg(accent)
                    .test_support(),
            ),
            Some(Landing { to, .. }) => {
                let row = (*to).min(grid.rows - 1);
                let mark = div().absolute().left_0().right_0().h(px(2.)).bg(accent);
                let mark = match *to == grid.rows {
                    true => mark.bottom(px(-1.)),
                    false => mark.top(px(-1.)),
                };
                table.child(
                    div()
                        .id("drop-line")
                        .relative()
                        .col_start(1)
                        .col_end(-1)
                        .row_start(line(row))
                        .row_end(line(row + 1))
                        .child(mark)
                        .test_support(),
                )
            }
            None => table,
        }
    }

    /// The handle of one row or column: a press selects it and opens its menu, and it can be
    /// dragged. At its start, and after the last one also at its end, a new one can be put.
    fn handle(
        &self,
        table: u64,
        is_row: bool,
        at: usize,
        is_on: bool,
        is_last: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = cx.roles();
        let (id, what) = match is_row {
            true => ("row-handle", "Row"),
            false => ("column-handle", "Column"),
        };
        let all = self.cells.as_ref().filter(|it| is_on && it.0 == table);
        let range = all.map_or(at..at + 1, |it| match is_row {
            true => it.1.clone(),
            false => it.2.clone(),
        });
        let name = match range.len() {
            1 => format!("{what} {}", at + 1),
            count => format!("{count} {}s", what.to_lowercase()),
        };
        let moving = Moving {
            table,
            lines: match is_row {
                true => Lines::Rows(range),
                false => Lines::Columns(range),
            },
            name: name.into(),
        };
        let view = cx.weak_entity();
        let bar = div()
            .size_full()
            .rounded(px(3.))
            .bg(match is_on {
                true => roles.accent_text,
                false => roles.line,
            })
            .when(!is_on, |bar| {
                bar.group_hover("handle", |it| it.bg(roles.line_input))
            });
        let gap = px(1.);
        let hint = SharedString::from(format!("{what} {}: press for its menu, or drag it", at + 1));
        let mut handle = div()
            .id((id, at))
            .group("handle")
            .role(Role::Button)
            .aria_label(format!("{what} {}", at + 1))
            .aria_selected(is_on)
            .map(|it| match is_row {
                true => it.py(gap),
                false => it.px(gap),
            })
            .cursor_pointer()
            .occlude()
            .child(bar)
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    let extends = event.modifiers().shift;
                    this.press_handle(table, is_row, at, extends, event.position(), window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_handle(table, is_row, at, false, event.position, window, cx);
                }),
            )
            .on_drag(moving, move |moving, _, _, cx| {
                let _ = view.update(cx, |this, cx| this.pick_up_lines(cx));
                cx.new(|_| moving.clone())
            })
            // Someone drags along the handles, which are outside the table.
            .on_drop(cx.listener(Self::drop_lines));
        let places = [Some((at, false)), is_last.then_some((at + 1, true))];
        for (to, is_end) in places.into_iter().flatten() {
            handle = handle.child(self.adder(table, is_row, to, is_end, cx));
        }
        handle
    }

    /// Where a new row or column can be put: a dot, and a plus when the mouse is there.
    fn adder(
        &self,
        table: u64,
        is_row: bool,
        to: usize,
        is_end: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        const SIZE: Pixels = px(14.);
        let roles = cx.roles();
        let (id, label): (_, SharedString) = match (is_row, is_end) {
            (true, false) => ("add-row", format!("Insert row above row {}", to + 1).into()),
            (true, true) => ("add-row", "Insert row at the end".into()),
            (false, false) => (
                "add-column",
                format!("Insert column left of column {}", to + 1).into(),
            ),
            (false, true) => ("add-column", "Insert column at the end".into()),
        };
        let hint = label.clone();
        let dot = div()
            .absolute()
            .size(px(4.))
            .rounded_full()
            .bg(roles.text_muted)
            .group_hover("add", unseen);
        let plus = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(roles.accent)
            .map(unseen)
            .group_hover("add", seen)
            .child(
                Icon::new(IconName::Plus)
                    .size_3()
                    .text_color(roles.on_accent),
            );
        let away = -SIZE / 2.;
        div()
            .id((id, to))
            .group("add")
            .role(Role::Button)
            .aria_label(label)
            .absolute()
            .size(SIZE)
            .flex()
            .items_center()
            .justify_center()
            // What is right of the table or below it can't be seen.
            .map(|it| match (is_row, is_end) {
                (true, false) => it.left(px(-2.)).top(away),
                (true, true) => it.left(px(-2.)).bottom_0(),
                (false, false) => it.top(px(-2.)).left(away),
                (false, true) => it.top(px(-2.)).right_0(),
            })
            .cursor_pointer()
            .occlude()
            .child(dot)
            .child(plus)
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.focus.focus(window, cx);
                let at = match is_row {
                    true => Lines::Rows(to..to),
                    false => Lines::Columns(to..to),
                };
                this.is_typing = false;
                this.change(window, cx, |editor| _ = editor.add_line(table, at));
            }))
            .test_support()
    }

    #[allow(clippy::too_many_arguments)]
    fn press_handle(
        &mut self,
        table: u64,
        is_row: bool,
        at: usize,
        extends: bool,
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.cells.clone().filter(|it| it.0 == table);
        let selected = selected.map(|it| if is_row { it.1 } else { it.2 });
        let was = selected.filter(|it| extends || it.contains(&at) && self.is_whole_line(is_row));
        let range = was.map_or(at..at + 1, |it| it.start.min(at)..it.end.max(at + 1));
        self.focus.focus(window, cx);
        self.is_typing = false;
        self.popup = None;
        self.close_suggestions();
        self.editor.select_lines(
            table,
            match is_row {
                true => Lines::Rows(range),
                false => Lines::Columns(range),
            },
        );
        // It is in view already, and its end can be far below.
        self.reveal = false;
        window.invalidate_character_coordinates();
        cx.notify();
        if !extends {
            let Some((state, count)) = self.lines_state(is_row) else {
                return;
            };
            self.open_menu(
                (place, Anchor::TopLeft),
                window,
                cx,
                move |menu, _, _| match is_row {
                    true => of_rows(menu, state, count),
                    false => of_columns(menu, state, count),
                },
            );
        }
    }

    /// Whether whole rows or columns are selected, and not only some cells of them.
    fn is_whole_line(&self, is_row: bool) -> bool {
        let Some((table, rows, columns)) = &self.cells else {
            return false;
        };
        let Some(grid) = self.table_node(*table).map(|it| Grid::of(&it)) else {
            return false;
        };
        match is_row {
            true => *columns == (0..grid.columns),
            false => *rows == (0..grid.rows),
        }
    }

    pub(super) fn pick_up_lines(&mut self, cx: &mut Context<Self>) {
        self.landing = None;
        self._drag_keys = Some(
            cx.intercept_keystrokes(|event: &KeystrokeEvent, window, cx| {
                if event.keystroke.key == "escape" && cx.has_active_drag() {
                    cx.stop_propagation();
                    cx.stop_active_drag(window);
                }
            }),
        );
    }

    /// Finds the place between two rows or columns that the mouse is nearest to.
    fn drag_lines(&mut self, table: u64, event: &DragMoveEvent<Moving>, cx: &mut Context<Self>) {
        let moving = event.drag(cx).clone();
        if moving.table != table {
            return;
        }
        let at = event.event.position;
        // Past the edge the text scrolls along, as when someone selects.
        let view = self.list.viewport_bounds();
        if at.y < view.top() {
            self.list.scroll_by(at.y - view.top());
        } else if at.y > view.bottom() {
            self.list.scroll_by(at.y - view.bottom());
        }
        let Some(node) = self.table_node(table) else {
            return;
        };
        let grid = Grid::of(&node);
        let is_row = matches!(moving.lines, Lines::Rows(_));
        let cells: Vec<u64> = node
            .children
            .iter()
            .flat_map(Node::children)
            .map(Node::key)
            .collect();
        let places = self.places.borrow();
        let count = if is_row { grid.rows } else { grid.columns };
        // The start of each, as far as a cell starts there.
        let mut starts = vec![None; count + 1];
        for (key, area) in cells.iter().zip(&grid.areas) {
            let Some(bounds) = places.cells.get(key) else {
                continue;
            };
            let (range, first, last) = match is_row {
                true => (&area.rows, bounds.top(), bounds.bottom()),
                false => (&area.columns, bounds.left(), bounds.right()),
            };
            starts[range.start] = Some(first);
            starts[range.end] = Some(last);
        }
        drop(places);
        let mouse = if is_row { at.y } else { at.x };
        let away = |place: &Pixels| f32::from(*place - mouse).abs();
        let starts = starts.into_iter().enumerate();
        let starts = starts.filter_map(|(at, place)| Some((at, place?)));
        let near = starts.min_by(|(_, one), (_, other)| away(one).total_cmp(&away(other)));
        let to = near.map(|(to, _)| to);
        // Where it already is, there is nothing to show.
        let landing = to
            .filter(|to| grid.can_move(&moving.lines, *to))
            .map(|to| Landing { table, is_row, to });
        if self.landing != landing {
            self.landing = landing;
            cx.notify();
        }
    }

    fn drop_lines(&mut self, moving: &Moving, window: &mut Window, cx: &mut Context<Self>) {
        self._drag_keys = None;
        self.focus.focus(window, cx);
        let Some(Landing { to, .. }) = self.landing.take() else {
            return cx.notify();
        };
        self.is_typing = false;
        let mut done = Ok(());
        self.change(window, cx, |editor| {
            done = editor.move_lines(moving.table, moving.lines.clone(), to);
        });
        self.reveal = false;
        if let Err(why) = done {
            self.say_why(why, window, cx);
        }
    }

    /// Tab in a table. After the last cell comes a new row.
    pub fn next_cell(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.cell_beside(back) else {
            if !back {
                self.act(Act::Table(TableAct::RowBelow), window, cx);
                if let Some(place) = self.cell_beside(false) {
                    self.select(place, place, false, window, cx);
                }
            }
            return;
        };
        self.select(place, place, false, window, cx);
    }

    /// The start of the next or previous cell of the table.
    fn cell_beside(&self, back: bool) -> Option<Spot> {
        let around = self.around();
        let is = |node: &&&Node, table: bool| match node {
            Node::Holder(it) if table => it.kind == Holder::Table,
            Node::Holder(it) => matches!(it.kind, Holder::Cell { .. }),
            _ => false,
        };
        let table = around.iter().rev().find(|node| is(node, true))?;
        let cell = around.iter().rev().find(|node| is(node, false))?.key();
        let cells: Vec<&Node> = table.children().iter().flat_map(Node::children).collect();
        let at = cells.iter().position(|it| it.key() == cell)?;
        let next = if back { at.checked_sub(1)? } else { at + 1 };
        let mut leaves = Vec::new();
        add_leaves(cells.get(next)?.children(), &mut leaves);
        let text = leaves.first()?.key();
        Some(Spot { text, at: 0 })
    }
}
