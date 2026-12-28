//! A table of work items, with columns that people choose, sort, move and resize.
//!
//! It shows what it gets, and says what someone wants to do with it. Saving that is for the screen
//! it is on.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use chrono::Local;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, Pixels, Render, Role, SharedString, Subscription, WeakEntity,
    Window,
    assets::IconName,
    base::{
        ElementExt, TestSupportExt,
        actions::{SelectDown, SelectNextColumn, SelectPrevColumn, SelectUp},
    },
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::{Scrollbar, ScrollbarMode},
        table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    duration::{self, WorkTime},
    facts::{Fact, Facts, Named},
    jql::Names,
};
use serde::{Deserialize, Serialize};

use crate::{
    board::card::{is_done, shown_key, summary, work_type},
    panel::rich_text::AtBottom,
    theme::ActiveRoles,
    ui::{Lozenge, Priority, StatusCategory, WorkType, name, person},
    window_tabs::opens::*,
};

/// The column with the work type, key and summary. Every table has it.
pub const WORK: &str = "summary";
/// How a linked work item relates to the open one. It stays the first.
pub const RELATION: &str = "relation";
/// The column with the buttons that take a link away.
const REMOVE: &str = "remove";
/// With the other two.
pub const MOST_COLUMNS: usize = 7;
/// The rows before "Show all".
const FEW: usize = 5;
/// With more, the table scrolls.
const MOST_IN_VIEW: usize = 15;
const ROW: Pixels = px(32.);
const HEADER: Pixels = px(28.);
/// Below this, a priority or a person is only an icon.
const ONLY_ICON: Pixels = px(72.);

/// What someone chose for a table, as it is stored.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// The ids of the fields, in order.
    pub columns: Vec<String>,
    /// Of the columns that someone resized.
    #[serde(default)]
    pub widths: HashMap<String, f32>,
    /// The column, and whether it goes from high to low.
    #[serde(default)]
    pub sort: Option<(String, bool)>,
}

impl Setup {
    pub fn of(columns: &[&str]) -> Setup {
        Setup {
            columns: columns.iter().map(ToString::to_string).collect(),
            ..Setup::default()
        }
    }
}

/// What is in a cell.
#[derive(Clone)]
enum Cell {
    Empty,
    Work {
        kind: WorkType,
        summary: SharedString,
        is_done: bool,
    },
    Status(SharedString, StatusCategory),
    Priority(Option<Priority>, SharedString),
    /// `None` for nobody.
    Person(Option<Named>),
    Text(SharedString),
}

/// What a column sorts by. Empty ones are last, whichever way it goes.
type Order = Option<(f64, String)>;

pub struct ItemRow {
    /// `None` when nothing in it can be changed here.
    pub id: Option<u64>,
    pub key: SharedString,
    /// The fields that can be changed.
    pub can: Rc<HashSet<String>>,
    /// What the button at the end says and which link it takes away.
    pub remove: Option<(SharedString, String)>,
    cells: HashMap<String, (Cell, Order)>,
}

