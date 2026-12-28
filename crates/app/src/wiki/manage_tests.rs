//! Changing many pages at once. What goes to Confluence is tested in the core.

use std::sync::Arc;

use gpui_kit::{Entity, Focusable, TestAppContext, test::TestWindowExt};
use jirst_core::wiki::{
    Content, Extras, Life, PageStatus, WikiEvent,
    edits::{Why, WikiEdit, WikiState},
    find::Search,
};

use super::{
    action_tests::Made,
    manage::ManageView,
    page_tests::{click_id, settle},
    screens::WikiScreen,
    tests::{go, here, page as screen, with},
    tree_tests::{HOME, TEAM, content, put, says, small, start, wiki},
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

/// After news the lists read the copy again.
const READ: std::time::Duration = std::time::Duration::from_secs(2);

/// The list of the space "Team", with the keyboard in it.
fn open<'a>(cx: &'a mut TestAppContext, all: &[Content], made: Made) -> (TestApp<'a>, Arc<Made>) {
    let mut app = start(cx, all);
    wiki(&mut app, |store| {
        store.set_setting("sync.extras_done", "yes").unwrap();
    });
    let made = Arc::new(made);
    let around = made.clone();
    with(&mut app, |shell, _, _| shell.wiki.around = Some(around));
    let space = TEAM.to_string();
    go(&mut app, Screen::Wiki(WikiScreen::Manage { space }));
    settle(&mut app);
    let list = view(&mut app);
    app.window(|window, cx| list.read(cx).focus().unwrap().focus(window, cx));
    settle(&mut app);
    (app, made)
}

fn view(app: &mut TestApp) -> Entity<ManageView> {
    with(app, |shell, _, _| {
        shell.screens.view().unwrap().downcast().unwrap()
    })
}

fn read<R>(app: &mut TestApp, act: impl FnOnce(&ManageView) -> R) -> R {
    let list = view(app);
    app.cx.read(|cx| act(list.read(cx)))
}

fn chosen(app: &mut TestApp) -> Vec<u64> {
    read(app, ManageView::chosen_ids)
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    wiki(app, |store| store.edits().unwrap())
}

fn labelled(id: u64, title: &str, labels: &[&str]) -> Content {
    Content {
        extras: Some(Extras {
            labels: labels.iter().map(|it| it.to_string()).collect(),
            ..Extras::default()
        }),
        ..content(id, HOME, title)
    }
}

/// Everything with only the keyboard: choosing with and without what is below, a range, all of
/// them, and the menu.
#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    let all = read(&mut app, ManageView::ids);
    assert_eq!(
        (all.len(), &all[..8]),
        (68, &[HOME, 1, 2, 3, 4, 5, 6, 7][..])
    );
    press(&mut app, "down");
    press(&mut app, "space");
    assert_eq!(chosen(&mut app), [1, 2, 3, 4, 5, 6, 7]);
    assert!(has_label(&mut app, "7 selected"));
    press(&mut app, "space");
    assert_eq!(chosen(&mut app), [0; 0]);
    press(&mut app, "ctrl-space");
    assert_eq!(chosen(&mut app), [1]);
    press(&mut app, "shift-down");
    press(&mut app, "shift-down");
    assert_eq!(chosen(&mut app), [1, 2, 3]);
    assert_eq!(read(&mut app, ManageView::cursor), Some(3));
    press(&mut app, "secondary-a");
    assert_eq!(chosen(&mut app).len(), 68);
    press(&mut app, "escape");
    assert_eq!(chosen(&mut app), [0; 0]);
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, ("manage-row", 259_u64)));
    press(&mut app, "home");
    press(&mut app, "down");
    // One that isn't chosen has the menu of a row.
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Select with 6 below");
    assert_eq!(chosen(&mut app).len(), 7);
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Star 7 items");
    settle(&mut app);
    let steps: Vec<_> = edits(&mut app).into_iter().map(|it| it.step).collect();
    assert_eq!(steps, ["star"; 7]);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(here(&mut app), screen("1"));
}

