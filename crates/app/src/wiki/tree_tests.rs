//! The content tree on the screen.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    Entity, Focusable, Modifiers, Pixels, TestAppContext, VisualTestContext, test::TestWindowExt,
};
use jirst_core::{
    sync::{Command, SyncEvent, SyncHandle},
    wiki::{
        Content, Extras, Kind, Life, Limits, Space, Store, Version, Who, WikiCommand, WikiEvent,
        WikiSync,
    },
};

use super::{
    screens::WikiScreen,
    tests::{go, has_confluence, here, open, page as screen, with},
    tree::{Key, Order},
    tree_view::{TreeView, commands},
};
use crate::{
    board::tests::{has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

pub(super) const TEAM: u64 = 7;
pub(super) const HOME: u64 = 100;

fn at(minutes: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_780_000_000, 0).unwrap() + TimeDelta::minutes(minutes)
}

pub(super) fn content(id: u64, parent: u64, title: &str) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space: TEAM,
        parent: Some(parent).filter(|it| *it > 0),
        position: Some(id as i64),
        title: title.into(),
        status: Life::Current,
        version: Some(Version {
            number: 1,
            at: at(id as i64),
        }),
        live: false,
        made: Some(at(0)),
        made_by: Some("kim".into()),
        owner: Some("sam".into()),
        changed_by: Some("kim".into()),
        extras: Some(Extras::default()),
        limits: Some(Limits::default()),
        contributed: None,
        operations: None,
    }
}

pub(super) fn space(id: u64, name: &str, home: Option<u64>) -> Space {
    Space {
        id,
        key: format!("K{id}"),
        name: name.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home,
        categories: None,
        starred: Some(id == TEAM),
        operations: None,
    }
}

pub(super) fn wiki<R>(app: &mut TestApp, act: impl FnOnce(&mut Store) -> R) -> R {
    let shell = app.shell();
    let session = app.cx.read(|cx| shell.read(cx).session().clone());
    act(&mut Store::open(&session.wiki_path(), &session.db_key).unwrap())
}

pub(super) fn put(app: &mut TestApp, all: &[Content]) {
    wiki(app, |store| store.put_content(all).unwrap());
}

pub(super) fn says(app: &mut TestApp, event: WikiEvent) {
    app.sync_says(SyncEvent::Wiki(event));
}

pub(super) fn tree(app: &mut TestApp) -> Entity<TreeView> {
    with(app, |shell, _, _| shell.wiki.tree.clone().unwrap())
}

pub(super) fn read<R>(app: &mut TestApp, act: impl FnOnce(&TreeView) -> R) -> R {
    let tree = tree(app);
    app.cx.read(|cx| act(tree.read(cx)))
}

pub(super) fn keys(app: &mut TestApp) -> Vec<Key> {
    read(app, |tree| tree.rows().iter().map(|it| it.key).collect())
}

pub(super) fn cursor(app: &mut TestApp) -> Option<Key> {
    read(app, TreeView::cursor)
}

pub(super) fn choose(app: &mut TestApp, order: Order) {
    let tree = tree(app);
    app.window(|_, cx| tree.update(cx, |tree, cx| tree.set_order(order, cx)));
    app.settle();
}

/// The label of a row, for a screen reader.
pub(super) fn label(app: &mut TestApp, id: u64) -> String {
    app.window(|window, _| {
        let row = window.find(format!("tree-row-{id}"));
        row.label().unwrap().to_string()
    })
}

fn top(app: &mut TestApp, id: u64) -> Pixels {
    app.window(|window, _| window.find(format!("tree-row-{id}")).bounds().top())
}

/// Home with Quotes (with Rounding, with five levels below that) and 60 more pages.
pub(super) fn small() -> Vec<Content> {
    let mut all = vec![
        content(HOME, 0, "Home"),
        content(1, HOME, "Quotes"),
        content(2, 1, "Rounding"),
        content(3, 2, "Half"),
        content(4, 3, "Cents"),
        content(5, 4, "Sweden"),
        content(6, 1, "Exceptions"),
        content(7, 1, "Taxes"),
    ];
    all.extend((200..260).map(|id| content(id, HOME, &format!("Page {id}"))));
    all
}

/// On the side of Confluence, with this in a space "Team".
pub(super) fn start<'a>(cx: &'a mut TestAppContext, all: &[Content]) -> TestApp<'a> {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let spaces = [space(TEAM, "Team", Some(HOME)), space(8, "Another", None)];
        store.put_spaces(&spaces).unwrap();
        store.put_content(all).unwrap();
        let people = [("kim".into(), "Kim".into()), ("sam".into(), "Sam".into())];
        store.put_people(&people).unwrap();
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    app.click("side-confluence");
    // The place of the list is known after the first frame.
    app.window(|_, _| {});
    app
}

