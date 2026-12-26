mod format;
pub(crate) mod timeline;

use std::sync::Arc;

use gpui_kit::{
    Modifiers, MouseButton, TestAppContext,
    component::WindowExt,
    point, px, size,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::{
    ask::{FieldKind, FormField},
    edits::{Change, Edit},
    forms::May,
    model::WorkItem,
    query::Test,
    store::Store,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    all_work::tests::{cell_id, click_cell, connect, frames},
    board::tests::{
        DOING, DONE, TO_DO, click_label, has_label, is_on_screen, item, lists, press, store,
        subtask, type_text,
    },
    create::tests::{is_made, know, new_ones, story},
    edit::tests::{Fake, choice, edits, field, with},
    screens::Screen,
    testing::{TestApp, board, space},
};

pub(crate) const EPIC: &str = "10";
const CATEGORY: &str = "customfield_9";

fn fields(store: &mut Store) {
    let kind = |id: &str| match id {
        "customfield_1" => "com.pyxis.greenhopper.jira:gh-lexo-rank",
        CATEGORY => "com.atlassian.jira.plugin.system.customfieldtypes:jwm-category",
        _ => "",
    };
    let all = [
        ("customfield_1", "Rank"),
        (CATEGORY, "Category"),
        ("issuetype", "Work type"),
        ("issuekey", "Key"),
        ("summary", "Summary"),
        ("assignee", "Assignee"),
        ("reporter", "Reporter"),
        ("priority", "Priority"),
        ("status", "Status"),
        ("resolution", "Resolution"),
        ("created", "Created"),
        ("updated", "Updated"),
        ("duedate", "Due date"),
        ("labels", "Labels"),
        ("parent", "Parent"),
        ("project", "Space"),
    ];
    let fields = all.map(|(id, name)| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "clauseNames": [id], "schema": {"custom": kind(id)}}),
    });
    store.replace_references(RefKind::Field, &fields).unwrap();
}

pub(crate) fn epic(id: u64, summary: &str) -> WorkItem {
    let kind = json!({"id": EPIC, "name": "Epic"});
    item(id, TO_DO, json!({"summary": summary, "issuetype": kind}))
}

pub(crate) fn below(parent: u64, more: Value) -> Value {
    let mut all = json!({"parent": {"id": parent.to_string(), "key": format!("AB-{parent}")}});
    for (field, value) in more.as_object().unwrap() {
        all[field] = value.clone();
    }
    all
}

/// Epic 1 with stories 2 and 3, of which 2 has sub-task 5. Story 4 is done, and epic 6 is empty.
pub(crate) fn six() -> Vec<WorkItem> {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    vec![
        epic(1, "Roof works"),
        item(
            2,
            TO_DO,
            below(
                1,
                json!({"summary": "Fix the roof", "labels": ["a", "b"], "assignee": kim}),
            ),
        ),
        item(3, DOING, below(1, json!({"summary": "Order panels"}))),
        item(
            4,
            DONE,
            json!({"summary": "Call back", "resolution": {"id": "1", "name": "Fixed"}}),
        ),
        subtask(5, 2, TO_DO),
        epic(6, "Garden"),
    ]
}

fn list_of(space: &str, board: Option<&str>, only: Option<(String, Vec<u64>)>) -> Screen {
    Screen::SpaceList {
        space: space.into(),
        board: board.map(String::from),
        only,
    }
}

pub(crate) fn business() -> Reference {
    let mut space = space("5", "MK", "Marketing");
    space.json["projectTypeKey"] = "business".into();
    space
}

/// The list of space AB with these work items.
pub(crate) fn start(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    start_with(cx, items, story())
}

