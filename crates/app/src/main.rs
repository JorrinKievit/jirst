// No console window next to the app. Debug builds keep it for error output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agents;
mod all_work;
mod assets;
mod avatars;
mod board;
mod charts;
mod components;
mod create;
mod create_board;
mod dashboards;
mod desktop;
mod edit;
mod editor;
mod fields;
mod filter_bar;
mod filters;
mod for_you;
mod gallery;
mod insights;
mod item_picker;
mod jql_editor;
mod message;
mod new_files;
mod notifications;
mod palette;
mod panel;
mod plan;
mod releases;
mod reports;
mod sample;
mod sample_charts;
mod sample_fields;
mod screens;
mod settings;
mod share;
mod shell;
mod shortcuts;
mod sidebar;
mod sign_in;
mod space;
mod sprints;
mod table;
#[cfg(test)]
mod testing;
mod theme;
mod timeline;
mod ui;
mod updates;
mod waiting_dialog;
mod wallboard;
mod wiki;
mod window_tabs;

use std::{
    env,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Instant,
};

use crate::message::Notification;
use async_channel::Sender;
use gpui_kit::{
    Bounds, Context, Entity, IntoElement, Render, SharedString, Subscription, Task,
    TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowOptions,
    component::{
        Theme, TitleBar, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    api::Client,
    edits::EditState,
    files::{self, Files},
    model::Credentials,
    notices::NoticeStore,
    session::{self, Keychain, Secrets, Session, SessionError},
    store::{Store, StoreError},
    sync::{SyncEvent, SyncHandle, Syncer, choose_spaces},
};

use shell::{Shell, ShellEvent};
use sign_in::{ChooseSpaces, SignIn, SignedIn, SpaceChoice, title};
use theme::ActiveRoles;
use window_tabs::TabPlace;

pub type Connect = Arc<dyn Fn(Credentials) -> Result<Session, SessionError> + Send + Sync>;
pub type StartSync =
    Arc<dyn Fn(&Session, Sender<SyncEvent>) -> Result<Option<SyncHandle>, StoreError>>;

/// Everything outside the window. Tests replace it.
#[derive(Clone)]
pub struct Services {
    pub dir: PathBuf,
    pub secrets: Arc<dyn Secrets>,
    pub connect: Connect,
    pub start_sync: StartSync,
}

impl Services {
    fn real(dir: PathBuf) -> Services {
        let folder = dir.clone();
        Services {
            dir,
            secrets: Arc::new(Keychain),
            connect: Arc::new(move |credentials| {
                let client = Client::new(credentials.clone());
                session::sign_in(&folder, &Keychain, &client, credentials)
            }),
            start_sync: Arc::new(|session, events| {
                let store = Store::open(&session.db_path, &session.db_key)?;
                let client = Client::new(session.credentials.clone());
                let syncer = Syncer::new(client, store, session.account.clone(), events)
                    .with_files(Files::open(session)?)?
                    .with_confluence(session);
                Ok(Some(SyncHandle::start(syncer)))
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    SignIn,
    ChooseSpaces,
    /// The next session waits until the sync of the one before it stopped.
    Opening,
    Main,
    Unreadable,
    SigningOut,
}

enum State {
    SignIn(Entity<SignIn>),
    ChooseSpaces(Entity<ChooseSpaces>),
    Opening {
        /// Stays in view while we wait.
        behind: Option<Entity<Shell>>,
        #[allow(dead_code, reason = "dropping it would stop the work")]
        work: Task<()>,
    },
    Main(Entity<Shell>),
    /// The local copy can't be opened.
    Unreadable {
        session: Session,
        reason: SharedString,
    },
    SigningOut(#[allow(dead_code, reason = "dropping it would stop the work")] Task<()>),
}

/// The whole window: decides which screen is shown.
pub struct Jirst {
    services: Services,
    state: State,
    /// Sync that has to stop before anything else uses the local copy. It can be sending an edit,
    /// and a second one would send that again.
    closing: Option<SyncHandle>,
    /// The page of Confluence that someone was writing when they had to sign in again, and who.
    writing: Option<(String, u64)>,
    _screen: Option<Subscription>,
    _renewing: Option<Subscription>,
    _appearance: Subscription,
}

impl Jirst {
    pub fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Jirst {
        let mut jirst = Jirst {
            services,
            // Replaced below, before anything is drawn.
            state: State::SigningOut(Task::ready(())),
            closing: None,
            writing: None,
            _screen: None,
            _renewing: None,
            _appearance: cx.observe_window_appearance(window, |_, window, cx| {
                theme::Appearance::follow(window, cx);
            }),
        };
        match session::resume(&jirst.services.dir, &*jirst.services.secrets) {
            Ok(Some(session)) => jirst.open(session, window, cx),
            Ok(None) => jirst.show_sign_in(None, window, cx),
            Err(error) => jirst.show_sign_in(Some(error.to_string()), window, cx),
        }
        jirst
    }

    pub fn screen(&self) -> Screen {
        match self.state {
            State::SignIn(_) => Screen::SignIn,
            State::ChooseSpaces(_) => Screen::ChooseSpaces,
            State::Opening { .. } => Screen::Opening,
            State::Main(_) => Screen::Main,
            State::Unreadable { .. } => Screen::Unreadable,
            State::SigningOut(_) => Screen::SigningOut,
        }
    }

    fn show_sign_in(&mut self, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let connect = self.services.connect.clone();
        let view = cx.new(|cx| {
            let view = SignIn::new(connect, None, window, cx);
            match error {
                Some(error) => view.with_error(error),
                None => view,
            }
        });
        self._screen = Some(
            cx.subscribe_in(&view, window, |this, _, event, window, cx| {
                let SignedIn(session) = event;
                this.open(session.clone(), window, cx);
            }),
        );
        self.state = State::SignIn(view);
        cx.notify();
    }

    /// Closes the main window. Its sync goes on until its last request is done.
    fn close(&mut self, shell: &Entity<Shell>, cx: &mut Context<Self>) {
        let sync = shell.update(cx, |shell, cx| shell.close(cx));
        self.closing = sync.or(self.closing.take());
    }

    /// Opens a session as soon as the sync that was closed has stopped.
    fn open_next(
        &mut self,
        session: Session,
        behind: Option<Entity<Shell>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = self.closing.take() else {
            return self.open(session, window, cx);
        };
        let stopping = cx.background_spawn(async move { sync.stop() });
        self._screen = None;
        let work = cx.spawn_in(window, async move |this, cx| {
            stopping.await;
            let _ = this.update_in(cx, |this, window, cx| this.open(session, window, cx));
        });
        self.state = State::Opening { behind, work };
        cx.notify();
    }

    /// Opens the local copy of a session and starts syncing it.
    fn open(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let (sender, events) = async_channel::unbounded();
        let opened = Store::open(&session.db_path, &session.db_key)
            .and_then(|store| Ok((store, (self.services.start_sync)(&session, sender)?)));
        let (store, sync) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let reason = match error {
                    StoreError::WrongKey => "".into(),
                    error => error.to_string().into(),
                };
                self._screen = None;
                self.state = State::Unreadable { session, reason };
                return cx.notify();
            }
        };
        let me = session.account.account_id.clone();
        let shell = cx.new(|cx| Shell::new(session, store, sync, events, window, cx));
        if let Some((who, page)) = self.writing.take()
            && who == me
        {
            shell.update(cx, |shell, cx| shell.edit_content(page, window, cx));
        }
        self._screen =
            Some(cx.subscribe_in(
                &shell,
                window,
                |this, shell, event, window, cx| match event {
                    ShellEvent::SignOut => {
                        let session = shell.read(cx).session().clone();
                        this.ask_sign_out(session, Some(shell.clone()), window, cx)
                    }
                    ShellEvent::SignInAgain => this.ask_token(shell, window, cx),
                    ShellEvent::ChooseSpaces => this.ask_spaces(shell, window, cx),
                    ShellEvent::RestartToUpdate => this.restart_to_update(shell, window, cx),
                },
            ));
        updates::say_what_changed(&shell, window, cx);
        self.state = State::Main(shell);
        cx.notify();
    }

    /// Saves everything and lets go of the local copy before Jirst starts again.
    fn restart_to_update(
        &mut self,
        shell: &Entity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(updater) = updates::of(cx) else {
            return;
        };
        if let Err(reason) = shell.update(cx, |shell, cx| shell.can_save(cx)) {
            let error = format!("Jirst didn't start again. {reason}");
            return window.push_notification(Notification::error(error).stays(), cx);
        }
        self.close(shell, cx);
        let sync = self.closing.take();
        // An edit can be on its way. The next Jirst would not know whether it arrived.
        let stopping = cx.background_spawn(async move {
            if let Some(sync) = sync {
                sync.stop();
            }
        });
        self._screen = None;
        let work = cx.spawn(async move |_, cx| {
            stopping.await;
            cx.update(|cx| updates::restart(&updater, cx));
        });
        let behind = Some(shell.clone());
        self.state = State::Opening { behind, work };
        cx.notify();
    }

    fn ask_spaces(&mut self, shell: &Entity<Shell>, window: &mut Window, cx: &mut Context<Self>) {
        self.close(shell, cx);
        let shell = shell.read(cx);
        let (session, spaces) = (shell.session().clone(), shell.spaces().to_vec());
        let view = cx.new(|cx| ChooseSpaces::new(&spaces, window, cx));
        let chosen = move |this: &mut Jirst,
                           _: &Entity<ChooseSpaces>,
                           choice: &SpaceChoice,
                           window: &mut Window,
                           cx: &mut Context<Jirst>| {
            let keys = match choice {
                SpaceChoice::Copy(keys) => keys,
                SpaceChoice::SignOut => {
                    return this.ask_sign_out(session.clone(), None, window, cx);
                }
            };
            let saved = Store::open(&session.db_path, &session.db_key)
                .and_then(|mut store| choose_spaces(&mut store, keys));
            if let Err(error) = saved {
                let error = Notification::error(error.to_string());
                return window.push_notification(error, cx);
            }
            this.open_next(session.clone(), None, window, cx);
        };
        self._screen = Some(cx.subscribe_in(&view, window, chosen));
        self.state = State::ChooseSpaces(view);
        cx.notify();
    }

    /// Asks only for a new token. The local copy stays readable behind it.
    fn ask_token(&mut self, shell: &Entity<Shell>, window: &mut Window, cx: &mut Context<Self>) {
        let old = shell.read(cx).session().credentials.clone();
        let connect = self.services.connect.clone();
        let view = cx.new(|cx| SignIn::new(connect, Some(old), window, cx));
        let shell = shell.clone();
        let signed_in = move |this: &mut Jirst,
                              _: &Entity<SignIn>,
                              SignedIn(session): &SignedIn,
                              window: &mut Window,
                              cx: &mut Context<Jirst>| {
            window.close_dialog(cx);
            let page = shell.read(cx).page_in_editor(cx);
            let me = shell.read(cx).session().account.account_id.clone();
            this.writing = page.map(|page| (me, page));
            this.close(&shell, cx);
            this.open_next(session.clone(), Some(shell.clone()), window, cx);
        };
        self._renewing = Some(cx.subscribe_in(&view, window, signed_in));
        let form = view.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Sign in again")
                // Enter belongs to the form. It would close the dialog before Jira answered.
                .on_ok(|_, _, _| false)
                // Coming back from the browser with a token often starts with a click here.
                .overlay_closable(false)
                .w(px(408.))
                .child(view.clone())
        });
        // By itself, a dialog starts at the first thing that Tab gets to, and that is a link.
        form.update(cx, |form, cx| form.focus_token(window, cx));
    }

    fn ask_sign_out(
        &mut self,
        session: Session,
        shell: Option<Entity<Shell>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let unsent = unsent_edits(&session).ok();
        let count = unsent.as_ref().map(Unsent::len);
        let title: SharedString = match count {
            None | Some(0) => "Sign out?".into(),
            Some(1) => "Sign out and lose 1 edit?".into(),
            Some(count) => format!("Sign out and lose {count} edits?").into(),
        };
        let deletes = "deletes the local copy and your token from this computer.";
        let description: SharedString = match &unsent {
            None => format!(
                "Changes that Jira or Confluence doesn't have yet will be lost. This {deletes}"
            )
            .into(),
            Some(unsent) => match unsent.words() {
                None => format!("This {deletes} Nothing changes in Jira.").into(),
                Some(lost) => format!("{lost} This also {deletes}").into(),
            },
        };
        let plans = std::rc::Rc::new(plans(&session));
        let templates = own_templates(&session);
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (this, session, shell) = (this.clone(), session.clone(), shell.clone());
            let unsent = unsent.clone();
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .description(description.clone())
                .children(plan::lost(&plans))
                .children(templates.clone().map(|text| div().text_sm().child(text)))
                .ok_text("Sign out")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(shell) = &shell {
                            this.close(shell, cx);
                        }
                        this.sign_out(session.clone(), unsent.clone(), window, cx);
                    });
                    true
                })
        });
    }

    /// Deletes everything of this session. Its local copy must be closed, except by sync.
    /// `agreed` is what the person knows will be lost. `None` when Jirst couldn't tell them.
    fn sign_out(
        &mut self,
        session: Session,
        agreed: Option<Unsent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dir, secrets) = (self.services.dir.clone(), self.services.secrets.clone());
        let old = session.clone();
        let sync = self.closing.take();
        let leaving = cx.background_spawn(async move {
            // Sync has the file open until its last request is done.
            if let Some(sync) = sync {
                sync.stop();
            }
            // Something can have been added since the question. When Jirst can't tell any more, it
            // asks again and says so.
            if let Some(agreed) = agreed
                && unsent_edits(&old).map_or(true, |unsent| unsent.has_more_than(&agreed))
            {
                return None;
            }
            // Only the local copy knows what can still be on the desktop.
            let tags = desktop_tags(&old);
            Some((old, tags))
        });
        self._screen = None;
        self.state = State::SigningOut(cx.spawn_in(window, async move |this, cx| {
            let result = match leaving.await {
                None => Ok(false),
                Some((old, tags)) => {
                    let gone = cx.update(|_, cx| {
                        let gone = tags.iter().map(|tag| cx.dismiss_system_notification(tag));
                        gone.chain([desktop::clear(cx)]).collect::<Vec<_>>()
                    });
                    for it in gone.unwrap_or_default() {
                        it.await;
                    }
                    let signing_out =
                        async move { session::sign_out(&dir, &*secrets, old).map(|()| true) };
                    cx.background_executor().spawn(signing_out).await
                }
            };
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(true) => {
                    avatars::Avatars::stop(cx);
                    this.show_sign_in(None, window, cx)
                }
                Ok(false) => {
                    this.open(session.clone(), window, cx);
                    let shell = match &this.state {
                        State::Main(shell) => Some(shell.clone()),
                        _ => None,
                    };
                    this.ask_sign_out(session, shell, window, cx);
                }
                Err(error) => {
                    this.open(session, window, cx);
                    let error = format!("Signing out didn't work. {error}");
                    window.push_notification(Notification::error(error), cx);
                }
            });
        }));
        cx.notify();
    }

    fn unreadable(
        &self,
        session: &Session,
        reason: &SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (retry, copy) = (session.clone(), session.clone());
        let explanation =
            format!("Copying again gets everything from Jira. {LOST_EDITS} {LOST_HERE}");
        // Trying again can only help when it isn't about the key.
        let can_help = !reason.is_empty();
        let copy_again = Button::new("copy-again")
            .label("Copy again")
            .when(!can_help, Button::primary)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.ask_copy_again(copy.clone(), window, cx);
            }));
        let try_again = Button::new("try-again")
            .label("Try again")
            .when(can_help, Button::primary)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(retry.clone(), window, cx);
                if matches!(this.state, State::Unreadable { .. }) {
                    let error = Notification::error("The local copy still can't be opened.");
                    window.push_notification(error, cx);
                }
            }));
        let buttons = match can_help {
            true => [try_again, copy_again],
            false => [copy_again, try_again],
        };
        v_flex()
            .gap_4()
            .w(px(400.))
            .child(title("The local copy can't be opened"))
            .when(!reason.is_empty(), |view| {
                view.child(div().text_sm().child(reason.clone()))
            })
            .child(div().text_sm().child(explanation))
            .child(h_flex().gap_2().children(buttons))
    }

    fn ask_copy_again(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let description: SharedString = format!(
            "This deletes the local copy and gets everything from Jira again. {LOST_EDITS} \
             {LOST_HERE}"
        )
        .into();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (this, session) = (this.clone(), session.clone());
            dialog
                .bg(cx.roles().menu)
                .title("Copy again?")
                .description(description.clone())
                .ok_text("Copy again")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let tags = desktop_tags(&session);
                        if let Err(error) = session::delete_copy(&session.db_path) {
                            let error = Notification::error(error.to_string());
                            return window.push_notification(error, cx);
                        }
                        for tag in &tags {
                            cx.dismiss_system_notification(tag).detach();
                        }
                        desktop::clear(cx).detach();
                        this.open(session.clone(), window, cx);
                    });
                    true
                })
        });
    }
}

