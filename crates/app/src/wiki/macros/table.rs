//! A report as a table, which sorts by a press on a heading and has pages.

use std::{cmp::Ordering, rc::Rc};

use gpui_kit::{
    AnyElement, Context, FontWeight, Role, ScrollHandle, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::{Scrollbar, ScrollbarMode},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::macros::{Cell, Table, TableRow, written},
};

use super::{MacroView, Ready};
use crate::{
    panel::{
        date_text,
        rich_text::{AtBottom, cell},
        time_text,
    },
    shell::{Shell, thousands},
    theme::ActiveRoles,
    ui::{name, person},
    wiki::links::with_shell,
};

/// How many rows a page has.
const PAGE: usize = 20;
/// The narrowest a column gets. With less room the table scrolls sideways.
const COLUMN: f32 = 110.;

/// What someone did with a table.
#[derive(Default)]
pub struct TablePart {
    /// The column, and whether it goes down. Without one it is the order of the macro.
    sort: Option<(usize, bool)>,
    page: usize,
    /// The rows in that order, and of which table.
    order: Option<(Rc<Ready>, Rc<[usize]>)>,
    scroll: ScrollHandle,
}

/// Empty cells come last, whichever way it goes.
fn compare(one: &Cell, other: &Cell, is_down: bool) -> Ordering {
    let turn = |order: Ordering| if is_down { order.reverse() } else { order };
    let words = |it: &Cell| match it {
        Cell::Title(text) => Some(text.to_lowercase()),
        Cell::Person(by) => by.as_ref()?.name.as_ref().map(|it| it.to_lowercase()),
        Cell::Text(blocks) => Some(super::words(blocks).to_lowercase()).filter(|it| !it.is_empty()),
        _ => None,
    };
    match (one, other) {
        (Cell::Number(one), Cell::Number(other)) => turn(one.cmp(other)),
        (Cell::Amount { value: one, .. }, Cell::Amount { value: other, .. }) => {
            match (one, other) {
                (Some(one), Some(other)) => turn(one.total_cmp(other)),
                (one, other) => one.is_none().cmp(&other.is_none()),
            }
        }
        (Cell::When(Some(one)), Cell::When(Some(other))) => turn(one.cmp(other)),
        (Cell::When(one), Cell::When(other)) => one.is_none().cmp(&other.is_none()),
        _ => match (words(one), words(other)) {
            (Some(one), Some(other)) => turn(one.cmp(&other)),
            (one, other) => one.is_none().cmp(&other.is_none()),
        },
    }
}

/// The places of the rows in this order.
fn sorted(rows: &[TableRow], sort: Option<(usize, bool)>) -> Vec<usize> {
    let mut all: Vec<usize> = (0..rows.len()).collect();
    if let Some((column, is_down)) = sort {
        all.sort_by(|one, other| {
            let cells = (rows[*one].cells.get(column), rows[*other].cells.get(column));
            match cells {
                (Some(one), Some(other)) => compare(one, other, is_down),
                _ => Ordering::Equal,
            }
        });
    }
    all
}

