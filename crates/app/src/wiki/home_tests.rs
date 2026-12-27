//! The start screens, the shortcuts of a space and what the sidebar says about sync.

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    MouseButton, TestAppContext, point, px,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::wiki::{
    Content, Extras, Layer, LayerKind, Life, Text, Version, WikiEvent, edits::Agreed,
};

use super::{
    screens::WikiScreen,
    space_shortcuts::Shortcut,
    tests::{go, here, open, page as screen, with},
    tree_tests::{HOME, TEAM, content, focus, put, says, start, tree, wiki},
};
use crate::{
    board::tests::{click_in_menu, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

fn ago(minutes: i64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::minutes(minutes)
}

fn changed(id: u64, title: &str, by: &str, minutes: i64) -> Content {
    let version = Version {
        number: 2,
        at: ago(minutes),
    };
    Content {
        version: Some(version),
        changed_by: Some(by.into()),
        ..content(id, HOME, title)
    }
}

fn starred(it: Content) -> Content {
    Content {
        extras: Some(Extras {
            starred: true,
            ..Extras::default()
        }),
        ..it
    }
}

fn to(app: &mut TestApp, screen: WikiScreen) {
    go(app, Screen::Wiki(screen));
    app.settle();
}

/// Sync has seen everything once.
fn complete(app: &mut TestApp) {
    wiki(app, |store| {
        for name in ["sync.extras_done", "sync.comments_done"] {
            store.set_setting(name, "yes").unwrap();
        }
    });
    says(app, WikiEvent::ExtrasComplete);
}

fn label(app: &mut TestApp, id: &'static str) -> String {
    app.window(|window, _| window.find(id).label().unwrap().to_string())
}

fn is_focused(app: &mut TestApp, id: &'static str) -> bool {
    app.window(|window, _| window.find(id).focused() == Some(true))
}

fn shortcuts(app: &mut TestApp) -> Vec<String> {
    let find = |app: &mut TestApp, at: usize| {
        app.window(|window, _| {
            let row = window.try_find(("shortcut", at))?;
            Some(row.label()?.to_string())
        })
    };
    (0..10).map_while(|at| find(app, at)).collect()
}

fn add(app: &mut TestApp, all: Vec<Shortcut>) {
    let tree = tree(app);
    app.window(|_, cx| {
        tree.update(cx, |tree, cx| {
            all.into_iter().for_each(|it| _ = tree.add_shortcut(it, cx));
        });
    });
    app.settle();
}

/// Each empty list says what will come, and why it isn't there yet.
#[gpui_kit::test]
fn first_day(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    // Not even a copy.
    assert_eq!(label(&mut app, "nothing"), "Nothing here yet");
    wiki(&mut app, |_| {});
    says(&mut app, WikiEvent::Progress { texts: 0, of: 9 });
    let last = "said-Pick up where you left off";
    let news = "said-What happened";
    assert_eq!(label(&mut app, last), "Jirst is still copying Confluence.");
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    complete(&mut app);
    assert!(label(&mut app, last).starts_with("Pages that you open"));
    assert!(label(&mut app, news).starts_with("Star or watch a space"));
    assert!(is_on_screen(&mut app, "said-Popular this week"));
    to(&mut app, WikiScreen::Starred);
    assert_eq!(label(&mut app, "nothing"), "Nothing has a star yet");
    to(&mut app, WikiScreen::Recent);
    assert_eq!(
        label(&mut app, "nothing"),
        "You haven't opened anything yet"
    );
    to(&mut app, WikiScreen::Drafts);
    assert_eq!(label(&mut app, "nothing"), "You have no drafts");
}

#[gpui_kit::test]
fn worked_on_elsewhere(cx: &mut TestAppContext) {
    let elsewhere = Content {
        contributed: Some(ago(60)),
        ..changed(1, "Quotes", "kim", 5)
    };
    let mut app = start(cx, &[elsewhere, changed(2, "Taxes", "kim", 2)]);
    complete(&mut app);
    let last = label(&mut app, "Pick up where you left off-1");
    assert_eq!(last, "Quotes, Page, You changed this, Team, 1 h ago");
    // The space has a star, and Kim changed this.
    let news = label(&mut app, "What happened-2");
    assert_eq!(news, "Taxes, Page, Kim changed this, Team, 2 min ago");
    to(&mut app, WikiScreen::Recent);
    assert!(is_on_screen(&mut app, "nothing"));
    crate::board::tests::click_label(&mut app, "Worked on");
    assert!(is_on_screen(&mut app, "Worked on-1"));
    assert!(!is_on_screen(&mut app, "Worked on-2"));
    // The tab is the same after a restart.
    app.restart();
    assert!(is_on_screen(&mut app, "Worked on-1"));
}

#[gpui_kit::test]
fn hidden_entry_in_the_palette(cx: &mut TestAppContext) {
    let mut app = start(cx, &[]);
    with(&mut app, |shell, window, cx| {
        shell.customize_sidebar(window, cx);
    });
    let wait = std::time::Duration::from_secs(1);
    app.wait(wait);
    app.click("show-Starred");
    // Without dragging, the order changes with the buttons.
    app.click("down-For you");
    press(&mut app, "escape");
    app.wait(wait);
    assert!(!is_on_screen(&mut app, "row-entry-Starred"));
    let top = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().top())
    };
    assert!(top(&mut app, "row-entry-Recent") < top(&mut app, "row-entry-For you"));
    press(&mut app, "secondary-k");
    type_text(&mut app, "go to starred");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Starred));
    app.restart();
    assert!(!is_on_screen(&mut app, "row-entry-Starred"));
}

