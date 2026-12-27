//! What can be done with a table: the menus of its cells, rows and columns, the bar below it, and
//! what those open.

use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc};

use gpui_kit::{
    Anchor, AnyElement, AvailableSpace, Bounds, Context, DismissEvent, Entity, Focusable,
    IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Role, Subscription, Window, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt, layer_priority},
    canvas,
    component::{
        Sizable, ThemeStyled, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants},
        checkbox::Checkbox,
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu},
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Align, Width},
    editor::{Act, Editor, Grid, Holder, HolderNode, NewBlock, Node, Refused, TableAct},
};

use super::{
    Command, Do, RichText, blocks::Inside, is_table, look, popup::Popup, table::NARROWEST,
    toolbar::swatch,
};
use crate::{
    message::Notification,
    panel::rich_text::{FULL, TEXT, WIDE, Widths},
    theme::{ActiveRoles, chosen_background, chosen_line, selection},
    ui::Hint,
};

/// Confluence's colours for a cell: the light ones, and one step darker.
const CELL_COLOURS: [[(&str, &str); 7]; 2] = [
    [
        ("Light blue", "#deebff"),
        ("Light teal", "#e6fcff"),
        ("Light green", "#e3fcef"),
        ("Light yellow", "#fffae6"),
        ("Light red", "#ffebe6"),
        ("Light purple", "#eae6ff"),
        ("Light grey", "#f4f5f7"),
    ],
    [
        ("Blue", "#b3d4ff"),
        ("Teal", "#b3f5ff"),
        ("Green", "#abf5d1"),
        ("Yellow", "#fff0b3"),
        ("Red", "#ffbdad"),
        ("Purple", "#c0b6f2"),
        ("Grey", "#b3bac5"),
    ],
];

/// Where a colour is: first "No colour", then the ones of [`CELL_COLOURS`].
fn place_of(hex: Option<&str>) -> usize {
    let all = CELL_COLOURS.as_flattened();
    all.iter()
        .position(|(_, it)| Some(*it) == hex)
        .map_or(0, |at| at + 1)
}

