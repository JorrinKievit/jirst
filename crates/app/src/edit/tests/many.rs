//! Several work items at once, from the selection up to the edits that come from it.

use std::time::Duration;

use gpui_kit::{
    Modifiers, MouseButton,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::edits::Place;

use super::{
    drag::{column, drop_at_once, everywhere, hold_at, know, near, pick, release, said},
    *,
};
use crate::{
    board::tests::{change_view, lists, subtask},
    testing::{board, space},
};

const FLAG: &str = "customfield_7";
const LABELS: &str = "labels";

fn at(id: u64, status: usize) -> WorkItem {
    item(
        id,
        status,
        json!({"status": super::status(status).json, "labels": ["old"]}),
    )
}

/// These cards, which can go everywhere, and a form with priority and labels.
fn open_with(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let ids: Vec<u64> = items.iter().map(|item| item.id).collect();
    let references = vec![
        space("1", "AB", "Alpha"),
        Reference {
            json: json!({"id": "2", "key": "SD", "name": "Desk",
                "projectTypeKey": "service_desk"}),
            ..space("2", "SD", "Desk")
        },
        board("10", "Alpha board", Some(1), "software"),
    ];
    let mut app = TestApp::with_copy(cx, references, |store| {
        lists(store);
        let mut fields = store.references(RefKind::Field).unwrap();
        for (id, name, kind) in [
            (FLAG, "Flagged", "multicheckboxes"),
            (LABELS, "labels", "labels"),
        ] {
            let custom = format!("com.atlassian.jira.plugin.system.customfieldtypes:{kind}");
            fields.push(Reference {
                kind: RefKind::Field,
                id: id.into(),
                name: name.into(),
                json: json!({"id": id, "name": name, "untranslatedName": name,
                    "clauseNames": [name], "schema": {"type": "array", "custom": custom}}),
            });
        }
        store.replace_references(RefKind::Field, &fields).unwrap();
        store.save_work_items(&items).unwrap();
        store.save_board(&settings("10"), &[]).unwrap();
        store.set_setting("app.recent_boards", r#"["10"]"#).unwrap();
    });
    app.settle();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    for id in ids {
        know(&mut app, id, &everywhere());
    }
    app
}

/// Work items 1 to 4 to do, and 5 and 6 in progress.
fn six(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=6).map(|id| at(id, if id < 5 { TO_DO } else { DOING }));
    open_with(cx, items.collect())
}

fn click_with(app: &mut TestApp, id: u64, modifiers: Modifiers) {
    app.window(|window, cx| {
        window.click_with_modifiers(format!("card-AB-{id}"), modifiers, cx);
    });
    app.settle();
}

fn ctrl(app: &mut TestApp, id: u64) {
    let modifiers = app.cx.read(Modifiers::secondary_key);
    click_with(app, id, modifiers);
}

fn shift(app: &mut TestApp, id: u64) {
    click_with(app, id, Modifiers::shift());
}

fn selected(app: &mut TestApp) -> Vec<u64> {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).selected().to_vec())
}

/// Selects these cards.
pub(super) fn select(app: &mut TestApp, ids: &[u64]) {
    let area = area(app);
    area.update(app.cx, |area, cx| area.select(None, cx));
    for id in ids {
        ctrl(app, *id);
    }
    assert_eq!(selected(app), ids);
}

pub(super) fn panel_item(app: &mut TestApp) -> Option<u64> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel.read(cx).item())
}

pub(super) fn messages(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

pub(super) fn of(edits: &[Edit], id: u64) -> Vec<&Change> {
    let edits = edits.iter().filter(|edit| edit.item == id);
    edits.map(|edit| &edit.change).collect()
}

/// Holds a card above a column.
fn hold(app: &mut TestApp, card: &'static str, to: usize) -> Point<Pixels> {
    pick(app, card);
    let to = column(app, to);
    hold_at(app, to);
    to
}

fn let_go(app: &mut TestApp, at: Point<Pixels>) {
    release(app, at);
    app.wait(Duration::from_secs(1));
}

pub(super) fn menu_items(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let rows = window.elements().into_iter();
        let rows = rows.filter(|it| it.role() == Some(Role::MenuItem));
        rows.filter_map(|it| it.label().map(String::from)).collect()
    })
}

