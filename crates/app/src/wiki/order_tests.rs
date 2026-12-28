//! Changing the content tree: other places, other titles, copies, the trash and the archive.

use std::{sync::Arc, time::Duration};

use gpui_kit::{
    MouseButton, Pixels, TestAppContext, point, px,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::{
    edits::is_new,
    wiki::{
        Content, Life, Who, WikiEvent,
        edits::{Agreed, Audience, MakeAs, Only, Sight, Spot, Why, WikiEdit, WikiState},
    },
};

use super::{
    action_tests::Made,
    page_tests::{click_id, settle},
    screens::WikiScreen,
    space,
    tests::{go, here, page as screen, with},
    tree::{Key, Order},
    tree_tests::{
        HOME, TEAM, choose, content, cursor, focus, keys, label, put, read, says, small, start,
        tree, wiki,
    },
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    message::tests::heard,
    screens::Screen,
    testing::TestApp,
};

/// Work in the background goes over another thread and a file.
fn stored(app: &mut TestApp) {
    app.wait(Duration::from_millis(300));
    settle(app);
}

fn open(cx: &mut TestAppContext) -> (TestApp<'_>, Arc<Made>) {
    let mut app = start(cx, &small());
    let made = Arc::new(Made::default());
    let around = made.clone();
    with(&mut app, move |shell, _, _| {
        shell.wiki.around = Some(around);
    });
    // Quotes is open, with Rounding, Exceptions and Taxes.
    go(&mut app, screen("6"));
    stored(&mut app);
    (app, made)
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    stored(app);
    wiki(app, |store| store.edits().unwrap())
}

fn steps(app: &mut TestApp) -> Vec<String> {
    edits(app).into_iter().map(|it| it.step).collect()
}

/// Where each move goes: what moves, the parent and what it goes in front of.
fn moves(app: &mut TestApp) -> Vec<(u64, Option<u64>, Option<u64>)> {
    let all = edits(app).into_iter().filter(|it| it.step == "move");
    let to = |it: WikiEdit| {
        let to = &it.data["to"];
        (it.content, to["parent"].as_u64(), to["before"].as_u64())
    };
    all.map(to).collect()
}

fn place(app: &mut TestApp, id: u64) -> (Option<u64>, Option<u64>) {
    let place = wiki(app, |store| store.place_of(id).unwrap().unwrap());
    (place.parent, place.before)
}

fn ids(app: &mut TestApp) -> Vec<u64> {
    let all = keys(app).into_iter().filter_map(|it| match it {
        Key::Content(id) if id < 200 || is_new(id) => Some(id),
        _ => None,
    });
    all.collect()
}

/// Takes this row and holds it over another one, at a height from 0 to 1.
fn hold(app: &mut TestApp, from: u64, to: &str, height: f32, x: Pixels) {
    let button = MouseButton::Left;
    let from = format!("tree-row-{from}");
    let to = format!("tree-row-{to}");
    app.window(|window, cx| {
        let from = window.find(from).bounds().center();
        window.pointer_down(from, button, cx);
        window.pointer_move(from + point(px(0.), px(6.)), Some(button), cx);
    });
    app.settle();
    over(app, &to, height, x);
}

fn over(app: &mut TestApp, to: &str, height: f32, x: Pixels) {
    let to = to.to_string();
    for _ in 0..2 {
        let to = to.clone();
        app.window(|window, cx| {
            let row = window.find(to).bounds();
            let at = point(row.left() + x, row.top() + row.size.height * height);
            window.pointer_move(at, Some(MouseButton::Left), cx);
        });
        app.settle();
    }
}

fn let_go(app: &mut TestApp) {
    app.window(|window, cx| {
        let at = window.mouse_position();
        window.pointer_up(at, MouseButton::Left, cx);
    });
    stored(app);
}

const FAR: Pixels = px(150.);

#[gpui_kit::test]
fn drop_is_what_the_line_showed(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    assert_eq!(ids(&mut app), [1, 2, 6, 7]);
    hold(&mut app, 7, "2", 0.1, FAR);
    assert!(is_on_screen(&mut app, "drop-line"));
    let_go(&mut app);
    assert!(!is_on_screen(&mut app, "drop-line"));
    assert_eq!(moves(&mut app), [(7, Some(1), Some(2))]);
    assert_eq!(ids(&mut app), [1, 7, 2, 6]);
    assert_eq!(cursor(&mut app), Some(Key::Content(7)));

    // Below an open one is in front of the first in it.
    hold(&mut app, 200, "1", 0.9, FAR);
    let_go(&mut app);
    assert_eq!(place(&mut app, 200), (Some(1), Some(7)));

    // Below the last one of a branch the pointer says out of how much of it.
    hold(&mut app, 2, "6", 0.9, FAR);
    let_go(&mut app);
    assert_eq!(place(&mut app, 2), (Some(1), None));
    hold(&mut app, 2, "2", 0.9, FAR);
    let_go(&mut app);
    hold(&mut app, 7, "2", 0.9, px(4.));
    let_go(&mut app);
    assert_eq!(place(&mut app, 7), (Some(HOME), Some(201)));

    // In the middle it goes into that, and the row has a frame.
    hold(&mut app, 7, "6", 0.5, FAR);
    assert!(!is_on_screen(&mut app, "drop-line"));
    assert!(read(&mut app, |tree| tree.drops_into(Key::Content(6))));
    let_go(&mut app);
    assert_eq!(place(&mut app, 7), (Some(6), None));
}

#[gpui_kit::test]
fn opens_under_the_pointer(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    hold(&mut app, 7, "2", 0.5, FAR);
    assert!(!ids(&mut app).contains(&3));
    app.wait(Duration::from_millis(600));
    settle(&mut app);
    assert!(ids(&mut app).contains(&3));
    // Escape puts it back.
    press(&mut app, "escape");
    let_go(&mut app);
    assert!(edits(&mut app).is_empty());
    assert_eq!(here(&mut app), screen("6"));
}

#[gpui_kit::test]
fn sync_during_a_drag(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    hold(&mut app, 7, "6", 0.1, FAR);
    let above = |id: u64| Content {
        position: Some(0),
        ..content(id, HOME, "Above")
    };
    put(&mut app, &[above(150), above(151)]);
    says(&mut app, WikiEvent::Tree(TEAM));
    settle(&mut app);
    assert!(ids(&mut app).contains(&151));
    assert!(is_on_screen(&mut app, "drop-line"));
    let over = read(&mut app, |tree| tree.drag.as_ref().unwrap().over.unwrap());
    let_go(&mut app);
    assert_eq!(moves(&mut app), [(7, over.parent, over.before)]);

    // What it would go in front of is gone.
    hold(&mut app, 200, "6", 0.1, FAR);
    wiki(&mut app, |store| store.remove(&[6]).unwrap());
    says(&mut app, WikiEvent::Tree(TEAM));
    settle(&mut app);
    let over = read(&mut app, |tree| tree.drag.as_ref().unwrap().over);
    assert!(over.is_none_or(|it| it.before != Some(6)));
    let_go(&mut app);
}

#[gpui_kit::test]
fn drag_ten_selected(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    // From the keyboard, and one more by pointer.
    app.window(|window, cx| window.click("tree-row-200", cx));
    settle(&mut app);
    focus(&mut app);
    for _ in 0..8 {
        press(&mut app, "shift-down");
    }
    assert!(label(&mut app, 205).ends_with(", selected"));
    let marked = |app: &mut TestApp| read(app, |tree| tree.marked.len());
    assert_eq!(marked(&mut app), 9);
    press(&mut app, "down");
    press(&mut app, "ctrl-space");
    assert_eq!(marked(&mut app), 10);
    assert_eq!(cursor(&mut app), Some(Key::Content(209)));

    with(&mut app, |shell, _, cx| {
        let tree = shell.wiki.tree.clone().unwrap();
        tree.update(cx, |tree, cx| tree.scroll_to_top(cx));
    });
    settle(&mut app);
    hold(&mut app, 200, "7", 0.9, FAR);
    assert!(is_on_screen(&mut app, "drop-line"));
    let_go(&mut app);
    let moved = moves(&mut app);
    assert_eq!(moved.len(), 10);
    let children = wiki(&mut app, |store| store.tree(TEAM).unwrap().rows);
    let children = children.iter().filter(|it| it.parent == Some(1));
    let children: Vec<u64> = children.map(|it| it.id).collect();
    let wanted: Vec<u64> = [2, 6, 7].into_iter().chain(200..210).collect();
    assert_eq!(children, wanted);

    // One "Undo" for all of them, in the same order.
    click_id(&mut app, "undo-move");
    stored(&mut app);
    let top = wiki(&mut app, |store| store.tree(TEAM).unwrap().rows);
    let top = top.iter().filter(|it| it.parent == Some(HOME));
    let top: Vec<u64> = top.map(|it| it.id).take(12).collect();
    assert_eq!(top, [vec![1], (200..211).collect()].concat());

    focus(&mut app);
    press(&mut app, "escape");
    assert_eq!(marked(&mut app), 0);
}

#[gpui_kit::test]
fn into_itself(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    for (to, height) in [("1", 0.5), ("2", 0.5), ("6", 0.1)] {
        hold(&mut app, 1, to, height, FAR);
        assert!(!is_on_screen(&mut app, "drop-line"));
        assert!(read(&mut app, |tree| tree
            .drag
            .as_ref()
            .unwrap()
            .over
            .is_none()));
        let_go(&mut app);
    }
    // Nor where it is already.
    hold(&mut app, 6, "2", 0.9, FAR);
    assert!(!is_on_screen(&mut app, "drop-line"));
    let_go(&mut app);
    assert!(edits(&mut app).is_empty());

    // The list of places doesn't have it either.
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![1], window, cx)
    });
    settle(&mut app);
    stored(&mut app);
    assert!(has_label(&mut app, "Page 200, level 2"));
    assert!(!has_label(&mut app, "Rounding, level 3"));
}

