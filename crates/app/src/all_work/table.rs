//! Work items as a table: one row each, with cells that someone can change in their place. It
//! knows nothing about queries, so other screens with a list can use it.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    env,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Empty, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Pixels, Render, ScrollHandle, ScrollStrategy, SharedString, Stateful,
    Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ElementExt, FocusableExt, Icon, Sizable, Size,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        table::{Column, ColumnFixed, DataTable, TableDelegate, TableEvent, TableState},
        tooltip::Tooltip,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    board::CardColour,
    edits::is_new,
    format::{FormatRule, paint},
    forms::Purpose,
    model::{Reference, WorkItem},
    query::links,
    session::Session,
    store::{DbKey, Store},
};

use super::{
    cell,
    tree::{BOXES, Line, NewAt, Tree, WORK, Where},
};
use crate::{
    board::{
        BoardArea, End,
        card::{link_to, shown_key, summary},
        selection::{Selection, TOO_MANY},
    },
    edit::{ask, why},
    editor::clipboard,
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, Left, can_edit, value_of},
    panel::rich_text::Around,
    plan::Marks,
    releases::done,
    shell::{LocalCopy, Shell, thousands},
    shortcuts::{CloseRow, ColumnMenu, CopyRows, EditCell, OpenTreeRow, TREE, TickAll, TickRow},
    theme::{ActiveRoles, Fill, format_fill, inner_ring},
    ui::{card_colour, format_colour},
    window_tabs::{EnterInTab, InTab, opens::*},
};

/// Fields that nobody can change, so they don't react to the pointer.
const NEVER: [&str; 8] = [
    "issuekey",
    "created",
    "updated",
    "creator",
    "resolutiondate",
    "lastViewed",
    "votes",
    "workratio",
];

/// How many whole work items it keeps. The rest is read when it comes into view.
const KEPT: usize = 500;
/// Rows that are read before they come into view, above and below.
const AHEAD: usize = 40;
pub const ROW: Pixels = px(36.);
const NARROWEST: Pixels = px(48.);
/// What the kit keeps free after the last column.
const AFTER: f32 = 12.;
/// What "Wider" and "Narrower" do at once.
const STEP: f32 = 40.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkTableEvent {
    /// Someone wants to see this one.
    Opened(u64),
    /// The keyboard or a click went to another row.
    Moved(u64),
    /// Someone clicked a header. [`WorkTable::sorts`] has what they want.
    Sorted,
    /// Someone put the columns in another order, or took one away. [`WorkTable::fields`] has them.
    ColumnsChanged,
    /// [`WorkTable::widths`] has them.
    WidthsChanged,
    /// Another row is at the top.
    Scrolled,
    /// What is ticked changed.
    Ticked,
    // These only come from a table with children and groups.
    /// Someone opened or closed a row. The text is what
    /// [`closing`](jirst_core::rows::closing) gives for it.
    Toggled(String, bool),
    /// Someone wants to make a work item there.
    Create(NewAt),
    /// Someone dropped `items` on or next to `target`.
    Dropped {
        items: Vec<u64>,
        target: u64,
        place: Where,
        /// The work item that `target` is below on screen. Its parent can also be in another
        /// group, or not in the list.
        under: Option<u64>,
    },
    /// This one has to go to one end of its siblings.
    Ranked(u64, End),
}

/// The cell that is being changed.
pub(super) struct InCell {
    item: u64,
    /// A work item can be in several groups.
    group: Option<Rc<str>>,
    field: String,
    editor: Entity<FieldEditor>,
    _listening: Subscription,
}

struct Kept {
    item: Arc<WorkItem>,
    /// The number of [`Rows::version`] when it was read.
    version: u64,
}

/// What someone wants to do with the columns.
#[derive(Clone, Copy)]
enum Place {
    First,
    Left,
    Right,
    Last,
}

/// Everything the kit's table asks for.
pub(super) struct Rows {
    pub(super) table: WeakEntity<WorkTable>,
    pub(super) area: Entity<BoardArea>,
    pub(super) lines: Vec<Line>,
    /// Goes up when those are other ones.
    layout: u64,
    /// The work items in those, each once.
    pub(super) ids: Vec<u64>,
    /// `None` for a plain list.
    pub(super) tree: Option<Tree>,
    kept: HashMap<u64, Kept>,
    /// Goes up when the local copy changed. What was read before that is shown until it is read
    /// again.
    version: u64,
    visible: Range<usize>,
    fields: Vec<Reference>,
    widths: HashMap<String, f32>,
    /// How wide the table is on the screen.
    room: f32,
    /// By field, and whether it goes down. The first one counts most.
    sorts: Vec<(String, bool)>,
    /// Nobody clicked a header, so `sorts` is how the query itself does it.
    is_own_order: bool,
    /// Fields that can be sorted by.
    sortable: Vec<String>,
    /// Whether the columns can be put in another order, or why not.
    fixed: Option<SharedString>,
    pub(super) ticked: Selection,
    pub(super) editing: Option<InCell>,
    pub(super) is_old: bool,
    help: Rc<Help>,
    /// What a plan changed.
    pub(super) marks: Option<Rc<Marks>>,
    /// The rules that colour rows and cells.
    formats: Rc<[FormatRule]>,
    /// The row and column that the keyboard is at.
    pub(super) chosen: Option<(usize, usize)>,
    /// Where that cell was drawn.
    chosen_at: Rc<Cell<Bounds<Pixels>>>,
}

pub struct WorkTable {
    /// The plan that this is the table of. Changes go there.
    pub plan: Option<String>,
    name: SharedString,
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    pub(super) state: Entity<TableState<Rows>>,
    path: PathBuf,
    key: DbKey,
    copy: LocalCopy,
    /// What Jira said can be changed, by space and work type.
    forms: HashMap<(String, String), Rc<[FormField]>>,
    asking: Task<()>,
    reading: Task<()>,
    has_scrollbar: bool,
    _listening: Subscription,
}

impl EventEmitter<WorkTableEvent> for WorkTable {}

impl Focusable for WorkTable {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

/// How wide a column is before someone changes it.
fn usual_width(field: &str) -> f32 {
    match field {
        "summary" => 380.,
        WORK => 460.,
        "issuekey" => 110.,
        "issuetype" | "priority" | "created" | "updated" | "resolutiondate" | "duedate" => 130.,
        "description" | "parent" => 260.,
        _ => 160.,
    }
}

fn is_fixed(field: &str) -> bool {
    NEVER.contains(&field) || crate::plan::is_own(field)
}

/// The field that someone changes in a column.
fn edited(column: &Reference) -> &str {
    match &*column.id {
        WORK => "summary",
        id => id,
    }
}

impl Rows {
    /// The first column has the boxes.
    fn field(&self, column: usize) -> Option<&Reference> {
        self.fields.get(column.checked_sub(1)?)
    }

    fn item(&self, id: u64) -> Option<&Arc<WorkItem>> {
        Some(&self.kept.get(&id)?.item)
    }

    /// The width that someone chose for a column, or the usual one.
    fn own_width(&self, field: &str) -> f32 {
        let width = self.widths.get(field).copied();
        width.unwrap_or_else(|| usual_width(field))
    }

    /// How wide a column is on the screen. The one with the names gets what the others leave.
    fn width(&self, field: &str) -> f32 {
        let own = self.own_width(field).max(f32::from(NARROWEST));
        if field != WORK {
            return own;
        }
        let others = self.fields.iter().filter(|it| it.id != WORK);
        let others: f32 = others.map(|it| self.width(&it.id)).sum();
        own.max(self.room - BOXES - others - AFTER)
    }