pub(super) fn focus(app: &mut TestApp) {
    let tree = tree(app);
    app.window(|window, cx| tree.read(cx).focus_handle(cx).focus(window, cx));
    app.settle();
}

#[gpui_kit::test]
fn twenty_thousand(cx: &mut TestAppContext) {
    let pages = (1_000..21_000).map(|id| content(id, HOME, &format!("Page {id}")));
    let all: Vec<_> = [content(HOME, 0, "Home")]
        .into_iter()
        .chain(pages)
        .collect();
    let mut app = start(cx, &all);
    assert_eq!(keys(&mut app).len(), 20_002);
    let drawn = app.window(|window, _| {
        let ids = (1_000..21_000u64).step_by(1);
        ids.take(200)
            .filter(|id| window.try_find(format!("tree-row-{id}")).is_some())
            .count()
    });
    assert!(drawn > 5 && drawn < 60, "{drawn}");
    // And the last one, which was never drawn.
    focus(&mut app);
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, "tree-row-20999"));
}

#[gpui_kit::test]
fn reveal(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    assert!(!keys(&mut app).contains(&Key::Content(5)));
    focus(&mut app);
    press(&mut app, "end");
    assert!(!is_on_screen(&mut app, "tree-row-1"));
    // As the palette does.
    go(&mut app, screen("5"));
    assert!(is_on_screen(&mut app, "tree-row-5"));
    let selected = app.window(|window, _| window.find("tree-row-5").selected());
    assert_eq!(selected, Some(true));
    // What is open stays open, also after a restart.
    go(&mut app, screen("250"));
    app.restart();
    assert!(keys(&mut app).contains(&Key::Content(5)));
    assert!(is_on_screen(&mut app, "tree-row-250"));
    // The overview is a page too, and has its own row.
    go(&mut app, screen("100"));
    let selected = app.window(|window, _| window.find("tree-row-overview").selected());
    assert_eq!(selected, Some(true));
}

/// A page can open before the copy has it.
#[gpui_kit::test]
fn comes_later(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    go(&mut app, screen("9"));
    put(&mut app, &[content(9, 2, "New")]);
    says(&mut app, WikiEvent::Tree(TEAM));
    says(&mut app, WikiEvent::Changed(vec![9]));
    assert!(is_on_screen(&mut app, "tree-row-9"));
}

/// Sync sends both at once, and the tree reads on another thread.
#[gpui_kit::test]
fn comes_later_at_once(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    go(&mut app, screen("9"));
    put(&mut app, &[content(9, 2, "New")]);
    let tree = tree(&mut app);
    app.window(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.hear(&WikiEvent::Tree(TEAM), cx);
            tree.hear(&WikiEvent::Changed(vec![9]), cx);
        });
    });
    app.settle();
    assert!(is_on_screen(&mut app, "tree-row-9"));
}