#[gpui_kit::test]
fn undo_where_it_was(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    hold(&mut app, 2, "200", 0.5, FAR);
    let_go(&mut app);
    assert_eq!(place(&mut app, 2), (Some(200), None));
    click_id(&mut app, "undo-move");
    stored(&mut app);
    assert_eq!(place(&mut app, 2), (Some(1), Some(6)));
    assert_eq!(ids(&mut app), [1, 2, 6, 7]);
}

#[gpui_kit::test]
fn sorted_by_title(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    choose(&mut app, Order::Title);
    hold(&mut app, 4, "6", 0.1, FAR);
    assert!(read(&mut app, |tree| tree.drag.is_none()));
    let said = with(&mut app, |shell, _, cx| {
        let tree = shell.wiki.tree.clone().unwrap();
        tree.update(cx, |tree, cx| tree.pick_up(Key::Content(6), cx))
    });
    assert_eq!(&*said, "Choose the order Tree to move this");
    let_go(&mut app);
    focus(&mut app);
    press(&mut app, "alt-down");
    assert!(edits(&mut app).is_empty());
    assert!(has_label(&mut app, "Choose the order Tree to move this"));
}

#[gpui_kit::test]
fn with_keys(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    assert_eq!(cursor(&mut app), Some(Key::Content(6)));
    press(&mut app, "alt-up");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 6, 2, 7]);
    // Twice before the first is stored moves it twice.
    press(&mut app, "alt-down");
    press(&mut app, "alt-down");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2, 7, 6]);
    press(&mut app, "alt-down");
    stored(&mut app);
    assert!(has_label(&mut app, "This is the last one"));
    press(&mut app, "alt-right");
    stored(&mut app);
    assert_eq!(place(&mut app, 6), (Some(7), None));
    assert_eq!(
        cursor(&mut app),
        Some(Key::Content(6)),
        "its new row is open"
    );
    press(&mut app, "alt-left");
    stored(&mut app);
    press(&mut app, "alt-left");
    stored(&mut app);
    assert_eq!(place(&mut app, 6), (Some(HOME), Some(200)));
    press(&mut app, "alt-left");
    stored(&mut app);
    assert!(has_label(&mut app, "This is at the top already"));
    // Those keys go back and forward everywhere else.
    assert_eq!(here(&mut app), screen("6"));
}

