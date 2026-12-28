//! Deleting and archiving, on the screen.

use jirst_core::forms::May;

use super::{
    link::{begin, epic, wait},
    many::{menu_items, of, panel_item, select},
    *,
};
use crate::{
    create::tests::{know, story},
    testing::space,
    window_tabs::tests::{ctrl, tabs},
};

/// A sub-task as Jira gives it.
pub(super) fn subtask(id: u64, parent: u64) -> WorkItem {
    let parent = json!({"id": parent.to_string(), "key": format!("AB-{parent}")});
    let kind = json!({"id": "13", "name": "Sub-task", "subtask": true});
    item(id, TO_DO, json!({"parent": parent, "issuetype": kind}))
}

pub(super) fn plain(id: u64) -> WorkItem {
    let now = status(TO_DO).json;
    item(id, TO_DO, json!({"status": now}))
}

pub(super) fn allow(app: &mut TestApp, may: May) {
    store(app, |store| know(store, "1", story(), &may));
}

/// Opens the menu of a card, and gives what is in it.
pub(super) fn menu(app: &mut TestApp, id: u64) -> Vec<String> {
    with(app, |shell, window, cx| {
        shell.open_card_menu(id, window, cx)
    });
    menu_items(app)
}

pub(super) fn has_line(app: &mut TestApp, name: &str) -> bool {
    let all = menu(app, 1);
    press(app, "escape");
    all.iter().any(|it| it == name)
}

pub(super) fn delete(app: &mut TestApp, items: &[u64]) {
    let items = items.to_vec();
    with(app, |shell, window, cx| shell.delete(items, window, cx));
    wait(app);
}

/// Whether the lists and the board know this work item.
fn is_known(app: &mut TestApp, id: u64) -> bool {
    let area = area(app);
    app.cx
        .read(|cx| area.read(cx).index().unwrap().item(id).is_some())
}

pub(super) fn says(app: &mut TestApp, text: &str) -> bool {
    app.window(|window, _| {
        let all = window.elements();
        all.iter()
            .any(|it| it.label().is_some_and(|label| label.contains(text)))
    })
}

#[gpui_kit::test]
fn delete_one(cx: &mut TestAppContext) {
    let mut app = begin(
        cx,
        vec![plain(1), plain(2), subtask(11, 1), subtask(12, 1), plain(3)],
    );
    let vote = Change::Vote { on: true };
    with(&mut app, |shell, _, cx| {
        assert!(shell.edit(11, vote.clone(), cx))
    });
    app.click("card-AB-1");
    menu(&mut app, 1);
    click_label(&mut app, "Delete");
    wait(&mut app);
    assert!(says(&mut app, "Delete AB-1?"));
    assert!(has_label(&mut app, "2 sub-tasks go too: AB-11, AB-12"));
    let waiting = "1 change that Jira doesn't have yet is lost";
    assert!(has_label(&mut app, waiting));

    // Not without the word.
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Type Delete first"));
    type_text(&mut app, "Delete");

    // Someone else adds a sub-task meanwhile.
    store(&mut app, |store| {
        store.save_work_items(&[subtask(13, 1)]).unwrap()
    });
    press(&mut app, "enter");
    assert!(says(&mut app, "AB-13 was added just now"));
    assert_eq!(edits(&mut app).len(), 1);

    // And something changes in it.
    with(&mut app, |shell, _, cx| {
        assert!(shell.edit(12, Change::Vote { on: true }, cx))
    });
    type_text(&mut app, "delete");
    press(&mut app, "enter");
    assert!(says(&mut app, "Something changed just now"));
    assert_eq!(edits(&mut app).len(), 2);
    type_text(&mut app, "delete");
    press(&mut app, "enter");
    wait(&mut app);
    let all = edits(&mut app);
    let Some(Change::Delete { subtasks }) = of(&all, 1).first().copied().cloned() else {
        panic!("{all:?}")
    };
    let subtasks: Vec<u64> = subtasks.into_iter().map(|(id, _)| id).collect();
    assert_eq!(subtasks, [11, 12, 13]);
    // The next card is there to go on with.
    assert_eq!(cards(&mut app)[TO_DO], [2, 3]);
    assert_eq!(panel_item(&mut app), Some(2));

    // Everything comes back when Jira doesn't do it.
    let edit = all.iter().find(|it| it.item == 1).unwrap().clone();
    with(&mut app, |shell, _, cx| assert!(shell.take_back(&edit, cx)));
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
    assert!(is_known(&mut app, 12));
}

