//! Moving to another space, work type or parent, on the screen.

use jirst_core::{edits::MoveTo, forms::May};

use super::{
    link::{begin, epic, wait},
    many::{menu_items, messages, select},
    remove::{allow, has_line, menu, other_space, plain, says as is_said, subtask},
    *,
};
use crate::create::tests::choose;

fn to_move(app: &mut TestApp, items: &[u64]) {
    let items = items.to_vec();
    with(app, |shell, window, cx| shell.move_items(items, window, cx));
    wait(app);
}

fn moves_of(app: &mut TestApp) -> Vec<(u64, MoveTo)> {
    let edits = edits(app).into_iter();
    let moves = edits.filter_map(|edit| match edit.change {
        Change::Move(to) => Some((edit.item, to)),
        _ => None,
    });
    moves.collect()
}

#[gpui_kit::test]
fn change_type(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2)]);
    app.click("card-AB-1");
    wait(&mut app);
    app.click("type");
    // One that is a sub-task needs a parent first.
    assert_eq!(menu_items(&mut app), ["Story", "Epic", "Sub-task…"]);
    click_label(&mut app, "Epic");
    let all = edits(&mut app);
    assert!(matches!(&all[0].change,
        Change::Field { field, to, .. } if field == "issuetype" && to["name"] == "Epic"));
    assert!(!is_on_screen(&mut app, "send-move"));

    app.click("card-AB-2");
    wait(&mut app);
    app.click("type");
    click_label(&mut app, "Sub-task…");
    wait(&mut app);
    assert!(has_label(&mut app, "Work type, required: Sub-task"));
    assert!(is_on_screen(&mut app, "send-move"));
}

#[gpui_kit::test]
fn move_item(cx: &mut TestAppContext) {
    let status = status(TO_DO).json;
    let with_effort = item(1, TO_DO, json!({"status": status, "customfield_7": 5}));
    let mut app = begin(
        cx,
        vec![with_effort, plain(2), subtask(11, 1), subtask(12, 1)],
    );
    other_space(&mut app, May::everything());
    to_move(&mut app, &[1]);
    // In its own space, nothing else is needed.
    assert!(!has_label(&mut app, "Boat, required: None"));
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    // Another space is a choice that Escape doesn't throw away.
    press(&mut app, "escape");
    assert!(is_said(&mut app, "Discard what you filled in?"));
    press(&mut app, "escape");
    wait(&mut app);
    assert!(has_label(&mut app, "2 sub-tasks move along"));
    let lost = "These aren't there, so they can get lost: Effort";
    assert!(has_label(&mut app, lost));
    // The one of the same kind is filled in.
    assert!(has_label(
        &mut app,
        "Status instead of To do, required: Open"
    ));
    app.click("send-move");
    assert!(moves_of(&mut app).is_empty());
    app.click("edit-customfield_30");
    type_text(&mut app, "Red");
    app.click("send-move");
    wait(&mut app);
    let (id, to) = moves_of(&mut app).remove(0);
    assert_eq!((id, &to.space["key"], to.parent), (1, &json!("XYZ"), None));
    assert_eq!(to.work_type["id"], "11");
    assert_eq!(to.statuses, [("0".to_string(), "20".to_string())]);
    assert_eq!(to.fields["customfield_30"], "Red");
}

#[gpui_kit::test]
fn children_of_an_epic_stay(cx: &mut TestAppContext) {
    let above = json!({"id": "1", "key": "AB-1"});
    let child = |id: u64| item(id, TO_DO, json!({"parent": above}));
    let mut app = begin(cx, vec![epic(1, json!({})), child(2), child(3)]);
    other_space(&mut app, May::everything());
    store(&mut app, |store| {
        let named = Named {
            id: "10".into(),
            name: "Epic".into(),
        };
        let forms = vec![(named.clone(), vec![])];
        let statuses = vec![(named, vec![status(TO_DO)])];
        let may = May::everything();
        store
            .save_space("2", &forms, &statuses, &may, Utc::now())
            .unwrap();
    });
    to_move(&mut app, &[1]);
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    assert!(has_label(&mut app, "Its 2 child items stay in AB"));
}