fn cell(field: &str, item: &Facts, names: &Names, time: &WorkTime) -> (Cell, Order) {
    let words = |text: &str| Some((0., text.to_lowercase()));
    if field == WORK {
        let (space, number) = item.key.rsplit_once('-').unwrap_or((&item.key, ""));
        let cell = Cell::Work {
            kind: work_type(item, names),
            summary: summary(item),
            is_done: is_done(item, names),
        };
        let number = number.parse::<u64>().unwrap_or(u64::MAX);
        return (cell, Some((0., format!("{space} {number:020}"))));
    }
    let Some(fact) = item.get(field) else {
        return match field {
            "assignee" => (Cell::Person(None), None),
            _ => (Cell::Empty, None),
        };
    };
    let first = item.first(field);
    match (field, first, fact) {
        ("status", Some(it), _) => {
            let category = StatusCategory::of(names.status_category(&it.id));
            let place = f64::from(category as u8);
            let name = it.name.to_string();
            let order = Some((place, name.to_lowercase()));
            (Cell::Status(name.into(), category), order)
        }
        ("priority", Some(it), _) => {
            let level = names.priority_level(&it.id);
            let priority = level.and_then(|level| Priority::ALL.get(level)).copied();
            let place = level.map_or(f64::MAX, |level| level as f64);
            let order = Some((place, it.name.to_lowercase()));
            (Cell::Priority(priority, it.name.to_string().into()), order)
        }
        ("assignee" | "reporter" | "creator", Some(it), _) => {
            (Cell::Person(Some(it.clone())), words(&it.name))
        }
        (_, _, Fact::Number(seconds)) if is_time(field) => {
            let text = duration::write(*seconds as i64, time);
            (Cell::Text(text.into()), Some((*seconds, String::new())))
        }
        (_, _, Fact::Number(number)) => (
            Cell::Text(number.to_string().into()),
            Some((*number, String::new())),
        ),
        (_, _, Fact::Date(date)) => {
            let text = date.format("%-d %b %Y").to_string();
            (Cell::Text(text.into()), words(&date.to_string()))
        }
        (_, _, Fact::Time(at)) => {
            let text = at.with_timezone(&Local).format("%-d %b %Y, %H:%M");
            (Cell::Text(text.to_string().into()), words(&at.to_rfc3339()))
        }
        (_, _, Fact::Items(all)) => {
            let all: Vec<&str> = all.iter().map(|it| &*it.name).collect();
            let text = all.join(", ");
            let order = words(&text);
            (Cell::Text(text.into()), order)
        }
        // The development of a work item that has none.
        (_, _, Fact::Text(text)) if &**text == "{}" => (Cell::Text("".into()), words("")),
        (_, _, Fact::Text(text) | Fact::Long(text)) => {
            (Cell::Text(text.to_string().into()), words(text))
        }
        (_, _, Fact::Development(it)) => {
            let text = it.words();
            let order = words(&text);
            (Cell::Text(text.into()), order)
        }
        (_, _, Fact::Agents(all)) => {
            let text = all.first().map_or("", |it| it.state.words());
            (Cell::Text(text.into()), words(text))
        }
    }
}

/// Seconds that Jira counts.
pub fn is_time(field: &str) -> bool {
    field.starts_with("time") || field.starts_with("aggregatetime")
}

impl Cell {
    fn words(&self, key: &str) -> SharedString {
        match self {
            Cell::Empty => "".into(),
            Cell::Work { summary, .. } => format!("{} {summary}", shown_key(key)).into(),
            Cell::Status(name, _) | Cell::Text(name) => name.clone(),
            Cell::Priority(_, name) => format!("{name} priority").into(),
            Cell::Person(who) => match who {
                Some(it) => it.name.clone().into(),
                None => "Unassigned".into(),
            },
        }
    }

    /// A narrow one is only an icon, if it has one.
    fn draw(self, key: &str, is_narrow: bool, cx: &App) -> AnyElement {
        let with_name = |icon: AnyElement, text: SharedString| {
            let line = h_flex().min_w_0().gap_1p5().child(icon);
            line.when(!is_narrow, |line| line.child(name("name", text)))
        };
        match self {
            Cell::Empty => div().into_any_element(),
            Cell::Work {
                kind,
                summary,
                is_done,
            } => h_flex()
                .min_w_0()
                .gap_1p5()
                .child(kind.icon(cx).flex_shrink_0())
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.roles().text_muted)
                        .when(is_done, |key| key.line_through())
                        .child(shown_key(key)),
                )
                .child(div().min_w_0().truncate().child(summary))
                .into_any_element(),
            Cell::Status(name, category) => Lozenge::new(name, category).into_any_element(),
            Cell::Priority(priority, name) => match priority {
                Some(it) => with_name(it.icon(cx).into_any_element(), name).into_any_element(),
                None => crate::ui::name("name", name),
            },
            Cell::Person(who) => {
                let (name, id) = who.map(|it| (it.name.into(), it.id)).unzip();
                let icon = person(name.clone(), cx).of(id).into_any_element();
                with_name(icon, name.unwrap_or("Unassigned".into())).into_any_element()
            }
            Cell::Text(text) => name("text", text),
        }
    }
}