#[gpui_kit::test]
fn delete_several(cx: &mut TestAppContext) {
    let mut items: Vec<WorkItem> = (1..=7).map(plain).collect();
    items.push(subtask(21, 1));
    let mut app = begin(cx, items);
    select(&mut app, &[1, 2, 3, 4, 5, 6]);
    assert!(menu(&mut app, 1).contains(&"Delete".to_string()));
    click_label(&mut app, "Delete");
    wait(&mut app);
    assert!(says(&mut app, "Delete 6 work items?"));
    let few = "AB-1, AB-2, AB-3, AB-4, AB-5 and 1 more";
    assert!(has_label(&mut app, few));
    assert!(has_label(&mut app, "1 sub-task goes too: AB-21"));
    app.click("show-all-keys");
    assert!(has_label(&mut app, "AB-1, AB-2, AB-3, AB-4, AB-5, AB-6"));
    type_text(&mut app, "Delete");
    press(&mut app, "enter");
    wait(&mut app);
    let all = edits(&mut app);
    let ids: Vec<u64> = all.iter().map(|edit| edit.item).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6]);
    assert_eq!(cards(&mut app)[TO_DO], [7]);
}

#[gpui_kit::test]
fn other_subtasks_in_jira(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    let change = Change::Delete { subtasks: vec![] };
    with(&mut app, |shell, _, cx| assert!(shell.edit(1, change, cx)));
    let id = edits(&mut app)[0].id;
    let theirs = json!([{"id": "11", "key": "AB-11"}]);
    set(&mut app, id, EditState::Conflict { theirs }, false, None);
    pending(&mut app);
    assert!(row(&mut app).contains("It has other sub-tasks now"));
    assert!(has_label(&mut app, "Delete these too: AB-1"));
    click_label(&mut app, "Don't delete: AB-1");
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [1]);
}

#[gpui_kit::test]
fn children_stay(cx: &mut TestAppContext) {
    let above = json!({"id": "1", "key": "AB-1"});
    let child = item(2, TO_DO, json!({"parent": above}));
    let mut app = begin(cx, vec![epic(1, json!({})), child]);
    delete(&mut app, &[1]);
    let line = "1 child item stays, without this parent";
    assert!(has_label(&mut app, line));
}

#[gpui_kit::test]
fn who_may(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), subtask(11, 1)]);
    for name in ["Delete", "Archive", "Move", "Clone"] {
        assert!(has_line(&mut app, name), "{name}");
    }
    assert!(!has_line(&mut app, "Restore") && !has_line(&mut app, "Archive in browser"));
    // A sub-task goes with its parent.
    let all = menu(&mut app, 11);
    press(&mut app, "escape");
    assert!(!all.contains(&"Archive".to_string()) && all.contains(&"Delete".to_string()));
    // Jira's API only lets an admin do it.
    let archive = May {
        archive: true,
        ..May::default()
    };
    allow(&mut app, archive);
    assert!(has_line(&mut app, "Archive in browser"));
    assert!(!has_line(&mut app, "Archive") && !has_line(&mut app, "Delete"));
}

#[gpui_kit::test]
fn archive(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2), subtask(11, 1)]);
    menu(&mut app, 1);
    click_label(&mut app, "Archive");
    wait(&mut app);
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    assert!(!is_known(&mut app, 11));
    assert!(has_label(&mut app, "Archived AB-1 with 1 sub-task"));

    // Opened by its key, it says what it is, and nothing in it can change.
    press(&mut app, "secondary-k");
    type_text(&mut app, "AB-1");
    press(&mut app, "enter");
    assert_eq!(app.cx.opened_url(), None);
    wait(&mut app);
    let line = "This work item is archived, so nobody can change it.";
    assert!(has_label(&mut app, line));
    assert!(!is_on_screen(&mut app, "status") && !is_on_screen(&mut app, "add-link"));
    assert!(!is_on_screen(&mut app, "comment-in-browser"));
    let before = edits(&mut app).len();
    press(&mut app, "w");
    assert_eq!(edits(&mut app).len(), before);
    let all = menu(&mut app, 1);
    press(&mut app, "escape");
    assert_eq!(
        all,
        [
            "Copy link",
            "Copy key",
            "Copy git command",
            "Open in browser",
            "Open in a tab",
            "Restore"
        ]
    );
    app.click("restore-item");
    wait(&mut app);
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    assert!(is_known(&mut app, 11));
    assert!(is_on_screen(&mut app, "status"));
}

