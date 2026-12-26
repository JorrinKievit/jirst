//! What someone sees of a plan as a file: the rows as CSV, and the bars as a picture.

use std::{
    collections::{HashMap, HashSet},
    env, io,
    path::PathBuf,
    sync::Arc,
};

use chrono::Utc;
use gpui_kit::{
    Context, IntoElement, Window,
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
};
use jirst_core::{
    files::{downloads, safe_name, write_whole},
    jql::Names,
    model::{RefKind, Reference},
    plan::Opened,
    query::write_csv,
    rows::Row,
    session::Session,
    store::Store,
};
use serde_json::{Value, json};

use super::{PlanScreen, name_of};
use crate::{
    all_work::{
        export::{End, LONGEST_NAME, THESE, only, said, why_not_written, with_ending},
        tree::WORK,
    },
    board::card::shown_key,
    shell::Reader,
};

/// Everything that writing needs, so the screen can go on.
struct Job {
    session: Session,
    reader: Reader,
    opened: Arc<Opened>,
    /// The texts that aren't in a field.
    cells: Vec<(String, HashMap<u64, String>)>,
    ids: Vec<u64>,
    columns: Vec<Reference>,
}

/// A column that is no field of the site.
pub(super) fn field(id: &str, name: &str) -> Reference {
    Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"schema": {"type": "string"}}),
    }
}

impl Job {
    fn run(self, path: PathBuf) -> End {
        let mut count = 0;
        let written = self.reader.read(|| {
            let store = Store::open(&self.session.db_path, &self.session.db_key);
            let store = store.map_err(io::Error::other)?;
            let me = &self.session.account.account_id;
            let names = Names::load(&store, me).map_err(io::Error::other)?;
            let mut failed = None;
            let written = write_whole(&path, |out| {
                let items = self.ids.iter().map_while(|id| {
                    let item = self.opened.item(&store, *id);
                    item.map_err(|error| failed = Some(io::Error::other(error)))
                        .ok()
                });
                // Someone can have deleted one meanwhile.
                let items = items.flatten().map(|mut item| {
                    count += 1;
                    item.key = shown_key(&item.key).to_string();
                    for (column, all) in &self.cells {
                        if let Some(text) = all.get(&item.id) {
                            item.fields[column.as_str()] = Value::String(text.clone());
                        }
                    }
                    item
                });
                write_csv(out, items, &self.columns, &names)?;
                // The lines end when something goes wrong, and then they aren't all of them.
                failed.take().map_or(Ok(()), Err)
            });
            written.map(|_| count)
        });
        match written {
            Some(Ok(count)) => End::Saved(count, 0),
            Some(Err(error)) => End::Failed(why_not_written(&error)),
            // Someone signed out.
            None => End::Stopped,
        }
    }
}

impl PlanScreen {
    /// The name of the plan and of its scenario, when there is more than one.
    fn title(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        match plan.scenarios.len() {
            0 | 1 => plan.name.clone(),
            _ => self.picture_name(),
        }
    }

    /// A picture goes to other people, so it always says which scenario it is.
    pub(super) fn picture_name(&self) -> String {
        let plan = self.plan.as_ref();
        plan.map_or(String::new(), |plan| {
            format!("{}, {}", plan.name, name_of(plan, plan.open))
        })
    }

    fn export_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.picture_name();
        self.chart
            .update(cx, |chart, cx| chart.ask_export(name, window, cx));
    }

    /// Asks where, and writes the selected rows there, or else every row on the screen.
    fn export_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(opened), Some(shell)) = (self.opened.clone(), self.shell.upgrade()) else {
            return;
        };
        let table = self.table.read(cx);
        let mut ids = table.selected(cx);
        if ids.is_empty() {
            // One can be in several groups.
            let mut seen = HashSet::new();
            let rows = self.shown.iter().filter_map(|row| match row {
                Row::Item { id, .. } => Some(*id),
                _ => None,
            });
            ids = rows.filter(|id| seen.insert(*id)).collect();
        }
        let of_site = |id: &str, name: &str| {
            let known = self.fields.iter().find(|it| it.id == id).cloned();
            known.unwrap_or_else(|| field(id, name))
        };
        let mut columns = vec![
            of_site("issuekey", "Key"),
            of_site("issuetype", "Work type"),
            of_site("summary", "Summary"),
        ];
        let shown = table.fields(cx).iter();
        let shown = shown.filter(|it| it.id != WORK && it.id != "issuekey");
        columns.extend(shown.cloned());
        let cells = self.marks.cells.iter().map(|(column, all)| {
            let all = all.iter().map(|(id, text)| (*id, text.to_string()));
            (column.clone(), all.collect())
        });
        let job = Job {
            session: shell.read(cx).session().clone(),
            reader: self.copy.reader(),
            opened,
            cells: cells.collect(),
            ids,
            columns,
        };
        let today = {
            let now = Utc::now();
            let names = self.area.read(cx).names();
            names.map_or(now.date_naive(), |it| {
                now.with_timezone(&it.zone()).date_naive()
            })
        };
        let title = self.title();
        // The date has to fit after it.
        let title = title[..title.floor_char_boundary(LONGEST_NAME)].trim_end();
        let name = safe_name(&format!("{title} {today}.csv"));
        let folder = downloads().or_else(env::home_dir);
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&name));
        // Someone who goes to another screen still gets the file, and hears about it.
        let (shell, keep) = (self.shell.clone(), cx.entity());
        self.exporting = Some(cx.spawn_in(window, async move |this, cx| {
            let path = match asking.await {
                Ok(Ok(Some(path))) => with_ending(path).map_err(End::Failed),
                // Someone cancelled it.
                Ok(Ok(None)) | Err(_) => Err(End::Stopped),
                Ok(Err(error)) => Err(End::Failed(error.to_string())),
            };
            let to = path.as_ref().ok().cloned();
            let end = match path {
                Ok(path) => cx.background_spawn(async move { job.run(path) }).await,
                Err(end) => end,
            };
            let _ = shell.update(cx, |shell, cx| {
                if let Some(said) = said(end, to) {
                    shell.notify(said, cx);
                }
            });
            // The last thing it does, because this drops the task itself.
            let _ = this.update(cx, |this, cx| {
                this.exporting = None;
                cx.notify();
            });
            drop(keep);
        }));
        cx.notify();
    }

    pub(super) fn export_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_list = self.view.list;
        let (this, count) = (cx.weak_entity(), self.table.read(cx).selected(cx).len());
        let why_not = match () {
            () if self.exporting.is_some() => Some("Jirst is writing the file"),
            () if self.shown.is_empty() => Some("There are no work items to export"),
            () => None,
        };
        type Act = fn(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>);
        Button::new("export")
            .ghost()
            .small()
            .icon(IconName::Download)
            .label("Export")
            .dropdown_caret(true)
            .disabled(why_not.is_some())
            .when_some(why_not, |it, why| it.tooltip(why))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, act: Act| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| act(this, window, cx));
                    })
                };
                menu.when(count > 0, |menu| menu.label(only(count)))
                    .item(item(THESE, Self::export_csv))
                    // A list has no bars.
                    .when(!is_list, |menu| {
                        menu.separator()
                            .item(item("Picture of the timeline", Self::export_picture))
                    })
            })
    }
}
