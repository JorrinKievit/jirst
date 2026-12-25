use std::sync::Mutex;

use chrono::Utc;
use gpui_kit::{
    TestAppContext,
    component::ActiveTheme,
    test::{TestEventExt, TestQueryExt},
};
use jirst_core::sync::SyncEvent;

use super::*;
use crate::{
    board::tests::{click_label, has_label as has, is_on_screen, press, type_text},
    testing::TestApp,
};

type Answer<T> = Result<T, ApiError>;

const WATCH: &str = "Watch what I create or comment on";
const EMAIL: &str = "Email me about my own changes";

/// Jira, as far as personal settings go. Offline when it has none.
struct Fake {
    values: Mutex<Option<[Option<&'static str>; 2]>>,
    refuses: Mutex<bool>,
    changed: Mutex<Vec<String>>,
}

impl Questions for Fake {
    fn setting(&self, key: &str) -> Answer<Option<String>> {
        let values = self.values.lock().unwrap().ok_or(ApiError::Offline)?;
        let value = values[usize::from(key != "user.autowatch.disabled")];
        Ok(value.map(String::from))
    }
    fn set_setting(&self, key: &str, value: &str) -> Answer<()> {
        self.changed.lock().unwrap().push(format!("{key} {value}"));
        match *self.refuses.lock().unwrap() {
            true => Err(ApiError::NotAllowed),
            false => Ok(()),
        }
    }
    fn assignable(
        &self,
        _: jirst_core::ask::Among<'_>,
        _: &str,
    ) -> Answer<Vec<jirst_core::edits::Person>> {
        Err(ApiError::Offline)
    }
    fn mentionable(
        &self,
        _: jirst_core::ask::Among<'_>,
        _: &str,
    ) -> Answer<Vec<jirst_core::edits::Person>> {
        Err(ApiError::Offline)
    }
    fn transitions(&self, _: u64) -> Answer<Vec<jirst_core::edits::Transition>> {
        Err(ApiError::Offline)
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<jirst_core::ask::FormField>> {
        Err(ApiError::Offline)
    }
    fn query(&self, _: &str, _: u32) -> Answer<Vec<u64>> {
        Err(ApiError::Offline)
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        Err(ApiError::Offline)
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn suggestions(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Answer<Vec<jirst_core::query::Suggestion>> {
        Err(ApiError::Offline)
    }
    fn columns(&self, _: Option<&str>) -> Answer<jirst_core::query::Columns> {
        Err(ApiError::Offline)
    }
    fn find_key(&self, _: &str) -> Answer<Option<u64>> {
        Err(ApiError::Offline)
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn threads(&self, _: u64) -> Answer<jirst_core::ask::Threads> {
        Err(ApiError::Offline)
    }
    fn file(&self, _: &str, _: bool) -> Answer<Vec<u8>> {
        Err(ApiError::Offline)
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    values: Option<[Option<&'static str>; 2]>,
) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = TestApp::signed_in(cx, vec![]);
    let fake = Arc::new(Fake {
        values: Mutex::new(values),
        refuses: Mutex::default(),
        changed: Mutex::default(),
    });
    let shell = app.shell();
    let questions = fake.clone();
    shell.update(app.cx, |shell, _| shell.editing.questions = Some(questions));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("account");
    app.window(|_, _| {});
    click_label(&mut app, "Personal settings");
    app.window(|_, _| {});
    (app, fake)
}

fn is_on(app: &mut TestApp, label: &str) -> bool {
    app.window(|window, _| window.find_by_label(label).checked() == Some(true))
}

#[gpui_kit::test]
fn settings(cx: &mut TestAppContext) {
    let (mut app, jira) = open(cx, Some([Some("false"), None]));
    // Jira has the opposite of the first one.
    assert!(is_on(&mut app, WATCH));
    let undecided = format!("{EMAIL}, Your site decides");
    assert!(!is_on(&mut app, &undecided));
    click_label(&mut app, WATCH);
    assert!(!is_on(&mut app, WATCH));
    click_label(&mut app, &undecided);
    assert!(is_on(&mut app, EMAIL));
    let changed = jira.changed.lock().unwrap().clone();
    let expected = [
        "user.autowatch.disabled true",
        "user.notify.own.changes true",
    ];
    assert_eq!(changed, expected);
    // What Jira's API doesn't take.
    for (link, page) in [("language", "general"), ("emails", "notifications")] {
        app.click(link);
        let url = format!("https://example.atlassian.net/jira/settings/personal/{page}");
        assert_eq!(app.cx.opened_url(), Some(url));
    }
    app.click("shortcuts-on");
    let shell = app.shell();
    assert!(!app.cx.read(|cx| shell.read(cx).has_shortcuts));
    app.click("see-shortcuts");
    app.window(|_, _| {});
    assert!(is_on_screen(&mut app, "use-shortcuts"));
    assert!(!is_on_screen(&mut app, "see-shortcuts"));
}

#[gpui_kit::test]
fn from_the_palette(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, vec![]);
    press(&mut app, "secondary-k");
    type_text(&mut app, "personal settings");
    press(&mut app, "enter");
    app.window(|_, _| {});
    assert!(is_on_screen(&mut app, "see-shortcuts"));
}

#[gpui_kit::test]
fn setting_that_fails(cx: &mut TestAppContext) {
    let (mut app, jira) = open(cx, Some([Some("true"), Some("true")]));
    *jira.refuses.lock().unwrap() = true;
    assert!(!is_on(&mut app, WATCH));
    click_label(&mut app, WATCH);
    assert!(!is_on(&mut app, WATCH));
    let reason = format!("Not changed: {}", why(&ApiError::NotAllowed));
    assert!(has(&mut app, &reason), "{reason}");
    // Closed before the answer: it still says so.
    app.window(|window, cx| {
        let at = window.find_by_label(WATCH).bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        window.close_dialog(cx);
    });
    app.wait(std::time::Duration::from_secs(1));
    let said = app.window(|window, cx| window.notifications(cx).len());
    assert_eq!(said, 1);
}

#[gpui_kit::test]
fn needs_a_connection(cx: &mut TestAppContext) {
    let (mut app, jira) = open(cx, None);
    let (watch, email) = (format!("{WATCH}, {OFFLINE}"), format!("{EMAIL}, {OFFLINE}"));
    click_label(&mut app, &watch);
    click_label(&mut app, &email);
    assert!(jira.changed.lock().unwrap().is_empty());
    // Neither on nor off, because nobody knows.
    assert!(app.window(|window, _| window.find_by_label(&watch).checked().is_none()));
    // With one, it asks by itself.
    *jira.values.lock().unwrap() = Some([Some("false"), Some("false")]);
    app.sync_says(SyncEvent::Offline);
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    assert!(is_on(&mut app, WATCH) && !is_on(&mut app, EMAIL));
    // What is known is off limits too while there is none.
    app.sync_says(SyncEvent::Offline);
    click_label(&mut app, &watch);
    assert!(jira.changed.lock().unwrap().is_empty());
}

/// Jira said no while there is a connection, so nothing would ask again by itself.
#[gpui_kit::test]
fn try_again(cx: &mut TestAppContext) {
    let (mut app, jira) = open(cx, None);
    *jira.values.lock().unwrap() = Some([Some("false"), Some("true")]);
    app.click("retry-user.autowatch.disabled");
    app.window(|_, _| {});
    assert!(is_on(&mut app, WATCH) && is_on(&mut app, EMAIL));
}

/// Changed back before Jira has the first one: both go, in order.
#[gpui_kit::test]
fn changed_while_saving(cx: &mut TestAppContext) {
    let (mut app, jira) = open(cx, Some([Some("false"), Some("true")]));
    app.window(|window, cx| {
        let at = window.find_by_label(WATCH).bounds().center();
        for _ in 0..2 {
            window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        }
    });
    app.settle();
    let last = jira.changed.lock().unwrap().last().cloned();
    assert!(is_on(&mut app, WATCH));
    assert!(last.is_none_or(|it| it == "user.autowatch.disabled false"));
}

#[gpui_kit::test]
fn appearance(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, None);
    let is_dark = |app: &mut TestApp| app.window(|_, cx| cx.theme().mode.is_dark());
    let system = is_dark(&mut app);
    for (word, expected) in [("dark", true), ("light", false)] {
        app.click(word);
        assert_eq!(is_dark(&mut app), expected);
        app.window(|_, cx| cx.set_global(Appearance::System));
        app.restart();
        assert_eq!(is_dark(&mut app), expected, "{word}");
        let shell = app.shell();
        app.window(|window, cx| shell.update(cx, |shell, cx| shell.open_settings(window, cx)));
    }
    app.click("system");
    assert_eq!(is_dark(&mut app), system);
}
