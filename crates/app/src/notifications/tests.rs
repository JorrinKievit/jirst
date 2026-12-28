use std::time::Duration;

use chrono::{TimeDelta, Utc};
use gpui_kit::{
    Modifiers, MouseButton, ScrollDelta, SystemNotification, SystemNotificationResponse,
    TestAppContext, VisualTestContext, point, px,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    edits::Person,
    notices::{Notice, NoticeKind, Wish},
    sync::SyncEvent,
};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        TO_DO, changed, click_label, has_label, is_on_screen, item, news, press, settings, start,
        store, type_text,
    },
    edit::tests::with,
    testing::TestApp,
    window_tabs::tests::tabs,
};

fn notice(id: &str, item: u64, kind: NoticeKind, words: &str, minutes: i64) -> Notice {
    let direct = matches!(
        kind,
        NoticeKind::Assigned | NoticeKind::Mentioned { .. } | NoticeKind::Commented { .. }
    );
    Notice {
        id: id.into(),
        item,
        kind,
        by: Some(Person {
            id: "kim".into(),
            name: "Kim".into(),
            email: None,
        }),
        at: Utc::now() - TimeDelta::minutes(minutes),
        words: words.into(),
        direct,
        read: false,
    }
}

fn assigned(item: u64, minutes: i64) -> Notice {
    let id = format!("assigned:{item}");
    notice(
        &id,
        item,
        NoticeKind::Assigned,
        "assigned this to you",
        minutes,
    )
}

fn mention(item: u64, minutes: i64) -> Notice {
    let comment = Some("500".to_string());
    let kind = NoticeKind::Mentioned { comment };
    notice(
        &format!("mention:{item}"),
        item,
        kind,
        "Can you look?",
        minutes,
    )
}

fn moved(item: u64, minutes: i64) -> Notice {
    let words = "changed the status to Done";
    notice(
        &format!("moved:{item}"),
        item,
        NoticeKind::Status,
        words,
        minutes,
    )
}

/// Work items 1 to 60, and these notices. Everything was told already.
fn open<'a>(cx: &'a mut TestAppContext, notices: &[Notice]) -> TestApp<'a> {
    let comments = json!({"comments": [{"id": "500", "created": "2026-01-05T10:00:00.000+0000",
        "updated": "2026-01-05T10:00:00.000+0000",
        "author": {"accountId": "kim", "displayName": "Kim"},
        "body": {"type": "doc", "version": 1, "content": []}}]});
    let one = |id| item(id, TO_DO, json!({"comment": comments}));
    let mut app = start(cx, settings("10"), (1..=60).map(one).collect());
    store(&mut app, |store| {
        store.add_notices(notices).unwrap();
        let ids: Vec<String> = notices.iter().map(|it| it.id.clone()).collect();
        store.told(&ids, None).unwrap();
    });
    with(&mut app, |shell, _, cx| shell.notices_changed(cx));
    app
}

/// These come in from sync.
fn come_in(app: &mut TestApp, notices: &[Notice], is_first: bool) {
    store(app, |store| store.add_notices(notices).unwrap());
    let new = notices.iter().map(|it| it.id.clone()).collect();
    news(app, SyncEvent::Notices { new, is_first });
}

pub(crate) fn bell(app: &mut TestApp) -> String {
    app.window(|window, _| window.find("notifications").label().unwrap().to_string())
}

/// What a screen reader hears of the rows on screen.
pub(crate) fn rows(app: &mut TestApp) -> Vec<String> {
    let mut all: Vec<_> = app.window(|window, _| {
        let all = window.find_all_by_role(Role::ListBoxOption).into_iter();
        let all = all.filter(|it| it.label().is_some_and(|it| it.contains("Kim")));
        all.map(|it| (it.bounds().top(), it.label().unwrap().to_string()))
            .collect()
    });
    all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    all.into_iter().map(|(_, label)| label).collect()
}

fn unread(app: &mut TestApp) -> (usize, usize) {
    store(app, |store| store.unread().unwrap())
}

fn panel_item(app: &mut TestApp) -> Option<u64> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel().read(cx).item())
}

/// The messages on the desktop now: title and text.
pub(crate) fn desktop(app: &mut TestApp) -> Vec<(String, String)> {
    let all = app.cx.delivered_system_notifications().into_iter();
    all.map(|it| (it.title.to_string(), it.body.to_string()))
        .collect()
}