/// The page is there before its space.
#[gpui_kit::test]
fn space_comes_later(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let page = Content {
        space: 9,
        parent: None,
        ..content(9, 0, "New")
    };
    put(&mut app, &[page]);
    go(&mut app, screen("9"));
    assert_eq!(read(&mut app, TreeView::space), Some(TEAM));
    app.click("search-tree");
    type_text(&mut app, "swed");
    wiki(&mut app, |store| {
        let all = [
            space(TEAM, "Team", Some(HOME)),
            space(8, "Another", None),
            space(9, "Third", None),
        ];
        store.put_spaces(&all).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(read(&mut app, TreeView::space), Some(9));
    assert!(is_on_screen(&mut app, "tree-row-9"));
    assert!(keys(&mut app).contains(&Key::Overview), "an empty search");
}

/// The mouse rests on the list while someone uses the keys.
#[gpui_kit::test]
fn folds_in_place(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    focus(&mut app);
    for _ in 0..2 {
        press(&mut app, "down");
    }
    app.window(|window, cx| window.hover("tree-row-205", cx));
    app.settle();
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    let before = top(&mut app, 1);
    press(&mut app, "right");
    assert!(keys(&mut app).contains(&Key::Content(2)));
    assert_eq!(top(&mut app, 1), before);
    app.window(|window, cx| window.hover("tree-row-204", cx));
    app.settle();
    press(&mut app, "left");
    assert!(!keys(&mut app).contains(&Key::Content(2)));
    assert_eq!(top(&mut app, 1), before);
    // The arrow opens it too.
    app.click("fold-1");
    assert!(keys(&mut app).contains(&Key::Content(2)));
    assert_eq!(top(&mut app, 1), before);
}

/// Someone scrolled away from the row and comes back with Tab.
#[gpui_kit::test]
fn back_to_the_row(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    // Only an active window hears where the keyboard goes.
    app.window(|window, _| window.activate_window());
    app.settle();
    focus(&mut app);
    press(&mut app, "end");
    press(&mut app, "tab");
    let tree = tree(&mut app);
    app.window(|_, cx| tree.update(cx, |tree, cx| tree.scroll_to_top(cx)));
    app.settle();
    assert!(!is_on_screen(&mut app, "tree-row-259"));
    press(&mut app, "shift-tab");
    // It hears about the keyboard after a frame, and scrolls in the next.
    app.window(|_, _| {});
    app.settle();
    assert!(is_on_screen(&mut app, "tree-row-259"));
}

/// Nothing moves when someone goes to another window and comes back.
#[gpui_kit::test]
fn back_to_the_window(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    app.window(|window, _| window.activate_window());
    app.settle();
    focus(&mut app);
    press(&mut app, "end");
    let tree = tree(&mut app);
    app.window(|_, cx| tree.update(cx, |tree, cx| tree.scroll_to_top(cx)));
    app.settle();
    let window = app.handle;
    VisualTestContext::from_window(window, app.cx).deactivate_window();
    app.window(|_, _| {});
    app.settle();
    app.window(|window, _| window.activate_window());
    app.settle();
    app.window(|_, _| {});
    app.settle();
    assert!(!is_on_screen(&mut app, "tree-row-259"));
    // With the menu key the row comes into view first.
    press(&mut app, "shift-f10");
    assert!(is_on_screen(&mut app, "tree-row-259"));
    assert!(has_label(&mut app, "Open in side panel"));
}

/// Another space starts without the words of the one before.
#[gpui_kit::test]
fn another_space(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    app.click("search-tree");
    type_text(&mut app, "swed");
    let there = Screen::Wiki(WikiScreen::Space { space: "8".into() });
    go(&mut app, there);
    assert_eq!(read(&mut app, TreeView::space), Some(8));
    assert!(keys(&mut app).contains(&Key::Overview));
}

/// Only a space that someone opened is remembered.
#[gpui_kit::test]
fn last_space(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let there = Screen::Wiki(WikiScreen::Space { space: "8".into() });
    go(&mut app, there);
    // It isn't there for a moment, and Jirst shows another one.
    wiki(&mut app, |store| store.remove_spaces(&[8]).unwrap());
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(read(&mut app, TreeView::space), Some(TEAM));
    wiki(&mut app, |store| {
        let all = [space(TEAM, "Team", Some(HOME)), space(8, "Another", None)];
        store.put_spaces(&all).unwrap();
    });
    go(&mut app, Screen::Wiki(WikiScreen::Home));
    app.restart();
    assert_eq!(read(&mut app, TreeView::space), Some(8));
}

/// The open space goes and comes back.
#[gpui_kit::test]
fn space_comes_back(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let there = Screen::Wiki(WikiScreen::Space { space: "8".into() });
    go(&mut app, there);
    wiki(&mut app, |store| store.remove_spaces(&[8]).unwrap());
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(read(&mut app, TreeView::space), Some(TEAM));
    wiki(&mut app, |store| {
        let all = [space(TEAM, "Team", Some(HOME)), space(8, "Another", None)];
        store.put_spaces(&all).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(read(&mut app, TreeView::space), Some(8));
}

/// Makes every read of the copy fail. Gives back what puts it right.
fn break_copy(app: &mut TestApp) -> impl FnOnce(&mut TestApp) + use<> {
    let path = with(app, |shell, _, _| shell.session().wiki_path());
    let before = std::fs::read(&path).unwrap();
    let put = move |app: &mut TestApp, bytes: &[u8]| {
        with(app, |shell, _, _| shell.wiki.copy.close());
        std::fs::write(&path, bytes).unwrap();
        with(app, |shell, _, _| shell.wiki.copy.open_again());
    };
    put(app, &[7; 8192]);
    move |app| put(app, &before)
}

#[gpui_kit::test]
fn a_read_that_fails(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let heard = |app: &mut TestApp| read(app, TreeView::heard).to_string();
    let before = top(&mut app, 1);
    let mend = break_copy(&mut app);
    says(&mut app, WikiEvent::Tree(TEAM));
    // What was there stays, in its place, and it says what is wrong.
    assert!(is_on_screen(&mut app, "read-tree-again"));
    assert!(is_on_screen(&mut app, "search-tree"));
    assert_eq!(top(&mut app, 1), before);
    let said = heard(&mut app);
    assert!(said.starts_with("Jirst can't read this space"), "{said}");
    mend(&mut app);
    app.click("read-tree-again");
    assert_eq!(heard(&mut app), "");

    // Trying again is about the space that someone opened, and not the one before.
    let mend = break_copy(&mut app);
    let there = Screen::Wiki(WikiScreen::Space { space: "8".into() });
    go(&mut app, there);
    assert_eq!(read(&mut app, TreeView::space), None);
    mend(&mut app);
    app.click("read-tree-again");
    assert_eq!(read(&mut app, TreeView::space), Some(8));
    assert!(!is_on_screen(&mut app, "read-tree-again"));
}

#[gpui_kit::test]
fn visits_that_fail(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let mend = break_copy(&mut app);
    choose(&mut app, Order::Visits);
    assert!(is_on_screen(&mut app, "read-tree-again"));
    assert_eq!(read(&mut app, TreeView::order), Order::Tree);
    choose(&mut app, Order::Title);
    assert!(!is_on_screen(&mut app, "read-tree-again"));
    mend(&mut app);
}

/// Such as from a newer Jirst.
#[gpui_kit::test]
fn a_look_from_elsewhere(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let name = "app.confluence.tree.7";
    let look = r#"{"order":"Later"}"#;
    with(&mut app, |shell, _, _| {
        let mut store = shell.copy.store.borrow_mut();
        store.as_mut().unwrap().set_setting(name, look).unwrap();
    });
    app.restart();
    go(&mut app, screen("5"));
    assert!(is_on_screen(&mut app, "tree-row-5"));
    let now = with(&mut app, |shell, _, _| {
        let store = shell.copy.store.borrow();
        store.as_ref().unwrap().setting(name).unwrap()
    });
    assert_eq!(now.as_deref(), Some(look));
}

#[gpui_kit::test]
fn sync_while_open(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    go(&mut app, screen("230"));
    app.window(|window, cx| window.hover("tree-row-228", cx));
    app.settle();
    let before = top(&mut app, 228);
    let above = |id: u64| Content {
        position: Some(0),
        ..content(id, HOME, "Above")
    };
    put(&mut app, &[above(300), above(301), above(302)]);
    says(&mut app, WikiEvent::Tree(TEAM));
    assert!(keys(&mut app).contains(&Key::Content(302)));
    assert_eq!(top(&mut app, 228), before);

    // The same for the row with the keyboard, when the pointer is elsewhere.
    app.window(|window, cx| window.hover("side-jira", cx));
    app.settle();
    focus(&mut app);
    let before = top(&mut app, 230);
    wiki(&mut app, |store| store.remove(&[300, 301, 1, 2]).unwrap());
    says(&mut app, WikiEvent::Tree(TEAM));
    assert!(!keys(&mut app).contains(&Key::Content(300)));
    assert_eq!(top(&mut app, 230), before);
    assert_eq!(cursor(&mut app), Some(Key::Content(230)));
    // When it goes itself, the keyboard is on the next one.
    wiki(&mut app, |store| store.remove(&[230]).unwrap());
    says(&mut app, WikiEvent::Tree(TEAM));
    assert_eq!(cursor(&mut app), Some(Key::Content(231)));
}

#[gpui_kit::test]
fn moved_away(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    go(&mut app, screen("6"));
    let there = |id, parent, title| Content {
        space: 8,
        ..content(id, parent, title)
    };
    wiki(&mut app, |store| {
        let all = [
            space(TEAM, "Team", Some(HOME)),
            space(8, "Another", Some(50)),
        ];
        store.put_spaces(&all).unwrap();
    });
    put(
        &mut app,
        &[there(50, 0, "Start"), there(6, 50, "Exceptions")],
    );
    says(&mut app, WikiEvent::Tree(TEAM));
    says(&mut app, WikiEvent::Tree(8));
    says(&mut app, WikiEvent::Changed(vec![50, 6]));
    assert!(!keys(&mut app).contains(&Key::Content(6)));
    assert_eq!(read(&mut app, TreeView::space), Some(TEAM));
    assert_eq!(here(&mut app), screen("6"));
    assert!(has_label(&mut app, "Another"), "the page names its space");
    // Whoever opens it again sees it in its new space.
    go(&mut app, screen("7"));
    go(&mut app, screen("6"));
    assert_eq!(read(&mut app, TreeView::space), Some(8));
    assert!(is_on_screen(&mut app, "tree-row-6"));
}

/// Halfway through a move, two pages are each other's parent.
#[gpui_kit::test]
fn a_loop(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, 2, "One"), content(2, 1, "Two")]);
    go(&mut app, screen("2"));
    let keys = keys(&mut app);
    for id in [1, 2] {
        assert_eq!(keys.iter().filter(|it| **it == Key::Content(id)).count(), 1);
    }
    assert!(is_on_screen(&mut app, "tree-row-2"));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let in_tree = |app: &mut TestApp| {
        let tree = tree(app);
        app.window(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window))
    };
    // The name of the space, its menu, the search, the orders, and then the tree.
    app.click("search-tree");
    press(&mut app, "tab");
    press(&mut app, "tab");
    assert!(in_tree(&mut app));
    press(&mut app, "tab");
    assert!(!in_tree(&mut app), "one Tab stop");
    press(&mut app, "shift-tab");
    assert!(in_tree(&mut app));

    press(&mut app, "home");
    assert_eq!(cursor(&mut app), Some(Key::Overview));
    press(&mut app, "down");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "right");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "right");
    assert_eq!(cursor(&mut app), Some(Key::Content(2)));
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(6)));
    press(&mut app, "left");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "left");
    assert!(!keys(&mut app).contains(&Key::Content(6)));

    // Letters go to a title, also the one that is a shortcut elsewhere.
    app.cx
        .update(|cx| cx.open_url("https://example.com/before"));
    press(&mut app, "right");
    press(&mut app, "t");
    assert_eq!(cursor(&mut app), Some(Key::Content(7)));
    app.wait(Duration::from_secs(2));
    press(&mut app, "c");
    let url = app.cx.opened_url();
    assert_eq!(url.as_deref(), Some("https://example.com/before"));
    app.wait(Duration::from_secs(2));
    for key in ["p", "a", "g", "e", "space", "2", "4", "7"] {
        press(&mut app, key);
    }
    assert_eq!(cursor(&mut app), Some(Key::Content(247)));
    assert!(is_on_screen(&mut app, "tree-row-247"));
    app.wait(Duration::from_secs(2));
    press(&mut app, "p");
    press(&mut app, "p");
    assert_eq!(cursor(&mut app), Some(Key::Content(249)));

    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("249"));
    assert!(in_tree(&mut app), "the keyboard stays");
    // The menu, and back.
    press(&mut app, "shift-f10");
    assert!(has_label(&mut app, "Copy link"));
    press(&mut app, "escape");
    assert!(in_tree(&mut app));
}

