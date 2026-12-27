//! What someone does with a version: change it, release it, take that back, put it away, merge it
//! or delete it. And releases of finished kanban work that wait for something.

use std::{rc::Rc, time::Duration};

use chrono::{Local, NaiveDate};
use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Role, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    facts::{Facts, Named},
    model::RefKind,
    releases::{NotesFormat, notes},
    site_changes::{ChangeError, RelatedWork, SiteChange, Stuck, Unfinished, VersionForm},
};
use serde_json::json;

use super::{
    Version,
    dialog::{Form, Row, Values, chosen, text, version_form, version_rows},
};
use crate::{
    board::card::shown_key,
    edit::link::{NO_ADDRESS, is_address},
    editor::clipboard,
    message::Notification,
    reports::{Report, Subject},
    screens::Screen,
    shell::{Shell, Status},
    theme::ActiveRoles,
    waiting_dialog::{WaitingDialog, failed_note},
};

/// Said wherever something can't be done without a connection.
pub const OFFLINE: &str = "Needs a connection";

/// "1 work item" or "4 work items".
pub fn work_items(count: usize) -> String {
    match count {
        1 => "1 work item".into(),
        count => format!("{} work items", crate::shell::thousands(count as u64)),
    }
}

pub fn unreleased(name: &str, moved_to: Option<&str>) -> String {
    let stays = moved_to.map(|to| format!(" The work items that moved to {to} stay there."));
    format!("{name} is unreleased again.{}", stays.unwrap_or_default())
}

/// The date that was filled in, or today.
fn day(values: &Values) -> NaiveDate {
    let day = text(values, "releaseDate").parse();
    day.unwrap_or_else(|_| Local::now().date_naive())
}

pub fn done(title: String) -> Notification {
    Notification::success(title)
}

/// Something that was done, with a way back. Turn hiding on or off after this.
fn with_undo(
    button: &'static str,
    said: String,
    undo: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
    cx: &Context<Shell>,
) -> Notification {
    let (shell, undo) = (cx.weak_entity(), Rc::new(undo));
    done(said).action(move |_, _, cx| {
        let (shell, undo) = (shell.clone(), undo.clone());
        Button::new(button)
            .label("Undo")
            .on_click(cx.listener(move |note, _, window, cx| {
                let (shell, undo) = (shell.clone(), undo.clone());
                note.dismiss(window, cx);
                // It was done in Jira, and a plan can be open by now.
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.outside_plan(cx, |shell, cx| undo(shell, cx));
                    });
                });
            }))
    })
}

impl Shell {
    /// Whether changes can reach Jira now, as far as Jirst knows.
    pub(crate) fn is_offline(&self) -> bool {
        matches!(self.status, Status::Offline | Status::SignInNeeded)
    }

    /// Changes something without a dialog. What went wrong is said in a message with this title.
    pub(crate) fn change_site(
        &self,
        title: String,
        change: SiteChange,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let making = self.make_on_site(title, change, cx);
        cx.background_spawn(async move { making.await.is_some() })
    }