fn click(app: &mut TestApp, id: (&'static str, u64)) {
    app.window(|window, cx| window.click(id, cx));
    app.settle();
}

pub(crate) fn leave_window(app: &mut TestApp) {
    let window = app.handle;
    VisualTestContext::from_window(window, app.cx).deactivate_window();
    app.settle();
}

pub(crate) fn answer(app: &mut TestApp, message: &SystemNotification, action: Option<&str>) {
    let tag = message.tag.clone();
    let action_id = action.map(|it| it.to_string().into());
    app.cx
        .simulate_system_notification_response(SystemNotificationResponse { tag, action_id });
    app.settle();
}

#[gpui_kit::test]
fn bell_counts_direct_ones(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    assert_eq!(bell(&mut app), "Notifications");
    come_in(&mut app, &[moved(1, 5)], false);
    assert_eq!(bell(&mut app), "Notifications, 1 unread in Watching");
    let many: Vec<_> = (1..=12).map(|id| assigned(id, 5)).collect();
    come_in(&mut app, &many[..9], false);
    assert_eq!(bell(&mut app), "Notifications, 9 unread");
    come_in(&mut app, &many[9..], false);
    assert_eq!(bell(&mut app), "Notifications, 12 unread");
    let shown = [0, 1, 9, 10].map(super::short);
    assert_eq!(
        shown,
        [None, Some("1".into()), Some("9".into()), Some("9+".into())]
    );
}

#[gpui_kit::test]
fn list(cx: &mut TestAppContext) {
    let day = 24 * 60;
    let earlier = moved(2, 3);
    let mut app = open(
        cx,
        &[
            mention(1, 4),
            assigned(1, 9),
            earlier,
            assigned(3, day),
            assigned(4, 5 * day),
        ],
    );
    app.click("notifications");
    assert!(is_on_screen(&mut app, "notices-list"));
    let all = rows(&mut app);
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(
        all[0].starts_with("Unread, Kim mentioned you, AB-1 "),
        "{}",
        all[0]
    );
    assert!(
        all[0].ends_with(", Can you look?, 4 min ago, 1 earlier"),
        "{}",
        all[0]
    );
    assert!(all[1].starts_with("Unread, Kim assigned this to you, AB-3 "));
    for day in ["Today", "Yesterday", "Older"] {
        assert!(is_on_screen(&mut app, day), "{day}");
    }
    assert!(has_label(&mut app, "Direct 4"));
    app.click("tab-watching");
    let all = rows(&mut app);
    assert_eq!(all.len(), 1);
    assert!(all[0].starts_with("Unread, Kim changed the status to Done, AB-2 "));
}

#[gpui_kit::test]
fn more_while_scrolling(cx: &mut TestAppContext) {
    let all: Vec<_> = (1..=60).map(|id| assigned(id, id as i64)).collect();
    let mut app = open(cx, &all);
    app.click("notifications");
    let count = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            shell.screens.notifications().unwrap().read(cx).groups.len()
        })
    };
    assert_eq!(count(&mut app), 50);
    for _ in 0..3 {
        app.window(|window, cx| {
            let down = ScrollDelta::Pixels(point(px(0.), px(-9000.)));
            window.scroll("notices-list", down, cx);
        });
        app.settle();
        app.window(|_, _| {});
        app.settle();
    }
    assert_eq!(count(&mut app), 60);
    assert!(is_on_screen(&mut app, ("notice", 60u64)));
}

#[gpui_kit::test]
fn open_one(cx: &mut TestAppContext) {
    let mut app = open(cx, &[mention(1, 1), assigned(2, 2), assigned(3, 3)]);
    app.click("notifications");
    click(&mut app, ("notice", 1));
    assert_eq!(panel_item(&mut app), Some(1));
    assert_eq!(unread(&mut app), (2, 0));
    // The list is still there, and the comment is where the panel goes.
    app.settle();
    assert!(is_on_screen(&mut app, "goal"));
    assert!(is_on_screen(&mut app, "notices-list"));
    press(&mut app, "j");
    assert_eq!(panel_item(&mut app), Some(2));
    // Going past it isn't reading it.
    assert_eq!(unread(&mut app), (2, 0));
    press(&mut app, "j");
    app.wait(Duration::from_millis(600));
    assert_eq!(panel_item(&mut app), Some(3));
    assert_eq!(unread(&mut app), (1, 0));
    press(&mut app, "k");
    press(&mut app, "enter");
    assert_eq!(panel_item(&mut app), Some(2));
    assert_eq!(unread(&mut app), (0, 0));
    // Closing the work item leaves the keyboard in the list.
    press(&mut app, "escape");
    assert_eq!(panel_item(&mut app), None);
    press(&mut app, "k");
    press(&mut app, "enter");
    assert_eq!(panel_item(&mut app), Some(1));
}