#[gpui_kit::test]
fn menu(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    app.window(|window, cx| window.right_click("tree-row-1", cx));
    app.settle();
    crate::board::tests::click_in_menu(&mut app, "Copy link");
    app.settle();
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    let url = "https://example.atlassian.net/wiki/spaces/K7/pages/1/Quotes";
    assert_eq!(copied.as_deref(), Some(url));
    app.window(|window, cx| window.right_click("tree-row-1", cx));
    app.settle();
    crate::board::tests::click_in_menu(&mut app, "Open in browser");
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    // Right-clicking doesn't open it.
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Home));
}

#[gpui_kit::test]
fn edit_from_here(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let is_editing = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let page = shell.open_page();
            page.is_some_and(|it| it.read(cx).editor.is_some())
        })
    };
    let text = |id: u64| jirst_core::wiki::Text {
        title: format!("Page {id}"),
        doc: serde_json::json!({"type": "doc", "version": 1, "content": []}),
        version: Some(jirst_core::wiki::Version {
            number: 9,
            at: chrono::Utc::now(),
        }),
    };
    crate::wiki::page_tests::wiki(&mut app, |store| {
        store.put_text(1, &text(1)).unwrap();
    });
    app.window(|window, cx| window.hover("tree-row-1", cx));
    app.wait(Duration::from_secs(1));
    app.click("card-edit");
    crate::wiki::page_tests::settle(&mut app);
    assert!(!is_on_screen(&mut app, "content-card"));
    assert!(is_editing(&mut app));
    // Of this one the text comes later.
    app.window(|window, cx| window.right_click("tree-row-200", cx));
    app.settle();
    crate::board::tests::click_in_menu(&mut app, "Edit");
    crate::wiki::page_tests::settle(&mut app);
    assert!(!is_editing(&mut app));
    crate::wiki::page_tests::wiki(&mut app, |store| {
        store.put_text(200, &text(200)).unwrap();
    });
    crate::wiki::page_tests::says(&mut app, WikiEvent::Changed(vec![200]));
    crate::wiki::page_tests::settle(&mut app);
    assert!(is_editing(&mut app));
}

