use gpui_kit::{
    Entity, Modifiers, MouseButton, TestAppContext, point, px, size,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{edits::is_new, model::RefKind, store::Draft, sync::SyncEvent};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        DONE, TO_DO, area, changed, click_in_menu, click_label, is_on_screen, item, news,
        open_board, press, settings, start, store, type_text,
    },
    testing::TestApp,
};

fn app(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=6).map(|id| item(id, TO_DO, json!({"summary": format!("Number {id}")})));
    start(cx, settings("10"), items.collect())
}

fn with<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
) -> R {
    let shell = app.shell();
    let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
    app.settle();
    done
}

/// The titles, with a star at the one in front.
pub(crate) fn tabs(app: &mut TestApp) -> Vec<String> {
    with(app, |shell, _, cx| {
        let front = shell.screens.window.front;
        let all = shell.shown_tabs(cx).into_iter().enumerate();
        let name = |(at, tab): (usize, ShownTab)| {
            let key = tab.key.map_or(tab.name.to_string(), |it| it.to_string());
            if at == front { format!("*{key}") } else { key }
        };
        all.map(name).collect()
    })
}

pub(crate) fn opened(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| shell.panel.read(cx).item())
}

fn click_with(app: &mut TestApp, id: &str, keys: Modifiers) {
    let id = id.to_string();
    app.window(|window, cx| window.click_with_modifiers(SharedString::from(id), keys, cx));
    app.settle();
}

pub(crate) fn ctrl(app: &mut TestApp, id: &str) {
    let keys = app.cx.update(|cx| Modifiers::secondary_key(cx));
    click_with(app, id, keys);
}

/// The id of a tab on the screen, by its place.
fn tab(app: &mut TestApp, at: usize) -> String {
    let id = with(app, |shell, _, _| shell.screens.window.all[at].id);
    format!("window-tab-{id}")
}

fn cross(app: &mut TestApp, at: usize) -> String {
    tab(app, at).replace("window-", "close-")
}

fn place(app: &mut TestApp, id: &str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = SharedString::from(id.to_string());
    app.window(|window, _| window.find(id).bounds())
}

#[gpui_kit::test]
fn from_a_board_to_its_work_items_and_back(cx: &mut TestAppContext) {
    let mut app = app(cx);
    assert!(!is_on_screen(&mut app, "tab-strip"));
    let board = place(&mut app, "board");
    for card in ["card-AB-1", "card-AB-2", "card-AB-3"] {
        ctrl(&mut app, card);
    }
    // They wait behind the board, in the order of the clicks, and nothing moved.
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-1", "AB-2", "AB-3"]);
    assert_eq!(place(&mut app, "board"), board);
    assert_eq!(opened(&mut app), None);
    // A click without a key is still the panel.
    app.click("card-AB-5");
    assert_eq!(opened(&mut app), Some(5));

    press(&mut app, "ctrl-tab");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-1", "AB-2", "AB-3"]);
    assert_eq!(opened(&mut app), Some(1));
    // It has the whole width, and Escape doesn't close it.
    assert!(!is_on_screen(&mut app, "board"));
    press(&mut app, "escape");
    assert_eq!(opened(&mut app), Some(1));
    // The keys for cards don't do anything to the one behind it.
    press(&mut app, "j");
    assert_eq!(opened(&mut app), Some(1));
    // After the last one comes the board, as it was.
    app.click("close-panel");
    press(&mut app, "secondary-w");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-3"]);
    press(&mut app, "secondary-w");
    assert_eq!(tabs(&mut app), ["*Alpha board"]);
    assert_eq!(opened(&mut app), Some(5));
    assert!(is_on_screen(&mut app, "board") && !is_on_screen(&mut app, "tab-strip"));
    // The last tab stays.
    press(&mut app, "secondary-w");
    assert_eq!(tabs(&mut app), ["*Alpha board"]);

    for wanted in ["AB-3", "AB-2", "AB-1"] {
        press(&mut app, "secondary-shift-t");
        assert!(tabs(&mut app).contains(&format!("*{wanted}")));
    }
}