#[gpui_kit::test]
fn focus_after_delete(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    press(&mut app, "delete");
    stored(&mut app);
    assert_eq!(steps(&mut app), ["trash"]);
    assert_eq!(ids(&mut app), [1, 2, 7]);
    assert_eq!(cursor(&mut app), Some(Key::Content(7)));
    let has_keyboard = |app: &mut TestApp| {
        let tree = tree(app);
        app.window(|window, cx| tree.read(cx).has_keyboard(window, cx))
    };
    assert!(has_keyboard(&mut app));
    assert_ne!(here(&mut app), screen("6"), "the page is gone");
    click_id(&mut app, "undo-delete");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2, 6, 7]);

    // With something below it there is a question.
    focus(&mut app);
    press(&mut app, "home");
    press(&mut app, "down");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "delete");
    settle(&mut app);
    assert!(steps(&mut app).is_empty());
    assert!(has_label(&mut app, "Nobody else gets to see this."));
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(steps(&mut app), ["trash"]);
    assert_eq!(ids(&mut app)[..3], [2, 6, 7], "they moved up");
    assert!(has_keyboard(&mut app));
}

#[gpui_kit::test]
fn renames_in_the_row(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    press(&mut app, "f2");
    settle(&mut app);
    // All of it is selected. The letters don't go to another row.
    type_text(&mut app, "Taxes");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(
        is_on_screen(&mut app, "rename-problem"),
        "that one is taken"
    );
    press(&mut app, "secondary-a");
    type_text(&mut app, "Odd cases");
    assert!(!is_on_screen(&mut app, "rename-problem"));
    press(&mut app, "enter");
    stored(&mut app);
    assert!(!is_on_screen(&mut app, "rename-field"));
    assert_eq!(steps(&mut app), ["rename"]);
    assert!(label(&mut app, 6).starts_with("Odd cases"));
    click_id(&mut app, "undo-rename");
    stored(&mut app);
    assert!(label(&mut app, 6).starts_with("Exceptions"));

    focus(&mut app);
    press(&mut app, "f2");
    settle(&mut app);
    type_text(&mut app, "Something else");
    press(&mut app, "escape");
    stored(&mut app);
    assert!(label(&mut app, 6).starts_with("Exceptions"));
    assert_eq!(cursor(&mut app), Some(Key::Content(6)));
}

