use std::{fs, path::Path};

use gpui_kit::{TestAppContext, VisualTestContext, component::WindowExt};
use serde_json::Value;

use super::*;
use crate::testing::TestApp;

/// What the live regions of messages say. GPUI Kit tests that Windows and macOS hear about them.
pub(crate) fn heard(app: &mut TestApp) -> Vec<String> {
    fn walk(at: &Value, found: &mut Vec<String>) {
        match at {
            Value::Object(all) => {
                if all.get("role").is_some_and(|it| it == "Status")
                    && let Some(label) = all.get("label").and_then(Value::as_str)
                {
                    found.push(label.into());
                }
                all.values().for_each(|it| walk(it, found));
            }
            Value::Array(all) => all.iter().for_each(|it| walk(it, found)),
            _ => {}
        }
    }
    app.window(|window, _| window.refresh());
    let tree = app.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
    let mut found = Vec::new();
    walk(&serde_json::from_str(&tree).unwrap(), &mut found);
    found
}

#[gpui_kit::test]
fn a_screen_reader_says_messages(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, vec![]);
    VisualTestContext::from_window(app.handle, app.cx).simulate_accessibility_activation();
    assert_eq!(heard(&mut app), [""; 0]);
    let push = |app: &mut TestApp, note: Notification| {
        app.window(|window, cx| window.push_notification(note, cx));
        app.settle();
    };
    let clear = |app: &mut TestApp| {
        app.window(|window, cx| window.clear_notifications(cx));
        app.wait(std::time::Duration::from_secs(1));
        assert_eq!(heard(app), [""; 0]);
    };
    // The same words again are another message.
    for _ in 0..2 {
        push(&mut app, Notification::success("Saved the table"));
    }
    assert_eq!(heard(&mut app), ["Saved the table"; 2]);
    clear(&mut app);
    let error = Notification::error("Jira is away").title("This isn't saved");
    push(&mut app, error);
    assert_eq!(heard(&mut app), ["This isn't saved. Jira is away"]);
    clear(&mut app);
    let own = |_: &mut Toast, _: &mut Window, _: &mut Context<Toast>| div().into_any_element();
    push(&mut app, Notification::done(|_| "Archived A-1".into(), own));
    assert_eq!(heard(&mut app), ["Archived A-1"]);
}

/// No key gets to the cross of GPUI Kit, because it only shows under the pointer.
#[gpui_kit::test]
fn one_that_stays_can_be_closed(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, vec![]);
    app.window(|window, cx| {
        window.push_notification(Notification::error("Jira is away").stays(), cx)
    });
    let count = |app: &mut TestApp| app.window(|window, cx| window.notifications(cx).len());
    app.wait(std::time::Duration::from_secs(20));
    assert_eq!(count(&mut app), 1);
    app.click("close-note");
    app.wait(std::time::Duration::from_secs(1));
    assert_eq!(count(&mut app), 0);
}

#[test]
fn a_title_and_a_message_are_two_sentences() {
    let said = |title: &'static str| sentences(Some(title.into()), Some("It is.".into()));
    assert_eq!(said("Not saved"), "Not saved. It is.");
    assert_eq!(said("Not saved?"), "Not saved? It is.");
    assert_eq!(sentences(None, Some("Saved".into())), "Saved");
}

/// The one of GPUI Kit says nothing to a screen reader.
#[test]
fn screens_use_these_messages() {
    let mut paths = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(fs::read_dir(path).unwrap().map(|file| file.unwrap().path()));
            continue;
        }
        let is_ours = path.ends_with("message.rs") || path.ends_with("message/tests.rs");
        let text = fs::read_to_string(&path).unwrap();
        let has_own = text.contains("notification::Notification")
            || text.contains("notification::{Notification");
        assert!(
            is_ours || !has_own,
            "{}: use crate::message",
            path.display()
        );
    }
}
