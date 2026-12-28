//! What the screen tests share: a window without Jira, the keychain or sync.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};

use async_channel::Sender;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, SharedString, TestAppContext, WeakEntity, Window,
    base::Root, px, size, test::TestWindowExt,
};
use jirst_core::{
    api::ApiError,
    model::{Account, Credentials, RefKind, Reference, Token},
    session::{self, Secrets, SecretsError, Session, SessionError},
    site::SiteUrl,
    store::Store,
    sync::SyncEvent,
};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    Jirst, Screen, Services, StartSync, State,
    shell::Shell,
    shortcuts,
    sign_in::{Problem, SignIn},
    theme,
};

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Secrets for Memory {
    fn get(&self, name: &str) -> Result<Option<String>, SecretsError> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn set(&self, name: &str, value: &str) -> Result<(), SecretsError> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), SecretsError> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

/// One folder for sessions that a stubbed sign-in gives back.
static SIGNED_IN: LazyLock<TempDir> = LazyLock::new(|| tempfile::tempdir().unwrap());

fn remember(dir: &TempDir, secrets: &Memory) -> Session {
    let credentials = Credentials {
        site: SiteUrl::parse("example").unwrap(),
        email: "sam@example.com".into(),
        token: Token::new("made-up-token"),
    };
    let account = Account {
        account_id: "70121:sam".into(),
        // Long, because short names never break a layout.
        display_name: "Aleksandra Wiśniewska-Kowalczyk van den Heuvel".into(),
    };
    session::remember(dir.path(), secrets, credentials, account).unwrap()
}

/// A session as a successful sign-in gives it.
pub fn session() -> Session {
    remember(&SIGNED_IN, &Memory::default())
}

pub struct TestApp<'a> {
    pub cx: &'a mut TestAppContext,
    pub handle: AnyWindowHandle,
    /// Only the window keeps it, as in the real app.
    jirst: WeakEntity<Jirst>,
    services: Services,
    /// Sends events as sync would.
    pub events: Arc<Mutex<Option<Sender<SyncEvent>>>>,
    pub dir: Arc<TempDir>,
}