    /// The same, with the id of what was made when there is one. `None` when it didn't work.
    pub(crate) fn make_on_site(
        &self,
        title: String,
        change: SiteChange,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<String>>> {
        let questions = self.editing.questions.clone();
        let asking =
            cx.background_spawn(
                async move { questions.ok_or(ChangeError::Offline)?.change(&change) },
            );
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |shell, cx| {
                // The news of sync can come after this.
                shell.forget_versions();
                if let Err(error) = &answer {
                    shell.notify(failed_note(error).title(title), cx);
                }
            });
            answer.ok()
        })
    }

    pub(super) fn move_version(
        &mut self,
        version: &Version,
        after: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let title = format!("Move {}", version.form.name);
        let id = version.id.clone();
        self.change_site(title, SiteChange::MoveVersion { id, after }, cx)
    }

    pub(crate) fn create_version(
        &mut self,
        space: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = Form {
            title: "Create version".into(),
            button: "Create",
            is_danger: false,
            about: None,
            rows: version_rows(&VersionForm::default()),
        };
        let space_id = space.to_string();
        let make = move |values: &Values| SiteChange::CreateVersion {
            space: space_id.clone(),
            version: version_form(values),
        };
        self.ask(
            space,
            form,
            make,
            |shell, _, values, _, cx| {
                shell.notify(done(format!("Created {}", text(values, "name"))), cx);
            },
            window,
            cx,
        );
    }

    pub(crate) fn edit_version(
        &mut self,
        version: &Version,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut from = version.form.clone();
        if let Some(driver) = &mut from.driver {
            driver.name = self.person_name(&driver.id, cx).to_string();
        }
        let form = Form {
            title: format!("Edit {}", version.form.name),
            button: "Save",
            is_danger: false,
            about: None,
            rows: version_rows(&from),
        };
        // As Jira has it, with only the id of the driver.
        let (id, from) = (version.id.clone(), version.form.clone());
        let make = move |values: &Values| {
            let mut to = version_form(values);
            // The name isn't part of what Jira keeps.
            if to.driver.as_ref().map(|it| &it.id) == from.driver.as_ref().map(|it| &it.id) {
                to.driver = from.driver.clone();
            }
            SiteChange::EditVersion {
                id: id.clone(),
                from: from.clone(),
                to,
            }
        };
        self.ask(&version.space, form, make, |_, _, _, _, _| {}, window, cx);
    }

    /// The other versions that work can go to.
    fn other_versions(&self, version: &Version, cx: &App) -> Vec<Version> {
        let all = self.versions(&version.space, cx);
        let others = all.iter();
        let others = others.filter(|it| it.id != version.id && !it.is_archived);
        others.cloned().collect()
    }

    pub(crate) fn release_version(
        &mut self,
        version: &Version,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = version.form.name.clone();
        let open = version.counts[0] + version.counts[1];
        let today = json!(Local::now().date_naive());
        let mut rows = vec![Row {
            required: true,
            ..Row::date("releaseDate", "release", "Release date", today)
        }];
        let others: Vec<Named> = self
            .other_versions(version, cx)
            .iter()
            .filter(|it| !it.is_released)
            .map(Version::named)
            .collect();
        let about = (open > 0).then(|| match open {
            1 => "1 work item isn't done.".to_string(),
            count => format!("{count} work items aren't done."),
        });
        if open > 0 {
            let stay = first(&format!("Leave in {name}"));
            let moved = others.iter().map(|it| Named {
                name: format!("Move to {}", it.name).into(),
                ..it.clone()
            });
            let all = std::iter::once(stay).chain(moved).collect();
            rows.push(Row::choice("open_to", "Open work items", all));
        }
        let form = Form {
            title: format!("Release {name}"),
            button: "Release",
            is_danger: false,
            about,
            rows,
        };
        let (id, space, version) = (version.id.clone(), version.space.clone(), version.clone());
        let make = move |values: &Values| SiteChange::Release {
            id: id.clone(),
            date: day(values),
            open_to: chosen(values, "open_to"),
        };
        self.ask(
            &space,
            form,
            make,
            move |shell, _, values, _, cx| {
                let to = chosen(values, "open_to");
                let to = to.and_then(|to| others.iter().find(|it| *it.id == *to));
                shell.is_released(&version, to.map(|it| it.name.to_string()), cx);
            },
            window,
            cx,
        );
    }

    /// Says so, with a way back. `moved_to` is where the open work went.
    fn is_released(&mut self, version: &Version, moved_to: Option<String>, cx: &mut Context<Self>) {
        let (said, version) = (format!("Released {}", version.form.name), version.clone());
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.unrelease_version(&version, moved_to.clone(), cx);
        };
        self.say_with_undo("undo-release", said, undo, cx);
    }

    pub(crate) fn say_with_undo(
        &mut self,
        button: &'static str,
        said: String,
        undo: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.notify(with_undo(button, said, undo, cx).autohide(true), cx);
    }

    /// The same, for as long as this. The one with the same `key` goes.
    pub(crate) fn say_with_undo_for(
        &mut self,
        (time, key): (Duration, u64),
        button: &'static str,
        said: String,
        undo: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        struct WithUndo;
        let said = with_undo(button, said, undo, cx).id1::<WithUndo>(key);
        self.notify(said.autohide(false), cx);
        let window = self.window;
        let goes = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(time).await;
            let _ = window.update(cx, |_, window, cx| {
                window.remove_notification1::<WithUndo>(key, cx);
            });
        });
        // The timer of the one before it would take this one away too early.
        self.wiki.undos.insert(key, goes);
    }

    /// Changes something that can be taken back, so without a question. `then` runs when it is
    /// done.
    fn change_at_once(
        &self,
        title: String,
        change: SiteChange,
        then: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.change_site(title, change, cx);
        let telling = cx.spawn(async move |this, cx| {
            if changing.await {
                let _ = this.update(cx, |shell, cx| then(shell, cx));
            }
        });
        telling.detach();
    }

    fn unrelease_version(
        &mut self,
        version: &Version,
        moved_to: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (id, name) = (version.id.clone(), version.form.name.clone());
        let title = format!("Unrelease {name}");
        let said = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            let text = unreleased(&name, moved_to.as_deref());
            shell.notify(done(text), cx);
        };
        self.change_at_once(title, SiteChange::Unrelease { id }, said, cx);
    }

    fn archive_version(&mut self, version: &Version, on: bool, cx: &mut Context<Self>) {
        let (id, name, version) = (version.id.clone(), &version.form.name, version.clone());
        let (title, said) = match on {
            true => (format!("Archive {name}"), format!("Archived {name}")),
            false => (format!("Unarchive {name}"), format!("Unarchived {name}")),
        };
        let said = move |shell: &mut Shell, cx: &mut Context<Shell>| match on {
            true => {
                let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                    shell.archive_version(&version, false, cx);
                };
                shell.say_with_undo("undo-archive", said, undo, cx);
            }
            false => shell.notify(done(said), cx),
        };
        self.change_at_once(title, SiteChange::ArchiveVersion { id, on }, said, cx);
    }

    fn merge_version(&mut self, version: &Version, window: &mut Window, cx: &mut Context<Self>) {
        let name = version.form.name.clone();
        let others: Vec<Named> = self
            .other_versions(version, cx)
            .iter()
            .map(Version::named)
            .collect();
        let (.., either) = self.work_in(&version.id, cx);
        let moved = match either {
            0 => "Jirst knows no work items with this version.".into(),
            _ => format!("{} in {name} get the other version.", work_items(either)),
        };
        let about = format!("{moved} Merging deletes {name}. This can't be undone.");
        let row = Row {
            // Someone has to choose it.
            value: json!(null),
            ..Row::choice("merge_to", "Merge into", others)
        };
        let form = Form {
            title: format!("Merge {name}"),
            button: "Merge",
            is_danger: false,
            about: Some(about),
            rows: vec![row],
        };
        let id = version.id.clone();
        let make = move |values: &Values| SiteChange::DeleteVersion {
            id: id.clone(),
            fix_to: chosen(values, "merge_to"),
            affects_to: chosen(values, "merge_to"),
        };
        let gone = version.clone();
        self.ask(
            &version.space,
            form,
            make,
            move |shell, _, values, window, cx| {
                let to = values.get("merge_to").and_then(|it| it["name"].as_str());
                let text = format!("Merged {name} into {}", to.unwrap_or_default());
                shell.notify(done(text), cx);
                shell.leave_version(&gone, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_version(&mut self, version: &Version, window: &mut Window, cx: &mut Context<Self>) {
        let name = version.form.name.clone();
        let others = self.other_versions(version, cx);
        let (fixes, affects, either) = self.work_in(&version.id, cx);
        let choices = || {
            let moved = others.iter().map(|it| Named {
                name: format!("Replace with {}", it.form.name).into(),
                ..it.named()
            });
            let all = std::iter::once(first(&format!("Remove {name}")));
            all.chain(moved).collect::<Vec<_>>()
        };
        let row = |id: &'static str, label: &str, count: usize| {
            let label = format!("{label} of {}", work_items(count));
            (count > 0).then(|| Row::choice(id, label, choices()))
        };
        let rows = [
            row("fix_to", "Fix version", fixes),
            row("affects_to", "Affected version", affects),
        ];
        let form = Form {
            title: format!("Delete {name}"),
            button: "Delete",
            is_danger: true,
            about: Some(match either {
                0 => "Jirst knows no work items with this version. This can't be undone.".into(),
                _ => "This can't be undone.".into(),
            }),
            rows: rows.into_iter().flatten().collect(),
        };
        let id = version.id.clone();
        let make = move |values: &Values| SiteChange::DeleteVersion {
            id: id.clone(),
            fix_to: chosen(values, "fix_to"),
            affects_to: chosen(values, "affects_to"),
        };
        let gone = version.clone();
        self.ask(
            &version.space,
            form,
            make,
            move |shell, _, _, window, cx| {
                shell.notify(done(format!("Deleted {name}")), cx);
                shell.leave_version(&gone, window, cx);
            },
            window,
            cx,
        );
    }

    /// How many work items have it as fix version, as affected version, and as one of those.
    fn work_in(&self, version: &str, cx: &App) -> (usize, usize, usize) {
        let area = self.board_area.read(cx);
        let count = |fields: &[&str]| {
            let all = area.index().into_iter().flat_map(|index| index.iter());
            let has = |it: &&Facts| fields.iter().any(|field| it.has(field, version));
            all.filter(has).count()
        };
        let (fix, affected) = ("fixVersions", "versions");
        (count(&[fix]), count(&[affected]), count(&[fix, affected]))
    }

    /// Goes to the list when the page of a version is open that isn't there any more.
    fn leave_version(&mut self, version: &Version, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.screens.here.as_ref().map(|it| it.screen.clone());
        if let Some(Screen::Releases {
            space,
            board,
            version: Some(open),
        }) = here
            && open == version.id
        {
            let version = None;
            let list = Screen::Releases {
                space,
                board,
                version,
            };
            self.go(list, window, cx);
        }
    }

    pub(super) fn related_work(
        &mut self,
        version: &Version,
        work: Option<RelatedWork>,
        changed: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, button) = match work {
            Some(_) => ("Change related work", "Save"),
            None => ("Add related work", "Add"),
        };
        let old = work.unwrap_or(RelatedWork {
            id: None,
            category: String::new(),
            title: String::new(),
            url: String::new(),
        });
        let rows = vec![
            Row::line("title", "Title", &old.title),
            Row::line("category", "Category, such as Design", &old.category),
            Row::line("url", "Address", &old.url),
        ];
        let form = Form {
            title: title.into(),
            button,
            is_danger: false,
            about: None,
            rows,
        };
        let (version_id, id) = (version.id.clone(), old.id);
        let make = move |values: &Values| {
            let (version, id) = (version_id.clone(), id.clone());
            let is_new = id.is_none();
            let work = RelatedWork {
                id,
                category: text(values, "category"),
                title: text(values, "title"),
                url: address(&text(values, "url")),
            };
            match is_new {
                true => SiteChange::AddRelatedWork { version, work },
                false => SiteChange::EditRelatedWork { version, work },
            }
        };
        let dialog = self.change_related(version, form, make, changed, window, cx);
        dialog.update(cx, |dialog, _| {
            dialog.check_with(|change| match change {
                SiteChange::AddRelatedWork { work, .. }
                | SiteChange::EditRelatedWork { work, .. }
                    if !is_address(&work.url) =>
                {
                    Some((&["url"], NO_ADDRESS.into()))
                }
                _ => None,
            })
        });
    }

    /// Sync doesn't know about related work, so `changed` asks Jira again.
    fn change_related(
        &mut self,
        version: &Version,
        form: Form,
        make: impl Fn(&Values) -> SiteChange + 'static,
        changed: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<WaitingDialog> {
        let done = |_: &mut Shell, _, _: &Values, _: &mut Window, _: &mut Context<_>| {};
        let dialog = self.ask(&version.space, form, make, done, window, cx);
        dialog.update(cx, |dialog, _| dialog.when_done(changed));
        dialog
    }

    pub(super) fn remove_related_work(
        &mut self,
        version: &Version,
        work: &RelatedWork,
        changed: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = work.id.clone() else { return };
        let form = Form {
            title: "Remove related work".into(),
            button: "Remove",
            is_danger: true,
            about: Some(format!("{} is no longer listed here.", work.title)),
            rows: Vec::new(),
        };
        let version_id = version.id.clone();
        let make = move |_: &Values| SiteChange::RemoveRelatedWork {
            version: version_id.clone(),
            id: id.clone(),
        };
        self.change_related(version, form, make, changed, window, cx);
    }

    /// Releases a version from a kanban board, or its finished work without one.
    pub(crate) fn release_on_board(
        &mut self,
        version: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.space_to_release() else {
            return;
        };
        let Some(id) = version else {
            let found = self.board_area.read(cx).finished();
            let items = found.unwrap_or_default().without;
            return self.release_finished(&space, items, window, cx);
        };
        let all = self.versions(&space, cx);
        if let Some(version) = all.iter().find(|it| it.id == id) {
            self.release_version(version, window, cx);
        }
    }

    /// Makes a version for finished kanban work and releases it.
    fn release_finished(
        &mut self,
        space: &str,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let today = json!(Local::now().date_naive());
        let form = Form {
            title: "Release new version".into(),
            button: "Release",
            is_danger: false,
            about: Some(format!(
                "The finished work of {} without a version goes in it: {}.",
                self.space(space).map_or("this space", |it| &*it.name),
                work_items(items.len())
            )),
            rows: vec![
                Row::line("name", "Name", ""),
                Row {
                    required: true,
                    ..Row::date("releaseDate", "release", "Release date", today)
                },
                Row {
                    required: false,
                    kind: super::dialog::Kind::Text,
                    ..Row::line("description", "Description", "")
                },
            ],
        };
        let space_id = space.to_string();
        let make = move |values: &Values| SiteChange::ReleaseFinished {
            space: space_id.clone(),
            version: version_form(values),
            items: items.clone(),
            date: day(values),
        };
        // The line above the board says how it goes on.
        let dialog = self.ask(
            space,
            form,
            make,
            |shell, _, _, _, cx| shell.read_releasing(cx),
            window,
            cx,
        );
        // What someone looks at first can turn out not to be finished.
        dialog.update(cx, |dialog, _| dialog.is_of_now = true);
    }

    /// Reads which releases of finished work and which sprints aren't done yet.
    pub(crate) fn read_releasing(&mut self, cx: &mut Context<Self>) {
        let store = self.copy.store.borrow();
        let rows = store.as_ref().and_then(|store| store.unfinished().ok());
        drop(store);
        let mut rows = rows.unwrap_or_default();
        rows.retain(|it| {
            matches!(
                it.change,
                SiteChange::ReleaseFinished { .. } | SiteChange::CompleteSprint { .. }
            )
        });
        if rows.is_empty() {
            if !self.releasing.is_empty() {
                self.releasing.clear();
                cx.notify();
            }
            return;
        }
        // Someone released, merged or deleted the version itself, so nothing is left to do.
        let all = {
            let store = self.copy.store.borrow();
            let store = store.as_ref();
            store.and_then(|it| it.references(RefKind::Version).ok())
        };
        let is_over = |row: &Unfinished| {
            if let SiteChange::CompleteSprint { .. } = row.change {
                return row.stuck.is_some() && self.is_completed_elsewhere(row);
            }
            let all = all.as_ref();
            let Some((all, made)) = all.zip(row.made.as_ref()) else {
                return false;
            };
            match all.iter().find(|it| it.id == *made) {
                Some(version) => version.json["released"] == true,
                None => row.stuck.is_some(),
            }
        };
        let (over, rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(is_over);
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // Sync drops the others itself.
            for row in over.iter().filter(|row| row.stuck.is_some()) {
                // When that fails, the next news tries again.
                let _ = store.drop_unfinished(row.id);
            }
        }
        if rows != self.releasing {
            self.releasing = rows;
            cx.notify();
        }
    }

    /// Goes on with a release that waits for someone, whatever happened to its work items.
    fn release_anyway(&mut self, row: i64, title: &'static str, cx: &mut Context<Self>) {
        if self.going_on.is_some() {
            return;
        }
        self.going_on = Some(row);
        cx.notify();
        let questions = self.editing.questions.clone();
        let asking =
            cx.background_spawn(async move { questions.ok_or(ChangeError::Offline)?.go_on(row) });
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |shell, cx| {
                shell.going_on = None;
                match answer {
                    Ok(_) => {}
                    Err(error) => shell.notify(failed_note(&error).title(title), cx),
                }
                shell.read_releasing(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn leave_unreleased(&mut self, row: i64, cx: &mut Context<Self>) {
        let dropped = {
            let mut store = self.copy.store.borrow_mut();
            store.as_mut().map(|store| store.drop_unfinished(row))
        };
        if let Some(Err(error)) = dropped {
            self.notify(Notification::error(error.to_string()), cx);
        }
        self.read_releasing(cx);
    }

    /// The releases of finished work in the open space and the sprints of the open board that
    /// aren't done, above the board and its other screens.
    pub(crate) fn releasing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let here = self.current_space();
        let rows = self.releasing.iter().filter_map(|row| match &row.change {
            SiteChange::ReleaseFinished { space, version, .. } if Some(&**space) == here => {
                Some(self.releasing_line(row, &version.name, cx))
            }
            SiteChange::CompleteSprint { board, .. } if Some(&**board) == self.current_board() => {
                let is_busy = self.going_on == Some(row.id);
                let (text, leave) = self.completing_text(row, is_busy)?;
                Some(self.unfinished_line(row, (text, &[]), ("Try again", leave), cx))
            }
            _ => None,
        });
        let rows: Vec<_> = rows.collect();
        if rows.is_empty() {
            return None;
        }
        let lines = v_flex()
            .flex_shrink_0()
            .px_4()
            .pb_2()
            .gap_2()
            .children(rows);
        Some(lines.into_any_element())
    }

    fn releasing_line(&self, row: &Unfinished, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let is_busy = self.going_on == Some(row.id);
        let (text, items) = match &row.stuck {
            _ if is_busy => (format!("Releasing {name}…"), &[][..]),
            None => (format!("Releasing {name}…"), &[][..]),
            Some(Stuck::EditsRefused { items }) => {
                let why = "Jira refused a change to";
                let text = format!(
                    "Version {name} isn't released yet. {why} {}:",
                    work_items(items.len())
                );
                (text, &items[..])
            }
            Some(Stuck::Refused { reason }) => (
                format!("Version {name} isn't released yet. {reason}"),
                &[][..],
            ),
            Some(Stuck::NotCompleted) => (format!("Version {name} isn't released yet."), &[][..]),
        };
        let again = match &row.stuck {
            Some(Stuck::EditsRefused { .. }) => "Release anyway",
            _ => "Try again",
        };
        self.unfinished_line(row, (text, items), (again, "Leave unreleased"), cx)
    }

    /// What a change says that isn't done, with the work items that are in the way, and the
    /// buttons to go on with it or not.
    fn unfinished_line(
        &self,
        row: &Unfinished,
        (text, items): (String, &[u64]),
        (again, leave): (&'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id;
        let waits = row.stuck.is_some() && self.going_on != Some(id);
        let roles = cx.roles();
        let icon = match waits {
            true => Icon::new(IconName::TriangleAlert).text_color(roles.warning),
            false => Icon::new(IconName::Info).text_color(roles.text_muted),
        };
        let links = items.iter().filter_map(|item| {
            let (item, key) = (*item, self.item(*item)?.key);
            let link = Button::new(SharedString::from(format!("refused-{key}")));
            let link = link.link().small().label(shown_key(&key));
            Some(link.on_click(cx.listener(move |this, _, window, cx| {
                this.open_edited(item, &key, window, cx);
            })))
        });
        let links: Vec<_> = links.collect();
        let is_offline = self.is_offline();
        let buttons = waits.then(|| {
            let release = Button::new("release-anyway")
                .small()
                .label(again)
                .disabled(is_offline)
                .when(is_offline, |it| it.tooltip(OFFLINE))
                .on_click(cx.listener(move |this, _, _, cx| this.release_anyway(id, again, cx)));
            let leave = Button::new("leave-unreleased")
                .small()
                .ghost()
                .label(leave)
                .on_click(cx.listener(move |this, _, _, cx| this.leave_unreleased(id, cx)));
            h_flex().gap_1().flex_shrink_0().child(release).child(leave)
        });
        h_flex()
            .id(SharedString::from(format!("releasing-{id}")))
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .child(icon.small().flex_shrink_0())
            .child(div().min_w_0().child(text))
            .children(links)
            .children(buttons)
            .into_any_element()
    }

    /// Puts the release notes on the clipboard.
    fn copy_notes(&mut self, version: &Version, format: NotesFormat, cx: &mut Context<Self>) {
        let area = self.board_area.read(cx);
        let Some((index, names)) = area.index().zip(area.names()) else {
            return;
        };
        let space = self.space(&version.space).map(|it| it.name.as_str());
        let title = format!("{} {}", space.unwrap_or_default(), version.form.name);
        let site = &self.session().credentials.site;
        let write = |format| notes(index, names, site, (&version.id, title.trim()), format);
        let html = write(NotesFormat::Html);
        let plain = match format {
            NotesFormat::Markdown => write(NotesFormat::Markdown),
            NotesFormat::Html => html.clone(),
        };
        // A program that takes formatting gets it either way.
        clipboard::write(&plain, &html, cx);
        self.notify(done("Copied the release notes".into()), cx);
    }

    pub(super) fn version_url(&self, version: &Version) -> String {
        let space = self.space(&version.space);
        let key = space.and_then(|it| it.json["key"].as_str());
        let site = &self.session().credentials.site;
        let (key, id) = (key.unwrap_or_default(), &version.id);
        format!("{site}/projects/{key}/versions/{id}/tab/release-report-all-issues")
    }
}

/// The choice that changes nothing.
pub fn first(name: &str) -> Named {
    Named {
        id: "".into(),
        name: name.into(),
    }
}

/// An address as Jira takes it. People leave the start out.
fn address(text: &str) -> String {
    match text.contains("://") || text.is_empty() {
        true => text.into(),
        false => format!("https://{text}"),
    }
}

/// "Copy release notes" with its two formats.
pub(super) fn notes_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    version: &Version,
) -> PopupMenu {
    let formats = [
        ("Copy release notes as Markdown", NotesFormat::Markdown),
        ("Copy release notes as HTML", NotesFormat::Html),
    ];
    formats.into_iter().fold(menu, |menu, (label, format)| {
        let (shell, version) = (shell.clone(), version.clone());
        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = shell.update(cx, |shell, cx| shell.copy_notes(&version, format, cx));
        }))
    })
}

type Act = fn(&mut Shell, &Version, &mut Window, &mut Context<Shell>);

/// What someone can do with a version. What Jira doesn't let them do isn't there.
pub(super) fn version_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    version: &Version,
    cx: &App,
) -> PopupMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let (may, is_offline) = (this.may_in(&version.space), this.is_offline());
    let has_others = !this.other_versions(version, cx).is_empty();
    let mut acts: Vec<(&'static str, Act)> = Vec::new();
    if may.versions && !version.is_archived {
        match version.is_released {
            true => acts.push(("Unrelease", |shell, version, _, cx| {
                shell.unrelease_version(version, None, cx);
            })),
            false => acts.push(("Release…", Shell::release_version)),
        }
        acts.push(("Edit…", Shell::edit_version));
    }
    if may.versions {
        match version.is_archived {
            true => acts.push(("Unarchive", |shell, version, _, cx| {
                shell.archive_version(version, false, cx);
            })),
            false => acts.push(("Archive", |shell, version, _, cx| {
                shell.archive_version(version, true, cx);
            })),
        }
    }
    let mut last: Vec<(&'static str, Act)> = Vec::new();
    if may.delete_versions {
        if has_others && !version.is_archived {
            last.push(("Merge…", Shell::merge_version));
        }
        last.push(("Delete…", Shell::delete_version));
    }
    let item = |(label, act): (&'static str, Act)| {
        let (shell, version) = (shell.clone(), version.clone());
        let item = PopupMenuItem::new(label).disabled(is_offline);
        item.on_click(move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, &version, window, cx));
        })
    };
    let has_acts = !acts.is_empty() || !last.is_empty();
    let menu = menu.when(is_offline && has_acts, |menu| menu.label(OFFLINE));
    let menu = acts.into_iter().map(item).fold(menu, PopupMenu::item);
    let menu = notes_menu(menu.when(has_acts, PopupMenu::separator), shell, version);
    // The archive isn't in the reports.
    let reports = [Report::Version, Report::ReleaseBurndown].into_iter();
    let reports = reports.filter(|_| !version.is_archived).filter_map(|it| {
        let to = this.report_about(it, Subject::Version(version.id.clone()))?;
        Some((it.name(), to))
    });
    let mut reports = reports.peekable();
    let menu = menu.when(reports.peek().is_some(), PopupMenu::separator);
    let menu = reports.fold(menu, |menu, (name, to)| {
        let shell = shell.clone();
        menu.item(PopupMenuItem::new(name).on_click(move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.go(to.clone(), window, cx));
        }))
    });
    let url = this.version_url(version);
    let menu = menu.item(
        PopupMenuItem::new("Open in browser").on_click(move |_, _, cx| {
            cx.open_url(&url);
        }),
    );
    match last.is_empty() {
        true => menu,
        false => last
            .into_iter()
            .map(item)
            .fold(menu.separator(), PopupMenu::item),
    }
}