#[gpui_kit::test]
fn beside(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let side = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let page = shell.side_page().map(|it| it.read(cx).id);
            (page, shell.side_counts().0)
        })
    };
    go(&mut app, screen("6"));
    focus(&mut app);
    press(&mut app, "home");
    press(&mut app, "down");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "alt-enter");
    app.settle();
    // The open page stays, and Escape gives the keyboard back to the row.
    assert_eq!(side(&mut app), (Some(1), 0));
    assert_eq!(here(&mut app), screen("6"));
    press(&mut app, "escape");
    app.settle();
    assert_eq!(side(&mut app), (None, 0));
    let tree = tree(&mut app);
    assert!(app.window(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window)));

    app.window(|window, cx| window.right_click("tree-row-2", cx));
    app.settle();
    crate::board::tests::click_in_menu(&mut app, "Open in side panel");
    app.settle();
    assert_eq!(side(&mut app), (Some(2), 0));
    focus(&mut app);
    press(&mut app, "secondary-enter");
    app.settle();
    let tabs = |app: &mut TestApp| with(app, |shell, _, _| shell.screens.window.count());
    assert_eq!((side(&mut app), tabs(&mut app)), ((Some(2), 0), 2));
    // The overview is a page as well.
    press(&mut app, "home");
    press(&mut app, "alt-enter");
    app.settle();
    assert_eq!(side(&mut app).0, Some(HOME));
    assert_eq!(here(&mut app), screen("6"));

    // The same with the mouse.
    let click = |app: &mut TestApp, id: &'static str, keys: Modifiers| {
        app.window(|window, cx| window.click_with_modifiers(id, keys, cx));
        app.settle();
    };
    click(&mut app, "tree-row-1", Modifiers::alt());
    assert_eq!(side(&mut app).0, Some(1));
    let waiting = side(&mut app).1;
    let secondary = app.cx.read(Modifiers::secondary_key);
    click(&mut app, "tree-row-2", secondary);
    assert_eq!((side(&mut app), tabs(&mut app)), ((Some(1), waiting), 2));
    click(&mut app, "tree-row-1", secondary);
    assert_eq!(tabs(&mut app), 3);
    app.window(|window, cx| window.right_click("tree-row-overview", cx));
    app.settle();
    crate::board::tests::click_in_menu(&mut app, "Open behind side panel");
    app.settle();
    assert_eq!(side(&mut app), (Some(1), waiting + 1));
    assert_eq!(here(&mut app), screen("6"));
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut all = small();

    all[6].live = true;
    all[7].limits = Some(Limits {
        view: Who {
            people: vec!["kim".into()],
            groups: Vec::new(),
        },
        edit: Who::default(),
    });
    all.push(Content {
        version: None,
        status: Life::Draft,
        ..content(8, 1, "")
    });
    let mut app = start(cx, &all);
    go(&mut app, screen("6"));
    assert_eq!(
        label(&mut app, 2),
        "Rounding, page, level 2, 1 of 4, closed"
    );
    assert_eq!(label(&mut app, 6), "Exceptions, live doc, level 2, 2 of 4");
    let locked = "Taxes, page, Only some people can see this, level 2, 3 of 4";
    assert_eq!(label(&mut app, 7), locked);
    assert_eq!(label(&mut app, 8), "Untitled, page, draft, level 2, 4 of 4");
    assert!(label(&mut app, 1).ends_with(", level 1, 3 of 63, open"));
}

