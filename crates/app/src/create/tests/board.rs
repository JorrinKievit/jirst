//! "+ Create" on the board.

use std::time::Duration;

use gpui_kit::point;
use jirst_core::{
    board::{BoardKind, BoardSettings, Sprint, Swimlanes},
    edits::{Person, Place, Transition},
};

use super::*;
use crate::board::tests::{area, change_view, click_in_menu, item, settings, start as start_board};

const IN: [&str; 3] = [
    "Create a work item in To do",
    "Create a work item in In progress",
    "Create a work item in Done",
];

fn move_to(to: usize) -> Transition {
    Transition {
        id: to.to_string(),
        name: "Go".into(),
        to: status(to),
        has_form: false,
        looped: false,
    }
}

/// Types a summary in the field that has the focus, and creates it.
fn add(app: &mut TestApp, summary: &str) -> u64 {
    type_text(app, summary);
    press(app, "enter");
    let (id, new) = new_ones(app).pop().unwrap();
    assert_eq!(new.fields["summary"], summary);
    id
}

/// A board with these settings, and work items 1 and 2 to do and 3 in progress.
fn board_with(
    cx: &mut TestAppContext,
    settings: BoardSettings,
    fields: Value,
    form: Vec<FormField>,
) -> TestApp<'_> {
    let items = [(1, TO_DO), (2, TO_DO), (3, DOING)].map(|(id, at)| {
        let mut fields = fields.clone();
        fields["status"] = status(at).json;
        item(id, at, fields)
    });
    let mut app = start_board(cx, settings, items.to_vec());
    store(&mut app, |store| know(store, "1", form, &may_create()));
    app
}

fn said(app: &mut TestApp, text: &str) -> bool {
    app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut labels = all.filter_map(|it| it.label().map(String::from));
        labels.any(|it| it.contains(text))
    })
}

#[gpui_kit::test]
fn on_a_column(cx: &mut TestAppContext) {
    let mut app = start(cx);
    click_label(&mut app, IN[DOING]);
    app.window(|window, _| {
        let width = |id: &'static str| window.find(id).bounds().size.width;
        assert_eq!(width("new-card-form"), width("card-AB-3"));
        assert!(width("new-summary") > width("card-AB-3") - px(20.));
    });
    let first = add(&mut app, "Paint the shed");
    // The field is still there, and empty.
    let second = add(&mut app, "Sand the door");
    assert_eq!(
        cards(&mut app),
        [vec![1, 2], vec![3, first, second], vec![]]
    );
    let new = &new_ones(&mut app)[0].1;
    assert_eq!((&*new.status.name, new.chosen), ("Doing", true));
    assert_eq!(new.work_type["name"], "Story");
    // The card says enough.
    assert!(!is_on_screen(&mut app, "created"));
    // Nothing typed, nothing made.
    press(&mut app, "enter");
    assert_eq!(new_ones(&mut app).len(), 2);
    app.click("new-type");
    click_label(&mut app, "Epic");
    add(&mut app, "All of it");
    assert_eq!(new_ones(&mut app)[2].1.work_type["name"], "Epic");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "new-card-form"));
    // It starts with the type of the last time, and gets the first status by itself.
    click_label(&mut app, IN[TO_DO]);
    assert!(has_label(&mut app, "Work type: Epic"));
    add(&mut app, "More");
    assert!(!new_ones(&mut app)[3].1.chosen);
}

#[gpui_kit::test]
fn summary_that_is_too_long(cx: &mut TestAppContext) {
    let mut app = start(cx);
    click_label(&mut app, IN[DOING]);
    type_text(&mut app, &"a".repeat(256));
    press(&mut app, "enter");
    assert!(new_ones(&mut app).is_empty());
    assert!(said(&mut app, "a summary has at most 255 characters"));
    assert!(has_label(&mut app, "256 of 255 characters"));
    // What was typed is still there.
    press(&mut app, "backspace");
    assert!(!is_on_screen(&mut app, "summary-count"));
    press(&mut app, "enter");
    assert_eq!(new_ones(&mut app).len(), 1);
}