#[gpui_kit::test]
fn select_several(cx: &mut TestAppContext) {
    let mut app = six(cx);
    app.click("card-AB-1");
    assert_eq!(panel_item(&mut app), Some(1));
    ctrl(&mut app, 3);
    assert_eq!(selected(&mut app), [1, 3]);
    // The panel stays on the last one.
    assert_eq!(panel_item(&mut app), Some(3));
    assert!(has_label(&mut app, "2 selected"));
    ctrl(&mut app, 3);
    assert_eq!(selected(&mut app), [1]);
    assert!(!is_on_screen(&mut app, "several"));
    shift(&mut app, 4);
    assert_eq!(selected(&mut app), [1, 2, 3, 4]);
    // One of another column comes with it, and nothing in between.
    ctrl(&mut app, 6);
    assert_eq!(selected(&mut app), [1, 2, 3, 4, 6]);
    // Back to the one in the panel, then the panel, then none.
    press(&mut app, "escape");
    assert_eq!(selected(&mut app), [6]);
    press(&mut app, "escape");
    assert_eq!(panel_item(&mut app), None);
    press(&mut app, "escape");
    assert_eq!(selected(&mut app), [0; 0]);

    // From the keyboard, without a panel.
    press(&mut app, "j");
    press(&mut app, "shift-j");
    press(&mut app, "shift-j");
    assert_eq!(selected(&mut app), [1, 2, 3]);
    press(&mut app, "shift-k");
    assert_eq!(selected(&mut app), [1, 2]);
    assert_eq!(panel_item(&mut app), None);
    press(&mut app, "escape");
    assert_eq!(selected(&mut app), [0; 0]);
}

#[gpui_kit::test]
fn selection_and_sync(cx: &mut TestAppContext) {
    let mut app = six(cx);
    select(&mut app, &[1, 2, 3]);
    store(&mut app, |store| {
        let mut gone = at(3, TO_DO);
        gone.fields["status"] = json!({"id": "99", "name": "Elsewhere"});
        gone.updated += TimeDelta::seconds(5);
        store.save_work_items(&[gone]).unwrap();
    });
    news(&mut app, changed(&[3]));
    assert_eq!(selected(&mut app), [1, 2]);
    // A filter does the same.
    change_view(&mut app, |view| view.filters.text = "item 2".into());
    assert_eq!(selected(&mut app), [2]);
}

#[gpui_kit::test]
fn over_a_thousand(cx: &mut TestAppContext) {
    let items = (1..=1200).map(|id| at(id, TO_DO)).collect::<Vec<_>>();
    let mut app = start(cx, settings("10"), items);
    app.click("card-AB-1");
    let area = area(&mut app);
    let said = said(&mut app);
    area.update(app.cx, |area, cx| area.select_more(1200, true, cx));
    app.settle();
    assert_eq!(selected(&mut app).len(), 1000);
    assert_eq!(*said.borrow(), ["You can change 1,000 at once"]);
}

#[gpui_kit::test]
fn drag_several(cx: &mut TestAppContext) {
    let mut app = six(cx);
    know(&mut app, 3, &everywhere()[..2]);
    select(&mut app, &[4, 1, 3, 2]);
    let to = hold(&mut app, "card-AB-1", DONE);
    assert!(has_label(&mut app, "3 of 4 can go here"));
    let said = said(&mut app);
    let_go(&mut app, to);
    assert_eq!(cards(&mut app), [vec![3], vec![5, 6], vec![1, 2, 4]]);
    assert_eq!(*said.borrow(), ["AB-3 can't go to Done from here"]);
    assert_eq!(edits(&mut app).len(), 3);

    // Between two cards they keep their order.
    select(&mut app, &[4, 1, 2]);
    hold(&mut app, "card-AB-4", DOING);
    let to = near(&mut app, "card-AB-6", -10.);
    hold_at(&mut app, to);
    assert!(is_on_screen(&mut app, "drop-line"));
    let_go(&mut app, to);
    assert_eq!(cards(&mut app)[DOING], [5, 1, 2, 4, 6]);
    let edits = edits(&mut app);
    let places = edits.iter().filter_map(|edit| match &edit.change {
        Change::Rank { place, .. } => Some((edit.item, *place)),
        _ => None,
    });
    let expected = [
        (1, Place::Before(6)),
        (2, Place::After(1)),
        (4, Place::After(2)),
    ];
    assert_eq!(places.collect::<Vec<_>>(), expected);
}