#[gpui_kit::test]
fn while_moving(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2), subtask(11, 1)]);
    other_space(&mut app, May::everything());
    app.click("card-AB-1");
    to_move(&mut app, &[1]);
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    app.click("edit-customfield_30");
    type_text(&mut app, "Red");
    app.click("send-move");
    wait(&mut app);
    let line = "Moving to XYZ… You can change it again after that.";
    assert!(has_label(&mut app, line));
    assert!(!is_on_screen(&mut app, "status"));
    let all = menu(&mut app, 1);
    press(&mut app, "escape");
    assert_eq!(
        all,
        [
            "Copy link",
            "Copy key",
            "Copy git command",
            "Open in browser",
            "Open in a tab"
        ]
    );
    // Its sub-task goes along, and can't be stopped by itself.
    with(&mut app, |shell, window, cx| {
        shell.open_item(11, window, cx)
    });
    wait(&mut app);
    assert!(has_label(&mut app, line));
    assert!(!is_on_screen(&mut app, "stop-move"));

    with(&mut app, |shell, window, cx| shell.open_item(1, window, cx));
    wait(&mut app);
    app.click("stop-move");
    wait(&mut app);
    assert!(moves_of(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "status"));
}

#[gpui_kit::test]
fn to_and_from_sub_task(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2), subtask(11, 1)]);
    let all = menu(&mut app, 11);
    press(&mut app, "escape");
    assert!(all.contains(&"Convert to work item".to_string()));
    with(&mut app, |shell, window, cx| shell.convert(11, window, cx));
    wait(&mut app);
    assert!(has_label(&mut app, "Work type, required: Story"));
    app.click("send-move");
    wait(&mut app);
    let (id, to) = moves_of(&mut app).remove(0);
    assert_eq!((id, to.parent), (11, None));
    let edit = edits(&mut app).remove(0);
    with(&mut app, |shell, _, cx| assert!(shell.take_back(&edit, cx)));

    // One with sub-tasks can't become one.
    let said = messages(&mut app);
    with(&mut app, |shell, window, cx| shell.convert(1, window, cx));
    assert_eq!(messages(&mut app), said + 1);
    assert!(!is_on_screen(&mut app, "send-move"));

    with(&mut app, |shell, window, cx| shell.convert(2, window, cx));
    wait(&mut app);
    // Without a parent, it goes nowhere.
    app.click("send-move");
    assert!(moves_of(&mut app).is_empty());
    app.click("edit-parent");
    type_text(&mut app, "AB-1");
    wait(&mut app);
    press(&mut app, "enter");
    app.click("send-move");
    wait(&mut app);
    let (id, to) = moves_of(&mut app).remove(0);
    assert_eq!((id, to.parent), (2, Some(1)));
}

#[gpui_kit::test]
fn may_not_move(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    let only = |move_away: bool, change_many: bool| May {
        move_away,
        change_many,
        ..May::default()
    };
    allow(&mut app, only(true, true));
    assert!(has_line(&mut app, "Move") && !has_line(&mut app, "Move in browser"));
    allow(&mut app, only(true, false));
    assert!(!has_line(&mut app, "Move") && has_line(&mut app, "Move in browser"));
    assert!(!has_line(&mut app, "Convert to sub-task"));
    allow(&mut app, only(false, true));
    assert!(!has_line(&mut app, "Move") && !has_line(&mut app, "Move in browser"));
}

#[gpui_kit::test]
fn move_several(cx: &mut TestAppContext) {
    let mut app = begin(cx, (1..=4).map(plain).collect());
    other_space(&mut app, May::everything());
    select(&mut app, &[1, 2, 3]);
    menu(&mut app, 1);
    click_label(&mut app, "Move");
    wait(&mut app);
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    app.click("edit-customfield_30");
    type_text(&mut app, "Red");
    app.click("send-move");
    wait(&mut app);
    let all = moves_of(&mut app);
    let ids: Vec<u64> = all.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert!(
        all.iter()
            .all(|(_, to)| to.fields["customfield_30"] == "Red")
    );
}