fn start_with(cx: &mut TestAppContext, items: Vec<WorkItem>, form: Vec<FormField>) -> TestApp<'_> {
    let places = vec![
        space("1", "AB", "Alpha"),
        business(),
        board("10", "Alpha board", Some(1), "software"),
        board("40", "Marketing board", Some(5), "business"),
        board("50", "Help desk", Some(7), "service_desk"),
    ];
    let mut app = TestApp::with_copy(cx, places, |store| {
        lists(store);
        fields(store);
        store.save_work_items(&items).unwrap();
        know(store, "1", form, &May::everything());
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    // Only the columns in view are drawn.
    app.cx
        .simulate_window_resize(app.handle, size(px(2600.), px(900.)));
    app.settle();
    open(&mut app, list_of("1", Some("10"), None));
    app
}

pub(crate) fn open(app: &mut TestApp, screen: Screen) {
    with(app, |shell, window, cx| shell.go(screen, window, cx));
    frames(app);
}

fn view(app: &mut TestApp) -> Entity<List> {
    with(app, |shell, _, _| shell.screens.list().unwrap())
}

/// The rows: a work item by its id, two spaces for each level, `+` when it is closed and `~` when
/// it is muted.
pub(crate) fn rows(app: &mut TestApp) -> Vec<String> {
    let list = view(app);
    app.cx.read(|cx| {
        let rows = list.read(cx).shown.iter().map(|row| match row {
            Row::Group {
                name, count, open, ..
            } => format!("{name} ({count}){}", if *open { "" } else { "+" }),
            Row::Item {
                id,
                depth,
                open,
                muted,
                ..
            } => {
                let space = "  ".repeat((*depth).into());
                let open = if *open { "" } else { "+" };
                let muted = if *muted { "~" } else { "" };
                format!("{space}{id}{open}{muted}")
            }
            Row::Rest { .. } => "rest".into(),
        });
        rows.collect()
    })
}

fn change(app: &mut TestApp, act: impl FnOnce(&mut List, &mut Context<List>)) {
    let list = view(app);
    app.window(|_, cx| {
        list.update(cx, |list, cx| {
            act(list, cx);
            list.changed(cx);
        });
    });
    app.settle();
    frames(app);
}

fn group(app: &mut TestApp, field: &str) {
    change(app, |list, _| list.view.rows.group = Some(field.into()));
}

/// Chooses something in the "…" menu.
fn menu(app: &mut TestApp, entry: &str) {
    app.click("list-menu");
    click_label(app, entry);
    frames(app);
}

/// Drags a row to a height in another one, from 0 at its top to 1.
fn drag(app: &mut TestApp, from: usize, to: usize, height: f32) {
    let button = MouseButton::Left;
    let to = app.window(|window, cx| {
        let from = window.find(cell_id(from, 1)).bounds();
        let from = point(from.right() - px(60.), from.center().y);
        let row = window.find(cell_id(to, 1)).bounds();
        let to = point(from.x, row.top() + row.size.height * height);
        window.pointer_down(from, button, cx);
        window.pointer_move(from + point(px(0.), px(6.)), Some(button), cx);
        to
    });
    app.settle();
    app.window(|window, cx| window.pointer_move(to, Some(button), cx));
    app.settle();
    app.window(|window, cx| window.pointer_move(to, Some(button), cx));
    app.settle();
    app.window(|window, cx| window.pointer_up(to, button, cx));
    app.settle();
    frames(app);
}

fn messages(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

fn texts(edits: &[Edit]) -> Vec<String> {
    let texts = edits.iter().map(|edit| match &edit.change {
        Change::Field { field, to, .. } => {
            let to = to["key"].as_str().map_or(to.to_string(), String::from);
            format!("{} {field} {to}", edit.item)
        }
        Change::Rank { place, .. } => format!("{} {place:?}", edit.item),
        _ => format!("{} other", edit.item),
    });
    texts.collect()
}

#[gpui_kit::test]
fn work_column(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    assert_eq!(rows(&mut app), ["1", "  2", "    5", "  3", "4", "6"]);
    assert!(has_label(&mut app, "6 work items"));
    let list = view(&mut app);
    let columns = |app: &mut TestApp| {
        app.cx.read(|cx| {
            let fields = list.read(cx).table.read(cx).fields(cx).iter();
            fields.map(|it| it.name.clone()).collect::<Vec<_>>()
        })
    };
    let all = [
        "Work", "Status", "Assignee", "Due date", "Priority", "Labels", "Created", "Updated",
        "Reporter",
    ];
    // No category, because it isn't a business space.
    assert_eq!(columns(&mut app), all);
    // The deeper, the further to the right.
    let left = |app: &mut TestApp, row: usize| {
        app.window(|window, _| window.find(("open-item", row)).bounds().left())
    };
    assert!(left(&mut app, 0) < left(&mut app, 1));
    assert!(left(&mut app, 1) < left(&mut app, 2));
    assert!(is_on_screen(&mut app, ("open-row", 0usize)));
    assert!(!is_on_screen(&mut app, ("open-row", 4usize)));
    // A screen reader hears which one it closes.
    assert!(has_label(&mut app, "Close AB-1"));

    // A column more, and one less. The first one always stays.
    app.click("add-column");
    type_text(&mut app, "Resolution");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(columns(&mut app).last().unwrap(), "Resolution");
    app.restart();
    open(&mut app, list_of("1", Some("10"), None));
    let list = view(&mut app);
    let last = app.cx.read(|cx| {
        let fields = list.read(cx).table.read(cx).fields(cx);
        (fields[0].id.clone(), fields.last().unwrap().name.clone())
    });
    assert_eq!(last, ("work".into(), "Resolution".into()));
}

#[gpui_kit::test]
fn business_space(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    assert!(has_label(&mut app, "Marketing board"));
    assert!(has_label(&mut app, "Help desk, opens in the browser"));
    let here = |app: &mut TestApp| {
        with(app, |shell, _, _| {
            shell.screens.here.clone().unwrap().screen
        })
    };
    for id in ["sidebar-space-5", "board-spaces-40"] {
        app.click(id);
        frames(&mut app);
        assert!(here(&mut app) == list_of("5", None, None), "{id}");
        open(&mut app, list_of("1", Some("10"), None));
    }
    assert_eq!(app.cx.opened_url(), None);
    // The keyboard gets there too.
    app.click("sidebar-space-5");
    open(&mut app, Screen::AllWork);
    app.click("sidebar-space-5");
    press(&mut app, "enter");
    assert!(here(&mut app) == list_of("5", None, None));
    app.click("board-spaces-50");
    assert!(app.cx.opened_url().is_some());
}

#[gpui_kit::test]
fn open_and_close(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    app.window(|window, cx| window.click(("open-row", 1usize), cx));
    app.settle();
    assert_eq!(rows(&mut app), ["1", "  2+", "  3", "4", "6"]);
    press(&mut app, "j");
    press(&mut app, "j");
    press(&mut app, "right");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["1", "  2", "    5", "  3", "4", "6"]);
    press(&mut app, "left");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["1", "  2+", "  3", "4", "6"]);
    // Again goes to the row above it.
    press(&mut app, "left");
    press(&mut app, "left");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["1+", "4", "6"]);
    menu(&mut app, "Open all");
    assert_eq!(rows(&mut app).len(), 6);
    menu(&mut app, "Close all");
    assert_eq!(rows(&mut app), ["1+", "4", "6"]);
    app.restart();
    open(&mut app, list_of("1", Some("10"), None));
    assert_eq!(rows(&mut app), ["1+", "4", "6"]);
}