#[gpui_kit::test]
fn drag_one_that_is_not_selected(cx: &mut TestAppContext) {
    let mut app = six(cx);
    select(&mut app, &[1, 2]);
    let to = hold(&mut app, "card-AB-4", DONE);
    let_go(&mut app, to);
    assert_eq!(cards(&mut app)[DONE], [4]);
    assert_eq!(selected(&mut app), [1, 2]);
}

#[gpui_kit::test]
fn form_for_several(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let fake = Fake {
        form: Mutex::new(Some(vec![field(
            "customfield_9",
            "Hours",
            true,
            FieldKind::Number,
        )])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    // 1 and 2 have the same form, and 3 another one.
    let close = |id, name| vec![transition(id, name, DONE, true)];
    know(&mut app, 1, &close("7", "Close"));
    know(&mut app, 2, &close("7", "Close"));
    know(&mut app, 3, &close("8", "Finish"));
    select(&mut app, &[1, 2, 3, 4]);
    let to = hold(&mut app, "card-AB-1", DONE);
    let_go(&mut app, to);
    // They wait in the new column.
    assert_eq!(cards(&mut app)[DONE], [4, 1, 2, 3]);
    assert_eq!(edits(&mut app).len(), 1);
    assert!(has_label(&mut app, "For 2 work items"));
    // Cancel leaves only that group where it was.
    app.click("cancel");
    app.wait(Duration::from_secs(1));
    assert_eq!(cards(&mut app), [vec![1, 2], vec![5, 6], vec![4, 3]]);
    assert!(is_on_screen(&mut app, "send-form"));
    app.click("edit-customfield_9");
    type_text(&mut app, "3");
    app.click("send-form");
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "send-form"));
    let all = edits(&mut app);
    assert!(
        matches!(of(&all, 3)[0], Change::Status { form: Some(form), .. } if form["customfield_9"] == 3.0)
    );

    // Filled in once, for both.
    select(&mut app, &[1, 2]);
    let to = hold(&mut app, "card-AB-1", DONE);
    let_go(&mut app, to);
    app.click("edit-customfield_9");
    type_text(&mut app, "5");
    let comment = app.window(|window, _| {
        let inputs = window.find_all_by_role(Role::MultilineTextInput);
        inputs.last().unwrap().bounds().center()
    });
    click_at(&mut app, comment);
    type_text(&mut app, "Together");
    app.click("send-form");
    app.wait(Duration::from_secs(1));
    let all = edits(&mut app);
    for id in [1, 2] {
        let changes = of(&all, id);
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(
            matches!(changes[0], Change::Status { form: Some(form), .. } if form["customfield_9"] == 5.0)
        );
        assert!(matches!(changes[1], Change::AddComment { .. }));
    }
    assert_eq!(cards(&mut app)[DONE], [3, 4, 1, 2]);
}

fn edit_form(app: &mut TestApp, fields: Vec<FormField>) {
    let edit_form = Mutex::new(Some(fields));
    jira(
        app,
        Fake {
            edit_form,
            ..Fake::default()
        },
    );
}

fn items_field(id: &str, name: &str, kind: FieldKind) -> FormField {
    FormField {
        operations: vec!["add".into(), "set".into(), "remove".into()],
        ..field(id, name, false, kind)
    }
}

fn click_at(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    app.wait(Duration::from_secs(1));
}

fn choose(app: &mut TestApp, field: &str, how: &str) {
    app.click(format!("how-{field}"));
    click_label(app, how);
}

