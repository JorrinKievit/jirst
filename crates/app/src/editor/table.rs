//! Tables in the editor.

use gpui_kit::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, Role, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        Sizable,
        button::Button,
        menu::{DropdownMenu, PopupMenu},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::editor::{Act, Grid, Holder, HolderNode, Node, Spot, TableAct};

use super::{Command, Do, RichText, add_leaves, blocks::Inside};
use crate::{
    panel::rich_text::{COLUMN, PARTS, cell},
    theme::ActiveRoles,
    ui::Hint,
};

const ROWS: [(&str, TableAct); 4] = [
    ("Insert row above", TableAct::RowAbove),
    ("Insert row below", TableAct::RowBelow),
    ("Header row", TableAct::HeaderRow),
    ("Delete row", TableAct::DeleteRow),
];
const COLUMNS: [(&str, TableAct); 4] = [
    ("Insert column left", TableAct::ColumnLeft),
    ("Insert column right", TableAct::ColumnRight),
    ("Header column", TableAct::HeaderColumn),
    ("Delete column", TableAct::DeleteColumn),
];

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
        let before = usize::from(node.is_numbered());
        let put = |cell: Div, column: usize, columns: usize, row: usize, rows: usize| {
            // Lines between the columns and rows, counted from 1. A span would forget the start.
            let line = |at: usize| i16::try_from(at + 1).unwrap_or(i16::MAX);
            cell.col_start(line(column))
                .col_end(line(column + columns))
                .row_start(line(row))
                .row_end(line(row + rows))
        };
        let width = grid.columns as f32 * COLUMN + before as f32 * COLUMN / PARTS as f32;
        let mut table = div()
            .grid()
            .grid_cols(u16::try_from(grid.columns * PARTS + before).unwrap_or(u16::MAX))
            .w_full()
            .min_w(px(width))
            .border_t_1()
            .border_l_1()
            .border_color(roles.line);
        if before > 0 {
            // Jira doesn't count the row with headers.
            let mut first = grid.areas.iter().filter(|area| area.rows.start == 0);
            let headers = usize::from(first.all(|area| area.header));
            for row in 0..grid.rows {
                let number = (row >= headers).then(|| (row + 1 - headers).to_string());
                let number = cell(true, cx)
                    .px_1()
                    .text_xs()
                    .text_center()
                    .text_color(roles.text_muted)
                    .children(number);
                table = table.child(put(number, 0, before, row, 1));
            }
        }
        let around: Vec<u64> = self.around().iter().map(|node| node.key()).collect();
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
            let drawn = cell(area.header, cx)
                .relative()
                .child(place.absolute().inset_0())
                .child(blocks)
                .children(menu);
            let first = area.columns.start * PARTS + before;
            let columns = area.columns.len() * PARTS;
            let drawn = put(drawn, first, columns, area.rows.start, area.rows.len());
            table = table.child(
                drawn
                    .id(("cell", key))
                    .role(if area.header {
                        Role::ColumnHeader
                    } else {
                        Role::Cell
                    })
                    .test_support(),
            );
        }
        self.scroll_sideways(node.key, div().child(table))
            .into_any_element()
    }

    /// Everything for the row and column that the caret is in, as in Jira.
    fn cell_menu(&self, key: u64) -> impl IntoElement + use<> {
        let focus = self.focus.clone();
        let menu = Button::new(("cell-menu", key))
            .xsmall()
            .icon(IconName::ChevronDown)
            .tab_stop(false)
            .accessibility_label("Rows and columns")
            .hint("Rows and columns")
            .dropdown_menu(move |menu, _, _| {
                let add = |menu: PopupMenu, items: [(&'static str, TableAct); 4]| {
                    items.into_iter().fold(menu, |menu, (name, act)| {
                        menu.menu(name, Box::new(Do(Command::Table(act))))
                    })
                };
                let menu = add(menu.action_context(focus.clone()), ROWS).separator();
                let delete = Do(Command::Table(TableAct::DeleteTable));
                add(menu, COLUMNS)
                    .separator()
                    .menu("Delete table", Box::new(delete))
            });
        div()
            .absolute()
            .top(px(5.))
            .right_1()
            // The menu takes over how the header around it writes.
            .font_weight(FontWeight::NORMAL)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(menu)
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
