mod groups;
mod split;
mod sprints;

use gpui_kit::{
    Bounds, MouseButton, Pixels, Point, SharedString, TestAppContext, point, px,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    ask::FieldKind,
    backlog::{ListKind, SidePanel, Spot},
    board::{Backlog, BoardKind, BoardSettings, Sprint},
    edits::{StatusRef, Transition},
    model::{RefKind, Reference, WorkItem},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, area, change_view, changed, click_label, has_label, is_on_screen, item,
        news, person, press, settings, start, store, subtask, type_text,
    },
    create::tests::{choose as choose_in, know as know_forms, make, may_create, new_ones, story},
    edit::tests::{Fake, choice, edits, field, jira},
    fields::FormOf,
    screens::Screen,
    testing::{TestApp, space},
};

const SPRINT: &str = "customfield_2";
const POINTS: &str = "customfield_3";

fn sprint(id: u64, active: bool) -> Sprint {
    let at = |day: &str| Some(format!("2026-01-{day}T09:00:00Z").parse().unwrap());
    Sprint {
        id,
        name: format!("Sprint {id}"),
        goal: active.then(|| "Ship the\nquotes".into()),
        start: at("05"),
        end: at("16"),
        active,
        board: 10,
        completed: None,
    }
}

fn within(id: u64) -> Value {
    let state = if id == 5 { "active" } else { "future" };
    json!([{"id": id, "name": format!("Sprint {id}"), "state": state, "boardId": 10}])
}

/// Adds the fields and sprints that a backlog needs.
fn fill(app: &mut TestApp) {
    store(app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let more = [
            (SPRINT, "Sprint", "com.pyxis.greenhopper.jira:gh-sprint"),
            (
                POINTS,
                "Story points",
                "com.pyxis.greenhopper.jira:jsw-story-points",
            ),
        ];
        fields.extend(more.map(|(id, name, custom)| Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}}),
        }));
        store.replace_references(RefKind::Field, &fields).unwrap();
        let sprints = [5, 6].map(|id| Reference {
            kind: RefKind::Sprint,
            id: id.to_string(),
            name: format!("Sprint {id}"),
            json: within(id)[0].clone(),
        });
        store.replace_references(RefKind::Sprint, &sprints).unwrap();
    });
    news(app, jirst_core::sync::SyncEvent::ReferencesChanged);
}

fn scrum() -> BoardSettings {
    BoardSettings {
        kind: BoardKind::Scrum,
        sprints: vec![sprint(5, true), sprint(6, false)],
        estimate: Some(POINTS.into()),
        ..settings("10")
    }
}

fn go(app: &mut TestApp, to: Screen) {
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |shell, cx| shell.go(to, window, cx)));
    app.settle();
}

/// The backlog of a scrum board: 1 and 2 in Sprint 5, nothing in Sprint 6, and 3 to 6 below that.
fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=6).map(|id| {
        let mut fields = json!({POINTS: id as f64});
        if id <= 2 {
            fields[SPRINT] = within(5);
        }
        item(id, if id == 2 { DONE } else { TO_DO }, fields)
    });
    open_with(cx, scrum(), items.collect())
}

fn open_with(
    cx: &mut TestAppContext,
    settings: BoardSettings,
    items: Vec<WorkItem>,
) -> TestApp<'_> {
    let mut app = start(cx, settings, items);
    fill(&mut app);
    go(&mut app, Screen::Backlog("10".into()));
    app
}

/// Such as `Sprint 5: 1 2 | Backlog: 3`.
fn rows(app: &mut TestApp) -> String {
    let area = area(app);
    app.cx.read(|cx| {
        let area = area.read(cx);
        let list = |list: &List| {
            let rows = list.rows.iter().map(|row| format!(" {}", row.id));
            format!("{}:{}", list.name, rows.collect::<String>())
        };
        let lists: Vec<_> = area.page().unwrap().lists.iter().map(list).collect();
        lists.join(" | ")
    })
}

fn click(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) {
    app.window(|window, cx| window.click(id, cx));
    app.settle();
}

/// Whether something on the screen says this.
fn said(app: &mut TestApp, text: &str) -> bool {
    app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut labels = all.filter_map(|it| it.label().map(String::from));
        labels.any(|it| it.contains(text))
    })
}

fn row(app: &mut TestApp, id: u64) -> Bounds<Pixels> {
    app.window(|window, _| window.find(("row", id as usize)).bounds())
}

fn pick(app: &mut TestApp, id: u64) {
    // At the summary, because the buttons in a row don't drag it.
    let pencil = format!("edit-summary-{id}");
    let pencil = app.window(|window, _| window.find(SharedString::from(pencil)).bounds());
    let at = point(pencil.left() - px(12.), row(app, id).center().y);
    app.window(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_move(at + point(px(4.), px(0.)), Some(MouseButton::Left), cx);
    });
    app.settle();
}

fn hold_at(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    app.settle();
}

fn release(app: &mut TestApp, at: Point<Pixels>) {
    hold_at(app, at);
    app.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    app.settle();
}

/// Just above or below the middle of a row.
fn near(app: &mut TestApp, id: u64, below: f32) -> Point<Pixels> {
    row(app, id).center() + point(px(0.), px(below))
}

fn selected(app: &mut TestApp) -> Vec<u64> {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).selected().to_vec())
}

fn select(app: &mut TestApp, ids: &[u64]) {
    let area = area(app);
    app.cx.update(|cx| {
        area.update(cx, |area, cx| {
            area.select(ids.first().copied(), cx);
            ids[1..]
                .iter()
                .for_each(|id| area.select_more(*id, false, cx));
        });
    });
    app.settle();
}

fn know(app: &mut TestApp, id: u64, to: &[usize]) {
    let moves: Vec<Transition> = to
        .iter()
        .map(|to| {
            let status =
                json!({"id": to.to_string(), "name": "x", "statusCategory": {"key": "new"}});
            Transition {
                id: format!("7{to}"),
                name: "Go".into(),
                to: StatusRef::of(&status).unwrap(),
                has_form: false,
                looped: false,
            }
        })
        .collect();
    store(app, |store| {
        let now = store.work_item_in_jira(id).unwrap().unwrap();
        let now = now.fields["status"]["id"].as_str().unwrap().to_string();
        store.save_transitions(id, &now, &moves).unwrap();
    });
}