const LOST_EDITS: &str = "Changes that Jira doesn't have yet will be lost.";
const LOST_HERE: &str = "So will the plans, saved views and templates on this computer.";

/// The messages that can still be on the desktop. None when the local copy can't be read.
fn desktop_tags(session: &Session) -> Vec<String> {
    let store = Store::open(&session.db_path, &session.db_key);
    let tags = store.and_then(|store| store.desktop_tags());
    // Opening it would make the file.
    let path = session.wiki_path();
    let pages = path.exists().then(|| {
        let store = jirst_core::wiki::Store::open(&path, &session.db_key)?;
        store.desktop_tags()
    });
    let pages = pages.and_then(Result::ok).unwrap_or_default();
    tags.unwrap_or_default()
        .into_iter()
        .chain(pages)
        .map(|it| it.0)
        .collect()
}

/// Every plan in the local copy. Without an answer there is nothing to name.
fn plans(session: &Session) -> Vec<plan::Kept> {
    let store = Store::open(&session.db_path, &session.db_key);
    let site = &session.credentials.site;
    store.map(|it| plan::kept(&it, site)).unwrap_or_default()
}

/// What to say about someone's own templates before they go.
fn own_templates(session: &Session) -> Option<SharedString> {
    // Without a copy that opens there is nothing to name, as with the plans.
    let store = Store::open(&session.db_path, &session.db_key).ok()?;
    match store.templates() {
        Ok(all) => lost_templates(&all.into_iter().map(|it| it.name).collect::<Vec<_>>()),
        Err(_) => Some("Your own templates go too. Jirst can't read them.".into()),
    }
}

