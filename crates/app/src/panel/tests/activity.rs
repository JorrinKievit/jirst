//! The tabs with comments, history and logged time.

use chrono::Datelike;
use gpui_kit::{MouseButton, component::WindowExt, test::TestEventExt};
use jirst_core::{
    edits::{Change, EditState, Left, TimeEntry},
    forms::May,
};

use super::*;
use crate::{
    board::tests::type_text,
    edit::tests::{edits, status},
    panel::{activity::Tab, comments::Order},
};

const ME: &str = "70121:sam";

fn event(at: usize, field: &str, from: Option<&str>, to: Option<&str>) -> Event {
    let start: DateTime<Utc> = "2026-01-05T10:00:00Z".parse().unwrap();
    Event {
        at: start + TimeDelta::minutes(at as i64),
        by: Person {
            id: "kim".into(),
            name: "Kim".into(),
            email: None,
        },
        field: field.into(),
        name: field.into(),
        from: from.map(Into::into),
        to: to.map(Into::into),
        from_id: None,
        to_id: None,
    }
}

fn entry(id: u32, author: &str, seconds: i64) -> Value {
    json!({"id": id.to_string(), "author": {"accountId": author, "displayName": author},
        "created": format!("2026-01-06T10:{id:02}:00.000+0000"),
        "started": format!("2026-01-0{id}T09:00:00.000+0000"), "timeSpentSeconds": seconds})
}

/// An hour and a half is logged by Kim and an hour by me, and three hours are left.
fn with_time() -> Value {
    let entries = [entry(5, "Kim", 5400), entry(6, ME, 3600)];
    json!({"timetracking": {}, "timespent": 9000, "timeestimate": 10800,
        "timeoriginalestimate": 14400, "worklog": {"worklogs": entries, "total": 2}})
}

/// Work item 1 is open on this tab, with Jira at hand.
pub(super) fn open_on<'a>(
    cx: &'a mut TestAppContext,
    tab: Tab,
    fields: Value,
    events: Option<Vec<Event>>,
) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    *fake.history.lock().unwrap() = events;
    panel(&mut app).update(app.cx, |panel, cx| panel.set_tab(tab, cx));
    app.click("card-AB-1");
    app.wait(REST);
    (app, fake)
}

/// The ids of what happened, from top to bottom.
fn deeds(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let role = it.role();
            matches!(role, Some(Role::ListItem | Role::Article))
        });
        let ids = all.filter_map(|it| it.path().last().map(ToString::to_string));
        ids.filter(|id| !id.starts_with("card-")).collect()
    })
}

fn allow(app: &mut TestApp, may: May) {
    panel(app).update(app.cx, |panel, cx| {
        let open = panel.open.as_mut().unwrap();
        open.content.as_mut().unwrap().may = may;
        cx.notify();
    });
}

/// The only change that waits.
#[track_caller]
fn change(app: &mut TestApp) -> Change {
    let mut all = edits(app);
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0).change
}

/// Fills in a field of the dialog.
fn fill(app: &mut TestApp, field: &str, text: &str) {
    let label = app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut labels = all.filter_map(|it| it.label().map(ToString::to_string));
        labels.find(|it| it.starts_with(field) && !it.contains('?'))
    });
    click_label(app, &label.expect(field));
    press(app, "secondary-a");
    type_text(app, text);
    app.window(|_, _| {});
}

fn value(app: &mut TestApp, field: &str) -> String {
    app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut all = all.filter(|it| it.label().is_some_and(|it| it.starts_with(field)));
        let found = all.find_map(|it| it.value().map(|it| it.to_string()));
        found.unwrap_or_default()
    })
}