#[gpui_kit::test]
fn orders(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let first = |app: &mut TestApp| keys(app)[2];
    choose(&mut app, Order::Changed);
    assert_eq!(first(&mut app), Key::Content(259));
    // Something that changes comes first, and the list doesn't jump.
    let changed = Content {
        version: Some(Version {
            number: 2,
            at: at(9_999),
        }),
        ..content(2, 1, "Rounding")
    };
    put(&mut app, &[changed]);
    says(&mut app, WikiEvent::Tree(TEAM));
    assert_eq!(first(&mut app), Key::Content(2));
    choose(&mut app, Order::Title);
    assert_eq!(first(&mut app), Key::Content(4));
    // Another space has its own.
    let there = Screen::Wiki(WikiScreen::Space { space: "8".into() });
    go(&mut app, there);
    assert_eq!(read(&mut app, TreeView::order), Order::Tree);
    app.restart();
    go(&mut app, screen("1"));
    assert_eq!(read(&mut app, TreeView::order), Order::Title);
    choose(&mut app, Order::Visits);
    // The open page is one of them, also before that is stored.
    assert_eq!(keys(&mut app)[2..], [Key::Content(1)]);
    wiki(&mut app, |store| {
        store.visit(6, at(1)).unwrap();
        store.visit(7, at(2)).unwrap();
    });
    choose(&mut app, Order::Visits);
    assert_eq!(keys(&mut app)[2..], [1, 7, 6].map(Key::Content));
    // Opening one that is there doesn't move it, and a new one comes first.
    go(&mut app, screen("6"));
    assert_eq!(keys(&mut app)[2..], [1, 7, 6].map(Key::Content));
    go(&mut app, screen("2"));
    assert_eq!(keys(&mut app)[2..], [2, 1, 7, 6].map(Key::Content));
}