#[gpui_kit::test]
fn what_is_open_already_isnt_opened_twice(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    ctrl(&mut app, "card-AB-1");
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-1", "AB-2"]);
    // With Shift too, it goes there.
    let keys = app.cx.update(|cx| Modifiers::secondary_key(cx));
    click_with(&mut app, "card-AB-2", keys | Modifiers::shift());
    assert_eq!(tabs(&mut app), ["Alpha board", "AB-1", "*AB-2"]);
    press(&mut app, "secondary-1");
    // A board in the sidebar goes in a tab the same way.
    ctrl(&mut app, "board-spaces-20");
    ctrl(&mut app, "board-spaces-10");
    let all = ["*Alpha board", "AB-1", "AB-2", "Beta board"];
    assert_eq!(tabs(&mut app), all);
    press(&mut app, "secondary-9");
    assert_eq!(tabs(&mut app)[3], "*Beta board");
    // The middle button does what Ctrl does.
    press(&mut app, "secondary-1");
    let card = place(&mut app, "card-AB-4").center();
    app.window(|window, cx| {
        window.pointer_down(card, MouseButton::Middle, cx);
        window.pointer_up(card, MouseButton::Middle, cx);
    });
    app.settle();
    assert!(
        tabs(&mut app).contains(&"AB-4".into()),
        "{:?}",
        tabs(&mut app)
    );
    let strip = tab(&mut app, 1);
    let at = place(&mut app, &strip).center();
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Middle, cx);
        window.pointer_up(at, MouseButton::Middle, cx);
    });
    app.settle();
    assert!(!tabs(&mut app).contains(&"AB-1".into()));
}

#[gpui_kit::test]
fn a_half_written_comment_stays(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    press(&mut app, "secondary-2");
    press(&mut app, "m");
    type_text(&mut app, "Half of");
    press(&mut app, "secondary-3");
    let dots = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let all = shell.shown_tabs(cx).into_iter();
            all.map(|it| it.has_draft).collect::<Vec<_>>()
        })
    };
    assert_eq!(dots(&mut app), [false, true, false]);
    // It goes on where it was, with the keyboard.
    press(&mut app, "secondary-2");
    type_text(&mut app, " it");
    let text = |app: &mut TestApp| {
        store(app, |store| {
            let draft = store.draft(1, "comment").unwrap();
            let Some(Draft::Document(text)) = draft else {
                panic!("not rich text")
            };
            text.to_string()
        })
    };
    press(&mut app, "secondary-1");
    assert!(text(&mut app).contains("Half of it"), "{}", text(&mut app));
    // Closing the tab keeps it, and so does the next start.
    press(&mut app, "secondary-2");
    let at = cross(&mut app, 1);
    app.click(at);
    app.restart();
    assert!(text(&mut app).contains("Half of it"));
}

#[gpui_kit::test]
fn each_tab_has_its_own_way_back(cx: &mut TestAppContext) {
    let mut app = app(cx);
    press(&mut app, "4");
    ctrl(&mut app, "board-spaces-20");
    press(&mut app, "secondary-2");
    // This one starts here.
    press(&mut app, "alt-left");
    let names = |app: &mut TestApp| tabs(app);
    assert_eq!(names(&mut app), ["Summary: Alpha board", "*Beta board"]);
    press(&mut app, "secondary-1");
    press(&mut app, "alt-left");
    assert_eq!(names(&mut app), ["*Alpha board", "Beta board"]);

    // From a work item someone can go on in the same tab, and back to it.
    ctrl(&mut app, "card-AB-1");
    press(&mut app, "secondary-3");
    app.click("board-spaces-20");
    assert_eq!(
        names(&mut app),
        ["Alpha board", "Beta board", "*Beta board"]
    );
    press(&mut app, "alt-left");
    assert_eq!(names(&mut app), ["Alpha board", "Beta board", "*AB-1"]);
    assert!(!is_on_screen(&mut app, "board"));
}

