//! Getting entries out: a CSV file, a web page, or a table on the clipboard.

use std::{env, io::Write, path::PathBuf};

use chrono::Utc;
use gpui_kit::{
    Context, IntoElement, Window,
    assets::IconName,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
};
use jirst_core::{
    files::{downloads, safe_name, write_whole},
    wiki::databases::{Shown, View, csv, html},
};

use super::{DatabaseView, cell::on_one_line};
use crate::{
    all_work::export::{LONGEST_NAME, exported, why_not_written, with_one_of},
    editor::clipboard,
    message::Notification,
    shell::thousands,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Csv,
    Html,
}

impl Kind {
    /// The first one is for a name without an ending.
    fn endings(self) -> &'static [&'static str] {
        match self {
            Kind::Csv => &["csv", "txt"],
            Kind::Html => &["html", "htm"],
        }
    }
}

fn entries(count: usize) -> String {
    match count {
        1 => "1 entry".into(),
        count => format!("{} entries", thousands(count as u64)),
    }
}

/// What isn't in what someone takes along, as the line below the entries says it.
pub(super) fn missing(shown: &Shown) -> String {
    let mut all = String::new();
    if shown.unread > 0 {
        let unread = entries(shown.unread);
        all += &format!(". Without {unread} that Jirst can't read");
    }
    if shown.unsure > 0 {
        let unsure = entries(shown.unsure);
        all += &format!(". A filter wasn't sure about {unsure}, so they aren't in it");
    }
    all
}

impl DatabaseView {
    /// Asks where, and writes what shows, or all fields of all entries.
    pub fn export(&mut self, kind: Kind, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish(cx) {
            return;
        }
        let (database, zone) = (self.database.clone(), self.data.zone);
        let shown = match all {
            true => View::default().apply(&database, zone),
            false => self.data.shown.clone(),
        };
        let name = &self.title[..self.title.floor_char_boundary(LONGEST_NAME)];
        let today = Utc::now().with_timezone(&zone).date_naive();
        let name = safe_name(&format!(
            "{} {today}.{}",
            name.trim_end(),
            kind.endings()[0]
        ));
        let folder = downloads().or_else(env::home_dir);
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&name));
        let shell = self.data.ways.shell.clone();
        // Someone who goes elsewhere still gets the file.
        window
            .spawn(cx, async move |cx| {
                let path = match asking.await {
                    Ok(Ok(Some(path))) => with_one_of(path, kind.endings()),
                    // Someone cancelled it.
                    Ok(Ok(None)) | Err(_) => return,
                    Ok(Err(error)) => Err(error.to_string()),
                };
                let (count, missing) = (shown.entries.len(), missing(&shown));
                let written = match path {
                    Ok(path) => {
                        let writing = cx.background_spawn(async move {
                            let written = write_whole(&path, |out| match kind {
                                Kind::Csv => csv(out, &database, &shown, zone),
                                Kind::Html => {
                                    out.write_all(html(&database, &shown, zone).as_bytes())
                                }
                            });
                            written.map(|()| path).map_err(|it| why_not_written(&it))
                        });
                        writing.await
                    }
                    Err(why) => Err(why),
                };
                let said = match written {
                    Ok(path) => {
                        let name = path.file_name().unwrap_or_default().display().to_string();
                        let note = exported(entries(count), format!("{name}{missing}"), Some(path));
                        // Someone has to have the time to read that it isn't everything.
                        note.autohide(missing.is_empty())
                    }
                    // Someone can be doing something else, and has to know that there is nothing.
                    Err(why) => Notification::error(why)
                        .title("The file isn't saved")
                        .stays(),
                };
                let _ = shell.update(cx, |shell, cx| shell.notify(said, cx));
            })
            .detach();
    }

    pub(super) fn export_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        Button::new("export")
            .ghost()
            .small()
            .icon(IconName::Download)
            .tooltip("Export")
            .accessibility_label("Export")
            .dropdown_menu(move |menu, _, _| {
                let file = |label: &'static str, kind: Kind, all: bool| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.export(kind, all, window, cx));
                    })
                };
                let copy = {
                    let this = this.clone();
                    PopupMenuItem::new("Copy this view").on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.copy_all(cx));
                    })
                };
                menu.item(file("CSV, this view", Kind::Csv, false))
                    .item(file("CSV, everything", Kind::Csv, true))
                    .separator()
                    .item(file("Web page (HTML), this view", Kind::Html, false))
                    .item(file("Web page (HTML), everything", Kind::Html, true))
                    .separator()
                    .item(copy)
            })
    }

    /// Copies what shows as a table, for a page or a spreadsheet.
    pub fn copy_all(&mut self, cx: &mut Context<Self>) {
        if !self.finish(cx) {
            return;
        }
        let shown = &self.data.shown;
        let line = |cells: Vec<String>| cells.join("\t");
        let mut lines = vec![line(
            shown
                .fields
                .iter()
                .map(|it| on_one_line(&it.name).to_string())
                .collect(),
        )];
        lines.extend(shown.entries.iter().map(|entry| {
            let cells = shown.fields.iter();
            line(
                cells
                    .map(|it| on_one_line(&self.data.words(it, entry)).to_string())
                    .collect(),
            )
        }));
        clipboard::write(
            &lines.join("\n"),
            &html(&self.database, shown, self.data.zone),
            cx,
        );
        let count = entries(shown.entries.len());
        self.say(format!("Copied {count}{}", missing(shown)), cx);
    }

    /// Copies the cell that the keyboard is at.
    pub(super) fn copy_cell(&mut self, cx: &mut Context<Self>) {
        let rows = self.table.read(cx).delegate();
        let Some((row, column)) = rows.chosen else {
            return;
        };
        let shown = &self.data.shown;
        let Some(entry) = shown.entries.get(row) else {
            return;
        };
        let field = column.checked_sub(1).and_then(|it| shown.fields.get(it));
        let text = match field {
            Some(field) => self.data.words(field, entry),
            None => self.data.title(entry).to_string(),
        };
        self.copy_text(text, "Copied the value", cx);
    }
}
