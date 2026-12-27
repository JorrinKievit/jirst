//! The copy of Confluence as the screens read it, and what the main window does itself with news
//! about it.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use chrono::Utc;
use gpui_kit::{
    App, Context, SharedString, Task, Window,
    component::{
        WindowExt,
        button::{Button, ButtonVariant},
    },
    prelude::*,
};
use jirst_core::{
    session::Session,
    store::{DbKey, StoreError},
    wiki::{
        Store, WikiCommand, WikiEvent,
        macros::{NoResult, Reach},
    },
};

use crate::{
    message::Notification,
    shell::{Reader, Shell},
    theme::ActiveRoles,
};

/// The local copy of Confluence, shared by its screens. Sync makes it, so it can come later.
#[derive(Clone)]
pub struct WikiCopy {
    path: PathBuf,
    key: DbKey,
    /// Says when the window is done with every file.
    reader: Reader,
    store: Rc<RefCell<Option<Store>>>,
    /// Sync is about to delete the file, and Windows can't delete one that is open.
    is_shut: Rc<Cell<bool>>,
}

impl WikiCopy {
    pub fn new(session: &Session, reader: Reader) -> WikiCopy {
        WikiCopy {
            path: session.wiki_path(),
            key: session.db_key.clone(),
            reader,
            store: Rc::default(),
            is_shut: Rc::default(),
        }
    }

    /// Gives `None` while there is no copy.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        if self.store.borrow().is_none() {
            if self.is_shut.get() || !self.path.exists() {
                return Ok(None);
            }
            let store = Store::read_only(&self.path, &self.key)?;
            *self.store.borrow_mut() = Some(store);
        }
        self.store.borrow().as_ref().map(read).transpose()
    }

    /// Until [`WikiCopy::open_again`].
    pub fn close(&self) {
        self.is_shut.set(true);
        self.store.borrow_mut().take();
    }

    pub fn is_shut(&self) -> bool {
        self.is_shut.get()
    }

    pub(super) fn open_again(&self) {
        self.is_shut.set(false);
    }

    /// For another thread, which gets nothing while the copy is shut now.
    pub fn away(&self) -> Away {
        Away {
            path: self.path.clone(),
            key: self.key.clone(),
            reader: self.reader.clone(),
            is_shut: self.is_shut.get(),
        }
    }

    /// Remembers that someone opened this content. It never waits for sync, which can be writing.
    pub fn visited(&self, id: u64, cx: &App) {
        let mut away = self.away();
        cx.background_spawn(async move {
            // Without it, only the lists of what was open last miss one.
            let _ = away.with(|store| store.visit(id, Utc::now()));
        })
        .detach();
    }

    /// The same on another thread, with a connection of its own.
    pub fn read_soon<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
        cx: &App,
    ) -> Task<Result<Option<T>, StoreError>> {
        let (path, key, reader) = (self.path.clone(), self.key.clone(), self.reader.clone());
        let is_shut = self.is_shut.get();
        cx.background_spawn(async move {
            let done = reader.read(|| {
                if is_shut || !path.exists() {
                    return Ok(None);
                }
                read(&Store::read_only(&path, &key)?).map(Some)
            });
            done.unwrap_or(Ok(None))
        })
    }
}

/// The copy for a background thread, which opens it a moment at a time.
#[derive(Clone)]
pub struct Away {
    path: PathBuf,
    key: DbKey,
    reader: Reader,
    is_shut: bool,
}

impl Away {
    /// Gives `None` while there is no copy.
    pub fn read<T>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let read = || {
            if self.is_shut || !self.path.exists() {
                return Ok(None);
            }
            read(&Store::read_only(&self.path, &self.key)?).map(Some)
        };
        self.reader.read(read).unwrap_or(Ok(None))
    }
}

impl Reach for Away {
    fn with<T>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Result<T, NoResult> {
        let act = || {
            if self.is_shut || !self.path.exists() {
                return Err(NoResult::Closed);
            }
            Ok(act(&mut Store::open(&self.path, &self.key)?)?)
        };
        self.reader.read(act).unwrap_or(Err(NoResult::Closed))
    }
}

/// There is at most one message about a copy that Jirst can't open.
struct Unreadable;