fn lost_templates(names: &[String]) -> Option<SharedString> {
    let all = list_names(names);
    let text = match names.len() {
        0 => return None,
        1 => format!("Your template {all} is only on this computer, and goes too."),
        _ => format!("Your templates {all} are only on this computer, and go too."),
    };
    Some(text.into())
}

/// What signing out loses: for every change the thing it is about.
#[derive(Clone)]
struct Unsent {
    /// Work items and dashboards.
    jira: Vec<About>,
    /// Pages, also for comments on them.
    confluence: Vec<About>,
}

#[derive(Clone)]
struct About {
    /// Of the change itself, because there can be several about one thing.
    id: String,
    name: String,
}

impl Unsent {
    fn len(&self) -> usize {
        self.jira.len() + self.confluence.len()
    }

    /// Whether this has a change that `shown` doesn't. Not by counting them, because one that was
    /// sent meanwhile would hide a new one.
    fn has_more_than(&self, shown: &Unsent) -> bool {
        let is_more = |now: &[About], shown: &[About]| {
            now.iter()
                .any(|it| !shown.iter().any(|shown| shown.id == it.id))
        };
        is_more(&self.jira, &shown.jira) || is_more(&self.confluence, &shown.confluence)
    }

    /// `None` when nothing is lost.
    fn words(&self) -> Option<String> {
        let one = |who: &str, all: &[About]| {
            let these = match all.len() {
                0 => return None,
                1 => "this change",
                _ => "these changes",
            };
            let names: Vec<String> = all.iter().map(|it| it.name.clone()).collect();
            let names = list_names(&names);
            Some(format!("{who} doesn't have {these} to {names} yet."))
        };
        let both = [one("Jira", &self.jira), one("Confluence", &self.confluence)];
        let words: Vec<String> = both.into_iter().flatten().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

fn unsent_edits(session: &Session) -> Result<Unsent, StoreError> {
    let store = Store::open(&session.db_path, &session.db_key)?;
    let unsent = store.edits()?.into_iter();
    let unsent = unsent.filter(|it| it.state != EditState::Sent);
    let names = store.dashboards()?;
    let waiting = store.waiting()?.into_iter().map(|it| {
        let found = names.iter().find(|name| name.id == it.dashboard);
        About {
            name: found.map_or("a dashboard".into(), |it| it.name.clone()),
            id: format!("dashboard {}", it.id),
        }
    });
    let edits = unsent.map(|edit| About {
        id: format!("edit {}", edit.id),
        name: edit.key,
    });
    Ok(Unsent {
        jira: edits.chain(waiting).collect(),
        confluence: unsent_in_confluence(session)?,
    })
}

fn unsent_in_confluence(session: &Session) -> Result<Vec<About>, StoreError> {
    let path = session.wiki_path();
    // Someone without Confluence doesn't have this file.
    if !path.exists() {
        return Ok(Vec::new());
    }
    let unsent = jirst_core::wiki::Store::read_only(&path, &session.db_key)?.unsent()?;
    let all = unsent.into_iter().map(|it| About {
        id: format!("{} {}", it.content, it.what),
        name: match it.title {
            None => "a page that is gone".into(),
            Some(title) if title.trim().is_empty() => "a page without a title".into(),
            Some(title) => title,
        },
    });
    Ok(all.collect())
}

/// `ABC-1, ABC-2 and ABC-3`, each of them once and at most five.
fn list_names(keys: &[String]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for key in keys {
        if !names.contains(&&**key) {
            names.push(key);
        }
    }
    let more = names.len().saturating_sub(5);
    names.truncate(5);
    let more = format!("{more} more");
    if more != "0 more" {
        names.push(&more);
    }
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, others)) => format!("{} and {last}", others.join(", ")),
        None => String::new(),
    }
}

