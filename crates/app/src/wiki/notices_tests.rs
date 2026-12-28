//! Notifications about pages, next to those about work items.

use std::time::Duration;

use chrono::{TimeDelta, Utc};
use gpui_kit::{TestAppContext, px, test::TestWindowExt};
use jirst_core::{
    edits::Person,
    notices::{Notice, NoticeKind, NoticeStore, Subject, Wish},
    wiki::{Comment, Content, Life, Space, WikiEvent, notices::News},
};
use serde_json::json;

use super::page_tests::{
    at, click_id, content, go, long, main, on_page, open, resize, says, settle, text, version,
    wiki, with,
};
use crate::{
    board::tests::{click_in_menu, has_label, is_on_screen, press, store, type_text},
    desktop,
    notifications::{
        Spot, spot_in,
        tests::{answer, bell, desktop, leave_window, rows},
    },
    testing::TestApp,
};

const ME: &str = "70121:sam";

fn notice(id: &str, page: u64, news: News, words: &str, minutes: i64) -> Notice {
    Notice {
        id: format!("wiki:{id}"),
        item: page,
        kind: NoticeKind::Page(news),
        by: Some(Person {
            id: "kim".into(),
            name: String::new(),
            email: None,
        }),
        at: Utc::now() - TimeDelta::minutes(minutes),
        words: words.into(),
        direct: !matches!(news, News::Changed | News::Posted | News::Liked),
        read: false,
    }
}

fn commented(page: u64, minutes: i64) -> Notice {
    let news = News::Commented { comment: 200 };
    notice(
        &format!("comment:{page}"),
        page,
        news,
        "Is this right?",
        minutes,
    )
}

fn mentioned(page: u64, minutes: i64) -> Notice {
    let news = News::Mentioned { comment: None };
    let words = "mentioned you on this page";
    notice(&format!("mention:{page}"), page, news, words, minutes)
}

fn changed(page: u64, minutes: i64) -> Notice {
    let id = format!("version:{page}");
    notice(&id, page, News::Changed, "changed this page", minutes)
}

fn assigned(item: u64, minutes: i64) -> Notice {
    Notice {
        id: format!("assigned:{item}"),
        item,
        kind: NoticeKind::Assigned,
        by: Some(Person {
            id: "kim".into(),
            name: "Kim".into(),
            email: None,
        }),
        words: "assigned this to you".into(),
        ..mentioned(item, minutes)
    }
}

/// These come in from the sync of Confluence.
fn come_in(app: &mut TestApp, all: &[Notice], is_first: bool) {
    wiki(app, |store| store.add_notices(all).unwrap());
    let new = all.iter().map(|it| it.id.clone()).collect();
    says(app, WikiEvent::Notices { new, is_first });
    settle(app);
}

fn come_in_jira(app: &mut TestApp, all: &[Notice]) {
    store(app, |store| store.add_notices(all).unwrap());
    let new = all.iter().map(|it| it.id.clone()).collect();
    let is_first = false;
    app.sync_says(jirst_core::sync::SyncEvent::Notices { new, is_first });
    settle(app);
}

fn unread(app: &mut TestApp) -> (usize, usize) {
    wiki(app, |store| store.unread().unwrap())
}

fn click(app: &mut TestApp, id: &'static str) {
    app.click(id);
    settle(app);
}

fn show(app: &mut TestApp, side: &str) {
    app.click("notices-of");
    click_in_menu(app, side);
    settle(app);
}

