//! Work items counted by two fields: one across, one down.

use std::collections::HashSet;

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, IntoElement, Pixels, Role, SharedString,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px, rems,
};
use jirst_core::dashboards::{Filled, Setup};

use super::{Around, Follow, GadgetView, at_most, behind, fitting, link, more_rows, nothing, open};
use crate::{
    dashboards::gadget::GadgetFrame,
    releases::work_items,
    reports::{
        Opens,
        pie::{name_of, several},
    },
    shell::thousands,
    theme::ActiveRoles,
    ui::name,
};

/// How many rows "Show more" adds.
const MORE: usize = 20;
/// Of the names of the rows, and of a number.
const NAME: Pixels = px(120.);
const CELL: Pixels = px(72.);

/// Where a number leads to, looked up when someone presses it.
type To = Box<dyn Fn() -> Opens>;

/// The work items of a cell, for a gadget without a query.
fn in_both(filled: &Filled, x: usize, y: usize) -> Opens {
    let Filled::Grid { grid, .. } = filled else {
        return Opens::Items(Vec::new());
    };
    let ours: HashSet<u64> = grid.xs[x].items.iter().copied().collect();
    let both = grid.ys[y].items.iter().filter(|it| ours.contains(it));
    Opens::Items(both.copied().collect())
}

#[derive(Default)]
pub struct TwoFields {
    /// On top of what someone chose.
    more: usize,
    /// The first column that shows.
    first: usize,
    notes: Vec<String>,
}

impl GadgetView for TwoFields {
    fn usual_height(&self, setup: &Setup) -> Pixels {
        px(96. + 32. * f32::from(setup.number.unwrap_or(5)))
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Grid { grid, rows, totals } = filled else {
            return div().into_any_element();
        };
        self.notes.clear();
        if grid.ys.is_empty() || grid.xs.is_empty() {
            return nothing("No work items", cx);
        }
        let setup = &around.setup;
        let names = &around.known.names;
        let across = setup.field.as_deref().unwrap_or_default();
        let down = setup.second_field.as_deref().unwrap_or_default();
        for (field, slices) in [(across, &grid.xs), (down, &grid.ys)] {
            let all: usize = slices.iter().map(|it| it.count()).sum();
            let note = several(all as f64, grid.total as f64, names.field_name(field));
            self.notes
                .extend(note.filter(|it| !self.notes.contains(it)));
        }

        // As many columns as fit. The buttons above them go to the others.
        let total = if *totals { CELL } else { px(0.) };
        let room = around.width - px(24.) - NAME - total;
        let fit = ((room / CELL).floor() as usize).max(1);
        let last = grid.xs.len().saturating_sub(fit);
        self.first = self.first.min(last);
        let columns = self.first..(self.first + fit).min(grid.xs.len());

        let (line, muted) = (cx.roles().line, cx.roles().text_muted);
        let cell = || h_flex().flex_1().min_w_0().justify_end().text_right();
        // Everything that opens a list. Nothing isn't worth a click.
        let count = |id: String, count: usize, what: String, to: To| match count {
            0 => cell()
                .id(SharedString::from(id))
                .role(Role::Cell)
                .aria_label(format!("{what}: {}", work_items(0)))
                .text_color(muted)
                .child("0"),
            _ => {
                let label = format!("{what}: {}", work_items(count));
                let text = thousands(count as u64);
                let shell = around.shell.clone();
                let to = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    open(&shell, to(), window, cx);
                };
                let link = link(id.clone(), text, around, to);
                let link = link.with(|it| it.accessibility_label(label));
                cell()
                    .id(SharedString::from(format!("{id}-cell")))
                    .role(Role::Cell)
                    .child(link)
            }
        };
        let known = |to: Opens| -> To { Box::new(move || to.clone()) };
        let row = |id: String| {
            h_flex()
                .id(SharedString::from(id))
                .role(Role::Row)
                .test_support()
                .min_h_8()
                .gap_2()
                .border_b_1()
                .border_color(line)
        };
        let title = |text: SharedString| {
            div()
                .flex_shrink_0()
                .w(rems((NAME - px(8.)) / px(16.)))
                .child(name("row-name", text))
        };
        let header = |at: usize, text: SharedString| {
            cell()
                .id(("grid-column", at))
                .role(Role::ColumnHeader)
                .aria_label(text.clone())
                .child(name("column-name", text))
        };
        let head = row("grid-head".into())
            .text_xs()
            .text_color(muted)
            .font_weight(FontWeight::SEMIBOLD)
            .child(title(names.field_name(down).to_string().into()))
            .children(
                columns
                    .clone()
                    .map(|x| header(x, name_of(&grid.xs[x], across))),
            )
            .when(*totals, |it| it.child(header(usize::MAX, "Total".into())));