/// Its title goes too, also when the pointer keeps the rows in their place.
#[gpui_kit::test]
fn restricted_page_in_recent(cx: &mut TestAppContext) {
    let all = [content(1, HOME, "Salaries"), content(2, HOME, "Lunch")];
    let mut app = start(cx, &all);
    wiki(&mut app, |store| {
        store.visit(1, ago(1)).unwrap();
        store.visit(2, ago(2)).unwrap();
    });
    add(&mut app, vec![Shortcut::Content(1)]);
    to(&mut app, WikiScreen::Recent);
    assert!(has_label(&mut app, "Salaries"));
    app.window(|window, _| window.activate_window());
    app.window(|window, cx| window.hover("Visited-2", cx));
    app.settle();
    // Another screen has it as well.
    to(&mut app, WikiScreen::Home);
    to(&mut app, WikiScreen::Recent);
    wiki(&mut app, |store| store.remove(&[1]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![1]));
    assert!(!is_on_screen(&mut app, "Visited-1"));
    assert!(is_on_screen(&mut app, "Visited-2"));
    assert_eq!(shortcuts(&mut app), ["A page that you can't open any more"]);
    to(&mut app, WikiScreen::Home);
    assert!(!is_on_screen(&mut app, "Pick up where you left off-1"));
}

/// What someone opens and what sync brings doesn't move the row under the pointer.
#[gpui_kit::test]
fn rows_wait_for_the_pointer(cx: &mut TestAppContext) {
    let all = [content(1, HOME, "Quotes"), content(2, HOME, "Taxes")];
    let mut app = start(cx, &all);
    wiki(&mut app, |store| store.visit(1, ago(5)).unwrap());
    to(&mut app, WikiScreen::Recent);
    app.window(|window, _| window.activate_window());
    app.settle();
    app.window(|window, cx| window.hover("Visited-1", cx));
    app.settle();
    wiki(&mut app, |store| store.visit(2, ago(1)).unwrap());
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert!(!is_on_screen(&mut app, "Visited-2"));
    app.click("show-new");
    assert!(is_on_screen(&mut app, "Visited-2"));
}