/// Every field of these can be changed.
fn editable(app: &mut TestApp) -> Arc<Fake> {
    let form = vec![
        field("summary", "Summary", true, FieldKind::Text),
        field("duedate", "Due date", false, FieldKind::Date),
        field("labels", "Labels", false, FieldKind::Labels),
        field(
            "priority",
            "Priority",
            false,
            choice(&["Low", "High", "Hoog"]),
        ),
    ];
    connect(
        app,
        Fake {
            edit_form: Some(form).into(),
            ..Fake::default()
        },
    )
}

#[gpui_kit::test]
fn change_a_cell(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    editable(&mut app);
    // The order is by summary, so the new one would move it.
    change(&mut app, |list, _| {
        list.view.rows.nested = false;
        list.view.rows.sort = Some(Sort {
            field: "summary".into(),
            down: false,
        });
    });
    let before = rows(&mut app);
    assert_eq!(before, ["4", "2", "6", "3", "1", "5"]);
    click_cell(&mut app, 0, 1, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "Zoo");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(texts(&edits(&mut app)), ["4 summary \"Zoo\""]);
    // It stays until someone wants to see it in its place, and Enter goes down.
    assert_eq!(rows(&mut app), before);
    let list = view(&mut app);
    let current = app.cx.read(|cx| list.read(cx).table.read(cx).current(cx));
    assert_eq!(current, Some(2));
    app.click("refresh");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["2", "6", "3", "1", "5", "4"]);

    // Tab goes to the next column.
    let chosen = |app: &mut TestApp| {
        let list = view(app);
        app.cx.read(|cx| {
            let table = list.read(cx).table.read(cx);
            table.current(cx).zip(table.column(cx))
        })
    };
    click_cell(&mut app, 0, 1, Modifiers::none());
    press(&mut app, "tab");
    frames(&mut app);
    assert_eq!(chosen(&mut app), Some((2, 2)));
}