    /// Whether it is wider than someone chose, to take the room that is left.
    fn fills(&self, field: &str) -> bool {
        self.width(field) > self.own_width(field).max(f32::from(NARROWEST))
    }

    /// The text of a cell, for a screen reader.
    fn words(&self, row: usize, column: usize, cx: &App) -> Option<String> {
        let field = self.field(column)?;
        let id = self.id_at(row);
        let area = self.area.read(cx);
        let facts = area.index().and_then(|index| index.item(id?));
        if field.id == WORK {
            return self.tree_words(row, facts);
        }
        let Some(id) = id else {
            return Some(String::new());
        };
        if let Some(text) = self.text_of_plan(id, &field.id) {
            return Some(text.into());
        }
        match self.item(id) {
            Some(item) if facts.is_some() => Some(cell::words(item, field, &self.help)),
            _ => match (&*field.id, facts) {
                ("issuekey", Some(facts)) => Some(shown_key(&facts.key).to_string()),
                ("summary", Some(facts)) => Some(summary(facts).to_string()),
                ("summary", None) => Some("This work item is gone".into()),
                _ => Some(String::new()),
            },
        }
    }

    /// The text of a cell that comes from the plan and not from a field.
    fn text_of_plan(&self, item: u64, column: &str) -> Option<SharedString> {
        self.marks.as_ref()?.text(item, column)
    }

    /// What a plan changed in a cell.
    fn mark(&self, row: usize, column: usize) -> Option<SharedString> {
        let (marks, field) = self.marks.as_ref().zip(self.field(column))?;
        let id = self.id_at(row)?;
        match &*field.id {
            WORK => marks.on_work(id),
            field => marks.on_cell(id, field),
        }
    }

    /// The colour that the rules give a row and one of its cells.
    fn colours(&self, row: usize, column: usize, cx: &App) -> [Option<CardColour>; 2] {
        if self.formats.is_empty() {
            return [None; 2];
        }
        let field = self.field(column).map_or("", |it| &*it.id);
        let area = self.area.read(cx);
        let item = self.id_at(row).zip(area.index());
        let item = item.and_then(|(id, index)| index.item(id));
        let Some((item, names)) = item.zip(area.names()) else {
            return [None; 2];
        };
        let today = Utc::now().with_timezone(&names.zone()).date_naive();
        let all = paint(&self.formats, &["", field], item, names, today);
        [all[0], all[1]]
    }

    /// What a screen reader says about those.
    fn colour_words(&self, row: usize, column: usize, cx: &App) -> Option<String> {
        let [whole, cell] = self.colours(row, column, cx);
        // Once is enough for a whole row.
        let is_work = self.field(column).is_some_and(|it| it.id == WORK);
        let whole = whole.filter(|_| is_work).map(|it| ("Row", it));
        let cell = cell.filter(|_| cell != self.colours(row, 0, cx)[0]);
        let cell = cell.map(|it| ("Cell", it));
        let all = whole.into_iter().chain(cell);
        let all = all.map(|(what, it)| format!("{what} colour: {}", card_colour(it, cx).0));
        let all: Vec<String> = all.collect();
        (!all.is_empty()).then(|| all.join(". "))
    }

    fn all_ticked(&self) -> bool {
        if self.ticked.ids().is_empty() {
            return false;
        }
        let ids = self.matching();
        !ids.is_empty() && ids.iter().all(|id| self.ticked.has(*id))
    }

    /// The work items without the ones that are only there for something below them.
    fn matching(&self) -> Vec<u64> {
        let muted = self.lines.iter().filter(|it| it.is_muted());
        let muted: HashSet<u64> = muted.filter_map(Line::item).collect();
        let ids = self.ids.iter().filter(|id| !muted.contains(id));
        ids.copied().collect()
    }

    fn sort(&self, field: &str) -> Option<bool> {
        let mut sorts = self.sorts.iter();
        sorts.find(|(it, _)| it == field).map(|(_, down)| *down)
    }

    /// How many columns at the start stay where they are.
    fn fixed_columns(&self) -> usize {
        usize::from(self.tree.is_some())
    }
}

/// Something that the kit's table asks its delegate to do with the table around it. That one can be
/// busy, so it waits.
pub(super) fn later(
    table: &WeakEntity<WorkTable>,
    act: impl FnOnce(&mut WorkTable, &mut Window, &mut Context<WorkTable>) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let table = table.clone();
    window.defer(cx, move |window, cx| {
        let _ = table.update(cx, |table, cx| act(table, window, cx));
    });
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.fields.len() + 1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.lines.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let Some(field) = self.field(column) else {
            return Column::new("ticked", "Selected")
                .width(px(BOXES))
                .p_0()
                .fixed(ColumnFixed::Left)
                .resizable(false)
                .movable(false)
                .selectable(false);
        };
        Column::new(field.id.clone(), field.name.clone())
            .p_0()
            .movable(self.fixed.is_none() && field.id != WORK)
            .min_width(NARROWEST)
            .width(px(self.width(&field.id)))
            // It stays in view, so every row says what it is about.
            .when(column == 1, |it| it.fixed(ColumnFixed::Left))
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let table = self.table.clone();
        let Some(field) = self.field(column) else {
            let (some, all) = (!self.ticked.ids().is_empty(), self.all_ticked());
            let count = thousands(self.matching().len() as u64);
            let label = match some {
                true => "Clear selection".to_string(),
                false => format!("Select all {count}"),
            };
            let tick = Checkbox::new("tick-all")
                .checked(all)
                .indeterminate(some && !all)
                .tab_stop(false)
                .tooltip(label.clone())
                .accessibility_label(label)
                .on_change(move |_, _, cx| {
                    let _ = table.update(cx, |table, cx| table.tick_all(cx));
                });
            // The kit leaves room for a header's own button on the right.
            let tick = h_flex().size_full().pl_2().justify_center().child(tick);
            return tick.into_any_element();
        };
        let (id, name) = (field.id.clone(), SharedString::from(field.name.clone()));
        let sort = self.sort(&id);
        let can_sort = self.sortable.contains(&id);
        let arrow = sort.map(|down| {
            let icon = if down {
                IconName::ArrowDown
            } else {
                IconName::ArrowUp
            };
            Icon::new(icon).xsmall().text_color(cx.roles().accent_text)
        });
        let label = match sort {
            Some(true) => format!("{name}, sorted down"),
            Some(false) => format!("{name}, sorted up"),
            None if can_sort => format!("Sort by {name}"),
            None => name.to_string(),
        };
        let (sorting, by) = (table.clone(), id.clone());
        let title = div()
            .id(SharedString::from(format!("sort-{id}")))
            .aria_label(label)
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap_1()
            .pl_2()
            .text_xs()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(crate::ui::name("column", name.clone()))
            .children(arrow)
            .when(can_sort, |title| {
                title.on_click(move |click, _, cx| {
                    let more = click.modifiers().shift;
                    let _ = sorting.update(cx, |table, cx| table.sort(&by, more, cx));
                })
            })
            .test_support();
        let menu = self.column_menu(column, id.clone(), name, cx);
        h_flex()
            .size_full()
            .group("column")
            .child(title)
            .child(menu)
            .into_any_element()
    }