#[gpui_kit::test]
fn search_by_title(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    app.click("search-tree");
    type_text(&mut app, "swed");
    let found: Vec<Key> = keys(&mut app);
    assert_eq!(found, [1, 2, 3, 4, 5].map(Key::Content));
    assert_eq!(read(&mut app, TreeView::heard), "1 found");
    // Down goes to what was found, not to what is above it.
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(5)));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("5"));
    assert_eq!(keys(&mut app), found, "the search stays");

    // What is only there because of something below it says so, and nothing pretends to fold.
    let above = label(&mut app, 4);
    assert!(above.contains(", not a match"), "{above}");
    assert!(!is_on_screen(&mut app, "fold-4"));

    app.click("search-tree");
    press(&mut app, "secondary-a");
    type_text(&mut app, "nowhere");
    assert!(has_label(
        &mut app,
        "No title in this space has these words."
    ));
    press(&mut app, "secondary-a");
    type_text(&mut app, "*a");
    assert!(has_label(&mut app, "Put a letter before * or ?"));
    press(&mut app, "escape");
    assert!(keys(&mut app).contains(&Key::Blog));
    assert!(
        is_on_screen(&mut app, "tree-row-5"),
        "the open page is in view"
    );
}

#[gpui_kit::test]
fn card(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let is_there = |app: &mut TestApp| is_on_screen(app, "content-card");
    let point = |app: &mut TestApp, id: &'static str| {
        app.window(|window, cx| window.hover(id, cx));
        app.settle();
    };
    point(&mut app, "tree-row-1");
    app.wait(Duration::from_millis(400));
    assert!(!is_there(&mut app));
    app.wait(Duration::from_millis(200));
    let label = app.window(|window, _| window.find("content-card").label().unwrap().to_string());
    assert!(label.starts_with("Quotes, Page, Updated "), "{label}");
    assert!(label.ends_with(" by Kim, Owned by Sam"), "{label}");
    // It doesn't come back with the sidebar.
    press(&mut app, "[");
    press(&mut app, "[");
    assert!(!is_there(&mut app));
    // It goes with its page, also with the pointer on the card.
    point(&mut app, "side-jira");
    point(&mut app, "tree-row-202");
    app.wait(Duration::from_secs(1));
    point(&mut app, "content-card");
    app.wait(Duration::from_secs(1));
    assert!(is_there(&mut app));
    wiki(&mut app, |store| store.remove(&[202]).unwrap());
    says(&mut app, WikiEvent::Tree(TEAM));
    assert!(!is_there(&mut app));
    point(&mut app, "side-jira");
    point(&mut app, "tree-row-1");
    app.wait(Duration::from_secs(1));
    // It goes when the pointer does, and with a key.
    point(&mut app, "side-jira");
    app.wait(Duration::from_secs(1));
    assert!(!is_there(&mut app));

    let settings = |app: &mut TestApp| {
        with(app, |shell, window, cx| shell.open_settings(window, cx));
        app.wait(Duration::from_secs(1));
    };
    settings(&mut app);
    app.click("content-cards");
    assert!(!read(&mut app, TreeView::has_cards));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    point(&mut app, "tree-row-1");
    app.wait(Duration::from_secs(1));
    assert!(!is_there(&mut app));
}