#[gpui_kit::test]
fn create_at_the_bottom(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    app.click("create-row");
    frames(&mut app);
    // A sub-task needs a parent.
    app.click("new-type");
    assert!(has_label(&mut app, "Epic") && !has_label(&mut app, "Sub-task"));
    click_label(&mut app, "Story");
    type_text(&mut app, "Paint the shed");
    press(&mut app, "enter");
    frames(&mut app);
    let new = new_ones(&mut app);
    assert_eq!(new[0].1.fields["summary"], "Paint the shed");
    assert_eq!(new[0].1.work_type["name"], "Story");
    assert_eq!(rows(&mut app).len(), 7);
    // It stays open for the next one.
    type_text(&mut app, "Buy paint");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(new_ones(&mut app).len(), 2);
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "new-row"));

    // Jira gives it a real id. That is no news.
    let was = new_ones(&mut app)[0].0;
    change(&mut app, |list, _| {
        list.view.rows.closed.push(format!("{was}/"))
    });
    let real = item(9, TO_DO, json!({"summary": "Paint the shed"}));
    is_made(&mut app, was, real);
    frames(&mut app);
    assert!(rows(&mut app).contains(&"9+".to_string()));
    assert!(!is_on_screen(&mut app, "refresh"));
}

#[gpui_kit::test]
fn create_in_a_group(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    group(&mut app, "status");
    let doing = ["To do (4)", "1", "  2", "    5", "6", "Doing (1)", "3"];
    assert_eq!(rows(&mut app)[..7], doing);
    app.click(format!("create-in-status:{DOING}"));
    frames(&mut app);
    type_text(&mut app, "Paint the shed");
    press(&mut app, "enter");
    frames(&mut app);
    let new = new_ones(&mut app);
    assert_eq!((&*new[0].1.status.id, new[0].1.chosen), ("1", true));
    assert!(rows(&mut app).contains(&"Doing (2)".to_string()));
    press(&mut app, "escape");

    group(&mut app, "assignee");
    app.click("create-in-assignee:kim");
    frames(&mut app);
    type_text(&mut app, "Buy paint");
    press(&mut app, "enter");
    frames(&mut app);
    let new = new_ones(&mut app);
    assert_eq!(new[1].1.fields["assignee"]["accountId"], "kim");
    press(&mut app, "escape");

    group(&mut app, "labels");
    app.click("create-in-labels:a");
    frames(&mut app);
    type_text(&mut app, "Fix it");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(new_ones(&mut app)[2].1.fields["labels"], json!(["a"]));
    press(&mut app, "escape");

    // Nobody can make something that is resolved.
    group(&mut app, "resolution");
    assert!(rows(&mut app).contains(&"Fixed (1)".to_string()));
    assert!(!is_on_screen(&mut app, "create-in-resolution:1"));
    assert!(is_on_screen(&mut app, "create-in-resolution"));
}

#[gpui_kit::test]
fn create_a_child(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    // An epic gets a story and a story a sub-task, but nothing goes below that.
    assert!(!is_on_screen(&mut app, ("add-child", 2usize)));
    app.window(|window, cx| window.click(("add-child", 3usize), cx));
    frames(&mut app);
    type_text(&mut app, "Phone the shop");
    press(&mut app, "enter");
    frames(&mut app);
    let new = new_ones(&mut app);
    assert_eq!(new[0].1.fields["parent"]["key"], "AB-3");
    assert_eq!(new[0].1.work_type["name"], "Sub-task");
    let rows = rows(&mut app);
    assert_eq!(rows[..4], ["1", "  2", "    5", "  3"]);
    assert_eq!(rows[4], format!("    {}", new[0].0));

    // The menu of the row has it too, for the keyboard.
    press(&mut app, "escape");
    let can = |app: &mut TestApp, id: u64| {
        with(app, |shell, _, cx| {
            let all = shell.actions(id, cx);
            all.into_iter().find(|it| it.name == "Create child item")
        })
    };
    assert!(can(&mut app, 5).is_none());
    let act = can(&mut app, 2).unwrap().run;
    with(&mut app, |shell, window, cx| act(shell, 2, window, cx));
    frames(&mut app);
    type_text(&mut app, "Find a ladder");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(new_ones(&mut app)[1].1.fields["parent"]["key"], "AB-2");
}