#[gpui_kit::test]
fn tabs(cx: &mut TestAppContext) {
    let mut fields = with_time();
    fields["comment"] = comments(vec![comment(1, json!({}))])["comment"].clone();
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    *fake.history.lock().unwrap() = Some(vec![event(0, "labels", None, Some("a"))]);
    app.click("card-AB-1");
    app.wait(REST);
    let tabs = labels(&mut app, Role::Tab);
    assert!(
        tabs.ends_with(&["All", "Comments", "History", "Work log"].map(Into::into)),
        "{tabs:?}"
    );
    // Comments at first, without asking for what nobody looks at.
    assert_eq!(deeds(&mut app), ["comment-1"]);
    assert!(!fake.asked().contains(&"history 1".into()));
    app.click("tab-history");
    app.wait(REST);
    assert_eq!(deeds(&mut app), ["event-0", "created"]);
    assert!(!is_on_screen(&mut app, "write-comment"));
    app.click("tab-work log");
    assert_eq!(deeds(&mut app), ["entry-6", "entry-5"]);
    app.click("tab-all");
    let all = deeds(&mut app);
    assert_eq!(all.len(), 5, "{all:?}");
    assert!(is_on_screen(&mut app, "write-comment"));
    // The one that someone used last.
    app.click("tab-history");
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("card-AB-1");
    assert!(is_on_screen(&mut app, "created"));
    // Writing goes where the comments are.
    press(&mut app, "m");
    assert!(is_on_screen(&mut app, "write-comment"));
}

#[gpui_kit::test]
fn history_in_words(cx: &mut TestAppContext) {
    let long = "The boat leaves at nine from the harbour in the north. ".repeat(4);
    let (from, to) = (
        format!("{long}Bring a coat."),
        format!("{long}Bring a hat."),
    );
    let field = |id: &str, name: &str, kind: &str| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "schema": {"type": kind}}),
    };
    // Jira's history has its own names for its statuses, and the site others.
    let mut moved = event(0, "status", Some("To Do"), Some("Finished"));
    let ids = [TO_DO, DONE].map(|it| status(it).id);
    let [from_id, to_id] = ids.map(Some);
    (moved.from_id, moved.to_id) = (from_id, to_id);
    let events = vec![
        moved,
        event(1, "assignee", None, Some("Lee")),
        event(2, "duedate", Some("2026-12-31"), None),
        event(3, "timeestimate", Some("5400"), Some("0")),
        event(4, "description", Some(&from), Some(&to)),
        event(5, "Gone", Some("x"), Some("y")),
        event(6, "Link", None, Some("This work item blocks AB-2")),
        event(7, "child", Some("AB-7"), None),
        event(8, "WorklogId", Some("10001"), None),
        event(9, "customfield_9", None, Some("5")),
        event(10, "status", Some("Lost"), Some("Done")),
    ];
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.retain(|it| it.id != "status" && it.id != "assignee");
        all.extend([
            field("status", "Status", "status"),
            field("assignee", "Assignee", "user"),
            field("duedate", "Due date", "date"),
            field("timeestimate", "Remaining Estimate", "number"),
            field("description", "Description", "string"),
            field("customfield_9", "Story Points", "number"),
        ]);
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    let fake = jira(&mut app);
    *fake.history.lock().unwrap() = Some(events);
    app.click("card-AB-1");
    app.click("tab-history");
    app.wait(REST);
    for label in [
        "Kim changed the status from To do to Done",
        "Kim changed the status from Lost to Done",
        "Kim changed the assignee from Unassigned to Lee",
        "Kim changed the due date from 31 Dec 2026 to None",
        "Kim changed the Remaining Estimate from 1h 30m to 0m",
        "Kim changed the description. Removed: coat.. Added: hat.",
        "Kim changed the gone from x to y",
        "Kim added a link: This work item blocks AB-2",
        "Kim removed a child item: AB-7",
        "Kim removed a work log entry",
        "Kim changed the Story Points from None to 5",
    ] {
        assert!(
            has(&mut app, label),
            "{label}: {:?}",
            labels(&mut app, Role::ListItem)
        );
    }
}

#[gpui_kit::test]
fn long_change_folds(cx: &mut TestAppContext) {
    let new = "A new line about the boat.\n".repeat(60);
    let events = vec![event(0, "description", None, Some(&new))];
    let (mut app, _) = open_on(cx, Tab::History, json!({}), Some(events));
    let height =
        |app: &mut TestApp| app.window(|window, _| window.find("event-0").bounds().size.height);
    let folded = height(&mut app);
    assert!(folded < px(250.), "{folded:?}");
    click_label(&mut app, "Show all");
    assert!(height(&mut app) > folded * 3.);
    scroll_to(&mut app, -5000.);
    click_label(&mut app, "Show less");
    assert_eq!(height(&mut app), folded);
}