#[gpui_kit::test]
fn unknown_space_offline(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    store(&mut app, |store| {
        let forms = store.save_space("1", &[], &vec![], &May::everything(), Utc::now());
        forms.unwrap();
    });
    to_move(&mut app, &[1]);
    let text = "Jirst doesn't know this space yet, and there's no connection";
    assert!(has_label(&mut app, text));
    // What can't be done isn't there.
    assert!(!is_on_screen(&mut app, "send-move"));
    app.click("ask-again");
    wait(&mut app);
    assert!(has_label(&mut app, text));
}

#[gpui_kit::test]
fn after_a_move(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    app.click("card-AB-1");
    let mut moved = plain(1);
    moved.key = "XYZ-9".into();
    moved.space_key = "XYZ".into();
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    let keys = vec!["AB-1".into(), "XYZ-9".into()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    assert!(has_label(&mut app, "Work item XYZ-9"));
}

#[gpui_kit::test]
fn type_without_the_status(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    store(&mut app, |store| {
        let named = |id: &str, name: &str| Named {
            id: id.into(),
            name: name.into(),
        };
        let summary = vec![field("summary", "Summary", true, FieldKind::Text)];
        let kinds = [named("11", "Story"), named("10", "Epic")];
        let forms = kinds.clone().map(|kind| (kind, summary.clone())).to_vec();
        let [story, epic] = kinds;
        let statuses = vec![(story, vec![status(TO_DO)]), (epic, vec![status(DOING)])];
        let may = May::everything();
        store
            .save_space("1", &forms, &statuses, &may, Utc::now())
            .unwrap();
    });
    app.click("card-AB-1");
    wait(&mut app);
    app.click("type");
    assert_eq!(menu_items(&mut app), ["Story", "Epic…"]);
    click_label(&mut app, "Epic…");
    wait(&mut app);
    assert!(has_label(
        &mut app,
        "Status instead of To do, required: Doing"
    ));
}

#[gpui_kit::test]
fn late_answer_about_a_space(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    other_space(&mut app, May::everything());
    store(&mut app, |store| {
        let new = crate::testing::space("3", "NEW", "Newer");
        store.save_references(&[new]).unwrap();
        let may = May::everything();
        store
            .save_space("3", &[], &vec![], &may, Utc::now())
            .unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    to_move(&mut app, &[1]);
    // Jira is still asked about this one when someone takes another.
    choose(&mut app, "Space, required: Alpha", "Newer");
    choose(&mut app, "Space, required: Newer", "Xylo");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "edit-customfield_30"));
    let text = "Jirst doesn't know this space yet, and there's no connection";
    assert!(!has_label(&mut app, text));
}

#[gpui_kit::test]
fn parent_of_another_space(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), subtask(11, 1)]);
    other_space(&mut app, May::everything());
    to_move(&mut app, &[11]);
    app.click("send-move");
    assert!(is_said(&mut app, "Choose another space"));
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    app.click("send-move");
    // It needs one there.
    assert!(moves_of(&mut app).is_empty());
}

#[gpui_kit::test]
fn codes_arent_lost(cx: &mut TestAppContext) {
    let status = status(TO_DO).json;
    let fields = json!({"status": status, "customfield_7": 5, "customfield_9": "0|i00:",
        "priority": {"id": "3", "name": "Medium"}});
    let mut app = begin(cx, vec![item(1, TO_DO, fields)]);
    other_space(&mut app, May::everything());
    store(&mut app, |store| {
        let mut fields = crate::create::tests::story();
        fields.push(field("customfield_9", "Rank", false, FieldKind::Unknown));
        fields.push(field("priority", "Priority", false, FieldKind::Unknown));
        crate::create::tests::know(store, "1", fields, &May::everything());
        let schema = json!({"custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"});
        let rank = Reference {
            kind: RefKind::Field,
            id: "customfield_9".into(),
            name: "Rank".into(),
            json: json!({"schema": schema}),
        };
        store.save_references(&[rank]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    to_move(&mut app, &[1]);
    choose(&mut app, "Space, required: Alpha", "Xylo");
    wait(&mut app);
    let line = "These aren't there, so they can get lost: Effort";
    assert!(has_label(&mut app, line));
}