#[gpui_kit::test]
fn mark(cx: &mut TestAppContext) {
    let mut app = open(cx, &[assigned(1, 1), assigned(2, 2), moved(3, 3)]);
    app.click("notifications");
    click(&mut app, ("mark", 1));
    assert_eq!(unread(&mut app), (1, 1));
    assert_eq!(panel_item(&mut app), None);
    assert!(rows(&mut app)[0].starts_with("Kim assigned"));
    press(&mut app, "u");
    assert_eq!(unread(&mut app), (2, 1));
    press(&mut app, "u");
    app.click("mark-all");
    // The other tab has its own.
    assert_eq!(unread(&mut app), (0, 1));
    app.wait(Duration::from_millis(500));
    // The one that was read before stays read.
    app.click("undo-read");
    assert_eq!(unread(&mut app), (1, 1));

    // One row is about the notices of its own tab, and only the newest comes back.
    come_in(&mut app, &[moved(1, 0), mention(1, 0)], false);
    assert_eq!(unread(&mut app), (2, 2));
    click(&mut app, ("mark", 1));
    assert_eq!(unread(&mut app), (1, 2));
    click(&mut app, ("mark", 1));
    assert_eq!(unread(&mut app), (2, 2));
}

#[gpui_kit::test]
fn opened_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx, &[assigned(1, 1), moved(1, 2)]);
    with(&mut app, |shell, window, cx| shell.open_item(1, window, cx));
    app.wait(Duration::from_millis(600));
    assert_eq!(unread(&mut app), (0, 0));
    assert_eq!(bell(&mut app), "Notifications");
}

#[gpui_kit::test]
fn empty(cx: &mut TestAppContext) {
    let mut app = open(cx, &[assigned(1, 1)]);
    app.click("notifications");
    app.click("tab-watching");
    assert!(is_on_screen(&mut app, "nothing"));
    app.click("tab-direct");
    app.click("only-unread");
    assert_eq!(rows(&mut app).len(), 1);
    app.click("mark-all");
    // It stays until the list is read again, so nothing moves under the pointer.
    assert_eq!(rows(&mut app).len(), 1);
    app.click("tab-direct");
    assert!(has_label(
        &mut app,
        "There is 1 notification that you read."
    ));
    app.click("show-read");
    assert_eq!(rows(&mut app).len(), 1);
}

#[gpui_kit::test]
fn comes_in_while_open(cx: &mut TestAppContext) {
    let all: Vec<_> = (1..=40).map(|id| assigned(id, 10 + id as i64)).collect();
    let mut app = open(cx, &all);
    app.click("notifications");
    come_in(&mut app, &[mention(50, 1)], false);
    assert!(rows(&mut app)[0].contains("mentioned you, AB-50"));

    app.window(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-300.)));
        window.scroll("notices-list", down, cx);
    });
    app.settle();
    let before = rows(&mut app);
    come_in(
        &mut app,
        &[mention(51, 0), mention(52, 0), moved(53, 0)],
        false,
    );
    assert_eq!(rows(&mut app), before);
    assert!(has_label(&mut app, "2 new"));
    // What nobody has seen yet stays unread.
    app.click("mark-all");
    assert_eq!(unread(&mut app).0, 2);
    let is_there =
        |app: &mut TestApp| app.window(|window, _| window.find("show-new").focused() == Some(true));
    for _ in 0..30 {
        if is_there(&mut app) {
            break;
        }
        press(&mut app, "tab");
    }
    assert!(is_there(&mut app));
    press(&mut app, "enter");
    assert!(rows(&mut app)[0].contains("AB-5"));
    assert!(!is_on_screen(&mut app, "show-new"));
    // The keyboard is on the first one.
    let first = ["AB-51", "AB-52"].map(|key| rows(&mut app)[0].contains(key));
    press(&mut app, "enter");
    let open = panel_item(&mut app);
    assert!(open == Some(if first[0] { 51 } else { 52 }), "{open:?}");
    press(&mut app, "escape");

    // From the middle of one tab to an empty one: nothing waits there.
    app.click("mark-all");
    app.window(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-300.)));
        window.scroll("notices-list", down, cx);
    });
    app.click("tab-watching");
    store(&mut app, |store| store.remove_work_items(&[53]).unwrap());
    news(&mut app, changed(&[53]));
    app.click("tab-direct");
    app.window(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-300.)));
        window.scroll("notices-list", down, cx);
    });
    app.click("tab-watching");
    assert!(is_on_screen(&mut app, "nothing"));
    come_in(&mut app, &[moved(54, 0)], false);
    assert_eq!(rows(&mut app).len(), 1);
}