#[gpui_kit::test]
fn history_offline(cx: &mut TestAppContext) {
    let (mut app, fake) = open_on(cx, Tab::History, json!({}), None);
    assert!(has(&mut app, "History needs a connection the first time"));
    // It comes by itself when there is a connection.
    *fake.history.lock().unwrap() = Some(vec![event(0, "labels", None, Some("a"))]);
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.wait(REST);
    assert!(is_on_screen(&mut app, "event-0"));
    assert!(!is_on_screen(&mut app, "history-note"));
    // Not again for the same version, and again for the next one.
    fake.asked();
    app.click("tab-all");
    assert!(fake.asked().is_empty());
    *fake.history.lock().unwrap() = None;
    save(&mut app, &[newer(item(1, TO_DO, json!({})))]);
    assert_eq!(fake.asked(), ["history 1"]);
    // What was here stays, with how old it is.
    assert!(is_on_screen(&mut app, "event-0"));
    let note = "The history is from just now. Newer changes need a connection";
    assert!(has(&mut app, note), "{:?}", labels(&mut app, Role::Status));
}

#[gpui_kit::test]
fn newest_or_oldest(cx: &mut TestAppContext) {
    let events = (0..3).map(|at| event(at, "labels", None, Some("a")));
    let fields = comments(vec![comment(1, json!({})), comment(2, json!({}))]);
    let (mut app, _) = open_on(cx, Tab::History, fields, Some(events.collect()));
    assert_eq!(deeds(&mut app)[..2], ["event-2", "event-1"]);
    app.click("activity-order");
    click_label(&mut app, "Oldest first");
    assert_eq!(deeds(&mut app)[..2], ["created", "event-0"]);
    app.click("tab-all");
    assert_eq!(deeds(&mut app)[0], "created");
    // Comments have an order of their own.
    app.click("tab-comments");
    assert_eq!(deeds(&mut app), ["comment-2", "comment-1"]);
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    let panel = panel(&mut app);
    app.cx.read(|cx| {
        let choice = panel.read(cx).looking();
        assert!(choice.is_oldest_first && choice.order == Order::Recent);
    });
}

#[gpui_kit::test]
fn two_thousand_events(cx: &mut TestAppContext) {
    let events = (0..2000).map(|at| event(at, "labels", Some("a"), Some("b")));
    let (mut app, _) = open_on(cx, Tab::All, json!({}), Some(events.collect()));
    // Only what someone can see is drawn.
    assert_eq!(deeds(&mut app).len(), ROWS);
    assert_eq!(deeds(&mut app)[0], "event-1999");
    reveal(&mut app, "more-activity");
    app.click("more-activity");
    assert_eq!(deeds(&mut app).len(), 2 * ROWS);
}

/// The calendar lies over the dialog, where a click reaches it.
#[gpui_kit::test]
fn choose_the_day(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::Comments, with_time(), None);
    press(&mut app, "q");
    app.window(|_, _| {});
    let before = value(&mut app, "Date started");
    app.click("calendar");
    for _ in 0..3 {
        app.window(|_, _| {});
    }
    let today = chrono::Local::now().date_naive();
    let day = if today.day() == 15 { 16 } else { 15 };
    click_label(&mut app, &today.with_day(day).unwrap().to_string());
    app.window(|_, _| {});
    assert_ne!(value(&mut app, "Date started"), before);
    assert!(is_on_screen(&mut app, "save-time"));
}

/// The menu closes after the dialog opens, and leaves the keyboard there.
#[gpui_kit::test]
fn log_time_from_the_menu(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::Comments, with_time(), None);
    let before = app.window(|window, cx| window.focused(cx)).unwrap();
    press(&mut app, "shift-f10");
    let item = app.window(|window, _| {
        let all = window.find_all_by_label("Log time").into_iter();
        let mut all = all.filter(|it| it.role() == Some(Role::MenuItem));
        all.next().unwrap().bounds().center()
    });
    app.window(|window, cx| window.pointer_down(item, MouseButton::Left, cx));
    app.window(|window, cx| window.pointer_up(item, MouseButton::Left, cx));
    app.window(|_, _| {});
    type_text(&mut app, "1h");
    assert_eq!(value(&mut app, "Time spent"), "1h");
    press(&mut app, "secondary-enter");
    assert!(matches!(change(&mut app), Change::LogTime(_)));
    assert!(!is_on_screen(&mut app, "save-time"));
    // Back to where it was before the menu.
    assert!(app.window(|window, _| before.is_focused(window)));
}