#[gpui_kit::test]
fn the_next_start_has_the_same_tabs(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    ctrl(&mut app, "board-spaces-20");
    press(&mut app, "secondary-3");
    let all = ["Alpha board", "AB-1", "*AB-2", "Beta board"];
    assert_eq!(tabs(&mut app), all);
    app.restart();
    assert_eq!(tabs(&mut app), all);
    assert_eq!(opened(&mut app), Some(2));
    press(&mut app, "secondary-2");
    assert_eq!(opened(&mut app), Some(1));
    // One that is gone by then doesn't come back.
    app.restart();
    assert_eq!(tabs(&mut app)[1], "*AB-1");
    store(&mut app, |store| store.remove_work_items(&[2]).unwrap());
    app.restart();
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-1", "Beta board"]);
}

#[gpui_kit::test]
fn closing_one_after_the_other(cx: &mut TestAppContext) {
    let mut app = app(cx);
    // As narrow as it gets, so the tabs are of different widths.
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(640.)));
    for id in 1..=6 {
        with(&mut app, |shell, window, cx| {
            shell.open_item_tab(id, None, InTab::Behind, window, cx);
        });
    }
    let first = cross(&mut app, 1);
    let at = place(&mut app, &first).center();
    for left in (2..=6).rev() {
        app.window(|window, cx| {
            window.pointer_move(at, None, cx);
        });
        app.window(|window, cx| {
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        app.settle();
        // The next cross is under the pointer.
        assert_eq!(tabs(&mut app).len(), left);
        assert_eq!(tabs(&mut app)[0], "*Alpha board");
    }
}

#[gpui_kit::test]
fn a_tab_goes_to_another_place(cx: &mut TestAppContext) {
    let mut app = app(cx);
    for card in ["card-AB-1", "card-AB-2", "card-AB-3"] {
        ctrl(&mut app, card);
    }
    let (from, to) = (tab(&mut app, 1), tab(&mut app, 3));
    let (from, to) = (place(&mut app, &from), place(&mut app, &to));
    let held = Some(MouseButton::Left);
    let drag = |app: &mut TestApp, end: bool| {
        app.window(|window, cx| {
            window.pointer_down(from.center(), MouseButton::Left, cx);
            window.pointer_move(from.center() + point(px(10.), px(0.)), held, cx);
            window.pointer_move(to.center(), held, cx);
        });
        app.settle();
        app.window(|window, cx| window.pointer_move(to.center(), held, cx));
        app.settle();
        if end {
            app.window(|window, cx| window.pointer_up(to.center(), MouseButton::Left, cx));
            app.settle();
        }
    };
    drag(&mut app, true);
    assert_eq!(tabs(&mut app), ["Alpha board", "AB-2", "AB-3", "*AB-1"]);
    app.restart();
    assert_eq!(tabs(&mut app), ["Alpha board", "AB-2", "AB-3", "*AB-1"]);
    // Escape puts it back.
    drag(&mut app, false);
    assert_eq!(tabs(&mut app), ["Alpha board", "AB-3", "AB-1", "*AB-2"]);
    press(&mut app, "escape");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-2", "AB-3", "AB-1"]);
}

#[gpui_kit::test]
fn every_place_for_the_tabs(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    let put = |app: &mut TestApp, to| with(app, |shell, _, cx| shell.put_tabs(to, cx));
    let top = |app: &mut TestApp| f32::from(place(app, "tab-strip").top());
    assert!(top(&mut app) < 34.);
    put(&mut app, TabPlace::NameRow);
    assert!((34. ..82.).contains(&top(&mut app)));
    // The tab says the name of the board already.
    assert!(!is_on_screen(&mut app, "board-title"));
    press(&mut app, "secondary-2");
    assert!((34. ..82.).contains(&top(&mut app)));
    put(&mut app, TabPlace::OwnRow);
    assert!((34. ..72.).contains(&top(&mut app)));
    put(&mut app, TabPlace::Sidebar);
    let strip = place(&mut app, "tab-strip");
    assert!(strip.left() < px(20.) && strip.top() > px(300.));
    // Without a sidebar they are in the title bar.
    with(&mut app, |shell, window, cx| {
        shell.toggle_sidebar(window, cx)
    });
    assert!(top(&mut app) < 34.);
    with(&mut app, |shell, window, cx| {
        shell.toggle_sidebar(window, cx)
    });

    app.restart();
    assert!(place(&mut app, "tab-strip").top() > px(300.));
    with(&mut app, |shell, window, cx| {
        shell.open_settings(window, cx)
    });
    click_label(&mut app, "In the title bar");
    assert!(top(&mut app) < 34.);
}

#[gpui_kit::test]
fn a_new_tab_asks_what_to_open(cx: &mut TestAppContext) {
    let mut app = app(cx);
    press(&mut app, "secondary-t");
    // Nothing opens until someone chooses.
    press(&mut app, "escape");
    assert_eq!(tabs(&mut app), ["*Alpha board"]);
    press(&mut app, "secondary-t");
    type_text(&mut app, "AB-4");
    press(&mut app, "enter");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-4"]);
    // The usual one stays in the tab.
    press(&mut app, "secondary-k");
    type_text(&mut app, "AB-5");
    press(&mut app, "enter");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-5"]);
    // And with Ctrl it opens behind.
    press(&mut app, "secondary-k");
    type_text(&mut app, "Beta board");
    press(&mut app, "secondary-enter");
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-5", "Beta board"]);
}

#[gpui_kit::test]
fn the_menu_and_the_panel(cx: &mut TestAppContext) {
    let mut app = app(cx);
    app.click("card-AB-1");
    app.click("item-menu");
    click_in_menu(&mut app, "Open in a tab");
    // It is the same one, so the board has the room again.
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-1"]);
    press(&mut app, "secondary-1");
    assert_eq!(opened(&mut app), None);
    for card in ["card-AB-2", "card-AB-3", "card-AB-4"] {
        ctrl(&mut app, card);
    }
    let menu = |app: &mut TestApp, at: usize, line: &str| {
        let id = SharedString::from(tab(app, at));
        app.window(|window, cx| window.right_click(id, cx));
        app.settle();
        click_in_menu(app, line);
    };
    menu(&mut app, 2, "Close tabs after this one");
    assert_eq!(tabs(&mut app), ["Alpha board", "AB-1", "*AB-2"]);
    menu(&mut app, 0, "Close other tabs");
    assert_eq!(tabs(&mut app), ["*Alpha board"]);
}

#[gpui_kit::test]
fn ids_that_change_and_work_that_goes(cx: &mut TestAppContext) {
    let mut app = app(cx);
    // One that was just made has no key of Jira yet.
    let new = store(&mut app, |store| {
        let mut one = item(7, TO_DO, json!({"summary": "Seven"}));
        one.id = jirst_core::edits::new_id();
        store.save_work_items(std::slice::from_ref(&one)).unwrap();
        one.id
    });
    assert!(is_new(new));
    news(&mut app, changed(&[new]));
    with(&mut app, |shell, window, cx| {
        shell.open_item_tab(new, None, InTab::Behind, window, cx);
    });
    assert_eq!(tabs(&mut app).len(), 2);
    // Then Jira gave it one, and the next start only knows that.
    store(&mut app, |store| {
        store.remove_work_items(&[new]).unwrap();
        let one = item(7, TO_DO, json!({"summary": "Seven"}));
        store.save_work_items(&[one]).unwrap();
    });
    let key = "AB-7".to_string();
    app.sync_says(SyncEvent::Created {
        was: new,
        id: 7,
        key,
    });
    news(&mut app, changed(&[7]));
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-7"]);
    app.restart();
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-7"]);
    press(&mut app, "secondary-2");
    assert_eq!(opened(&mut app), Some(7));
    press(&mut app, "secondary-w");

    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    with(&mut app, |shell, _, _| shell.forget_item_tabs(|id| id == 1));
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-2"]);
    // Someone deleted it in Jira.
    store(&mut app, |store| store.remove_work_items(&[2]).unwrap());
    news(&mut app, changed(&[2]));
    press(&mut app, "secondary-2");
    assert_eq!(opened(&mut app), None);
    assert!(is_on_screen(&mut app, "board"));
}

#[gpui_kit::test]
fn many_tabs(cx: &mut TestAppContext) {
    let items = (1..=40).map(|id| item(id, DONE, json!({"summary": format!("Number {id}")})));
    let mut app = start(cx, settings("10"), items.collect());
    for id in 1..=30 {
        with(&mut app, |shell, window, cx| {
            shell.open_item_tab(id, None, InTab::Behind, window, cx);
        });
    }
    // The new one and the list stay in view, and so does the one in front.
    let strip = place(&mut app, "tab-strip");
    for id in ["new-tab", "all-tabs"] {
        assert!(place(&mut app, id).right() <= strip.right() + px(1.));
    }
    press(&mut app, "secondary-9");
    let last = tab(&mut app, 30);
    let (last, all) = (place(&mut app, &last), place(&mut app, "all-tabs"));
    assert!(
        last.right() <= all.left() + px(1.),
        "{last:?} {all:?} {strip:?}"
    );
    // The list starts at the one in front.
    app.click("all-tabs");
    click_in_menu(&mut app, "AB-28 Number 28");
    assert_eq!(opened(&mut app), Some(28));
}

/// The board of a tab keeps what someone did on it, however many others are opened.
#[gpui_kit::test]
fn a_board_in_a_tab_isnt_forgotten(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "board-spaces-20");
    app.click("card-AB-3");
    press(&mut app, "secondary-2");
    let boards: Entity<crate::board::BoardArea> = area(&mut app);
    assert!(app.cx.read(|cx| boards.read(cx).current().is_none()));
    press(&mut app, "secondary-1");
    assert_eq!(app.cx.read(|cx| boards.read(cx).current()), Some(3));
    assert_eq!(opened(&mut app), Some(3));
    open_board(&mut app, "20");
    app.sync_says(SyncEvent::ReferencesChanged);
}

