//! A database, one of its entries, or one of its views inside a page: a table with the first rows.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, Context, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    prelude::*,
};
use jirst_core::{
    adf::{Block, Cell, Inline, Look},
    wiki::{
        Asked, WikiCommand,
        databases::{Database, Shown},
        macros::{DatabasePart, Inside},
    },
};

use super::{MacroView, Ready};
use crate::{
    panel::rich_text::Open,
    shell::thousands,
    theme::ActiveRoles,
    ui,
    wiki::database::{
        cell::{on_one_line, words},
        computer_zone,
    },
};

/// How many entries there are, when that isn't what shows.
fn more(count: usize, shown: usize) -> Option<String> {
    (count > shown).then(|| {
        let count = thousands(count as u64);
        format!("These are the first {shown} of {count} entries.")
    })
}

fn table(database: &Database, shown: &Shown, zone: chrono_tz::Tz) -> Block {
    let cell = |text: &str, header: bool| Cell {
        header,
        columns: 1,
        rows: 1,
        colour: None,
        blocks: vec![Block::paragraph(vec![Inline::Text {
            text: on_one_line(text).to_string(),
            marks: Default::default(),
        }])],
    };
    let head = shown.fields.iter().map(|it| cell(&it.name, true));
    let rows = shown.entries.iter().map(|entry| {
        let cells = shown.fields.iter();
        let cells = cells.map(|it| cell(&words(database, it, entry.value(&it.id), zone), false));
        cells.collect()
    });
    Block::Table {
        rows: [head.collect()].into_iter().chain(rows).collect(),
        numbered: false,
        widths: Vec::new(),
        id: None,
        look: Look::default(),
    }
}

pub fn ready(it: Arc<Inside>) -> Ready {
    let rows = match &it.part {
        DatabasePart::Rows {
            database, shown, ..
        } if !shown.entries.is_empty() && !shown.fields.is_empty() => {
            Some([table(database, shown, computer_zone().unwrap_or(it.zone))].into())
        }
        _ => None,
    };
    Ready::Database(it, rows)
}

impl MacroView {
    pub(super) fn draw_database(
        &mut self,
        it: &Arc<Inside>,
        rows: Option<&Rc<[Block]>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Only the page that someone opens is asked by itself.
        let works = self.works.read(cx);
        let asks = Some((it.id, works.returns));
        let cant = match works.is_signed_out {
            true => Some(Asked::SignIn),
            false => works.cant_open.get(&it.id).cloned(),
        };
        let shell = works.shell.clone();
        if self.asked_for != asks {
            self.asked_for = asks;
            let id = it.id;
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, _| {
                    if let Some(sync) = shell.sync.as_ref().and_then(|it| it.wiki()) {
                        sync.look(WikiCommand::Database(id));
                    }
                });
            });
        }
        let title = SharedString::from(match it.title.trim() {
            "" => "Untitled database",
            title => title,
        });
        let rows = rows.map(|it| self.text("rows", it.clone()));
        let note: Option<SharedString> = match &it.part {
            DatabasePart::Rows { shown, count, .. } => match shown.entries.len() {
                _ if shown.unread > 0 => {
                    Some("Jirst can't read all of its entries. Open it to see more.".into())
                }
                0 => Some("It has no entries yet.".into()),
                drawn => more(*count, drawn).map(SharedString::from),
            },
            DatabasePart::NotAsked => Some(match &cant {
                None => "Getting the entries…".into(),
                Some(Asked::Offline) => "Its entries come as soon as there is a connection.".into(),
                Some(why) => format!("Jirst can't get its entries. {why}.").into(),
            }),
            DatabasePart::NeverOpened => {
                let text = "Open it once in the browser, then it is here.";
                Some(text.into())
            }
            DatabasePart::NoEntry => {
                let text = "The entry that this showed isn't in the database.";
                Some(text.into())
            }
        };
        let is_never = matches!(it.part, DatabasePart::NeverOpened);
        let view = it.view.as_ref().filter(|_| rows.is_some()).map(|view| {
            let text = format!("The view {view} has filters that Confluence doesn't share.");
            self.note("view-not-shared", text, cx)
        });
        let note = note.map(|it| self.note("database-note", it, cx));
        let (around, url) = (self.around.clone(), SharedString::from(it.url.clone()));
        let open = Button::new("open-database")
            .ghost()
            .small()
            .label("Open")
            .accessibility_label(format!("Open {title}"))
            .on_click(move |_, window, cx| (around.open)(&Open::Link(url.clone()), window, cx));
        let browser = is_never.then(|| {
            let url = it.url.clone();
            Button::new("database-in-browser")
                .small()
                .icon(IconName::ExternalLink)
                .label("Open in browser")
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let head = h_flex()
            .w_full()
            .gap_1p5()
            .child(
                Icon::new(IconName::Database)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(cx.roles().text_muted),
            )
            .child(
                gpui_kit::div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .child(ui::name("database-title", title.clone())),
            )
            .child(open);
        v_flex()
            .id("database-in-page")
            .role(Role::Group)
            .aria_label(format!("Database {title}"))
            .test_support()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_1()
            .child(head)
            .children(rows.map(|it| gpui_kit::div().w_full().min_w_0().child(it)))
            .children(view)
            .children(note)
            .children(browser)
            .into_any_element()
    }
}