#[gpui_kit::test]
fn beside_the_overview(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(content(8, 0, "Hidden"));
    let mut app = start(cx, &all);
    go(&mut app, screen("8"));
    let other = keys(&mut app).iter().position(|it| *it == Key::Other);
    let hidden = keys(&mut app).iter().position(|it| *it == Key::Content(8));
    assert_eq!(hidden, other.map(|it| it + 1));
    // It gets a place again.
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![8], window, cx)
    });
    stored(&mut app);
    type_text(&mut app, "quotes");
    press(&mut app, "enter");
    settle(&mut app);
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(place(&mut app, 8), (Some(1), None));

    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![7], window, cx)
    });
    stored(&mut app);
    press(&mut app, "up");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(has_label(&mut app, "Hide from the tree"));
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(place(&mut app, 7).0, None);
}

/// Page 6 could be seen by Kim only.
fn more_people() -> Audience {
    let only = |people: &str| {
        Only::These(Who {
            people: vec![people.into()],
            groups: Vec::new(),
        })
    };
    Audience {
        content: 6,
        before: Sight {
            space: TEAM,
            only: vec![only("kim")],
        },
        after: Sight {
            space: TEAM,
            only: Vec::new(),
        },
    }
}

#[gpui_kit::test]
fn more_people_would_see_it(cx: &mut TestAppContext) {
    let (mut app, made) = open(cx);
    *made.audience.lock().unwrap() = vec![more_people()];
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![6], window, cx)
    });
    stored(&mut app);
    type_text(&mut app, "page 201");
    press(&mut app, "enter");
    stored(&mut app);
    assert!(has_label(
        &mut app,
        "More people can see this afterwards: Exceptions"
    ));
    click_id(&mut app, "keep-restricted");
    let agreed = |app: &mut TestApp| {
        let last = edits(app).pop().unwrap();
        serde_json::from_value::<Agreed>(last.data["agreed"].clone()).unwrap()
    };
    assert!(agreed(&mut app) == Agreed::Keep(vec![more_people()]));

    // Without a connection it is asked right before it goes, and then there is a message.
    hold(&mut app, 7, "2", 0.1, FAR);
    let_go(&mut app);
    assert!(agreed(&mut app) == Agreed::NotAsked);
}

#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, _, _| shell.wiki.around = None);
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![6], window, cx)
    });
    stored(&mut app);
    type_text(&mut app, "page 201");
    press(&mut app, "enter");
    stored(&mut app);
    assert!(has_label(
        &mut app,
        "Jirst can't see now who can see this, so it looks again before it goes."
    ));
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(place(&mut app, 6), (Some(201), None));
    // The trash is only in Confluence.
    go(&mut app, space::trash(TEAM));
    stored(&mut app);
    assert!(has_label(&mut app, "Jirst can't show the trash"));
}

#[gpui_kit::test]
fn copies(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| shell.open_copy(1, window, cx));
    stored(&mut app);
    // The field has the keyboard, and a title that is there already can't be.
    press(&mut app, "secondary-a");
    type_text(&mut app, "Taxes");
    settle(&mut app);
    press(&mut app, "enter");
    assert!(steps(&mut app).is_empty());
    press(&mut app, "secondary-a");
    type_text(&mut app, "New Quotes");
    settle(&mut app);
    click_id(&mut app, "with-children");
    click_id(&mut app, "with-labels");
    click_id(&mut app, "change-tree");
    let edit = edits(&mut app).remove(0);
    assert_eq!((&*edit.step, edit.content), ("copy", 1));
    let with = &edit.data["with"];
    assert_eq!(with["title"], "New ", "words for all of them");
    assert_eq!(
        (&with["children"], &with["files"]),
        (&true.into(), &true.into())
    );
    assert_eq!(with["labels"], false);
    assert_eq!(edit.data["to"]["parent"], HOME);
}

#[gpui_kit::test]
fn archives(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.ask_archive(vec![2], window, cx)
    });
    stored(&mut app);
    click_label(&mut app, "Also archive the 3 pages below it");
    settle(&mut app);
    click_id(&mut app, "change-tree");
    let edit = edits(&mut app).remove(0);
    assert_eq!(edit.step, "archive");
    assert_eq!(edit.stayed().len(), 4);
    assert_eq!(ids(&mut app), [1, 6, 7]);
    assert!(keys(&mut app).contains(&Key::Archived));
}