    /// The line above the table says why it is empty.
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
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        if let (Some(from), Some(to)) = (from.checked_sub(1), to.checked_sub(1))
            && from < self.fields.len()
        {
            let first = self.fixed_columns();
            let field = self.fields.remove(from);
            self.fields
                .insert(to.clamp(first, self.fields.len()), field);
        }
    }

    fn render_tr(
        &mut self,
        row: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<gpui_kit::Div> {
        let is_ticked = self.id_at(row).is_some_and(|id| self.ticked.has(id));
        let line = div()
            .id(("row", row))
            .when(is_ticked, |it| it.bg(cx.roles().selected));
        let colour = self.colours(row, 0, cx)[0].map(|colour| {
            let fill = |fill| format_fill(format_colour(colour, cx), fill, cx);
            // The box keeps the background that says it is selected.
            let left = if is_ticked { px(BOXES) } else { px(0.) };
            let behind = div().absolute().inset_0().left(left);
            match is_ticked || self.is_target(row, cx) {
                true => behind.bg(fill(Fill::Selected)),
                false => behind
                    .bg(fill(Fill::Rest))
                    .group_hover("work-row", |it| it.bg(fill(Fill::Hover))),
            }
        });
        // Next to a rule with the colour of `selected`, that alone would say nothing.
        let mark = (is_ticked || self.is_target(row, cx)).then(|| {
            let mark = div().absolute().left_0().top_0().bottom_0().w(px(2.));
            mark.bg(cx.roles().accent_text)
        });
        let line = line.relative().children(colour).children(mark);
        self.draggable(row, line, cx)
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let is_work = self.field(column).is_some_and(|it| it.id == WORK);
        let Some(id) = self.id_at(row) else {
            return match is_work {
                true => self.head(row, cx),
                false => Empty.into_any_element(),
            };
        };
        let table = self.table.clone();
        let Some(field) = self.field(column) else {
            return self.tick(row, id, cx);
        };
        if let Some(editing) = &self.editing
            && editing.item == id
            && editing.group == self.group_at(row)
            && editing.field == edited(field)
        {
            // Nothing in it is for the table.
            let cell = h_flex().id("editing").size_full().px_0p5().occlude();
            let cell = cell.child(editing.editor.clone());
            let cell = cell.on_click(|_, _, cx| cx.stop_propagation());
            return cell.test_support().into_any_element();
        }
        let area = self.area.read(cx);
        let facts = area.index().and_then(|index| index.item(id));
        let of_plan = self.text_of_plan(id, &field.id);
        let content = match (self.item(id), facts) {
            _ if is_work => self.work_cell(row, cx),
            _ if of_plan.is_some() => {
                crate::ui::name("of-plan", of_plan.unwrap_or_default()).into_any_element()
            }
            // It was deleted, or moved to a space that isn't copied.
            (kept, None) => {
                let text = match &*field.id {
                    "issuekey" => kept.map(|it| it.key.clone()).unwrap_or_default(),
                    "summary" => "This work item is gone".into(),
                    _ => String::new(),
                };
                let text = div().truncate().child(text);
                text.text_color(cx.roles().text_muted).into_any_element()
            }
            (Some(item), Some(_)) => {
                let content = cell::draw(item, field, area.names(), &self.help, cx);
                let bar = (field.id == "status")
                    .then(|| self.progress(id, cx))
                    .flatten();
                match bar {
                    Some(bar) => h_flex()
                        .gap_2()
                        .child(content)
                        .child(bar)
                        .into_any_element(),
                    None => content,
                }
            }
            // For the few frames until it is read.
            (None, Some(facts)) => match &*field.id {
                "issuekey" => cell::key(&facts.key, cx),
                "summary" => div().truncate().child(summary(facts)).into_any_element(),
                _ => Empty.into_any_element(),
            },
        };
        let is_key = field.id == "issuekey";
        let is_muted = self.is_old || self.lines[row].is_muted();
        let chosen_at = self.chosen_at.clone();
        let is_chosen = self.chosen == Some((row, column));
        let [whole, colour] = self.colours(row, column, cx);
        let fill = |colour, fill| format_fill(format_colour(colour, cx), fill, cx);
        let is_selected = self.ticked.has(id) || self.is_target(row, cx);
        let mark = self.mark(row, column).zip(self.marks.as_ref());
        let mark = mark.map(|(text, marks)| (text, marks.corner(cx)));
        div()
            .id("cell")
            .when_some(mark, |it, (text, corner)| {
                it.relative()
                    .child(corner)
                    .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            })
            .flex()
            .items_center()
            .size_full()
            .min_w_0()
            .when(!is_work, |it| it.px_2())
            .text_sm()
            .when(!is_work && !is_fixed(&field.id), |it| {
                // On a colour, a slightly darker one is hard to see.
                it.hover(|it| match colour {
                    Some(_) => it.shadow(vec![inner_ring(cx.roles().line_input, 1.)]),
                    None => it.bg(cx.roles().hover),
                })
            })
            // Its own, and not that of the whole row.
            .when_some(
                colour.filter(|_| colour != whole),
                |it, colour| match is_selected {
                    true => it.bg(fill(colour, Fill::Selected)),
                    false => it
                        .bg(fill(colour, Fill::Rest))
                        .group_hover("work-row", |it| it.bg(fill(colour, Fill::Hover))),
                },
            )
            .when(is_muted, |it| it.text_color(cx.roles().text_muted))
            .map(|it| match is_work {
                true => it.child(content),
                false => it.child(div().min_w_0().max_w_full().child(content)),
            })
            .when(is_chosen, |it| {
                it.on_prepaint(move |bounds, _, _| chosen_at.set(bounds))
            })
            .on_open(move |click, window, cx| {
                if InTab::of(click.modifiers(), cx).is_some() {
                    let _ = table.update(cx, |_, cx| cx.emit(WorkTableEvent::Opened(id)));
                    return cx.stop_propagation();
                }
                if click.modifiers().shift {
                    let _ = table.update(cx, |table, cx| table.tick(id, true, cx));
                    return cx.stop_propagation();
                }
                // The table chooses the cell first.
                later(
                    &table,
                    move |table, window, cx| match is_key {
                        true => cx.emit(WorkTableEvent::Opened(id)),
                        false => table.edit(row, column, window, cx),
                    },
                    window,
                    cx,
                );
            })
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, cx: &App) -> Option<SharedString> {
        let words = self.words(row, column, cx)?;
        let mark = self.mark(row, column).map(String::from);
        let more = mark.into_iter().chain(self.colour_words(row, column, cx));
        Some(more.fold(words, |all, it| format!("{all}. {it}")).into())
    }

    fn visible_rows_changed(
        &mut self,
        visible: Range<usize>,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let is_other = self.visible.start != visible.start;
        self.visible = visible;
        let read = move |table: &mut WorkTable, _: &mut Window, cx: &mut Context<WorkTable>| {
            table.read(cx);
            if is_other {
                cx.emit(WorkTableEvent::Scrolled);
            }
        };
        later(&self.table, read, window, cx);
    }
}

impl Rows {
    /// A row that isn't a work item. A click anywhere on it opens or closes it.
    fn head(&self, row: usize, cx: &App) -> AnyElement {
        let table = self.table.clone();
        div()
            .id("head")
            .size_full()
            .text_sm()
            .child(self.work_cell(row, cx))
            .on_click(move |_, window, cx| {
                later(
                    &table,
                    move |table, _, cx| table.toggle(row, cx),
                    window,
                    cx,
                );
            })
            .into_any_element()
    }