#[gpui_kit::test]
fn stars(cx: &mut TestAppContext) {
    let all = [
        starred(content(1, HOME, "Quotes")),
        starred(content(2, HOME, "Taxes")),
    ];
    let mut app = start(cx, &all);
    complete(&mut app);
    to(&mut app, WikiScreen::Starred);
    let has_star = |app: &mut TestApp, id: u64| {
        let content = wiki(app, |store| store.content(id).unwrap().unwrap());
        content.extras.unwrap().starred
    };
    assert!(is_on_screen(&mut app, "space-7"));
    app.click("star-1");
    assert!(!has_star(&mut app, 1));
    // It stays, so a second press gives the star back.
    assert!(has_label(&mut app, "Star this page: Quotes"));
    app.click("star-1");
    assert!(has_star(&mut app, 1));
    // Quickly, so the last press counts.
    let page = with(&mut app, |shell, _, _| shell.home_page().unwrap());
    app.window(|_, cx| {
        for on in [false, true, false, true, false] {
            page.update(cx, |page, cx| page.star_content(2, on, cx));
        }
    });
    app.settle();
    assert!(!has_star(&mut app, 2));
    assert_eq!(label(&mut app, "star-space"), "Remove star: Team");
    app.click("star-space-7");
    app.settle();
    assert_eq!(
        label(&mut app, "star-space"),
        "Star this space: Team",
        "in the sidebar too"
    );
    to(&mut app, WikiScreen::Home);
    to(&mut app, WikiScreen::Starred);
    assert!(is_on_screen(&mut app, "Pages and other content-1"));
    assert!(!is_on_screen(&mut app, "Pages and other content-2"));
    assert!(!is_on_screen(&mut app, "space-7"));
}

/// What sync says about someone's own star doesn't take the row away from under the pointer or the
/// keyboard. What this person can't see any more goes at once.
#[gpui_kit::test]
fn pressed_stars_stay(cx: &mut TestAppContext) {
    let mut app = start(cx, &[starred(content(1, HOME, "Quotes"))]);
    complete(&mut app);
    wiki(&mut app, |store| {
        let mut other = store.space(8).unwrap().unwrap();
        other.starred = Some(true);
        store.put_spaces(&[other]).unwrap();
    });
    to(&mut app, WikiScreen::Starred);
    let rows = |app: &mut TestApp| {
        ["space-7", "space-8", "part-Pages and other content"].map(|it| is_on_screen(app, it))
    };
    let sent = |app: &mut TestApp| {
        for event in [
            WikiEvent::Spaces,
            WikiEvent::Edits,
            WikiEvent::Changed(vec![1]),
        ] {
            says(app, event);
            app.wait(std::time::Duration::from_secs(2));
        }
    };
    for is_hovered in [true, false] {
        app.window(|window, cx| {
            window.activate_window();
            window.hover(if is_hovered { "star-1" } else { "side-jira" }, cx);
        });
        // By name, so "Another" is the first.
        let ids = ["star-space-8", "star-space-7", "star-1"];
        for (at, id) in ids.into_iter().enumerate() {
            let list = with(&mut app, |shell, _, _| shell.home_page().unwrap());
            app.window(|window, cx| {
                gpui_kit::Focusable::focus_handle(list.read(cx), cx).focus(window, cx);
            });
            press(&mut app, "home");
            (0..at).for_each(|_| press(&mut app, "down"));
            press(&mut app, "tab");
            assert!(is_focused(&mut app, id), "{id}");
            press(&mut app, "enter");
            sent(&mut app);
            assert!(label(&mut app, id).starts_with("Star this"), "{id}");
            assert!(is_focused(&mut app, id), "{id}");
        }
        assert_eq!(rows(&mut app), [true; 3]);
        assert!(!is_on_screen(&mut app, "show-new"));
        for id in ["star-space-7", "star-space-8", "star-1"] {
            app.click(id);
            sent(&mut app);
            assert!(label(&mut app, id).starts_with("Remove star"), "{id}");
        }
    }
    app.click("star-1");
    app.click("star-space-8");
    sent(&mut app);
    wiki(&mut app, |store| {
        store.remove(&[1]).unwrap();
        store.remove_spaces(&[8]).unwrap();
    });
    says(&mut app, WikiEvent::Gone(vec![1]));
    says(&mut app, WikiEvent::Spaces);
    app.wait(std::time::Duration::from_secs(2));
    assert_eq!(rows(&mut app), [true, false, false]);
}

