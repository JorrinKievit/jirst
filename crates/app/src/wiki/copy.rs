//! The copy of Confluence as the screens read it, and what the main window does itself with news
//! about it.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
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
        calls::people::Account,
        macros::{NoResult, Reach},
    },
};

use super::{media::tidy_files, page_files::FilesPage};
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
    late: Late,
}

/// Stores the last letters of a closed editor. `false` when that doesn't work now.
pub type StoreLate = Rc<dyn Fn(&WikiCopy) -> bool>;

/// By their page, what the copy didn't take when its editor closed. Nobody may write there before
/// that is stored or thrown away.
type Late = Rc<RefCell<HashMap<u64, (StoreLate, Task<()>)>>>;

impl WikiCopy {
    pub fn new(session: &Session, reader: Reader) -> WikiCopy {
        WikiCopy {
            path: session.wiki_path(),
            key: session.db_key.clone(),
            reader,
            store: Rc::default(),
            is_shut: Rc::default(),
            late: Late::default(),
        }
    }

    /// Keeps this until it works. `trying` does that from time to time.
    pub(super) fn keep_late(&self, page: u64, act: StoreLate, trying: Task<()>) {
        self.late.borrow_mut().insert(page, (act, trying));
    }

    /// Throws that away.
    pub(super) fn drop_late(&self, page: u64) -> Option<StoreLate> {
        Some(self.late.borrow_mut().remove(&page)?.0)
    }

    /// Tries it now. `true` when nothing is left.
    pub(super) fn store_late(&self, page: u64) -> bool {
        let act = self.late.borrow().get(&page).map(|it| it.0.clone());
        let is_done = act.is_none_or(|act| act(self));
        if is_done {
            self.late.borrow_mut().remove(&page);
        }
        is_done
    }

    pub(super) fn store_all_late(&self) {
        let pages: Vec<_> = self.late.borrow().keys().copied().collect();
        for page in pages {
            self.store_late(page);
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

    /// What to call these accounts, by id.
    pub(super) fn names_of(&self, accounts: &[Account]) -> Vec<(String, String)> {
        let names = self.read(|store| store.names_of(accounts)).ok().flatten();
        let said = || accounts.iter().map(|it| (it.id.clone(), it.name.clone()));
        names.unwrap_or_else(|| said().collect())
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
    pub fn visited(&self, id: u64, cx: &App) -> Task<()> {
        let mut away = self.away();
        cx.background_spawn(async move {
            // Without it, only the lists of what was open last miss one.
            let _ = away.with(|store| store.visit(id, Utc::now()));
        })
    }

    /// [`WikiCopy::read`] on another thread, with a connection of its own.
    pub fn read_soon<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
        cx: &App,
    ) -> Task<Result<Option<T>, StoreError>> {
        let way = self.away();
        cx.background_spawn(async move {
            let read = |way: &Away| read(&Store::read_only(&way.path, &way.key)?);
            way.with_copy(read).transpose()
        })
    }

    /// Changes the copy in the background, because it can have to wait for sync, which writes too.
    /// Gives `None` while there is no copy.
    pub fn write<T: Send + 'static>(
        &self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
        cx: &App,
    ) -> Task<Option<Result<T, StoreError>>> {
        let way = self.away();
        cx.background_spawn(async move { way.write(act) })
    }

    /// The same right now, for when there is no later.
    pub fn write_now<T>(
        &self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Option<Result<T, StoreError>> {
        self.away().write(act)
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
    /// Gives `None` while there is no copy, and after the window is done with every file.
    fn with_copy<T>(&self, act: impl FnOnce(&Away) -> T) -> Option<T> {
        let act = || (!self.is_shut && self.path.exists()).then(|| act(self));
        self.reader.read(act).flatten()
    }

    pub(super) fn write<T>(
        self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Option<Result<T, StoreError>> {
        self.with_copy(|way| Store::open(&way.path, &way.key).and_then(|mut it| act(&mut it)))
    }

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
        if let WikiEvent::Made { was, id } = event {
            self.content_is_made(was, id, cx);
            self.space_is_made(was, id, cx);
        }
        self.tell_pages(&event, cx);
        self.tell_tree(&event, cx);
        let has_other_pages = matches!(
            event,
            WikiEvent::Tree(_)
                | WikiEvent::Changed(_)
                | WikiEvent::Gone(_)
                | WikiEvent::Spaces
                | WikiEvent::People
                | WikiEvent::Made { .. }
                | WikiEvent::Unreadable { .. }
        );
        if has_other_pages {
            self.panel.update(cx, |panel, cx| panel.forget_pages(cx));
        }
        if event == WikiEvent::Edits {
            self.tell_refused(cx);
            self.read_wiki_edits(cx);
        }
        self.wiki
            .finder
            .update(cx, |finder, cx| finder.hear(&event, cx));
        if let WikiEvent::Gone(gone) = &event {
            tidy_files(&self.wiki.copy, self.session(), gone, cx);
        }
        self.tell_home(&event, cx);
        self.tell_lists(&event, cx);
        self.tell_tasks(&event, cx);
        self.tell_people(&event, cx);
        self.overview_came(cx);
        self.tell_docs(&event, cx);
        for page in self.screens.all::<FilesPage>() {
            page.update(cx, |page, cx| page.hear(&event, cx));
        }
        match event {
            WikiEvent::Notices { new, is_first } => self.take_page_notices(new, is_first, cx),
            // One that is gone or in the trash takes them along, and a title can be another.
            WikiEvent::Gone(_) | WikiEvent::Changed(_) | WikiEvent::People => {
                self.page_notices_changed(cx);
            }
            WikiEvent::Edits => self.tell_stopped_files(cx),
            WikiEvent::Problem(why) => {
                self.wiki.problem = why.map(Into::into);
                cx.notify();
            }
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