/// Something that goes, or that a filter hides, isn't chosen any more, so nothing is done to it.
#[gpui_kit::test]
fn selected_page_disappears(cx: &mut TestAppContext) {
    let all = [
        content(HOME, 0, "Home"),
        content(1, HOME, "Plan"),
        content(2, HOME, "Rates"),
        content(3, HOME, "Plan of last year"),
    ];
    let (mut app, _) = open(cx, &all, Made::default());
    press(&mut app, "secondary-a");
    press(&mut app, "end");
    wiki(&mut app, |store| {
        store.remove(&[3]).unwrap();
    });
    says(&mut app, WikiEvent::Gone(vec![3]));
    // At once: the copy isn't read again yet.
    assert_eq!(read(&mut app, ManageView::ids), [HOME, 1, 2]);
    assert_eq!(chosen(&mut app), [HOME, 1, 2]);
    assert_eq!(read(&mut app, ManageView::cursor), Some(2));
    app.wait(READ);
    settle(&mut app);
    assert_eq!(chosen(&mut app), [HOME, 1, 2]);
    // It went to the trash on the site.
    let trashed = Content {
        status: Life::Trashed,
        ..content(2, HOME, "Rates")
    };
    put(&mut app, &[trashed]);
    says(&mut app, WikiEvent::Changed(vec![2]));
    app.wait(READ);
    settle(&mut app);
    assert_eq!(chosen(&mut app), [HOME, 1]);
    // The field for words.
    let list = view(&mut app);
    app.window(|window, cx| {
        list.update(cx, |it, cx| {
            it.words.focus_handle(cx).focus(window, cx);
        });
    });
    type_text(&mut app, "plan");
    settle(&mut app);
    assert_eq!(read(&mut app, ManageView::ids), [1]);
    assert_eq!(chosen(&mut app), [1]);
}

/// Two have the label already, and one can't have it. The others get it, with one "Undo".
#[gpui_kit::test]
fn label_for_many(cx: &mut TestAppContext) {
    let all = [
        content(HOME, 0, "Home"),
        labelled(1, "One", &["vat"]),
        labelled(2, "Two", &[]),
        Content {
            kind: jirst_core::wiki::Kind::Folder,
            ..content(3, HOME, "Folder")
        },
        labelled(4, "Four", &["old"]),
    ];
    let (mut app, _) = open(cx, &all, Made::default());
    press(&mut app, "secondary-a");
    press(&mut app, "ctrl-space");
    assert_eq!(chosen(&mut app), [1, 2, 3, 4]);
    press(&mut app, "down");
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Add a label to 4 items…");
    settle(&mut app);
    let said = "1 of 4 stay as they are: Only pages and blog posts have this";
    assert!(has_label(&mut app, said));
    assert!(has_label(&mut app, "Add a label to 3 items"));
    type_text(&mut app, "vat");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    let made = edits(&mut app);
    let about: Vec<_> = made.iter().map(|it| it.content).collect();
    assert_eq!(about, [2, 4]);
    // What is in one batch has one moment.
    assert_eq!(made[0].made, made[1].made);
    assert!(is_on_screen(&mut app, ("batch", 0_usize)));
    assert!(has_label(&mut app, "Changing labels: 1 of 3"));
    app.wait(std::time::Duration::from_secs(1));
    click_id(&mut app, "undo-around");
    assert_eq!(edits(&mut app).len(), 0);
    assert!(!is_on_screen(&mut app, ("batch", 0_usize)));
}