    fn tick(&self, row: usize, id: u64, cx: &App) -> AnyElement {
        let table = self.table.clone();
        let area = self.area.read(cx);
        let key = area.index().and_then(|index| index.item(id));
        let key = key.map_or("".into(), |it| shown_key(&it.key));
        let tick = Checkbox::new(("tick", row))
            .checked(self.ticked.has(id))
            .tab_stop(false)
            .accessibility_label(format!("Select {key}"))
            .on_change(move |_, window, cx| {
                let up_to = window.modifiers().shift;
                let _ = table.update(cx, |table, cx| table.tick(id, up_to, cx));
            });
        h_flex()
            .size_full()
            .justify_center()
            .child(tick)
            .into_any_element()
    }

    fn column_menu(
        &self,
        column: usize,
        field: String,
        name: SharedString,
        _: &App,
    ) -> impl IntoElement {
        let items = self.column_items(column);
        let menu = Button::new(SharedString::from(format!("column-{field}")))
            .ghost()
            .xsmall()
            .icon(IconName::ChevronDown)
            .tab_stop(false)
            .accessibility_label(format!("{name} column"))
            .dropdown_menu(move |menu: PopupMenu, _, _| items(menu));
        div().flex_shrink_0().mr_1().child(menu)
    }

    /// Everything that dragging and clicking a header does, for who doesn't use a mouse.
    fn column_items(&self, column: usize) -> impl Fn(PopupMenu) -> PopupMenu + use<> {
        let table = self.table.clone();
        let (at, last) = (column - 1, self.fields.len() - 1);
        let first = self.fixed_columns();
        let field = self.fields[at].id.clone();
        let can_sort = self.sortable.contains(&field);
        let why_not = self.fixed.clone();
        let can_narrow = !self.fills(&field);
        move |menu| {
            let line =
                |label: &'static str,
                 can: bool,
                 act: fn(&mut WorkTable, &str, &mut Context<WorkTable>)| {
                    let (table, field) = (table.clone(), field.clone());
                    PopupMenuItem::new(label)
                        .disabled(!can)
                        .on_click(move |_, _, cx| {
                            let _ = table.update(cx, |table, cx| act(table, &field, cx));
                        })
                };
            let can = why_not.is_none() && at >= first;
            let (left, right) = (can && at > first, can && at < last);
            let menu = menu
                .item(line("Sort up", can_sort, |table, field, cx| {
                    table.sort_only(field, false, cx)
                }))
                .item(line("Sort down", can_sort, |table, field, cx| {
                    table.sort_only(field, true, cx)
                }))
                .separator()
                .item(line("Move to first", left, |table, field, cx| {
                    table.put(field, Place::First, cx)
                }))
                .item(line("Move left", left, |table, field, cx| {
                    table.put(field, Place::Left, cx)
                }))
                .item(line("Move right", right, |table, field, cx| {
                    table.put(field, Place::Right, cx)
                }))
                .item(line("Move to last", right, |table, field, cx| {
                    table.put(field, Place::Last, cx)
                }))
                .separator()
                .item(line("Wider", true, |table, field, cx| {
                    table.widen(field, STEP, cx)
                }))
                .item(line("Narrower", can_narrow, |table, field, cx| {
                    table.widen(field, -STEP, cx)
                }))
                .separator()
                .item(line("Hide column", can && last > 0, |table, field, cx| {
                    table.hide(field, cx)
                }));
            let why = why_not.clone();
            let no_sort = (!can_sort).then(|| "This column can't be sorted".into());
            match why.or(no_sort) {
                Some(why) => menu.separator().label(why),
                None => menu,
            }
        }
    }
}