#[gpui_kit::test]
fn edit_fields(cx: &mut TestAppContext) {
    let mut app = six(cx);
    edit_form(
        &mut app,
        vec![
            field("summary", "Summary", true, FieldKind::Text),
            field("priority", "Priority", false, choice(&["Low", "High"])),
            items_field(LABELS, "Labels", FieldKind::Labels),
        ],
    );
    select(&mut app, &[1, 2, 5]);
    app.click("several-fields");
    let corner = app.window(|window, _| window.find("dialog-0").bounds().origin);
    let corner = corner + point(px(8.), px(8.));
    assert!(has_label(&mut app, "Priority: Keep as it is"));
    assert!(has_label(&mut app, "Labels: Keep as it is"));
    assert!(!is_on_screen(&mut app, "row-summary"));
    app.click("save-fields");
    assert!(is_on_screen(&mut app, "save-fields"));

    choose(&mut app, "priority", "Change to");
    // Nothing chosen would make it empty on all of them.
    click_at(&mut app, corner);
    app.click("save-fields");
    assert!(edits(&mut app).is_empty());
    app.click("edit-priority");
    type_text(&mut app, "high");
    press(&mut app, "enter");
    choose(&mut app, "labels", "Add");
    type_text(&mut app, "new");
    press(&mut app, "enter");
    assert!(has_label(
        &mut app,
        "Change labels and priority of 3 work items"
    ));
    // The list with labels stays open for the next one, until a click next to it.
    click_at(&mut app, corner);
    app.click("save-fields");
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "save-fields"));
    let all = edits(&mut app);
    assert_eq!(all.len(), 6, "{all:?}");
    for id in [1, 2, 5] {
        let changes = of(&all, id);
        let labels = changes.iter().find_map(|it| match it {
            Change::Items { add, remove, .. } => Some((add.clone(), remove.clone())),
            _ => None,
        });
        assert_eq!(labels, Some((vec![json!("new")], vec![])));
        assert!(
            changes
                .iter()
                .any(|it| matches!(it, Change::Field { to, .. } if to["name"] == "High"))
        );
    }

    // "Replace with" takes the old ones away, and what is there already stays.
    app.click("several-fields");
    choose(&mut app, "labels", "Replace with");
    type_text(&mut app, "new");
    press(&mut app, "enter");
    click_at(&mut app, corner);
    app.click("save-fields");
    app.wait(Duration::from_secs(1));
    let item = store(&mut app, |store| store.work_item("AB-1").unwrap().unwrap());
    assert_eq!(item.fields["labels"], json!(["new"]));
}

#[gpui_kit::test]
fn escape_asks_before_it_loses_fields(cx: &mut TestAppContext) {
    let mut app = six(cx);
    edit_form(
        &mut app,
        vec![items_field(LABELS, "Labels", FieldKind::Labels)],
    );
    select(&mut app, &[1, 2]);
    app.click("several-fields");
    choose(&mut app, "labels", "Clear");
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(is_on_screen(&mut app, "save-fields"));
    click_label(&mut app, "Discard");
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "save-fields"));
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn everything_from_the_menu(cx: &mut TestAppContext) {
    let mut app = six(cx);
    // "Archive" and "Delete" wait until Jira said that they are allowed.
    super::remove::allow(&mut app, jirst_core::forms::May::everything());
    select(&mut app, &[1, 2]);
    press(&mut app, "shift-f10");
    let expected = [
        "Change status",
        "Edit fields",
        "Assign to",
        "Assign to me",
        "Comment",
        "Add flag",
        "Watch",
        "Move",
        "Archive",
        "Delete",
    ];
    assert_eq!(menu_items(&mut app), expected);
    click_label(&mut app, "Watch");
    let all = edits(&mut app);
    assert_eq!(all.len(), 2);
    assert!(
        all.iter()
            .all(|it| matches!(it.change, Change::Watch { on: true, .. }))
    );
    // One outside the selection is only about that card.
    app.window(|window, cx| window.right_click("card-AB-5", cx));
    app.settle();
    let items = menu_items(&mut app);
    assert!(items.contains(&"Copy key".to_string()), "{items:?}");
    press(&mut app, "escape");

    press(&mut app, "i");
    let all = edits(&mut app);
    let mine = all
        .iter()
        .filter(|it| matches!(it.change, Change::Assignee { .. }));
    assert_eq!(mine.map(|it| it.item).collect::<Vec<_>>(), [1, 2]);
}

#[gpui_kit::test]
fn status_of_several(cx: &mut TestAppContext) {
    let mut app = six(cx);
    know(&mut app, 2, &everywhere()[..2]);
    select(&mut app, &[1, 2, 5]);
    app.click("several-status");
    // 5 is in progress already, so it doesn't count there.
    let expected = ["To do", "Doing", "Done, 2 of 3 can go there"];
    assert_eq!(menu_items(&mut app), expected);
    click_label(&mut app, "Done, 2 of 3 can go there");
    assert_eq!(cards(&mut app), [vec![2, 3, 4], vec![6], vec![1, 5]]);
    assert_eq!(messages(&mut app), 1);
}