/// A star that was pressed here is no reason to hide what the copy says after that.
#[gpui_kit::test]
fn pressed_star_follows_the_copy(cx: &mut TestAppContext) {
    let all = [
        starred(content(1, HOME, "Quotes")),
        starred(content(2, HOME, "Taxes")),
        starred(content(3, HOME, "Lunch")),
    ];
    let mut app = start(cx, &all);
    complete(&mut app);
    to(&mut app, WikiScreen::Starred);
    let wait = |app: &mut TestApp| app.wait(std::time::Duration::from_secs(3));
    // In the sidebar.
    app.click("star-space-7");
    wait(&mut app);
    app.click("star-space");
    wait(&mut app);
    assert_eq!(label(&mut app, "star-space-7"), "Remove star: Team");
    // On its way to the trash.
    app.click("star-1");
    wait(&mut app);
    wiki(&mut app, |store| {
        let trashed = store.trash(&[1], &Agreed::NotAsked, Utc::now());
        trashed.unwrap().unwrap();
    });
    app.window(|window, cx| window.hover("side-jira", cx));
    says(&mut app, WikiEvent::Edits);
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "star-1"));
    // The filter shows only what has a star, also when no news of sync comes.
    app.click("star-2");
    app.click("filter-by-title");
    type_text(&mut app, "a");
    assert!(!is_on_screen(&mut app, "star-2"));
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "star-2"));
    press(&mut app, "escape");
    // Without a copy nobody knows who may see it.
    app.click("star-3");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "star-3"));
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    says(&mut app, WikiEvent::Edits);
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "star-3"));
    assert!(has_label(&mut app, "Nothing here yet"));
}

/// Also the one whose page went, because its text is only there.
#[gpui_kit::test]
fn drafts(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes"), content(2, HOME, "Taxes")]);
    wiki(&mut app, |store| {
        for (id, title) in [(1, "New quotes"), (2, "New taxes")] {
            let draft = Layer {
                content: id,
                kind: LayerKind::Draft,
                on: None,
                text: Text {
                    title: title.into(),
                    doc: serde_json::json!({"type": "doc", "version": 1, "content": []}),
                    version: None,
                },
                changed: ago(id as i64),
            };
            store.put_layers(id, &[draft]).unwrap();
        }
        store.remove(&[2]).unwrap();
    });
    to(&mut app, WikiScreen::Drafts);
    let first = label(&mut app, "Drafts-1");
    assert!(
        first.starts_with("New quotes, Page, Has changes"),
        "{first}"
    );
    let gone = label(&mut app, "Drafts-2");
    assert!(gone.starts_with("New taxes, Page, Page is gone"), "{gone}");
    app.click("Drafts-1");
    assert_eq!(here(&mut app), screen("1"));
}

#[gpui_kit::test]
fn only_the_keyboard(cx: &mut TestAppContext) {
    let all: Vec<_> = (1..60)
        .map(|id| starred(content(id, HOME, &format!("Page {id:02}"))))
        .collect();
    let mut app = start(cx, &all);
    complete(&mut app);
    to(&mut app, WikiScreen::Starred);
    app.click("filter-by-title");
    type_text(&mut app, "PAGE 1");
    assert!(!is_on_screen(&mut app, "space-7"));
    assert!(is_on_screen(&mut app, "Pages and other content-10"));
    assert!(!is_on_screen(&mut app, "Pages and other content-2"));
    press(&mut app, "down");
    assert!(is_focused(&mut app, "wiki-rows"));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("10"));
    // Back on the row that was opened.
    press(&mut app, "alt-left");
    assert!(is_focused(&mut app, "wiki-rows"));
    press(&mut app, "down");
    press(&mut app, "alt-enter");
    let side = with(&mut app, |shell, _, cx| {
        shell.side_page().map(|it| it.read(cx).id)
    });
    assert_eq!(side, Some(11));
    press(&mut app, "escape");
    press(&mut app, "end");
    press(&mut app, "shift-f10");
    click_in_menu(&mut app, "Copy link");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(copied.unwrap().contains("/wiki/spaces/K7/pages/51/"));
}