#[gpui_kit::test]
fn log_time(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    assert!(has(&mut app, "2h 30m logged, 3h left"));
    press(&mut app, "q");
    app.window(|_, _| {});
    // The keyboard is in the first field.
    type_text(&mut app, "1,5h");
    let below = |app: &mut TestApp| app.window(|window, _| window.find("save-time").bounds().top());
    app.window(|_, _| {});
    assert!(has(&mut app, "Saves as 1h 30m"));
    // The hint had that room, so nothing moves.
    let place = below(&mut app);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    assert!(!has(&mut app, "Saves as 1h 30m"));
    assert_eq!(below(&mut app), place);
    type_text(&mut app, "1,5h");
    app.window(|_, _| {});
    assert!(has(&mut app, "4h logged, 1h 30m left"));
    assert_eq!(value(&mut app, "Time remaining"), "1h 30m");
    press(&mut app, "secondary-enter");
    let Change::LogTime(entry) = change(&mut app) else {
        panic!()
    };
    assert_eq!((entry.seconds, entry.left), (5400, Left::Auto));
    assert!((Utc::now() - entry.started.to_utc()).num_seconds() < 60);
    assert_eq!(entry.note, None);
    assert!(!is_on_screen(&mut app, "save-time"));
    // At once, and it says that Jira doesn't have it yet.
    assert!(has(&mut app, "4h logged, 1h 30m left"));
    assert!(has(&mut app, "Sending…"));
}

#[gpui_kit::test]
fn time_that_is_left(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    app.click("log-time");
    app.window(|_, _| {});
    // Something has to be filled in.
    for nothing in ["", "0m"] {
        fill(&mut app, "Time spent", nothing);
        app.click("save-time");
        let says = "Enter a time, such as 1h 30m";
        assert!(has(&mut app, says) && edits(&mut app).is_empty());
    }
    fill(&mut app, "Time remaining", "5h");
    fill(&mut app, "Time spent", "1h");
    // Nobody changes what someone filled in.
    assert_eq!(value(&mut app, "Time remaining"), "5h");
    // Escape asks first.
    press(&mut app, "escape");
    assert!(has(&mut app, "Discard what you filled in?"));
    press(&mut app, "escape");
    app.click("save-time");
    let Change::LogTime(entry) = change(&mut app) else {
        panic!()
    };
    assert_eq!((entry.seconds, entry.left), (3600, Left::Set(18000)));
}

#[gpui_kit::test]
fn change_an_entry(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    // Your own, until sync knows better.
    assert!(is_on_screen(&mut app, "change-entry-6"));
    assert!(!is_on_screen(&mut app, "change-entry-5"));
    allow(&mut app, May::everything());
    assert!(is_on_screen(&mut app, "delete-entry-5"));
    app.click("change-entry-6");
    app.window(|_, _| {});
    // Nothing changed, so nothing is saved.
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "save-time") && edits(&mut app).is_empty());
    app.click("change-entry-6");
    fill(&mut app, "Time spent", "2h");
    assert_eq!(value(&mut app, "Time remaining"), "2h");
    app.click("save-time");
    let Change::EditTime { id, from, to } = change(&mut app) else {
        panic!()
    };
    let was = TimeEntry::of(&from).unwrap();
    assert_eq!((&*id, was.seconds, to.seconds), ("6", 3600, 7200));
    assert_eq!((to.started, to.left), (was.started, Left::Auto));
}

#[gpui_kit::test]
fn delete_an_entry(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    for (choice, expected) in [
        (None, Left::Auto),
        (Some("Keep it at 3h"), Left::Keep),
        (Some("Change it to"), Left::Set(1800)),
    ] {
        app.click("delete-entry-6");
        app.window(|_, _| {});
        assert!(has(&mut app, "Add 1h to it, so 4h is left"));
        assert!(has(&mut app, &format!("Delete 1h logged by {ME}?")));
        if let Some(choice) = choice {
            click_label(&mut app, choice);
        }
        if let Left::Set(_) = expected {
            app.click("delete-time");
            assert!(has(&mut app, "Fill this in"));
            type_text(&mut app, "30m");
        }
        app.click("delete-time");
        let Change::RemoveTime { id, left, .. } = change(&mut app) else {
            panic!()
        };
        assert_eq!((&*id, left), ("6", expected));
        assert!(!is_on_screen(&mut app, "entry-6"));
        let id = edits(&mut app)[0].id;
        store(&mut app, |store| store.discard_edit(id).unwrap());
        news(&mut app, changed(&[1]));
    }
}