#[gpui_kit::test]
fn backlog_tab(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 3 4 5 6"
    );
    assert!(is_on_screen(&mut app, "tab-backlog"));
    // What is filtered here is filtered on the board, and the panel stays open.
    click(&mut app, ("row", 1usize));
    let shell = app.shell();
    let in_panel = |app: &mut TestApp| {
        let shell = shell.clone();
        app.cx.read(|cx| shell.read(cx).panel().read(cx).item())
    };
    assert_eq!(in_panel(&mut app), Some(1));
    change_view(&mut app, |view| view.filters.text = "item 1".into());
    assert_eq!(rows(&mut app), "Sprint 5: 1 | Sprint 6: | Backlog:");
    app.click("tab-board");
    assert_eq!(in_panel(&mut app), Some(1));
    let area = area(&mut app);
    assert!(
        app.cx
            .read(|cx| area.read(cx).page().is_none() && area.read(cx).is_filtered())
    );
    app.click("tab-backlog");
    assert_eq!(selected(&mut app), [1]);
    // The version is a filter too, and "Clear filters" takes it away.
    let version = json!([{"field": "fixVersions", "test": {"Any": [null]}}]);
    let version: Vec<jirst_core::query::FieldFilter> = serde_json::from_value(version).unwrap();
    change_view(&mut app, |view| view.filters.more = version);
    app.click("clear-filters");
    assert!(app.cx.read(|cx| !area.read(cx).is_filtered()));
    // A board without one has no tab.
    store(&mut app, |store| {
        store.save_board(&settings("10"), &[]).unwrap()
    });
    news(
        &mut app,
        jirst_core::sync::SyncEvent::BoardChanged { id: "10".into() },
    );
    assert!(!is_on_screen(&mut app, "tab-backlog"));
}

#[gpui_kit::test]
fn lists(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(has_label(&mut app, "Sprint 5, 2 work items"));
    assert!(has_label(&mut app, "Backlog, 4 work items"));
    let sums = "To do: 1 point, In progress: 0 points, Done: 2 points";
    assert!(has_label(&mut app, sums));
    change_view(&mut app, |view| view.filters.text = "item 4".into());
    assert!(has_label(&mut app, "Backlog, 1 of 4"));
    change_view(&mut app, |view| view.filters.text = String::new());
    // It stays folded after a restart, where the backlog is still open.
    click_label(&mut app, "Collapse Sprint 5");
    assert!(!is_on_screen(&mut app, ("row", 1usize)));
    app.restart();
    news(&mut app, changed(&[1]));
    assert!(is_on_screen(&mut app, ("row", 3usize)));
    assert!(!is_on_screen(&mut app, ("row", 1usize)));
    click_label(&mut app, "Expand Sprint 5");
    assert!(is_on_screen(&mut app, ("row", 1usize)));
}

#[gpui_kit::test]
fn row_and_view_settings(cx: &mut TestAppContext) {
    let fields = json!({
        POINTS: 3.0,
        "assignee": person("kim", "Kim")["assignee"],
        "fixVersions": [{"id": "70", "name": "2.0"}],
        "duedate": "2020-01-02",
    });
    let mut app = open_with(
        cx,
        scrum(),
        vec![item(1, DOING, fields), subtask(2, 1, TO_DO)],
    );
    // Only a board has swimlanes.
    assert!(is_on_screen(&mut app, "view-settings"));
    assert!(!is_on_screen(&mut app, "group"));
    let says = |app: &mut TestApp| {
        app.window(|window, _| {
            let row = window.find(("row", 1usize));
            row.description().unwrap_or_default().to_string()
        })
    };
    let all = says(&mut app);
    for part in [
        "Story",
        "1 sub-task",
        "Version 2.0",
        "overdue",
        "Priority",
        "Estimate: 3",
        "Assignee: Kim",
    ] {
        assert!(all.contains(part), "{part} is missing in {all}");
    }
    app.click("view-settings");
    for id in [
        "show-version",
        "show-due",
        "show-priority",
        "show-row-estimate",
        "show-assignee",
    ] {
        app.click(id);
    }
    let less = says(&mut app);
    for part in ["Version", "Due", "Priority", "Estimate", "Assignee"] {
        assert!(!less.contains(part), "{part} is still in {less}");
    }
    app.click("compact");
    assert!(row(&mut app, 1).size.height < px(ROW));
    // It is at the bottom of the settings.
    app.window(|window, cx| {
        let delta = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-600.)));
        window.scroll("compact", delta, cx);
    });
    app.settle();
    app.click("expand-subtasks");
    assert!(is_on_screen(&mut app, ("row", 2usize)));
    app.click("collapse-subtasks");
    assert!(!is_on_screen(&mut app, ("row", 2usize)));
    // The board keeps its own fields, and all of it stays.
    change_view(&mut app, |view| view.backlog.fields = vec!["labels".into()]);
    app.restart();
    news(&mut app, changed(&[1]));
    let area = area(&mut app);
    app.cx.read(|cx| {
        let view = &area.read(cx).open.as_ref().unwrap().view;
        assert!(view.backlog.compact && view.fields.is_empty());
        assert_eq!(
            (view.backlog.hidden.len(), &*view.backlog.fields[0]),
            (5, "labels")
        );
    });
}

#[gpui_kit::test]
fn drag(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Between two rows, and into another list.
    pick(&mut app, 6);
    let to = near(&mut app, 4, -6.);
    hold_at(&mut app, to);
    assert!(is_on_screen(&mut app, "drop-line"));
    release(&mut app, to);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 3 6 4 5"
    );
    pick(&mut app, 3);
    let to = near(&mut app, 1, 6.);
    release(&mut app, to);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 3 2 | Sprint 6: | Backlog: 6 4 5"
    );
    // An empty list, with several at once.
    select(&mut app, &[4, 6]);
    pick(&mut app, 4);
    let to = app.window(|window, _| window.find(("nothing", 1usize)).bounds().center());
    release(&mut app, to);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 3 2 | Sprint 6: 6 4 | Backlog: 5"
    );
    // A folded one.
    click_label(&mut app, "Collapse Sprint 6");
    pick(&mut app, 5);
    let to = app.window(|window, _| window.find(("list", 1usize)).bounds().center());
    release(&mut app, to);
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 3 2 | Sprint 6: 6 4 5 | Backlog:"
    );
}

#[gpui_kit::test]
fn news_and_escape_during_a_drag(cx: &mut TestAppContext) {
    let mut app = open(cx);
    pick(&mut app, 6);
    let to = near(&mut app, 4, -6.);
    hold_at(&mut app, to);
    // Someone else puts one more above it. The rows stay where they are until the drop.
    let was = row(&mut app, 4);
    store(&mut app, |store| {
        store
            .save_work_items(&[item(9, TO_DO, json!({"customfield_1": "0|000000"}))])
            .unwrap();
    });
    news(&mut app, changed(&[9]));
    assert_eq!(row(&mut app, 4), was);
    press(&mut app, "escape");
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 9 3 4 5 6"
    );
    app.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 9 3 4 5 6"
    );
}

