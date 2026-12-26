use std::{collections::VecDeque, sync::Mutex};

use chrono::TimeDelta;
use gpui_kit::{
    Focusable, TestAppContext,
    component::{form, input::InputState},
    test::TestWindowExt,
};
use jirst_core::{site_changes::VersionForm, store::StoreError};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    edit::tests::{Fake, jira, open as open_app},
    testing::TestApp,
    ui::wrong,
};

/// What `done` got.
type Made = Arc<Mutex<Vec<Option<String>>>>;
type Answer = Result<Option<String>, ChangeError>;

fn version(name: &str) -> VersionForm {
    VersionForm {
        name: name.into(),
        ..VersionForm::default()
    }
}

/// A dialog for the name of a version, over a board with work items 1 to 3.
fn open(cx: &mut TestAppContext, answers: Vec<Answer>) -> (TestApp<'_>, Arc<Fake>, Made) {
    let mut app = open_app(cx);
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = VecDeque::from(answers);
    let fake = jira(&mut app, fake);
    let shell = app.shell();
    let done = Made::default();
    let made = done.clone();
    app.window(|window, cx| {
        let name = cx.new(|cx| InputState::new(window, cx).default_value("2.0"));
        let (shown, sent) = (name.clone(), name.clone());
        let content = move |dialog: &WaitingDialog, window: &Window, cx: &mut Context<_>| {
            let input = gpui_kit::component::input::Input::new(&shown)
                .id("name")
                .disabled(dialog.is_locked());
            let problem = dialog.wrong("name");
            let field = form::field().label("Name");
            let field = match problem.clone() {
                Some(_) => {
                    let is_focused = shown.focus_handle(cx).is_focused(window);
                    field.child(wrong(input, is_focused, cx))
                }
                None => field.child(input),
            };
            let said = div()
                .id("said")
                .aria_label(problem.unwrap_or_default())
                .test_support();
            v_flex()
                .child(form::v_form().child(field))
                .child(said)
                .into_any_element()
        };
        let press = move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<_>| {
            let change = SiteChange::EditVersion {
                id: "7".into(),
                from: version("2.0"),
                to: version(&sent.read(cx).value()),
            };
            let made = made.clone();
            let done = move |_: &mut Shell, id, _: &mut Window, _: &mut Context<Shell>| {
                made.lock().unwrap().push(id);
            };
            dialog.send(change, done, window, cx);
        };
        let (focus, typed) = (name.focus_handle(cx), name.clone());
        let dialog = cx.new(|cx| {
            WaitingDialog::new(
                shell.downgrade(),
                "Edit version",
                "Save",
                content,
                press,
                cx,
            )
            .field("name", focus)
            .changed_when(move |cx| typed.read(cx).value() != "2.0")
            .fill(move |theirs, window, cx| {
                let theirs = theirs["name"].as_str().unwrap().to_string();
                name.update(cx, |name, cx| name.set_value(theirs, window, cx));
            })
        });
        WaitingDialog::open(&dialog, window, cx);
    });
    app.settle();
    (app, fake, done)
}

fn rename(app: &mut TestApp, name: &str) {
    press(app, "secondary-a");
    type_text(app, name);
}

fn trouble(app: &mut TestApp) -> Option<String> {
    app.window(|window, _| {
        let trouble = window.try_find("trouble")?;
        trouble.label().map(ToString::to_string)
    })
}

/// The names that were sent, with the one that Jira should have had.
fn sent(fake: &Fake) -> Vec<(String, String)> {
    let changes = fake.changes.lock().unwrap();
    let names = changes.iter().map(|change| match change {
        SiteChange::EditVersion { from, to, .. } => (from.name.clone(), to.name.clone()),
        _ => unreachable!(),
    });
    names.collect()
}

fn pair(from: &str, to: &str) -> (String, String) {
    (from.into(), to.into())
}

fn refused(reason: &str, fields: &[(&str, &str)]) -> Answer {
    let fields = fields.iter().map(|(name, text)| pair(name, text));
    Err(ChangeError::Refused {
        reason: reason.into(),
        fields: fields.collect(),
    })
}

#[gpui_kit::test]
fn dialog_waits(cx: &mut TestAppContext) {
    let name = "This name is taken";
    let answers = vec![refused("", &[("name", name)]), Ok(Some("7".into()))];
    let (mut app, fake, made) = open(cx, answers);
    // The first field has the keyboard, and Enter sends.
    rename(&mut app, "2.1");
    app.window(|window, cx| window.press("enter", cx));
    // The answer isn't there yet.
    let label = app.window(|window, _| window.find("cancel").label().map(String::from));
    assert_eq!(label.as_deref(), Some("Close"));
    app.window(|window, cx| window.press("enter", cx));
    app.window(|window, cx| window.click("send", cx));
    app.settle();
    assert_eq!(sent(&fake), [pair("2.0", "2.1")]);
    // What was typed is still there.
    app.click("send");
    assert_eq!(sent(&fake)[1], pair("2.0", "2.1"));
    assert!(!is_on_screen(&mut app, "send"));
    assert_eq!(*made.lock().unwrap(), [Some("7".to_string())]);
}

