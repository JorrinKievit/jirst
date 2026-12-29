use std::sync::Mutex;

use gpui_kit::TestAppContext;

use super::*;
use crate::{
    Screen,
    board::tests::{click_label, has_label as has, is_on_screen},
    shell::Status,
    testing::TestApp,
};

const NEWS: &str = "### New\n- **Boats.** They float\n\n### Fixed\n- Oars";

/// GitHub and the disk.
#[derive(Default)]
struct Fake {
    newest: Mutex<Option<Update>>,
    is_offline: Mutex<bool>,
    /// What is wrong with a download.
    problem: Mutex<Option<UpdateError>>,
    pending: Mutex<Option<(Update, bool)>>,
    downloads: Mutex<usize>,
}

impl Source for Fake {
    fn check(&self) -> Result<Option<Update>, UpdateError> {
        match *self.is_offline.lock().unwrap() {
            true => Err(UpdateError::NoConnection),
            false => Ok(self.newest.lock().unwrap().clone()),
        }
    }
    fn download(&self, update: &Update) -> Result<(), UpdateError> {
        *self.downloads.lock().unwrap() += 1;
        match self.problem.lock().unwrap().take() {
            Some(problem) => Err(problem),
            None => {
                *self.pending.lock().unwrap() = Some((update.clone(), false));
                Ok(())
            }
        }
    }
    fn pending(&self) -> Option<(Update, bool)> {
        self.pending.lock().unwrap().clone()
    }
    fn try_again(&self) {
        if let Some((_, was_tried)) = self.pending.lock().unwrap().as_mut() {
            *was_tried = false;
        }
    }
}

fn update(minor: u32) -> Update {
    Update::made_up(Version::new(9, minor, 0), NEWS)
}

fn with_newest(update: Update) -> Arc<Fake> {
    let fake = Fake::default();
    *fake.newest.lock().unwrap() = Some(update);
    Arc::new(fake)
}

/// Jirst with this for updates, and what it remembers about them in `dir`.
fn open_with<'a>(cx: &'a mut TestAppContext, fake: &Arc<Fake>, dir: &Path) -> TestApp<'a> {
    let program = PathBuf::from("/apps/Jirst");
    cx.update(|cx| start(fake.clone(), program, dir, cx));
    TestApp::signed_in(cx, vec![])
}

fn first_look(app: &mut TestApp) {
    app.wait(FIRST_LOOK);
    app.settle();
    app.window(|_, _| {});
}

fn state(app: &mut TestApp) -> State {
    app.cx.update(|cx| of(cx).unwrap().read(cx).state.clone())
}

fn open_settings(app: &mut TestApp) {
    app.click("account");
    app.window(|_, _| {});
    click_label(app, "Personal settings");
    app.window(|_, _| {});
}

#[gpui_kit::test]
fn downloads_and_restarts(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    let mut app = open_with(cx, &fake, dir.path());
    assert!(!is_on_screen(&mut app, "update-jirst"));
    first_look(&mut app);
    assert_eq!(state(&mut app), State::Ready(update(1)));
    // It doesn't restart by itself, and says what is new first.
    click_label(&mut app, "Restart to update");
    app.window(|_, _| {});
    assert!(has(&mut app, "Jirst 9.1.0"));
    let mut restarted = app.cx.expect_restart();
    click_label(&mut app, "Restart now");
    app.settle();
    let (program, _) = restarted.try_recv().unwrap().unwrap();
    assert_eq!(program, Some(PathBuf::from("/apps/Jirst")));
    // The local copy is closed by then.
    assert_eq!(app.screen(), Screen::Opening);
}

#[gpui_kit::test]
fn a_full_disk_stops_the_restart(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    let mut app = open_with(cx, &fake, dir.path());
    first_look(&mut app);
    let mut restarted = app.cx.expect_restart();
    let shell = app.shell();
    shell.update(app.cx, |shell, cx| {
        let reason = "disk full".into();
        shell.status = Status::CopyFailed { reason };
        cx.emit(ShellEvent::RestartToUpdate)
    });
    app.settle();
    assert_eq!(app.screen(), Screen::Main);
    assert!(restarted.try_recv().is_ok_and(|it| it.is_none()));
}

#[gpui_kit::test]
fn by_hand(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    let mut app = open_with(cx, &fake, dir.path());
    open_settings(&mut app);
    click_label(&mut app, "Update automatically");
    first_look(&mut app);
    assert_eq!(state(&mut app), State::Found(update(1)));
    assert_eq!(*fake.downloads.lock().unwrap(), 0);
    app.window(|window, cx| window.close_dialog(cx));
    app.settle();
    click_label(&mut app, "Update to 9.1.0");
    app.window(|_, _| {});
    click_label(&mut app, "Download");
    app.settle();
    assert_eq!(state(&mut app), State::Ready(update(1)));
    // The next Jirst knows it too.
    let choices = fs::read_to_string(dir.path().join("updates.json")).unwrap();
    assert!(choices.contains("\"by_hand\":true"), "{choices}");
}