#[gpui_kit::test]
fn a_new_draft(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    let spot = Spot {
        make: MakeAs::Page,
        space: TEAM,
        parent: Some(1),
    };
    let now = chrono::Utc::now();
    let id = wiki(&mut app, |store| {
        store.start_draft(&spot, "New", now).unwrap().unwrap()
    });
    says(&mut app, WikiEvent::Tree(TEAM));
    // What Confluence has can't wait below it.
    hold(&mut app, 7, &id.to_string(), 0.5, FAR);
    assert!(read(&mut app, |tree| tree
        .drag
        .as_ref()
        .unwrap()
        .over
        .is_none()));
    let_go(&mut app);
    assert!(edits(&mut app).is_empty());
    // It goes into something, and has no place among the others yet.
    hold(&mut app, id, "7", 0.1, FAR);
    assert!(!is_on_screen(&mut app, "drop-line"));
    let_go(&mut app);
    let parent = wiki(&mut app, |store| store.content(id).unwrap().unwrap().parent);
    assert_eq!(parent, Some(7));
}

fn trashed(id: u64, title: &str) -> Content {
    Content {
        status: Life::Trashed,
        ..content(id, 0, title)
    }
}

#[gpui_kit::test]
fn trash_of_a_space(cx: &mut TestAppContext) {
    let (mut app, made) = open(cx);
    *made.trash.lock().unwrap() = Some(vec![trashed(50, "Old"), trashed(51, "Older")]);
    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![7], window, cx)
    });
    stored(&mut app);
    go(&mut app, space::trash(TEAM));
    stored(&mut app);
    assert_eq!(
        here(&mut app),
        Screen::Wiki(WikiScreen::Trash { space: "7".into() })
    );
    for title in ["Restore Taxes", "Restore Old", "Restore Older"] {
        assert!(has_label(&mut app, title), "{title}");
    }
    click_label(&mut app, "Restore Old");
    stored(&mut app);
    assert!(!has_label(&mut app, "Restore Old"));
    let waits = edits(&mut app).pop().unwrap();
    assert_eq!((&*waits.step, waits.content), ("restore", 50));

    // Another page has its title by now.
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::TitleTaken(None));
        store.stand_in_answer(50, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(has_label(&mut app, "Restore Old"), "it is still there");
    assert!(!is_on_screen(&mut app, "open-refused"), "the line says it");
    click_label(&mut app, "Make a copy with another title…");
    stored(&mut app);
    type_text(&mut app, "Old, again");
    press(&mut app, "enter");
    stored(&mut app);
    let copy = edits(&mut app).pop().unwrap();
    assert!(
        !steps(&mut app).contains(&"restore".into()),
        "it would wait"
    );
    assert_eq!((&*copy.step, copy.content), ("copy", 50));
    assert_eq!(copy.data["with"]["title"], "Old, again");
    assert_eq!(copy.data["to"]["parent"], HOME);

    // For good only after a question.
    click_label(&mut app, "Delete Older for good");
    settle(&mut app);
    assert!(!steps(&mut app).contains(&"purge".into()));
    click_label(&mut app, "Delete for good");
    stored(&mut app);
    assert!(steps(&mut app).contains(&"purge".into()));
    assert!(!has_label(&mut app, "Restore Older"));
}

#[gpui_kit::test]
fn refused_is_back(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    press(&mut app, "alt-up");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 6, 2, 7]);
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(6, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2, 6, 7]);
}

#[gpui_kit::test]
fn hides(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![6], window, cx)
    });
    stored(&mut app);
    type_text(&mut app, "hide");
    press(&mut app, "enter");
    stored(&mut app);
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(moves(&mut app), [(6, None, None)]);
    assert!(keys(&mut app).contains(&Key::Other));
}

#[gpui_kit::test]
fn menu_of_several(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, _, cx| {
        let tree = shell.wiki.tree.clone().unwrap();
        tree.update(cx, |tree, cx| {
            tree.mark(Key::Content(6), cx);
            tree.mark(Key::Content(7), cx);
        });
    });
    app.window(|window, cx| window.right_click("tree-row-7", cx));
    app.settle();
    click_in_menu(&mut app, "Delete 2 items…");
    stored(&mut app);
    // It is more than one, so there is a question.
    click_id(&mut app, "change-tree");
    assert_eq!(steps(&mut app), ["trash", "trash"]);
    assert_eq!(ids(&mut app), [1, 2]);
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.open_move(vec![6], window, cx)
    });
    stored(&mut app);
    type_text(&mut app, "page 201");
    press(&mut app, "enter");
    stored(&mut app);
    for name in [
        "Goes to Team, In Page 201",
        "Change where it goes",
        "Nobody else gets to see this.",
        "Move",
    ] {
        assert!(has_label(&mut app, name), "{name}");
    }
}

/// Moves page 6 into page 201 with the dialog, up to the last Enter.
fn choose_201(app: &mut TestApp) {
    with(app, |shell, window, cx| {
        shell.open_move(vec![6], window, cx)
    });
    stored(app);
    type_text(app, "page 201");
    press(app, "enter");
    settle(app);
}