/// "Stop" takes back what waits. What Confluence refused stays, with a way to it.
#[gpui_kit::test]
fn stops_halfway(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    press(&mut app, "down");
    press(&mut app, "space");
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Star 7 items");
    settle(&mut app);
    let first = edits(&mut app)[0].content;
    wiki(&mut app, |store| {
        let why = Why::Said("no".into());
        let refused = WikiState::Refused(why);
        store.stand_in_answer(first, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    assert!(has_label(&mut app, "Changing stars: 0 of 7. 1 needs you"));
    click_id(&mut app, ("stop-batch", 0_usize));
    settle(&mut app);
    assert_eq!(edits(&mut app).len(), 1);
    assert!(is_on_screen(&mut app, ("look-at-batch", 0_usize)));
    assert!(!is_on_screen(&mut app, ("stop-batch", 0_usize)));
}

/// Chooses "Exceptions" and "Taxes", and opens one line of the menu.
fn change_two(app: &mut TestApp, line: &str) {
    for _ in 0..6 {
        press(app, "down");
    }
    press(app, "ctrl-space");
    press(app, "shift-down");
    assert_eq!(chosen(app), [6, 7]);
    press(app, "shift-f10");
    settle(app);
    click_in_menu(app, line);
    settle(app);
}

fn steps(app: &mut TestApp) -> Vec<(String, u64)> {
    let all = edits(app).into_iter();
    all.map(|it| (it.step, it.content)).collect()
}

/// These, in one batch.
fn assert_batch(app: &mut TestApp, step: &str) {
    let mut all = steps(app);
    all.sort();
    assert_eq!(all, [(step.to_string(), 6), (step.to_string(), 7)]);
    let made = edits(app);
    assert_eq!(made[0].made, made[1].made);
}

#[gpui_kit::test]
fn moves_two(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Move 2 items…");
    type_text(&mut app, "rounding");
    press(&mut app, "enter");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    assert_batch(&mut app, "move");
    assert!(
        edits(&mut app)
            .iter()
            .all(|it| it.data["to"]["parent"] == 2)
    );
}

#[gpui_kit::test]
fn status_owner_and_watch(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Change the status of 2 items…");
    type_text(&mut app, "klaar");
    press(&mut app, "enter");
    settle(&mut app);
    assert_batch(&mut app, "status");

    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Change the owner of 2 items…");
    type_text(&mut app, "Kim");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(steps(&mut app), [], "it asks");
    click_label(&mut app, "Change owner");
    settle(&mut app);
    assert_batch(&mut app, "owner");

    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Watch 2 items");
    assert_batch(&mut app, "watch");
}

#[gpui_kit::test]
fn exports_two(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Export 2 items…");
    assert!(has_label(&mut app, "Export 2 items"));
    assert_eq!(steps(&mut app), []);
}

#[gpui_kit::test]
fn archives_two(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Archive 2 items…");
    click_id(&mut app, "change-tree");
    settle(&mut app);
    let all = edits(&mut app);
    assert_eq!((all.len(), &*all[0].step), (1, "archive"));
    let mut ids = all[0].stayed();
    ids.sort();
    assert_eq!(ids, [6, 7]);
    assert!(has_label(&mut app, "Archiving: 0 of 2"));
}

/// Something that a search found can be in another space, and each space gets its own request.
#[gpui_kit::test]
fn archives_in_two_spaces(cx: &mut TestAppContext) {
    let mut all = small();
    all.push(Content {
        space: 8,
        ..content(300, 0, "Elsewhere")
    });
    let (mut app, _) = open(cx, &all, Made::default());
    with(&mut app, |shell, window, cx| {
        shell.ask_archive(vec![7, 300], window, cx)
    });
    settle(&mut app);
    click_id(&mut app, "change-tree");
    settle(&mut app);
    let all = edits(&mut app);
    let ids: Vec<_> = all.iter().map(WikiEdit::stayed).collect();
    assert_eq!(ids, [[7], [300]]);
    assert_eq!(all[0].made, all[1].made);
}

/// One of three has a change that Confluence refused. The others go.
#[gpui_kit::test]
fn deletes_without_the_stopped_one(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    wiki(&mut app, |store| {
        let _ = store.star(6, true, chrono::Utc::now()).unwrap().unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(6, &refused, None).unwrap();
    });
    change_two(&mut app, "Delete 2 items…");
    let why = "Another change of this page needs an answer first";
    assert!(has_label(
        &mut app,
        &format!("1 of 2 stay as they are: {why}")
    ));
    // One with nothing below it goes at once.
    let went = |app: &mut TestApp| -> Vec<u64> {
        let all = steps(app).into_iter().filter(|it| it.0 == "trash");
        all.map(|it| it.1).collect()
    };
    assert_eq!(went(&mut app), [7]);

    // It was refused while the question was open, or it came from the tree.
    with(&mut app, |shell, window, cx| {
        shell.ask_trash(vec![5, 6, 200], window, cx)
    });
    settle(&mut app);
    click_id(&mut app, "change-tree");
    settle(&mut app);
    let mut all = went(&mut app);
    all.sort();
    assert_eq!(all, [5, 7, 200]);
    assert!(has_label(
        &mut app,
        &format!("Deleted 2 items. 1 of 3 stay: {why}")
    ));
}

/// "Stop" kept one from going. "Undo" of the delete doesn't bring that one back from the trash.
#[gpui_kit::test]
fn undo_of_a_delete_that_stopped(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    change_two(&mut app, "Delete 2 items…");
    click_id(&mut app, "change-tree");
    settle(&mut app);
    assert_batch(&mut app, "trash");
    let made = edits(&mut app)[0].made;
    // One went to the trash, and the other one didn't.
    wiki(&mut app, |store| {
        let went = edits_of(store, 6);
        store.drop_edit(went).unwrap().unwrap();
        store.stop_batch(made).unwrap();
        let gone = Content {
            status: Life::Trashed,
            ..content(6, 1, "Exceptions")
        };
        store.put_content(&[gone]).unwrap();
    });
    app.wait(std::time::Duration::from_secs(1));
    click_id(&mut app, "undo-delete");
    settle(&mut app);
    assert_eq!(steps(&mut app), [("restore".to_string(), 6)]);
}

fn edits_of(store: &jirst_core::wiki::Store, id: u64) -> i64 {
    let all = store.edits().unwrap();
    all.into_iter().find(|it| it.content == id).unwrap().id
}

/// What someone changed before the batch comes back with "Stop".
#[gpui_kit::test]
fn stop_gives_back_what_waited(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    let draft = PageStatus {
        name: "Draft".into(),
        colour: "#36B37E".into(),
    };
    wiki(&mut app, |store| {
        let now = chrono::Utc::now();
        let _ = store.set_status(6, Some(&draft), now).unwrap().unwrap();
    });
    change_two(&mut app, "Change the status of 2 items…");
    type_text(&mut app, "klaar");
    press(&mut app, "enter");
    settle(&mut app);
    assert_batch(&mut app, "status");
    click_id(&mut app, ("stop-batch", 0_usize));
    settle(&mut app);
    let all = edits(&mut app);
    assert_eq!((all.len(), all[0].content), (1, 6));
    assert_eq!(all[0].data["to"]["name"], "Draft");
}

/// Confluence can refuse the same for hundreds of pages. That is one message, with a way to them.
#[gpui_kit::test]
fn many_refusals_are_one_message(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    press(&mut app, "down");
    press(&mut app, "space");
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Star 7 items");
    settle(&mut app);
    let all = edits(&mut app);
    for edit in &all[..3] {
        wiki(&mut app, |store| {
            let refused = WikiState::Refused(Why::NotAllowed);
            store.stand_in_answer(edit.content, &refused, None).unwrap();
        });
        says(&mut app, WikiEvent::Edits);
        settle(&mut app);
    }
    assert!(is_on_screen(&mut app, "show-refused"));
    // The first one was alone when it came, and this took its place.
    assert!(!is_on_screen(&mut app, "open-refused"));
}

/// Only some of 20,000 rows are drawn, and no more than 500 change at once.
#[gpui_kit::test]
fn twenty_thousand_rows(cx: &mut TestAppContext) {
    let pages = (1_000..21_000).map(|id| content(id, HOME, &format!("Page {id}")));
    let all: Vec<_> = [content(HOME, 0, "Home")]
        .into_iter()
        .chain(pages)
        .collect();
    let (mut app, _) = open(cx, &all, Made::default());
    assert_eq!(read(&mut app, ManageView::ids).len(), 20_001);
    let drawn = app.window(|window, _| {
        let ids = 1_000..1_200_u64;
        ids.filter(|id| window.try_find(("manage-row", *id)).is_some())
            .count()
    });
    assert!(drawn > 3 && drawn < 60, "{drawn}");
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, ("manage-row", 20_999_u64)));
    press(&mut app, "secondary-a");
    let said = "20,001 selected. At most 500 can change at once";
    assert!(has_label(&mut app, said));
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Star 20,001 items");
    settle(&mut app);
    assert_eq!(edits(&mut app).len(), 0);
}

/// Confluence is asked who left and what else fits, and an answer that fails is no "none".
#[gpui_kit::test]
fn own_filters(cx: &mut TestAppContext) {
    let mine = Content {
        owner: Some("kim".into()),
        ..content(2, HOME, "Of Kim")
    };
    let done = PageStatus {
        name: "Done".into(),
        colour: "#36B37E".into(),
    };
    let mut three = content(3, HOME, "Three");
    three.extras.as_mut().unwrap().status = Some(done);
    let made = Made {
        left: vec!["kim".into()],
        ..Made::default()
    };
    let all = [content(HOME, 0, "Home"), mine, three];
    let (mut app, _) = open(cx, &all, made);
    click_id(&mut app, "owner-left");
    assert_eq!(read(&mut app, ManageView::ids), [2]);
    let is_marked = app.window(|window, _| {
        let row = window.find(("manage-row", 2_u64));
        row.label().unwrap().contains("Owner: Kim (left)")
    });
    assert!(is_marked);
    click_id(&mut app, "clear-filters");
    assert_eq!(read(&mut app, ManageView::ids).len(), 3);
    // The keyboard is in the list again.
    press(&mut app, "end");
    assert_eq!(read(&mut app, ManageView::cursor), Some(3));

    with(&mut app, |shell, _, _| shell.wiki.around = None);
    let four = Content {
        owner: Some("lee".into()),
        ..content(4, HOME, "Of Lee")
    };
    put(&mut app, &[four]);
    says(&mut app, WikiEvent::Changed(vec![4]));
    app.wait(READ);
    settle(&mut app);
    click_id(&mut app, "owner-left");
    let notes = read(&mut app, |it| it.wanted_people_failed());
    assert!(notes, "it says that there can be more");
}

/// What a search found comes with what only Confluence knows, once.
#[gpui_kit::test]
fn of_a_search(cx: &mut TestAppContext) {
    let made = Made::default();
    *made.found.lock().unwrap() = Some(vec![7, 6, 99]);
    let (mut app, made) = open(cx, &small(), made);
    // Jirst can't answer this by itself.
    let search = Search::Cql("title ~ \"Taxes\" and content.property[x].y = 1".into());
    let search = serde_json::to_string(&search).unwrap();
    go(&mut app, Screen::Wiki(WikiScreen::ManageFound { search }));
    settle(&mut app);
    // 99 isn't in the copy.
    assert_eq!(read(&mut app, ManageView::ids), [7, 6]);
    app.wait(READ);
    settle(&mut app);
    let asked = made.asked.lock().unwrap();
    assert_eq!(asked.iter().filter(|it| it.contains("Taxes")).count(), 1);
}

#[gpui_kit::test]
fn list_as_csv(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &small(), Made::default());
    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("list.csv");
    click_id(&mut app, "export-list");
    let there = to.clone();
    app.cx.simulate_new_path_selection(move |_| Some(there));
    app.settle();
    let text = std::fs::read_to_string(to).unwrap();
    assert_eq!(text.lines().count(), 69);
    assert!(text.contains("Rounding,Page"));
}