#[gpui_kit::test]
fn comment_on_several(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let mut desk = at(6, DOING);
    desk.fields["project"] = json!({"id": "2", "key": "SD", "name": "Desk"});
    desk.space_key = "SD".into();
    desk.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[desk]).unwrap());
    news(&mut app, changed(&[6]));
    select(&mut app, &[1, 2, 6]);
    app.click("several-comment");
    // Escape closes it, and asks first when something is in it.
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "send-note"));
    app.click("several-comment");
    type_text(&mut app, "Hello");
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "send-note") && is_on_screen(&mut app, "ok"));
    press(&mut app, "escape");
    press(&mut app, "secondary-a");
    assert!(has_label(
        &mut app,
        "1 request gets this as an internal note, without formatting"
    ));
    type_text(&mut app, "Hello all");
    app.click("send-note");
    let all = edits(&mut app);
    let ids: Vec<u64> = all.iter().map(|edit| edit.item).collect();
    assert_eq!(ids, [1, 2, 6]);
    assert!(matches!(&all[2].change, Change::AddNote { text } if text == "Hello all"));
    assert!(all[..2].iter().all(
        |it| matches!(&it.change, Change::AddComment { body, .. } if jirst_core::adf::plain(body) == "Hello all")
    ));
}

#[gpui_kit::test]
fn flag(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let mut flagged = at(2, TO_DO);
    flagged.fields[FLAG] = json!([{"id": "10019", "value": "Impediment"}]);
    flagged.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[flagged]).unwrap());
    news(&mut app, changed(&[2]));

    // A mix changes only the ones without.
    select(&mut app, &[1, 2, 3]);
    press(&mut app, "shift-f10");
    let items = menu_items(&mut app);
    for name in ["Add flag", "Remove flag"] {
        assert!(items.contains(&name.to_string()), "{items:?}");
    }
    click_label(&mut app, "Add flag");
    type_text(&mut app, "Waiting for parts");
    app.click("send-note");
    let all = edits(&mut app);
    assert!(of(&all, 2).is_empty());
    for id in [1, 3] {
        let own: Vec<&Edit> = all.iter().filter(|edit| edit.item == id).collect();
        assert!(matches!(&own[0].change,
            Change::Items { add, .. } if add == &[json!({"id": "10019", "value": "Impediment"})]));
        let Change::AddComment { body, .. } = &own[1].change else {
            panic!("{own:?}")
        };
        assert_eq!(
            jirst_core::adf::plain(body),
            "🚩 Flag added Waiting for parts"
        );
        assert_eq!(own[1].after, [own[0].id]);
    }

    // Without a comment, and for one card.
    app.wait(Duration::from_secs(1));
    app.window(|window, cx| window.right_click("card-AB-2", cx));
    app.settle();
    press(&mut app, "escape");
    app.click("card-AB-2");
    press(&mut app, "shift-f10");
    click_label(&mut app, "Remove flag");
    app.click("send-note");
    let all = edits(&mut app);
    let changes = of(&all, 2);
    assert_eq!(changes.len(), 1);
    assert!(matches!(changes[0], Change::Items { remove, .. } if remove.len() == 1));
}

/// Chooses the assignee of these in the list.
fn give_to(app: &mut TestApp, ids: &[u64], name: &str) {
    select(app, ids);
    press(app, "a");
    app.wait(super::assignee::REST);
    type_text(app, name);
    app.wait(super::assignee::REST);
    press(app, "enter");
    app.wait(Duration::from_secs(1));
}

/// Each one starts a session, and those cost credits.
#[gpui_kit::test]
fn several_to_an_agent_asks_first(cx: &mut TestAppContext) {
    let mut app = six(cx);
    super::know_robin(&mut app);
    let zed = Person {
        id: "zed".into(),
        name: "Zed".into(),
        email: None,
    };
    let fake = Fake {
        people: Mutex::new(vec![super::robin(), zed]),
        ..Fake::default()
    };
    jira(&mut app, fake);
    give_to(&mut app, &[1, 2, 3], "robin");
    assert!(has_label(&mut app, "This can start 3 agent sessions"));
    click_label(&mut app, "Cancel");
    app.wait(Duration::from_secs(1));
    assert!(edits(&mut app).is_empty());

    give_to(&mut app, &[1, 2, 3], "robin");
    click_label(&mut app, "Assign");
    let of_robin = |app: &mut TestApp| {
        let all = edits(app).into_iter();
        let all = all.filter(
            |it| matches!(&it.change, Change::Assignee { to: Some(to), .. } if to.id == "robin"),
        );
        all.map(|it| it.item).collect::<Vec<_>>()
    };
    assert_eq!(of_robin(&mut app), [1, 2, 3]);
    app.wait(Duration::from_secs(1));

    // Two have Robin already, so this starts one.
    give_to(&mut app, &[1, 2, 4], "robin");
    assert_eq!(of_robin(&mut app), [1, 2, 3, 4]);
    give_to(&mut app, &[5, 6], "zed");
    assert_eq!(edits(&mut app).len(), 6);
}