/// Without a connection nothing is said, unless someone asks.
#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    *fake.is_offline.lock().unwrap() = true;
    let mut app = open_with(cx, &fake, dir.path());
    first_look(&mut app);
    assert_eq!(state(&mut app), State::Newest);
    open_settings(&mut app);
    click_label(&mut app, "Check for updates");
    app.settle();
    app.window(|_, _| {});
    assert!(has(&mut app, "Jirst can't reach GitHub."));
    // It tries again by itself.
    *fake.is_offline.lock().unwrap() = false;
    app.wait(BETWEEN_LOOKS);
    app.settle();
    assert_eq!(state(&mut app), State::Ready(update(1)));
}

/// A lost connection isn't a problem to show, and the next look downloads it.
#[gpui_kit::test]
fn a_download_that_stops(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    *fake.problem.lock().unwrap() = Some(UpdateError::NoConnection);
    let mut app = open_with(cx, &fake, dir.path());
    first_look(&mut app);
    assert!(!is_on_screen(&mut app, "update-jirst"));
    app.wait(BETWEEN_LOOKS);
    app.settle();
    assert_eq!(state(&mut app), State::Ready(update(1)));
}

#[gpui_kit::test]
fn one_that_did_not_go_in(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    *fake.pending.lock().unwrap() = Some((update(1), true));
    let mut app = open_with(cx, &fake, dir.path());
    // A look finds the same one, and that changes nothing.
    first_look(&mut app);
    assert!(matches!(state(&mut app), State::Failed(Some(_), _)));
    assert_eq!(*fake.downloads.lock().unwrap(), 0);
    click_label(&mut app, "The update didn't go in");
    app.window(|_, _| {});
    assert!(has(&mut app, "Download it from GitHub"));
    click_label(&mut app, "Try again");
    app.settle();
    assert_eq!(state(&mut app), State::Ready(update(1)));
    assert!(!fake.pending().unwrap().1);
}

/// While one waits, a newer one takes its place.
#[gpui_kit::test]
fn a_newer_one(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), with_newest(update(1)));
    let mut app = open_with(cx, &fake, dir.path());
    first_look(&mut app);
    *fake.newest.lock().unwrap() = Some(update(2));
    app.wait(BETWEEN_LOOKS);
    app.settle();
    assert_eq!(state(&mut app), State::Ready(update(2)));
}

/// Nothing after the first install, and once after an update.
#[gpui_kit::test]
fn says_what_changed_once(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), Arc::new(Fake::default()));
    let file = dir.path().join("updates.json");
    let mut app = open_with(cx, &fake, dir.path());
    app.settle();
    app.window(|_, _| {});
    let said = |app: &mut TestApp| app.window(|window, cx| window.notifications(cx).len());
    assert_eq!(said(&mut app), 0);
    let seen = || fs::read_to_string(&file).unwrap();
    assert!(seen().contains(&Version::this().to_string()), "{}", seen());

    fs::write(&file, r#"{"seen": "0.0.1"}"#).unwrap();
    app.cx
        .update(|cx| start(fake.clone(), PathBuf::new(), dir.path(), cx));
    app.restart();
    app.settle();
    let is_open = app.window(|window, cx| window.has_active_dialog(cx));
    assert!(is_open || said(&mut app) == 1);
    assert!(seen().contains(&Version::this().to_string()), "{}", seen());
}

#[gpui_kit::test]
fn about(cx: &mut TestAppContext) {
    let (dir, fake) = (tempfile::tempdir().unwrap(), Arc::new(Fake::default()));
    let mut app = open_with(cx, &fake, dir.path());
    app.click("about-version");
    app.settle();
    app.window(|_, _| {});
    click_label(&mut app, "Check for updates");
    app.settle();
    app.window(|_, _| {});
    assert!(has(&mut app, "This is the newest version."));
}

#[test]
fn a_built_one_only_says_what_is_out() {
    let newer = in_a_built_one(Ok(Some(update(1))));
    assert!(newer.starts_with("Jirst 9.1.0 is out."), "{newer}");
    assert!(in_a_built_one(Ok(None)).starts_with("Nothing newer than"));
}

#[gpui_kit::test]
fn a_jirst_that_nobody_installed(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, vec![]);
    open_settings(&mut app);
    assert!(!has(&mut app, "Check for updates"));
    click_label(&mut app, "What's new");
    app.settle();
    app.window(|_, _| {});
    assert!(app.window(|window, cx| window.has_active_dialog(cx)));
}
