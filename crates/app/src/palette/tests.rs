use std::{collections::HashMap, sync::Mutex};

use chrono::Utc;
use gpui_kit::{
    TestAppContext,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    adf,
    edits::{Change, Person, StatusRef, Transition},
    model::{RefKind, Reference, WorkItem},
    sync::SyncEvent,
};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        DOING, TO_DO, area, changed, click_label, has_label, is_on_screen, item, news, press,
        settings, start, store, type_text,
    },
    edit::tests::{Fake, edits, jira, open as open_to_edit},
    testing::TestApp,
};

fn palette(app: &mut TestApp) -> Option<Entity<Palette>> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).palette().cloned())
}

fn rows(app: &mut TestApp) -> Vec<ElementSnapshot> {
    app.window(|window, _| {
        let all = window.find_all_by_role(Role::ListBoxOption).into_iter();
        let is_ours = |it: &ElementSnapshot| it.path().iter().any(|id| id.to_string() == "palette");
        all.filter(is_ours).collect()
    })
}

/// What a screen reader hears of the rows.
fn labels(app: &mut TestApp) -> Vec<String> {
    let rows = rows(app).into_iter();
    rows.map(|it| it.label().unwrap().to_string()).collect()
}

/// The selected row.
fn on(app: &mut TestApp) -> String {
    let mut rows = rows(app).into_iter();
    let row = rows.find(|it| it.selected() == Some(true));
    row.map_or(String::new(), |it| it.label().unwrap().to_string())
}

/// Types this in the place of what is there.
fn look_for(app: &mut TestApp, text: &str) {
    press(app, "secondary-a");
    press(app, "backspace");
    type_text(app, text);
}

fn ask_jira(app: &mut TestApp) {
    app.wait(assignee::REST);
}

/// The key of the work item in the panel.
fn in_panel(app: &mut TestApp) -> Option<u64> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel().read(cx).item())
}

fn filter(id: &str, name: &str, jql: &str) -> Reference {
    Reference {
        kind: RefKind::Filter,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "jql": jql}),
    }
}

fn titled(id: u64, summary: &str) -> WorkItem {
    item(id, TO_DO, json!({"summary": summary}))
}

/// With a few work items and filters.
fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let text = adf::from_markdown("The customer called about a strange pineapple on the roof");
    let comment = json!({"comments": [{"id": "1", "body": adf::from_markdown("Send the ladder")}]});
    let items = vec![
        titled(1, "Invoice is wrong"),
        titled(2, "Send the invoice"),
        item(3, DOING, json!({"summary": "Fruit", "description": text})),
        item(4, DOING, json!({"summary": "Tools", "comment": comment})),
        titled(5, "Sync with the team"),
    ];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let all = [
            filter("7", "Backwards", "ORDER BY Rank DESC"),
            filter("8", "Of the admins", "assignee in membersOf(admins)"),
        ];
        store.replace_references(RefKind::Filter, &all).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    app
}

fn view(app: &mut TestApp, ids: &[u64]) {
    let start = Utc::now() - chrono::TimeDelta::minutes(1);
    store(app, |store| {
        for (at, id) in ids.iter().enumerate() {
            let at = start + chrono::TimeDelta::seconds(at as i64);
            store.view(&Viewed::Item(*id), at).unwrap();
        }
    });
}