impl ItemRow {
    /// What these columns show of a work item.
    pub fn new(item: &Facts, setup: &Setup, names: &Names, time: &WorkTime) -> ItemRow {
        let cells = setup.columns.iter().filter(|it| *it != RELATION);
        let cells = cells.map(|field| (field.clone(), cell(field, item, names, time)));
        ItemRow {
            id: Some(item.id),
            key: item.key.to_string().into(),
            can: Rc::default(),
            remove: None,
            cells: cells.collect(),
        }
    }

    /// `at` is its place among the relations.
    pub fn relation(mut self, relation: &str, at: usize) -> ItemRow {
        let cell = Cell::Text(relation.to_string().into());
        let order = Some((at as f64, String::new()));
        self.cells.insert(RELATION.into(), (cell, order));
        self
    }
}

#[derive(Clone)]
pub enum ItemTableEvent {
    /// By its key.
    Open(SharedString),
    /// Someone wants to change a field, and this is where it is.
    Edit {
        item: u64,
        field: String,
        at: Bounds<Pixels>,
    },
    /// The button at the end, with what the row has for it.
    Remove(String),
    /// Someone sorted, moved or resized.
    SetUp(Setup),
}

/// By row and column.
type Places = HashMap<(usize, usize), Bounds<Pixels>>;

pub struct Rows {
    owner: WeakEntity<ItemTable>,
    /// The columns, and what they are called.
    setup: Setup,
    titles: HashMap<String, SharedString>,
    /// In the order that the screen gave them.
    all: Vec<ItemRow>,
    /// As they are sorted now.
    order: Vec<usize>,
    shows_all: bool,
    /// The only rows that show, for a screen that has its own way to the others.
    page: Option<Range<usize>>,
    has_remove: bool,
    width: Pixels,
    /// Where the cells are.
    places: Rc<RefCell<Places>>,
}

impl Rows {
    fn row(&self, at: usize) -> Option<&ItemRow> {
        let first = self.page.as_ref().map_or(0, |page| page.start);
        self.all.get(*self.order.get(first + at)?)
    }