#[gpui_kit::test]
fn both_products(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(
        &mut app,
        &[mentioned(2, 2), commented(3, 4), changed(3, 1)],
        false,
    );
    come_in_jira(&mut app, &[assigned(1, 3)]);
    assert_eq!(bell(&mut app), "Notifications, 3 unread");
    click(&mut app, "notifications");
    let all = rows(&mut app);
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(
        all[0].starts_with("Unread, Kim mentioned you on this page, Page Long page, People, "),
        "{}",
        all[0]
    );
    assert!(all[1].starts_with("Unread, Kim assigned this to you, AB-1 "));
    assert!(
        all[2].contains("Page Links, People, Is this right?, 4 min ago"),
        "{}",
        all[2]
    );

    // What was read in one filter is read in the other.
    show(&mut app, "Confluence");
    assert_eq!(rows(&mut app).len(), 2);
    assert!(has_label(&mut app, "Direct 2"));
    click_id(&mut app, ("mark-page", 2_u64));
    assert_eq!(unread(&mut app), (1, 1));
    show(&mut app, "Jira and Confluence");
    let all = rows(&mut app);
    assert!(all[0].starts_with("Kim mentioned you"), "{}", all[0]);
    assert!(has_label(&mut app, "Direct 2"));
    show(&mut app, "Jira");
    assert_eq!(rows(&mut app).len(), 1);

    // It is about what the filter shows.
    show(&mut app, "Confluence");
    click(&mut app, "mark-all");
    assert_eq!(unread(&mut app), (0, 1));
    assert_eq!(store(&mut app, |store| store.unread().unwrap()), (1, 0));
    app.wait(Duration::from_millis(500));
    // The one that was read before stays read.
    click(&mut app, "undo-read");
    assert_eq!(unread(&mut app), (1, 1));
    // Without a filter it is about both, and so is taking it back.
    show(&mut app, "Jira and Confluence");
    click(&mut app, "mark-all");
    assert_eq!(bell(&mut app), "Notifications, 1 unread in Watching");
    app.wait(Duration::from_millis(500));
    click(&mut app, "undo-read");
    assert_eq!(bell(&mut app), "Notifications, 2 unread");
}

#[gpui_kit::test]
fn opens_at_the_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let mut blocks = long(80);
        let me = json!({"type": "mention", "attrs": {"id": ME, "text": "@Sam"}});
        blocks[50]["content"].as_array_mut().unwrap().push(me);
        store.put_text(2, &text("Long page", blocks, 1)).unwrap();
        store.comments_are_read(3).unwrap();
        let doc = json!({"type": "doc", "version": 1, "content": long(1)});
        let comment = Comment {
            id: 200,
            page: 3,
            parent: None,
            by: Some("kim".into()),
            at: at(1),
            version: version(1),
            doc,
            likes: Some(0),
            liked: Some(false),
            about: None,
        };
        store.put_comments(&[comment]).unwrap();
    });
    come_in(
        &mut app,
        &[mentioned(2, 1), commented(3, 2), changed(3, 3)],
        false,
    );
    click(&mut app, "notifications");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
    assert!(sees(&mut app, "Line 50"));
    assert_eq!(unread(&mut app), (1, 1));

    click(&mut app, "notifications");
    click_id(&mut app, ("page-notice", 3_u64));
    settle(&mut app);
    assert_eq!(main(&mut app), Some(3));
    // The comments are below the text.
    assert!(is_on_screen(&mut app, "below-comment-200"));
    // All of one page are read at once, also those of the other tab.
    assert_eq!(unread(&mut app), (0, 0));
    assert_eq!(bell(&mut app), "Notifications");

    // However someone gets there.
    come_in(&mut app, &[changed(4, 0)], false);
    assert_eq!(unread(&mut app), (0, 1));
    go(&mut app, 4);
    app.wait(Duration::from_secs(3));
    settle(&mut app);
    assert_eq!(bell(&mut app), "Notifications");
}

/// Whether a line of the text that starts with this is in view.
fn sees(app: &mut TestApp, words: &str) -> bool {
    let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
    lines.iter().any(|it| it.0.starts_with(words))
}

/// Only what is about a mention or an action item goes there.
#[gpui_kit::test]
fn each_kind_has_its_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let me = json!({"type": "mention", "attrs": {"id": ME, "text": "@Sam"}});
        let mut blocks = long(80);
        blocks[30]["content"]
            .as_array_mut()
            .unwrap()
            .push(me.clone());
        let item = |state: &str, words: &str| {
            json!({"type": "taskList", "attrs": {"localId": "l"}, "content": [{"type": "taskItem",
                "attrs": {"localId": words, "state": state},
                "content": [{"type": "text", "text": words}, me]}]})
        };
        blocks[40] = item("DONE", "Done one");
        // Far below another mention in the same block.
        let mut column = vec![blocks[30].clone()];
        column.extend(long(40).into_iter().map(|mut it| {
            it["content"][0]["text"] = json!("In the layout");
            it
        }));
        column.push(item("TODO", "Open one"));
        blocks[60] = json!({"type": "layoutSection", "content": [
            {"type": "layoutColumn", "attrs": {"width": 100}, "content": column}]});
        store.put_text(2, &text("Long page", blocks, 1)).unwrap();
    });
    let mut goes_to = |news, words: &str| {
        let id = format!("{news:?}");
        come_in(&mut app, &[notice(&id, 2, news, "x", 1)], false);
        click(&mut app, "notifications");
        if news == News::Changed {
            click(&mut app, "tab-watching");
        }
        click_id(&mut app, ("page-notice", 2_u64));
        settle(&mut app);
        assert!(sees(&mut app, words), "{news:?}");
    };
    goes_to(News::Task, "Open one");
    goes_to(News::Mentioned { comment: None }, "Line 30");
    goes_to(News::Changed, "Line 0");
}