        let most = at_most((*rows).max(1) + self.more, around);
        let body = grid.ys.iter().take(most).enumerate().map(|(y, slice)| {
            let own = name_of(slice, down);
            let cells = columns.clone().map(|x| {
                let here = grid.cells[y][x];
                let what = format!("{}, {own}", name_of(&grid.xs[x], across));
                let to = match around.jql.is_some() {
                    true => known(behind(around, &grid.jql(x, y), &[])),
                    false => {
                        let content = around.content.clone();
                        Box::new(move || in_both(&content.filled, x, y))
                    }
                };
                count(format!("grid-{y}-{x}"), here, what, to)
            });
            let cells: Vec<_> = cells.collect();
            let all = totals.then(|| {
                let to = behind(around, &slice.jql, &slice.items);
                count(
                    format!("grid-{y}-all"),
                    slice.count(),
                    own.to_string(),
                    known(to),
                )
                .font_weight(FontWeight::SEMIBOLD)
            });
            row(format!("grid-row-{y}"))
                .aria_label(own.clone())
                .child(title(own))
                .children(cells)
                .children(all)
                .into_any_element()
        });
        let body: Vec<_> = body.collect();
        // Lower than this, a row says more, or how many there are.
        let has_foot = *totals && (!around.is_wall() || around.height >= px(220.));
        let foot = has_foot.then(|| {
            let cells = columns.clone().map(|x| {
                let slice = &grid.xs[x];
                let to = behind(around, &slice.jql, &slice.items);
                let what = name_of(slice, across).to_string();
                count(format!("grid-all-{x}"), slice.count(), what, known(to))
            });
            let everything = around.everything(grid.ys.iter().map(|it| &it.items[..]));
            let all = count(
                "grid-all".into(),
                grid.total,
                "Total".into(),
                known(everything),
            );
            row("grid-foot".into())
                .font_weight(FontWeight::SEMIBOLD)
                .child(title("Total".into()))
                .children(cells.collect::<Vec<_>>())
                .child(all)
        });

        let step = |id: &'static str, icon, label: &'static str, to: Option<usize>| {
            let button = Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .disabled(to.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(to) = to {
                        this.with_view(|view| view.go_to(to as i32), cx);
                    }
                }));
            Follow::new(id, button, around)
        };
        let across_name = names.field_name(across).to_string();
        let is_wall = around.is_wall();
        let pages = (last > 0).then(|| {
            let back = (self.first > 0).then(|| self.first.saturating_sub(fit));
            let next = (self.first < last).then(|| (self.first + fit).min(last));
            let range = format!(
                "{}–{} of {}",
                columns.start + 1,
                columns.end,
                thousands(grid.xs.len() as u64)
            );
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .child(
                    div()
                        .id("columns")
                        .aria_label(range.clone())
                        .test_support()
                        .child(range),
                )
                .when(!is_wall, |it| {
                    let back = step(
                        "previous-columns",
                        IconName::ChevronLeft,
                        "Previous columns",
                        back,
                    );
                    let next = step("next-columns", IconName::ChevronRight, "Next columns", next);
                    it.child(back).child(next)
                })
        });
        let above = h_flex()
            .min_h_5()
            .gap_2()
            .justify_between()
            .text_xs()
            .text_color(muted)
            .child(div().min_w_0().child(name("across", across_name)))
            .children(pages);
        let left = grid.ys.len().saturating_sub(most);
        let table = v_flex()
            .id("grid")
            .role(Role::Table)
            .aria_label(around.title.clone())
            .w_full()
            .child(head);
        let table = match is_wall {
            true => table
                .flex_1()
                .min_h_0()
                .child(fitting(body, left, px(0.), around)),
            false => table.children(body),
        };
        v_flex()
            .w_full()
            .when(is_wall, |it| it.h_full())
            .items_start()
            .gap_1()
            .text_sm()
            .child(above.w_full())
            .child(table.children(foot))
            .children((left > 0 && !is_wall).then(|| {
                // Below 0, because the others are columns.
                more_rows(left.min(MORE), "row", -1, around, cx)
            }))
            .into_any_element()
    }

    fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }

    fn go_to(&mut self, to: i32) {
        match usize::try_from(to) {
            Ok(column) => self.first = column,
            Err(_) => self.more += MORE,
        }
    }
}