#[gpui_kit::test]
fn opens_and_closes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let has_focus = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).focused() == Some(true))
    };
    // From the list of boards, and back there.
    app.click("board-spaces-10");
    assert!(has_focus(&mut app, "boards"));
    for key in ["secondary-k", "/"] {
        press(&mut app, key);
        assert!(is_on_screen(&mut app, "palette"), "{key}");
        type_text(&mut app, "invoice");
        press(&mut app, "escape");
        // The text went, and the palette is still there.
        assert!(is_on_screen(&mut app, "palette"), "{key}");
        assert!(!labels(&mut app).iter().any(|it| it.contains("Invoice")));
        press(&mut app, "escape");
        assert!(!is_on_screen(&mut app, "palette"), "{key}");
        assert!(has_focus(&mut app, "boards"), "{key}");
    }

    // From a text field, where "/" is only a letter, and from a menu.
    app.click("search");
    press(&mut app, "secondary-k");
    assert!(!is_on_screen(&mut app, "palette"));
    let area = area(&mut app);
    app.window(|window, cx| {
        let field = area.read(cx).search_field().clone();
        field.update(cx, |field, cx| field.focus(window, cx));
    });
    press(&mut app, "/");
    assert!(!is_on_screen(&mut app, "palette"));
    press(&mut app, "secondary-k");
    assert!(is_on_screen(&mut app, "palette"));
    press(&mut app, "escape");
    app.window(|window, cx| {
        assert!(
            area.read(cx)
                .search_field()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |it, cx| it.choose_status(1, window, cx)));
    app.settle();
    press(&mut app, "secondary-k");
    assert!(is_on_screen(&mut app, "palette") && !is_on_screen(&mut app, "floating"));
}

#[gpui_kit::test]
fn before_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    view(&mut app, &[5, 1, 2, 3, 4]);
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |it, cx| it.open_item(1, window, cx)));
    app.settle();
    press(&mut app, "secondary-k");
    let expected = [
        "Story AB-4 Tools, x",
        "Story AB-3 Fruit, x",
        "Story AB-2 Send the invoice, x",
        "Story AB-5 Sync with the team, x",
        "Change status, AB-1",
        "Assign to, AB-1",
        "Assign to me, AB-1",
        "Edit labels, AB-1",
        "Comment, AB-1",
        "Show all actions",
        "Beta board, Alpha",
    ];
    assert_eq!(labels(&mut app), expected);
    assert_eq!(on(&mut app), "Story AB-4 Tools, x");

    // With the spaces and filters that they were at, and the way to the others.
    press(&mut app, "escape");
    store(&mut app, |store| {
        for what in [Viewed::Filter("8".into()), Viewed::Board("10".into())] {
            store.view(&what, Utc::now()).unwrap();
        }
    });
    press(&mut app, "secondary-k");
    let palette = palette(&mut app).unwrap();
    let groups = app.cx.read(|cx| {
        let groups = palette.read(cx).groups.iter().rev().take(2);
        let text = |it: &Group| {
            let lines = it.lines.iter().map(|it| it.title.to_string());
            (it.title.to_string(), lines.collect::<Vec<_>>())
        };
        groups.map(text).collect::<Vec<_>>()
    });
    let filters = vec!["Of the admins".to_string(), "Show all filters".into()];
    assert_eq!(groups[0], ("Recent filters".to_string(), filters));
    assert_eq!(groups[1].0, "Recent spaces");
    assert_eq!(groups[1].1[0], "Alpha");

    // What someone looks at becomes the last one, and what they only pass doesn't.
    press(&mut app, "escape");
    for (id, time) in [(2, 1), (3, 600)] {
        app.window(|window, cx| shell.update(cx, |it, cx| it.open_item(id, window, cx)));
        app.wait(std::time::Duration::from_millis(time));
    }
    let viewed = store(&mut app, |store| store.viewed().unwrap());
    let viewed = viewed.into_iter().map(|(what, _)| what);
    let viewed: Vec<_> = viewed.filter(|it| matches!(it, Viewed::Item(_))).collect();
    assert_eq!(viewed, [3, 4, 2, 1, 5].map(Viewed::Item));
}