#[gpui_kit::test]
fn time_is_off(cx: &mut TestAppContext) {
    for has_field in [false, true] {
        let mut fields = with_time();
        if !has_field {
            fields.as_object_mut().unwrap().remove("timetracking");
        }
        let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
        if has_field {
            store(&mut app, |store| {
                store.set_setting("site.tracks_time", "false").unwrap();
            });
        }
        // The one that someone used elsewhere.
        panel(&mut app).update(app.cx, |panel, cx| panel.set_tab(Tab::WorkLog, cx));
        app.click("card-AB-1");
        assert!(!is_on_screen(&mut app, "tab-work log"));
        assert!(!is_on_screen(&mut app, "log-time"));
        assert!(is_on_screen(&mut app, "write-comment"));
        press(&mut app, "q");
        assert!(!is_on_screen(&mut app, "save-time"));
        let shell = app.shell();
        let actions = app.window(|_, cx| shell.update(cx, |shell, cx| shell.actions(1, cx)));
        assert!(actions.iter().all(|it| it.name != "Log time"));
        app.quit();
    }
}

fn by(id: u32, author: &str) -> Value {
    let author = json!({"accountId": author, "displayName": author});
    comment(id, json!({"author": author}))
}

#[gpui_kit::test]
fn reply(cx: &mut TestAppContext) {
    let fields = comments(vec![by(1, "Kim"), by(2, ME)]);
    let (mut app, _) = open_on(cx, Tab::All, fields, None);
    app.click("reply-comment-1");
    app.window(|_, _| {});
    assert!(has(&mut app, "Replying to Kim"));
    assert!(!is_on_screen(&mut app, "reply-in-browser"));
    type_text(&mut app, "Yes");
    press(&mut app, "secondary-enter");
    let Change::AddComment { body, reply_to, .. } = change(&mut app) else {
        panic!()
    };
    assert_eq!(
        (&*adf::plain(&body), reply_to.as_deref()),
        ("@Kim Yes", Some("1"))
    );
    assert!(!is_on_screen(&mut app, "replies-to"));
    // Nobody mentions themselves.
    app.click("reply-comment-2");
    let panel = panel(&mut app);
    let text = app.cx.read(|cx| panel.read(cx).written(None, cx));
    assert_eq!(text.as_deref(), Some(""));
    app.click("reply-apart");
    type_text(&mut app, "No");
    press(&mut app, "secondary-enter");
    let last = edits(&mut app).pop().map(|it| it.change);
    assert!(matches!(
        last,
        Some(Change::AddComment { reply_to: None, .. })
    ));
}

#[gpui_kit::test]
fn reply_to_a_customer(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::Comments, comments(vec![by(1, ME)]), None);
    store(&mut app, |store| {
        let space = Reference {
            kind: RefKind::Space,
            id: "1".into(),
            name: "Alpha".into(),
            json: json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"}),
        };
        store.replace_references(RefKind::Space, &[space]).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    allow(&mut app, May::everything());
    app.click("reply-comment-1");
    // The customer only reads it when someone chooses that.
    assert!(is_on_screen(&mut app, "note-field"));
    type_text(&mut app, "Yes");
    let panel = panel(&mut app);
    let text = |app: &mut TestApp| {
        app.window(|_, _| {});
        app.cx.read(|cx| panel.read(cx).written(None, cx)).unwrap()
    };
    let written = text(&mut app);
    assert!(written.ends_with("Yes"), "{written}");
    assert!(has(&mut app, comments::NO_THREAD));
    app.click("other-readers");
    assert!(!has(&mut app, comments::NO_THREAD) && has(&mut app, &format!("Replying to {ME}")));
    // Each has its own text.
    assert_eq!(text(&mut app), "");
    app.click("other-readers");
    assert_eq!(text(&mut app), written);
}

#[gpui_kit::test]
fn comments_of_others(cx: &mut TestAppContext) {
    let mut other = by(1, "Kim");
    other["visibility"] = json!({"type": "role", "value": "Admins"});
    let (mut app, _) = open_on(cx, Tab::Comments, comments(vec![other]), None);
    assert!(!is_on_screen(&mut app, "change-comment-1"));
    let all = May {
        edit_all_comments: true,
        ..May::default()
    };
    allow(&mut app, all);
    assert!(is_on_screen(&mut app, "change-comment-1"));
    assert!(!is_on_screen(&mut app, "delete-comment-1"));
    assert!(!is_on_screen(&mut app, "reply-comment-1"));
    app.click("change-comment-1");
    type_text(&mut app, "!");
    press(&mut app, "secondary-enter");
    let Change::EditComment { id, .. } = change(&mut app) else {
        panic!()
    };
    assert_eq!(id, "1");
    // It is still Kim's, and still only for them.
    assert!(has(&mut app, "Comment by Kim") && has(&mut app, "Only Admins can see this"));
}

const PAGE: &str = "https://example.atlassian.net/browse/AB-1";

fn with_everything<'a>(cx: &'a mut TestAppContext) -> TestApp<'a> {
    let mut fields = with_time();
    let all = (1..=40).map(|id| by(id, "Kim")).collect();
    fields["comment"] = comments(all)["comment"].clone();
    let items = vec![item(1, TO_DO, fields), item(2, TO_DO, json!({}))];
    start(cx, settings("10"), items)
}