impl<'a> TestApp<'a> {
    pub fn signed_out(
        cx: &'a mut TestAppContext,
        connect: impl Fn(Credentials) -> Result<Session, SessionError> + Send + Sync + 'static,
    ) -> TestApp<'a> {
        let dir = tempfile::tempdir().unwrap();
        TestApp::start(cx, dir, Memory::default(), connect)
    }

    /// Signed in, with these spaces and boards in the local copy. Jira refuses every new token.
    pub fn signed_in(cx: &'a mut TestAppContext, references: Vec<Reference>) -> TestApp<'a> {
        TestApp::with_copy(cx, references, |_| {})
    }

    /// Like `signed_in`, with more in the local copy.
    pub fn with_copy(
        cx: &'a mut TestAppContext,
        references: Vec<Reference>,
        fill: impl FnOnce(&mut Store),
    ) -> TestApp<'a> {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Memory::default();
        let session = remember(&dir, &secrets);
        let mut store = Store::open(&session.db_path, &session.db_key).unwrap();
        for kind in [RefKind::Space, RefKind::Board] {
            let some = references.iter().filter(|reference| reference.kind == kind);
            store
                .replace_references(kind, &some.cloned().collect::<Vec<_>>())
                .unwrap();
        }
        fill(&mut store);
        drop(store);
        TestApp::start(cx, dir, secrets, |_| Err(ApiError::SignIn.into()))
    }

    /// Signed in with this in the place of sync. Jira accepts every new token.
    pub fn with_sync(cx: &'a mut TestAppContext, start_sync: StartSync) -> TestApp<'a> {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Memory::default();
        let session = remember(&dir, &secrets);
        let connect = move |_| Ok(session.clone());
        TestApp::start_with(cx, dir, secrets, connect, Some(start_sync))
    }

    fn start(
        cx: &'a mut TestAppContext,
        dir: TempDir,
        secrets: Memory,
        connect: impl Fn(Credentials) -> Result<Session, SessionError> + Send + Sync + 'static,
    ) -> TestApp<'a> {
        TestApp::start_with(cx, dir, secrets, connect, None)
    }

    fn start_with(
        cx: &'a mut TestAppContext,
        dir: TempDir,
        secrets: Memory,
        connect: impl Fn(Credentials) -> Result<Session, SessionError> + Send + Sync + 'static,
        start_sync: Option<StartSync>,
    ) -> TestApp<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            shortcuts::init(cx);
            crate::editor::init(cx);
            crate::jql_editor::init(cx);
            crate::fields::init(cx);
            crate::create::init(cx);
            cx.set_app_identity("Jirst.Tests", "Jirst");
        });
        let events = Arc::new(Mutex::new(None));
        let to_sync = events.clone();
        let services = Services {
            dir: dir.path().into(),
            secrets: Arc::new(secrets),
            connect: Arc::new(connect),
            start_sync: start_sync.unwrap_or_else(|| {
                Arc::new(move |_, sender| {
                    *to_sync.lock().unwrap() = Some(sender);
                    Ok(None)
                })
            }),
        };
        let (handle, jirst) = open(cx, &services);
        TestApp {
            cx,
            handle,
            jirst,
            services,
            events,
            dir: Arc::new(dir),
        }
    }

    /// Closes the window, and with it everything in it.
    pub fn quit(&mut self) {
        self.window(|window, _| window.remove_window());
        self.settle();
    }

    /// Quits and starts again from what is on disk.
    pub fn restart(&mut self) {
        self.quit();
        self.start_again();
    }

    /// What `main` does before there is a window.
    pub fn read_ahead(&mut self) {
        let (dir, secrets) = (self.services.dir.clone(), self.services.secrets.clone());
        let ahead = crate::board::ReadAhead::start(dir, secrets);
        self.cx.update(|cx| cx.set_global(ahead));
    }

    pub fn start_again(&mut self) {
        self.start_without_settling();
        self.settle();
    }

    /// Before anything that runs in the background is done.
    pub fn start_without_settling(&mut self) {
        (self.handle, self.jirst) = open(self.cx, &self.services);
    }

    pub fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            act(window, cx)
        };
        self.cx.update_window(self.handle, act).unwrap()
    }

    /// Looks at what is on the screen, without asking for another frame, unless the app did.
    pub fn peek<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let next = |_, window: &mut Window, cx: &mut App| window.simulate_next_frame(cx);
        while self.cx.update_window(self.handle, next).unwrap() > 0 {
            self.settle();
        }
        let act = |_, window: &mut Window, cx: &mut App| act(window, cx);
        self.cx.update_window(self.handle, act).unwrap()
    }

    pub fn click(&mut self, id: impl Into<SharedString>) {
        let id = id.into();
        self.window(|window, cx| window.click(id, cx));
        self.settle();
    }

    /// Lets time pass, also for timers.
    pub fn wait(&mut self, time: std::time::Duration) {
        self.cx.executor().advance_clock(time);
        self.settle();
    }

    pub fn settle(&mut self) {
        self.cx.run_until_parked();
    }

    pub fn sync_says(&mut self, event: SyncEvent) {
        let sender = self
            .events
            .lock()
            .unwrap()
            .clone()
            .expect("sync isn't running");
        sender.try_send(event).unwrap();
        self.settle();
    }

    fn jirst(&self) -> Entity<Jirst> {
        self.jirst.upgrade().expect("the window is closed")
    }

    pub fn screen(&mut self) -> Screen {
        let jirst = self.jirst();
        self.cx.read(|cx| jirst.read(cx).screen())
    }

    pub fn sign_in_error(&mut self) -> Option<Problem> {
        let view = self.sign_in();
        self.cx.read(|cx| view.read(cx).problem())
    }

    pub fn sign_in(&mut self) -> Entity<SignIn> {
        let jirst = self.jirst();
        self.cx.read(|cx| match &jirst.read(cx).state {
            State::SignIn(view) => view.clone(),
            _ => panic!("not on the sign-in screen"),
        })
    }

    pub fn shell(&mut self) -> Entity<Shell> {
        let jirst = self.jirst();
        self.cx.read(|cx| match &jirst.read(cx).state {
            State::Main(shell) => shell.clone(),
            _ => panic!("not on the main screen"),
        })
    }

    pub fn files(&self) -> Vec<PathBuf> {
        let files = std::fs::read_dir(self.dir.path()).unwrap();
        files.map(|file| file.unwrap().path()).collect()
    }
}

fn open(cx: &mut TestAppContext, services: &Services) -> (AnyWindowHandle, WeakEntity<Jirst>) {
    let mut jirst = None;
    // Below the bar at the top of the window, 800 are left.
    let window = cx.open_window(size(px(1280.), px(834.)), |window, cx| {
        let view = cx.new(|cx| Jirst::new(services.clone(), window, cx));
        jirst = Some(view.downgrade());
        Root::new(view, window, cx)
    });
    (window.into(), jirst.unwrap())
}

pub fn space(id: &str, key: &str, name: &str) -> Reference {
    let json = json!({"id": id, "key": key, "name": name, "projectTypeKey": "software"});
    Reference {
        kind: RefKind::Space,
        id: id.into(),
        name: name.into(),
        json,
    }
}

pub fn board(id: &str, name: &str, space_id: Option<u64>, space_type: &str) -> Reference {
    let mut json = json!({"id": id, "name": name});
    if let Some(space_id) = space_id {
        json["location"] = json!({"projectId": space_id, "projectTypeKey": space_type});
    }
    Reference {
        kind: RefKind::Board,
        id: id.into(),
        name: name.into(),
        json,
    }
}