#[gpui_kit::test]
fn groups(cx: &mut TestAppContext) {
    let items = (1..=8)
        .map(|id| titled(id, &format!("Board {id}")))
        .collect();
    let mut app = start(cx, settings("10"), items);
    press(&mut app, "secondary-k");
    type_text(&mut app, "board");
    let all = labels(&mut app);
    assert_eq!(all[5], "Show all work items");
    let others = [
        "Star board",
        "Create board",
        "Delete board",
        "Keyboard shortcuts",
        "Go to Dashboards",
        "Alpha board, Alpha",
        // The other board is below the edge of the list.
    ];
    assert_eq!(all[6..], others);
    click_label(&mut app, "Show all work items");
    assert_eq!(labels(&mut app).len(), 8);
    // Escape goes back to the same place.
    press(&mut app, "escape");
    assert_eq!(labels(&mut app), all);
    assert_eq!(on(&mut app), "Show all work items");

    // The best one is selected, whatever it is.
    look_for(&mut app, "beta");
    assert_eq!(on(&mut app), "Beta board, Alpha");
    press(&mut app, "enter");
    let shell = app.shell();
    app.cx
        .read(|cx| assert_eq!(shell.read(cx).current_board(), Some("20")));
    assert!(!is_on_screen(&mut app, "palette"));

    press(&mut app, "secondary-k");
    type_text(&mut app, "alpha");
    click_label(&mut app, "Alpha, AB");
    let boards = ["Alpha board", "Open space in browser"];
    let shown = labels(&mut app);
    assert!(
        boards.iter().all(|it| shown.iter().any(|row| row == it)),
        "{shown:?}"
    );
}

#[gpui_kit::test]
fn finds_texts(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "secondary-k");
    type_text(&mut app, "pineap");
    assert_eq!(on(&mut app), "Story AB-3 Fruit, x");
    let piece = |app: &mut TestApp| {
        let palette = palette(app).unwrap();
        app.cx
            .read(|cx| match &palette.read(cx).groups[0].lines[0].look {
                Look::Item {
                    piece: Some(piece), ..
                } => piece.text().cloned(),
                _ => None,
            })
    };
    let expected = [
        "…customer called about a strange",
        "pineapple",
        "on the roof",
    ];
    assert_eq!(piece(&mut app).unwrap(), expected);
    // A phrase is whole, and in this order.
    look_for(&mut app, "\"strange pineapple\"");
    let expected = [
        "The customer called about a",
        "strange pineapple",
        "on the roof",
    ];
    assert_eq!(piece(&mut app).unwrap(), expected);
    look_for(&mut app, "\"pineapple strange\"");
    assert!(labels(&mut app).is_empty());
    look_for(&mut app, "ladder");
    assert_eq!(on(&mut app), "Story AB-4 Tools, x");
    assert_eq!(piece(&mut app).unwrap(), ["Send the", "ladder", ""]);
    press(&mut app, "enter");
    assert_eq!(in_panel(&mut app), Some(4));
}

#[gpui_kit::test]
fn slash(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "secondary-k");
    type_text(&mut app, "sync");
    assert_eq!(
        labels(&mut app),
        ["Story AB-5 Sync with the team, x", "Sync now"]
    );
    look_for(&mut app, "/sync");
    assert_eq!(labels(&mut app), ["Story AB-5 Sync with the team, x"]);
}