#[gpui_kit::test]
fn enter_before_the_warning(cx: &mut TestAppContext) {
    let (mut app, made) = open(cx);
    *made.audience.lock().unwrap() = vec![more_people()];
    choose_201(&mut app);
    // Something that says it when it comes, because the keyboard is on the button.
    gpui_kit::VisualTestContext::from_window(app.handle, app.cx)
        .simulate_accessibility_activation();
    let warning = "More people can see this afterwards: Exceptions";
    assert!(heard(&mut app).contains(&warning.into()));
    press(&mut app, "enter");
    assert!(edits(&mut app).is_empty(), "that was too soon");
    stored(&mut app);
    press(&mut app, "enter");
    let edit = edits(&mut app).pop().unwrap();
    let agreed: Agreed = serde_json::from_value(edit.data["agreed"].clone()).unwrap();
    assert!(agreed == Agreed::Open(vec![more_people()]));
}

/// A drag asks right before it goes, so then there is a message.
#[gpui_kit::test]
fn answers_afterwards(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    hold(&mut app, 6, "200", 0.5, FAR);
    let_go(&mut app);
    let id = edits(&mut app)[0].id;
    wiki(&mut app, |store| {
        store.stand_in_asks(id, &[more_people()]).unwrap()
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2, 6, 7], "it is where it was");
    click_id(&mut app, "answer-edit");
    stored(&mut app);
    click_id(&mut app, "keep-restricted");
    stored(&mut app);
    let edit = edits(&mut app).pop().unwrap();
    assert!(edit.state == WikiState::Waiting);
    let agreed: Agreed = serde_json::from_value(edit.data["agreed"].clone()).unwrap();
    assert!(agreed == Agreed::Keep(vec![more_people()]));
    assert_eq!(place(&mut app, 6).0, Some(200));
}

#[gpui_kit::test]
fn many_refused_at_once(cx: &mut TestAppContext) {
    let (mut app, made) = open(cx);
    let all = (50..80).map(|id| trashed(id, &format!("Old {id}")));
    *made.trash.lock().unwrap() = Some(all.collect());
    go(&mut app, space::trash(TEAM));
    stored(&mut app);
    click_label(&mut app, "Empty trash…");
    settle(&mut app);
    assert!(has_label(
        &mut app,
        "Delete all 30 items in this trash for good? Nobody can bring them back."
    ));
    click_label(&mut app, "Delete for good");
    stored(&mut app);
    assert_eq!(steps(&mut app).len(), 30);
    let refuse = |app: &mut TestApp| {
        wiki(app, |store| {
            for id in 50..80 {
                let refused = WikiState::Refused(Why::NotAllowed);
                store.stand_in_answer(id, &refused, None).unwrap();
            }
        });
        says(app, WikiEvent::Edits);
        stored(app);
    };
    refuse(&mut app);
    assert!(has_label(&mut app, "Leave 30 items as they are"));
    assert!(has_label(&mut app, "Restore Old 50"), "the rows have room");
    assert!(!is_on_screen(&mut app, "open-refused"));

    // From another screen it is one message, which goes to the trash.
    click_label(&mut app, "Try again: 30 items");
    stored(&mut app);
    go(&mut app, screen("6"));
    stored(&mut app);
    refuse(&mut app);
    assert!(is_on_screen(&mut app, "open-refused"));
    click_id(&mut app, "open-refused");
    stored(&mut app);
    assert!(!is_on_screen(&mut app, "open-refused"), "there was one");
    assert_eq!(
        here(&mut app),
        Screen::Wiki(WikiScreen::Trash { space: "7".into() })
    );
    click_label(&mut app, "Leave 30 items as they are");
    stored(&mut app);
    assert!(steps(&mut app).is_empty());
}

#[gpui_kit::test]
fn deleted_again_by_someone_else(cx: &mut TestAppContext) {
    let (mut app, made) = open(cx);
    *made.trash.lock().unwrap() = Some(vec![trashed(50, "Old")]);
    go(&mut app, space::trash(TEAM));
    stored(&mut app);
    click_label(&mut app, "Restore Old");
    stored(&mut app);
    let id = edits(&mut app)[0].id;
    wiki(&mut app, |store| store.drop_edit(id).unwrap().unwrap());
    // Confluence can still list it for a moment.
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(!has_label(&mut app, "Restore Old"));
    *made.trash.lock().unwrap() = Some(Vec::new());
    says(&mut app, WikiEvent::Tree(TEAM));
    stored(&mut app);
    *made.trash.lock().unwrap() = Some(vec![trashed(50, "Old")]);
    says(&mut app, WikiEvent::Tree(TEAM));
    stored(&mut app);
    assert!(has_label(&mut app, "Restore Old"));
}