    fn sort(&mut self) {
        self.order = (0..self.all.len()).collect();
        let Some((field, down)) = &self.setup.sort else {
            return;
        };
        let all = &self.all;
        let by = |at: usize| {
            all[at]
                .cells
                .get(field)
                .and_then(|(_, order)| order.as_ref())
        };
        self.order.sort_by(|a, b| match (by(*a), by(*b)) {
            (Some(a), Some(b)) => {
                let order = a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1));
                if *down { order.reverse() } else { order }
            }
            (a, b) => match (a.is_some(), b.is_some()) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                _ => Ordering::Equal,
            },
        });
    }

    /// The column with the work gets the room that the others leave.
    fn width_of(&self, field: &str) -> Pixels {
        let has_room = self.width > px(600.);
        let width = |field: &str| {
            let own = self.setup.widths.get(field).copied();
            px(own.unwrap_or_else(|| usual_width(field, has_room)))
        };
        if field != WORK || self.setup.widths.contains_key(WORK) {
            return width(field);
        }
        let others = self.setup.columns.iter().filter(|it| *it != WORK);
        let mut others: Pixels = others.fold(px(0.), |sum, it| sum + width(it));
        if self.has_remove {
            others += ROW;
        }
        (self.width - others).max(px(140.))
    }

    fn said(&self, event: ItemTableEvent, cx: &mut App) {
        let _ = self.owner.update(cx, |_, cx| {
            let moves = matches!(event, ItemTableEvent::SetUp(_));
            cx.emit(event);
            if moves {
                // The table is busy with it now.
                let this = cx.weak_entity();
                cx.defer(move |cx| drop(this.update(cx, ItemTable::follow_mark)));
            }
        });
    }

    /// What a click on a cell does, and Enter.
    fn press(&self, row: usize, column: usize) -> Option<ItemTableEvent> {
        let it = self.row(row)?;
        match (self.setup.columns.get(column), it.id) {
            (None, _) => it.remove.clone().map(|(_, id)| ItemTableEvent::Remove(id)),
            (Some(field), _) if field == WORK => Some(ItemTableEvent::Open(it.key.clone())),
            (Some(field), Some(item)) if it.can.contains(field) => {
                let at = self.places.borrow().get(&(row, column)).copied();
                Some(ItemTableEvent::Edit {
                    item,
                    field: field.clone(),
                    at: at.unwrap_or_default(),
                })
            }
            _ => None,
        }
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.setup.columns.len() + usize::from(self.has_remove)
    }

    fn rows_count(&self, _: &App) -> usize {
        match (&self.page, self.shows_all) {
            (Some(page), _) => self.order.len().min(page.end).saturating_sub(page.start),
            (None, true) => self.order.len(),
            (None, false) => self.order.len().min(FEW),
        }
    }

    fn column(&self, at: usize, _: &App) -> Column {
        let Some(field) = self.setup.columns.get(at) else {
            return Column::new(REMOVE, "Remove")
                .width(ROW)
                .p_0()
                .resizable(false)
                .movable(false)
                .fixed_right();
        };
        let title = self.titles.get(field).cloned();
        let column = Column::new(field.clone(), title.unwrap_or(field.clone().into()));
        let sort = match &self.setup.sort {
            Some((by, true)) if by == field => ColumnSort::Descending,
            Some((by, false)) if by == field => ColumnSort::Ascending,
            _ => ColumnSort::Default,
        };
        let column = column.sort(sort).width(self.width_of(field));
        let column = column.min_width(px(40.)).max_width(px(800.));
        match field == RELATION {
            true => column.movable(false).fixed_left(),
            false => column,
        }
    }

    fn perform_sort(
        &mut self,
        at: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let field = self.setup.columns.get(at).cloned();
        self.setup.sort = field.zip(match sort {
            ColumnSort::Ascending => Some(false),
            ColumnSort::Descending => Some(true),
            ColumnSort::Default => None,
        });
        self.sort();
        self.said(ItemTableEvent::SetUp(self.setup.clone()), cx);
    }

    fn move_column(
        &mut self,
        from: usize,
        to: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let field = self.setup.columns.remove(from);
        self.setup.columns.insert(to, field);
        self.said(ItemTableEvent::SetUp(self.setup.clone()), cx);
    }

    fn render_th(
        &mut self,
        at: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let column = self.column(at, cx);
        let title = column.name;
        // The library has its name for screen readers.
        let has_title = at < self.setup.columns.len();
        let field = self.setup.columns.get(at);
        let is_narrow = field.is_some_and(|it| self.width_of(it) < ONLY_ICON);
        let head = div()
            .id("title")
            .min_w_0()
            .truncate()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.roles().text_muted);
        head.when(has_title, |head| {
            // Of a narrow one there would only be a letter.
            head.when(!is_narrow, |head| head.child(title.clone()))
                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
        })
    }

    fn render_td(
        &mut self,
        row: usize,
        at: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(it) = self.row(row) else {
            return div().into_any_element();
        };
        let press = cx.listener(move |table, _, _, cx| {
            let rows = table.delegate();
            if let Some(event) = rows.press(row, at) {
                rows.said(event, cx);
            }
        });
        let Some(field) = self.setup.columns.get(at) else {
            let Some((label, id)) = &it.remove else {
                return div().into_any_element();
            };
            let button = Button::new(SharedString::from(format!("remove-{id}")))
                .ghost()
                .small()
                .icon(IconName::X)
                .tab_stop(false)
                .tooltip(label.clone())
                .accessibility_label(label.clone())
                .on_click(press);
            let place = h_flex().size_full().justify_center().child(button);
            return place.into_any_element();
        };
        let roles = cx.roles();
        let (cell, _) = it.cells.get(field).cloned().unwrap_or((Cell::Empty, None));
        let words = cell.words(&it.key);
        let is_narrow = self.width_of(field) < ONLY_ICON;
        let places = self.places.clone();
        let place = move |bounds, _: &mut Window, _: &mut App| {
            places.borrow_mut().insert((row, at), bounds);
        };
        let id = match field == WORK {
            true => format!("item-{}", it.key),
            false => format!("{field}-{}", it.key),
        };
        let line = h_flex()
            .id(SharedString::from(id))
            .size_full()
            .min_w_0()
            .on_prepaint(place)
            .test_support();
        if field == WORK {
            let hint = words.clone();
            return line
                .role(Role::Link)
                .aria_label(words)
                .cursor_pointer()
                .hover(|line| line.underline())
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .on_open(press)
                .child(cell.draw(&it.key, is_narrow, cx))
                .into_any_element();
        }
        let inside = cell.draw(&it.key, is_narrow, cx);
        let column = self.titles.get(field).cloned().unwrap_or_default();
        let can = it.id.is_some() && it.can.contains(field);
        let hint = words.clone();
        line.when(is_narrow && !words.is_empty(), |line| {
            line.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        })
        .when(can, |line| {
            line.role(Role::Button)
                .aria_label(format!("{column} of {}: {words}", shown_key(&it.key)))
                .cursor_pointer()
                .rounded(cx.theme().radius)
                .px_1()
                .mx(px(-4.))
                .hover(|line| line.bg(roles.hover))
                .on_click(press)
        })
        .child(inside)
        .into_any_element()
    }

    fn cell_label(&self, row: usize, at: usize, _: &App) -> Option<SharedString> {
        let it = self.row(row)?;
        match self.setup.columns.get(at) {
            Some(field) => Some(it.cells.get(field)?.0.words(&it.key)),
            None => it.remove.as_ref().map(|(label, _)| label.clone()),
        }
    }

    fn row_label(&self, row: usize, cx: &App) -> Option<SharedString> {
        let all = (0..self.setup.columns.len()).filter_map(|at| self.cell_label(row, at, cx));
        let all: Vec<_> = all.filter(|it| !it.is_empty()).collect();
        Some(all.join(", ").into())
    }
}