#[gpui_kit::test]
fn actions(cx: &mut TestAppContext) {
    let mut app = open_to_edit(cx);
    let lee = Person {
        id: "lee".into(),
        name: "Lee".into(),
        email: None,
    };
    let area = area(&mut app);
    let act = |app: &mut TestApp, text: &str| {
        area.update(app.cx, |area, cx| {
            area.show_item(1, cx);
        });
        app.settle();
        press(app, "secondary-k");
        type_text(app, text);
        press(app, "enter");
    };
    act(&mut app, "change status");
    // It asks for more in the palette, where someone can type too.
    assert!(is_on_screen(&mut app, "palette"));
    type_text(&mut app, "doing");
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "palette"));
    let changes = |app: &mut TestApp| -> Vec<Change> {
        edits(app).into_iter().map(|edit| edit.change).collect()
    };
    assert!(matches!(&changes(&mut app)[..], [Change::Status { to, .. }] if to.name == "Doing"));

    act(&mut app, "assign to");
    press(&mut app, "escape");
    assert_eq!(on(&mut app), "Assign to, AB-1");
    press(&mut app, "enter");
    type_text(&mut app, "lee");
    // First what was typed, as everywhere in the palette.
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "palette-back"));
    type_text(&mut app, "lee");
    press(&mut app, "enter");
    assert!(
        matches!(&changes(&mut app)[1..], [Change::Assignee { to: Some(to), .. }] if to.id == lee.id)
    );
    // Emptying the field doesn't select "Unassigned".
    act(&mut app, "assign to");
    type_text(&mut app, "lee");
    press(&mut app, "escape");
    press(&mut app, "enter");
    assert!(
        matches!(&changes(&mut app)[1..], [Change::Assignee { to: Some(to), .. }] if to.id == lee.id)
    );
    while is_on_screen(&mut app, "palette") {
        press(&mut app, "escape");
    }
    act(&mut app, "assign to me");
    assert!(
        matches!(&changes(&mut app)[1..], [Change::Assignee { to: Some(to), .. }] if to.id == "70121:sam")
    );

    let copied = |app: &mut TestApp| {
        let copied = app.cx.read_from_clipboard();
        copied.and_then(|it| it.text()).unwrap()
    };
    act(&mut app, "copy link");
    assert_eq!(
        copied(&mut app),
        "https://example.atlassian.net/browse/AB-1"
    );
    act(&mut app, "copy key");
    assert_eq!(copied(&mut app), "AB-1");
    act(&mut app, "open in");
    let url = "https://example.atlassian.net/browse/AB-1";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    act(&mut app, "star board");
    assert!(is_on_screen(&mut app, "star-starred-10"));
    act(&mut app, "remove star");
    assert!(!is_on_screen(&mut app, "star-starred-10"));
    act(&mut app, "sync now");
    let shell = app.shell();
    app.cx
        .read(|cx| assert!(shell.read(cx).status == crate::shell::Status::Syncing));
}

#[gpui_kit::test]
fn palette_knows_them(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let key = |name: &str, is_on| {
        let all = menu::entries().into_iter();
        let key = all.filter(|it| it.name == name).find_map(|it| it.key);
        shortcuts::keys_of(&*key.unwrap()(), is_on)
    };
    assert_eq!(key("Assign to", true), Some("a"));
    assert_eq!(key("Assign to me", true), Some("i"));
    assert_eq!(key("Assign to me", false), None);
    assert_eq!(key("Edit labels", true), Some("l"));
    assert_eq!(key("Comment", true), Some("m"));
    assert_eq!(Act::Shortcuts.keys(true, Side::Jira), Some("?"));
    press(&mut app, "secondary-k");
    type_text(&mut app, "keyboard");
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "palette"));
    assert!(is_on_screen(&mut app, "use-shortcuts"));
}

#[gpui_kit::test]
fn saved_filter(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "secondary-k");
    type_text(&mut app, "backw");
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "palette"));
    let shell = app.shell();
    let open = app.cx.read(|cx| {
        let all_work = shell.read(cx).screens.all_work().unwrap();
        all_work.read(cx).open_filter().map(String::from)
    });
    assert_eq!(open.as_deref(), Some("7"));
}