/// The forms of a space can come after its list.
#[gpui_kit::test]
fn create_when_the_forms_come(cx: &mut TestAppContext) {
    let mut app = start_with(cx, six(), vec![]);
    group(&mut app, "labels");
    let create = "create-in-labels:a";
    assert!(!is_on_screen(&mut app, create));
    store(&mut app, |store| {
        know(store, "1", story(), &May::everything())
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    frames(&mut app);
    assert!(is_on_screen(&mut app, create));
}

#[gpui_kit::test]
fn drag_by_rank(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    // Story 3 above story 2.
    drag(&mut app, 3, 1, 0.1);
    assert_eq!(texts(&edits(&mut app)), ["3 Before(2)"]);
    assert_eq!(rows(&mut app), ["1", "  3", "  2", "    5", "4", "6"]);
    // Below the open epic is above its first story, so it gets that parent.
    drag(&mut app, 4, 0, 0.9);
    let done = texts(&edits(&mut app));
    assert_eq!(done[1..], ["4 parent AB-1", "4 Before(3)"]);
    assert_eq!(rows(&mut app), ["1", "  4", "  3", "  2", "    5", "6"]);

    // With another order it only gets the parent.
    change(&mut app, |list, _| {
        list.view.rows.sort = Some(Sort {
            field: "issuekey".into(),
            down: false,
        });
    });
    assert_eq!(rows(&mut app), ["1", "  2", "    5", "  3", "  4", "6"]);
    drag(&mut app, 4, 1, 0.1);
    assert_eq!(edits(&mut app).len(), 3);
    assert_eq!(messages(&mut app), 1);
}

#[gpui_kit::test]
fn drag_to_a_parent(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    drag(&mut app, 3, 5, 0.5);
    assert_eq!(texts(&edits(&mut app)), ["3 parent AB-6"]);
    assert_eq!(rows(&mut app), ["1", "  2", "    5", "4", "6", "  3"]);
    // An epic can't go below a story, and a sub-task can't go without a parent.
    drag(&mut app, 4, 3, 0.5);
    drag(&mut app, 2, 3, 0.1);
    let list = view(&mut app);
    let why = |app: &mut TestApp, id: u64, to: Option<u64>| {
        app.cx.read(|cx| {
            let list = list.read(cx);
            list.why_not(id, to, &list.levels(), cx).unwrap()
        })
    };
    let text = "A work item of type Epic can't go below one of type Story";
    assert_eq!(why(&mut app, 6, Some(4)), text);
    let text = "AB-5 is a Sub-task and needs a parent";
    assert_eq!(why(&mut app, 5, None), text);
    assert_eq!(messages(&mut app), 2);
    assert_eq!(edits(&mut app).len(), 1);
    drag(&mut app, 2, 3, 0.5);
    assert_eq!(texts(&edits(&mut app))[1..], ["5 parent AB-4"]);
}

/// In a group, what shows without a parent can have one somewhere else.
#[gpui_kit::test]
fn drag_in_a_group(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    group(&mut app, "status");
    let all = ["To do (4)", "1", "  2", "    5", "6", "Doing (1)", "3"];
    assert_eq!(rows(&mut app)[..7], all);
    let last = ["Done (1)", "4"];
    assert_eq!(rows(&mut app)[7..], last);
    let row = |app: &mut TestApp, text: &str| {
        // With the rows to create in between.
        app.window(|window, _| {
            let mut all = (0..20usize).filter_map(|row| {
                let id = window.try_find(cell_id(row, 1))?;
                Some((row, id.label()?.to_string()))
            });
            all.find(|(_, label)| label.contains(text)).unwrap().0
        })
    };
    let (three, four) = (row(&mut app, "AB-3"), row(&mut app, "AB-4"));
    drag(&mut app, four, three, 0.1);
    assert_eq!(edits(&mut app).len(), 0);
    let two = row(&mut app, "AB-2");
    drag(&mut app, four, two, 0.1);
    assert_eq!(texts(&edits(&mut app)), ["4 parent AB-1"]);
}

/// Two boards of one space each have a list.
#[gpui_kit::test]
fn two_lists_of_a_space(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let save = |app: &mut TestApp, name: &str| {
        app.click("views");
        app.click("new-view");
        type_text(app, name);
        press(app, "enter");
        press(app, "escape");
    };
    save(&mut app, "One");
    open(&mut app, list_of("1", None, None));
    save(&mut app, "Two");
    group(&mut app, "status");
    open(&mut app, list_of("1", Some("10"), None));
    assert_eq!(rows(&mut app)[0], "To do (4)");
    save(&mut app, "Three");
    let all = store(&mut app, |store| store.setting("app.views.list.1").unwrap());
    let all: Vec<Value> = serde_json::from_str(&all.unwrap()).unwrap();
    let names: Vec<&str> = all.iter().filter_map(|it| it["name"].as_str()).collect();
    assert_eq!(names, ["One", "Two", "Three"]);
    // The view that is open goes along.
    open(&mut app, list_of("1", None, None));
    app.click("views");
    app.window(|window, cx| window.click(("open-view", 0usize), cx));
    app.settle();
    open(&mut app, list_of("1", Some("10"), None));
    frames(&mut app);
    assert!(has_label(&mut app, "Saved views: One"));
}

/// Sync goes on while someone holds a row.
#[gpui_kit::test]
fn news_during_a_drag(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let button = MouseButton::Left;
    let at = app.window(|window, cx| {
        let row = window.find(cell_id(4, 1)).bounds();
        let from = point(row.right() - px(60.), row.center().y);
        window.pointer_down(from, button, cx);
        window.pointer_move(from + point(px(0.), px(8.)), Some(button), cx);
        point(from.x, row.top() + px(2.))
    });
    app.settle();
    app.sync_says(SyncEvent::ReferencesChanged);
    frames(&mut app);
    for _ in 0..2 {
        app.window(|window, cx| window.pointer_move(at, Some(button), cx));
        app.settle();
    }
    app.window(|window, cx| window.pointer_up(at, button, cx));
    app.settle();
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn select_many(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let selected = |app: &mut TestApp| with(app, |shell, _, cx| shell.several(cx));
    click_cell(&mut app, 0, 0, Modifiers::none());
    // Not what is below it.
    assert_eq!(selected(&mut app), [1]);
    click_cell(&mut app, 3, 0, Modifiers::shift());
    assert_eq!(selected(&mut app), [1, 2, 5, 3]);
    assert!(is_on_screen(&mut app, "several"));
    // Together with its child, which stays below it.
    press(&mut app, "escape");
    click_cell(&mut app, 1, 0, Modifiers::none());
    click_cell(&mut app, 2, 0, Modifiers::none());
    drag(&mut app, 1, 5, 0.5);
    assert_eq!(texts(&edits(&mut app)), ["2 parent AB-6"]);
    // The box of the header leaves out what is only there for its child.
    press(&mut app, "escape");
    change(&mut app, |list, _| list.view.filter.text = "AB-5".into());
    assert!(rows(&mut app).contains(&"    5".to_string()));
    press(&mut app, "secondary-a");
    frames(&mut app);
    assert_eq!(selected(&mut app), [5]);
}

#[gpui_kit::test]
fn clear_a_value_in_two_groups(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    group(&mut app, "labels");
    let two = ["a (1)", "2", "b (1)", "2"];
    assert_eq!(rows(&mut app)[..4], two);
    assert!(rows(&mut app).contains(&"No label (5)".to_string()));
    with(&mut app, |shell, _, cx| {
        let change = Change::Field {
            field: "labels".into(),
            name: "Labels".into(),
            from: json!(["a", "b"]),
            to: json!(["b"]),
        };
        assert!(shell.edit(2, change, cx));
    });
    frames(&mut app);
    app.click("refresh");
    frames(&mut app);
    assert_eq!(rows(&mut app)[..2], ["b (1)", "2"]);
}

#[gpui_kit::test]
fn hide_done(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    menu(&mut app, "Hide finished work items");
    assert_eq!(rows(&mut app), ["1", "  2", "    5", "  3", "6"]);
    assert!(has_label(&mut app, "1 finished work item hidden"));
    app.click("show-done");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 6);
}

#[gpui_kit::test]
fn search_and_filter(cx: &mut TestAppContext) {
    let mut items = six();
    items.push(item(
        7,
        TO_DO,
        json!({"summary": "Roof of another space", "project": {"id": "5", "key": "MK"}}),
    ));
    let mut app = start(cx, items);
    let search = |app: &mut TestApp, text: &str| {
        click_label(app, "Search this list");
        press(app, "secondary-a");
        type_text(app, text);
        press(app, "enter");
        frames(app);
    };
    // The epic matches too, and the space is a limit.
    search(&mut app, "roof");
    assert_eq!(rows(&mut app), ["1", "  2"]);
    // The parents come along.
    search(&mut app, "AB-5");
    assert_eq!(rows(&mut app), ["1~", "  2~", "    5"]);
    assert!(has_label(&mut app, "1 work item"));
    search(&mut app, "nothing like this");
    assert!(has_label(&mut app, "No work items match"));
    app.click("clear-filters");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 6);

    let kim = FieldFilter {
        field: "assignee".into(),
        test: Test::Any(vec![Some(Choice {
            name: "Kim".into(),
            ids: vec!["kim".into()],
        })]),
    };
    change(&mut app, |list, _| list.view.filter.fields = vec![kim]);
    assert_eq!(rows(&mut app), ["1~", "  2"]);

    // JQL takes the place of the filters, and gives them back.
    menu(&mut app, "Filter with JQL");
    let list = view(&mut app);
    let jql = |app: &mut TestApp, jql: &str| {
        app.window(|window, cx| {
            list.update(cx, |list, cx| list.set_jql(Some(jql.into()), window, cx));
        });
        app.settle();
        frames(app);
    };
    jql(&mut app, "status = Done OR project = MK");
    assert_eq!(rows(&mut app), ["4"]);
    // Jirst can't answer this one.
    let fake = Fake::default();
    fake.pages.lock().unwrap().push_back(Ok((vec![3, 7], None)));
    let fake = connect(&mut app, fake);
    jql(&mut app, "status was Done");
    let asked = fake.asked.lock().unwrap().clone();
    assert!(asked.iter().any(|it| it.starts_with("project = 1 AND ")));
    assert_eq!(rows(&mut app), ["1~", "  3"]);
    assert!(is_on_screen(&mut app, "ask-again"));
    menu(&mut app, "Filter with choices");
    assert_eq!(rows(&mut app), ["1~", "  2"]);
}

/// Columns and groups of fields that nobody can filter on.
#[gpui_kit::test]
fn any_field(cx: &mut TestAppContext) {
    let mut items = six();
    items[1].fields["team"] = json!({"id": "t1", "name": "Tigers"});
    items[1].fields["comment"] = json!({"total": 3, "comments": []});
    items[2].fields["team"] = json!({"id": "t2", "name": "Lions"});
    let mut app = start(cx, items);
    crate::board::tests::store(&mut app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let more = [
            ("team", "Team", "team"),
            ("comment", "Comments", "comments-page"),
        ];
        fields.extend(more.map(|(id, name, kind)| Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"clauseNames": [id], "navigable": id != "comment",
                "schema": {"type": kind}}),
        }));
        store.replace_references(RefKind::Field, &fields).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    frames(&mut app);
    for name in ["Team", "Comments"] {
        app.click("add-column");
        frames(&mut app);
        click_label(&mut app, name);
        frames(&mut app);
    }
    assert!(has_label(&mut app, "Tigers") && has_label(&mut app, "3"));
    // Jirst doesn't keep the number of comments for sorting.
    assert!(has_label(&mut app, "Sort by Team") && !has_label(&mut app, "Sort by Comments"));
    click_label(&mut app, "Sort by Team");
    frames(&mut app);
    let list = view(&mut app);
    let sort = app.cx.read(|cx| list.read(cx).view.rows.sort.clone());
    assert_eq!(sort.unwrap().field, "team");
    app.click("group");
    frames(&mut app);
    type_text(&mut app, "team");
    press(&mut app, "enter");
    frames(&mut app);
    let groups = rows(&mut app).into_iter().filter(|it| it.contains('('));
    let groups: Vec<_> = groups.collect();
    assert_eq!(groups, ["Lions (1)", "Tigers (1)", "None (4)"]);
}