impl Render for Jirst {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top = window.viewport_size().height * 0.16;
        let shell = match &self.state {
            State::Main(shell) => Some(shell.read(cx)),
            _ => None,
        };
        // Nothing is above what fills the screen for a room full of people.
        let is_covered = window.is_fullscreen() && shell.is_some_and(Shell::is_covered);
        let strip = shell.and_then(|it| it.strip_in(TabPlace::TitleBar));
        let roles = cx.roles();
        let bar = (!is_covered).then(|| window_tabs::title_bar(strip, cx));
        let window = div().flex_1().min_h_0().w_full();
        // From the top, so nothing jumps when a message appears below a field.
        let centered = v_flex().size_full().items_center().pt(top).pb_4();
        let content = match &self.state {
            State::Main(shell) => window.child(shell.clone()),
            State::Opening {
                behind: Some(shell),
                ..
            } => window
                .relative()
                .child(shell.clone())
                // Its sync has stopped, so it doesn't take clicks any more.
                .child(div().absolute().inset_0().occlude()),
            State::Opening { behind: None, .. } => window.child(centered.child("Opening…")),
            State::SignIn(view) => window.child(centered.child(view.clone())),
            State::ChooseSpaces(view) => window.child(centered.child(view.clone())),
            State::SigningOut(_) => window.child(centered.child("Signing out…")),
            State::Unreadable { session, reason } => {
                window.child(centered.child(self.unreadable(session, reason, cx)))
            }
        };
        v_flex()
            .size_full()
            .bg(roles.page)
            .text_color(roles.text)
            .children(bar)
            .child(content)
    }
}