#[gpui_kit::test]
fn pasted_key(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let keys = HashMap::from([("OLD-7".into(), 2)]);
    let fake = jira(
        &mut app,
        Fake {
            keys: Mutex::new(keys),
            ..Fake::default()
        },
    );
    for text in ["ab-3", "https://example.atlassian.net/browse/AB-3?x=1"] {
        press(&mut app, "secondary-k");
        type_text(&mut app, text);
        press(&mut app, "enter");
        assert_eq!(in_panel(&mut app), Some(3), "{text}");
        assert!(fake.asked.lock().unwrap().is_empty());
        press(&mut app, "escape");
    }

    // One that moved. Enter before Jira answers opens it later.
    press(&mut app, "secondary-k");
    type_text(&mut app, "https://example.atlassian.net/browse/OLD-7");
    assert_eq!(on(&mut app), "Looking for OLD-7 in Jira…");
    press(&mut app, "enter");
    assert_eq!(in_panel(&mut app), None);
    ask_jira(&mut app);
    assert_eq!(in_panel(&mut app), Some(2));
    assert!(!is_on_screen(&mut app, "palette"));

    // Someone who moves on doesn't get it any more.
    store(&mut app, |store| {
        store.save_work_items(&[titled(7, "Like OLD-7")]).unwrap()
    });
    news(&mut app, changed(&[7]));
    press(&mut app, "escape");
    press(&mut app, "secondary-k");
    type_text(&mut app, "OLD-7");
    press(&mut app, "down");
    assert_eq!(on(&mut app), "Looking for OLD-7 in Jira…");
    press(&mut app, "enter");
    press(&mut app, "up");
    assert!(on(&mut app).contains("Like OLD-7"));
    ask_jira(&mut app);
    assert!(is_on_screen(&mut app, "palette"));
    while is_on_screen(&mut app, "palette") {
        press(&mut app, "escape");
    }

    press(&mut app, "secondary-k");
    type_text(&mut app, "AB-99");
    press(&mut app, "enter");
    ask_jira(&mut app);
    // Nobody asked for the browser.
    assert_eq!(app.cx.opened_url(), None);
    assert_eq!(on(&mut app), "Open AB-99 in browser");
    press(&mut app, "enter");
    let url = "https://example.atlassian.net/browse/AB-99";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
}

#[gpui_kit::test]
fn word_like_a_key(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![titled(1, "About covid-19")]);
    press(&mut app, "secondary-k");
    type_text(&mut app, "covid-19");
    assert_eq!(on(&mut app), "Story AB-1 About covid-19, x");
}

#[gpui_kit::test]
fn other_site(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "secondary-k");
    type_text(&mut app, "https://other.atlassian.net/browse/AB-1");
    assert!(has_label(&mut app, "This link goes to another site"));
    assert_eq!(on(&mut app), "Open in browser");
    press(&mut app, "enter");
    let url = "https://other.atlassian.net/browse/AB-1";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));

    press(&mut app, "secondary-k");
    type_text(
        &mut app,
        "https://example.atlassian.net/jira/software/projects/AB/boards/20",
    );
    assert_eq!(labels(&mut app), ["Beta board"]);
}

#[gpui_kit::test]
fn typing_never_waits(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let keys = HashMap::from([("OLD-7".into(), 2)]);
    let fake = Fake {
        keys: Mutex::new(keys),
        ..Fake::default()
    };
    jira(&mut app, fake);
    press(&mut app, "secondary-k");
    type_text(&mut app, "OLD-7");
    look_for(&mut app, "invoice");
    let expected = [
        "Story AB-1 Invoice is wrong, x",
        "Story AB-2 Send the invoice, x",
    ];
    ask_jira(&mut app);
    assert_eq!(labels(&mut app), expected);

    // The same one stays selected when a better one comes in above it.
    press(&mut app, "down");
    assert_eq!(on(&mut app), expected[1]);
    store(&mut app, |store| {
        store.save_work_items(&[titled(6, "Invoice")]).unwrap()
    });
    news(&mut app, changed(&[6]));
    assert_eq!(labels(&mut app).len(), 3);
    assert_eq!(on(&mut app), expected[1]);
    // When it goes, the best one is.
    store(&mut app, |store| store.remove_work_items(&[2]).unwrap());
    news(&mut app, changed(&[2]));
    assert_eq!(on(&mut app), labels(&mut app)[0]);
}

#[gpui_kit::test]
fn during_the_first_copy(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let text = "Still copying. Some work items may be missing.";
    press(&mut app, "secondary-k");
    assert!(!has_label(&mut app, text));
    app.sync_says(SyncEvent::Progress { done: 1, total: 9 });
    assert!(has_label(&mut app, text));
}