#[gpui_kit::test]
fn only_these(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    menu(&mut app, "Hide finished work items");
    let only = Some(("Done last week".to_string(), vec![4, 3]));
    open(&mut app, list_of("1", Some("10"), only));
    assert_eq!(rows(&mut app), ["3", "4"]);
    assert!(!is_on_screen(&mut app, "create-row"));
    app.click("clear-only");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 5);
}

#[gpui_kit::test]
fn saved_views(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let views = |app: &mut TestApp| {
        app.click("views");
        app.settle();
    };
    let save = |app: &mut TestApp, name: &str| {
        app.click("new-view");
        type_text(app, name);
        press(app, "enter");
    };
    views(&mut app);
    let mine = "Only you see these. Jira doesn't share its own views.";
    assert!(has_label(&mut app, mine));
    save(&mut app, "Everything");
    press(&mut app, "escape");
    group(&mut app, "status");
    views(&mut app);
    // What is on screen isn't as it was saved.
    assert!(is_on_screen(&mut app, "save-changes"));
    save(&mut app, "By status");
    assert!(!is_on_screen(&mut app, "save-changes"));

    app.window(|window, cx| window.click(("open-view", 0usize), cx));
    app.settle();
    frames(&mut app);
    assert_eq!(rows(&mut app)[0], "1");
    let names = |app: &mut TestApp| {
        store(app, |store| {
            let all = store.setting("app.views.list.1").unwrap().unwrap();
            let all: Vec<Value> = serde_json::from_str(&all).unwrap();
            let names = all
                .iter()
                .map(|it| it["name"].as_str().unwrap().to_string());
            names.collect::<Vec<_>>()
        })
    };
    views(&mut app);
    app.window(|window, cx| window.click(("first-view", 1usize), cx));
    app.settle();
    assert_eq!(names(&mut app), ["By status", "Everything"]);
    app.window(|window, cx| window.click(("view-down", 1usize), cx));
    app.settle();
    assert_eq!(names(&mut app), ["Everything", "By status"]);
    app.window(|window, cx| window.click(("rename-view", 1usize), cx));
    app.settle();
    press(&mut app, "secondary-a");
    type_text(&mut app, "Per status");
    press(&mut app, "enter");
    app.window(|window, cx| window.click(("delete-view", 0usize), cx));
    app.settle();
    assert_eq!(names(&mut app), ["Per status"]);
    app.click("undo-delete");
    assert_eq!(names(&mut app), ["Everything", "Per status"]);

    app.restart();
    open(&mut app, list_of("1", Some("10"), None));
    views(&mut app);
    app.window(|window, cx| window.click(("open-view", 1usize), cx));
    app.settle();
    frames(&mut app);
    assert_eq!(rows(&mut app)[0], "To do (4)");
}