impl MacroView {
    pub(super) fn draw_table(
        &mut self,
        of: &Rc<Ready>,
        table: &Table,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if table.rows.is_empty() {
            return v_flex()
                .gap_1()
                .child(self.note("nothing", table.empty, cx))
                .children(table.gaps.map(|it| self.note("gaps", it, cx)))
                .into_any_element();
        }
        let roles = cx.roles();
        let count = table.rows.len();
        let last = (count - 1) / PAGE;
        // It can be shorter than the last time.
        self.table.page = self.table.page.min(last);
        let (page, sort) = (self.table.page, self.table.sort);
        let known = self.table.order.as_ref().filter(|it| Rc::ptr_eq(&it.0, of));
        let order = match known {
            Some((_, order)) => order.clone(),
            None => {
                let order: Rc<[usize]> = sorted(&table.rows, sort).into();
                self.table.order = Some((of.clone(), order.clone()));
                order
            }
        };
        let columns = table.columns.len().max(1);
        let grow = |column: usize| if column == 0 { 2. } else { 1. };
        let sized = |it: gpui_kit::Div, column: usize| {
            it.flex_grow(grow(column))
                .flex_basis(px(0.))
                .min_w(px(COLUMN * grow(column)))
        };
        let heads = table.columns.iter().enumerate().map(|(at, title)| {
            let way = sort.filter(|it| it.0 == at).map(|it| it.1);
            let said = match way {
                Some(true) => format!("{title}, sorted from high to low"),
                Some(false) => format!("{title}, sorted from low to high"),
                None => format!("Sort by {title}"),
            };
            let icon = match way {
                Some(true) => IconName::ArrowDown,
                Some(false) => IconName::ArrowUp,
                None => IconName::ChevronsUpDown,
            };
            let button = Button::new(("sort", at))
                .ghost()
                .xsmall()
                .label(title.clone())
                .accessibility_label(said)
                // Always there, so that nothing moves.
                .child(Icon::new(icon).size_3())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.table.sort = match this.table.sort {
                        Some((now, is_down)) if now == at => Some((at, !is_down)),
                        _ => Some((at, false)),
                    };
                    (this.table.page, this.table.order) = (0, None);
                    cx.notify();
                }));
            sized(cell(true, cx), at)
                .id(("report-column", at))
                .role(Role::ColumnHeader)
                .aria_label(title.clone())
                .test_support()
                .child(h_flex().child(button))
        });
        let heads: Vec<_> = heads.collect();
        let head = h_flex()
            .id("report-head")
            .role(Role::Row)
            .items_stretch()
            .children(heads);
        let shown = order.iter().skip(page * PAGE).take(PAGE);
        let rows = shown.map(|at| {
            let row = &table.rows[*at];
            let cells = row.cells.iter().enumerate().map(|(column, it)| {
                let id = at * columns + column;
                sized(cell(false, cx), column)
                    .id(("report-cell", id))
                    .role(Role::Cell)
                    .child(self.cell(id, it, row, cx))
            });
            h_flex()
                .id(("report-row", *at))
                .role(Role::Row)
                .test_support()
                .items_stretch()
                .children(cells.collect::<Vec<_>>())
        });
        let rows: Vec<_> = rows.collect();
        let width = COLUMN * (columns as f32 + 1.);
        let body = v_flex()
            .min_w(px(width))
            .border_t_1()
            .border_l_1()
            .border_color(roles.line)
            .child(head)
            .children(rows);
        let from = page * PAGE + 1;
        let to = (from + PAGE - 1).min(count);
        let turn = |id: &'static str, icon, label: &'static str, to: Option<usize>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .disabled(to.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(to) = to {
                        this.table.page = to;
                        cx.notify();
                    }
                }))
        };
        let pager = (last > 0).then(|| {
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(roles.text_muted)
                .child(turn(
                    "report-previous",
                    IconName::ChevronLeft,
                    "Previous page",
                    page.checked_sub(1),
                ))
                .child(format!("{from} to {to} of {count}"))
                .child(turn(
                    "report-next",
                    IconName::ChevronRight,
                    "Next page",
                    (page < last).then_some(page + 1),
                ))
        });
        // Always there when the table is too wide, or nobody knows of the other columns.
        let across = Scrollbar::horizontal(&self.table.scroll)
            .id("report-across")
            .viewport_from_layout()
            .mode(ScrollbarMode::Always);
        let across = div().absolute().inset_0().child(across);
        let more = if table.more {
            ", and there are more"
        } else {
            ""
        };
        let items = if count == 1 { "item" } else { "items" };
        v_flex()
            .id("report")
            .role(Role::Table)
            .aria_label(format!("{}, {count} {items}{more}", table.name))
            .test_support()
            .w_full()
            .gap_1()
            .text_sm()
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id("report-scroll")
                            .w_full()
                            .overflow_x_scroll()
                            // The wheel is for the whole page. Shift turns it sideways.
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.table.scroll)
                            .child(body),
                    )
                    .child(AtBottom(across.into_any_element())),
            )
            .children(pager)
            .children(table.more.then(|| self.find_more(table, cx)))
            .children(table.gaps.map(|it| self.note("gaps", it, cx)))
            .into_any_element()
    }

    /// The whole list, on the page "Search".
    fn find_more(&self, table: &Table, cx: &Context<Self>) -> AnyElement {
        let shell = self.works.read(cx).shell.clone();
        let search = table.search.clone();
        let button = Button::new("report-more")
            .ghost()
            .small()
            .label("Find more results")
            .on_click(move |_, window, cx| {
                let search = search.clone();
                let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.open_search(Some(search), window, cx);
                };
                with_shell(&shell, act, window, cx);
            });
        h_flex().ml(px(-8.)).child(button).into_any_element()
    }

    fn cell(&self, id: usize, it: &Cell, row: &TableRow, cx: &Context<Self>) -> AnyElement {
        match it {
            Cell::Title(title) => {
                let marks = Marks {
                    link: (!row.address.is_empty()).then(|| row.address.clone()),
                    ..Marks::default()
                };
                let title = Inline::Text {
                    text: title.clone(),
                    marks,
                };
                self.text(("cell", id), [Block::paragraph(vec![title])].into())
                    .into_any_element()
            }
            Cell::Person(None) => div().into_any_element(),
            Cell::Person(Some(by)) => {
                let icon = person(by.name.clone().map(Into::into), cx).of(Some(by.id.clone()));
                h_flex()
                    .id(("person", id))
                    .min_w_0()
                    .gap_1p5()
                    .child(icon.tiny())
                    .child(name("person-name", by.words().to_string()))
                    .into_any_element()
            }
            Cell::When(None) => div().into_any_element(),
            Cell::When(Some(at)) => {
                let exact = SharedString::from(time_text(*at));
                div()
                    .id(("when", id))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(exact.clone()).build(window, cx)
                    })
                    .child(date_text(*at))
                    .into_any_element()
            }
            Cell::Number(number) => div()
                .font_weight(FontWeight::NORMAL)
                .text_right()
                .child(thousands(*number))
                .into_any_element(),
            Cell::Amount { value, unit } => div()
                .font_weight(FontWeight::NORMAL)
                .text_right()
                .children(value.map(|it| written(it, unit.as_deref())))
                .into_any_element(),
            Cell::Text(blocks) => self
                .text(("cell", id), blocks.clone().into())
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, Utc};
    use jirst_core::wiki::macros::Person;

    use super::*;

    #[test]
    fn sorts_by_what_it_is() {
        let now = Utc::now();
        let row = |id: u64, title: &str, likes: u64, days: Option<i64>, by: Option<&str>| {
            let by = by.map(|name| Person {
                id: name.into(),
                name: Some(name.into()),
            });
            let at = days.map(|days| now - TimeDelta::days(days));
            TableRow {
                id,
                address: String::new(),
                cells: vec![
                    Cell::Title(title.into()),
                    Cell::Number(likes),
                    Cell::When(at),
                    Cell::Person(by),
                ],
            }
        };
        let rows = [
            row(1, "beta", 9, Some(3), Some("Sam")),
            row(2, "Alpha", 10, None, None),
            row(3, "gamma", 2, Some(1), Some("kim")),
        ];
        let ids = |sort| -> Vec<u64> {
            let order = sorted(&rows, sort).into_iter();
            order.map(|at| rows[at].id).collect()
        };
        assert_eq!(ids(None), [1, 2, 3]);
        assert_eq!(ids(Some((0, false))), [2, 1, 3]);
        assert_eq!(ids(Some((1, false))), [3, 1, 2]);
        assert_eq!(ids(Some((1, true))), [2, 1, 3]);
        // One without a day or a person is last both ways.
        assert_eq!(ids(Some((2, false))), [1, 3, 2]);
        assert_eq!(ids(Some((2, true))), [3, 1, 2]);
        assert_eq!(ids(Some((3, false))), [3, 1, 2]);
        assert_eq!(ids(Some((3, true))), [1, 3, 2]);
    }
}