#[gpui_kit::test]
fn closed_while_it_waits(cx: &mut TestAppContext) {
    for answer in [Ok(Some("7".into())), refused("Not today", &[])] {
        let is_wrong = answer.is_err();
        let (mut app, fake, made) = open(cx, vec![answer]);
        app.window(|window, cx| window.press("enter", cx));
        app.window(|window, cx| window.press("escape", cx));
        app.settle();
        assert_eq!(fake.changes.lock().unwrap().len(), 1);
        assert!(!is_on_screen(&mut app, "send"));
        // One that went wrong stays until someone closes it.
        app.cx.executor().advance_clock(Duration::from_secs(20));
        app.settle();
        let messages = app.window(|window, cx| window.notifications(cx).len());
        assert_eq!(messages, usize::from(is_wrong));
        assert!(made.lock().unwrap().is_empty());
        app.quit();
    }
}

#[gpui_kit::test]
fn dialog_errors(cx: &mut TestAppContext) {
    let soon = Utc::now() + TimeDelta::hours(1);
    let past = Utc::now() - TimeDelta::seconds(1);
    let answers = vec![
        refused("", &[("name", "This name is taken")]),
        refused("Ask an admin.", &[("driver", "Unknown person.")]),
        Err(ChangeError::Offline),
        Err(ChangeError::Unsure { again_at: past }),
        Err(ChangeError::SignIn),
        Err(ChangeError::Store(StoreError::Damaged)),
        Err(ChangeError::Unsure { again_at: soon }),
    ];
    let (mut app, fake, _) = open(cx, answers);
    app.click("send");
    assert!(has_label(&mut app, "This name is taken"));
    assert_eq!(trouble(&mut app), None);
    // It is at the field, which has the keyboard.
    let is_focused = app.window(|window, _| window.find("name").focused());
    assert_eq!(is_focused, Some(true));

    let mut next = || {
        app.click("send");
        trouble(&mut app).unwrap()
    };
    // This dialog has no such field.
    assert_eq!(next(), "Ask an admin. Unknown person.");
    assert_eq!(next(), "This needs a connection");
    let now = "Jira hasn't answered. It may still happen. You can try again now.";
    assert_eq!(next(), now);
    assert!(next().contains("sign in again"));
    assert_eq!(next(), "The local copy holds something unreadable");
    assert_eq!(next(), "Jira hasn't answered. It may still happen.");
    let text = app.window(|window, _| window.find("again").label().map(String::from));
    let text = text.unwrap();
    let time = text.strip_prefix("You can try again in ");
    let minutes: u8 = time.unwrap().split(':').next().unwrap().parse().unwrap();
    assert!((50..=60).contains(&minutes), "{text}");
    // Until then it can't be sent again.
    let count = sent(&fake).len();
    app.click("send");
    press(&mut app, "secondary-enter");
    assert_eq!(sent(&fake).len(), count);
    // It may still happen, so there is nothing to discard.
    rename(&mut app, "2.1");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "send"));
    assert!(!has_label(&mut app, "Discard what you filled in?"));
}

#[gpui_kit::test]
fn someone_else_changed_it(cx: &mut TestAppContext) {
    let theirs = |name: &str| {
        let theirs = json!({"name": name});
        Err(ChangeError::Changed { theirs })
    };
    let answers = vec![theirs("3.0"), refused("Not today", &[]), Ok(None)];
    let (mut app, fake, _) = open(cx, answers);
    rename(&mut app, "2.1");
    press(&mut app, "enter");
    assert_eq!(trouble(&mut app).unwrap(), "Someone else changed this");
    assert!(has_label(&mut app, "Name, Yours: 2.1"));
    assert!(has_label(&mut app, "Name, Theirs: 3.0"));
    assert!(!is_on_screen(&mut app, "send"));
    // First someone has to choose, so nothing else happens.
    press(&mut app, "enter");
    type_text(&mut app, "9");
    assert_eq!(sent(&fake).len(), 1);
    app.click("keep-mine");
    assert_eq!(sent(&fake)[1], pair("3.0", "2.1"));
    // What is typed after another problem counts, and it may still replace theirs.
    rename(&mut app, "2.2");
    press(&mut app, "enter");
    assert_eq!(sent(&fake)[2], pair("3.0", "2.2"));
    app.quit();

    let answers = vec![theirs("3.0"), refused("Not today", &[]), Ok(None)];
    let (mut app, fake, _) = open(cx, answers);
    rename(&mut app, "2.1");
    press(&mut app, "enter");
    app.click("use-theirs");
    assert_eq!(sent(&fake)[1], pair("3.0", "3.0"));
    // The field shows theirs now, and can be changed again.
    app.click("send");
    assert_eq!(sent(&fake)[2], pair("3.0", "3.0"));
}

