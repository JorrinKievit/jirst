//! The table of a database: an entry per row, with cells that someone can change in their place.

use std::{cell::Cell as Shared, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, Context, Empty, Entity, FontWeight, IntoElement, Pixels, Point,
    ScrollStrategy, SharedString, Stateful, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, FocusableExt, Icon, Sizable, Size,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        table::{Column, ColumnFixed, DataTable, TableDelegate, TableEvent, TableState},
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::wiki::databases::{Field, Kind, On, Sort, View, can_sort};

use super::{
    DatabaseView, Section,
    cell::{Drawn, icon},
    entry::{Editor, can_write},
    sums,
};
use crate::{
    theme::ActiveRoles,
    ui::{self, name},
};

pub const ROW: Pixels = px(36.);
const NARROWEST: Pixels = px(64.);
/// What "Wider" and "Narrower" do at once.
const STEP: f32 = 40.;
/// These stay in view: the numbers, and the field that says what the entry is.
pub const FIXED: usize = 2;

/// What someone wants to do with a column.
#[derive(Clone, Copy)]
enum Place {
    First,
    Left,
    Right,
    Last,
}

/// Everything the kit's table asks for.
pub struct Rows {
    pub owner: WeakEntity<DatabaseView>,
    pub data: Drawn,
    pub view: Rc<View>,
    /// Someone may change entries here, so a field that can't be written looks different.
    pub may_change: bool,
    /// The cell that is being changed, by entry and field.
    pub editing: Option<(String, String, Editor)>,
    /// The entry in the panel.
    pub open: Option<String>,
    /// The row and column that the keyboard is at.
    pub chosen: Option<(usize, usize)>,
    /// The entry that someone chose is gone, and this one took its place. Enter does nothing until
    /// someone goes to a cell, or it would change an entry that nobody chose.
    pub is_other: bool,
    /// Where that cell was drawn.
    pub chosen_at: Rc<Shared<Bounds<Pixels>>>,
}

fn usual_width(field: &Field) -> f32 {
    match field.kind {
        Kind::Text | Kind::Summary | Kind::Pages | Kind::WorkItems => 240.,
        Kind::Checkbox => 110.,
        Kind::Number | Kind::Date => 140.,
        _ => 180.,
    }
}

fn width(view: &View, field: &Field) -> f32 {
    let chosen = view.widths.get(&field.id).copied();
    let width = chosen.unwrap_or_else(|| usual_width(field));
    width.max(f32::from(NARROWEST))
}

/// Has the view around the table do something, after what it is busy with.
fn later(
    owner: &WeakEntity<DatabaseView>,
    act: impl FnOnce(&mut DatabaseView, &mut Window, &mut Context<DatabaseView>) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let owner = owner.clone();
    window.defer(cx, move |window, cx| {
        let _ = owner.update(cx, |owner, cx| act(owner, window, cx));
    });
}

impl Rows {
    fn field(&self, column: usize) -> Option<&Field> {
        let field = self.data.shown.fields.get(column.checked_sub(1)?);
        field.map(|it| &**it)
    }

    fn sorted(&self, field: &str) -> Option<bool> {
        let mut sorts = self.view.sorts.iter();
        sorts.find(|it| it.on.id == field).map(|it| it.is_down)
    }

    /// Everything that dragging and clicking a header does, for who doesn't use a mouse.
    fn column_items(
        &self,
        column: usize,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let owner = self.owner.clone();
        let (at, last) = (column - 1, self.data.shown.fields.len().saturating_sub(1));
        let field = self.data.shown.fields[at].clone();
        let now = self.view.sums.get(&field.id).copied();
        let can_sort = can_sort(&field.kind);
        move |menu, window, cx| {
            type Act = fn(&mut DatabaseView, &Field, &mut Context<DatabaseView>);
            let line = |label: &'static str, can: bool, act: Act| {
                let (owner, field) = (owner.clone(), field.clone());
                let item = PopupMenuItem::new(label).disabled(!can);
                item.on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |owner, cx| act(owner, &field, cx));
                })
            };
            let (summing, of) = (owner.clone(), field.clone());
            let filter = {
                let (owner, field) = (owner.clone(), field.clone());
                PopupMenuItem::new("Filter on this field").on_click(move |_, window, cx| {
                    let field = field.clone();
                    later(
                        &owner,
                        move |it, window, cx| {
                            it.open_section(Section::Filters, window, cx);
                            it.add_rule(&field, window, cx);
                        },
                        window,
                        cx,
                    );
                })
            };
            let menu = menu
                .item(line("Sort up", can_sort, |it, field, cx| {
                    it.sort_only(field, false, cx)
                }))
                .item(line("Sort down", can_sort, |it, field, cx| {
                    it.sort_only(field, true, cx)
                }))
                .item(filter)
                .submenu("Calculate", window, cx, move |menu, _, _| {
                    sums::menu(menu, &summing, &of, now)
                })
                .separator()
                .item(line("Move to first", at > 0, |it, field, cx| {
                    it.put(field, Place::First, cx)
                }))
                .item(line("Move left", at > 0, |it, field, cx| {
                    it.put(field, Place::Left, cx)
                }))
                .item(line("Move right", at < last, |it, field, cx| {
                    it.put(field, Place::Right, cx)
                }))
                .item(line("Move to last", at < last, |it, field, cx| {
                    it.put(field, Place::Last, cx)
                }))
                .separator()
                .item(line("Wider", true, |it, field, cx| {
                    it.widen(field, STEP, cx)
                }))
                .item(line("Narrower", true, |it, field, cx| {
                    it.widen(field, -STEP, cx)
                }))
                .separator()
                .item(line("Hide field", last > 0, |it, field, cx| {
                    let id = field.id.clone();
                    it.change_view(|view| _ = view.hidden.insert(id), cx);
                }));
            match can_sort {
                true => menu,
                false => menu
                    .separator()
                    .label("Confluence doesn't give what is in this field, so it can't be sorted"),
            }
        }
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.data.shown.fields.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.data.shown.entries.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let Some(field) = self.field(column) else {
            let width = if self.view.without_numbers { 36. } else { 76. };
            return Column::new("numbers", "Entry")
                .width(px(width))
                .p_0()
                .fixed(ColumnFixed::Left)
                .resizable(false)
                .movable(false);
        };
        Column::new(field.id.clone(), field.name.clone())
            .p_0()
            .min_width(NARROWEST)
            .width(px(width(&self.view, field)))
            .when(column < FIXED, |it| it.fixed(ColumnFixed::Left))
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(field) = self.field(column) else {
            return Empty.into_any_element();
        };
        let (id, title) = (field.id.clone(), SharedString::from(field.name.clone()));
        let sort = self.sorted(&id);
        let can_sort = can_sort(&field.kind);
        let roles = cx.roles();
        let arrow = sort.map(|is_down| {
            let icon = match is_down {
                true => IconName::ArrowDown,
                false => IconName::ArrowUp,
            };
            Icon::new(icon).xsmall().text_color(roles.accent_text)
        });
        let label = match sort {
            Some(true) => format!("{title}, sorted down"),
            Some(false) => format!("{title}, sorted up"),
            None if can_sort => format!("Sort by {title}"),
            None => title.to_string(),
        };
        let (owner, of) = (self.owner.clone(), field.clone());
        let head = h_flex()
            .id(SharedString::from(format!("sort-{id}")))
            .aria_label(label)
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_1()
            .pl_2()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                Icon::new(icon(&field.kind))
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(roles.text_muted),
            )
            .child(name("field", title.clone()))
            .children(arrow)
            .when(can_sort, |head| {
                head.on_click(move |click, _, cx| {
                    let more = click.modifiers().shift;
                    let _ = owner.update(cx, |it, cx| it.sort(&of, more, cx));
                })
            })
            .test_support();
        let menu = Button::new(SharedString::from(format!("column-{id}")))
            .ghost()
            .xsmall()
            .icon(IconName::ChevronDown)
            .tab_stop(false)
            .accessibility_label(format!("{title} field"))
            .dropdown_menu(self.column_items(column));
        h_flex()
            .size_full()
            .child(head)
            .child(div().flex_shrink_0().mr_1().child(menu))
            .into_any_element()
    }

    /// The view around it says why it is empty.
    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        Empty
    }

    fn move_column(
        &mut self,
        from: usize,
        to: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let (Some(from), to) = (from.checked_sub(1), to.saturating_sub(1)) else {
            return;
        };
        let move_it =
            move |it: &mut DatabaseView, _: &mut Window, cx: &mut Context<DatabaseView>| {
                it.move_field(from, to, cx);
            };
        later(&self.owner, move_it, window, cx);
    }

    fn render_tr(
        &mut self,
        row: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<gpui_kit::Div> {
        let entry = self.data.shown.entries.get(row);
        let is_open = entry.is_some_and(|it| self.open.as_ref() == Some(&it.id));
        let mark = is_open.then(|| {
            let mark = div().absolute().left_0().top_0().bottom_0().w(px(2.));
            mark.bg(cx.roles().accent_text)
        });
        div()
            .id(("row", row))
            .relative()
            .when(is_open, |it| it.bg(cx.roles().selected))
            .children(mark)
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(entry) = self.data.shown.entries.get(row).cloned() else {
            return Empty.into_any_element();
        };
        let is_chosen = self.chosen == Some((row, column));
        let chosen_at = self.chosen_at.clone();
        let owner = self.owner.clone();
        let roles = cx.roles();
        let Some(field) = self.field(column) else {
            let title = self.data.title(&entry);
            let id = entry.id.clone();
            let open = Button::new(("open-entry", row))
                .ghost()
                .xsmall()
                .icon(IconName::PanelRightOpen)
                .tab_stop(false)
                .tooltip("Open")
                .accessibility_label(format!("Open {title}"))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let id = id.clone();
                    later(
                        &owner,
                        move |it, window, cx| it.open_entry(&id, window, cx),
                        window,
                        cx,
                    );
                });
            let number = (!self.view.without_numbers).then(|| {
                let number = div().flex_1().min_w_0().text_right().text_xs();
                number
                    .text_color(roles.text_muted)
                    .child((row + 1).to_string())
            });
            return h_flex()
                .size_full()
                .px_1()
                .gap_1()
                .when(is_chosen, |it| {
                    it.on_prepaint(move |bounds, _, _| chosen_at.set(bounds))
                })
                .children(number)
                .child(open)
                .into_any_element();
        };
        if let Some((of, id, editor)) = &self.editing
            && *of == entry.id
            && *id == field.id
        {
            // Nothing in it is for the table.
            let cell = h_flex().id("editing").size_full().px_0p5().occlude();
            let cell = cell.child(editor.draw(field, false, window, cx));
            let cell = cell.on_click(|_, _, cx| cx.stop_propagation());
            return cell.test_support().into_any_element();
        }
        let is_stopped = {
            let key = (entry.id.clone(), field.id.clone());
            self.data.stopped.contains_key(&key)
        };
        let can = can_write(&field.kind);
        let id = format!("{row}-{column}");
        h_flex()
            .id("cell")
            .size_full()
            .min_w_0()
            .px_2()
            .gap_1()
            .text_sm()
            .when(self.may_change && can, |it| {
                it.hover(|it| it.bg(cx.roles().hover))
            })
            .when(self.may_change && !can, |it| {
                it.text_color(roles.text_muted)
            })
            .when(is_stopped, |it| {
                let icon = Icon::new(IconName::TriangleAlert).xsmall().flex_shrink_0();
                it.child(icon.text_color(roles.warning))
            })
            .child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .child(self.data.draw(&id, field, &entry, cx)),
            )
            .when(is_chosen, |it| {
                it.on_prepaint(move |bounds, _, _| chosen_at.set(bounds))
            })
            .on_click(move |_, window, cx| {
                // The table chooses the cell first.
                later(
                    &owner,
                    move |it, window, cx| it.press_cell(row, column, false, window, cx),
                    window,
                    cx,
                );
            })
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let entry = self.data.shown.entries.get(row)?;
        let Some(field) = self.field(column) else {
            return Some(format!("Entry {}, {}", row + 1, self.data.title(entry)).into());
        };
        let words = match self.data.words(field, entry) {
            text if text.is_empty() => "Empty".to_string(),
            text => text,
        };
        let key = (entry.id.clone(), field.id.clone());
        let more = match () {
            () if self.data.stopped.contains_key(&key) => ". Your change needs you",
            () if self.may_change && !can_write(&field.kind) => ". Only in the browser",
            () => "",
        };
        Some(format!("{}: {words}{more}", field.name).into())
    }
}