/// A row says what the last unread one is about, and that is where it goes.
#[test]
fn last_unread_one_counts() {
    let mut all = [mentioned(2, 1), commented(2, 2)];
    assert_eq!(spot_in(&all), Spot::Mention);
    all[0].read = true;
    assert_eq!(spot_in(&all), Spot::Comment("200".into()));
    all[1].read = true;
    assert_eq!(spot_in(&all), Spot::Mention);
    assert_eq!(spot_in(&[changed(2, 1), all[1].clone()]), Spot::Top);
}

/// Beside an open work item there is little room, and everything stays in it.
#[gpui_kit::test]
fn tools_fit(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(&mut app, &[mentioned(2, 2)], false);
    come_in_jira(&mut app, &[assigned(1, 1)]);
    click(&mut app, "notifications");
    let fits = |app: &mut TestApp| {
        let list = app.window(|window, _| window.find("notices-list").bounds());
        for id in [
            "notices-of",
            "only-unread",
            "mark-all",
            "notification-settings",
        ] {
            let it = app.window(|window, _| window.find(id).bounds());
            assert!(
                it.right() <= list.right() && it.left() >= list.left() - px(1.),
                "{id}"
            );
            assert!(it.bottom() <= list.top(), "{id} is over the list");
        }
        list.size.width
    };
    for width in [1280., 900., 740., 720.] {
        resize(&mut app, width, 640.);
        fits(&mut app);
    }
    resize(&mut app, 1000., 640.);
    click_id(&mut app, ("notice", 1_u64));
    let beside = fits(&mut app);
    assert!(beside < px(400.), "{beside:?}");
}

#[gpui_kit::test]
fn still_copying(cx: &mut TestAppContext) {
    let mut app = open(cx);
    click(&mut app, "notifications");
    let text = "Jirst is still copying Confluence. What others do there shows up after that.";
    assert!(has_label(&mut app, text));
    show(&mut app, "Jira");
    assert!(!has_label(&mut app, text));
    // What was read in Jira can still be shown.
    come_in_jira(&mut app, &[assigned(1, 1)]);
    show(&mut app, "Jira and Confluence");
    click_id(&mut app, ("mark", 1_u64));
    click(&mut app, "only-unread");
    assert!(is_on_screen(&mut app, "show-read"));
    click(&mut app, "only-unread");
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap()
    });
    show(&mut app, "Confluence");
    assert!(!has_label(&mut app, text));
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    show(&mut app, "Jira");
    show(&mut app, "Confluence");
    let text = "Jirst has no copy of Confluence now, so nothing about pages is here.";
    assert!(has_label(&mut app, text));
}

/// The copy is busy, and something else has the list look again.
#[gpui_kit::test]
fn dot_stays(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(&mut app, &[mentioned(2, 1)], false);
    click(&mut app, "notifications");
    with(&mut app, |shell, window, cx| {
        let list = shell.screens.notifications().unwrap();
        list.update(cx, |list, cx| {
            list.cursor = Some(Subject::Page(2));
            list.toggle_read(window, cx);
            list.refresh(cx);
            assert_eq!(list.groups[0].unread, 0);
            // A second press is the other way.
            list.toggle_read(window, cx);
            list.refresh(cx);
            assert_eq!(list.groups[0].unread, 1);
        });
    });
    settle(&mut app);
    with(&mut app, |shell, _, cx| {
        let list = shell.screens.notifications().unwrap();
        assert!(list.read(cx).pressed.is_empty());
    });
}

/// Without a copy of Confluence, those of Jira are read and can still go back.
#[gpui_kit::test]
fn mark_all_without_a_copy(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in_jira(&mut app, &[assigned(1, 1)]);
    click(&mut app, "notifications");
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    click(&mut app, "mark-all");
    assert_eq!(store(&mut app, |store| store.unread().unwrap()), (0, 0));
    app.wait(Duration::from_millis(500));
    click(&mut app, "undo-read");
    assert_eq!(store(&mut app, |store| store.unread().unwrap()), (1, 0));
}