#[gpui_kit::test]
fn drag_shows_at_once(cx: &mut TestAppContext) {
    let items = (1..=60).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let fifty: Vec<u64> = (1..=50).collect();
    select(&mut app, &fifty);
    let area = area(&mut app);
    app.cx.update(|cx| {
        area.update(cx, |area, cx| {
            area.move_items(&fifty, ListKind::Sprint(6), Spot::Top, cx)
        });
    });
    let lists = app.cx.read(|cx| {
        let lists = &area.read(cx).page().unwrap().lists;
        lists.iter().map(|list| list.shown).collect::<Vec<_>>()
    });
    assert_eq!(lists, [0, 50, 10]);
}

fn kanban() -> BoardSettings {
    let mut settings = settings("10");
    settings.backlog = Backlog::Statuses(vec!["9".into()]);
    settings.columns[0].statuses.push(DOING.to_string());
    settings.columns.remove(1);
    settings
}

#[gpui_kit::test]
fn kanban_drop(cx: &mut TestAppContext) {
    let items = (1..=3).map(|id| item(id, 9, json!({})));
    let mut app = open_with(cx, kanban(), items.collect());
    assert_eq!(rows(&mut app), "To do: | Backlog: 1 2 3");
    // The first status of the column isn't allowed for 1, and none is for 2.
    know(&mut app, 1, &[DOING]);
    know(&mut app, 2, &[DONE]);
    select(&mut app, &[1, 2]);
    pick(&mut app, 1);
    let to = app.window(|window, _| window.find(("nothing", 0usize)).bounds().center());
    release(&mut app, to);
    assert_eq!(rows(&mut app), "To do: 1 | Backlog: 2 3");
    let status = store(&mut app, |store| {
        store.work_item("AB-1").unwrap().unwrap().fields["status"]["id"].clone()
    });
    assert_eq!(status, json!(DOING.to_string()));
    assert!(said(&mut app, "AB-2"));
}

#[gpui_kit::test]
fn team_board_unknown(cx: &mut TestAppContext) {
    let settings = BoardSettings {
        kind: BoardKind::Team {
            sprints: false,
            backlog: true,
        },
        backlog: Backlog::Unknown,
        ..settings("10")
    };
    let mut app = open_with(cx, settings, vec![item(1, TO_DO, json!({}))]);
    let area = area(&mut app);
    let title = app.cx.read(|cx| area.read(cx).nothing().unwrap().title);
    assert_eq!(
        title,
        "Jira doesn't share which work items are in this backlog"
    );
    app.click("open-in-browser");
    assert!(app.cx.opened_url().unwrap().ends_with("rapidView=10"));
}

#[gpui_kit::test]
fn move_the_line(cx: &mut TestAppContext) {
    let mut settings = scrum();
    settings.sprints.pop();
    let mut app = open(cx);
    store(&mut app, |store| store.save_board(&settings, &[]).unwrap());
    store(&mut app, |store| {
        let sprint = Reference {
            kind: RefKind::Sprint,
            id: "5".into(),
            name: "Sprint 5".into(),
            json: within(5)[0].clone(),
        };
        store
            .replace_references(RefKind::Sprint, &[sprint])
            .unwrap();
    });
    news(
        &mut app,
        jirst_core::sync::SyncEvent::BoardChanged { id: "10".into() },
    );
    assert_eq!(rows(&mut app), "Sprint 5: 1 2 | Backlog: 3 4 5 6");
    let line = app.window(|window, _| window.find(("boundary", 1usize)).bounds().center());
    app.window(|window, cx| {
        window.pointer_move(line, None, cx);
        window.pointer_down(line, MouseButton::Left, cx);
        window.pointer_move(line + point(px(0.), px(4.)), Some(MouseButton::Left), cx);
    });
    app.settle();
    let to = near(&mut app, 5, 6.);
    hold_at(&mut app, to);
    assert!(has_label(&mut app, "3 work items, 12 points to Sprint 5"));
    release(&mut app, to);
    assert_eq!(rows(&mut app), "Sprint 5: 1 2 3 4 5 | Backlog: 6");
    // With the keys, and back up.
    click(&mut app, ("boundary", 1usize));
    press(&mut app, "up");
    press(&mut app, "escape");
    assert_eq!(rows(&mut app), "Sprint 5: 1 2 3 4 5 | Backlog: 6");
    press(&mut app, "up");
    press(&mut app, "up");
    press(&mut app, "enter");
    assert_eq!(rows(&mut app), "Sprint 5: 1 2 3 | Backlog: 4 5 6");
}

#[gpui_kit::test]
fn several_and_keys(cx: &mut TestAppContext) {
    let mut app = open(cx);
    click(&mut app, ("row", 1usize));
    press(&mut app, "escape");
    press(&mut app, "j");
    press(&mut app, "j");
    press(&mut app, "j");
    // From one list to the next.
    let now = selected(&mut app);
    assert_eq!(now.len(), 1);
    press(&mut app, "shift-j");
    assert_eq!(selected(&mut app).len(), 2);
    select(&mut app, &[1]);
    press(&mut app, "n");
    assert_eq!(selected(&mut app), [3]);
    press(&mut app, "p");
    assert_eq!(selected(&mut app), [1]);
    let at = near(&mut app, 4, 0.);
    app.window(|window, cx| window.pointer_move(at, None, cx));
    click(&mut app, ("select", 4usize));
    assert_eq!(selected(&mut app), [1, 4]);
}

#[gpui_kit::test]
fn menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    select(&mut app, &[4, 5]);
    let shell = app.shell();
    let lists = app
        .cx
        .update(|cx| shell.update(cx, |shell, cx| shell.lists_to_move_to(&[4, 5], cx)));
    let names: Vec<_> = lists.iter().map(|(_, name)| &**name).collect();
    assert_eq!(names, ["Sprint 5", "Sprint 6"]);
    let area = area(&mut app);
    app.cx
        .update(|cx| area.update(cx, |area, cx| area.rank_selected(End::Top, cx)));
    app.settle();
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 4 5 3 6"
    );
    let at = near(&mut app, 3, 0.);
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    app.settle();
    assert!(has_label(&mut app, "Actions for AB-3") && has_label(&mut app, "Move to"));
}