#[gpui_kit::test]
fn status_before_jira_answers(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |it, cx| it.open_item(1, window, cx)));
    app.settle();
    let to_doing = Transition {
        id: "2".into(),
        name: "Start".into(),
        to: StatusRef::of(&item(9, DOING, json!({})).fields["status"]).unwrap(),
        looped: false,
        has_form: false,
    };
    let fake = Fake {
        moves: Mutex::new(Some(vec![to_doing])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    let palette = |app: &mut TestApp| palette(app).unwrap();
    press(&mut app, "secondary-k");
    let it = palette(&mut app);
    app.window(|window, cx| {
        it.update(cx, |it, cx| it.enter(menu::STATUS, window, cx));
        let Page::Status(list) = &it.read(cx).page else {
            panic!("another page");
        };
        // Typed before the answer.
        let list = list.clone();
        list.update(cx, |list, cx| list.set_query("start", window, cx));
        assert_eq!(list.read(cx).selected_index(), None);
    });
    app.settle();
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "palette"));
    assert_eq!(edits(&mut app).len(), 1);

    // Emptying the field doesn't select the row that takes it back.
    press(&mut app, "secondary-k");
    let it = palette(&mut app);
    app.window(|window, cx| it.update(cx, |it, cx| it.enter(menu::STATUS, window, cx)));
    app.settle();
    type_text(&mut app, "start");
    press(&mut app, "escape");
    press(&mut app, "enter");
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn only_copied_spaces(cx: &mut TestAppContext) {
    let mut app = open(cx);
    store(&mut app, |store| {
        let mut spaces = store.references(RefKind::Space).unwrap();
        spaces.push(Reference {
            kind: RefKind::Space,
            id: "99".into(),
            name: "Other".into(),
            json: json!({"id": "99", "key": "OT"}),
        });
        store.replace_references(RefKind::Space, &spaces).unwrap();
        jirst_core::sync::choose_spaces(store, &["OT".into()]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    press(&mut app, "secondary-k");
    type_text(&mut app, "alpha");
    assert!(labels(&mut app).is_empty(), "{:?}", labels(&mut app));
    // It is still a key, and not a word.
    look_for(&mut app, "AB-99");
    assert!(on(&mut app).contains("AB-99"));
    let palette = palette(&mut app).unwrap();
    app.cx
        .read(|cx| assert_eq!(palette.read(cx).groups[0].lines[0].fit, 0));
}

#[gpui_kit::test]
fn says_when_there_are_more(cx: &mut TestAppContext) {
    let items = (1..=MANY as u64 + 1).map(|id| titled(id, "Same")).collect();
    let mut app = start(cx, settings("10"), items);
    press(&mut app, "secondary-k");
    type_text(&mut app, "same");
    click_label(&mut app, "Show all work items");
    let text = "The first 200, type to find others";
    assert!(has_label(&mut app, text));
    look_for(&mut app, "AB-7");
    assert!(!has_label(&mut app, text));
}

/// The palette shows `C` with "Create work item" only where that key does it.
#[gpui_kit::test]
fn keys_beside_confluence(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(3, TO_DO, json!({}))]);
    store(&mut app, |store| {
        store.set_setting("site.confluence", "true").unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    app.click("side-confluence");
    let has_key = |app: &mut TestApp| {
        press(app, "secondary-k");
        type_text(app, "Create work item");
        // Also after sync said something.
        app.sync_says(SyncEvent::ReferencesChanged);
        let palette = palette(app).unwrap();
        let has_key = app.cx.read(|cx| {
            let mut lines = palette.read(cx).groups.iter().flat_map(|it| &it.lines);
            let line = lines.find(|it| it.row == Row::Act(Act::Create)).unwrap();
            matches!(line.look, Look::Plain { keys: Some(_), .. })
        });
        while is_on_screen(app, "palette") {
            press(app, "escape");
        }
        has_key
    };
    assert!(!has_key(&mut app));
    let shell = app.shell();
    let focus_panel = |window: &mut Window, cx: &mut App| {
        shell.update(cx, |shell, cx| {
            shell.open_item(3, window, cx);
            shell.panel.read(cx).focus.clone().focus(window, cx);
        })
    };
    app.window(focus_panel);
    app.settle();
    assert!(has_key(&mut app));
    app.window(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.panel.update(cx, |panel, cx| panel.close(cx));
            shell.go(Screen::Notifications, window, cx);
        })
    });
    app.settle();
    assert!(has_key(&mut app));
}