#[gpui_kit::test]
fn fields_of_several_to_an_agent_ask_first(cx: &mut TestAppContext) {
    let mut app = six(cx);
    super::know_robin(&mut app);
    let assignee = field("assignee", "Assignee", false, FieldKind::Person);
    let fake = Fake {
        people: Mutex::new(vec![super::robin()]),
        edit_form: Mutex::new(Some(vec![assignee])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    select(&mut app, &[1, 2, 3]);
    app.click("several-fields");
    choose(&mut app, "assignee", "Change to");
    type_text(&mut app, "robin");
    app.wait(Duration::from_secs(1));
    assert!(has_label(&mut app, "Robin, Agent"));
    press(&mut app, "enter");
    app.wait(Duration::from_secs(1));
    app.click("save-fields");
    app.wait(Duration::from_secs(1));
    assert!(has_label(&mut app, "This can start 3 agent sessions"));
    assert!(edits(&mut app).is_empty());
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(is_on_screen(&mut app, "save-fields"));

    app.click("save-fields");
    app.wait(Duration::from_secs(1));
    assert!(has_label(&mut app, "This can start 3 agent sessions"));
    app.click("ok");
    app.wait(Duration::from_secs(1));
    assert_eq!(edits(&mut app).len(), 3);
    assert!(!is_on_screen(&mut app, "save-fields"));
}

/// Changes the priority of these with one press.
fn assign_all(app: &mut TestApp, ids: &[u64]) -> Vec<Edit> {
    select(app, ids);
    press(app, "i");
    edits(app)
}

fn put(app: &mut TestApp, id: i64, state: EditState) {
    let act = |store: &mut Store| store.set_edit_state(id, state, false, None).unwrap();
    store(app, act);
}

fn pending_text(app: &mut TestApp) -> Option<String> {
    let shell = app.shell();
    app.cx
        .read(|cx| shell.read(cx).editing.pending_text.clone())
}

#[gpui_kit::test]
fn progress(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let all = assign_all(&mut app, &[1, 2, 3, 4]);
    put(&mut app, all[0].id, EditState::Sent);
    news(&mut app, changed(&[1]));
    app.cx.executor().advance_clock(Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(2100));
    news(&mut app, changed(&[1]));
    assert_eq!(pending_text(&mut app).as_deref(), Some("Saving 2 of 4"));

    app.click("pending");
    assert!(has_label(&mut app, "4 work items. Assignee. 3 of 4 to go"));
    assert_eq!(row(&mut app), "");
    click_label(&mut app, "Show the changes of 4 work items");
    assert_eq!(row(&mut app).lines().count(), 4);
    click_label(&mut app, "Discard the rest: Assignee of 4 work items");
    let left = edits(&mut app);
    assert_eq!(left.iter().map(|it| it.item).collect::<Vec<_>>(), [1]);
}

#[gpui_kit::test]
fn some_refused(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let all = assign_all(&mut app, &[1, 2, 3, 4]);
    let refused = |reason: &str| EditState::Refused {
        reason: reason.into(),
    };
    put(&mut app, all[0].id, refused("Not here."));
    news(&mut app, changed(&[1]));
    // The others are still going.
    assert_eq!(messages(&mut app), 0);
    put(&mut app, all[1].id, refused("Not here."));
    put(&mut app, all[2].id, refused("Someone left."));
    put(&mut app, all[3].id, EditState::Sent);
    news(&mut app, changed(&[1, 2, 3, 4]));
    assert_eq!(messages(&mut app), 1);
    // It is said once.
    news(&mut app, changed(&[1]));
    assert_eq!(messages(&mut app), 1);
    app.wait(Duration::from_secs(1));
    click_label(&mut app, "Show them");
    app.wait(Duration::from_secs(1));
    assert_eq!(row(&mut app).lines().count(), 4);
    assert_eq!(messages(&mut app), 0);
}

#[gpui_kit::test]
fn palette_is_about_all_of_them(cx: &mut TestAppContext) {
    let mut app = six(cx);
    select(&mut app, &[1, 2]);
    press(&mut app, "secondary-k");
    type_text(&mut app, "add flag");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Add a flag to 2 work items"));
    app.click("send-note");
    assert_eq!(edits(&mut app).len(), 2);
}

/// Sub-tasks in a card can be among them.
#[gpui_kit::test]
fn sub_tasks_too(cx: &mut TestAppContext) {
    let items = vec![at(1, TO_DO), at(2, TO_DO), subtask(3, 1, TO_DO)];
    let mut app = open_with(cx, items);
    click_label(&mut app, "Show sub-tasks: 0 of 1 done");
    ctrl(&mut app, 2);
    app.window(|window, cx| {
        let modifiers = Modifiers::secondary_key(cx);
        window.click_with_modifiers("subtask-AB-3", modifiers, cx);
    });
    app.settle();
    assert_eq!(selected(&mut app), [2, 3]);
    let to = hold(&mut app, "card-AB-2", DOING);
    let_go(&mut app, to);
    let ids: Vec<u64> = edits(&mut app).iter().map(|it| it.item).collect();
    // In their order on the board.
    assert_eq!(ids, [3, 2]);
}

/// Someone else moves one of the cards that are in the hand.
#[gpui_kit::test]
fn news_during_a_drag(cx: &mut TestAppContext) {
    let mut app = six(cx);
    select(&mut app, &[1, 2, 3]);
    let to = hold(&mut app, "card-AB-1", DONE);
    let said = said(&mut app);
    let mut moved = at(2, DOING);
    moved.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, changed(&[2]));
    assert_eq!(
        *said.borrow(),
        ["AB-2 changed while you moved it, so it stays"]
    );
    let_go(&mut app, to);
    let all = edits(&mut app);
    assert_eq!(all.iter().map(|it| it.item).collect::<Vec<_>>(), [1, 3]);
    assert!(cards(&mut app)[DOING].contains(&2));
}

/// Jira's answers come after the drop.
#[gpui_kit::test]
fn late_answers_go_together(cx: &mut TestAppContext) {
    let items = (1..=3).map(|id| at(id, TO_DO)).collect();
    let mut app = start(cx, settings("10"), items);
    let hours = field("customfield_9", "Hours", true, FieldKind::Number);
    let ways = vec![
        transition("2", "Doing", DOING, false),
        transition("3", "Done", DONE, true),
    ];
    let fake = Fake {
        moves: Mutex::new(Some(ways)),
        form: Mutex::new(Some(vec![hours])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    let (doing, done) = (column(&mut app, DOING), column(&mut app, DONE));
    select(&mut app, &[1, 2, 3]);
    drop_at_once(&mut app, done);
    assert!(!is_on_screen(&mut app, "send-form"));
    app.settle();
    assert!(has_label(&mut app, "For 3 work items"));
    app.click("cancel");
    app.wait(Duration::from_secs(1));
    // There was one form.
    assert!(!is_on_screen(&mut app, "send-form"));
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);

    drop_at_once(&mut app, doing);
    app.settle();
    let all = edits(&mut app);
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|it| it.made == all[0].made));
}