impl WorkTable {
    /// `name` says to a screen reader what is in it.
    pub fn new(
        name: impl Into<SharedString>,
        shell: WeakEntity<Shell>,
        area: Entity<BoardArea>,
        copy: LocalCopy,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkTable {
        let rows = Rows {
            table: cx.weak_entity(),
            area: area.clone(),
            lines: Vec::new(),
            layout: 0,
            ids: Vec::new(),
            tree: None,
            kept: HashMap::new(),
            version: 0,
            visible: 0..0,
            fields: Vec::new(),
            widths: HashMap::new(),
            room: 0.,
            sorts: Vec::new(),
            is_own_order: true,
            sortable: Vec::new(),
            fixed: None,
            ticked: Selection::default(),
            editing: None,
            is_old: false,
            help: Rc::new(Help::for_texts(&copy)),
            marks: None,
            formats: Rc::new([]),
            chosen: None,
            chosen_at: Rc::default(),
        };
        let state = cx.new(|cx| {
            TableState::new(rows, window, cx)
                .cell_selectable(true)
                .row_header(false)
                .row_selectable(false)
                .col_selectable(false)
                .loop_selection(false)
        });
        let listening = cx.subscribe_in(&state, window, Self::on_event);
        WorkTable {
            plan: None,
            name: name.into(),
            shell,
            area,
            state,
            path: session.db_path.clone(),
            key: session.db_key.clone(),
            copy,
            forms: HashMap::new(),
            asking: Task::ready(()),
            reading: Task::ready(()),
            has_scrollbar: true,
            _listening: listening,
        }
    }

    pub(super) fn rows<'a>(&self, cx: &'a App) -> &'a Rows {
        self.state.read(cx).delegate()
    }

    /// Changes the rows without asking the kit to look at the columns again.
    pub(super) fn change<R>(&self, act: impl FnOnce(&mut Rows) -> R, cx: &mut Context<Self>) -> R {
        self.state.update(cx, |state, cx| {
            cx.notify();
            act(state.delegate_mut())
        })
    }

    /// The same when there are other rows or columns.
    fn change_all(&self, act: impl FnOnce(&mut Rows), cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            act(state.delegate_mut());
            state.refresh(cx);
            cx.notify();
        });
    }

    fn on_event(
        &mut self,
        _: &Entity<TableState<Rows>>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TableEvent::SelectCell(row, column) => {
                let was = self.rows(cx).chosen;
                self.change(|rows| rows.chosen = Some((*row, *column)), cx);
                if was.map(|it| it.0) != Some(*row)
                    && let Some(id) = self.current(cx)
                {
                    cx.emit(WorkTableEvent::Moved(id));
                }
            }
            // Escape. The cell stays the chosen one while there is something else to close.
            TableEvent::ClearSelection => {
                let Some((row, column)) = self.rows(cx).chosen else {
                    return;
                };
                self.state
                    .update(cx, |state, cx| state.set_selected_cell(row, column, cx));
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.close_top(window, cx));
                });
            }
            TableEvent::ColumnWidthsChanged(widths) => {
                let widths: Vec<f32> = widths.iter().skip(1).map(|it| f32::from(*it)).collect();
                let set = |rows: &mut Rows| {
                    // Not the room that "Work" only has for now. Narrower than that it can't be.
                    let changed = rows.fields.iter().zip(widths);
                    let changed = changed.filter(|(it, width)| {
                        let now = rows.width(&it.id);
                        *width > now || (*width < now && !rows.fills(&it.id))
                    });
                    let changed = changed.map(|(it, width)| (it.id.clone(), width));
                    let changed: Vec<_> = changed.collect();
                    rows.widths.extend(changed);
                };
                self.change_all(set, cx);
                cx.emit(WorkTableEvent::WidthsChanged);
            }
            TableEvent::MoveColumn(..) => cx.emit(WorkTableEvent::ColumnsChanged),
            TableEvent::RightClickedCell(row, column) => {
                let (row, column) = (*row, *column);
                self.state.update(cx, |state, cx| {
                    state.set_selected_cell(row, column.max(1), cx)
                });
                let id = self.rows(cx).id_at(row);
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        if let Some(id) = id {
                            shell.open_card_menu(id, window, cx);
                        }
                    });
                });
            }
            _ => {}
        }
    }

    /// Shows other work items, in this order. The cursor stays on its work item when that is one
    /// of them.
    pub fn show(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        self.show_lines(ids.into_iter().map(Line::flat).collect(), None, cx);
    }

    pub(super) fn show_lines(
        &mut self,
        lines: Vec<Line>,
        tree: Option<Tree>,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        // Someone can go on typing in a row that stays.
        let stays = |it: &InCell| lines.iter().any(|line| line.item() == Some(it.item));
        if !rows.editing.as_ref().is_some_and(stays) && !self.finish(cx) {
            // What it says can't be saved, and there is no row left to show it in.
            let gone = self.change(|rows| rows.editing.take(), cx);
            let wrong = gone.and_then(|it| it.editor.update(cx, |it, cx| it.end(cx)).err());
            if let Some(wrong) = wrong {
                let (shell, text) = (
                    self.shell.clone(),
                    format!("What you changed isn't saved. {wrong}"),
                );
                // The shell can be what shows these.
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| shell.say(text, cx));
                });
            }
        }
        let rows = self.rows(cx);
        let in_view = rows
            .chosen
            .is_some_and(|(row, _)| rows.visible.contains(&row));
        let current = self.current(cx);
        let is_tree = tree.is_some();
        let set = |rows: &mut Rows| {
            let group = rows.chosen.and_then(|(row, _)| rows.group_at(row));
            let mut here = HashSet::with_capacity(lines.len());
            let ids = lines.iter().filter_map(Line::item);
            rows.ids = ids.filter(|id| here.insert(*id)).collect();
            rows.ticked.keep(|id| here.contains(&id));
            let held = rows.tree.take().map(|it| it.held);
            (rows.lines, rows.tree) = (lines, tree);
            rows.layout += 1;
            // They stay in the hand. What they are over can be another row now.
            if let Some((tree, held)) = rows.tree.as_mut().zip(held) {
                tree.held = held;
            }
            let row = match current {
                Some(id) => rows.row_of(id, group.as_deref()),
                // On a group, which can be somewhere else now.
                None => rows
                    .chosen
                    .map(|it| it.0)
                    .filter(|it| *it < rows.lines.len()),
            };
            rows.chosen = rows.chosen.and_then(|(_, column)| Some((row?, column)));
        };
        self.change_all(set, cx);
        match self.rows(cx).chosen {
            Some((row, column)) => self.state.update(cx, |state, cx| {
                state.set_selected_cell(row, column, cx);
                if in_view {
                    let scroll = &state.vertical_scroll_handle;
                    let strategy = match is_tree {
                        // Opening a row doesn't move it.
                        true => ScrollStrategy::Nearest,
                        false => ScrollStrategy::Center,
                    };
                    scroll.scroll_to_item(row, strategy);
                }
            }),
            None if self.state.read(cx).selected_cell().is_some() => {
                self.state.update(cx, |state, cx| state.clear_selection(cx));
            }
            None => {}
        }
        cx.emit(WorkTableEvent::Ticked);
        self.read(cx);
        cx.notify();
    }

    /// The columns, and those of them that can be sorted by. `fixed` says why they can't be put in
    /// another order.
    pub fn set_columns(
        &mut self,
        fields: Vec<Reference>,
        sortable: Vec<String>,
        fixed: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        if rows.fields == fields && rows.sortable == sortable && rows.fixed == fixed {
            return;
        }
        let set = |rows: &mut Rows| {
            let count = fields.len();
            (rows.fields, rows.sortable, rows.fixed) = (fields, sortable, fixed);
            rows.chosen = rows.chosen.map(|(row, column)| (row, column.min(count)));
        };
        self.change_all(set, cx);
    }

    pub fn set_widths(&mut self, widths: HashMap<String, f32>, cx: &mut Context<Self>) {
        self.change_all(|rows| rows.widths = widths, cx);
    }

    /// Shows how the rows are sorted. It doesn't sort them. `is_own` when nobody chose this order
    /// with the headers.
    pub fn set_sorts(&mut self, sorts: Vec<(String, bool)>, is_own: bool, cx: &mut Context<Self>) {
        self.change(|rows| (rows.sorts, rows.is_own_order) = (sorts, is_own), cx);
    }

    /// Shows what a plan changed, and the place of each row.
    pub fn set_marks(&mut self, marks: Rc<Marks>, cx: &mut Context<Self>) {
        self.change(|rows| rows.marks = Some(marks), cx);
    }

    #[cfg(test)]
    pub fn colour_words(&self, row: usize, column: usize, cx: &App) -> Option<String> {
        self.rows(cx).colour_words(row, column, cx)
    }

    /// Colours rows and cells by these rules.
    pub fn set_formats(&mut self, formats: Rc<[FormatRule]>, cx: &mut Context<Self>) {
        self.change(|rows| rows.formats = formats, cx);
    }

    /// Marks the rows as those of an earlier answer.
    pub fn set_old(&mut self, is_old: bool, cx: &mut Context<Self>) {
        self.change(|rows| rows.is_old = is_old, cx);
    }

    pub fn ids<'a>(&self, cx: &'a App) -> &'a [u64] {
        &self.rows(cx).ids
    }

    pub fn fields<'a>(&self, cx: &'a App) -> &'a [Reference] {
        &self.rows(cx).fields
    }

    pub fn sorts<'a>(&self, cx: &'a App) -> &'a [(String, bool)] {
        &self.rows(cx).sorts
    }

    pub fn widths<'a>(&self, cx: &'a App) -> &'a HashMap<String, f32> {
        &self.rows(cx).widths
    }

    /// The row at the top.
    pub fn top(&self, cx: &App) -> usize {
        self.rows(cx).visible.start
    }

    pub fn row_count(&self, cx: &App) -> usize {
        self.rows(cx).lines.len()
    }

    /// Different whenever [`WorkTable::places`] can be.
    pub fn layout(&self, cx: &App) -> u64 {
        self.rows(cx).layout
    }

    /// `None` for a row that isn't a work item.
    pub fn id_at(&self, row: usize, cx: &App) -> Option<u64> {
        self.rows(cx).id_at(row)
    }

    /// Whether this row is only there for something below it.
    pub fn is_muted(&self, row: usize, cx: &App) -> bool {
        self.rows(cx).lines.get(row).is_some_and(Line::is_muted)
    }

    /// The row that the keyboard is at.
    pub fn chosen_row(&self, cx: &App) -> Option<usize> {
        Some(self.rows(cx).chosen?.0)
    }

    /// Goes to a row, in the same column. The keyboard stays where it is.
    pub fn choose_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let column = self.rows(cx).chosen.map_or(1, |it| it.1);
        self.go(row, column, cx);
        cx.notify();
    }

    /// How far the rows are scrolled, for something that is beside them.
    pub fn scroll_handle(&self, cx: &App) -> ScrollHandle {
        let state = self.state.read(cx);
        state.vertical_scroll_handle.0.borrow().base_handle.clone()
    }

    pub fn scroll_by(&mut self, pixels: f32, cx: &mut Context<Self>) {
        let scroll = self.scroll_handle(cx);
        let was = scroll.offset();
        let y = (was.y + px(pixels)).clamp(-scroll.max_offset().y, px(0.));
        if y != was.y {
            scroll.set_offset(point(was.x, y));
            self.change(|_| {}, cx);
            cx.notify();
        }
    }

    /// Not when something beside the rows has a scrollbar for both.
    pub fn show_scrollbar(&mut self, shows: bool) {
        self.has_scrollbar = shows;
    }

    pub fn scroll_to(&self, row: usize, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let scroll = &state.vertical_scroll_handle;
        scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        cx.notify();
    }

    /// Leaves the chosen cell. `false` when there is none.
    pub fn leave_cell(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.change(|rows| rows.chosen.take(), cx);
        self.state.update(cx, |state, cx| state.clear_selection(cx));
        was.is_some()
    }

    /// The work item that the keyboard is at.
    pub fn current(&self, cx: &App) -> Option<u64> {
        let rows = self.rows(cx);
        rows.id_at(rows.chosen?.0)
    }

    #[cfg(test)]
    pub fn column(&self, cx: &App) -> Option<usize> {
        Some(self.rows(cx).chosen?.1)
    }

    /// Those with a tick, in the order of the rows.
    pub fn selected(&self, cx: &App) -> Vec<u64> {
        let rows = self.rows(cx);
        if rows.ticked.ids().is_empty() {
            return Vec::new();
        }
        let ticked: HashSet<u64> = rows.ticked.ids().iter().copied().collect();
        let ids = rows.ids.iter().filter(|id| ticked.contains(id));
        ids.copied().collect()
    }

    /// Puts the selected rows on the clipboard, or else the one where the keyboard is. `false` when
    /// there is none.
    fn copy_rows(&self, cx: &mut Context<Self>) -> bool {
        let mut ids = self.selected(cx);
        if ids.is_empty() {
            ids.extend(self.current(cx));
        }
        let Some(shell) = self.shell() else {
            return false;
        };
        let site = &shell.read(cx).session().credentials.site;
        let area = self.area.read(cx);
        let Some(index) = area.index() else {
            return false;
        };
        let rows = ids.iter().filter_map(|id| {
            let item = index.item(*id)?;
            Some((
                shown_key(&item.key),
                summary(item),
                link_to(site, &item.key),
            ))
        });
        let rows: Vec<_> = rows.collect();
        let lines = rows.iter();
        let (text, html) =
            links(lines.map(|(key, summary, link)| (&**key, &**summary, link.as_deref())));
        let said = match rows.len() {
            0 => return false,
            1 => format!("Copied {}", rows[0].0),
            count => format!("Copied {} work items", thousands(count as u64)),
        };
        clipboard::write(&text, &html, cx);
        shell.update(cx, |shell, cx| shell.notify(done(said), cx));
        true
    }

    /// Where to open something about the chosen cell.
    pub fn spot(&self, cx: &App) -> Option<gpui_kit::Point<Pixels>> {
        let rows = self.rows(cx);
        let at = rows.chosen_at.get();
        (rows.chosen.is_some() && at.size.width > px(0.))
            .then(|| at.bottom_left() + point(px(0.), px(2.)))
    }

    /// Ticks a row or takes the tick away, or ticks everything up to it.
    pub(crate) fn tick(&mut self, id: u64, up_to: bool, cx: &mut Context<Self>) {
        let fits = self.change(
            |rows| match up_to {
                true => rows.ticked.extend(&rows.ids, id),
                false => rows.ticked.flip(id),
            },
            cx,
        );
        self.ticked(fits, cx);
    }

    fn tick_all(&mut self, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            if !rows.ticked.ids().is_empty() {
                rows.ticked.only(None);
                return true;
            }
            let ids = rows.matching();
            let Some((first, last)) = ids.first().copied().zip(ids.last().copied()) else {
                return true;
            };
            rows.ticked.only(Some(first));
            rows.ticked.extend(&ids, last)
        };
        let fits = self.change(act, cx);
        self.ticked(fits, cx);
    }

    pub fn clear_ticks(&mut self, cx: &mut Context<Self>) {
        self.change(|rows| rows.ticked.only(None), cx);
        self.ticked(true, cx);
    }

    fn ticked(&mut self, fits: bool, cx: &mut Context<Self>) {
        if !fits {
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.say(TOO_MANY.into(), cx));
            });
        }
        cx.emit(WorkTableEvent::Ticked);
        cx.notify();
    }

    /// Goes to the next or previous row, and takes the keyboard there.
    pub fn step(&mut self, down: bool, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (count, chosen) = (self.rows(cx).lines.len(), self.rows(cx).chosen);
        if count == 0 {
            return;
        }
        let (row, column) = match chosen {
            None => (0, 1),
            Some((row, column)) if down => ((row + 1).min(count - 1), column),
            Some((row, column)) => (row.saturating_sub(1), column),
        };
        if more && let Some(id) = self.current(cx) {
            if !self.rows(cx).ticked.has(id) {
                self.tick(id, false, cx);
            }
            if let Some(next) = self.rows(cx).id_at(row) {
                self.tick(next, true, cx);
            }
        }
        self.state.focus_handle(cx).focus(window, cx);
        self.go(row, column, cx);
    }

    pub(super) fn go(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.set_selected_cell(row, column, cx);
            let scroll = &state.vertical_scroll_handle;
            scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            state.scroll_to_col(column, cx);
        });
    }

    fn sort(&mut self, field: &str, more: bool, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            let was = rows.sort(field);
            if std::mem::take(&mut rows.is_own_order) && !more {
                rows.sorts = vec![(field.into(), was == Some(false))];
                return;
            }
            if !more {
                rows.sorts.retain(|(it, _)| it == field);
            }
            let at = rows.sorts.iter().position(|(it, _)| it == field);
            match (at, was) {
                (Some(at), Some(false)) => rows.sorts[at].1 = true,
                // Back to how it was.
                (Some(at), _) => drop(rows.sorts.remove(at)),
                (None, _) => rows.sorts.push((field.into(), false)),
            }
        };
        self.change(act, cx);
        cx.emit(WorkTableEvent::Sorted);
    }

    fn sort_only(&mut self, field: &str, down: bool, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            rows.is_own_order = false;
            rows.sorts = vec![(field.into(), down)];
        };
        self.change(act, cx);
        cx.emit(WorkTableEvent::Sorted);
    }

    /// The menu of the column where the keyboard is.
    fn open_column_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(((_, column), at)) = self.state.read(cx).selected_cell().zip(self.spot(cx)) else {
            return;
        };
        let rows = self.rows(cx);
        let (Some(field), Some(shell)) = (rows.field(column), self.shell()) else {
            return;
        };
        let (label, items) = (format!("{} column", field.name), rows.column_items(column));
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            items(menu.accessibility_label(label))
        });
        shell.update(cx, |shell, cx| shell.open_menu_at(at, menu, window, cx));
    }

    fn put(&mut self, field: &str, place: Place, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            let Some(at) = rows.fields.iter().position(|it| it.id == field) else {
                return;
            };
            let first = rows.fixed_columns();
            let moved = rows.fields.remove(at);
            let to = match place {
                Place::First => first,
                Place::Left => at.saturating_sub(1).max(first),
                Place::Right => (at + 1).min(rows.fields.len()),
                Place::Last => rows.fields.len(),
            };
            rows.fields.insert(to, moved);
        };
        self.change_all(act, cx);
        cx.emit(WorkTableEvent::ColumnsChanged);
    }

    fn hide(&mut self, field: &str, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            rows.fields.retain(|it| it.id != field);
            rows.chosen = None;
        };
        self.change_all(act, cx);
        cx.emit(WorkTableEvent::ColumnsChanged);
    }

    /// As if someone dragged the edge of a column.
    #[cfg(test)]
    pub fn drag_to(&self, widths: Vec<Pixels>, cx: &mut Context<Self>) {
        let event = TableEvent::ColumnWidthsChanged(widths);
        self.state.update(cx, |_, cx| cx.emit(event));
    }

    fn widen(&mut self, field: &str, by: f32, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            // From what is on the screen, or nothing would seem to happen.
            let width = (rows.width(field) + by).max(f32::from(NARROWEST));
            rows.widths.insert(field.into(), width);
        };
        self.change_all(act, cx);
        cx.emit(WorkTableEvent::WidthsChanged);
    }

    /// The local copy changed. The rows keep their place and get their new values.
    pub fn news(&mut self, cx: &mut Context<Self>) {
        let help = Rc::new(Help::for_texts(&self.copy));
        self.change(
            |rows| {
                rows.version += 1;
                rows.help = help;
            },
            cx,
        );
        self.read(cx);
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        let act = |rows: &mut Rows| {
            for it in rows.ids.iter_mut().filter(|it| **it == was) {
                *it = id;
            }
            for line in &mut rows.lines {
                line.is_real(was, id);
            }
            rows.layout += 1;
            rows.ticked.is_real(was, id);
            if let Some(kept) = rows.kept.remove(&was) {
                rows.kept.insert(id, kept);
            }
            if let Some(editing) = rows.editing.as_mut().filter(|it| it.item == was) {
                editing.item = id;
            }
        };
        self.change(act, cx);
        self.news(cx);
    }

    /// Reads the whole work items of the rows on screen and around it, away from the screen.
    fn read(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let version = rows.version;
        // Before the first frame nobody knows how many fit.
        let end = rows.visible.end.max(rows.visible.start + AHEAD) + AHEAD;
        let range = rows.visible.start.saturating_sub(AHEAD)..end.min(rows.lines.len());
        let lines = rows.lines.get(range).unwrap_or_default().iter();
        let wanted: Vec<u64> = lines.filter_map(Line::item).collect();
        let area = self.area.read(cx);
        let Some(index) = area.index() else { return };
        let is_missing = |id: &&u64| {
            let kept = rows.kept.get(id);
            kept.is_none_or(|it| it.version != version)
        };
        let missing: Vec<u64> = wanted.iter().filter(is_missing).copied().collect();
        // What a plan changed isn't like that in the local copy.
        let over = self.copy.over.borrow();
        let opened = over.as_ref().and_then(|it| it.opened.clone());
        drop(over);
        let ours = missing
            .iter()
            .filter_map(|id| opened.as_ref()?.changed(*id));
        let ours: Vec<WorkItem> = ours.cloned().collect();
        let is_ours = |id: &&u64| ours.iter().any(|it| it.id == **id);
        let missing = missing.iter().filter(|id| !is_ours(id));
        let keys = missing.filter_map(|id| Some(index.item(*id)?.key.to_string()));
        let keys: Vec<String> = keys.collect();
        if !ours.is_empty() {
            let keep = |rows: &mut Rows| {
                for item in ours {
                    let item = Arc::new(item);
                    rows.kept.insert(item.id, Kept { item, version });
                }
            };
            self.change(keep, cx);
        }
        if keys.is_empty() {
            return;
        }
        let (path, key, reader) = (self.path.clone(), self.key.clone(), self.copy.reader());
        let reading = cx.background_spawn(async move {
            let read = || {
                let store = Store::open(&path, &key).ok()?;
                let items = keys.iter().filter_map(|key| store.work_item(key).ok()?);
                Some(items.collect::<Vec<_>>())
            };
            reader.read(read).flatten()
        });
        self.reading = cx.spawn(async move |this, cx| {
            let Some(items) = reading.await else { return };
            let _ = this.update(cx, |this, cx| {
                let keep = |rows: &mut Rows| {
                    for item in items {
                        let item = Arc::new(item);
                        rows.kept.insert(item.id, Kept { item, version });
                    }
                    if rows.kept.len() > KEPT {
                        rows.kept.retain(|id, _| wanted.contains(id));
                    }
                };
                this.change(keep, cx);
            });
        });
    }

    fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.upgrade()
    }

    /// Enter on a row that isn't a work item.
    fn act_on_head(&mut self, row: usize, cx: &mut Context<Self>) {
        match self.rows(cx).lines.get(row) {
            Some(Line::New(at, _)) => {
                let at = at.clone();
                cx.emit(WorkTableEvent::Create(at));
            }
            _ => self.toggle(row, cx),
        }
    }

    /// Opens what changes a cell: an editor in its place, or the list of statuses or people below
    /// it. Nothing happens in one that can't be changed.
    fn edit(&mut self, row: usize, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let Some(id) = rows.id_at(row) else {
            return self.act_on_head(row, cx);
        };
        let Some(field) = rows.field(column).map(|it| edited(it).to_string()) else {
            return;
        };
        if crate::plan::is_own(&field) {
            return;
        }
        // The field doesn't have the team that shows.
        let is_team_of_plan = rows.text_of_plan(id, &field).is_some();
        let group = rows.group_at(row);
        let is_open = |it: &InCell| it.item == id && it.field == field && it.group == group;
        if rows.editing.as_ref().is_some_and(is_open) {
            return;
        }
        if !self.finish(cx) {
            return;
        }
        let Some(shell) = self.shell() else { return };
        // Not the one that is kept, because that can be a moment old.
        let Some(item) = shell.read(cx).item(id) else {
            return;
        };
        let may = shell.read(cx).may_with(&item);
        type Choose = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);
        let list: Option<(bool, Choose)> = match &*field {
            // Comments need more room than a row has.
            "issuekey" | "comment" => return cx.emit(WorkTableEvent::Opened(id)),
            "status" => Some((may.transition, Shell::choose_status)),
            "assignee" => Some((may.assign, Shell::choose_assignee)),
            _ if is_team_of_plan => Some((may.edit, Shell::choose_team_of_one)),
            _ => None,
        };
        if let Some((may, choose)) = list {
            if may {
                let keyboard = window.last_input_was_keyboard();
                let at = self.spot(cx).filter(|_| keyboard);
                shell.update(cx, |shell, cx| match at {
                    Some(at) => shell.choose_at(at, choose, id, window, cx),
                    None => choose(shell, id, window, cx),
                });
            }
            return;
        }
        let Some(about) = FormOf::of(&item).filter(|_| may.edit) else {
            return;
        };
        let Some(form) = self.form(&about, id) else {
            return self.ask_form(about, (row, column), window, cx);
        };
        let is_subtask = about.is_subtask(self.area.read(cx));
        let form = form.iter().find(|it| it.id == field);
        let Some(form) = form.filter(|it| can_edit(&it.kind, is_subtask)).cloned() else {
            return;
        };
        if form.kind == FieldKind::LongText {
            // It needs more room than a row has.
            return cx.emit(WorkTableEvent::Opened(id));
        }
        let value = value_of(&item, &form, self.area.read(cx).names());
        let known = Known {
            copy: &self.copy,
            board_area: &self.area,
            me: shell.read(cx).me(),
            questions: shell.read(cx).editing.questions.clone(),
        };
        let help = Help::read(known, &about, Rc::<Around>::default(), cx);
        let place = FieldPlace {
            is_subtask,
            space: about.space,
            space_key: about.space_key,
            item: Some(item.key.clone()),
            in_panel: true,
            estimate_of: None,
            help: Rc::new(Help {
                is_cell: true,
                ..help
            }),
        };
        let editor = cx.new(|cx| FieldEditor::new(&form, &value, place, window, cx));
        let listening = cx.subscribe_in(&editor, window, move |this, editor, event, window, cx| {
            let is_saved = matches!(event, FieldEvent::Save(_));
            let left = match event {
                FieldEvent::Changed => return,
                FieldEvent::Cancel => Left::Here,
                FieldEvent::Save(left) => {
                    if let Some(change) = editor.read(cx).change(cx) {
                        this.save(id, change, cx);
                    }
                    *left
                }
            };
            this.left(editor, left, is_saved, window, cx);
        });
        let editing = InCell {
            item: id,
            group,
            field,
            editor,
            _listening: listening,
        };
        self.change(|rows| rows.editing = Some(editing), cx);
    }

    fn save(&self, item: u64, change: jirst_core::edits::Change, cx: &mut Context<Self>) {
        let (shell, plan) = (self.shell.clone(), self.plan.clone());
        // What it changes comes back here.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.edit_in(plan.as_deref(), item, change, cx);
            });
        });
    }

    /// The editor is done, and the keyboard goes on.
    fn left(
        &mut self,
        editor: &Entity<FieldEditor>,
        left: Left,
        is_saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_it = |it: &mut InCell| it.editor == *editor;
        let done = self.change(|rows| rows.editing.take_if(is_it), cx);
        if done.is_none() {
            return;
        }
        let had_keyboard = editor.focus_handle(cx).contains_focused(window, cx);
        if left != Left::Elsewhere || had_keyboard {
            self.state.focus_handle(cx).focus(window, cx);
        }
        let Some((row, column)) = self.rows(cx).chosen else {
            return;
        };
        let last = self.rows(cx).fields.len();
        match left {
            Left::Next if column < last => self.go(row, column + 1, cx),
            Left::Previous if column > 1 => self.go(row, column - 1, cx),
            // As in Jira's list.
            Left::Here if is_saved && self.rows(cx).tree.is_some() => {
                let below = self.rows(cx).lines[row + 1..].iter();
                let next = below.zip(row + 1..).find(|(line, _)| line.item().is_some());
                if let Some((_, next)) = next {
                    self.go(next, column, cx);
                }
            }
            _ => {}
        }
    }

    /// Someone goes away from a cell without leaving it first. `false` when something is wrong in
    /// it, and then it stays.
    fn finish(&mut self, cx: &mut Context<Self>) -> bool {
        let editing = self.rows(cx).editing.as_ref();
        let Some((item, editor)) = editing.map(|it| (it.item, it.editor.clone())) else {
            return true;
        };
        if editor.update(cx, |it, cx| it.end(cx).is_err() && !it.check(cx)) {
            return false;
        }
        self.change(|rows| rows.editing = None, cx);
        if let Some(change) = editor.read(cx).change(cx) {
            self.save(item, change, cx);
        }
        true
    }

    /// Why what is in the open cell can't be saved. It stays open.
    pub fn check_open(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let editor = self.change(|rows| rows.editing.as_ref().map(|it| it.editor.clone()), cx);
        editor.map_or(Ok(()), |it| it.update(cx, |it, cx| it.end(cx)))
    }

    /// What someone was still typing.
    pub fn take_change(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(u64, jirst_core::edits::Change)> {
        let done = self.change(|rows| rows.editing.take(), cx)?;
        done.editor.update(cx, |it, cx| it.end(cx)).ok()?;
        Some((done.item, done.editor.read(cx).change(cx)?))
    }

    fn form(&self, about: &FormOf, item: u64) -> Option<Rc<[FormField]>> {
        let of = (about.space.clone(), about.work_type.clone());
        if let Some(form) = self.forms.get(&of).filter(|_| !is_new(item)) {
            return Some(form.clone());
        }
        // Until Jira has it, someone changes what it is made with.
        let purpose = match is_new(item) {
            true => Purpose::Create,
            false => Purpose::Edit,
        };
        let store = self.copy.store.borrow();
        let form = store.as_ref()?.form(&of.0, &of.1, purpose).ok()??;
        Some(form.fields.into())
    }

    /// Asks Jira what can be changed, and opens the cell when it is still the chosen one.
    fn ask_form(
        &mut self,
        about: FormOf,
        cell: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(shell), Some(id)) = (self.shell(), self.rows(cx).id_at(cell.0)) else {
            return;
        };
        let questions = shell.read(cx).editing.questions.clone();
        let asking = ask(questions, move |jira| jira.edit_form(id), cx);
        self.asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(form) => {
                        this.forms
                            .insert((about.space, about.work_type), form.into());
                        let is_same = this.rows(cx).chosen == Some(cell)
                            && this.rows(cx).id_at(cell.0) == Some(id);
                        if is_same {
                            this.edit(cell.0, cell.1, window, cx);
                        }
                    }
                    Err(error) => {
                        let text = match error {
                            ApiError::Offline => {
                                "Jirst needs a connection once to know what you can change here"
                                    .into()
                            }
                            error => why(&error),
                        };
                        let _ = this.shell.update(cx, |shell, cx| shell.say(text, cx));
                    }
                };
            });
        });
    }
}