#[gpui_kit::test]
fn between_two_cards(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let plus = "Create a work item here";
    app.window(|window, cx| {
        let above = window.find("card-AB-1").bounds();
        let gap = point(above.center().x, above.bottom() + px(3.));
        window.pointer_move(gap, None, cx);
    });
    app.wait(Duration::from_millis(250));
    assert!(!has_label(&mut app, plus));
    app.wait(Duration::from_millis(100));
    click_label(&mut app, plus);
    assert!(!has_label(&mut app, plus));
    let first = add(&mut app, "Paint the shed");
    let second = add(&mut app, "Sand the door");
    assert_eq!(
        cards(&mut app),
        [vec![1, first, second, 2], vec![3], vec![]]
    );
    let places = edits(&mut app)
        .into_iter()
        .filter_map(|it| match it.change {
            Change::Rank { place, .. } => Some((it.item, place)),
            _ => None,
        });
    let places: Vec<_> = places.collect();
    assert_eq!(places, [first, second].map(|it| (it, Place::Before(2))));
}

#[gpui_kit::test]
fn column_with_two_statuses(cx: &mut TestAppContext) {
    let mut on_board = settings("10");
    on_board.columns[DOING].statuses = vec![DONE.to_string(), DOING.to_string()];
    on_board.columns.truncate(2);
    let mut app = board_with(cx, on_board, json!({}), story());
    click_label(&mut app, IN[DOING]);
    // Nobody knows where it can go, so the first one.
    add(&mut app, "Paint the shed");
    let mut with_form = move_to(DONE);
    with_form.has_form = true;
    store(&mut app, |store| {
        let moves = [with_form, move_to(DOING)];
        store.save_transitions(2, "0", &moves).unwrap()
    });
    add(&mut app, "Sand the door");
    let new = new_ones(&mut app);
    assert_eq!(new[0].1.status.id, DONE.to_string());
    assert_eq!(new[1].1.status.id, DOING.to_string());
}

#[gpui_kit::test]
fn not_in_this_column(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Only with a form, so not by itself.
    click_label(&mut app, IN[DONE]);
    let id = add(&mut app, "Paint the shed");
    assert_eq!(cards(&mut app), [vec![1, 2, id], vec![3], vec![]]);
    assert!(!new_ones(&mut app)[0].1.chosen);
    let why = "It is in To do. A new Story can't go to Done right away";
    assert!(said(&mut app, why));
    press(&mut app, "escape");
    // Jira can refuse one that looked possible.
    click_label(&mut app, IN[DOING]);
    let id = add(&mut app, "Sand the door");
    let real = item(5, TO_DO, json!({"status": status(TO_DO).json}));
    is_made(&mut app, id, real);
    let edit = edits(&mut app).into_iter().find(|it| it.item == 5).unwrap();
    store(&mut app, |store| {
        let reason = "No".into();
        let state = EditState::Refused { reason };
        store.set_edit_state(edit.id, state, false, None).unwrap()
    });
    let keys = vec!["AB-5".into()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    assert!(has_label(&mut app, "Open work item"));
    let edit = edits(&mut app).into_iter().find(|it| it.item == 5).unwrap();
    let why = with(&mut app, |shell, _, cx| shell.not_in_column(&edit, cx));
    assert_eq!(why.unwrap().0, "AB-5 is in To do");
}

#[gpui_kit::test]
fn filter_of_the_board(cx: &mut TestAppContext) {
    let mut on_board = settings("10");
    let filter = "labels = web AND assignee = currentUser() ORDER BY Rank";
    on_board.filter = Some(filter.into());
    let me = Person {
        id: crate::testing::session().account.account_id,
        name: "Sam".into(),
        email: None,
    };
    let fields = json!({"labels": ["web"], "assignee": me.json()});
    let mut app = board_with(cx, on_board, fields, story());
    store(&mut app, |store| {
        let labels = json!({"id": "labels", "name": "Labels", "clauseNames": ["labels"], "schema": {"system": "labels"}});
        let labels = Reference {
            kind: RefKind::Field,
            id: "labels".into(),
            name: "Labels".into(),
            json: labels,
        };
        store.save_references(&[labels]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    click_label(&mut app, IN[TO_DO]);
    let id = add(&mut app, "Paint the shed");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, id]);
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["labels"], json!(["web"]));
    assert_eq!(new.fields["assignee"]["accountId"], me.id);
    assert!(!is_on_screen(&mut app, "created"));
    // An epic has no labels here.
    app.click("new-type");
    click_label(&mut app, "Epic");
    add(&mut app, "All of it");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, id]);
    assert!(said(&mut app, "The filter of this board leaves it out"));
    app.click("open-item");
    assert!(has_label(&mut app, "Work item New"));
}