/// What is different now has to say so, because one answer replaces all of them.
#[gpui_kit::test]
fn form_says_what_differs(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let mut other = at(2, TO_DO);
    other.fields[LABELS] = json!(["another"]);
    other.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[other]).unwrap());
    let form = vec![
        field("priority", "Priority", false, choice(&["Low", "High"])),
        items_field(LABELS, "Labels", FieldKind::Labels),
    ];
    let form = Mutex::new(Some(form));
    jira(
        &mut app,
        Fake {
            form,
            ..Fake::default()
        },
    );
    for id in [1, 2] {
        know(&mut app, id, &[transition("7", "Close", DONE, true)]);
    }
    select(&mut app, &[1, 2]);
    let to = hold(&mut app, "card-AB-1", DONE);
    let_go(&mut app, to);
    assert!(is_on_screen(&mut app, "mixed-labels"));
    assert!(!is_on_screen(&mut app, "mixed-priority"));
}

/// Jira answers about one of them after the form for the others is open.
#[gpui_kit::test]
fn one_form_at_a_time(cx: &mut TestAppContext) {
    let items = (1..=3).map(|id| at(id, TO_DO)).collect();
    let mut app = start(cx, settings("10"), items);
    let way = transition("3", "Done", DONE, true);
    know(&mut app, 1, std::slice::from_ref(&way));
    know(&mut app, 2, std::slice::from_ref(&way));
    let hours = field("customfield_9", "Hours", true, FieldKind::Number);
    let fake = Fake {
        moves: Mutex::new(Some(vec![way])),
        form: Mutex::new(Some(vec![hours])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    let done = column(&mut app, DONE);
    select(&mut app, &[1, 2, 3]);
    drop_at_once(&mut app, done);
    app.settle();
    assert!(has_label(&mut app, "For 2 work items"));
    app.click("edit-customfield_9");
    type_text(&mut app, "5");
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    click_label(&mut app, "Discard");
    app.wait(Duration::from_secs(1));
    // The next one is about the third card, and then all are back.
    app.click("cancel");
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "send-form"));
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
    assert!(edits(&mut app).is_empty());
}

