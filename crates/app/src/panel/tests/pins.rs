//! Pinning fields in the panel, and putting them in order.

use gpui_kit::{MouseButton, Point, point, test::TestEventExt};
use jirst_core::ask::FieldKind;

use super::{
    fields::{asks, field, open, row_top, show},
    *,
};

const PINS: &str = "app.fields.1.11";

fn text(id: &str, name: &str) -> FormField {
    field(id, name, FieldKind::Text)
}

fn form() -> Vec<FormField> {
    vec![
        text("customfield_20", "Boat"),
        text("customfield_21", "Crew"),
        text("customfield_22", "Pier"),
        field("labels", "Labels", FieldKind::Labels),
        field("duedate", "Due date", FieldKind::Date),
    ]
}

/// The fields that show, from top to bottom.
pub(super) fn rows(app: &mut TestApp) -> Vec<String> {
    let mut rows = app.window(|window, _| {
        let all = window.elements().into_iter().filter_map(|it| {
            let id = it.path().last()?.to_string();
            let id = id.strip_prefix("field-")?.to_string();
            (!id.starts_with("item-") && id != "updated").then(|| (it.bounds().top(), id))
        });
        all.collect::<Vec<_>>()
    });
    rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    rows.dedup_by(|a, b| a.1 == b.1);
    rows.into_iter().map(|it| it.1).collect()
}

/// Opens the menu of a field and chooses this.
pub(super) fn choose(app: &mut TestApp, field: &str, item: &str) {
    app.click(format!("arrange-{field}"));
    app.window(|_, _| {});
    click_label(app, item);
    app.window(|_, _| {});
}

fn menu(app: &mut TestApp, field: &str) -> Vec<String> {
    app.click(format!("arrange-{field}"));
    // Not also the value below it.
    assert!(!is_on_screen(app, format!("edit-{field}")));
    let items = labels(app, Role::MenuItem);
    press(app, "escape");
    items
}

fn setting(app: &mut TestApp) -> Option<String> {
    let mut found = None;
    store(app, |store| found = store.setting(PINS).unwrap());
    found
}

/// Before anyone chooses: what Jira shows first, also when it is empty, and nothing else.
#[gpui_kit::test]
fn starts_like_jira(cx: &mut TestAppContext) {
    let fields = json!({"customfield_20": "Sea Breeze", "customfield_22": "Pier 1"});
    let mut app = open(cx, fields, form());
    let first = [
        "assignee",
        "priority",
        "labels",
        "duedate",
        "customfield_20",
        "customfield_22",
    ];
    assert_eq!(rows(&mut app), first);
    assert_eq!(setting(&mut app), None);
    assert!(!menu(&mut app, "labels").contains(&"Reset pinned fields".into()));
    // The first change stores the whole list, with what this work item doesn't have.
    choose(&mut app, "labels", "Remove pin");
    let stored: Value = serde_json::from_str(&setting(&mut app).unwrap()).unwrap();
    let pinned = stored["pinned"].as_array().unwrap();
    assert!(pinned.contains(&json!("reporter")) && !pinned.contains(&json!("labels")));
    // It is empty, so it goes to the others that are.
    let left = [
        "assignee",
        "priority",
        "duedate",
        "customfield_20",
        "customfield_22",
    ];
    assert_eq!(rows(&mut app), left);
    let chosen = setting(&mut app);
    choose(&mut app, "customfield_22", "Reset pinned fields");
    assert_eq!(rows(&mut app), first);
    app.wait(std::time::Duration::from_secs(1));
    app.click("undo-reset");
    assert_eq!(
        (rows(&mut app), setting(&mut app)),
        (left.map(String::from).to_vec(), chosen)
    );
}

#[gpui_kit::test]
fn pin(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"customfield_20": "Sea Breeze"})),
        item(2, TO_DO, json!({"customfield_20": "Night Boat"})),
    ];
    let mut app = start(cx, settings("10"), items);
    asks(&mut app, Some(Ok(form())));
    show(&mut app);
    app.click("more-fields");
    choose(&mut app, "customfield_22", "Pin");
    let expected = [
        "assignee",
        "priority",
        "labels",
        "duedate",
        "customfield_22",
        "customfield_20",
        "customfield_21",
    ];
    assert_eq!(rows(&mut app), expected);
    // Also on the others of this space and work type, where the rest is still folded away.
    app.click("card-AB-2");
    assert_eq!(rows(&mut app), expected[..6]);
    // And after a restart.
    app.restart();
    asks(&mut app, Some(Ok(form())));
    app.click("card-AB-2");
    app.wait(REST);
    assert_eq!(rows(&mut app)[4], "customfield_22");
    choose(&mut app, "customfield_22", "Remove pin");
    assert_eq!(
        rows(&mut app),
        [
            "assignee",
            "priority",
            "labels",
            "duedate",
            "customfield_20"
        ]
    );
}