#[gpui_kit::test]
fn business_columns(cx: &mut TestAppContext) {
    let of = |id: u64, category: &str| {
        let project = json!({"id": "5", "key": "MK", "name": "Marketing"});
        let category = json!({"id": category, "value": category});
        item(id, TO_DO, json!({"project": project, CATEGORY: category}))
    };
    let mut app = start(cx, vec![of(1, "Ads"), of(2, "Events")]);
    app.click("sidebar-space-5");
    frames(&mut app);
    let list = view(&mut app);
    let second = app.cx.read(|cx| {
        let fields = list.read(cx).table.read(cx).fields(cx);
        fields[2].name.clone()
    });
    assert_eq!(second, "Category");
    group(&mut app, CATEGORY);
    assert_eq!(rows(&mut app), ["Ads (1)", "1", "Events (1)", "2"]);
    menu(&mut app, "Edit categories in browser");
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/jira/core/projects/MK/list"), "{url}");
}

#[gpui_kit::test]
fn ten_thousand(cx: &mut TestAppContext) {
    let items = (1..=10_000).map(|id| match id % 10 {
        1 => epic(id, "Epic"),
        rest => item(id, TO_DO, below(id - rest.max(2) + 1, json!({}))),
    });
    let mut app = start(cx, items.collect());
    assert_eq!(rows(&mut app).len(), 10_000);
    // Only what is near the visible part is drawn.
    assert!(is_on_screen(&mut app, cell_id(5, 1)));
    assert!(!is_on_screen(&mut app, cell_id(200, 1)));
}