#[gpui_kit::test]
fn sub_tasks_follow(cx: &mut TestAppContext) {
    let items = vec![
        item(1, 9, json!({})),
        subtask(2, 1, 9),
        item(3, 9, json!({})),
        subtask(4, 3, 9),
    ];
    let mut app = open_with(cx, kanban(), items);
    for id in 1..=4 {
        know(&mut app, id, &[TO_DO]);
    }
    // Folded it goes along.
    pick(&mut app, 1);
    let to = app.window(|window, _| window.find(("nothing", 0usize)).bounds().center());
    release(&mut app, to);
    let status = |app: &mut TestApp, key: &str| {
        let key = key.to_string();
        store(app, move |store| {
            store.work_item(&key).unwrap().unwrap().fields["status"]["id"].clone()
        })
    };
    assert_eq!(status(&mut app, "AB-2"), json!("0"));
    // Open it stays.
    change_view(&mut app, |view| view.backlog.open_parents = vec![3]);
    pick(&mut app, 3);
    let to = near(&mut app, 1, 6.);
    release(&mut app, to);
    assert_eq!(
        (status(&mut app, "AB-3"), status(&mut app, "AB-4")),
        (json!("0"), json!("9"))
    );
}

#[gpui_kit::test]
fn empty(cx: &mut TestAppContext) {
    let mut app = open_with(
        cx,
        scrum(),
        vec![item(1, TO_DO, json!({SPRINT: within(5)}))],
    );
    assert!(has_label(
        &mut app,
        "Plan a sprint by dragging work items here"
    ));
    assert!(has_label(&mut app, "Your backlog is empty"));
    change_view(&mut app, |view| view.filters.text = "nowhere".into());
    let area = area(&mut app);
    let title = app.cx.read(|cx| area.read(cx).nothing().unwrap().title);
    assert_eq!(title, "No work items match your filters");
    app.click("clear-filters");
    assert_eq!(rows(&mut app), "Sprint 5: 1 | Sprint 6: | Backlog:");
}

#[gpui_kit::test]
fn tab_goes_past_what_is_in_view(cx: &mut TestAppContext) {
    let items = (10..200).map(|id| item(id, TO_DO, json!({SPRINT: within(5)})));
    let mut app = open_with(cx, scrum(), items.collect());
    assert!(!is_on_screen(&mut app, ("fold", 2_usize)));
    let mut steps = 0;
    let is_last = |app: &mut TestApp| {
        app.window(|window, _| {
            let last = window.try_find(("fold", 2_usize));
            last.is_some_and(|it| it.focused() == Some(true))
        })
    };
    while !is_last(&mut app) {
        press(&mut app, "tab");
        app.settle();
        steps += 1;
        assert!(steps < 80, "Tab never gets to the backlog");
    }
    // And back to the name of the sprint, which is out of view by now.
    let is_first = |app: &mut TestApp| {
        app.window(|window, _| {
            let first = window.try_find(("fold", 0_usize));
            first.is_some_and(|it| it.focused() == Some(true))
        })
    };
    assert!(!is_first(&mut app));
    let mut steps = 0;
    while !is_first(&mut app) {
        press(&mut app, "shift-tab");
        app.settle();
        steps += 1;
        assert!(steps < 10, "Shift+Tab doesn't go back to the sprint");
    }
}