/// The first copy comes in while someone looks.
#[gpui_kit::test]
fn first_copy(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    let text = "Your spaces show up here when Jirst has copied them.";
    assert!(has_label(&mut app, text));
    wiki(&mut app, |store| {
        store.put_spaces(&[space(8, "Another", None)]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    assert!(has_label(&mut app, "Jirst is still copying Confluence."));
    let page = Content {
        space: 8,
        parent: None,
        ..content(1, 0, "One")
    };
    put(&mut app, &[page]);
    says(&mut app, WikiEvent::Tree(8));
    assert!(is_on_screen(&mut app, "tree-row-1"));
    assert!(has_label(&mut app, "Still copying. More can come."));
    // The space goes: this person can't see it any more.
    wiki(&mut app, |store| {
        store.put_spaces(&[space(TEAM, "Team", None)]).unwrap();
        store.remove(&[1]).unwrap();
        store.remove_spaces(&[8]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(read(&mut app, TreeView::space), Some(TEAM));
    // Without a Confluence there is nothing to draw, and nothing breaks.
    has_confluence(&mut app, false);
    says(&mut app, WikiEvent::Tree(TEAM));
}

#[gpui_kit::test]
fn from_the_palette(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let run = |app: &mut TestApp, name: &str| {
        press(app, "secondary-k");
        type_text(app, name);
        press(app, "enter");
        app.wait(Duration::from_secs(1));
    };
    run(&mut app, "Order content by: Title, A to Z");
    assert_eq!(read(&mut app, TreeView::order), Order::Title);
    // It brings the sidebar back.
    press(&mut app, "[");
    assert!(!is_on_screen(&mut app, "content-tree"));
    run(&mut app, "Search by title in this space");
    type_text(&mut app, "swed");
    assert_eq!(keys(&mut app), [Key::Content(5)]);
}

/// The tree isn't there on the side of Jira, and the keyboard still does something.
#[gpui_kit::test]
fn leaves_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    focus(&mut app);
    press(&mut app, "secondary-alt-j");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    press(&mut app, "down");
    assert!(with(&mut app, |shell, window, cx| {
        shell
            .board_area()
            .read(cx)
            .focus
            .contains_focused(window, cx)
    }));
    press(&mut app, "secondary-alt-j");
    focus(&mut app);
    press(&mut app, "[");
    let toggle = app.window(|window, _| window.find("toggle-sidebar").focused());
    assert_eq!(toggle, Some(true));
    // The same from a button above the rows.
    press(&mut app, "[");
    focus(&mut app);
    press(&mut app, "shift-tab");
    press(&mut app, "[");
    let toggle = app.window(|window, _| window.find("toggle-sidebar").focused());
    assert_eq!(toggle, Some(true));
}

/// What can't be read isn't the same as nothing.
#[gpui_kit::test]
fn unreadable(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shell = app.shell();
    let path = app.cx.read(|cx| shell.read(cx).session().wiki_path());
    std::fs::write(&path, [7; 8192]).unwrap();
    app.click("side-confluence");
    assert!(is_on_screen(&mut app, "read-tree-again"));
    // It is there again after a new copy.
    std::fs::remove_file(&path).unwrap();
    wiki(&mut app, |store| {
        store.put_spaces(&[space(TEAM, "Team", None)]).unwrap();
        store.put_content(&[content(1, 0, "One")]).unwrap();
    });
    app.click("read-tree-again");
    assert!(is_on_screen(&mut app, "tree-row-1"));
}

/// A blog post has no row, and "Blog" is where it is.
#[gpui_kit::test]
fn blog_post(cx: &mut TestAppContext) {
    let post = Content {
        kind: Kind::Blog,
        parent: None,
        ..content(9, 0, "News")
    };
    let mut app = start(cx, &[content(1, 0, "One"), post]);
    go(&mut app, screen("9"));
    let selected = app.window(|window, _| window.find("tree-row-blog").selected());
    assert_eq!(selected, Some(true));
    assert!(!keys(&mut app).contains(&Key::Content(9)));
}

/// Whether the button in the head says that the space has a star, and the copy too.
fn has_star(app: &mut TestApp) -> (bool, bool) {
    app.settle();
    let label = app.window(|window, _| window.find("star-space").label().unwrap().to_string());
    assert!(label.ends_with(": Team"), "{label}");
    let copy = wiki(app, |store| store.space(TEAM).unwrap().unwrap().starred);
    (label.starts_with("Remove star"), copy.unwrap())
}

#[gpui_kit::test]
fn star_of_the_space(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    assert_eq!(has_star(&mut app), (true, true));
    app.click("star-space");
    assert_eq!(has_star(&mut app), (false, false));
    let waits = wiki(&mut app, |store| store.edits().unwrap());
    assert_eq!((waits.len(), &*waits[0].step), (1, "star space"));

    // Quickly, so the last click counts.
    let tree = tree(&mut app);
    app.window(|_, cx| {
        for _ in 0..3 {
            tree.update(cx, |tree, cx| tree.press_star(cx));
        }
    });
    assert_eq!(has_star(&mut app), (true, true));
    assert!(wiki(&mut app, |store| store.edits().unwrap()).is_empty());

    // The copy has another one, and sync only says that something about the space changed.
    wiki(&mut app, |store| {
        let mut team = store.space(TEAM).unwrap().unwrap();
        team.starred = Some(false);
        store.put_spaces(&[team]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![TEAM]));
    assert_eq!(has_star(&mut app), (false, false));

    // From the palette.
    let commands = with(&mut app, |shell, _, cx| commands(shell, cx));
    let star = commands.iter().find(|it| it.name == "Star this space");
    let run = star.unwrap().run;
    with(&mut app, run);
    assert_eq!(has_star(&mut app), (true, true));
}

/// Sync hears that there is something to send, or it would wait for the next start.
#[gpui_kit::test]
fn star_goes_out(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let heard = seen.clone();
    let wiki = WikiSync::stand_in(move |commands| {
        commands
            .iter()
            .for_each(|it| heard.lock().unwrap().push(it));
    });
    let jira = SyncHandle::stand_in(
        |commands| {
            while commands.recv().is_ok_and(|it| it != Command::Stop) {}
        },
    );
    with(&mut app, |shell, _, _| {
        shell.sync = Some(jira.and_wiki(wiki))
    });
    app.click("star-space");
    app.settle();
    // It arrives on another thread.
    let start = Instant::now();
    let is_there = || seen.lock().unwrap().contains(&WikiCommand::Send);
    while !is_there() && start.elapsed().as_secs() < 10 {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(is_there());
}

#[gpui_kit::test]
fn star_that_cannot_be_saved(cx: &mut TestAppContext) {
    let mut app = start(cx, &small());
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    app.click("star-space");
    assert_eq!(has_star(&mut app), (true, true), "as it was");
    assert!(has_label(
        &mut app,
        "Jirst couldn't save the star. Try again."
    ));
}