/// The width of a column, when nobody chose one.
fn usual_width(field: &str, has_room: bool) -> f32 {
    match (field, has_room) {
        (RELATION, false) => 100.,
        ("priority" | "assignee", false) => 40.,
        ("status", false) => 92.,
        (RELATION | "assignee" | "status", true) => 140.,
        _ => 120.,
    }
}

/// The header and rows of a table that is only to look at, such as on a wallboard. `width` is
/// before it is drawn `scale` times as large. The work always keeps a third of it, so the last
/// columns can be missing.
pub fn to_look_at(
    setup: &Setup,
    titles: &HashMap<String, SharedString>,
    rows: Vec<ItemRow>,
    (width, scale): (Pixels, f32),
    cx: &App,
) -> Vec<AnyElement> {
    let has_room = width > px(600.);
    let is_narrow =
        |field: &str| field != WORK && usual_width(field, has_room) < f32::from(ONLY_ICON);
    // There is only an icon in a narrow one, at the edge.
    let its_width = |field: &str| match is_narrow(field) {
        true => 32.,
        false => usual_width(field, has_room),
    };
    let mut left = f32::from(width) * 2. / 3.;
    let columns = setup.columns.iter().filter(|field| {
        let its = if *field == WORK { 0. } else { its_width(field) };
        let fits = its <= left;
        if fits {
            left -= its;
        }
        fits
    });
    let columns: Vec<&String> = columns.collect();
    let line = |height: Pixels| {
        let line = h_flex().w_full().h(height * scale).text_sm();
        line.border_b_1().border_color(cx.roles().line)
    };
    let place = |field: &str| {
        let place = h_flex().h_full().min_w_0();
        match field {
            WORK => place.pr_2().flex_1(),
            _ => place
                .flex_shrink_0()
                .w(px(its_width(field)) * scale)
                .map(|it| match is_narrow(field) {
                    true => it.justify_end(),
                    false => it.pr_2(),
                }),
        }
    };
    let head = columns.iter().map(|field| {
        let title = titles.get(*field).cloned().unwrap_or_default();
        let head = place(field)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.roles().text_muted);
        head.when(!is_narrow(field), |head| {
            head.child(div().truncate().child(title))
        })
    });
    let head = line(HEADER).children(head.collect::<Vec<_>>());
    let rows = rows.into_iter().map(|mut row| {
        let words = columns.iter().filter_map(|it| row.cells.get(*it));
        let words: Vec<_> = words.map(|(cell, _)| cell.words(&row.key)).collect();
        let cells = columns.iter().map(|field| {
            let cell = row.cells.remove(*field).map_or(Cell::Empty, |it| it.0);
            place(field).child(cell.draw(&row.key, is_narrow(field), cx))
        });
        let cells: Vec<_> = cells.collect();
        line(ROW)
            .id(SharedString::from(format!("item-{}", row.key)))
            .role(Role::ListItem)
            .aria_label(words.join(", "))
            .test_support()
            .children(cells)
            .into_any_element()
    });
    std::iter::once(head.into_any_element())
        .chain(rows)
        .collect()
}