#[gpui_kit::test]
fn desktop_message(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    come_in(&mut app, &[mention(1, 1), moved(2, 1)], false);
    let summary = with(&mut app, |shell, _, _| {
        shell.item(1).unwrap().fields["summary"]
            .as_str()
            .unwrap()
            .to_string()
    });
    let text = format!("AB-1 {summary}\nCan you look?");
    assert_eq!(desktop(&mut app), [("Kim mentioned you".to_string(), text)]);
    // The key isn't in what the system keeps.
    assert!(
        !app.cx.delivered_system_notifications()[0]
            .tag
            .contains("AB")
    );

    store(&mut app, |store| {
        let mut wishes = store.wishes().unwrap();
        wishes.details = false;
        wishes.assigned = Wish::List;
        store.set_wishes(&wishes).unwrap();
    });
    come_in(&mut app, &[mention(3, 1), assigned(4, 1)], false);
    let all = desktop(&mut app);
    assert_eq!(all[1..], [("New mention".to_string(), String::new())]);
}

#[gpui_kit::test]
fn not_when_you_look(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    with(&mut app, |shell, window, cx| {
        window.activate_window();
        shell.open_item(1, window, cx);
    });
    come_in(&mut app, &[mention(1, 1)], false);
    assert_eq!(desktop(&mut app), []);
    assert_eq!(unread(&mut app), (0, 0));

    leave_window(&mut app);
    come_in(&mut app, &[assigned(1, 1)], false);
    assert_eq!(desktop(&mut app).len(), 1);
    // Coming back to it is reading it.
    with(&mut app, |_, window, _| window.activate_window());
    assert_eq!(unread(&mut app), (0, 0));
    assert_eq!(desktop(&mut app), []);

    // A wallboard covers the work item, and is for everyone in the room.
    with(&mut app, |shell, window, cx| {
        shell.start_wallboard(vec!["1".into()], window, cx);
    });
    come_in(
        &mut app,
        &[
            notice("wall", 1, NoticeKind::Assigned, "assigned this to you", 0),
            mention(2, 0),
        ],
        false,
    );
    assert_eq!(desktop(&mut app), []);
    assert_eq!(unread(&mut app), (2, 0));
    with(&mut app, |shell, window, cx| {
        shell.end_wallboard(window, cx)
    });
    assert_eq!(unread(&mut app), (1, 0));
}

#[gpui_kit::test]
fn many_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    let all: Vec<_> = (1..=7).map(|id| assigned(id, 1)).collect();
    come_in(&mut app, &all, false);
    let seven = ("7 new notifications".to_string(), String::new());
    assert_eq!(desktop(&mut app), [seven]);
    let message = app.cx.delivered_system_notifications().remove(0);
    answer(&mut app, &message, None);
    assert!(is_on_screen(&mut app, "notices-list"));

    // After a start, two are enough.
    let mut app = open(app.cx, &[]);
    let shown = app.cx.shown_system_notifications().len();
    come_in(&mut app, &[assigned(1, 1), mention(2, 1)], true);
    let new = &app.cx.shown_system_notifications()[shown..];
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].title, "2 new notifications");
}