#[gpui_kit::test]
fn escape_asks_first(cx: &mut TestAppContext) {
    let (mut app, fake, _) = open(cx, Vec::new());
    rename(&mut app, "2.1");
    press(&mut app, "escape");
    app.settle();
    assert!(has_label(&mut app, "Discard what you filled in?"));
    // Back to what was typed.
    press(&mut app, "escape");
    app.settle();
    assert!(is_on_screen(&mut app, "send"));
    press(&mut app, "escape");
    app.settle();
    click_label(&mut app, "Discard");
    app.settle();
    assert!(!is_on_screen(&mut app, "send"));
    assert!(sent(&fake).is_empty());
}

#[gpui_kit::test]
fn edits_go_first(cx: &mut TestAppContext) {
    let items = vec![2, 3];
    let (mut app, ..) = open(cx, vec![Err(ChangeError::EditsFirst { items })]);
    app.click("send");
    let text = "These changes aren't in Jira yet";
    assert_eq!(trouble(&mut app).unwrap(), text);
    assert!(has_label(&mut app, "Open AB-3 Work item 3"));
    click_label(&mut app, "Open AB-2 Work item 2");
    assert!(!is_on_screen(&mut app, "send"));
    let shell = app.shell();
    let item = app.cx.read(|cx| shell.read(cx).panel.read(cx).item());
    assert_eq!(item, Some(2));
}

#[gpui_kit::test]
fn makes_way_for_a_work_item(cx: &mut TestAppContext) {
    let items = vec![2];
    let answers = vec![Err(ChangeError::EditsFirst { items }), Ok(None)];
    let (mut app, fake, made) = open(cx, answers);
    rename(&mut app, "2.1");
    app.click("send");
    click_label(&mut app, "Open AB-2 Work item 2");
    assert!(!is_on_screen(&mut app, "send"));
    app.click("go-on");
    // The message takes a moment to leave.
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "go-on"));
    let name = app.window(|window, _| window.find("name").value().map(|it| it.to_string()));
    assert_eq!(name.as_deref(), Some("2.1"));
    app.click("send");
    assert_eq!(sent(&fake)[1], pair("2.0", "2.1"));
    assert_eq!(*made.lock().unwrap(), [None]);
}

#[test]
fn values_for_people() {
    for (value, text) in [
        (json!(null), "Empty"),
        (json!(""), "Empty"),
        (json!("Quotes with VAT"), "Quotes with VAT"),
        (json!("2026-01-03"), "3 January 2026"),
        (json!("COMPONENT_LEAD"), "Component lead"),
        (json!({"id": "7", "name": "Kim"}), "Kim"),
        (json!({"id": "7", "name": ""}), "Someone else"),
        (json!([{"Group": {"id": "7"}}]), "1 choice"),
        (json!([1, 2]), "2 choices"),
    ] {
        assert_eq!(said(&value), text);
    }
    let error = refused("Ask an admin.", &[("name", "Too long.")]).unwrap_err();
    assert_eq!(why(&error, |_| false), "Ask an admin. Too long.");
    assert_eq!(why(&error, |name| name == "name"), "Ask an admin.");
    let now = Utc::now();
    assert_eq!(left(now + TimeDelta::seconds(100), now), "1:40");
    assert_eq!(left(now + TimeDelta::milliseconds(4100), now), "0:05");
}

#[gpui_kit::test]
fn long_title(cx: &mut TestAppContext) {
    let (mut app, ..) = open(cx, vec![]);
    let long = "Delete the version with every last thing that someone wanted for next summer?";
    for (title, is_long) in [("Edit version", false), (long, true)] {
        app.window(|window, cx| {
            window.open_dialog(cx, move |dialog, window, cx| {
                dialog.titled(title, px(360.), window, cx)
            });
        });
        app.settle();
        let shown = app.window(|window, _| {
            use gpui_kit::test::TestQueryExt;
            let all = window.find_all_by_role(gpui_kit::Role::Dialog);
            let names = all.iter().filter_map(|it| it.label().map(String::from));
            let mut names = names.filter(|it| it.replace('\n', " ") == title);
            names.next().expect("the title is the name")
        });
        assert_eq!(shown.contains('\n'), is_long, "{shown:?}");
    }
}