#[gpui_kit::test]
fn deletes_what_is_archived(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(Content {
        status: Life::Archived,
        ..content(9, HOME, "Long ago")
    });
    let mut app = start(cx, &all);
    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![9], window, cx)
    });
    stored(&mut app);
    assert!(steps(&mut app).is_empty(), "there is a question");
    click_id(&mut app, "change-tree");
    stored(&mut app);
    assert_eq!(steps(&mut app), ["trash"]);
    assert!(!is_on_screen(&mut app, "undo-delete"));
}

#[gpui_kit::test]
fn holding_delete(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    focus(&mut app);
    let down = |app: &mut TestApp| {
        app.window(|window, cx| {
            let key = gpui_kit::Keystroke::parse("delete").unwrap();
            window.dispatch_keystroke(key, cx);
        });
        stored(app);
    };
    down(&mut app);
    down(&mut app);
    assert_eq!(steps(&mut app), ["trash"]);
    // It went up, and then it is meant again.
    press(&mut app, "f13");
    press(&mut app, "delete");
    stored(&mut app);
    assert_eq!(steps(&mut app), ["trash", "trash"]);
}

#[gpui_kit::test]
fn undo_of_several(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    let goal = |shell: &mut crate::shell::Shell, ids, cx: &mut gpui_kit::Context<_>| {
        let to = super::tree_menu::To::At(jirst_core::wiki::edits::Target {
            space: TEAM,
            parent: Some(201),
            before: None,
        });
        shell.move_content(ids, to, Agreed::NotAsked, cx);
    };
    with(&mut app, |shell, _, cx| goal(shell, vec![2, 6, 7], cx));
    stored(&mut app);
    let now = chrono::Utc::now();
    wiki(&mut app, |store| {
        store.trash(&[6], &Agreed::NotAsked, now).unwrap().unwrap()
    });
    click_id(&mut app, "undo-move");
    stored(&mut app);
    // One that is gone doesn't stop the others, and it says so.
    assert_eq!(place(&mut app, 2), (Some(1), Some(7)));
    assert_eq!(place(&mut app, 7), (Some(1), None));
    let said = "1 of 3 stay: This isn't in the tree";
    assert!(has_label(&mut app, said));

    // One that went somewhere else since stays there.
    with(&mut app, |shell, _, cx| goal(shell, vec![2, 7], cx));
    stored(&mut app);
    wiki(&mut app, |store| {
        let to = jirst_core::wiki::edits::Target {
            space: TEAM,
            parent: Some(2),
            before: None,
        };
        let done = store.move_to(&[7], &to, &Agreed::NotAsked, now);
        done.unwrap().unwrap()
    });
    click_id(&mut app, "undo-move");
    stored(&mut app);
    assert_eq!(place(&mut app, 2).0, Some(1));
    assert_eq!(place(&mut app, 7), (Some(2), None));
    let said = "1 of 2 stay: This has moved again since";
    assert!(has_label(&mut app, said));

    // Each message has its own ten seconds.
    with(&mut app, |shell, _, cx| goal(shell, vec![7], cx));
    app.wait(Duration::from_secs(9));
    with(&mut app, |shell, _, cx| {
        shell.move_content(
            vec![7],
            super::tree_menu::To::Step(super::tree::Step::Out),
            Agreed::NotAsked,
            cx,
        )
    });
    app.wait(Duration::from_secs(2));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "undo-move"));
}

#[gpui_kit::test]
fn undo_of_several_deleted(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![6, 7], window, cx)
    });
    stored(&mut app);
    click_id(&mut app, "change-tree");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2]);
    // Two seconds longer than for one: a second for each.
    app.wait(Duration::from_secs(20));
    settle(&mut app);
    click_id(&mut app, "undo-delete");
    stored(&mut app);
    assert_eq!(ids(&mut app), [1, 2, 6, 7]);

    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![6, 7], window, cx)
    });
    stored(&mut app);
    click_id(&mut app, "change-tree");
    stored(&mut app);
    app.wait(Duration::from_secs(24));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "undo-delete"));
}

#[gpui_kit::test]
fn typed_title_stays(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    with(&mut app, |shell, window, cx| shell.open_copy(1, window, cx));
    stored(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, "Plan 2027");
    click_id(&mut app, "with-children");
    settle(&mut app);
    click_id(&mut app, "with-children");
    settle(&mut app);
    click_id(&mut app, "change-tree");
    let copy = edits(&mut app).pop().unwrap();
    assert_eq!(copy.data["with"]["title"], "Plan 2027");
}