impl DatabaseView {
    pub(super) fn new_table(
        rows: Rows,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TableState<Rows>> {
        cx.new(|cx| {
            TableState::new(rows, window, cx)
                .cell_selectable(true)
                .row_header(false)
                .row_selectable(false)
                .col_selectable(false)
                .loop_selection(false)
        })
    }

    /// Gives the table what the view has now. The keyboard stays on its entry and field.
    pub(super) fn show_rows(&mut self, cx: &mut Context<Self>) {
        let (data, view) = (self.data.clone(), self.view.clone());
        let editing = self.editing.as_ref().filter(|it| !it.in_panel);
        let editing = editing.map(|it| (it.entry.clone(), it.field.id.clone(), it.editor.clone()));
        let (open, may_change) = (self.open_id().map(String::from), self.may.is_ok());
        let made = self.made.clone();
        let clears = self.table.update(cx, |table, cx| {
            let rows = table.delegate_mut();
            let was = rows.chosen.map(|(row, column)| {
                let entry = rows.data.shown.entries.get(row).map(|it| it.id.clone());
                (entry, rows.field(column).map(|it| it.id.clone()), column)
            });
            (rows.data, rows.view) = (data, view);
            (rows.editing, rows.open, rows.may_change) = (editing, open, may_change);
            let chosen = was.and_then(|(entry, field, column)| {
                let entry = entry?;
                let entry = made.get(&entry).cloned().unwrap_or(entry);
                let shown = &rows.data.shown;
                let last = shown.entries.len().checked_sub(1)?;
                // Without it, the one that took its place, so the keyboard doesn't start again.
                let row = shown.entries.iter().position(|it| it.id == entry);
                rows.is_other |= row.is_none();
                let row = row.unwrap_or(rows.chosen.map_or(0, |it| it.0).min(last));
                let at = shown
                    .fields
                    .iter()
                    .position(|it| Some(&it.id) == field.as_ref());
                Some((row, at.map_or(column.min(shown.fields.len()), |at| at + 1)))
            });
            rows.chosen = chosen;
            table.refresh(cx);
            cx.notify();
            match chosen {
                Some((row, column)) => table.set_selected_cell(row, column, cx),
                None if table.selected_cell().is_some() => {
                    table.clear_selection(cx);
                    return true;
                }
                None => {}
            }
            false
        });
        self.clears |= clears;
    }

    pub(super) fn on_table(
        &mut self,
        _: &Entity<TableState<Rows>>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TableEvent::SelectCell(row, column) => {
                let chosen = Some((*row, *column));
                self.table.update(cx, |table, cx| {
                    let rows = table.delegate_mut();
                    rows.is_other &= rows.chosen == chosen;
                    rows.chosen = chosen;
                    cx.notify();
                });
            }
            // Escape. The cell stays the chosen one while there is something else to close.
            TableEvent::ClearSelection => {
                if std::mem::take(&mut self.clears) {
                    return;
                }
                if let Some((row, column)) = self.table.read(cx).delegate().chosen {
                    self.table
                        .update(cx, |table, cx| table.set_selected_cell(row, column, cx));
                }
                if self.panel.is_some() {
                    return self.close_panel(window, cx);
                }
                let shell = self.data.ways.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.close_top(window, cx));
                });
            }
            TableEvent::ColumnWidthsChanged(widths) => {
                let fields = self.data.shown.fields.iter().zip(widths.iter().skip(1));
                let changed = fields.filter(|(field, now)| {
                    (width(&self.view, field) - f32::from(**now)).abs() > 0.5
                });
                let changed = changed.map(|(field, now)| (field.id.clone(), f32::from(*now)));
                let changed: Vec<_> = changed.collect();
                if !changed.is_empty() {
                    self.change_view(|view| view.widths.extend(changed), cx);
                }
            }
            TableEvent::RightClickedCell(row, column) => {
                let (row, column) = (*row, *column);
                self.table
                    .update(cx, |table, cx| table.set_selected_cell(row, column, cx));
                let at = window.mouse_position();
                self.open_menu_of(row, column, at, window, cx);
            }
            _ => {}
        }
    }

    /// Where to open something about the chosen cell.
    pub(super) fn spot(&self, cx: &App) -> Option<Point<Pixels>> {
        let rows = self.table.read(cx).delegate();
        let at = rows.chosen_at.get();
        (rows.chosen.is_some() && at.size.width > px(0.))
            .then(|| at.bottom_left() + point(px(0.), px(2.)))
    }

    pub(super) fn open_column_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.table.read(cx).delegate();
        let Some(((_, column), at)) = rows.chosen.zip(self.spot(cx)) else {
            return;
        };
        let Some(field) = rows.field(column) else {
            return;
        };
        let (label, items) = (format!("{} field", field.name), rows.column_items(column));
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            items(menu.accessibility_label(label), window, cx)
        });
        self.menu_at(at, menu, window, cx);
    }

    pub(super) fn go(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.set_selected_cell(row, column, cx);
            let scroll = &table.vertical_scroll_handle;
            scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            table.scroll_to_col(column, cx);
        });
    }

    // What someone does with the columns.

    /// The header was clicked: up, down, and back to how it was.
    fn sort(&mut self, field: &Field, more: bool, cx: &mut Context<Self>) {
        let on = On {
            id: field.id.clone(),
            name: field.name.clone(),
        };
        let act = |view: &mut View| {
            if !more {
                view.sorts.retain(|it| it.on.id == on.id);
            }
            let at = view.sorts.iter().position(|it| it.on.id == on.id);
            match at {
                Some(at) if view.sorts[at].is_down => _ = view.sorts.remove(at),
                Some(at) => view.sorts[at].is_down = true,
                None => view.sorts.push(Sort { on, is_down: false }),
            }
        };
        self.change_view(act, cx);
    }

    fn sort_only(&mut self, field: &Field, is_down: bool, cx: &mut Context<Self>) {
        let on = On {
            id: field.id.clone(),
            name: field.name.clone(),
        };
        self.change_view(|view| view.sorts = vec![Sort { on, is_down }], cx);
    }

    /// Puts a field that shows in the place of another one that shows.
    pub(super) fn move_field(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self
            .data
            .shown
            .fields
            .iter()
            .map(|it| it.id.clone())
            .collect();
        if from >= ids.len() || from == to {
            return;
        }
        let id = ids.remove(from);
        ids.insert(to.min(ids.len()), id);
        // Those that are hidden stay behind these, in the order that they had.
        let hidden = self.view.order.iter().filter(|it| !ids.contains(it));
        let hidden: Vec<_> = hidden.cloned().collect();
        ids.extend(hidden);
        self.change_view(|view| view.order = ids, cx);
    }

    fn put(&mut self, field: &Field, place: Place, cx: &mut Context<Self>) {
        let fields = &self.data.shown.fields;
        let Some(at) = fields.iter().position(|it| it.id == field.id) else {
            return;
        };
        let to = match place {
            Place::First => 0,
            Place::Left => at.saturating_sub(1),
            Place::Right => at + 1,
            Place::Last => fields.len(),
        };
        self.move_field(at, to, cx);
    }

    fn widen(&mut self, field: &Field, by: f32, cx: &mut Context<Self>) {
        let to = (width(&self.view, field) + by).max(f32::from(NARROWEST));
        let id = field.id.clone();
        self.change_view(|view| _ = view.widths.insert(id, to), cx);
    }

    pub(super) fn draw_table(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::Focusable;
        let focus = self.table.focus_handle(cx);
        let has_ring = focus.is_focused(window)
            && window.last_input_was_keyboard()
            && self.table.read(cx).delegate().chosen.is_none();
        let table = DataTable::new(&self.table)
            .with_size(Size::Size(ROW))
            .accessibility_label(self.title.clone())
            .bordered(false)
            // Its own ring falls outside the table. The one below doesn't.
            .focus_ring(false);
        div()
            .id("database-table")
            .test_support()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(table))
            .child(self.sums_row(cx))
            .when(has_ring, |it| {
                let ring = div().absolute().inset_0().border_2();
                it.child(ring.border_color(cx.roles().accent_text))
            })
            .into_any_element()
    }
}

/// The same button for every toolbar line, with what it is about.
pub(super) fn tool(id: &'static str, icon: IconName, label: String, on: bool, cx: &App) -> Button {
    let button = Button::new(id).ghost().small().icon(icon).label(label);
    ui::chosen(button, on, cx)
}