/// A window with one sentence, for when Jirst can't start.
struct Message(SharedString);

impl Render for Message {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let content = v_flex()
            .flex_1()
            .p_4()
            .gap_4()
            .items_center()
            .justify_center()
            .child(self.0.clone())
            .child(
                Button::new("close")
                    .primary()
                    .label("Close")
                    .on_click(|_, _, cx| cx.quit()),
            );
        v_flex()
            .size_full()
            .bg(roles.page)
            .text_color(roles.text)
            .child(window_tabs::title_bar(None, cx))
            .child(content)
    }
}

static STARTED: OnceLock<Instant> = OnceLock::new();
static MEASURED: OnceLock<()> = OnceLock::new();

fn since_start() -> std::time::Duration {
    STARTED.get_or_init(Instant::now).elapsed()
}

/// With `JIRST_TIMING=1`, prints once how long it took until the sidebar was drawn.
fn print_start_time() {
    if MEASURED.set(()).is_ok() && env::var_os("JIRST_TIMING").is_some() {
        println!("sidebar drawn after {} ms", since_start().as_millis());
    }
}

fn main() {
    let _ = STARTED.set(Instant::now());
    // Only for who builds Jirst.
    if cfg!(debug_assertions) && env::args().nth(1).as_deref() == Some("gallery") {
        return show_gallery();
    }
    let dir = session::data_dir().ok_or("Jirst can't find a folder for its files.".to_string());
    let locked = dir.and_then(|dir| match session::lock(&dir) {
        Ok(lock) => {
            // Before anything of the local copy is open.
            if updates::install(&dir) {
                std::process::exit(0);
            }
            // Someone can still have one open. It goes away at a later start.
            let _ = files::empty_opened(&dir);
            // After a crash, the pages of a PDF can still be there.
            jirst_core::wiki::export::clean_up();
            Ok((dir, lock))
        }
        Err(error) => Err(error.to_string()),
    });
    let ahead = locked.as_ref().ok();
    let ahead = ahead.map(|(dir, _)| board::ReadAhead::start(dir.clone(), Arc::new(Keychain)));
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            if let Some(ahead) = ahead {
                cx.set_global(ahead);
            }
            gpui_kit::init(cx);
            theme::init(cx);
            shortcuts::init(cx);
            editor::init(cx);
            jql_editor::init(cx);
            fields::init(cx);
            create::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if let Ok((dir, _)) = &locked {
                desktop::init(dir, cx);
                updates::init(dir, cx);
            }
            let window_size = match &locked {
                Ok(_) => size(px(1280.), px(800.)),
                Err(_) => size(px(420.), px(194.)),
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    window_size,
                    cx,
                ))),
                window_min_size: locked.is_ok().then_some(size(px(720.), px(480.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(session::NAME.into()),
                    ..TitleBar::title_bar_options()
                }),
                // Elsewhere the system does this. Some desktops of Linux draw a bar of their own
                // above ours, unless the window says that it has one.
                window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Client),
                ..TitleBar::window_options()
            };
            match locked {
                Ok((dir, lock)) => {
                    // Held until the app quits.
                    cx.set_global(RunningLock(lock));
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        Theme::sync_system_appearance(Some(window), cx);
                        cx.new(|cx| Jirst::new(Services::real(dir), window, cx))
                    })
                    .detach_and_log_err(cx);
                }
                Err(message) => {
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        Theme::sync_system_appearance(Some(window), cx);
                        cx.new(|_| Message(message.into()))
                    })
                    .detach_and_log_err(cx);
                }
            }
        });
}

