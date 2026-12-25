//! Files that go to a work item, and those that go away.

use std::path::PathBuf;

use chrono::Utc;
use gpui_kit::{
    Context, SharedString, Window,
    component::{
        WindowExt,
        button::ButtonVariant,
        dialog::{DialogButtonProps, DialogEntrance},
        notification::Notification,
    },
    prelude::*,
};
use jirst_core::edits::{Change, EditState, NewFile};

use super::pending::state_text;
use crate::{
    editor::{RichTextEvent, clipboard},
    new_files::{self, Fresh},
    shell::{Shell, Status},
    theme::ActiveRoles,
};

impl Shell {
    /// Adds files to a work item. They show at once, and go to Jira one after the other.
    pub fn attach(&mut self, item: u64, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.attach_all(item, &RichTextEvent::Files(files), cx);
    }

    fn attach_all(&mut self, item: u64, files: &RichTextEvent, cx: &mut Context<Self>) {
        let item = self.id_now(item);
        let (files, mut problems) = new_files::read_all(files, cx);
        let mut is_any = false;
        for Fresh { file, .. } in files {
            let saved = match self.copy.store.borrow_mut().as_mut() {
                Some(store) => store.add_edit(item, add_change(&file), Utc::now()),
                None => return,
            };
            match saved {
                Ok(()) => {
                    is_any = true;
                    new_files::keep_soon(&file, cx);
                }
                Err(error) => problems.push(format!("{}: {error}", file.name)),
            }
        }
        if is_any {
            self.edited(item, None, cx);
            self.panel
                .update(cx, |panel, cx| panel.show_new_files(item, cx));
        }
        if let Some(note) = new_files::problem_note(problems) {
            self.notify(note, cx);
        }
    }

    /// Asks which files on this computer go to a work item.
    pub(crate) fn choose_files(&mut self, item: u64, cx: &mut Context<Self>) {
        let choosing = new_files::choose(cx);
        cx.spawn(async move |this, cx| {
            let files = choosing.await;
            let _ = this.update(cx, |this, cx| this.attach(item, files, cx));
        })
        .detach();
    }

    /// Adds the files or the picture on the clipboard to the work item in the panel.
    pub(crate) fn paste_files(&mut self, cx: &mut Context<Self>) {
        let Some(files) = clipboard::files(cx) else {
            return;
        };
        let panel = self.panel.read(cx);
        match panel.item().filter(|_| panel.may_attach()) {
            Some(item) => self.attach_all(item, &files, cx),
            None => {
                let text = match panel.item() {
                    Some(_) => new_files::NOT_ALLOWED,
                    None => "Open a work item first to attach this",
                };
                self.notify(Notification::info(text), cx);
            }
        }
    }

    pub(crate) fn is_uploading(&mut self, edit: i64, percent: u8, cx: &mut Context<Self>) {
        let of_edit = |it: &&jirst_core::edits::Edit| it.id == edit;
        let is_known = |it: &jirst_core::edits::Edit| it.state == EditState::Sending;
        // Nothing says that an edit goes on.
        if !self
            .editing
            .edits
            .iter()
            .find(of_edit)
            .is_some_and(is_known)
        {
            self.read_edits(cx);
        }
        self.editing.uploading = Some((edit, percent));
        self.panel.update(cx, |_, cx| cx.notify());
    }

    /// How far a file is that Jira doesn't have yet, by the id that its attachment has here.
    pub(crate) fn file_state(&self, attachment: &str) -> Option<String> {
        let edit = self.waiting_file(attachment)?;
        // Without a connection nothing goes on, whatever was known before.
        let is_offline = matches!(self.status, Status::Offline);
        Some(match (&edit.state, self.editing.uploading) {
            (EditState::Sending | EditState::Waiting, _) if is_offline => {
                "Waiting for a connection".into()
            }
            (EditState::Sending, Some((id, percent))) if id == edit.id => {
                format!("Uploading {percent}%")
            }
            (EditState::Sending, _) => "Uploading…".into(),
            _ => state_text(edit, &self.status, Utc::now()),
        })
    }

    /// The id that a file has in the list of attachments until Jira has it, by its mark.
    pub(crate) fn attachment_of_mark(&self, mark: &str) -> Option<String> {
        let mut edits = self.editing.edits.iter();
        let edit = edits.find(
            |it| matches!(&it.change, Change::AddFile { mark: Some(own), .. } if own == mark),
        );
        edit.map(|it| format!("edit-{}", it.id))
    }

    /// Deletes a file after asking. `warning` is what else changes with it.
    pub(crate) fn ask_delete_file(
        &mut self,
        item: u64,
        (id, name): (String, SharedString),
        warning: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (shell, id, name) = (shell.clone(), id.clone(), name.to_string());
            let buttons = DialogButtonProps::default()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger);
            dialog
                .bg(cx.roles().menu)
                .entrance(DialogEntrance::None)
                .title(format!("Delete {name}?"))
                .when_some(warning, |it, warning| it.description(warning))
                .button_props(buttons)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let (shell, id, name) = (shell.clone(), id.clone(), name.clone());
                    // After the dialog gave the keyboard back.
                    window.defer(cx, move |_, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.edit(item, Change::RemoveFile { id, name }, cx)
                        });
                    });
                    true
                })
        });
    }
}

pub(crate) fn add_change(file: &NewFile) -> Change {
    let NewFile { name, size, from } = file.clone();
    Change::AddFile {
        name,
        size,
        from,
        mark: None,
    }
}