/// Nothing of a row is cut off, however long its status and parent are.
#[gpui_kit::test]
fn rows_fit(cx: &mut TestAppContext) {
    let long = "Something with quite a long name that never fits";
    let epic = item(
        9,
        TO_DO,
        json!({"summary": long, "issuetype": {"id": "10", "name": "Epic"}}),
    );
    let of_epic = json!({SPRINT: within(5), POINTS: 1000, "summary": long, "parent": {"id": "9", "key": "AB-9"}});
    let mut app = open_with(cx, scrum(), vec![epic, item(1, DONE, of_epic)]);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Status).unwrap();
        assert!(!all.is_empty());
        all.iter_mut().for_each(|it| it.name = long.into());
        store.replace_references(RefKind::Status, &all).unwrap();
    });
    let window = app.handle;
    for panel in [None, Some(SidePanel::Epics)] {
        change_view(&mut app, |view| view.backlog.panel = panel);
        for width in (580..1500).step_by(40) {
            let size = gpui_kit::size(px(width as f32), px(800.));
            app.cx.simulate_window_resize(window, size);
            app.settle();
            app.window(|_, _| {});
            app.settle();
            let (row, more) = app.window(|window, _| {
                let row = window.find(("row", 1_usize)).bounds();
                (row, window.find(("row-menu", 1_usize)).bounds())
            });
            assert!(
                more.right() <= row.right(),
                "{panel:?} {width}: {more:?} in {row:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn news_keeps_the_place(cx: &mut TestAppContext) {
    let items = (10..200).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let area = area(&mut app);
    app.cx.read(|cx| {
        area.read(cx)
            .open
            .as_ref()
            .unwrap()
            .backlog
            .scroll_to(3000.)
    });
    app.window(|_, _| {});
    let known: Vec<u64> = (10..200)
        .filter(|id| is_on_screen(&mut app, ("row", *id as usize)))
        .collect();
    // Only what is in view is drawn.
    assert!(known.len() > 5 && known.len() < 40, "{}", known.len());
    let last = *known.last().unwrap();
    let was = row(&mut app, last).top();
    store(&mut app, |store| {
        store.save_work_items(&[item(1, TO_DO, json!({}))]).unwrap()
    });
    news(&mut app, changed(&[1]));
    assert_eq!(row(&mut app, last).top(), was);
}

#[gpui_kit::test]
fn thousands_of_rows(cx: &mut TestAppContext) {
    let items = (1..=10_000).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let drawn = app.window(|window, _| {
        let all = window.elements().into_iter();
        all.filter(|it| {
            it.path()
                .last()
                .is_some_and(|id| id.to_string().starts_with("row-"))
        })
        .count()
    });
    assert!(drawn > 5 && drawn < 200, "{drawn}");
}

#[gpui_kit::test]
fn rows_have_known_places(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let area = area(&mut app);
    app.cx.read(|cx| {
        let area = area.read(cx);
        let shown = &area.open.as_ref().unwrap().backlog;
        assert_eq!(shown.tops.len(), shown.lines.len() + 1);
        // Above and below the middle of a row, on a name, and below everything.
        let line = shown.line_of(4).unwrap();
        let middle = (shown.tops[line] + shown.tops[line + 1]) / 2.;
        let spot = |y: f32| shown.aim(y).map(|it| (it.list, it.spot)).unwrap();
        assert_eq!(spot(middle - 1.), (ListKind::Backlog, Spot::Before(4)));
        assert_eq!(spot(middle + 1.), (ListKind::Backlog, Spot::After(4)));
        assert_eq!(spot(0.), (ListKind::Sprint(5), Spot::Top));
        assert_eq!(spot(1e6), (ListKind::Backlog, Spot::Bottom));
    });
}

#[gpui_kit::test]
fn edit_in_the_row(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shell = app.shell();
    app.cx.update(|cx| {
        let panel = shell.read(cx).panel().clone();
        let about = FormOf::of(&item(3, TO_DO, json!({}))).unwrap();
        let form = vec![
            field(POINTS, "Story points", false, FieldKind::Number),
            field("summary", "Summary", true, FieldKind::Text),
            field("priority", "Priority", false, choice(&["Low", "High"])),
            field("parent", "Parent", false, FieldKind::Parent),
        ];
        panel.update(cx, |panel, _| panel.know_form(about, form));
    });
    click_label(&mut app, "Estimate: 3");
    // The editor stays between the edges of the rows.
    let area = area(&mut app);
    let (at, width, view) = app.cx.read(|cx| {
        let area = area.read(cx);
        let editing = area.editing_row.as_ref().unwrap();
        let view = area.open.as_ref().unwrap().backlog.scroll.bounds();
        (editing.left, editing.width, view.size.width)
    });
    assert!(
        width < px(100.) && at + width <= view,
        "{at:?} {width} {view}"
    );
    press(&mut app, "secondary-a");
    // News puts a row above it, and the editor stays at its own.
    let editor_is_at_its_row = |app: &mut TestApp| {
        let area = crate::board::tests::area(app);
        let line = app.cx.read(|cx| {
            let area = area.read(cx);
            assert_eq!(area.editing_row.as_ref().unwrap().item, 3);
            area.open.as_ref().unwrap().backlog.line_of(3)
        });
        assert!(line.is_some());
        app.window(|window, _| {
            let row = window.find(("row", 3usize)).bounds();
            window.find("row-editor").bounds().center().y - row.center().y
        })
    };
    assert!(editor_is_at_its_row(&mut app).abs() < px(2.));
    let above = item(9, TO_DO, json!({"customfield_1": "0|000000"}));
    store(&mut app, |store| store.save_work_items(&[above]).unwrap());
    news(&mut app, changed(&[9]));
    assert!(editor_is_at_its_row(&mut app).abs() < px(2.));
    type_text(&mut app, "8");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Estimate: 8"));
    // The keys of the rows work right after it.
    let before = selected(&mut app);
    press(&mut app, "j");
    assert_ne!(selected(&mut app), before);
    press(&mut app, "escape");
    // The others too, and nothing around them moves.
    let around = row(&mut app, 4);
    let title = "Rather this";
    app.window(|window, cx| {
        let at = window.find(("row", 3usize)).bounds().center();
        window.pointer_move(at, None, cx);
    });
    click(&mut app, "edit-summary-3");
    press(&mut app, "secondary-a");
    type_text(&mut app, title);
    assert_eq!(row(&mut app, 4), around);
    press(&mut app, "enter");
    assert!(has_label(&mut app, "AB-3 Rather this"));
    for field in ["status", "assignee", "priority", "parent"] {
        app.window(|window, cx| {
            let at = window.find(("row", 4usize)).bounds().center();
            window.pointer_move(at, None, cx);
        });
        let count = app.window(|window, _| window.elements().len());
        click(&mut app, SharedString::from(format!("edit-{field}-4")));
        assert!(
            app.window(|window, _| window.elements().len()) > count,
            "{field}"
        );
        press(&mut app, "escape");
        assert_eq!(row(&mut app, 4), around, "{field}");
    }
    // The panel stayed closed.
    assert!(!is_on_screen(&mut app, "panel"));
}

#[gpui_kit::test]
fn create_here(cx: &mut TestAppContext) {
    let mut app = open(cx);
    can_create(&mut app);
    click_label(&mut app, "Create a work item in Sprint 6");
    type_text(&mut app, "Paint the shed");
    press(&mut app, "enter");
    let id = new_ones(&mut app)[0].0;
    assert_eq!(
        rows(&mut app),
        format!("Sprint 5: 1 2 | Sprint 6: {id} | Backlog: 3 4 5 6")
    );
    press(&mut app, "escape");
    // Between two rows.
    app.window(|window, cx| {
        let above = window.find(("row", 4usize)).bounds();
        window.pointer_move(point(above.center().x, above.top() + px(1.)), None, cx);
    });
    app.wait(std::time::Duration::from_millis(400));
    click_label(&mut app, "Create a work item here");
    type_text(&mut app, "Sand the door");
    press(&mut app, "enter");
    let second = new_ones(&mut app)[1].0;
    let now = format!("Sprint 5: 1 2 | Sprint 6: {id} | Backlog: 3 {second} 4 5 6");
    assert_eq!(rows(&mut app), now);
}

#[gpui_kit::test]
fn full_screen_and_filter_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("full-screen");
    assert!(!is_on_screen(&mut app, "search") && is_on_screen(&mut app, ("row", 1usize)));
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "search"));
    press(&mut app, "shift-f");
    assert!(is_on_screen(&mut app, "filter-panel"));
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 1 2 | Sprint 6: | Backlog: 3 4 5 6"
    );
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "filter-panel"));
}

#[gpui_kit::test]
fn sums_of_nothing(_: &mut TestAppContext) {
    let nothing: f64 = std::iter::empty::<f64>().sum();
    assert_eq!(list::amount(nothing, POINTS), "0 points");
    assert_eq!(list::amount(0.1 + 0.2, POINTS), "0.3 points");
    assert_eq!(list::amount(1149.5, POINTS), "1,149.5 points");
}