#[gpui_kit::test]
fn in_the_sprint(cx: &mut TestAppContext) {
    let mut on_board = settings("10");
    on_board.kind = BoardKind::Scrum;
    on_board.sprints = vec![Sprint {
        id: 7,
        name: "Sprint 7".into(),
        goal: None,
        end: None,
        active: true,
        start: None,
        board: 10,
        completed: None,
    }];
    let fields = json!({"customfield_9": [{"id": 7, "name": "Sprint 7", "state": "active"}]});
    let mut app = board_with(cx, on_board, fields, story());
    store(&mut app, |store| {
        let custom = "com.pyxis.greenhopper.jira:gh-sprint";
        let sprint = Reference {
            kind: RefKind::Field,
            id: "customfield_9".into(),
            name: "Sprint".into(),
            json: json!({"id": "customfield_9", "name": "Sprint", "clauseNames": ["Sprint"], "schema": {"custom": custom}}),
        };
        store.save_references(&[sprint]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    click_label(&mut app, IN[TO_DO]);
    let id = add(&mut app, "Paint the shed");
    // The form doesn't have it, so it follows.
    let follows = edits(&mut app).into_iter().any(|it| {
        matches!(&it.change, Change::Field { field, to, .. } if field == "customfield_9" && to["id"] == 7)
    });
    assert!(follows);
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, id]);
}

#[gpui_kit::test]
fn in_a_swimlane(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    // Lee has work item 3.
    let button = "Create a work item in To do, Lee";
    app.window(|window, cx| {
        let at = window.find_by_label(button).bounds().center();
        window.pointer_move(at, None, cx);
    });
    app.settle();
    click_label(&mut app, button);
    add(&mut app, "Paint the shed");
    assert_eq!(
        new_ones(&mut app)[0].1.fields["assignee"]["accountId"],
        "lee"
    );
}

#[gpui_kit::test]
fn in_a_swimlane_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    app.click("card-AB-3");
    press(&mut app, "escape");
    press(&mut app, "down");
    // Another column of the lane, which has no card.
    let button = "Create a work item in Done, Lee";
    let is_there = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.elements().into_iter();
            let mut all = all.filter(|it| it.label() == Some(button));
            all.next().and_then(|it| it.focused())
        })
    };
    for _ in 0..40 {
        if is_there(&mut app) == Some(true) {
            break;
        }
        press(&mut app, "tab");
    }
    assert_eq!(is_there(&mut app), Some(true));
    press(&mut app, "enter");
    add(&mut app, "Paint the shed");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["assignee"]["accountId"], "lee");
}