/// The table itself. The screen draws the heading.
pub struct ItemTable {
    name: SharedString,
    pub state: Entity<TableState<Rows>>,
    /// The work item and column where the keyboard is, or was last.
    mark: Option<(SharedString, String)>,
    /// With more, it scrolls.
    most: usize,
    _listening: [Subscription; 3],
}

impl EventEmitter<ItemTableEvent> for ItemTable {}

impl Focusable for ItemTable {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl ItemTable {
    /// `columns` are what the fields are called. Give it rows with [`ItemTable::show`].
    pub fn new(
        name: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ItemTable {
        let rows = Rows {
            owner: cx.weak_entity(),
            setup: Setup::default(),
            titles: HashMap::new(),
            all: Vec::new(),
            order: Vec::new(),
            shows_all: false,
            page: None,
            has_remove: false,
            width: px(360.),
            places: Rc::default(),
        };
        let state = cx.new(|cx| {
            let state = TableState::new(rows, window, cx);
            // One tab stop, and the arrow keys go from cell to cell.
            let state = state.cell_selectable(true).row_header(false);
            state.row_selectable(false).col_selectable(false)
        });
        let listening = cx.subscribe(&state, |this: &mut Self, state, event, cx| {
            if let TableEvent::SelectCell(row, column) = event {
                let rows = state.read(cx).delegate();
                let field = rows.setup.columns.get(*column);
                let field = field.map_or(REMOVE, |it| it).to_string();
                this.mark = rows.row(*row).map(|it| (it.key.clone(), field));
            }
            if let TableEvent::ColumnWidthsChanged(widths) = event {
                let setup = state.update(cx, |state, cx| {
                    let rows = state.delegate_mut();
                    let columns = rows.setup.columns.clone();
                    let changed = columns
                        .iter()
                        .zip(widths)
                        .filter(|(field, width)| (rows.width_of(field) - **width).abs() >= px(1.));
                    let changed: Vec<_> = changed.collect();
                    for (field, width) in changed {
                        let width = f32::from(*width).round();
                        rows.setup.widths.insert(field.clone(), width);
                    }
                    let setup = rows.setup.clone();
                    // The work takes or gives the room.
                    state.refresh(cx);
                    setup
                });
                cx.emit(ItemTableEvent::SetUp(setup));
            }
        });
        // The arrow keys start from a cell, and it only shows while the keyboard is here.
        let focus = state.focus_handle(cx);
        let focused = cx.on_focus(&focus, window, |this, window, cx| {
            // A click chooses its own.
            if this.mark.is_some() || window.last_input_was_keyboard() {
                this.go_to_mark(cx);
            }
        });
        let left = cx.on_blur(&focus, window, |this, _, cx| {
            this.state.update(cx, |state, cx| state.clear_selection(cx));
        });
        ItemTable {
            name: name.into(),
            state,
            mark: None,
            most: MOST_IN_VIEW,
            _listening: [listening, focused, left],
        }
    }

    /// As high as all its rows, for in a text that scrolls itself.
    pub fn whole(self) -> ItemTable {
        ItemTable {
            most: usize::MAX,
            ..self
        }
    }

    /// The row that the keyboard is on, and where it was drawn.
    pub fn cursor(&self, cx: &App) -> Option<(usize, Bounds<Pixels>)> {
        let state = self.state.read(cx);
        let cell = state.selected_cell()?;
        let places = state.delegate().places.borrow();
        Some((cell.0, *places.get(&cell)?))
    }

    /// Shows these rows, in this order until someone sorts them.
    pub fn show(
        &mut self,
        setup: Setup,
        titles: HashMap<String, SharedString>,
        rows: Vec<ItemRow>,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            let table = state.delegate_mut();
            table.has_remove = rows.iter().any(|it| it.remove.is_some());
            (table.setup, table.titles, table.all) = (setup, titles, rows);
            table.places.borrow_mut().clear();
            table.sort();
            state.refresh(cx);
        });
        self.follow_mark(cx);
        cx.notify();
    }