/// Out of the trash, with what nobody read yet.
#[gpui_kit::test]
fn back_from_the_trash(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(&mut app, &[mentioned(2, 1)], false);
    for (status, label) in [
        (Life::Trashed, "Notifications"),
        (Life::Current, "Notifications, 1 unread"),
    ] {
        let page = Content {
            status,
            ..content(2, "Long page")
        };
        wiki(&mut app, |store| store.put_content(&[page]).unwrap());
        says(&mut app, WikiEvent::Changed(vec![2]));
        settle(&mut app);
        assert_eq!(bell(&mut app), label);
    }
}

#[gpui_kit::test]
fn on_the_desktop(cx: &mut TestAppContext) {
    let mut app = open(cx);
    leave_window(&mut app);
    come_in(&mut app, &[commented(2, 1), changed(3, 1)], false);
    let text = "Long page\nIs this right?".to_string();
    let title = "Kim commented".to_string();
    let all = desktop(&mut app);
    assert_eq!(all, [(title, text)]);
    let message = app.cx.delivered_system_notifications().remove(0);
    answer(&mut app, &message, Some(desktop::READ));
    settle(&mut app);
    assert_eq!(unread(&mut app), (0, 1));
    // The system takes away the one that was answered, which the test doesn't.
    app.cx
        .update(|cx| cx.dismiss_system_notification(&message.tag).detach());

    store(&mut app, |store| {
        let mut wishes = store.wishes().unwrap();
        wishes.details = false;
        store.set_wishes(&wishes).unwrap();
    });
    come_in(&mut app, &[mentioned(4, 1)], false);
    assert_eq!(
        desktop(&mut app),
        [("New mention".to_string(), String::new())]
    );
    let message = app.cx.delivered_system_notifications().remove(0);
    answer(&mut app, &message, None);
    settle(&mut app);
    app.cx
        .update(|cx| cx.dismiss_system_notification(&message.tag).detach());
    assert_eq!(main(&mut app), Some(4));
    assert_eq!(unread(&mut app), (0, 1));

    // The page is in front of the person now.
    with(&mut app, |_, window, _| window.activate_window());
    let again = notice("task:4:a", 4, News::Task, "Check the numbers", 0);
    come_in(&mut app, &[again], false);
    assert_eq!(desktop(&mut app), []);
    assert_eq!(unread(&mut app), (0, 1));

    // While someone presents it, the message is for later, and not for the room.
    with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        shell.start_presenting(page, window, cx);
        assert!(shell.presenting.is_some());
    });
    let hidden = notice("task:3:a", 3, News::Task, "Not for the room", 0);
    come_in(&mut app, &[hidden], false);
    assert_eq!(desktop(&mut app), []);
    assert_eq!(unread(&mut app), (0, 2));
    with(&mut app, |shell, window, cx| {
        shell.end_presenting(window, cx)
    });

    // And away from it, coming back is reading it.
    leave_window(&mut app);
    let last = notice("task:4:b", 4, News::Task, "And the dates", 0);
    come_in(&mut app, &[last], false);
    assert_eq!(desktop(&mut app).len(), 1);
    with(&mut app, |_, window, _| window.activate_window());
    settle(&mut app);
    assert_eq!(unread(&mut app), (0, 2));
    assert_eq!(desktop(&mut app), []);
}

#[gpui_kit::test]
fn many_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(&mut app, &[mentioned(2, 1), commented(3, 1)], true);
    let two = "2 new notifications in Confluence".to_string();
    assert_eq!(desktop(&mut app), [(two, String::new())]);
    let message = app.cx.delivered_system_notifications().remove(0);
    answer(&mut app, &message, None);
    settle(&mut app);
    assert!(is_on_screen(&mut app, "notices-list"));
    // They aren't told again after a restart.
    let untold = wiki(&mut app, |store| store.untold_notices().unwrap());
    assert!(untold.is_empty());
}