#[gpui_kit::test]
fn copy_link(cx: &mut TestAppContext) {
    let mut app = with_everything(cx);
    app.click("card-AB-1");
    app.click("more-comment-40");
    click_label(&mut app, "Copy link to comment");
    let copied = |app: &mut TestApp| {
        let item = app.cx.read(|cx| cx.read_from_clipboard());
        item.and_then(|it| it.text()).unwrap_or_default()
    };
    assert_eq!(copied(&mut app), format!("{PAGE}?focusedCommentId=40"));
    app.click("tab-work log");
    reveal(&mut app, "copy-entry-5");
    app.click("copy-entry-5");
    assert_eq!(copied(&mut app), format!("{PAGE}?focusedWorklogId=5"));
}

/// Such a link in the palette goes there, also to one that is far down.
#[gpui_kit::test]
fn go_to_a_link(cx: &mut TestAppContext) {
    let mut app = with_everything(cx);
    app.click("card-AB-2");
    let go = |app: &mut TestApp, link: &str| {
        press(app, "secondary-k");
        type_text(app, &format!("{PAGE}?{link}"));
        press(app, "enter");
        app.window(|_, _| {});
    };
    for (link, id) in [
        ("focusedCommentId=3", "comment-3"),
        ("focusedWorklogId=6", "entry-6"),
    ] {
        go(&mut app, link);
        assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
        app.peek(|_, _| {});
        app.window(|window, _| {
            let (row, panel) = (window.find(id).bounds(), window.find("panel").bounds());
            assert!(
                row.top() > panel.top() && row.bottom() < panel.bottom(),
                "{id}"
            );
        });
        assert!(is_on_screen(&mut app, "goal"));
    }
    // Only this work item is on the tab of the link.
    app.click("card-AB-2");
    assert!(!is_on_screen(&mut app, "log-time"));
    go(&mut app, "focusedCommentId=99");
    // A message says that it isn't here.
    assert_eq!(app.window(|window, cx| window.notifications(cx).len()), 1);
}

#[gpui_kit::test]
fn reactions(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::Comments, comments(vec![by(1, "Kim")]), None);
    app.click("more-comment-1");
    click_label(&mut app, "React in browser");
    let expected = "https://example.atlassian.net/browse/AB-1?focusedCommentId=1";
    assert_eq!(app.cx.opened_url().as_deref(), Some(expected));
}

/// Jira has no history of a new work item, so nothing asks for it until Jira has it.
#[gpui_kit::test]
fn history_of_a_new_one(cx: &mut TestAppContext) {
    use crate::create::tests::{is_made, know, make, story};
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    store(&mut app, |store| {
        know(store, "1", story(), &May::everything())
    });
    let fake = jira(&mut app);
    let asked = |id: u64| fake.asked().contains(&format!("history {id}"));
    let id = make(&mut app, "Paint the shed");
    app.click("open-item");
    app.click("tab-history");
    app.wait(REST);
    assert!(!asked(id));
    assert!(!is_on_screen(&mut app, "history-note"));
    is_made(
        &mut app,
        id,
        item(4, TO_DO, json!({"summary": "Paint the shed"})),
    );
    app.wait(REST);
    assert!(asked(4));
}