#[gpui_kit::test]
fn escape_while_moving_the_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let before = rows(&mut app);
    let line = app.window(|window, _| window.find(("boundary", 2usize)).bounds().center());
    app.window(|window, cx| {
        window.pointer_move(line, None, cx);
        window.pointer_down(line, MouseButton::Left, cx);
        window.pointer_move(line + point(px(0.), px(4.)), Some(MouseButton::Left), cx);
    });
    app.settle();
    let to = near(&mut app, 4, 6.);
    hold_at(&mut app, to);
    let is_moving = |app: &mut TestApp| {
        let area = area(app);
        app.cx.read(|cx| area.read(cx).boundary.is_some())
    };
    assert!(is_moving(&mut app));
    press(&mut app, "escape");
    release(&mut app, to + point(px(0.), px(3.)));
    assert!(!is_moving(&mut app));
    assert_eq!(rows(&mut app), before);
    // Back where it was, nothing waits for it.
    click(&mut app, ("boundary", 2usize));
    press(&mut app, "down");
    press(&mut app, "up");
    assert!(!is_moving(&mut app));
    // Something else to do ends it too, with another key or a click.
    for with_key in [true, false] {
        click(&mut app, ("boundary", 2usize));
        press(&mut app, "down");
        assert!(is_moving(&mut app));
        match with_key {
            true => press(&mut app, "tab"),
            false => app.click("search-board"),
        }
        assert!(!is_moving(&mut app), "{with_key}");
    }
    assert_eq!(rows(&mut app), before);
}

#[gpui_kit::test]
fn the_name_on_top(cx: &mut TestAppContext) {
    let items = (10..200).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let area = area(&mut app);
    app.cx.read(|cx| {
        let shown = &area.read(cx).open.as_ref().unwrap().backlog;
        assert_eq!(shown.stuck(), None);
        shown.scroll_to(3000.);
        let on = |y: f32| shown.aim_in_view(y).unwrap();
        assert_eq!((on(10.).list, on(10.).spot), (ListKind::Backlog, Spot::Top));
        assert!(matches!(on(100.).spot, Spot::Before(_) | Spot::After(_)));
    });
    // The keys keep the last row that goes along in view.
    app.cx
        .read(|cx| area.read(cx).open.as_ref().unwrap().backlog.scroll_to(0.));
    app.window(|_, _| {});
    click(&mut app, ("boundary", 2usize));
    for _ in 0..40 {
        press(&mut app, "down");
    }
    assert!(is_on_screen(&mut app, ("row", 49usize)));
    press(&mut app, "enter");
    assert!(rows(&mut app).contains("Sprint 6: 10 11 12"));
    assert!(rows(&mut app).contains("48 49 | Backlog: 50"));
}

#[gpui_kit::test]
fn drop_on_the_name_on_top(cx: &mut TestAppContext) {
    let items = (10..200).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let area = area(&mut app);
    app.cx
        .read(|cx| area.read(cx).open.as_ref().unwrap().backlog.scroll_to(600.));
    let id = (10..200)
        .rev()
        .find(|id| is_on_screen(&mut app, ("row", *id as usize)));
    let id = id.unwrap() - 2;
    pick(&mut app, id);
    let to = app.window(|window, _| window.find(("stuck", 2usize)).bounds().center());
    release(&mut app, to);
    assert!(rows(&mut app).contains(&format!("Backlog: {id} 10 11")));
}

#[gpui_kit::test]
fn scrolls_at_the_edge(cx: &mut TestAppContext) {
    let items = (10..200).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, scrum(), items.collect());
    let area = area(&mut app);
    let scrolled = |app: &mut TestApp| {
        app.cx
            .read(|cx| area.read(cx).open.as_ref().unwrap().backlog.scrolled())
    };
    pick(&mut app, 10);
    let bottom = app.window(|window, _| {
        let page = window.find("backlog").bounds();
        point(page.center().x, page.bottom() - px(4.))
    });
    hold_at(&mut app, bottom);
    for _ in 0..5 {
        app.peek(|_, _| {});
        app.window(|_, _| {});
    }
    assert!(scrolled(&mut app) > 0.);
    press(&mut app, "escape");
}

#[gpui_kit::test]
fn ends_of_several_lists(cx: &mut TestAppContext) {
    let mut app = open(cx);
    select(&mut app, &[2, 5]);
    let area = area(&mut app);
    app.cx
        .update(|cx| area.update(cx, |area, cx| area.rank_selected(End::Top, cx)));
    app.settle();
    assert_eq!(
        rows(&mut app),
        "Sprint 5: 2 1 | Sprint 6: | Backlog: 5 3 4 6"
    );
}

#[gpui_kit::test]
fn menu_takes_folded_sub_tasks(cx: &mut TestAppContext) {
    let items = vec![
        item(1, 9, json!({})),
        subtask(2, 1, 9),
        item(3, 9, json!({})),
        subtask(4, 3, 9),
    ];
    let mut app = open_with(cx, kanban(), items);
    for id in [1, 2, 4] {
        know(&mut app, id, &[TO_DO]);
    }
    know(&mut app, 3, &[DONE]);
    let area = area(&mut app);
    app.cx.update(|cx| {
        area.update(cx, |area, cx| {
            area.move_items(&[1, 3], ListKind::Column, Spot::Top, cx)
        });
    });
    app.settle();
    let statuses = store(&mut app, |store| {
        ["AB-1", "AB-2", "AB-3", "AB-4"].map(|key| {
            let item = store.work_item(key).unwrap().unwrap();
            item.fields["status"]["id"].as_str().unwrap().to_string()
        })
    });
    // The parent of 4 can't go, so 4 stays with it.
    assert_eq!(statuses, ["0", "0", "9", "9"]);
    assert!(said(&mut app, "AB-3") && !said(&mut app, "AB-4 can't"));
}

/// Has this person create stories in the space of these work items.
fn can_create(app: &mut TestApp) {
    store(app, |store| {
        store
            .replace_references(RefKind::Space, &[space("1", "AB", "Alpha")])
            .unwrap();
        know_forms(store, "1", story(), &may_create());
    });
    news(app, jirst_core::sync::SyncEvent::ReferencesChanged);
}

#[gpui_kit::test]
fn create_with_the_dialog(cx: &mut TestAppContext) {
    let mut app = open(cx);
    can_create(&mut app);
    // Without a chosen row it comes at the top of the backlog.
    let top = make(&mut app, "Paint the shed");
    let backlog = format!("Backlog: {top} 3 4 5 6");
    assert_eq!(
        rows(&mut app),
        format!("Sprint 5: 1 2 | Sprint 6: | {backlog}")
    );
    // Below the chosen one, also in a sprint and as the last of its list.
    select(&mut app, &[1]);
    let second = make(&mut app, "Sand the door");
    let sprint = format!("Sprint 5: 1 {second} 2");
    assert_eq!(rows(&mut app), format!("{sprint} | Sprint 6: | {backlog}"));
    select(&mut app, &[6]);
    app.click("create");
    type_text(&mut app, "Oil the gate");
    press(&mut app, "secondary-enter");
    let last = new_ones(&mut app).last().unwrap().0;
    assert_eq!(
        rows(&mut app),
        format!("{sprint} | Sprint 6: | {backlog} {last}")
    );
    // On the board it has no place.
    go(&mut app, Screen::Board("10".into()));
    let on_board = make(&mut app, "Fix the lock");
    let edits = edits(&mut app);
    let of_it = edits.iter().filter(|it| it.item == on_board).count();
    assert_eq!(of_it, 1, "only that it is new");
}