impl Render for WorkTable {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_drag(window, cx);
        let focus = self.state.focus_handle(cx);
        let has_ring = focus.is_focused(window)
            && window.last_input_was_keyboard()
            && self.rows(cx).chosen.is_none();
        let table = DataTable::new(&self.state)
            .with_size(Size::Size(ROW))
            .accessibility_label(self.name.clone())
            .bordered(false)
            .scrollbar_visible(self.has_scrollbar, true)
            // Its own ring falls outside the table. The one below doesn't.
            .focus_ring(false);
        // With `JIRST_TIMING=1`, prints how long each frame of the table took.
        let started = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        let timing = started.map(|started| {
            let print = move |_, _, _: &mut Window, _: &mut App| {
                println!("table: {:.1} ms", started.elapsed().as_secs_f32() * 1000.);
            };
            canvas(|_, _, _| (), print).absolute().size_0()
        });
        let this = cx.weak_entity();
        div()
            .id("work-table")
            .size_full()
            .relative()
            .on_prepaint(move |bounds, _, cx| {
                let room = f32::from(bounds.size.width);
                if this
                    .upgrade()
                    .is_none_or(|it| it.read(cx).rows(cx).room == room)
                {
                    return;
                }
                let this = this.clone();
                // Drawing drops a request to draw again.
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.change_all(|rows| rows.room = room, cx);
                        cx.notify();
                    });
                });
            })
            .when(self.rows(cx).tree.is_some(), |it| it.key_context(TREE))
            .on_action(cx.listener(|this, _: &OpenTreeRow, _, cx| {
                if !this.open_with_key(true, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CloseRow, _, cx| {
                if !this.open_with_key(false, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &EditCell, window, cx| {
                if let Some((row, column)) = this.state.read(cx).selected_cell() {
                    this.edit(row, column, window, cx);
                }
            }))
            // Enter changes the cell, so this has to be about the row.
            .on_action(cx.listener(|this, _: &EnterInTab, _, cx| {
                if let Some(id) = this.current(cx) {
                    cx.emit(WorkTableEvent::Opened(id));
                }
            }))
            .on_action(cx.listener(|this, _: &TickRow, _, cx| {
                if let Some(id) = this.current(cx) {
                    this.tick(id, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TickAll, _, cx| this.tick_all(cx)))
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| {
                if !this.copy_rows(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ColumnMenu, window, cx| {
                this.open_column_menu(window, cx);
            }))
            .child(table)
            // Inside, because the panel and the edge of the window are right beside it.
            .when(has_ring, |it| {
                let ring = div().absolute().inset_0().border_2();
                it.child(ring.border_color(cx.roles().accent_text))
            })
            .children(timing)
            .test_support()
    }
}