/// Only what a click opens goes in a tab, and not what a key opens after it.
#[gpui_kit::test]
fn a_click_is_over_after_it(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "board-title");
    press(&mut app, "4");
    assert_eq!(tabs(&mut app), ["*Summary: Alpha board"]);
    // Also while Ctrl is still down.
    press(&mut app, "secondary-k");
    type_text(&mut app, "Beta board");
    press(&mut app, "enter");
    assert_eq!(tabs(&mut app), ["*Beta board"]);
}

#[gpui_kit::test]
fn a_tab_that_closes_in_the_hand(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    let held = Some(MouseButton::Left);
    let (from, to) = (tab(&mut app, 2), tab(&mut app, 0));
    let from = place(&mut app, &from).center();
    let to = place(&mut app, &to).center();
    app.window(|window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(from - point(px(10.), px(0.)), held, cx);
        window.pointer_move(to, held, cx);
    });
    app.settle();
    press(&mut app, "secondary-w");
    press(&mut app, "secondary-w");
    press(&mut app, "escape");
    app.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    app.settle();
    assert_eq!(tabs(&mut app).len(), 1);
}

#[gpui_kit::test]
fn a_work_item_outlives_its_board(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    press(&mut app, "secondary-2");
    store(&mut app, |store| {
        let mut boards = store.references(RefKind::Board).unwrap();
        boards.retain(|it| it.id != "10");
        store.replace_references(RefKind::Board, &boards).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    press(&mut app, "secondary-9");
    assert_eq!(opened(&mut app), Some(2));
    app.restart();
    let all = tabs(&mut app);
    assert!(
        all.contains(&"AB-1".into()) && all.contains(&"*AB-2".into()),
        "{all:?}"
    );
    assert_eq!(opened(&mut app), Some(2));
}

#[gpui_kit::test]
fn with_the_middle_button_and_with_enter(cx: &mut TestAppContext) {
    let mut app = app(cx);
    let middle = |app: &mut TestApp, at, keys| {
        app.window(|window, cx| {
            window.change_modifiers(keys, cx);
            window.pointer_down(at, MouseButton::Middle, cx);
            window.pointer_up(at, MouseButton::Middle, cx);
            window.change_modifiers(Modifiers::default(), cx);
        });
        app.settle();
    };
    let at = place(&mut app, "card-AB-4").center();
    middle(&mut app, at, Modifiers::shift());
    assert_eq!(tabs(&mut app), ["Alpha board", "*AB-4"]);
    press(&mut app, "secondary-w");
    // From the keyboard, with a card that is selected.
    app.click("board");
    press(&mut app, "j");
    press(&mut app, "j");
    press(&mut app, "secondary-enter");
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-2"]);
    assert_eq!(opened(&mut app), None);
    // Enter alone is still the panel.
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(2));
    press(&mut app, "escape");
    // A row of the sidebar.
    while !app.window(|window, _| window.find("boards").focused() == Some(true)) {
        press(&mut app, "tab");
    }
    press(&mut app, "home");
    press(&mut app, "secondary-enter");
    assert_eq!(tabs(&mut app), ["*Alpha board", "AB-2", "For you"]);
    press(&mut app, "secondary-3");
    press(&mut app, "secondary-w");
    press(&mut app, "secondary-1");
    // A row of the palette.
    press(&mut app, "secondary-k");
    type_text(&mut app, "AB-5");
    let at = app.window(|window, _| window.find_by_label("AB-5 Number 5").bounds().center());
    middle(&mut app, at, Modifiers::default());
    assert_eq!(tabs(&mut app).len(), 3, "{:?}", tabs(&mut app));
}

fn in_menu(app: &mut TestApp, at: usize, line: &str) {
    let id = SharedString::from(tab(app, at));
    app.window(|window, cx| window.right_click(id, cx));
    app.settle();
    click_in_menu(app, line);
}

#[gpui_kit::test]
fn pinned_tabs_stay_at_the_start(cx: &mut TestAppContext) {
    let mut app = app(cx);
    for card in ["card-AB-1", "card-AB-2", "card-AB-3"] {
        ctrl(&mut app, card);
    }
    in_menu(&mut app, 3, "Pin");
    in_menu(&mut app, 2, "Pin");
    let all = ["AB-3", "AB-1", "*Alpha board", "AB-2"];
    assert_eq!(tabs(&mut app), all);
    // Nothing comes between them: not what opens, and not what someone moves.
    press(&mut app, "secondary-1");
    with(&mut app, |shell, window, cx| {
        shell.open_item_tab(5, None, InTab::Behind, window, cx);
    });
    assert_eq!(tabs(&mut app)[..3], ["*AB-3", "AB-1", "AB-5"]);
    press(&mut app, "ctrl-shift-pagedown");
    press(&mut app, "ctrl-shift-pagedown");
    assert_eq!(tabs(&mut app)[..3], ["AB-1", "*AB-3", "AB-5"]);
    press(&mut app, "secondary-9");
    for _ in 0..5 {
        press(&mut app, "ctrl-shift-pageup");
    }
    let all = ["AB-1", "AB-3", "*AB-2", "AB-5", "Alpha board"];
    assert_eq!(tabs(&mut app), all);
    app.restart();
    assert_eq!(tabs(&mut app), all);
    let first = cross(&mut app, 0);
    assert!(!is_on_screen(&mut app, SharedString::from(first)));
    // It comes back as it was.
    press(&mut app, "secondary-1");
    press(&mut app, "secondary-w");
    press(&mut app, "secondary-shift-t");
    assert_eq!(tabs(&mut app)[..2], ["*AB-1", "AB-3"]);
    in_menu(&mut app, 3, "Close other tabs");
    assert_eq!(tabs(&mut app), ["AB-1", "AB-3", "*AB-5"]);
    in_menu(&mut app, 0, "Unpin");
    assert_eq!(tabs(&mut app), ["AB-3", "AB-1", "*AB-5"]);
    in_menu(&mut app, 2, "Close all tabs");
    assert_eq!(tabs(&mut app), ["*AB-3"]);
}

#[gpui_kit::test]
fn closing_all_of_them(cx: &mut TestAppContext) {
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    ctrl(&mut app, "card-AB-2");
    ctrl(&mut app, "card-AB-3");
    in_menu(&mut app, 2, "Close tabs before this one");
    assert_eq!(tabs(&mut app), ["*AB-2", "AB-3"]);
    in_menu(&mut app, 1, "Close all tabs");
    assert_eq!(tabs(&mut app), ["*For you"]);
    // Each can come back.
    for _ in 0..4 {
        press(&mut app, "secondary-shift-t");
    }
    let all = tabs(&mut app);
    for one in ["AB-1", "AB-2", "AB-3", "Alpha board"] {
        assert!(
            all.iter().any(|it| it.trim_start_matches('*') == one),
            "{all:?}"
        );
    }
}

#[gpui_kit::test]
fn a_tab_twice_and_its_link(cx: &mut TestAppContext) {
    let mut app = app(cx);
    press(&mut app, "4");
    ctrl(&mut app, "board-spaces-20");
    in_menu(&mut app, 0, "Duplicate");
    let summary = "Summary: Alpha board";
    let all = [summary, "*Summary: Alpha board", "Beta board"];
    assert_eq!(tabs(&mut app), all);
    // With the same way back, and each goes its own.
    press(&mut app, "alt-left");
    assert_eq!(tabs(&mut app), [summary, "*Alpha board", "Beta board"]);
    in_menu(&mut app, 2, "Duplicate");
    assert_eq!(tabs(&mut app)[2..], ["Beta board", "*Beta board"]);

    let copied = |app: &mut TestApp| {
        let copied = app.cx.read_from_clipboard();
        copied.and_then(|it| it.text()).unwrap()
    };
    in_menu(&mut app, 2, "Copy link");
    assert!(copied(&mut app).ends_with("/secure/RapidView.jspa?rapidView=20"));
    press(&mut app, "secondary-2");
    ctrl(&mut app, "card-AB-1");
    in_menu(&mut app, 2, "Copy link");
    assert!(copied(&mut app).ends_with("/browse/AB-1"));
    in_menu(&mut app, 2, "Open in browser");
    assert!(app.cx.opened_url().unwrap().ends_with("/browse/AB-1"));
}

#[gpui_kit::test]
fn finding_a_tab(cx: &mut TestAppContext) {
    let mut app = app(cx);
    for card in ["card-AB-1", "card-AB-2", "card-AB-3"] {
        ctrl(&mut app, card);
    }
    // Also right after the start, when nothing else was in front yet.
    press(&mut app, "secondary-3");
    app.restart();
    press(&mut app, "secondary-1");
    press(&mut app, "secondary-shift-a");
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(2));
    press(&mut app, "secondary-4");
    // The one from before comes first, so it goes back and forth.
    press(&mut app, "secondary-shift-a");
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(2));
    press(&mut app, "secondary-shift-a");
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(3));
    press(&mut app, "secondary-shift-a");
    type_text(&mut app, "Number 1");
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(1));
    // A closed one too.
    press(&mut app, "secondary-w");
    press(&mut app, "secondary-shift-a");
    type_text(&mut app, "AB-1");
    press(&mut app, "enter");
    assert_eq!(opened(&mut app), Some(1));
    assert_eq!(tabs(&mut app).len(), 4);
    // The palette has the others for the keyboard.
    press(&mut app, "secondary-k");
    type_text(&mut app, "Pin tab");
    press(&mut app, "enter");
    assert_eq!(tabs(&mut app)[0], "*AB-1");
    press(&mut app, "secondary-k");
    type_text(&mut app, "Close all tabs");
    press(&mut app, "enter");
    assert_eq!(tabs(&mut app), ["*AB-1"]);
}

#[gpui_kit::test]
fn no_tooltip_over_its_menu(cx: &mut TestAppContext) {
    use crate::components::tests::has_tooltip;
    let mut app = app(cx);
    ctrl(&mut app, "card-AB-1");
    let id = SharedString::from(tab(&mut app, 1));
    app.window(|window, cx| window.hover(id.clone(), cx));
    app.settle();
    assert!(has_tooltip(&mut app));
    app.window(|window, cx| window.right_click(id, cx));
    app.settle();
    assert!(!has_tooltip(&mut app));
}