/// Rows that were never drawn have a height too, and a row that moved is found again.
#[gpui_kit::test]
fn far_down(cx: &mut TestAppContext) {
    let all: Vec<_> = (1..=300)
        .map(|id| content(id, HOME, &format!("Page {id}")))
        .collect();
    let mut app = start(cx, &all);
    wiki(&mut app, |store| {
        for id in 1..=300 {
            store.visit(id, ago(id as i64)).unwrap();
        }
    });
    to(&mut app, WikiScreen::Recent);
    let list = with(&mut app, |shell, _, _| shell.home_page().unwrap());
    app.window(|window, cx| {
        gpui_kit::Focusable::focus_handle(list.read(cx), cx).focus(window, cx);
    });
    let is_in_view = |app: &mut TestApp, id: &'static str| {
        is_on_screen(app, id)
            && app.window(|window, _| {
                let (list, row) = (window.find("wiki-rows").bounds(), window.find(id).bounds());
                row.top() >= list.top() && row.bottom() <= list.bottom()
            })
    };
    press(&mut app, "end");
    assert!(is_in_view(&mut app, "Visited-300"));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("300"));
    // It is the first one now. The page itself says so once it has a text.
    wiki(&mut app, |store| store.visit(300, ago(0)).unwrap());
    press(&mut app, "alt-left");
    // The list is read at most once per second.
    app.wait(std::time::Duration::from_secs(2));
    assert!(is_in_view(&mut app, "Visited-300"));
    assert!(is_in_view(&mut app, "Visited-1"));
}

/// More than five are behind a button, and the keyboard goes on at the first new one.
#[gpui_kit::test]
fn show_all(cx: &mut TestAppContext) {
    let all: Vec<_> = (1..9)
        .map(|id| changed(id, &format!("Page {id}"), "kim", id as i64))
        .collect();
    let mut app = start(cx, &all);
    complete(&mut app);
    assert!(!is_on_screen(&mut app, "What happened-6"));
    app.click("all-What happened");
    assert!(is_on_screen(&mut app, "What happened-8"));
    let list = with(&mut app, |shell, _, _| shell.home_page().unwrap());
    app.window(|window, cx| {
        gpui_kit::Focusable::focus_handle(list.read(cx), cx).focus(window, cx);
    });
    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("6"));
}

#[gpui_kit::test]
fn shortcut_to_a_page_that_went(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes"), content(2, HOME, "Taxes")]);
    assert!(!is_on_screen(&mut app, "shortcuts"));
    app.window(|window, cx| window.right_click("tree-row-1", cx));
    app.settle();
    click_in_menu(&mut app, "Add to shortcuts");
    app.settle();
    add(&mut app, vec![Shortcut::Space(8), Shortcut::Content(2)]);
    assert_eq!(shortcuts(&mut app), ["Quotes", "Another", "Taxes"]);
    // It follows the title in the copy.
    let renamed = Content {
        version: Some(Version {
            number: 9,
            at: ago(0),
        }),
        ..content(1, HOME, "Prices")
    };
    put(&mut app, &[renamed]);
    says(&mut app, WikiEvent::Changed(vec![1]));
    assert_eq!(shortcuts(&mut app)[0], "Prices");
    let trashed = Content {
        status: Life::Trashed,
        ..content(2, HOME, "Taxes")
    };
    put(&mut app, &[trashed]);
    wiki(&mut app, |store| store.remove(&[1]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![1]));
    let gone = "A page that you can't open any more";
    assert_eq!(shortcuts(&mut app), [gone, "Another", gone]);
    // It stays until someone takes it away, and comes back with its page.
    app.restart();
    assert_eq!(shortcuts(&mut app), [gone, "Another", gone]);
    put(&mut app, &[content(1, HOME, "Quotes")]);
    says(&mut app, WikiEvent::Changed(vec![1]));
    assert_eq!(shortcuts(&mut app)[0], "Quotes");
}