/// Jira gave it another key, and the board doesn't know that yet.
#[gpui_kit::test]
fn archive_after_the_key_changed(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2)]);
    let mut moved = plain(1);
    moved.key = "AB-9".into();
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    with(&mut app, |shell, window, cx| {
        shell.archive(vec![1], window, cx)
    });
    wait(&mut app);
    assert!(has_label(&mut app, "Archived AB-9"));
}

#[gpui_kit::test]
fn restore_from_a_subtask(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), subtask(11, 1)]);
    menu(&mut app, 1);
    click_label(&mut app, "Archive");
    wait(&mut app);
    press(&mut app, "secondary-k");
    type_text(&mut app, "AB-11");
    press(&mut app, "enter");
    wait(&mut app);
    let line =
        "This work item is archived, so nobody can change it. It comes back with its parent, AB-1.";
    assert!(has_label(&mut app, line) && has_label(&mut app, "Restore AB-1"));
    app.click("restore-item");
    wait(&mut app);
    assert!(is_known(&mut app, 1) && is_known(&mut app, 11));
    assert!(!has_label(&mut app, line));
}

#[gpui_kit::test]
fn restore_in_the_message(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2)]);
    with(&mut app, |shell, window, cx| {
        shell.archive(vec![1, 2], window, cx)
    });
    wait(&mut app);
    assert!(has_label(&mut app, "Archived 2 work items"));
    assert!(cards(&mut app)[TO_DO].is_empty());
    app.click("restore");
    wait(&mut app);
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);

    // In the panel, the line there says it.
    app.click("card-AB-1");
    wait(&mut app);
    with(&mut app, |shell, window, cx| {
        shell.archive(vec![1], window, cx)
    });
    wait(&mut app);
    assert!(is_on_screen(&mut app, "restore-item"));
    assert!(!has_label(&mut app, "Archived AB-1"));
}

#[gpui_kit::test]
fn archive_instead(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    delete(&mut app, &[1]);
    app.click("archive-instead");
    wait(&mut app);
    assert!(matches!(edits(&mut app)[0].change, Change::Archive));
    assert!(!is_on_screen(&mut app, "delete-items"));
}

#[gpui_kit::test]
fn plan_without_archiving(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    with(&mut app, |shell, window, cx| {
        shell.archive(vec![1], window, cx)
    });
    let id = edits(&mut app)[0].id;
    let reason = "Archiving isn't available on your plan".to_string();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    assert!(says(&mut app, "Archiving isn't available on your plan"));
    assert_eq!(cards(&mut app)[TO_DO], [1]);
}

/// Space 2, where nothing has the statuses of space 1.
pub(super) fn other_space(app: &mut TestApp, may: May) {
    store(app, |store| {
        store.save_references(&[space("2", "XYZ", "Xylo")]).unwrap();
        let named = |id: &str, name: &str| Named {
            id: id.into(),
            name: name.into(),
        };
        let new = |id: &str, name: &str, category: &str| {
            let category = json!({"key": category});
            StatusRef::of(&json!({"id": id, "name": name, "statusCategory": category})).unwrap()
        };
        let statuses = vec![new("20", "Open", "new"), new("21", "Closed", "done")];
        let summary = || field("summary", "Summary", true, FieldKind::Text);
        let parent = field("parent", "Parent", true, FieldKind::Parent);
        let boat = field("customfield_30", "Boat", true, FieldKind::Text);
        let forms = vec![
            (named("11", "Story"), vec![summary(), boat]),
            (named("13", "Sub-task"), vec![summary(), parent]),
        ];
        let kinds = forms.iter().map(|it| (it.0.clone(), statuses.clone()));
        let kinds: Vec<_> = kinds.collect();
        store
            .save_space("2", &forms, &kinds, &may, Utc::now())
            .unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

/// In a tab of its own, nothing goes on to the next card, and it can't come back.
#[gpui_kit::test]
fn delete_in_its_own_tab(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2), plain(3)]);
    ctrl(&mut app, "card-AB-1");
    press(&mut app, "secondary-2");
    delete(&mut app, &[1]);
    type_text(&mut app, "Delete");
    press(&mut app, "enter");
    wait(&mut app);
    assert!(!is_known(&mut app, 1));
    assert_eq!(panel_item(&mut app), None);
    press(&mut app, "secondary-w");
    press(&mut app, "secondary-shift-t");
    let all = tabs(&mut app);
    assert!(!all.iter().any(|it| it.contains("AB-")), "{all:?}");
}