#[gpui_kit::test]
fn for_a_screen_reader(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    assert!(has_label(&mut app, "Epic AB-1 Roof works, open"));
    assert!(has_label(&mut app, "Sub-task AB-5 Work item 5"));
    app.window(|window, cx| window.click(("open-row", 0usize), cx));
    frames(&mut app);
    assert!(has_label(&mut app, "Epic AB-1 Roof works, closed"));
    group(&mut app, "status");
    assert!(has_label(&mut app, "To do, 4 work items, open"));
    assert!(has_label(&mut app, "Create a work item here"));
}

/// Its last edit goes on when Jirst closes.
#[gpui_kit::test]
fn closing_keeps_what_was_typed(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    editable(&mut app);
    click_cell(&mut app, 0, 1, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "Zoo");
    app.restart();
    assert_eq!(texts(&edits(&mut app)), ["1 summary \"Zoo\""]);
}

/// A view that this Jirst can't read isn't lost when someone saves another one.
#[gpui_kit::test]
fn views_that_cannot_be_read(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let stored =
        |app: &mut TestApp| store(app, |store| store.setting("app.views.list.1").unwrap()).unwrap();
    let put = |app: &mut TestApp, text: &str| {
        store(app, |store| {
            store.set_setting("app.views.list.1", text).unwrap()
        });
    };
    let save = |app: &mut TestApp| {
        app.click("views");
        app.click("new-view");
        type_text(app, "Mine");
        press(app, "enter");
        press(app, "escape");
    };
    put(&mut app, r#"[{"name": "Later", "view": {"rows": 7}}]"#);
    save(&mut app);
    let all: Vec<Value> = serde_json::from_str(&stored(&mut app)).unwrap();
    let names: Vec<_> = all.iter().map(|it| it["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Mine", "Later"]);
    put(&mut app, "not a list");
    save(&mut app);
    assert_eq!(stored(&mut app), "not a list");
}