#[gpui_kit::test]
fn click_on_the_desktop(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    come_in(&mut app, &[mention(1, 1), mention(2, 2)], false);
    let all = app.cx.delivered_system_notifications();
    let of = |key: &str| all.iter().find(|it| it.body.contains(key)).unwrap().clone();
    let (first, second) = (of("AB-1 "), of("AB-2 "));
    app.click("notifications");
    press(&mut app, "j");
    press(&mut app, "j");
    leave_window(&mut app);
    answer(&mut app, &first, None);
    let on = with(&mut app, |shell, _, cx| {
        shell.screens.notifications().unwrap().read(cx).current()
    });
    assert_eq!(on, Some(1));
    assert_eq!(panel_item(&mut app), Some(1));
    assert_eq!(unread(&mut app), (1, 0));
    let is_active = app.window(|window, _| window.is_window_active());
    assert!(is_active);

    // The other one is gone by now.
    store(&mut app, |store| store.remove_work_items(&[2]).unwrap());
    answer(&mut app, &second, None);
    assert_eq!(panel_item(&mut app), Some(1));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, "That work item isn't here any more");

    // A wallboard would hide what opens.
    come_in(&mut app, &[assigned(4, 1)], false);
    let message = app.cx.delivered_system_notifications().pop().unwrap();
    with(&mut app, |shell, window, cx| {
        shell.start_wallboard(vec!["1".into()], window, cx);
    });
    answer(&mut app, &message, None);
    assert_eq!(panel_item(&mut app), Some(4));
    assert!(with(&mut app, |shell, _, _| shell.wallboard.is_none()));

    come_in(&mut app, &[mention(3, 1)], false);
    let message = app.cx.delivered_system_notifications().pop().unwrap();
    app.shell()
        .update(app.cx, |_, cx| cx.emit(crate::shell::ShellEvent::SignOut));
    app.settle();
    app.click("ok");
    assert_eq!(app.screen(), crate::Screen::SignIn);
    answer(&mut app, &message, None);
    assert_eq!(app.screen(), crate::Screen::SignIn);
}

#[gpui_kit::test]
fn buttons(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    come_in(&mut app, &[mention(1, 1)], false);
    let message = app.cx.delivered_system_notifications().remove(0);
    assert_eq!(message.actions[0].label, "Mark as read");
    answer(&mut app, &message, Some(desktop::READ));
    assert_eq!(unread(&mut app), (0, 0));
    assert_eq!(panel_item(&mut app), None);
}

#[gpui_kit::test]
fn cleaned_up(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    come_in(
        &mut app,
        &[mention(1, 1), mention(2, 1), mention(3, 1)],
        false,
    );
    with(&mut app, |shell, window, cx| {
        shell.open_notice(Subject::Item(1), Spot::Top, window, cx);
    });
    assert_eq!(desktop(&mut app).len(), 2);
    // Closing leaves them, and signing out after that takes them away, also for work that is gone.
    app.restart();
    assert_eq!(desktop(&mut app).len(), 2);
    store(&mut app, |store| store.remove_work_items(&[2]).unwrap());
    app.shell()
        .update(app.cx, |_, cx| cx.emit(crate::shell::ShellEvent::SignOut));
    app.settle();
    app.click("ok");
    assert_eq!(desktop(&mut app), []);
    assert!(app.files().is_empty());
}