#[gpui_kit::test]
fn boards_with_more_spaces(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let beta =
        json!({"status": status(DOING).json, "project": {"id": "2", "key": "CD", "name": "Beta"}});
    store(&mut app, |store| {
        let both = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &both).unwrap();
        know(store, "2", epic(), &may_create());
        store.save_work_items(&[item(4, DOING, beta)]).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    news(&mut app, crate::board::tests::changed(&[4]));
    // That of the last card.
    click_label(&mut app, IN[DOING]);
    assert!(has_label(&mut app, "Space: Beta"));
    app.click("new-space");
    click_in_menu(&mut app, "Alpha");
    add(&mut app, "Paint the shed");
    app.click("new-space");
    click_in_menu(&mut app, "Beta");
    add(&mut app, "Sand the door");
    let new = new_ones(&mut app);
    let keys = new.iter().map(|(_, it)| it.space["key"].as_str().unwrap());
    assert_eq!(keys.collect::<Vec<_>>(), ["AB", "CD"]);
}

#[gpui_kit::test]
fn may_not_create(cx: &mut TestAppContext) {
    let mut app = start(cx);
    assert!(has_label(&mut app, IN[TO_DO]));
    let may = May::default();
    store(&mut app, |store| {
        let saved = store.save_space("1", &Vec::new(), &Vec::new(), &may, Utc::now());
        saved.unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    app.wait(Duration::from_millis(100));
    assert!(!has_label(&mut app, IN[TO_DO]));
    press(&mut app, "c");
    assert!(!dialog(&mut app));
}

#[gpui_kit::test]
fn needs_more_than_a_summary(cx: &mut TestAppContext) {
    let mut fields = story();
    fields[6].required = true;
    let mut app = start_with(cx, fields);
    click_label(&mut app, IN[DOING]);
    type_text(&mut app, "Paint the shed");
    press(&mut app, "enter");
    assert!(dialog(&mut app) && !is_on_screen(&mut app, "new-card-form"));
    app.click("edit-customfield_8");
    type_text(&mut app, "Web");
    press(&mut app, "enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["summary"], "Paint the shed");
    assert_eq!((&*new.status.name, new.chosen), ("Doing", true));
    // Nothing goes to Done by itself, and that is said here too.
    click_label(&mut app, IN[DONE]);
    type_text(&mut app, "Sell it");
    press(&mut app, "enter");
    app.click("edit-customfield_8");
    type_text(&mut app, "Web");
    press(&mut app, "enter");
    assert!(said(
        &mut app,
        "It is in To do. A new Story can't go to Done"
    ));
    // With one in the bar, what is typed on the board stays there.
    press(&mut app, "c");
    type_text(&mut app, "Half");
    press(&mut app, "escape");
    click_label(&mut app, IN[DOING]);
    type_text(&mut app, "Sand the door");
    press(&mut app, "enter");
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "new-card-form"));
    let area = area(&mut app);
    let typed = app.cx.read(|cx| area.read(cx).new_summary(cx));
    assert_eq!(typed.as_deref(), Some("Sand the door"));
}

/// What is typed stays with its board, and goes on when a new card gets its key.
#[gpui_kit::test]
fn typing_goes_on(cx: &mut TestAppContext) {
    let mut app = start(cx);
    click_label(&mut app, IN[TO_DO]);
    let new = add(&mut app, "Paint the shed");
    let area = area(&mut app);
    app.window(|window, cx| area.update(cx, |area, cx| area.type_at("", Some(new), window, cx)));
    app.settle();
    type_text(&mut app, "Sand");
    with(&mut app, |shell, window, cx| {
        shell.open_board("20", window, cx)
    });
    app.settle();
    assert!(!is_on_screen(&mut app, "new-card-form"));
    with(&mut app, |shell, window, cx| {
        shell.open_board("10", window, cx)
    });
    app.settle();
    let real = item(4, TO_DO, json!({"status": status(TO_DO).json}));
    is_made(&mut app, new, real);
    app.click("add-new");
    let (second, new) = new_ones(&mut app).pop().unwrap();
    assert_eq!(new.fields["summary"], "Sand");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, second, 4]);
}

#[gpui_kit::test]
fn lane_of_a_new_epic(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    choose(&mut app, "Work type, required: Story", "Epic");
    app.click("edit-summary");
    type_text(&mut app, "All of it");
    press(&mut app, "secondary-enter");
    let epic = new_ones(&mut app)[0].0;
    let parent = json!({"id": epic.to_string(), "key": new_key(epic)});
    with(&mut app, |shell, _, cx| {
        let change = Change::Field {
            field: "parent".into(),
            name: "Parent".into(),
            from: Value::Null,
            to: parent,
        };
        assert!(shell.edit(3, change, cx));
    });
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Epic);
    let area = area(&mut app);
    app.window(|window, cx| {
        area.update(cx, |area, cx| {
            area.type_at(&epic.to_string(), None, window, cx)
        })
    });
    app.settle();
    let kind = json!({"id": "10", "name": "Epic"});
    let real = item(4, TO_DO, json!({"summary": "All of it", "issuetype": kind}));
    is_made(&mut app, epic, real);
    let (_, child) = {
        add(&mut app, "Paint the shed");
        new_ones(&mut app).pop().unwrap()
    };
    assert_eq!(child.fields["parent"]["id"], "4");
}