/// Two spaces that each have a status with the same name.
#[gpui_kit::test]
fn same_name_twice(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let mut other = transition("9", "Done", DONE, false);
    other.to.id = "77".into();
    know(&mut app, 2, &[other]);
    select(&mut app, &[1, 2]);
    app.click("several-status");
    let names = menu_items(&mut app);
    let done = "Done, AB, 1 of 2 can go there".to_string();
    assert_eq!(
        names.iter().filter(|it| **it == done).count(),
        2,
        "{names:?}"
    );
    // It stands above its button.
    let (menu, button) = app.window(|window, _| {
        let menu = window.find_by_label(&names[0]).bounds();
        (menu, window.find("several-status").bounds())
    });
    assert!(menu.bottom() <= button.top());
}

#[gpui_kit::test]
fn labels_from_the_keyboard(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let mut fields: Vec<FormField> = (0..12)
        .map(|at| {
            field(
                &format!("f{at}"),
                &format!("A {at}"),
                false,
                FieldKind::Text,
            )
        })
        .collect();
    fields.push(items_field(LABELS, "Labels", FieldKind::Labels));
    edit_form(&mut app, fields);
    select(&mut app, &[1, 2]);
    press(&mut app, "l");
    app.wait(Duration::from_secs(1));
    let (row, dialog) = app.window(|window, _| {
        let row = window.find("how-labels").bounds();
        (row, window.find("save-fields").bounds())
    });
    assert!(row.bottom() < dialog.top());
    press(&mut app, "enter");
    click_label(&mut app, "Clear");
    assert!(has_label(&mut app, "Change labels of 2 work items"));
    // The list of ways works with the arrow keys too: "Add" is below "Keep as it is".
    press(&mut app, "escape");
    app.click("ok");
    press(&mut app, "l");
    for key in ["enter", "down", "down", "enter"] {
        press(&mut app, key);
    }
    assert!(is_on_screen(&mut app, "edit-labels"));
}

#[gpui_kit::test]
fn new_ones_among_them(cx: &mut TestAppContext) {
    let mut app = six(cx);
    store(&mut app, |store| {
        let may = jirst_core::forms::May {
            create: true,
            edit: true,
            ..Default::default()
        };
        crate::create::tests::know(store, "1", crate::create::tests::story(), &may);
    });
    let new = crate::create::tests::make(&mut app, "Paint the shed");
    let area = area(&mut app);
    area.update(app.cx, |area, cx| {
        area.select(Some(new), cx);
        area.select_more(1, false, cx);
    });
    app.settle();
    let labelled = |app: &mut TestApp| {
        press(app, "l");
        app.wait(Duration::from_secs(1));
        press(app, "enter");
        click_label(app, "Clear");
    };
    edit_form(
        &mut app,
        vec![items_field(LABELS, "Labels", FieldKind::Labels)],
    );
    labelled(&mut app);
    // Jira makes it while the dialog is open. The selection and the dialog go on with the real one.
    let made = at(7, TO_DO);
    crate::create::tests::is_made(&mut app, new, made);
    assert_eq!(selected(&mut app), [7, 1]);
    app.click("save-fields");
    let mut changed: Vec<u64> = edits(&mut app).iter().map(|edit| edit.item).collect();
    changed.sort_unstable();
    assert_eq!(changed, [1, 7]);
}