#[gpui_kit::test]
fn create_another_goes_below(cx: &mut TestAppContext) {
    let mut app = open(cx);
    can_create(&mut app);
    select(&mut app, &[3]);
    press(&mut app, "c");
    app.click("another");
    app.click("edit-summary");
    for summary in ["One", "Two", "Three"] {
        type_text(&mut app, summary);
        press(&mut app, "secondary-enter");
    }
    let new: Vec<u64> = new_ones(&mut app).iter().map(|it| it.0).collect();
    let [one, two, three] = new[..] else {
        panic!("three new ones")
    };
    let backlog = format!("Backlog: 3 {one} {two} {three} 4 5 6");
    assert_eq!(
        rows(&mut app),
        format!("Sprint 5: 1 2 | Sprint 6: | {backlog}")
    );
    // One that a filter hides says so.
    press(&mut app, "escape");
    change_view(&mut app, |view| view.filters.text = "item 4".into());
    make(&mut app, "Four");
    assert!(said(&mut app, "Your filters on this board hide it"));
}

#[gpui_kit::test]
fn create_another_after_a_discard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    can_create(&mut app);
    select(&mut app, &[3]);
    press(&mut app, "c");
    app.click("another");
    app.click("edit-summary");
    type_text(&mut app, "One");
    press(&mut app, "secondary-enter");
    let one = new_ones(&mut app)[0].0;
    let first = edits(&mut app).remove(0).id;
    store(&mut app, |store| store.discard_edit(first).unwrap());
    let shell = app.shell();
    app.cx
        .update(|cx| shell.update(cx, |shell, cx| shell.edited(one, None, cx)));
    app.settle();
    type_text(&mut app, "Two");
    press(&mut app, "secondary-enter");
    let left = new_ones(&mut app);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1.fields["summary"], "Two");
}

#[gpui_kit::test]
fn dialog_from_the_backlog_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx);
    can_create(&mut app);
    press(&mut app, "c");
    type_text(&mut app, "Paint the shed");
    press(&mut app, "escape");
    go(&mut app, Screen::Board("10".into()));
    press(&mut app, "c");
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app).len(), 1);
    assert!(said(&mut app, "Paint the shed"));
    assert!(!said(&mut app, "It isn't on this page"));
    // An epic has no row, and no filter is to blame for that.
    go(&mut app, Screen::Backlog("10".into()));
    press(&mut app, "c");
    choose_in(&mut app, "Work type, required: Story", "Epic");
    app.click("edit-summary");
    type_text(&mut app, "Garden");
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app).len(), 2);
    assert!(!said(&mut app, "leaves it out"));
}

#[gpui_kit::test]
fn another_space_has_no_place_here(cx: &mut TestAppContext) {
    let mut app = open(cx);
    store(&mut app, |store| {
        let spaces = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &spaces).unwrap();
        for id in ["1", "2"] {
            let mut form = story();
            form.push(field(SPRINT, "Sprint", false, FieldKind::Sprint));
            know_forms(store, id, form, &may_create());
        }
    });
    news(&mut app, jirst_core::sync::SyncEvent::ReferencesChanged);
    select(&mut app, &[1]);
    press(&mut app, "c");
    choose_in(&mut app, "Space, required: Alpha", "Beta");
    app.click("edit-summary");
    type_text(&mut app, "Paint the shed");
    press(&mut app, "secondary-enter");
    let (id, new) = new_ones(&mut app).pop().unwrap();
    assert_eq!(new.space["id"], "2");
    assert_eq!(new.fields.get(SPRINT), None);
    let edits = edits(&mut app);
    let of_it = edits.iter().filter(|it| it.item == id).count();
    assert_eq!(of_it, 1, "no sprint and no place");
}

#[gpui_kit::test]
fn create_with_the_dialog_on_kanban(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({})),
        item(2, 9, json!({"parent": {"id": "1", "key": "AB-1"}})),
        item(3, 9, json!({})),
    ];
    let mut app = open_with(cx, kanban(), items);
    can_create(&mut app);
    assert_eq!(rows(&mut app), "To do: 1 | Backlog: 2 3");
    select(&mut app, &[1]);
    let new = make(&mut app, "Paint the shed");
    assert_eq!(rows(&mut app), format!("To do: 1 {new} | Backlog: 2 3"));
}

#[gpui_kit::test]
fn kanban_form(cx: &mut TestAppContext) {
    let mut app = open_with(cx, kanban(), vec![item(1, 9, json!({}))]);
    let to = json!({"id": "0", "name": "x", "statusCategory": {"key": "new"}});
    let with_form = Transition {
        id: "7".into(),
        name: "Finish".into(),
        to: StatusRef::of(&to).unwrap(),
        has_form: true,
        looped: false,
    };
    store(&mut app, |store| {
        store.save_transitions(1, "9", &[with_form]).unwrap()
    });
    let form = std::sync::Mutex::new(Some(Vec::new()));
    let fake = Fake {
        form,
        ..Fake::default()
    };
    jira(&mut app, fake);
    pick(&mut app, 1);
    let to = app.window(|window, _| window.find(("nothing", 0usize)).bounds().center());
    release(&mut app, to);
    app.click("send-form");
    assert_eq!(rows(&mut app), "To do: 1 | Backlog:");
}