#[gpui_kit::test]
fn keyboard_order(cx: &mut TestAppContext) {
    let all = [
        content(1, HOME, "Quotes"),
        content(2, HOME, "Taxes"),
        content(3, HOME, "Lunch"),
    ];
    let mut app = start(cx, &all);
    add(&mut app, (1..4).map(Shortcut::Content).collect());
    app.click("tree-row-3");
    let tree = tree(&mut app);
    app.window(|window, cx| {
        let list = tree.read(cx).shortcut_focus();
        list.focus(window, cx);
    });
    press(&mut app, "home");
    press(&mut app, "shift-f10");
    click_in_menu(&mut app, "Move down");
    app.settle();
    assert_eq!(shortcuts(&mut app), ["Taxes", "Quotes", "Lunch"]);
    // The keyboard is still on it, and in the list.
    press(&mut app, "enter");
    assert_eq!(here(&mut app), screen("1"));
    app.window(|window, cx| {
        let list = tree.read(cx).shortcut_focus();
        list.focus(window, cx);
    });
    press(&mut app, "delete");
    assert_eq!(shortcuts(&mut app), ["Taxes", "Lunch"]);
    // The message slides in.
    app.wait(std::time::Duration::from_secs(1));
    app.click("undo-shortcut");
    assert_eq!(shortcuts(&mut app), ["Taxes", "Quotes", "Lunch"]);
    app.restart();
    assert_eq!(shortcuts(&mut app), ["Taxes", "Quotes", "Lunch"]);
    // Another space has its own.
    to(&mut app, WikiScreen::Space { space: "8".into() });
    assert!(shortcuts(&mut app).is_empty());
    to(
        &mut app,
        WikiScreen::Space {
            space: TEAM.to_string(),
        },
    );
    assert_eq!(shortcuts(&mut app).len(), 3);
}

#[gpui_kit::test]
fn dragged_shortcut(cx: &mut TestAppContext) {
    let all = [
        content(1, HOME, "Quotes"),
        content(2, HOME, "Taxes"),
        content(3, HOME, "Lunch"),
    ];
    let mut app = start(cx, &all);
    add(&mut app, (1..4).map(Shortcut::Content).collect());
    app.window(|window, cx| window.drag_to(("shortcut", 0usize), ("shortcut", 2usize), cx));
    app.settle();
    assert_eq!(shortcuts(&mut app), ["Taxes", "Lunch", "Quotes"]);
    // Escape puts it back.
    let left = Some(MouseButton::Left);
    let [from, to] = [2usize, 0]
        .map(|at| app.window(|window, _| window.find(("shortcut", at)).bounds().center()));
    app.window(|window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(from - point(px(0.), px(8.)), left, cx);
        window.pointer_move(to, left, cx);
    });
    press(&mut app, "escape");
    app.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    app.settle();
    assert_eq!(shortcuts(&mut app), ["Taxes", "Lunch", "Quotes"]);
}

/// "Undo" gives it back to its own space, whichever one is open.
#[gpui_kit::test]
fn undo_in_another_space(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes")]);
    add(&mut app, vec![Shortcut::Content(1), Shortcut::Space(8)]);
    let tree = tree(&mut app);
    app.window(|window, cx| {
        tree.update(cx, |tree, cx| tree.remove_content_shortcut(1, window, cx));
    });
    app.wait(std::time::Duration::from_secs(1));
    to(&mut app, WikiScreen::Space { space: "8".into() });
    app.click("undo-shortcut");
    assert!(shortcuts(&mut app).is_empty());
    let space = TEAM.to_string();
    to(&mut app, WikiScreen::Space { space });
    assert_eq!(shortcuts(&mut app), ["Quotes", "Another"]);
}

/// Without the settings nothing can be saved, and Jirst doesn't say that it was.
#[gpui_kit::test]
fn shortcut_that_cannot_be_saved(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes"), content(2, HOME, "Taxes")]);
    add(&mut app, vec![Shortcut::Content(1)]);
    app.wait(std::time::Duration::from_secs(10));
    let kept = with(&mut app, |shell, _, _| shell.copy.store.borrow_mut().take());
    add(&mut app, vec![Shortcut::Content(2)]);
    assert_eq!(shortcuts(&mut app), ["Quotes"]);
    let said = "Jirst couldn't save your shortcuts, so nothing changed. Try again.";
    assert!(has_label(&mut app, said));
    with(&mut app, |shell, _, _| {
        *shell.copy.store.borrow_mut() = kept
    });
    add(&mut app, vec![Shortcut::Content(2)]);
    assert_eq!(shortcuts(&mut app), ["Quotes", "Taxes"]);
}