/// The design system on one page, without a Jira site.
fn show_gallery() {
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            editor::init(cx);
            jql_editor::init(cx);
            fields::init(cx);
            create::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                cx.new(|cx| gallery::Gallery::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}

struct RunningLock(#[allow(dead_code, reason = "held, never read")] session::Lock);

impl gpui_kit::Global for RunningLock {}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use gpui_kit::{TestAppContext, test::TestWindowExt};
    use jirst_core::{
        edits::Change,
        model::WorkItem,
        store::DbKey,
        sync::{Command, SyncEvent},
    };

    use super::*;
    use crate::testing::{TestApp, space};

    #[gpui_kit::test]
    fn starts_on_the_main_screen_when_signed_in(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        assert_eq!(app.screen(), Screen::Main);
    }

    #[gpui_kit::test]
    fn starts_on_the_sign_in_screen_without_a_session(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| panic!("nobody signs in"));
        assert_eq!(app.screen(), Screen::SignIn);
    }

    #[gpui_kit::test]
    fn large_site_asks_for_spaces(cx: &mut TestAppContext) {
        let spaces = vec![space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        let mut app = TestApp::signed_in(cx, spaces);
        app.sync_says(SyncEvent::ChooseSpaces);
        assert_eq!(app.screen(), Screen::ChooseSpaces);
        app.window(|window, cx| {
            assert!(window.find("copy-spaces").disabled().unwrap());
            window.input("bet", cx);
            assert!(window.try_find("space-AB").is_none());
        });
        app.click("space-CD");
        app.click("copy-spaces");
        assert_eq!(app.screen(), Screen::Main);
        let shell = app.shell();
        app.cx
            .read(|cx| assert_eq!(shell.read(cx).chosen_spaces(), Some(&["2".into()][..])));
    }

    #[gpui_kit::test]
    fn choosing_spaces_with_the_keyboard(cx: &mut TestAppContext) {
        let spaces = (1..=50).map(|id| space(&id.to_string(), &format!("S{id}"), "Space"));
        let mut app = TestApp::signed_in(cx, spaces.collect());
        app.sync_says(SyncEvent::ChooseSpaces);
        app.window(|window, cx| {
            window.press("tab", cx);
            window.press("down", cx);
            window.press("space", cx);
            window.press("end", cx);
            window.press("space", cx);
        });
        app.click("copy-spaces");
        let shell = app.shell();
        app.cx.read(|cx| {
            let chosen = shell.read(cx).chosen_spaces().map(<[_]>::to_vec);
            // By key, S10 is the second one and S9 the last.
            assert_eq!(chosen, Some(vec!["10".into(), "9".into()]));
        });
    }

    #[gpui_kit::test]
    fn choosing_spaces_fits_in_a_small_window(cx: &mut TestAppContext) {
        let spaces = (1..=50).map(|id| space(&id.to_string(), &format!("S{id}"), "Space"));
        let mut app = TestApp::signed_in(cx, spaces.collect());
        app.sync_says(SyncEvent::ChooseSpaces);
        for (width, height) in [(1920., 1000.), (1280., 640.), (720., 480.)] {
            app.cx
                .simulate_window_resize(app.handle, size(px(width), px(height)));
            app.window(|window, _| {
                let button = window.find("copy-spaces").bounds();
                let first = window.find("space-S1").bounds();
                assert!(button.bottom() <= px(height), "{height}: {button:?}");
                assert!(first.bottom() < button.top(), "{height}: {first:?}");
            });
        }
    }

    #[gpui_kit::test]
    fn choosing_spaces_can_be_left_by_signing_out(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        app.sync_says(SyncEvent::ChooseSpaces);
        app.click("sign-out");
        assert_eq!(app.screen(), Screen::ChooseSpaces);
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
        assert_eq!(app.files(), Vec::<PathBuf>::new());
    }

    #[gpui_kit::test]
    fn sign_out_asks_first(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        app.shell()
            .update(app.cx, |_, cx| cx.emit(shell::ShellEvent::SignOut));
        app.settle();
        assert_eq!(app.screen(), Screen::Main);
        assert!(!app.files().is_empty());

        app.window(|window, cx| window.press("escape", cx));
        app.settle();
        assert!(!app.files().is_empty());

        app.shell()
            .update(app.cx, |_, cx| cx.emit(shell::ShellEvent::SignOut));
        app.settle();
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
        assert_eq!(app.files(), Vec::<PathBuf>::new());
    }

    #[gpui_kit::test]
    fn copy_again_asks_first(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        // Quitting ends the process, and with it what still has the file. Here nothing does that,
        // and Windows can't delete a file that is open.
        app.shell().update(app.cx, |shell, cx| shell.close(cx));
        app.quit();
        let is_copy = |path: &PathBuf| path.extension().is_some_and(|end| end == "db");
        let path = app.files().into_iter().find(is_copy).unwrap();
        std::fs::remove_file(&path).unwrap();
        drop(Store::open(&path, &DbKey::random().unwrap()).unwrap());

        app.start_again();
        assert_eq!(app.screen(), Screen::Unreadable);
        app.click("try-again");
        assert_eq!(app.screen(), Screen::Unreadable);
        app.click("copy-again");
        app.window(|window, cx| window.press("escape", cx));
        app.settle();
        assert_eq!(app.screen(), Screen::Unreadable);
        app.click("copy-again");
        app.click("ok");
        assert_eq!(app.screen(), Screen::Main);
    }

    /// Adds a comment to each of these work items, as if there was no connection.
    fn comment_on(app: &mut TestApp, keys: &[&str]) {
        let shell = app.shell();
        let session = app.cx.read(|cx| shell.read(cx).session().clone());
        let mut store = Store::open(&session.db_path, &session.db_key).unwrap();
        for key in keys {
            let id = key.split_once('-').unwrap().1.parse().unwrap();
            let item = WorkItem {
                id,
                key: (*key).into(),
                space_key: "AB".into(),
                updated: Utc::now(),
                fields: serde_json::json!({"summary": "Made up"}),
            };
            store.save_work_items(&[item]).unwrap();
            let body = jirst_core::adf::from_markdown("Hello");
            let change = Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            };
            store.add_edit(id, change, Utc::now()).unwrap();
        }
    }

    fn ask_sign_out(app: &mut TestApp) {
        app.shell()
            .update(app.cx, |_, cx| cx.emit(shell::ShellEvent::SignOut));
        app.settle();
    }

    #[gpui_kit::test]
    fn sign_out_counts_edits(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        comment_on(&mut app, &["AB-1", "AB-2"]);
        ask_sign_out(&mut app);
        // One more while the question is there, so it comes back.
        comment_on(&mut app, &["AB-1"]);
        app.click("ok");
        assert_eq!(app.screen(), Screen::Main);
        assert!(!app.files().is_empty());
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
        assert_eq!(app.files(), Vec::<PathBuf>::new());
    }

    #[gpui_kit::test]
    fn sign_out_counts_drafts_of_pages(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        let shell = app.shell();
        let session = app.cx.read(|cx| shell.read(cx).session().clone());
        let write = |page: u64| {
            let text = jirst_core::wiki::Text {
                title: format!("Page {page}"),
                doc: jirst_core::adf::from_markdown("Hello"),
                version: None,
            };
            let draft = jirst_core::wiki::Layer {
                content: page,
                kind: jirst_core::wiki::LayerKind::Draft,
                on: None,
                text,
                changed: Utc::now(),
            };
            let mut store =
                jirst_core::wiki::Store::open(&session.wiki_path(), &session.db_key).unwrap();
            store.put_layers(page, &[draft]).unwrap();
        };
        write(1);
        let words = unsent_edits(&session).unwrap().words();
        let named = "Confluence doesn't have this change to Page 1 yet.";
        assert_eq!(words.as_deref(), Some(named));
        ask_sign_out(&mut app);
        // One more while the question is there, so it comes back.
        write(2);
        app.click("ok");
        assert_eq!(app.screen(), Screen::Main);
        assert!(session.wiki_path().exists());
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
        assert_eq!(app.files(), Vec::<PathBuf>::new());
    }

    /// The file of Confluence can't be read any more after the question.
    #[gpui_kit::test]
    fn sign_out_asks_again_when_it_cant_tell(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        let shell = app.shell();
        let session = app.cx.read(|cx| shell.read(cx).session().clone());
        ask_sign_out(&mut app);
        std::fs::write(session.wiki_path(), [7; 8192]).unwrap();
        app.click("ok");
        assert_eq!(app.screen(), Screen::Main);
        assert!(session.wiki_path().exists());
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
        assert_eq!(app.files(), Vec::<PathBuf>::new());
    }

    fn lost(jira: &[&str], confluence: &[&str]) -> Unsent {
        let about = |all: &[&str]| {
            let all = all.iter().map(|it| About {
                id: it.to_string(),
                name: it.to_string(),
            });
            all.collect()
        };
        Unsent {
            jira: about(jira),
            confluence: about(confluence),
        }
    }

    #[test]
    fn one_that_was_sent_hides_nothing() {
        let shown = lost(&["AB-1"], &[]);
        assert!(!shown.has_more_than(&shown));
        assert!(!lost(&[], &[]).has_more_than(&shown));
        assert!(lost(&[], &["VAT"]).has_more_than(&shown));
        assert!(lost(&["AB-2"], &[]).has_more_than(&shown));
        assert!(lost(&["VAT"], &[]).has_more_than(&lost(&[], &["VAT"])));
    }

    #[test]
    fn names_what_each_product_misses() {
        let words = |jira: &[&str], confluence: &[&str]| lost(jira, confluence).words();
        assert_eq!(words(&[], &[]), None);
        let jira = "Jira doesn't have this change to AB-1 yet.";
        assert_eq!(words(&["AB-1"], &[]).as_deref(), Some(jira));
        let pages = "Confluence doesn't have these changes to VAT and Lunch yet.";
        assert_eq!(words(&[], &["VAT", "Lunch"]).as_deref(), Some(pages));
        let both = format!("{jira} {pages}");
        assert_eq!(words(&["AB-1"], &["VAT", "Lunch"]), Some(both));
    }

    /// Closing stores what was still typed about the same work item, after the shown one was sent.
    #[gpui_kit::test]
    fn sign_out_sees_another_edit_of_the_same_item(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        let shell = app.shell();
        let session = app.cx.read(|cx| shell.read(cx).session().clone());
        comment_on(&mut app, &["AB-1"]);
        let shown = unsent_edits(&session).unwrap();
        ask_sign_out(&mut app);
        let mut store = Store::open(&session.db_path, &session.db_key).unwrap();
        for edit in store.edits().unwrap() {
            store.discard_edit(edit.id).unwrap();
        }
        drop(store);
        comment_on(&mut app, &["AB-1"]);
        let now = unsent_edits(&session).unwrap();
        assert_eq!((shown.len(), now.len()), (1, 1));
        app.click("ok");
        assert_eq!(app.screen(), Screen::Main);
        app.click("ok");
        assert_eq!(app.screen(), Screen::SignIn);
    }

    #[test]
    fn names_own_templates() {
        let lost = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
            lost_templates(&names).map(String::from)
        };
        assert_eq!(lost(&[]), None);
        let one = "Your template Standup is only on this computer, and goes too.";
        assert_eq!(lost(&["Standup"]).as_deref(), Some(one));
        let two = "Your templates A and B are only on this computer, and go too.";
        assert_eq!(lost(&["A", "B"]).as_deref(), Some(two));
    }

    #[test]
    fn names_what_gets_lost() {
        let list = |keys: &[&str]| {
            let keys: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
            list_names(&keys)
        };
        assert_eq!(list(&["A-1"]), "A-1");
        assert_eq!(list(&["A-1", "A-2", "A-1"]), "A-1 and A-2");
        assert_eq!(list(&["A-1", "A-2", "A-3"]), "A-1, A-2 and A-3");
        let many = ["A-1", "A-2", "A-3", "A-4", "A-5", "A-6", "A-7"];
        assert_eq!(list(&many), "A-1, A-2, A-3, A-4, A-5 and 2 more");
    }

    #[gpui_kit::test]
    fn old_sync_is_gone_first(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let running = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(AtomicUsize::new(0));
        let start_sync: StartSync = {
            let (running, started) = (running.clone(), started.clone());
            Arc::new(move |_, _| {
                started.fetch_add(1, Ordering::SeqCst);
                assert_eq!(running.fetch_add(1, Ordering::SeqCst), 0, "two at once");
                let running = running.clone();
                Ok(Some(SyncHandle::stand_in(move |commands| {
                    while commands.recv().is_ok_and(|it| it != Command::Stop) {}
                    // Its last request takes a moment.
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    running.fetch_sub(1, Ordering::SeqCst);
                })))
            })
        };
        let mut app = TestApp::with_sync(cx, start_sync);
        app.shell()
            .update(app.cx, |_, cx| cx.emit(shell::ShellEvent::SignInAgain));
        app.settle();
        app.window(|window, cx| {
            window.input("another token", cx);
            window.press("enter", cx);
        });
        app.settle();
        assert_eq!(app.screen(), Screen::Main);
        assert_eq!(started.load(Ordering::SeqCst), 2);
    }
}