#[gpui_kit::test]
fn fifty_at_most(cx: &mut TestAppContext) {
    let form = (100..151).map(|id| text(&format!("customfield_{id}"), &format!("F{id}")));
    let mut app = open(cx, json!({"customfield_150": "x"}), form.collect());
    let pinned: Vec<_> = (100..150).map(|id| format!("customfield_{id}")).collect();
    store(&mut app, |store| {
        let value = json!({ "pinned": pinned }).to_string();
        store.set_setting(PINS, &value).unwrap();
    });
    news(&mut app, changed(&[1]));
    reveal(&mut app, "arrange-customfield_150");
    let full = "Pin (50 fields are pinned)".to_string();
    let items = menu(&mut app, "customfield_150");
    assert!(items.contains(&full) && !items.contains(&"Pin".into()));
    scroll_to(&mut app, 0.);
    choose(&mut app, "customfield_100", "Remove pin");
    reveal(&mut app, "arrange-customfield_150");
    assert!(menu(&mut app, "customfield_150").contains(&"Pin".into()));
}

fn grip(app: &mut TestApp, field: &str) -> Point<Pixels> {
    let id = format!("grip-{field}");
    app.window(|window, _| window.find(id).bounds().center())
}

/// Presses on the handle, and goes to this height.
fn drag(app: &mut TestApp, field: &str, to: Pixels) {
    let from = grip(app, field);
    let to = point(from.x + px(60.), to);
    app.window(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    for at in [from + point(px(0.), px(8.)), to, to] {
        app.window(|window, cx| {
            window.pointer_move(at, Some(MouseButton::Left), cx);
        });
    }
}

fn drop_at(app: &mut TestApp, field: &str, y: Pixels) {
    let x = grip(app, field).x + px(60.);
    app.window(|window, cx| window.pointer_up(point(x, y), MouseButton::Left, cx));
    app.settle();
    app.window(|_, _| {});
}

#[gpui_kit::test]
fn reorder(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({"customfield_20": "Sea Breeze"}), form());
    choose(&mut app, "duedate", "Move up");
    let first = |app: &mut TestApp| rows(app)[..4].to_vec();
    assert_eq!(
        first(&mut app),
        ["assignee", "priority", "duedate", "labels"]
    );
    choose(&mut app, "assignee", "Move down");
    assert_eq!(
        first(&mut app),
        ["priority", "assignee", "duedate", "labels"]
    );
    // Only pinned fields have a handle.
    assert!(!is_on_screen(&mut app, "grip-customfield_20"));
    // The lower half of a field is the place after it.
    let bottom = row_top(&mut app, "labels") + px(28.);
    drag(&mut app, "priority", bottom);
    // The name is at the pointer.
    let name = app.window(|window, _| window.find("carried").bounds());
    assert!(
        (name.center().y - bottom).abs() < px(20.),
        "{name:?} {bottom:?}"
    );
    drop_at(&mut app, "priority", bottom);
    assert_eq!(
        first(&mut app),
        ["assignee", "duedate", "labels", "priority"]
    );
    // Just below the last one is after it, because nothing shows where they end.
    let below = row_top(&mut app, "priority") + px(50.);
    drag(&mut app, "assignee", below);
    drop_at(&mut app, "assignee", below);
    assert_eq!(
        first(&mut app),
        ["duedate", "labels", "priority", "assignee"]
    );
    choose(&mut app, "assignee", "Move up");
    let top = row_top(&mut app, "duedate") + px(4.);
    drag(&mut app, "labels", top);
    drop_at(&mut app, "labels", top);
    assert_eq!(
        first(&mut app),
        ["labels", "duedate", "assignee", "priority"]
    );
}