/// Where a key goes from a colour, with "No colour" in front of the first row.
fn next_colour(from: usize, key: &str) -> Option<usize> {
    let row = CELL_COLOURS[0].len();
    let last = CELL_COLOURS.as_flattened().len();
    Some(match key {
        "left" => from.saturating_sub(1),
        "right" => (from + 1).min(last),
        "up" if from > row => from - row,
        "down" if from == 0 => row + 1,
        "down" if from <= row => from + row,
        "up" | "down" => from,
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

/// The widest that Confluence makes a table or a column.
const WIDEST: f32 = 1800.;
/// How many rows and columns the squares for a new table show.
const SQUARES: u16 = 10;

/// The menu of a row, a column or the table, at the mouse.
pub struct LinesMenu {
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
    /// The corner of the menu that is there.
    corner: Anchor,
    _closed: Subscription,
}

/// What is on for the table with the caret.
#[derive(Clone, Copy)]
pub(super) struct State {
    header_row: bool,
    header_column: bool,
    numbered: bool,
    fixed: bool,
    align: Align,
    /// `None` when it has a width in pixels.
    width: Option<Width>,
    is_page: bool,
    /// It is a block of the page itself, which is what can have a width.
    is_outside: bool,
}

type Items = [(&'static str, TableAct)];

fn add(menu: PopupMenu, items: &Items) -> PopupMenu {
    items.iter().fold(menu, |menu, (name, act)| {
        menu.menu(*name, Box::new(Do(Command::Table(*act))))
    })
}

pub(super) fn of_rows(menu: PopupMenu, state: State, count: usize) -> PopupMenu {
    let menu = add(
        menu,
        &[
            ("Insert row above", TableAct::RowAbove),
            ("Insert row below", TableAct::RowBelow),
            ("Copy row", TableAct::CopyRow),
            ("Move row up", TableAct::RowUp),
            ("Move row down", TableAct::RowDown),
        ],
    );
    let header = Do(Command::Table(TableAct::HeaderRow));
    let menu = menu
        .separator()
        .menu_with_check("Header row", state.header_row, Box::new(header))
        .menu("Cell colour…", Box::new(Do(Command::CellColour)))
        .separator();
    menu.menu(
        delete_name("row", count),
        Box::new(Do(Command::Table(TableAct::DeleteRow))),
    )
}

pub(super) fn of_columns(menu: PopupMenu, state: State, count: usize) -> PopupMenu {
    let menu = add(
        menu,
        &[
            ("Insert column left", TableAct::ColumnLeft),
            ("Insert column right", TableAct::ColumnRight),
            ("Copy column", TableAct::CopyColumn),
            ("Move column left", TableAct::ColumnBack),
            ("Move column right", TableAct::ColumnOn),
        ],
    );
    let menu = add(
        menu.separator(),
        &[
            ("Sort A to Z", TableAct::Sort { descending: false }),
            ("Sort Z to A", TableAct::Sort { descending: true }),
        ],
    );
    let header = Do(Command::Table(TableAct::HeaderColumn));
    let menu = menu
        .separator()
        .menu_with_check("Header column", state.header_column, Box::new(header))
        .menu("Cell colour…", Box::new(Do(Command::CellColour)))
        .when(state.is_page, |menu| {
            menu.menu("Column width…", Box::new(Do(Command::ColumnWidth)))
                .menu("Equal column widths", Box::new(Do(Command::EqualColumns)))
        })
        .separator();
    menu.menu(
        delete_name("column", count),
        Box::new(Do(Command::Table(TableAct::DeleteColumn))),
    )
}

/// What the menu of a cell goes by.
#[derive(Clone, Copy)]
struct OfCell {
    state: Option<State>,
    is_merged: bool,
    /// Several cells are selected.
    has_cells: bool,
    rows: usize,
    columns: usize,
}

fn cell_items(
    menu: PopupMenu,
    of: OfCell,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let act = |act| Box::new(Do(Command::Table(act)));
    let [row, column] = of
        .state
        .map_or([false; 2], |it| [it.header_row, it.header_column]);
    let menu = menu
        .menu("Insert row above", act(TableAct::RowAbove))
        .menu("Insert row below", act(TableAct::RowBelow))
        .menu_with_check("Header row", row, act(TableAct::HeaderRow))
        .menu(delete_name("row", of.rows), act(TableAct::DeleteRow))
        .separator()
        .menu("Insert column left", act(TableAct::ColumnLeft))
        .menu("Insert column right", act(TableAct::ColumnRight))
        .menu_with_check("Header column", column, act(TableAct::HeaderColumn))
        .menu(
            delete_name("column", of.columns),
            act(TableAct::DeleteColumn),
        )
        .separator()
        .menu_with_disabled("Merge cells", act(TableAct::Merge), !of.has_cells)
        .menu_with_disabled("Split cell", act(TableAct::Split), !of.is_merged)
        .menu("Cell colour…", Box::new(Do(Command::CellColour)))
        .separator();
    let menu = match of.state {
        Some(state) => menu
            .submenu("Row", window, cx, move |menu, _, _| {
                of_rows(menu, state, of.rows)
            })
            .submenu("Column", window, cx, move |menu, _, _| {
                of_columns(menu, state, of.columns)
            })
            .submenu("Table", window, cx, move |menu, _, _| options(menu, state)),
        None => menu,
    };
    menu.separator()
        .menu("Delete table", act(TableAct::DeleteTable))
}

fn delete_name(what: &str, count: usize) -> String {
    match count {
        1 => format!("Delete {what}"),
        count => format!("Delete {count} {what}s"),
    }
}

/// About the whole table.
fn options(menu: PopupMenu, state: State) -> PopupMenu {
    let act = |act| Box::new(Do(Command::Table(act)));
    let align = |to| Box::new(Do(Command::TableAlign(to)));
    let width = |to| Box::new(Do(Command::TableWidth(to)));
    menu.menu_with_check("Header row", state.header_row, act(TableAct::HeaderRow))
        .menu_with_check(
            "Header column",
            state.header_column,
            act(TableAct::HeaderColumn),
        )
        .menu_with_check("Numbered rows", state.numbered, act(TableAct::Numbered))
        .when(state.is_page, |menu| {
            menu.separator()
                .menu_with_check(
                    "Keep column widths in a small window",
                    state.fixed,
                    act(TableAct::Fixed),
                )
                .menu("Equal column widths", Box::new(Do(Command::EqualColumns)))
        })
        .when(state.is_outside, |menu| {
            let is = |of| state.width == Some(of);
            menu.separator()
                .menu_with_check(
                    "Align left",
                    state.align != Align::Center,
                    align(Align::Start),
                )
                .menu_with_check(
                    "Align in the middle",
                    state.align == Align::Center,
                    align(Align::Center),
                )
                .separator()
                .menu_with_check(
                    "As wide as the text",
                    is(Width::Text),
                    width(Some(Width::Text)),
                )
                .menu_with_check("Wide", is(Width::Wide), width(Some(Width::Wide)))
                .menu_with_check("Full width", is(Width::Full), width(Some(Width::Full)))
                .menu_with_check("Another width…", state.width.is_none(), width(None))
        })
}

/// Why nothing happened, in words.
fn why(refused: Refused) -> &'static str {
    match refused {
        Refused::Edge => "It is at the edge of the table already.",
        Refused::MergedCells => "A merged cell is in the way. Split it first.",
        Refused::Nothing => "Put the caret in a table first.",
        _ => "That can't be done here.",
    }
}

impl RichText {
    pub(super) fn say_why(&self, refused: Refused, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::warning(why(refused)), cx);
    }

    pub(super) fn is_in_table(&self) -> bool {
        self.table_here().is_some()
    }

    pub(super) fn say_no_table_here(&self, window: &mut Window, cx: &mut Context<Self>) {
        let why = "A table can't be in a cell of another table.";
        window.push_notification(Notification::warning(why), cx);
    }

    /// The innermost table that the caret is in.
    fn table_here(&self) -> Option<Arc<HolderNode>> {
        let around = self.around();
        let table = around.into_iter().rev().find(|it| is_table(it))?;
        match table {
            Node::Holder(it) => Some(it.clone()),
            _ => None,
        }
    }

    fn table_state(&self, node: &HolderNode) -> State {
        let grid = Grid::of(node);
        let look = node.look();
        let of_size = |size: f32| {
            let all = [
                (TEXT, Width::Text),
                (WIDE, Width::Wide),
                (FULL, Width::Full),
            ];
            let found = all.into_iter().find(|(it, _)| f32::from(*it) == size);
            found.map(|(_, width)| width)
        };
        State {
            header_row: grid.is_header_row(0),
            header_column: grid.is_header_column(0),
            numbered: node.is_numbered(),
            fixed: node.has_fixed_widths(),
            align: look.align,
            width: look.size.map_or(Some(look.width), of_size),
            is_page: self.about.page,
            is_outside: self.inside_of(node.key).width.is_some(),
        }
    }

    /// Where a table is: a block of the page itself knows its width.
    fn inside_of(&self, table: u64) -> Inside {
        let node = self.listed.iter().find(|it| it.key() == table);
        let node = node.filter(|_| self.about.page);
        let widths = Widths::new(self.room.get(), Default::default());
        Inside {
            width: node.map(|node| look::width(node, widths)),
            ..Inside::default()
        }
    }

    /// Everything for the row and column that the caret is in, as in Jira.
    pub(super) fn cell_menu(&self, key: u64) -> impl IntoElement + use<> {
        let focus = self.focus.clone();
        let of = self.of_cell(key);
        let menu = Button::new(("cell-menu", key))
            .xsmall()
            .icon(IconName::ChevronDown)
            .tab_stop(false)
            .accessibility_label("Rows and columns")
            .hint("Rows and columns")
            .dropdown_menu(move |menu, window, cx| {
                cell_items(menu.action_context(focus.clone()), of, window, cx)
            });
        div()
            .absolute()
            .top(px(5.))
            .right_1()
            // The menu takes over how the header around it writes.
            .font_weight(gpui_kit::FontWeight::NORMAL)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(menu)
    }

    fn of_cell(&self, key: u64) -> OfCell {
        OfCell {
            state: self.table_here().map(|it| self.table_state(&it)),
            is_merged: self.is_merged(key),
            has_cells: self.cells.is_some(),
            rows: self.lines_state(true).map_or(1, |it| it.1),
            columns: self.lines_state(false).map_or(1, |it| it.1),
        }
    }

    /// The menu of the cell from the keyboard. Selected cells stay selected.
    pub(super) fn open_cell_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let around = self.around();
        let cell = around.iter().rev().find_map(|node| match node {
            Node::Holder(it) if matches!(it.kind, Holder::Cell { .. }) => Some(it.key),
            _ => None,
        });
        let head = self.editor.selection().head;
        let caret = self.caret_bounds(head, false).or(self.last_caret);
        let (Some(cell), Some(caret)) = (cell, caret) else {
            return self.say_why(Refused::Nothing, window, cx);
        };
        let of = self.of_cell(cell);
        self.is_typing = false;
        let at = (caret.bottom_left(), Anchor::TopLeft);
        self.open_menu(at, window, cx, move |menu, window, cx| {
            cell_items(menu, of, window, cx)
        });
    }

    fn is_merged(&self, cell: u64) -> bool {
        let is = |node: &&Node| match node {
            Node::Holder(it) => match it.kind {
                Holder::Cell { columns, rows, .. } => columns > 1 || rows > 1,
                _ => false,
            },
            _ => false,
        };
        self.around()
            .into_iter()
            .find(|it| it.key() == cell)
            .is_some_and(|it| is(&it))
    }

    /// For the menu of the selected rows or columns, with how many there are.
    pub(super) fn lines_state(&self, is_row: bool) -> Option<(State, usize)> {
        let table = self.table_here()?;
        let state = self.table_state(&table);
        let (_, rows, columns) = self.editor.selected_lines()?;
        Some((state, if is_row { rows.len() } else { columns.len() }))
    }

    /// Opens a menu of the table, with that corner at a point. The handles and the bar stay while it is open.
    pub(super) fn open_menu(
        &mut self,
        (at, corner): (Point<Pixels>, Anchor),
        window: &mut Window,
        cx: &mut Context<Self>,
        items: impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) {
        let focus = self.focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            items(menu.action_context(focus), window, cx)
        });
        let closed = cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
            if this.menu.as_ref().is_none_or(|it| it.menu != *menu) {
                return;
            }
            this.menu = None;
            // What it opened keeps the keyboard.
            let focus = menu.focus_handle(cx);
            if window.focused(cx).is_none() || focus.contains_focused(window, cx) {
                this.focus.focus(window, cx);
            }
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.menu = Some(LinesMenu {
            menu,
            at,
            corner,
            _closed: closed,
        });
        cx.notify();
    }

    pub(super) fn draw_lines_menu(&self) -> Option<impl IntoElement + use<>> {
        let LinesMenu {
            menu, at, corner, ..
        } = self.menu.as_ref()?;
        let away = if *corner == Anchor::TopLeft { 4. } else { -4. };
        let menu = anchored()
            .position(*at + point(px(0.), px(away)))
            .anchor(*corner)
            .snap_to_window_with_margin(px(8.))
            .child(menu.clone());
        Some(deferred(menu).with_priority(layer_priority(POPUP_PRIORITY) + 1))
    }

    /// Below the table that the caret is in, or as low as can be seen of it. Not while someone
    /// types, because it stands on the line below.
    pub(super) fn table_bar(
        &self,
        node: &HolderNode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.table_state(node);
        // Next to its button and not over the others, on the side with the most room.
        let place = Rc::new(Cell::new(Bounds::default()));
        let drawn = place.clone();
        let options = Button::new("table-options")
            .ghost()
            .small()
            .label("Table options")
            .dropdown_caret(true)
            .tab_stop(false)
            .on_click(cx.listener(move |this, _, window, cx| {
                let button: Bounds<Pixels> = place.get();
                let at = match button.center().y > window.viewport_size().height / 2. {
                    true => (button.origin, Anchor::BottomLeft),
                    false => (button.bottom_left(), Anchor::TopLeft),
                };
                this.open_menu(at, window, cx, move |menu, _, _| options(menu, state));
            }));
        let options = div().relative().child(options).child(
            canvas(move |it, _, _| drawn.set(it), |_, (), _, _| ())
                .absolute()
                .inset_0(),
        );
        let press =
            |button: Button, command: Command, cx: &mut Context<Self>| {
                button.ghost().small().tab_stop(false).on_click(
                    cx.listener(move |this, _, window, cx| this.press(&command, window, cx)),
                )
            };
        let colour = Button::new("cell-colour")
            .icon(IconName::Palette)
            .label("Cell colour");
        let chart = Button::new("make-chart")
            .icon(IconName::ChartColumn)
            .label("Make a chart");
        let delete = Button::new("delete-table")
            .icon(IconName::Trash)
            .accessibility_label("Delete table")
            .tooltip("Delete table");
        let delete = press(delete, Command::Table(TableAct::DeleteTable), cx);
        let bar = h_flex()
            .id("table-bar")
            .role(Role::Toolbar)
            .aria_label("Table")
            .occlude()
            .popover_style(cx)
            .p_1()
            .gap_0p5()
            .text_color(cx.roles().text)
            // The keyboard stays in the text, or the bar would be gone before the button is up.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(options)
            .child(press(colour, Command::CellColour, cx))
            .child(press(chart, Command::MakeChart, cx))
            .child(delete)
            .test_support()
            .into_any_element();
        canvas(
            move |table, window, cx| {
                const AWAY: Pixels = px(6.);
                let mut bar = bar;
                let view = window.content_mask().bounds;
                let size = bar.layout_as_root(AvailableSpace::min_size(), window, cx);
                let seen = table.intersect(&view);
                let top = (table.bottom() + AWAY).min(view.bottom() - size.height - AWAY);
                // Not over what stands above the text, and not over the first row.
                if top < view.top() || top < table.top() + size.height {
                    return;
                }
                let left = seen.center().x - size.width / 2.;
                let most = (view.right() - size.width).max(view.left());
                let at = point(left.clamp(view.left(), most), top);
                window.defer_draw(bar, at, 0, None);
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0()
    }

    // The commands.

    /// Does something with the table, or says why it can't be done.
    pub(super) fn table_act(&mut self, act: TableAct, window: &mut Window, cx: &mut Context<Self>) {
        if self.about.plain {
            return;
        }
        if self.editor.removes_table(act)
            && let Some(table) = self.table_here()
        {
            let charts = self.editor.charts_of(table.key).len();
            if charts > 0 {
                let delete = move |it: &mut Editor, with_charts| match with_charts {
                    true => it.remove_table_and_charts(act),
                    false => it.table_act(act),
                };
                let (title, button) = ("Delete the table?", "Delete table");
                return self.ask_about_charts(title, button, charts, delete, window, cx);
            }
        }
        self.is_typing = false;
        let mut done = Ok(());
        self.change(window, cx, |editor| done = editor.table_act(act));
        match (done, act) {
            (Ok(()), _) => {}
            (Err(Refused::Nothing), TableAct::Merge) if self.table_here().is_some() => {
                let words = "Select the cells that should become one first.";
                window.push_notification(Notification::warning(words), cx);
            }
            (Err(Refused::Nothing), TableAct::Split) if self.table_here().is_some() => {
                let words = "This cell isn't a merged one.";
                window.push_notification(Notification::warning(words), cx);
            }
            (Err(why), _) => self.say_why(why, window, cx),
        }
    }

    /// The charts of a table have nothing to draw without it.
    /// `delete` gets whether they go too.
    pub(super) fn ask_about_charts(
        &mut self,
        title: &'static str,
        button: &'static str,
        charts: usize,
        delete: impl Fn(&mut Editor, bool) -> Result<(), Refused> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        let too = Rc::new(Cell::new(true));
        let delete = Rc::new(delete);
        let words = match charts {
            1 => "Delete its chart too".into(),
            count => format!("Delete its {count} charts too"),
        };
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (view, with_charts, delete) = (view.clone(), too.clone(), delete.clone());
            let buttons = DialogButtonProps::default()
                .ok_text(button)
                .ok_variant(ButtonVariant::Danger);
            let check = Checkbox::new("charts-too")
                .label(words.clone())
                .checked(too.get())
                .on_change({
                    let too = too.clone();
                    move |is_on, window, _| {
                        too.set(*is_on);
                        window.refresh();
                    }
                });
            dialog
                .bg(cx.roles().menu)
                .entrance(DialogEntrance::None)
                .title(title)
                .description(
                    v_flex()
                        .gap_3()
                        .child("A chart without its table has nothing to show.")
                        .child(check),
                )
                .button_props(buttons)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let (view, with_charts) = (view.clone(), with_charts.get());
                    let delete = delete.clone();
                    // After the dialog gave the keyboard back.
                    window.defer(cx, move |window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.focus.focus(window, cx);
                            let done = this.change_page(window, cx, |it| delete(it, with_charts));
                            if let Err(why) = done {
                                this.say_why(why, window, cx);
                            }
                        });
                    });
                    true
                })
        });
    }

    /// The width of the table with the caret and its columns, when it is on a page.
    fn widths_here(&self) -> Option<(Arc<HolderNode>, Inside, Vec<f32>)> {
        let node = self.table_here().filter(|_| self.about.page)?;
        let inside = self.inside_of(node.key);
        let (widths, _) = self.columns_of(&node, inside);
        Some((node, inside, widths))
    }

    /// The columns that are selected.
    fn columns_here(&self) -> Range<usize> {
        let lines = self.editor.selected_lines();
        lines.map_or(0..0, |(_, _, columns)| columns)
    }

    pub(super) fn equal_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((node, _, mut widths)) = self.widths_here() else {
            return self.say_why(Refused::NotAllowed, window, cx);
        };
        let selected = self.columns_here();
        // With the caret in one cell it is about all of them.
        let all = match selected.len() {
            0 | 1 => 0..widths.len(),
            _ => selected,
        };
        let each = widths[all.clone()].iter().sum::<f32>() / all.len().max(1) as f32;
        widths[all].fill(each);
        self.change(window, cx, |editor| {
            _ = editor.set_widths(node.key, &widths)
        });
    }

    pub(super) fn align_table(
        &mut self,
        align: Align,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((node, Inside { width: Some(_), .. }, _)) = self.widths_here() else {
            return self.say_why(Refused::NotAllowed, window, cx);
        };
        self.change(window, cx, |editor| {
            _ = editor.set_table_align(node.key, align)
        });
    }

    /// One of the widths of the page, or a number that someone types.
    pub(super) fn widen_table(
        &mut self,
        to: Option<Width>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((node, Inside { width: Some(_), .. }, widths)) = self.widths_here() else {
            return self.say_why(Refused::NotAllowed, window, cx);
        };
        let Some(to) = to else {
            let whole = widths.iter().sum::<f32>() + super::table::before(&node);
            return self.ask_width(true, node.look().size.unwrap_or(whole), window, cx);
        };
        let whole = f32::from(match to {
            Width::Text => TEXT,
            Width::Wide => WIDE,
            Width::Full => FULL,
        });
        self.give_whole(&node, &widths, to, whole, window, cx);
    }

    /// The columns keep their share.
    fn give_whole(
        &mut self,
        node: &HolderNode,
        widths: &[f32],
        to: Width,
        whole: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let room = whole - super::table::before(node);
        let share = room / widths.iter().sum::<f32>().max(1.);
        let widths: Vec<_> = widths.iter().map(|it| it * share).collect();
        // The text can have another width on another page, so one as wide as that says so.
        let size = (to == Width::Text && whole != f32::from(TEXT)).then_some(whole);
        self.change(window, cx, |editor| {
            _ = editor.size_table(node.key, &widths, to, size);
        });
    }

    pub(super) fn ask_column_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, _, widths)) = self.widths_here() else {
            return self.say_why(Refused::NotAllowed, window, cx);
        };
        let first = self.columns_here().start;
        let now = widths.get(first).copied().unwrap_or_default();
        self.ask_width(false, now, window, cx);
    }

    fn ask_width(&mut self, of_table: bool, now: f32, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(now.round().to_string()));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_width(window, cx),
            InputEvent::Change => {
                if let Some(Popup::Width { is_wrong, .. }) = &mut this.popup {
                    *is_wrong = false;
                    cx.notify();
                }
            }
            _ => {}
        });
        self.is_typing = false;
        self.popup = Some(Popup::Width {
            input,
            of_table,
            is_wrong: false,
            at: self.editor.selection().head,
            _enter: enter,
        });
        cx.notify();
    }

    /// The least and most pixels that the width in the popup can be.
    fn limits(&self, of_table: bool) -> (f32, f32) {
        let columns = self.table_here().map_or(1, |it| Grid::of(&it).columns);
        match of_table {
            true => ((columns as f32 * NARROWEST).min(WIDEST), WIDEST),
            false => (NARROWEST, WIDEST),
        }
    }

    fn finish_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::Width {
            input, of_table, ..
        }) = &self.popup
        else {
            return;
        };
        let of_table = *of_table;
        let typed = input.read(cx).value();
        let typed = typed.trim().trim_end_matches("px").trim();
        let (least, most) = self.limits(of_table);
        let wanted = typed.parse::<f32>().ok();
        let Some(wanted) = wanted.filter(|it| (least..=most).contains(it)) else {
            if let Some(Popup::Width { is_wrong, .. }) = &mut self.popup {
                *is_wrong = true;
            }
            return cx.notify();
        };
        let Some((node, inside, mut widths)) = self.widths_here() else {
            return self.close_popup(window, cx);
        };
        self.focus.focus(window, cx);
        if of_table {
            return self.give_whole(&node, &widths, Width::Text, wanted, window, cx);
        }
        let columns = self.columns_here();
        let before: f32 = widths.iter().sum();
        for column in columns.clone() {
            if let Some(width) = widths.get_mut(column) {
                *width = wanted;
            }
        }
        let after: f32 = widths.iter().sum();
        if inside.width.is_some() {
            // The table grows or shrinks with its column, or the others would change.
            let whole = (after + super::table::before(&node)).min(WIDEST);
            return self.change(window, cx, |editor| {
                _ = editor.size_table(node.key, &widths, Width::Text, Some(whole));
            });
        }
        // Inside something else the table keeps its width, so the others make up for it.
        let others = after - wanted * columns.len() as f32;
        let share = ((before - wanted * columns.len() as f32) / others.max(1.)).max(0.);
        for (at, width) in widths.iter_mut().enumerate() {
            if !columns.contains(&at) {
                *width = (*width * share).max(NARROWEST);
            }
        }
        self.change(window, cx, |editor| {
            _ = editor.set_widths(node.key, &widths)
        });
    }

    pub(super) fn open_cell_colours(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table_here().is_none() {
            return self.say_why(Refused::Nothing, window, cx);
        }
        self.is_typing = false;
        let now = self.colour_here();
        let count = 1 + CELL_COLOURS.as_flattened().len();
        let places: Vec<_> = (0..count).map(|_| cx.focus_handle()).collect();
        places[place_of(now.as_deref())].focus(window, cx);
        self.popup = Some(Popup::CellColour {
            at: self.editor.selection().head,
            places,
        });
        cx.notify();
    }

    /// Of the cell that the caret is in.
    fn colour_here(&self) -> Option<String> {
        self.around().iter().rev().find_map(|node| match node {
            Node::Holder(it) if matches!(it.kind, Holder::Cell { .. }) => {
                Some(it.colour().map(str::to_lowercase))
            }
            _ => None,
        })?
    }

    /// Asks how many rows and columns a new table gets.
    pub(super) fn open_table_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::TableSize {
            at: self.editor.selection().head,
            rows: 3,
            columns: 3,
        });
        self.open_focus.focus(window, cx);
        cx.notify();
    }

    fn insert_table(
        &mut self,
        rows: u16,
        columns: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let table = NewBlock::Table { rows, columns };
        self.act(Act::InsertBlock(table), window, cx);
    }

    // What the popups show.

    pub(super) fn draw_cell_colours(
        &self,
        places: &[gpui_kit::FocusHandle],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = self.colour_here();
        // One stop for Tab: where the arrows are.
        let focused = places.iter().position(|it| it.is_focused(window));
        let here = focused.unwrap_or(place_of(now.as_deref()));
        let one = |name: &'static str, hex: Option<&'static str>, cx: &mut Context<Self>| {
            let back = hex.and_then(|hex| chosen_background(hex, cx));
            let at = place_of(hex);
            // The darker row has an edge in its own hue: made readable, some look like the light one.
            let edge = hex.filter(|_| at > CELL_COLOURS[0].len());
            let edge = edge.and_then(|hex| chosen_line(hex, cx));
            swatch(name, now.as_deref() == hex, back, cx)
                .track_focus(&places[at])
                .tab_stop(at == here)
                .when_some(edge, |it, edge| it.border_color(edge))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.press(&Command::Table(TableAct::Colour(hex)), window, cx);
                }))
                .test_support()
        };
        let none = one("No colour", None, cx);
        let rows = CELL_COLOURS.map(|row| {
            let row = row.map(|(name, hex)| one(name, Some(hex), cx));
            h_flex().gap_1().children(row)
        });
        let label = div().text_xs().text_color(cx.roles().text_muted);
        let all = places.to_vec();
        v_flex()
            .p_2()
            .gap_2()
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                let Some(to) = next_colour(here, &event.keystroke.key) else {
                    return;
                };
                cx.stop_propagation();
                all[to].focus(window, cx);
                cx.notify();
            }))
            .child(label.child("Colour of the cells"))
            .child(
                h_flex()
                    .items_start()
                    .gap_1()
                    .child(none)
                    .child(v_flex().gap_1().children(rows)),
            )
            .into_any_element()
    }

    pub(super) fn draw_width(
        &self,
        input: &Entity<InputState>,
        of_table: bool,
        is_wrong: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let label = match of_table {
            true => "Width of the table, in pixels",
            false => "Width of the column, in pixels",
        };
        let field = Input::new(input).aria_label(label);
        let focused = input.focus_handle(cx).is_focused(window);
        let field = match is_wrong {
            true => crate::ui::wrong(field, focused, cx).into_any_element(),
            false => field.into_any_element(),
        };
        let (least, most) = self.limits(of_table);
        let words = match is_wrong {
            true => format!("Must be {least} to {most}"),
            false => format!("From {least} to {most}"),
        };
        let said = match is_wrong {
            true => LiveRegion::new("wrong-width", words.clone()).into_any_element(),
            false => words.clone().into_any_element(),
        };
        // It stands there from the start, so nothing moves when the number is wrong.
        let note = div()
            .id("width-note")
            .aria_label(words)
            .text_xs()
            .text_color(if is_wrong {
                roles.danger
            } else {
                roles.text_muted
            })
            .child(said)
            .test_support();
        let save = Button::new("save-width")
            .primary()
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.finish_width(window, cx)));
        v_flex()
            .w(px(240.))
            .p_2()
            .gap_2()
            .child(div().text_xs().text_color(roles.text_muted).child(label))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(field))
                    .child(save),
            )
            .child(note)
            .into_any_element()
    }

    /// Squares to choose the size of a new table with the mouse or the arrows.
    pub(super) fn draw_table_size(
        &self,
        rows: u16,
        columns: u16,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let words = format!("{rows} rows, {columns} columns");
        let squares = (1..=SQUARES).map(|row| {
            let squares = (1..=SQUARES).map(|column| {
                let is_in = row <= rows && column <= columns;
                div()
                    .id(("square", usize::from(row * 100 + column)))
                    // Without gaps, so the mouse is always on one.
                    .p(px(1.5))
                    .child(
                        div()
                            .size_4()
                            .rounded(px(2.))
                            .border_1()
                            .border_color(if is_in {
                                roles.accent_text
                            } else {
                                roles.line_input
                            })
                            .when(is_in, |it| it.bg(selection(cx))),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        this.choose_size(row, column, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.insert_table(row, column, window, cx);
                    }))
                    .test_support()
            });
            h_flex().children(squares.collect::<Vec<_>>())
        });
        let squares: Vec<_> = squares.collect();
        v_flex()
            .id("table-size")
            .track_focus(&self.open_focus)
            .role(Role::SpinButton)
            .aria_label(format!("Size of the table: {words}"))
            .p_2()
            .gap_2()
            .cursor_pointer()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let (row, column) = match event.keystroke.key.as_str() {
                    "up" => (rows - 1, columns),
                    "down" => (rows + 1, columns),
                    "left" => (rows, columns - 1),
                    "right" => (rows, columns + 1),
                    "enter" => {
                        cx.stop_propagation();
                        return this.insert_table(rows, columns, window, cx);
                    }
                    _ => return,
                };
                cx.stop_propagation();
                this.choose_size(row, column, cx);
            }))
            .child(v_flex().children(squares))
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .text_color(roles.text_muted)
                    .child(words),
            )
            .test_support()
            .into_any_element()
    }

    fn choose_size(&mut self, row: u16, column: u16, cx: &mut Context<Self>) {
        if let Some(Popup::TableSize { rows, columns, .. }) = &mut self.popup {
            let to = (row.clamp(1, SQUARES), column.clamp(1, SQUARES));
            if (*rows, *columns) != to {
                (*rows, *columns) = to;
                cx.notify();
            }
        }
    }
}