/// Something without a text of its own.
#[gpui_kit::test]
fn a_folder(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(Content {
        kind: jirst_core::wiki::Kind::Folder,
        ..content(9, 1, "Folder")
    });
    let mut app = start(cx, &all);
    with(&mut app, |shell, _, _| {
        shell.wiki.around = Some(Arc::new(Made::default()))
    });
    go(&mut app, screen("6"));
    stored(&mut app);
    with(&mut app, |shell, window, cx| shell.open_copy(9, window, cx));
    stored(&mut app);
    press(&mut app, "enter");
    let copy = edits(&mut app).pop().unwrap();
    assert_eq!((copy.content, &*copy.step), (9, "copy"));
    assert_eq!(copy.data["with"]["title"], "Copy of ");
    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![9], window, cx)
    });
    stored(&mut app);
    assert!(steps(&mut app).contains(&"trash".into()));
    assert!(!ids(&mut app).contains(&9));
}

#[test]
fn long_tasks() {
    use jirst_core::wiki::edits::{Doing, LongTask};
    let said = |done, of| {
        super::tree_drag::progress(&LongTask {
            edit: 1,
            content: 2,
            what: Doing::Copying,
            done,
            of,
        })
    };
    assert_eq!(&*said(12, Some(40)), "Copying 12 of 40");
    assert_eq!(&*said(0, None), "Copying…");
}

/// Outside the trash no screen has them all, so each has its name and a way to it.
#[gpui_kit::test]
fn refused_moves_have_names(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx);
    for id in [6, 7] {
        hold(&mut app, id, "200", 0.5, FAR);
        let_go(&mut app);
    }
    go(&mut app, screen("2"));
    stored(&mut app);
    let refuse = |app: &mut TestApp, id| {
        wiki(app, |store| {
            let refused = WikiState::Refused(Why::NotAllowed);
            store.stand_in_answer(id, &refused, None).unwrap();
        });
        says(app, WikiEvent::Edits);
        stored(app);
    };
    gpui_kit::VisualTestContext::from_window(app.handle, app.cx)
        .simulate_accessibility_activation();
    let says = |app: &mut TestApp| {
        let all = heard(app);
        ["Exceptions. ", "Taxes. ", "2 items"].map(|it| all.iter().any(|said| said.starts_with(it)))
    };
    refuse(&mut app, 6);
    refuse(&mut app, 7);
    assert_eq!(says(&mut app), [true, true, false]);
}

/// Something that nobody published doesn't go along, and isn't deleted together with others.
#[gpui_kit::test]
fn drafts_stay_out(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(Content {
        status: Life::Draft,
        ..content(9, 1, "Not yet")
    });
    let mut app = start(cx, &all);
    with(&mut app, |shell, _, _| {
        shell.wiki.around = Some(Arc::new(Made::default()))
    });
    go(&mut app, screen("6"));
    stored(&mut app);
    with(&mut app, |shell, window, cx| shell.open_copy(1, window, cx));
    stored(&mut app);
    assert!(has_label(&mut app, "All 6 items below it"));
    press(&mut app, "escape");
    stored(&mut app);
    with(&mut app, |shell, _, cx| {
        let tree = shell.wiki.tree.clone().unwrap();
        tree.update(cx, |tree, cx| {
            tree.mark(Key::Content(6), cx);
            tree.mark(Key::Content(9), cx);
        });
    });
    app.window(|window, cx| window.right_click("tree-row-6", cx));
    app.settle();
    let why = "Delete 2 items…. Not yet: A draft can only be deleted by itself";
    assert!(has_label(&mut app, why));
}

#[gpui_kit::test]
fn trash_from_a_page(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(Content {
        status: Life::Trashed,
        ..content(9, HOME, "Thrown away")
    });
    let mut app = start(cx, &all);
    let made = Arc::new(Made::default());
    let around = made.clone();
    with(&mut app, move |shell, _, _| {
        shell.wiki.around = Some(around)
    });
    go(&mut app, screen("9"));
    stored(&mut app);
    click_id(&mut app, "open-trash");
    stored(&mut app);
    assert_eq!(
        here(&mut app),
        Screen::Wiki(WikiScreen::Trash { space: "7".into() })
    );
    // The button goes when the list comes, and the keyboard is on the list then.
    assert!(has_label(&mut app, "Jirst can't show the trash"));
    *made.trash.lock().unwrap() = Some(vec![trashed(9, "Thrown away")]);
    click_id(&mut app, "ask-trash-again");
    stored(&mut app);
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(steps(&mut app), ["restore"]);
    let id = edits(&mut app)[0].id;
    wiki(&mut app, |store| store.drop_edit(id).unwrap().unwrap());
    *made.trash.lock().unwrap() = Some(Vec::new());
    says(&mut app, WikiEvent::Tree(TEAM));
    stored(&mut app);
    *made.trash.lock().unwrap() = Some(vec![trashed(9, "Thrown away")]);
    says(&mut app, WikiEvent::Tree(TEAM));
    stored(&mut app);
    click_label(&mut app, "Delete Thrown away for good");
    settle(&mut app);
    click_label(&mut app, "Delete for good");
    stored(&mut app);
    assert!(has_label(&mut app, "Deleting Thrown away for good"));
}