    /// Rows and columns can be somewhere else, and the keyboard stays at the same work item.
    fn follow_mark(&mut self, cx: &mut Context<Self>) {
        if self.state.read(cx).selected_cell().is_some() {
            self.go_to_mark(cx);
        }
    }

    /// Without a cell, such as after Escape, an arrow key goes to one first.
    fn starts(&mut self, cx: &mut Context<Self>) {
        if self.state.read(cx).selected_cell().is_none() {
            cx.stop_propagation();
            self.go_to_mark(cx);
        }
    }

    fn go_to_mark(&mut self, cx: &mut Context<Self>) {
        let rows = self.state.read(cx).delegate();
        let columns = &rows.setup.columns;
        let shown = rows.rows_count(cx);
        let found = self.mark.as_ref().and_then(|(key, field)| {
            let row = (0..shown).find(|at| rows.row(*at).is_some_and(|it| it.key == *key))?;
            let column = match &**field {
                REMOVE => rows.has_remove.then_some(columns.len()),
                field => columns.iter().position(|it| it == field),
            };
            Some((row, column?))
        });
        // Otherwise it starts at the first work item.
        let work = columns.iter().position(|it| it == WORK).unwrap_or(0);
        let to = found.or((shown > 0).then_some((0, work)));
        self.state.update(cx, |state, cx| match to {
            Some((row, column)) => {
                state.set_selected_cell(row, column, cx);
                if !state.visible_range().rows().contains(&row) {
                    state.scroll_to_row(row, cx);
                }
            }
            None => state.clear_selection(cx),
        });
    }

    /// Sorts by this column, and `true` is from high to low.
    pub fn sort(&mut self, by: Option<(String, bool)>, cx: &mut Context<Self>) {
        let setup = self.state.update(cx, |state, cx| {
            let rows = state.delegate_mut();
            rows.setup.sort = by;
            rows.sort();
            let setup = rows.setup.clone();
            state.refresh(cx);
            setup
        });
        self.follow_mark(cx);
        cx.emit(ItemTableEvent::SetUp(setup));
        cx.notify();
    }