/// The only edit goes to this state.
fn set(app: &mut TestApp, state: EditState) {
    let id = edits(app)[0].id;
    store(app, |store| {
        store.set_edit_state(id, state, false, None).unwrap();
    });
    news(app, changed(&[1]));
}

/// Logs an hour, with five hours left.
fn log_an_hour(app: &mut TestApp) -> String {
    app.click("log-time");
    fill(app, "Time spent", "1h");
    fill(app, "Time remaining", "5h");
    app.click("save-time");
    format!("entry-edit-{}", edits(app)[0].id)
}

#[gpui_kit::test]
fn change_what_jira_refused(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    let id = log_an_hour(&mut app);
    let reason = "No".into();
    set(&mut app, EditState::Refused { reason });
    let at_the_top = ("edit", edits(&mut app)[0].id as u64);
    // It says so in the list, and not also at the top. Where there is no list, it does.
    assert!(is_on_screen(&mut app, id.clone()));
    assert!(!is_on_screen(&mut app, at_the_top));
    app.click("tab-comments");
    assert!(is_on_screen(&mut app, at_the_top));
    app.click("tab-work log");
    // As it was meant, with what someone filled in.
    reveal(&mut app, format!("change-{id}"));
    app.click(format!("change-{id}"));
    app.window(|_, _| {});
    assert_eq!(value(&mut app, "Time remaining"), "5h");
    assert!(has(&mut app, "3h 30m logged, 5h left"));
    fill(&mut app, "Time spent", "2h");
    assert_eq!(value(&mut app, "Time remaining"), "4h");
    app.click("save-time");
    let Change::LogTime(entry) = change(&mut app) else {
        panic!()
    };
    assert_eq!((entry.seconds, entry.left), (7200, Left::Set(14400)));
    // Without the tab there is no list either.
    app.click("tab-all");
    let off = |app: &mut TestApp, on: &str| {
        store(app, |store| {
            store.set_setting("site.tracks_time", on).unwrap()
        });
        news(app, changed(&[1]));
    };
    let reason = "No".into();
    set(&mut app, EditState::Refused { reason });
    off(&mut app, "false");
    assert!(is_on_screen(&mut app, at_the_top));
    off(&mut app, "true");
    assert!(!is_on_screen(&mut app, at_the_top));
    app.click("tab-work log");
    // Jira never had it, so there is nothing to ask about the time that is left.
    reveal(&mut app, format!("delete-{id}"));
    app.click(format!("delete-{id}"));
    assert!(!is_on_screen(&mut app, "time-left"));
    app.click("ok");
    assert!(edits(&mut app).is_empty());
    assert!(has(&mut app, "2h 30m logged, 3h left"));
}

#[gpui_kit::test]
fn change_what_is_sent_meanwhile(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    let id = log_an_hour(&mut app);
    app.click(format!("change-{id}"));
    fill(&mut app, "Time spent", "2h");
    // Jira has it now, with an id of its own.
    let edit = edits(&mut app).remove(0);
    let Change::LogTime(sent) = &edit.change else {
        panic!()
    };
    let mut entry = sent.json();
    entry["id"] = json!("9");
    entry["author"] = json!({"accountId": ME});
    let mut fields = with_time();
    fields["worklog"]["worklogs"]
        .as_array_mut()
        .unwrap()
        .push(entry);
    store(&mut app, |store| store.discard_edit(edit.id).unwrap());
    save(&mut app, &[newer(item(1, TO_DO, fields))]);
    app.click("save-time");
    let Change::EditTime { id, to, .. } = change(&mut app) else {
        panic!()
    };
    assert_eq!((&*id, to.seconds), ("9", 7200));
}