#[gpui_kit::test]
fn choices(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    store(&mut app, |store| store.mute(5, true).unwrap());
    app.click("notifications");
    app.click("notification-settings");
    app.click("Mentions of you");
    app.window(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    app.settle();
    let wish = store(&mut app, |store| store.wishes().unwrap().mentioned);
    assert_eq!(wish, Wish::List);
    app.click("details");
    assert!(!store(&mut app, |store| store.wishes().unwrap().details));

    app.click("pause-hour");
    assert!(is_on_screen(&mut app, "paused"));
    come_in(&mut app, &[assigned(1, 1)], false);
    assert_eq!(desktop(&mut app), []);
    // It is in the list all the same.
    assert_eq!(unread(&mut app), (1, 0));
    app.click("resume");
    app.click("pause-tomorrow");
    app.click("resume");
    come_in(&mut app, &[assigned(2, 1)], false);
    assert_eq!(desktop(&mut app).len(), 1);
    app.click("test-message");
    assert_eq!(desktop(&mut app)[1].0, "This is a test");

    app.click("jiras-emails");
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/jira/settings/personal/notifications"));

    click_label(&mut app, "Unmute AB-5");
    assert!(store(&mut app, |store| store.muted().unwrap()).is_empty());
}

#[gpui_kit::test]
fn choices_of_a_space(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    app.click("notifications");
    app.click("notification-settings");
    let space = store(&mut app, |store| {
        let item = store.work_item("AB-1").unwrap().unwrap();
        item.fields["project"]["id"].as_str().unwrap().to_string()
    });
    let name = with(&mut app, |shell, _, _| {
        let name = shell.copied_spaces().find(|it| it.id == space).unwrap();
        name.name.clone()
    });
    app.click("wishes-space");
    type_text(&mut app, &name);
    press(&mut app, "enter");
    assert!(has_label(&mut app, &format!("Choices for: {name}")));
    assert!(!is_on_screen(&mut app, "wishes-reset"));
    let wish = |app: &mut TestApp, downs| {
        app.click("Mentions of you");
        for _ in 0..downs {
            press(app, "down");
        }
        press(app, "enter");
    };
    wish(&mut app, 2);
    let label = format!("Mentions of you in {name}: Only in the list");
    assert!(has_label(&mut app, &label));
    let wishes = store(&mut app, |store| store.wishes().unwrap());
    assert_eq!(wishes.mentioned, Wish::ListAndDesktop);
    assert_eq!(wishes.spaces[&space].mentioned, Wish::List);
    assert_eq!(wishes.spaces[&space].assigned, Wish::ListAndDesktop);
    // This space is the one of the work items.
    come_in(&mut app, &[mention(1, 1), assigned(2, 1)], false);
    assert_eq!(desktop(&mut app).len(), 1);
    assert_eq!(unread(&mut app), (2, 0));

    app.click("wishes-reset");
    // The keyboard goes to the button beside it.
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Search spaces"));
    press(&mut app, "escape");
    assert!(store(&mut app, |store| store
        .wishes()
        .unwrap()
        .spaces
        .is_empty()));
    assert!(has_label(
        &mut app,
        &format!("Mentions of you in {name}: List and desktop")
    ));
    come_in(&mut app, &[mention(3, 1)], false);
    assert_eq!(desktop(&mut app).len(), 2);
}

#[gpui_kit::test]
fn mute(cx: &mut TestAppContext) {
    let mut app = open(cx, &[]);
    with(&mut app, |shell, window, cx| {
        shell.open_item(1, window, cx);
        let names: Vec<_> = shell.actions(1, cx).iter().map(|it| it.name).collect();
        assert!(names.contains(&"Mute") && !names.contains(&"Unmute"));
        shell.mute(1, true, cx);
        let names: Vec<_> = shell.actions(1, cx).iter().map(|it| it.name).collect();
        assert!(names.contains(&"Unmute") && !names.contains(&"Mute"));
    });
    assert!(is_on_screen(&mut app, "unmute"));
    app.click("unmute");
    assert!(!is_on_screen(&mut app, "unmute"));
}

/// A work item that goes takes its notices along.
#[gpui_kit::test]
fn gone(cx: &mut TestAppContext) {
    let mut app = open(cx, &[assigned(1, 1), assigned(2, 1)]);
    app.click("notifications");
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    news(&mut app, changed(&[1]));
    assert_eq!(rows(&mut app).len(), 1);
    assert_eq!(bell(&mut app), "Notifications, 1 unread");
}

/// The comment of another work item than the one in the panel.
#[gpui_kit::test]
fn in_a_tab(cx: &mut TestAppContext) {
    let mut app = open(cx, &[mention(1, 1), assigned(2, 2), mention(3, 3)]);
    app.click("notifications");
    click(&mut app, ("notice", 2));
    let keys = app.cx.update(|cx| Modifiers::secondary_key(cx));
    app.window(|window, cx| window.click_with_modifiers(("notice", 1u64), keys, cx));
    app.settle();
    assert_eq!(tabs(&mut app), ["*Notifications", "AB-1"]);
    assert_eq!(panel_item(&mut app), Some(2));
    let at = app.window(|window, _| window.find(("notice", 3u64)).bounds().center());
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Middle, cx);
        window.pointer_up(at, MouseButton::Middle, cx);
    });
    app.settle();
    assert_eq!(tabs(&mut app).len(), 3);
    assert_eq!(unread(&mut app), (0, 0));
    // A middle click never presses the button in a row.
    let mark = ("mark", 3u64);
    let at = app.window(|window, _| window.find(mark).bounds().center());
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Middle, cx);
        window.pointer_up(at, MouseButton::Middle, cx);
    });
    app.settle();
    assert_eq!(unread(&mut app), (0, 0));
    press(&mut app, "secondary-2");
    app.settle();
    assert_eq!(panel_item(&mut app), Some(1));
    assert!(is_on_screen(&mut app, "goal"));
}