    /// All rows from the start, for a table that is the main thing on its screen.
    pub fn show_all(&mut self, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, _| state.delegate_mut().shows_all = true);
    }

    /// Only these rows of the sorted ones, without a button for the rest.
    pub fn show_page(&mut self, page: Range<usize>, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.delegate_mut().page = Some(page);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn fits(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if state.delegate().width != width {
                state.delegate_mut().width = width;
                state.refresh(cx);
            }
        });
    }

    #[cfg(test)]
    pub fn keys(&self, cx: &App) -> Vec<String> {
        let rows = self.state.read(cx).delegate();
        let shown = 0..rows.rows_count(cx);
        shown
            .filter_map(|at| Some(rows.row(at)?.key.to_string()))
            .collect()
    }

    #[cfg(test)]
    pub fn columns(&self, cx: &App) -> Vec<String> {
        self.state.read(cx).delegate().setup.columns.clone()
    }

    #[cfg(test)]
    pub fn state_widths(&self, widths: Vec<Pixels>, cx: &mut Context<Self>) {
        self.state
            .update(cx, |_, cx| cx.emit(TableEvent::ColumnWidthsChanged(widths)));
    }
}

impl Render for ItemTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.state.read(cx).delegate();
        let (total, shows_all) = (rows.all.len(), rows.shows_all);
        let (count, has_page) = (rows.rows_count(cx), rows.page.is_some());
        let shown = count.min(self.most);
        let columns = rows.setup.columns.iter();
        let mut wide: Pixels = columns.fold(px(0.), |sum, it| sum + rows.width_of(it));
        if rows.has_remove {
            wide += ROW;
        }
        let is_whole = self.most == usize::MAX;
        // The scrollbar gets a place of its own, below the last row.
        let is_wide = wide > rows.width + px(1.);
        let bar = if is_wide { px(12.) } else { px(0.) };
        let more = (total > FEW && !has_page).then(|| {
            let label = match shows_all {
                true => "Show fewer".to_string(),
                false => format!("Show all {total}"),
            };
            let more = Button::new("show-all").link().small().label(label);
            h_flex().child(more.on_click(cx.listener(|this, _, _, cx| {
                this.state.update(cx, |state, cx| {
                    let rows = state.delegate_mut();
                    rows.shows_all = !rows.shows_all;
                    state.refresh(cx);
                });
                cx.notify();
            })))
        });
        let table = DataTable::new(&self.state)
            .accessibility_label(self.name.clone())
            .bordered(false)
            .header_row_height(HEADER)
            .scrollbar_mode(ScrollbarMode::Always)
            .scrollbar_visible(count > self.most, is_wide && !is_whole);
        // One that is higher than the view has it at the bottom of what is in view.
        let across = (is_whole && is_wide).then(|| {
            let scroll = &self.state.read(cx).horizontal_scroll_handle;
            let bar = Scrollbar::horizontal(scroll)
                .id("across")
                .viewport_from_layout()
                .mode(ScrollbarMode::Always);
            let bar = div()
                .id("across-place")
                .test_support()
                .absolute()
                .inset_0()
                .child(bar);
            AtBottom(bar.into_any_element())
        });
        let (this, name) = (cx.weak_entity(), self.name.clone());
        v_flex()
            .id(name)
            .gap_1()
            .capture_action(cx.listener(|this, _: &SelectDown, _, cx| this.starts(cx)))
            .capture_action(cx.listener(|this, _: &SelectUp, _, cx| this.starts(cx)))
            .capture_action(cx.listener(|this, _: &SelectNextColumn, _, cx| this.starts(cx)))
            .capture_action(cx.listener(|this, _: &SelectPrevColumn, _, cx| this.starts(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let state = this.state.read(cx);
                let has_keyboard = state.focus_handle(cx).is_focused(window);
                if event.keystroke.key == "enter" && has_keyboard {
                    let cell = state.selected_cell();
                    cx.stop_propagation();
                    let rows = this.state.read(cx).delegate();
                    if let Some(event) = cell.and_then(|(row, column)| rows.press(row, column)) {
                        cx.emit(event);
                    }
                }
            }))
            .on_prepaint(move |bounds, _, cx| {
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |it, cx| it.fits(bounds.size.width, cx))));
            })
            .child(
                div()
                    .relative()
                    .h(HEADER + ROW * shown as f32 + bar)
                    .child(table)
                    .children(across),
            )
            .children(more)
    }
}