/// The panel scrolls while a field is held at its bottom, also when the pointer rests.
#[gpui_kit::test]
fn reorder_a_long_list(cx: &mut TestAppContext) {
    let form = (100..140).map(|id| text(&format!("customfield_{id}"), &format!("F{id}")));
    let mut app = open(cx, json!({}), form.collect());
    let pinned: Vec<_> = (100..140).map(|id| format!("customfield_{id}")).collect();
    store(&mut app, |store| {
        let value = json!({ "pinned": pinned }).to_string();
        store.set_setting(PINS, &value).unwrap();
    });
    news(&mut app, changed(&[1]));
    let bottom = app.window(|window, _| window.find("panel").bounds().bottom()) - px(20.);
    let before = row_top(&mut app, "customfield_100");
    drag(&mut app, "customfield_100", bottom);
    for _ in 0..200 {
        app.peek(|_, _| {});
    }
    let after = row_top(&mut app, "customfield_100");
    assert!(after < before - px(100.), "{before:?} {after:?}");
    let last = row_top(&mut app, "customfield_139") + px(28.);
    app.window(|window, cx| {
        let at = point(window.mouse_position().x, last);
        window.pointer_move(at, Some(MouseButton::Left), cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    app.settle();
    let rows = rows(&mut app);
    let place = |id: &str| rows.iter().position(|it| it == id);
    assert_eq!(
        place("customfield_100"),
        place("customfield_139").map(|it| it + 1)
    );
}

/// Escape, and a drop somewhere else, leave everything as it was.
#[gpui_kit::test]
fn reorder_taken_back(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({}), form());
    let before = rows(&mut app);
    let bottom = row_top(&mut app, "labels") + px(28.);
    drag(&mut app, "assignee", bottom);
    press(&mut app, "escape");
    // Only the drag stops. The panel stays.
    assert!(is_on_screen(&mut app, "panel"));
    drop_at(&mut app, "assignee", bottom);
    assert_eq!(rows(&mut app), before);
    drag(&mut app, "assignee", bottom);
    let elsewhere = px(700.);
    drag(&mut app, "assignee", elsewhere);
    drop_at(&mut app, "assignee", elsewhere);
    assert_eq!(rows(&mut app), before);
    assert_eq!(setting(&mut app), None);
    // It isn't in the hand any more, also when something else is dragged next.
    let panel = panel(&mut app);
    assert!(app.cx.read(|cx| panel.read(cx).dragged.is_none()));
}

/// The menu leaves the pencil and an open editor alone.
#[gpui_kit::test]
fn next_to_the_editor(cx: &mut TestAppContext) {
    let link = json!({"customfield_20": "x", "parent": {"id": "2", "key": "AB-2", "fields": {"summary": "Two"}}});
    let mut form = form();
    form.push(field("parent", "Parent", FieldKind::Parent));
    let mut app = open(cx, link, form);
    let (menu, pencil) = app.window(|window, _| {
        let bounds = |id: &'static str| window.find(id).bounds();
        (bounds("arrange-parent"), bounds("change-parent"))
    });
    assert!(menu.right() <= pencil.left(), "{menu:?} {pencil:?}");
    fields::edit(&mut app, "customfield_20");
    // The menu of the whole card would open otherwise.
    app.window(|window, cx| window.dispatch_action(Box::new(crate::shortcuts::CardMenu), cx));
    app.settle();
    assert!(labels(&mut app, Role::MenuItem).is_empty());
    let at = app.window(|window, _| window.find("edit-customfield_20").bounds().center());
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    app.settle();
    assert!(!has(&mut app, "Actions for Boat"));
}

/// Straight down, with the pointer still in the margin.
#[gpui_kit::test]
fn reorder_in_the_margin(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({}), form());
    let from = grip(&mut app, "assignee");
    let to = point(from.x, row_top(&mut app, "labels") + px(28.));
    app.window(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    for at in [from + point(px(0.), px(8.)), to, to] {
        app.window(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    }
    app.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    app.settle();
    assert_eq!(rows(&mut app)[..3], ["priority", "labels", "assignee"]);
}

#[gpui_kit::test]
fn with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({"customfield_20": "Sea Breeze"}), form());
    // Leaves the keyboard on the field.
    fields::edit(&mut app, "customfield_20");
    press(&mut app, "escape");
    press(&mut app, "shift-f10");
    assert!(has(&mut app, "Actions for Boat"));
    click_label(&mut app, "Pin");
    app.window(|_, _| {});
    assert_eq!(rows(&mut app)[4], "customfield_20");
    // It is still there.
    press(&mut app, "shift-f10");
    assert!(has(&mut app, "Actions for Boat"));
}

/// Without a value and out of the form there is nothing to show. A value always shows.
#[gpui_kit::test]
fn hidden_fields_with_a_value(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"customfield_21": "Kim"})),
        item(2, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let value = json!({"pinned": ["customfield_21"]}).to_string();
        store.set_setting(PINS, &value).unwrap();
    });
    asks(&mut app, Some(Ok(vec![text("customfield_20", "Boat")])));
    show(&mut app);
    assert_eq!(rows(&mut app)[0], "customfield_21");
    app.click("card-AB-2");
    assert!(!rows(&mut app).contains(&"customfield_21".into()));
}