#[gpui_kit::test]
fn create_with_filters(cx: &mut TestAppContext) {
    let epic = item(7, TO_DO, json!({"issuetype": {"id": "10", "name": "Epic"}}));
    // Something has to match the filters, or there is no list to make one in.
    let versions = json!([{"id": "70", "name": "2.0"}, {"id": "71", "name": "2.0"}]);
    let child = json!({"parent": {"id": "7", "key": "AB-7"}, "fixVersions": versions});
    let child = item(1, TO_DO, child);
    let mut app = open_with(cx, scrum(), vec![epic, child]);
    store(&mut app, |store| {
        store
            .replace_references(RefKind::Space, &[space("1", "AB", "Alpha")])
            .unwrap();
        let mut form = story();
        let versions = FieldKind::Versions(Vec::new());
        form.push(field("fixVersions", "Version", false, versions));
        know_forms(store, "1", form, &may_create());
        let version = |id: &str, space: u64| Reference {
            kind: RefKind::Version,
            id: id.into(),
            name: "2.0".into(),
            json: json!({"id": id, "name": "2.0", "projectId": space}),
        };
        let all = [version("70", 1), version("71", 2)];
        store.replace_references(RefKind::Version, &all).unwrap();
    });
    news(&mut app, jirst_core::sync::SyncEvent::ReferencesChanged);
    let mut make = |version: &str| {
        let on =
            json!([{"field": "fixVersions", "test": {"Any": [{"ids": [version], "name": "2.0"}]}}]);
        let on: Vec<jirst_core::query::FieldFilter> = serde_json::from_value(on).unwrap();
        change_view(&mut app, |view| {
            view.filters.parents = vec![Some("7".into())];
            view.filters.more = on;
        });
        click_label(&mut app, "Create a work item in Backlog");
        type_text(&mut app, "Paint the shed");
        press(&mut app, "enter");
        press(&mut app, "escape");
        new_ones(&mut app).pop().unwrap().1.fields
    };
    let fields = make("70");
    assert_eq!(fields["parent"]["id"], "7");
    assert_eq!(fields["fixVersions"][0]["id"], "70");
    // A version of another space isn't for this one.
    assert_eq!(make("71").get("fixVersions"), None);
}

#[gpui_kit::test]
fn name_of_a_list(cx: &mut TestAppContext) {
    let elsewhere = json!({SPRINT: within(5), "project": {"id": "2", "key": "CD", "name": "Beta"}});
    let mut other = item(2, TO_DO, elsewhere);
    (other.key, other.space_key) = ("CD-2".into(), "CD".into());
    let mut on_board = scrum();
    on_board.filter = Some("labels = web".into());
    let here = json!({SPRINT: within(5), "labels": ["web"]});
    let items = vec![item(1, TO_DO, here), other];
    let mut app = open_with(cx, on_board, items);
    store(&mut app, |store| {
        let both = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &both).unwrap();
        let labels = Reference {
            kind: RefKind::Field,
            id: "labels".into(),
            name: "Labels".into(),
            json: json!({"id": "labels", "name": "Labels", "clauseNames": ["labels"], "schema": {"system": "labels"}}),
        };
        store.save_references(&[labels]).unwrap();
    });
    news(&mut app, jirst_core::sync::SyncEvent::ReferencesChanged);
    let area = area(&mut app);
    app.cx.read(|cx| {
        let area = area.read(cx);
        let open = area.open.as_ref().unwrap();
        assert_eq!(area.page().unwrap().lists[0].elsewhere, 1);
        let sprint = open.sprint(ListKind::Sprint(5)).unwrap();
        assert_eq!(goal(sprint).unwrap(), "Ship the quotes");
        assert!(list::dates(sprint).unwrap().contains("Jan 2026"));
    });
}

#[gpui_kit::test]
fn standup_stays_on_the_board(cx: &mut TestAppContext) {
    let kim = json!({"assignee": {"accountId": "kim", "displayName": "Kim"}});
    let mut fields = kim;
    fields[SPRINT] = within(5);
    let mut app = open_with(
        cx,
        scrum(),
        vec![item(1, TO_DO, fields), item(2, TO_DO, json!({}))],
    );
    app.click("tab-board");
    app.click("more-actions");
    click_label(&mut app, "Start stand-up");
    click_label(&mut app, "Next person");
    let area = area(&mut app);
    let filters = |app: &mut TestApp| {
        app.cx
            .read(|cx| area.read(cx).open.as_ref().unwrap().view.filters.clone())
    };
    let talking = filters(&mut app);
    assert!(!talking.assignees.is_empty());
    app.click("tab-backlog");
    assert!(filters(&mut app).assignees.is_empty());
    change_view(&mut app, |view| view.filters.text = "item".into());
    app.click("tab-board");
    assert_eq!(filters(&mut app).assignees, talking.assignees);
    // What changed on the backlog is there after the stand-up.
    app.click("end-standup");
    assert_eq!(filters(&mut app).text, "item");
}

#[gpui_kit::test]
fn form_of_a_parent(cx: &mut TestAppContext) {
    let items = vec![item(1, 9, json!({})), subtask(2, 1, 9)];
    let mut app = open_with(cx, kanban(), items);
    let to = json!({"id": "0", "name": "x", "statusCategory": {"key": "new"}});
    let with_form = Transition {
        id: "7".into(),
        name: "Finish".into(),
        to: StatusRef::of(&to).unwrap(),
        has_form: true,
        looped: false,
    };
    store(&mut app, |store| {
        store.save_transitions(1, "9", &[with_form]).unwrap();
    });
    know(&mut app, 2, &[TO_DO]);
    let form = std::sync::Mutex::new(Some(Vec::new()));
    let fake = Fake {
        form,
        ..Fake::default()
    };
    jira(&mut app, fake);
    let status = |app: &mut TestApp| {
        store(app, |store| {
            let item = store.work_item("AB-2").unwrap().unwrap();
            item.fields["status"]["id"].clone()
        })
    };
    for (button, is_there) in [("cancel", "9"), ("send-form", "0")] {
        app.wait(std::time::Duration::from_secs(1));
        pick(&mut app, 1);
        let to = app.window(|window, _| window.find(("nothing", 0usize)).bounds().center());
        release(&mut app, to);
        // The sub-task waits for its parent.
        assert_eq!(status(&mut app), json!("9"));
        app.click(button);
        assert_eq!(status(&mut app), json!(is_there), "{button}");
    }
    assert_eq!(rows(&mut app), "To do: 1 | Backlog:");
}

#[gpui_kit::test]
fn row_goes_while_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shell = app.shell();
    app.cx.update(|cx| {
        let panel = shell.read(cx).panel().clone();
        let about = FormOf::of(&item(3, TO_DO, json!({}))).unwrap();
        let form = vec![field("summary", "Summary", true, FieldKind::Text)];
        panel.update(cx, |panel, _| panel.know_form(about, form));
    });
    let at = near(&mut app, 3, 0.);
    app.window(|window, cx| window.pointer_move(at, None, cx));
    click(&mut app, "edit-summary-3");
    change_view(&mut app, |view| view.filters.text = "item 4".into());
    assert_eq!(rows(&mut app), "Sprint 5: | Sprint 6: | Backlog: 4");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Rather this");
    assert!(is_on_screen(&mut app, "row-editor"));
    press(&mut app, "enter");
    let summary = store(&mut app, |store| {
        store.work_item("AB-3").unwrap().unwrap().fields["summary"].clone()
    });
    assert_eq!(summary, json!("Rather this"));
}