/// Logging time is one line there, with the time that someone did it.
#[gpui_kit::test]
fn all_says_it_once(cx: &mut TestAppContext) {
    let mut events: Vec<_> = [
        ("WorklogId", None),
        ("timespent", None),
        ("timeestimate", Some("0")),
    ]
    .map(|(field, from)| {
        let to = if field == "WorklogId" { "6" } else { "60" };
        event(0, field, from, Some(to))
    })
    .into();
    events.push(event(1, "timeestimate", Some("60"), Some("120")));
    // And so is deleting it.
    let spent = Some("1 hour");
    for (field, from) in [
        ("WorklogTimeSpent", spent),
        ("WorklogId", Some("5")),
        ("timespent", spent),
    ] {
        events.push(event(2, field, from, None));
    }
    // The entry that this added isn't there any more.
    events.push(event(3, "WorklogId", None, Some("77")));
    // Jira writes changing one down like this.
    events.push(event(4, "WorklogId", None, Some("6")));
    let (mut app, _) = open_on(cx, Tab::All, with_time(), Some(events));
    assert_eq!(
        deeds(&mut app),
        [
            "entry-6", "entry-5", "event-8", "event-7", "event-4", "event-3", "created"
        ]
    );
    assert!(has(&mut app, "Kim removed logged time: 1 hour"));
    assert!(has(&mut app, "Kim changed a work log entry"));
    app.click("tab-history");
    assert_eq!(deeds(&mut app).len(), 10);
}

/// What someone writes doesn't go behind "Show newer activity" once Jira has it.
#[gpui_kit::test]
fn own_new_one_stays(cx: &mut TestAppContext) {
    let events = (0..30).map(|at| event(at, "labels", None, Some("a")));
    let (mut app, _) = open_on(cx, Tab::All, json!({}), Some(events.collect()));
    panel(&mut app).update(app.cx, |panel, cx| panel.set_oldest_first(true, cx));
    let mut new = by(7, ME);
    new["created"] = json!(Utc::now().to_rfc3339());
    save(&mut app, &[newer(item(1, TO_DO, comments(vec![new])))]);
    app.wait(REST);
    assert_eq!(deeds(&mut app).last().unwrap(), "comment-7");
}

/// More than what was left takes only that off.
#[gpui_kit::test]
fn change_more_than_was_left(cx: &mut TestAppContext) {
    let (mut app, _) = open_on(cx, Tab::WorkLog, with_time(), None);
    app.click("log-time");
    fill(&mut app, "Time spent", "7h");
    app.click("save-time");
    let id = format!("change-entry-edit-{}", edits(&mut app)[0].id);
    for refuse in [false, true] {
        if refuse {
            let reason = "No".into();
            set(&mut app, EditState::Refused { reason });
        }
        reveal(&mut app, id.clone());
        app.click(id.clone());
        app.window(|_, _| {});
        // An empty field is what no time looks like.
        assert_eq!(value(&mut app, "Time remaining"), "");
        fill(&mut app, "Time spent", "1h");
        assert_eq!(value(&mut app, "Time remaining"), "2h");
        press(&mut app, "escape");
        app.click("ok");
    }
}

/// Links into the site show what they go to, and Jirst asks nothing about other sites.
#[gpui_kit::test]
fn titles(cx: &mut TestAppContext) {
    let site = crate::testing::session().credentials.site.to_string();
    let page = format!("{site}/wiki/spaces/HR/pages/7");
    // The short link of the same page.
    let short = format!("{site}/wiki/x/Bw");
    let folder = format!("{site}/wiki/spaces/HR/folder/9");
    let other = "https://other.atlassian.net/wiki/spaces/HR/pages/8";
    let item_url = format!("{site}/browse/AB-1");
    let about = |url: &str| comment(1, json!({"body": adf::from_markdown(url)}));
    let fields = comments(
        [&page, &short, &folder, other, &item_url]
            .map(about)
            .to_vec(),
    );
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    let known = ("7".to_string(), "Rules & prices".to_string());
    fake.titles.lock().unwrap().extend([known]);
    app.click("card-AB-1");
    let title = |app: &mut TestApp, url: &str| {
        let panel = panel(app);
        app.window(|_, _| {});
        app.cx.read(|cx| {
            let around = panel.read(cx).open.as_ref()?.around.clone();
            (around.title)(url)
        })
    };
    assert_eq!(title(&mut app, &page), None);
    app.wait(REST);
    assert_eq!(title(&mut app, &page).unwrap().text, "Rules & prices");
    assert_eq!(title(&mut app, &short).unwrap().text, "Rules & prices");
    assert_eq!(title(&mut app, &folder), None);
    assert_eq!(title(&mut app, other), None);
    let own = title(&mut app, &item_url).unwrap();
    assert!(
        own.text.starts_with("AB-1") && own.status.is_some(),
        "{own:?}"
    );
    assert_eq!(*fake.asked_pages.lock().unwrap(), ["7"]);
}
