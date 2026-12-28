//! What the gadgets with a chart have in common. The chart is the one of the report about the same
//! thing, and it can show its numbers in a table too.

use std::{cell::LazyCell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Pixels, Role, ScrollHandle,
    SharedString, Subscription, Window,
    base::TestSupportExt,
    component::{
        h_flex,
        scroll::{Scrollbar, ScrollbarMode},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    board::Sprint,
    dashboards::{Filled, Setup},
};

use super::{Around, GadgetView, at_most, fitting, link, more, open, sprint};
use crate::{
    charts::{ChartState, Marked},
    dashboards::gadget::GadgetFrame,
    reports::{
        Opens,
        frame::{Chart, Column, Look, Row, Section, roomy, sized},
    },
    theme::ActiveRoles,
    window_tabs::opens::*,
};

/// So a gadget with a legend and the name of an axis still fits without scrolling.
const HEIGHT: Pixels = px(216.);
/// How many rows a table shows first, and how many come with "Show more".
const ROWS: usize = 30;

type Draw = Box<dyn Fn(&Entity<ChartState>) -> Chart>;

/// What a gadget shows, worked out once for as long as nothing changes.
pub struct Shown {
    pub chart: Draw,
    pub table: Rc<LazyCell<Section, Box<dyn FnOnce() -> Section>>>,
    /// Where a point of the chart leads to.
    pub open: Rc<dyn Fn(Marked) -> Opens>,
    pub notes: Vec<String>,
    /// The one that it is about.
    pub sprint: Option<Sprint>,
}

impl Shown {
    pub fn new(
        chart: impl Fn(&Entity<ChartState>) -> Chart + 'static,
        table: impl FnOnce() -> Section + 'static,
        open: impl Fn(Marked) -> Opens + 'static,
    ) -> Shown {
        Shown {
            chart: Box::new(chart),
            table: Rc::new(LazyCell::new(Box::new(table))),
            open: Rc::new(open),
            notes: Vec::new(),
            sprint: None,
        }
    }
}

/// `None` when it isn't what this gadget shows.
type Read = fn(&Filled, &Around) -> Option<Shown>;

pub struct ChartGadget {
    read: Read,
    /// The room for a legend and the name of an axis, and for what else is above the chart.
    around: Pixels,
    state: Option<(Entity<ChartState>, Subscription)>,
    /// With the version that it is of.
    shown: Option<(u64, Shown)>,
    rows: usize,
    sideways: ScrollHandle,
}

impl ChartGadget {
    pub fn new(read: Read) -> ChartGadget {
        ChartGadget {
            read,
            around: px(64.),
            state: None,
            shown: None,
            rows: ROWS,
            sideways: ScrollHandle::new(),
        }
    }

    /// With the name of its sprint above the chart.
    pub fn of_sprint(read: Read) -> ChartGadget {
        let mut gadget = ChartGadget::new(read);
        gadget.around += px(36.);
        gadget
    }
}

impl GadgetView for ChartGadget {
    fn usual_height(&self, _: &Setup) -> Pixels {
        HEIGHT + self.around
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        if self.shown.as_ref().is_none_or(|it| it.0 != around.version) {
            self.shown = (self.read)(filled, around).map(|it| (around.version, it));
        }
        let (state, _) = self.state.get_or_insert_with(|| {
            let state = cx.new(|cx| ChartState::new(cx));
            let listening = cx.observe(&state, |_, _, cx| cx.notify());
            (state, listening)
        });
        let Some((_, shown)) = &self.shown else {
            return div().into_any_element();
        };
        // The name of a sprint. In a low place on a wallboard, the chart needs that room.
        let about = shown.sprint.as_ref();
        let about = about.filter(|_| around.height >= px(130.));
        let above = about.map_or(px(0.), |_| px(28.));
        let content = match around.as_table {
            // Without rows, the chart says why.
            true if !shown.table.rows.is_empty() => {
                table(shown, self.rows, &self.sideways, around, cx)
            }
            _ => {
                let (shell, leads) = (around.shell.clone(), shown.open.clone());
                let chart = (shown.chart)(state);
                let chart = match around.is_wall() {
                    true => chart.fill(size(around.width - px(24.), around.height - above)),
                    false => chart.height(HEIGHT),
                };
                let to = move |marked, window: &mut Window, cx: &mut App| {
                    open(&shell, leads(marked), window, cx)
                };
                // No gadget has dots.
                chart.on_open(Some(to), |_, _, _| {})
            }
        };
        let about = about.map(|it| sprint::about(it, around, cx));
        let is_wall = around.is_wall();
        v_flex()
            .w_full()
            .when(is_wall, |it| it.h_full())
            .gap_2()
            .children(about)
            .child(match is_wall {
                true => div().flex_1().min_h_0().child(content).into_any_element(),
                false => content,
            })
            .into_any_element()
    }

    fn notes(&self) -> Vec<String> {
        let shown = self.shown.as_ref();
        shown.map_or(Vec::new(), |(_, it)| it.notes.clone())
    }

    fn has_chart(&self) -> bool {
        true
    }

    fn go_to(&mut self, _: i32) {
        self.rows += ROWS;
    }
}

/// The numbers of a chart. Too narrow for them, it scrolls sideways.
fn table(
    shown: &Shown,
    most: usize,
    sideways: &ScrollHandle,
    around: &Around,
    cx: &mut Context<GadgetFrame>,
) -> AnyElement {
    /// What the widest column has at least, and a number at most when there is little room.
    const NAME: f32 = 112.;
    const NUMBER: f32 = 96.;
    let section = &**shown.table;
    let room = around.width - px(24.);
    let is_roomy = room >= roomy(&section.columns);
    let is_here = |column: &Column| is_roomy || !column.is_extra;
    let fits = |column: &Column| {
        let width = column.width.filter(|_| !is_roomy);
        Column {
            width: width.map(|it| it.min(NUMBER)).or(column.width),
            ..column.clone()
        }
    };
    let columns = section.columns.iter().map(fits).collect::<Vec<_>>();
    let here = columns.iter().filter(|it| is_here(it));
    let needed: f32 = here.clone().map(|it| it.width.unwrap_or(NAME) + 12.).sum();
    let roles = cx.roles();
    let head = h_flex()
        .id("number-head")
        .role(Role::Row)
        .min_h_7()
        .gap_3()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(roles.text_muted)
        .border_b_1()
        .border_color(roles.line)
        .children(here.map(|column| {
            sized(column)
                .id(column.name.clone())
                .role(Role::ColumnHeader)
                .aria_label(column.name.clone())
                .child(div().w_full().child(column.name.clone()))
        }));
    let most = at_most(most, around);
    let rows = section.rows.iter().take(most).enumerate();
    let rows = rows.map(|(at, it)| row(shown, it, at, &columns, &is_here, around, cx));
    let rows: Vec<_> = rows.collect();
    let left = section.rows.len().saturating_sub(most);
    if around.is_wall() {
        return v_flex()
            .id("numbers")
            .role(Role::Table)
            .aria_label(around.title.clone())
            .size_full()
            .child(head)
            .child(fitting(rows, left, px(0.), around))
            .into_any_element();
    }
    let table = v_flex()
        .min_w(px(needed))
        .w_full()
        .child(head)
        .children(rows);
    let table = div()
        .id("numbers")
        .role(Role::Table)
        .aria_label(around.title.clone())
        .test_support()
        .w_full()
        .overflow_x_scroll()
        .track_scroll(sideways)
        .child(table);
    let is_cut = px(needed) > room;
    // Nothing else says that there is more to the right.
    let bar = is_cut.then(|| {
        let bar = Scrollbar::horizontal(sideways).mode(ScrollbarMode::Always);
        div().absolute().inset_0().child(bar)
    });
    let table = div()
        .relative()
        .w_full()
        .when(is_cut, |it| it.pb_4())
        .child(table)
        .children(bar);
    v_flex()
        .w_full()
        .items_start()
        .gap_1()
        .child(table)
        .children((left > 0).then(|| more(left.min(ROWS), "row", around, cx)))
        .into_any_element()
}

fn row(
    shown: &Shown,
    row: &Row,
    at: usize,
    columns: &[Column],
    is_here: &impl Fn(&Column) -> bool,
    around: &Around,
    cx: &mut Context<GadgetFrame>,
) -> AnyElement {
    let roles = cx.roles();
    let leads = !row.opens.is_nothing();
    let to = || {
        let (shell, table) = (around.shell.clone(), shown.table.clone());
        let of_point = shown.open.clone();
        move |window: &mut Window, cx: &mut App| {
            let row = &table.rows[at];
            let opens = match (&row.opens, row.at) {
                (Opens::Point, Some(x)) => of_point(Marked { index: at, x }),
                (opens, _) => opens.clone(),
            };
            open(&shell, opens, window, cx)
        }
    };
    let both = columns.iter().zip(&row.cells);
    let label = both.clone().filter(|(_, cell)| !cell.text.is_empty());
    let label = label.map(|(column, cell)| match column.is_number {
        true => format!("{}: {}", column.name, cell.text),
        false => cell.text.to_string(),
    });
    let label = label.collect::<Vec<_>>().join(", ");
    let cells = both.filter(|(column, _)| is_here(column)).enumerate();
    let cells = cells.map(|(n, (column, cell))| {
        let text = cell.text.clone();
        let content = match cell.look {
            Look::Link if leads => {
                let to = to();
                let id = format!("open-{at}-{n}");
                // The row would open it too.
                let to = move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut _| {
                    App::stop_propagation(cx);
                    to(window, cx);
                };
                link(id, text, around, to).into_any_element()
            }
            _ => {
                let is_long = column.can_cut(&text);
                let all = text.clone();
                div()
                    .id(("cell", n))
                    .min_w_0()
                    .truncate()
                    .when(is_long, |it| {
                        it.tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx))
                    })
                    .child(text)
                    .into_any_element()
            }
        };
        sized(column).child(content)
    });
    let to = to();
    h_flex()
        .id(SharedString::from(format!("number-row-{at}")))
        .role(Role::Row)
        .aria_label(label)
        .test_support()
        .min_h_8()
        .gap_3()
        .text_sm()
        .border_b_1()
        .border_color(roles.line)
        .when(leads, |it| {
            it.cursor_pointer()
                .hover(|it| it.bg(roles.hover))
                .on_open(move |_, window, cx| to(window, cx))
        })
        .children(cells.collect::<Vec<_>>())
        .into_any_element()
}