/// A page that is gone, or that this person can't see any more, takes them along.
#[gpui_kit::test]
fn gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    come_in(
        &mut app,
        &[mentioned(2, 1), commented(3, 2), mentioned(4, 3)],
        false,
    );
    assert_eq!(desktop(&mut app).len(), 3);
    let mut last = app.cx.delivered_system_notifications().into_iter();
    let last = last.find(|it| it.body == "Long page").unwrap();
    click(&mut app, "notifications");
    wiki(&mut app, |store| {
        store.remove(&[2]).unwrap();
        let trashed = Content {
            status: Life::Trashed,
            ..content(3, "Links")
        };
        store.put_content(&[trashed]).unwrap();
    });
    says(&mut app, WikiEvent::Gone(vec![2]));
    says(&mut app, WikiEvent::Changed(vec![3]));
    settle(&mut app);
    assert_eq!(rows(&mut app).len(), 1);
    assert_eq!(bell(&mut app), "Notifications, 1 unread");
    assert_eq!(desktop(&mut app).len(), 1);
    // Windows can still have it for a moment.
    answer(&mut app, &last, None);
    assert_eq!(bell(&mut app), "Notifications, 1 unread");
}

#[gpui_kit::test]
fn choices(cx: &mut TestAppContext) {
    let mut app = open(cx);
    click(&mut app, "notifications");
    click(&mut app, "notification-settings");
    click(&mut app, "Confluence");
    let wish = |app: &mut TestApp, kind: &'static str, downs| {
        app.click(kind);
        (0..downs).for_each(|_| press(app, "down"));
        press(app, "enter");
        settle(app);
    };
    // The first one is "Only in the list": these never go to the desktop.
    wish(&mut app, "Changes to pages", 2);
    let wishes = wiki(&mut app, |store| store.wishes().unwrap());
    assert_eq!(wishes.changed, Wish::Nothing);

    click(&mut app, "wishes-space");
    type_text(&mut app, "People");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Choices for: People"));
    wish(&mut app, "Comments", 2);
    assert!(has_label(&mut app, "Comments in People: Only in the list"));
    let wishes = wiki(&mut app, |store| store.wishes().unwrap());
    assert_eq!(wishes.commented, Wish::ListAndDesktop);
    assert_eq!(wishes.spaces[&7].commented, Wish::List);
    // The space goes while the dialog is open. The button and what is saved agree.
    wiki(&mut app, |store| store.remove_spaces(&[7]).unwrap());
    says(&mut app, WikiEvent::Spaces);
    assert!(has_label(&mut app, "Choices for: All spaces"));
    wish(&mut app, "Likes", 2);
    let wishes = wiki(&mut app, |store| store.wishes().unwrap());
    assert_eq!(
        (wishes.liked, wishes.spaces[&7].liked),
        (Wish::Nothing, Wish::List)
    );
    assert!(has_label(&mut app, "Likes: Not at all"));
    let space = Space {
        id: 7,
        key: "HR".into(),
        name: "People".into(),
        personal: false,
        archived: false,
        description: String::new(),
        home: Some(1),
        categories: None,
        starred: None,
        operations: None,
    };
    wiki(&mut app, |store| {
        store.put_spaces(std::slice::from_ref(&space)).unwrap();
        store
            .put_content(&[content(2, "Long page"), content(3, "Links")])
            .unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    // While the menu of one space is open, its choice is never for all of them.
    click(&mut app, "wishes-space");
    type_text(&mut app, "People");
    press(&mut app, "enter");
    app.click("Replies to you");
    wiki(&mut app, |store| store.remove_spaces(&[7]).unwrap());
    (0..3).for_each(|_| press(&mut app, "down"));
    press(&mut app, "enter");
    settle(&mut app);
    let wishes = wiki(&mut app, |store| store.wishes().unwrap());
    assert_eq!(wishes.replied, Wish::ListAndDesktop);
    assert!(has_label(&mut app, "Choices for: All spaces"));
    let space = Space {
        starred: None,
        ..space
    };
    wiki(&mut app, |store| {
        store.put_spaces(&[space]).unwrap();
        store
            .put_content(&[content(2, "Long page"), content(3, "Links")])
            .unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    click(&mut app, "wishes-space");
    type_text(&mut app, "People");
    press(&mut app, "enter");
    // Those of Jira are their own.
    let of_jira = store(&mut app, |store| store.wishes().unwrap());
    assert_eq!(of_jira.commented, Wish::ListAndDesktop);

    come_in(&mut app, &[commented(2, 1), changed(3, 1)], false);
    assert_eq!(desktop(&mut app), []);
    assert_eq!(unread(&mut app), (1, 0));
    click(&mut app, "wishes-reset");
    let wishes = wiki(&mut app, |store| store.wishes().unwrap());
    assert!(wishes.spaces.is_empty());
    click(&mut app, "Jira");
    assert!(has_label(
        &mut app,
        "Work assigned to you: List and desktop"
    ));
}