/// A link of this site becomes the page or space itself, and anything else stays an address.
#[gpui_kit::test]
fn typed_shortcut(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes")]);
    let wait = std::time::Duration::from_secs(1);
    for (url, name) in [
        (
            "https://example.atlassian.net/wiki/spaces/K7/pages/1/Old",
            "Mine",
        ),
        ("https://example.atlassian.net/wiki/spaces/k8", ""),
        ("example.com/lunch/", ""),
        ("https://example.com/menu", "Menu"),
        // The same again.
        ("https://example.com/menu", "Menu"),
    ] {
        press(&mut app, "secondary-k");
        type_text(&mut app, "add a shortcut to this");
        press(&mut app, "enter");
        app.wait(wait);
        type_text(&mut app, url);
        press(&mut app, "tab");
        type_text(&mut app, name);
        press(&mut app, "enter");
        app.wait(wait);
    }
    let wanted = ["Quotes", "Another", "example.com/lunch", "Menu"];
    assert_eq!(shortcuts(&mut app), wanted);
    app.window(|window, cx| window.click(("shortcut", 2usize), cx));
    app.settle();
    assert_eq!(app.cx.opened_url().unwrap(), "https://example.com/lunch/");
    // The one of an address can change.
    app.window(|window, cx| window.right_click(("shortcut", 2usize), cx));
    app.settle();
    click_in_menu(&mut app, "Edit shortcut");
    app.wait(wait);
    press(&mut app, "tab");
    type_text(&mut app, "Lunch");
    press(&mut app, "enter");
    app.wait(wait);
    assert_eq!(shortcuts(&mut app)[2], "Lunch");
    // What isn't an address of the web is refused, and the dialog stays.
    focus(&mut app);
    press(&mut app, "secondary-k");
    type_text(&mut app, "add a shortcut to this");
    press(&mut app, "enter");
    app.wait(wait);
    type_text(&mut app, "file://server/share");
    press(&mut app, "enter");
    app.wait(wait);
    assert!(is_on_screen(&mut app, "save-shortcut"));
    assert_eq!(shortcuts(&mut app).len(), 4);
}

/// A damaged list isn't replaced by an empty one.
#[gpui_kit::test]
fn unreadable_shortcuts(cx: &mut TestAppContext) {
    let mut app = start(cx, &[content(1, HOME, "Quotes")]);
    let name = "app.confluence.shortcuts.7";
    crate::board::tests::store(&mut app, |store| store.set_setting(name, "[{").unwrap());
    app.restart();
    add(&mut app, vec![Shortcut::Content(1)]);
    assert!(shortcuts(&mut app).is_empty());
    let stored = crate::board::tests::store(&mut app, |store| store.setting(name).unwrap());
    assert_eq!(stored.as_deref(), Some("[{"));
}

#[gpui_kit::test]
fn problem_in_the_sidebar(cx: &mut TestAppContext) {
    let mut app = start(cx, &[]);
    assert!(!is_on_screen(&mut app, "confluence-problem"));
    says(
        &mut app,
        WikiEvent::Problem(Some("Can't reach Confluence".into())),
    );
    let said = label(&mut app, "confluence-problem");
    assert_eq!(said, "Confluence: Not up to date: Can't reach Confluence");
    assert!(is_on_screen(&mut app, "sync-confluence"));
    app.click("side-jira");
    assert!(!is_on_screen(&mut app, "confluence-problem"));
    app.click("side-confluence");
    assert!(is_on_screen(&mut app, "confluence-problem"));
    says(&mut app, WikiEvent::Problem(None));
    assert!(!is_on_screen(&mut app, "confluence-problem"));
}
