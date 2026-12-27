//! Work items in a table, a page at a time.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::{
    AnyElement, Context, Entity, IntoElement, Pixels, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::dashboards::{Filled, Setup};

use super::{Around, Follow, GadgetSize, GadgetView, MOST_ON_WALL, nothing, to_all_work};
use crate::{
    dashboards::gadget::GadgetFrame,
    shell::thousands,
    table::{self, ItemRow, ItemTable, ItemTableEvent, WORK},
    theme::ActiveRoles,
    wallboard::layout::Fits,
};

type Sort = Option<(String, bool)>;

#[derive(Default)]
pub struct Table {
    table: Option<(Entity<ItemTable>, [Subscription; 2])>,
    /// What someone did with the columns, for as long as the dashboard is open.
    chosen: Rc<RefCell<Option<table::Setup>>>,
    page: usize,
    /// The version, page and order of the rows that are in the table.
    shown: Option<(u64, usize, Sort)>,
}

/// The type, key and summary share a column here.
fn columns(all: &[String]) -> Vec<String> {
    let mut columns: Vec<String> = Vec::new();
    for field in all {
        let field = match &**field {
            "issuetype" | "issuekey" | "summary" => WORK,
            field => field,
        };
        if !columns.iter().any(|it| it == field) {
            columns.push(field.into());
        }
    }
    if !columns.iter().any(|it| it == WORK) {
        columns.insert(0, WORK.into());
    }
    columns.truncate(table::MOST_COLUMNS);
    columns
}

impl Table {
    fn table(
        &mut self,
        around: &Around,
        window: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> Entity<ItemTable> {
        if let Some((table, _)) = &self.table {
            return table.clone();
        }
        let table = cx.new(|cx| {
            let table = ItemTable::new(around.title.clone(), window, cx);
            match around.is_in_text {
                true => table.whole(),
                false => table,
            }
        });
        let (shell, chosen) = (around.shell.clone(), self.chosen.clone());
        let listening = cx.subscribe_in(&table, window, move |_, _, event, window, cx| {
            match event {
                ItemTableEvent::Open(key) => {
                    let (shell, key) = (shell.clone(), key.clone());
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.open_key(&key, window, cx));
                    });
                }
                ItemTableEvent::SetUp(setup) => {
                    *chosen.borrow_mut() = Some(setup.clone());
                    cx.notify();
                }
                // Nothing in it can be changed here.
                ItemTableEvent::Edit { .. } | ItemTableEvent::Remove(_) => {}
            }
        });
        // The keyboard goes through the rows on its own.
        let state = table.read(cx).state.clone();
        let (shown, mut last) = (table.clone(), None);
        let following = cx.observe_in(&state, window, move |_, _, window, cx| {
            let row = shown.read(cx).cursor(cx);
            if std::mem::replace(&mut last, row.map(|(at, _)| at)) == row.map(|(at, _)| at)
                || !window.last_input_was_keyboard()
            {
                return;
            }
            if let Some((_, bounds)) = row {
                cx.defer_in(window, move |this, _, cx| this.reveal(bounds, cx));
            }
        });
        self.table = Some((table.clone(), [listening, following]));
        table
    }
}

impl GadgetView for Table {
    fn usual_height(&self, setup: &Setup) -> Pixels {
        px(28. + 32. * f32::from(setup.number.unwrap_or(10)) + 32.)
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        window: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Table {
            results,
            rows,
            columns: wanted,
        } = filled
        else {
            return div().into_any_element();
        };
        let (index, names) = (&around.known.index, &around.known.names);
        let found = results.ids.iter().filter_map(|id| index.item(*id));
        let found: Vec<_> = found.collect();
        if found.is_empty() {
            return match results.ids.is_empty() {
                true => nothing("No work items", cx),
                false => nothing("None of these work items are copied yet", cx),
            };
        }
        let per_page = (*rows).max(1);
        let last = (found.len() - 1) / per_page;
        self.page = self.page.min(last);
        let (first, end) = (
            self.page * per_page,
            ((self.page + 1) * per_page).min(found.len()),
        );
        let columns = columns(wanted);
        let has_same = |it: &table::Setup| {
            let same = it.columns.iter().filter(|it| columns.contains(it));
            it.columns.len() == columns.len() && same.count() == columns.len()
        };
        let chosen = self.chosen.borrow().clone().filter(has_same);
        let setup = chosen.unwrap_or_else(|| table::Setup {
            columns: columns.clone(),
            ..table::Setup::default()
        });
        let title = |field: &String| -> SharedString {
            match &**field {
                WORK => "Work".into(),
                field => names.field_name(field).to_string().into(),
            }
        };
        let titles = setup.columns.iter();
        let titles: HashMap<_, _> = titles.map(|it| (it.clone(), title(it))).collect();
        if around.size == GadgetSize::Wallboard {
            let time = names.work_time();
            let part = found.iter().take(MOST_ON_WALL);
            let part = part
                .map(|it| ItemRow::new(it, &setup, names, &time))
                .collect();
            let rows = table::to_look_at(&setup, &titles, part, (around.width, around.scale), cx);
            let more = found.len().saturating_sub(MOST_ON_WALL);
            let rows = Fits::rows(rows, px(0.)).with_head();
            return rows.with_more(more).into_any_element();
        }
        let table = self.table(around, window, cx);
        let now = Some((around.version, self.page, setup.sort.clone()));
        if self.shown != now {
            // Only sorted rows need all of them.
            let (part, page) = match setup.sort {
                Some(_) => (&found[..], first..end),
                None => (&found[first..end], 0..end - first),
            };
            let time = names.work_time();
            let part = part.iter();
            let part = part.map(|it| ItemRow::new(it, &setup, names, &time));
            let part = part.collect();
            table.update(cx, |table, cx| {
                table.show_page(page, cx);
                table.show(setup, titles, part, cx);
            });
            self.shown = now;
        }
        let total = match found.len() {
            1 => "1 work item".to_string(),
            count => format!("{} work items", thousands(count as u64)),
        };
        let jql = around.jql.clone().unwrap_or_default();
        let total = to_all_work("total", total, jql, None, around);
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
        let pages = (last > 0).then(|| {
            let back = step(
                "previous-page",
                IconName::ChevronLeft,
                "Previous page",
                self.page.checked_sub(1),
            );
            let next = Some(self.page + 1).filter(|it| *it <= last);
            let next = step("next-page", IconName::ChevronRight, "Next page", next);
            let range = format!("{}–{end}", first + 1);
            h_flex()
                .gap_1()
                .child(
                    div()
                        .id("range")
                        .aria_label(range.clone())
                        .test_support()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(range),
                )
                .child(back)
                .child(next)
        });
        v_flex()
            .gap_1()
            .child(table)
            .child(
                h_flex()
                    .h_6()
                    .justify_between()
                    .child(total)
                    .children(pages),
            )
            .into_any_element()
    }

    fn go_to(&mut self, page: i32) {
        self.page = page.max(0) as usize;
    }
}