impl Shell {
    pub(crate) fn on_wiki(&mut self, event: WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Unreadable { loses_drafts: true } => self.wiki.copy.close(),
            WikiEvent::Tree(_) | WikiEvent::Changed(_) | WikiEvent::Spaces => {
                self.wiki.copy.open_again();
            }
            _ => {}
        }
        self.tell_pages(&event, cx);
        self.tell_tree(&event, cx);
        match event {
            WikiEvent::Unreadable { loses_drafts } => self.offer_copy_again(loses_drafts, cx),
            WikiEvent::NeedsUpdate => {
                let said = Notification::error(
                    "A newer Jirst made this copy of Confluence. Update Jirst to open it.",
                )
                .id1::<Unreadable>("unreadable");
                self.notify(said.stays(), cx);
            }
            _ => {}
        }
    }

    fn offer_copy_again(&mut self, loses_drafts: bool, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        let said = Notification::error("Jirst can't read its copy of Confluence.")
            .id1::<Unreadable>("unreadable")
            .action(move |_, _, cx| {
                let shell = shell.clone();
                Button::new("copy-confluence-again")
                    .label("Copy again")
                    .on_click(cx.listener(move |note, _, window, cx| {
                        note.dismiss(window, cx);
                        let shell = shell.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                shell.ask_copy_again(loses_drafts, window, cx);
                            });
                        });
                    }))
            });
        self.notify(said.stays(), cx);
    }

    fn ask_copy_again(&mut self, loses_drafts: bool, window: &mut Window, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        let description: SharedString = match loses_drafts {
            true => {
                "This deletes the copy and gets everything from Confluence again. What you wrote \
                 there and didn't publish will be lost."
            }
            false => {
                "This gets everything from Confluence again. What you wrote there and didn't \
                 publish stays. Settings of the Confluence side go."
            }
        }
        .into();
        let variant = match loses_drafts {
            true => ButtonVariant::Danger,
            false => ButtonVariant::Primary,
        };
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let shell = shell.clone();
            dialog
                .bg(cx.roles().menu)
                .title("Copy Confluence again?")
                .description(description.clone())
                .ok_text("Copy again")
                .ok_variant(variant)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let _ = shell.update(cx, |shell, _| {
                        if let Some(sync) = shell.sync.as_ref().and_then(|it| it.wiki()) {
                            sync.look(WikiCommand::CopyAgain { loses_drafts });
                        }
                    });
                    true
                })
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui_kit::TestAppContext;
    use jirst_core::{
        sync::{Command, SyncEvent, SyncHandle},
        wiki::{WikiCommand, WikiEvent, WikiSync},
    };

    use crate::{StartSync, testing::TestApp};

    #[gpui_kit::test]
    fn offers_to_copy_again(cx: &mut TestAppContext) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (sender, says) = std::sync::mpsc::channel();
        let start_sync: StartSync = {
            let seen = seen.clone();
            Arc::new(move |_, events| {
                sender.send(events).unwrap();
                let seen = seen.clone();
                let wiki = WikiSync::stand_in(move |commands| {
                    commands.iter().for_each(|it| seen.lock().unwrap().push(it));
                });
                let jira = SyncHandle::stand_in(|commands| {
                    while commands.recv().is_ok_and(|it| it != Command::Stop) {}
                });
                Ok(Some(jira.and_wiki(wiki)))
            })
        };
        let mut app = TestApp::with_sync(cx, start_sync);
        let events = says.try_recv().unwrap();
        for loses_drafts in [true, false] {
            let event = SyncEvent::Wiki(WikiEvent::Unreadable { loses_drafts });
            events.try_send(event).unwrap();
            app.settle();
            app.click("copy-confluence-again");
            app.click("ok");
            app.settle();
        }
        // They arrive on another thread.
        let start = std::time::Instant::now();
        let again = || -> Vec<WikiCommand> {
            let seen = seen.lock().unwrap();
            let again = |it: &&WikiCommand| matches!(it, WikiCommand::CopyAgain { .. });
            seen.iter().filter(again).copied().collect()
        };
        while again().len() < 2 && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let wanted = [true, false].map(|loses_drafts| WikiCommand::CopyAgain { loses_drafts });
        assert_eq!(again(), wanted);
    }
}
