use std::{cell::RefCell, rc::Rc, time::Duration};

use chrono::{NaiveDate, TimeDelta, Utc};
use gpui_kit::{
    Entity, ListOffset, Role, ScrollDelta, TestAppContext, point, px, size,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    board::{Answer, Backlog, BoardKind, BoardSettings, Column, LimitCounts, Sprint},
    model::{RefKind, Reference, WorkItem},
    store::Store,
    sync::{OpenBoard, SyncEvent},
};
use serde_json::{Value, json};

use super::*;
use crate::testing::{TestApp, board, space};

const TO_DO: usize = 0;
const DOING: usize = 1;
const DONE: usize = 2;

const RANK: &str = "customfield_1";

/// A made-up work item, ranked by its id. `fields` adds to it or replaces.
fn item(id: u64, status: usize, fields: Value) -> WorkItem {
    let mut all = json!({
        "summary": format!("Work item {id}"),
        "status": {"id": status.to_string(), "name": "x"},
        "issuetype": {"id": "11", "name": "Story"},
        "priority": {"id": "2", "name": "Hoog"},
        "project": {"id": "1", "key": "AB", "name": "Alpha"},
        "updated": Utc::now().to_rfc3339(),
        RANK: format!("0|{id:06}"),
    });
    for (field, value) in fields.as_object().unwrap() {
        all[field] = value.clone();
    }
    WorkItem {
        id,
        key: format!("AB-{id}"),
        space_key: "AB".into(),
        updated: Utc::now(),
        fields: all,
    }
}

fn subtask(id: u64, parent: u64, status: usize) -> WorkItem {
    let parent = json!({"id": parent.to_string(), "key": format!("AB-{parent}")});
    let kind = json!({"id": "13", "name": "Sub-task"});
    item(id, status, json!({"parent": parent, "issuetype": kind}))
}

/// A kanban board without a backlog, with the columns To do, In progress and Done.
fn settings(id: &str) -> BoardSettings {
    let column = |name: &str, status: usize| Column {
        name: name.into(),
        statuses: vec![status.to_string()],
        min: None,
        max: None,
    };
    BoardSettings {
        id: id.into(),
        kind: BoardKind::Kanban,
        filter: Some("ORDER BY Rank".into()),
        sub_filter: None,
        columns: vec![
            column("To do", TO_DO),
            column("In progress", DOING),
            column("Done", DONE),
        ],
        limits: LimitCounts::None,
        custom_filters: vec![],
        active_sprints: vec![],
        backlog: Backlog::Statuses(vec![]),
        rank_field: RANK.into(),
    }
}

fn lists(store: &mut Store) {
    let rank = "com.pyxis.greenhopper.jira:gh-lexo-rank";
    let field = |id: &str, name: &str, custom: &str| json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}});
    let status = |id: usize, category: &str| json!({"id": id.to_string(), "name": "x", "statusCategory": {"key": category}});
    let kind = |id: &str, name: &str, level: i64| json!({"id": id, "name": name, "subtask": level < 0, "hierarchyLevel": level});
    let icon = |id: &str, icon: &str| json!({"id": id, "name": "x", "iconUrl": icon});
    for (kind, all) in [
        (
            RefKind::Field,
            vec![
                field(RANK, "Rank", rank),
                field("assignee", "assignee", ""),
                field("fixVersions", "fixVersion", ""),
                field("status", "status", ""),
            ],
        ),
        (
            RefKind::Status,
            vec![
                status(TO_DO, "new"),
                status(DOING, "indeterminate"),
                status(DONE, "done"),
            ],
        ),
        (
            RefKind::WorkType,
            vec![
                kind("10", "Epic", 1),
                kind("11", "Story", 0),
                kind("13", "Sub-task", -1),
            ],
        ),
        (
            RefKind::Priority,
            vec![icon("1", "/highest.svg"), icon("2", "/high.svg")],
        ),
    ] {
        let all = all.into_iter().map(|json| Reference {
            kind,
            id: json["id"].as_str().unwrap().into(),
            name: json["name"].as_str().unwrap().into(),
            json,
        });
        store
            .replace_references(kind, &all.collect::<Vec<_>>())
            .unwrap();
    }
}

fn version(released: bool) -> Reference {
    Reference {
        kind: RefKind::Version,
        id: "70".into(),
        name: "2.0".into(),
        json: json!({"id": "70", "name": "2.0", "projectId": 1, "released": released}),
    }
}

fn boards() -> Vec<Reference> {
    vec![
        space("1", "AB", "Alpha"),
        board("10", "Alpha board", Some(1), "software"),
        board("20", "Beta board", Some(1), "software"),
    ]
}

/// Board 10 with these settings and work items is open, and the first copy is complete.
fn start<'a>(
    cx: &'a mut TestAppContext,
    settings: BoardSettings,
    items: Vec<WorkItem>,
) -> TestApp<'a> {
    let mut app = TestApp::with_copy(cx, boards(), |store| {
        lists(store);
        store.save_work_items(&items).unwrap();
        store.save_board(&settings, &[]).unwrap();
        store.set_setting("app.recent_boards", r#"["10"]"#).unwrap();
    });
    app.settle();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app
}

fn area(app: &mut TestApp) -> Entity<BoardArea> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).board_area().clone())
}

/// Changes the local copy, as sync would.
fn store<R>(app: &mut TestApp, act: impl FnOnce(&mut Store) -> R) -> R {
    let area = area(app);
    let copy = app.cx.read(|cx| area.read(cx).copy.store.clone());
    act(copy.borrow_mut().as_mut().unwrap())
}

/// Sends news from sync, and waits until the board has rested.
fn news(app: &mut TestApp, event: SyncEvent) {
    app.sync_says(event);
    app.wait(REST);
}

fn changed(ids: &[u64]) -> SyncEvent {
    SyncEvent::WorkItemsChanged {
        keys: ids.iter().map(|id| format!("AB-{id}")).collect(),
    }
}

/// The keys of the cards per column.
fn cards(app: &mut TestApp) -> Vec<Vec<u64>> {
    let area = area(app);
    app.cx.read(|cx| {
        let columns = &area.read(cx).open.as_ref().unwrap().columns;
        let ids = columns
            .iter()
            .map(|it| it.cards.iter().map(|it| it.id).collect());
        ids.collect()
    })
}

/// The cards that were drawn.
fn drawn(app: &mut TestApp) -> Vec<ElementSnapshot> {
    app.window(|window, _| {
        let is_card = |it: &ElementSnapshot| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("card-"))
        };
        window.elements().into_iter().filter(is_card).collect()
    })
}

fn nothing(app: &mut TestApp) -> Option<(String, String)> {
    let area = area(app);
    app.cx.read(|cx| {
        let nothing = area.read(cx).nothing();
        nothing.map(|it| (it.title.to_string(), it.text))
    })
}

fn notes(app: &mut TestApp) -> Vec<NoteLine> {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).notes(Utc::now()))
}

/// The text and tooltip of the only note.
fn note(app: &mut TestApp) -> (String, String) {
    let mut notes = notes(app);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes.remove(0);
    // And it is on the screen.
    app.window(|window, _| window.find_by_label(&note.text));
    (note.text, note.detail)
}

/// What sync is told from now on.
fn watch(app: &mut TestApp) -> Rc<RefCell<Vec<Option<OpenBoard>>>> {
    let told = Rc::new(RefCell::new(Vec::new()));
    let (area, to_tell) = (area(app), told.clone());
    app.cx.update(|cx| {
        let telling = move |_, event: &BoardEvent, _: &mut gpui_kit::App| {
            if let BoardEvent::Watch(board) = event {
                to_tell.borrow_mut().push(board.clone());
            }
        };
        cx.subscribe(&area, telling).detach();
    });
    told
}

fn scroll_top(app: &mut TestApp, column: usize) -> (usize, f32) {
    let area = area(app);
    app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        let top = open.columns[column].list.logical_scroll_top();
        (top.item_ix, top.offset_in_item.into())
    })
}

fn scroll_to(app: &mut TestApp, column: usize, item_ix: usize, offset: f32) {
    let area = area(app);
    app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        open.columns[column].list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(offset),
        });
    });
    app.window(|_, _| {});
}

#[gpui_kit::test]
fn shows_the_last_board_at_start(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({})), item(2, DONE, json!({}))];
    let mut app = start(cx, settings("10"), items);
    app.restart();
    assert_eq!(cards(&mut app), [vec![1], vec![], vec![2]]);
    assert_eq!(drawn(&mut app).len(), 2);
    app.window(|window, _| {
        assert!(window.find("card-AB-1").visible());
        assert_eq!(window.find("card-AB-1").label(), Some("AB-1 Work item 1"));
    });
}

#[gpui_kit::test]
fn a_change_moves_the_card(cx: &mut TestAppContext) {
    let mut items: Vec<_> = (1..=40).map(|id| item(id, TO_DO, json!({}))).collect();
    items.extend((41..=80).map(|id| item(id, DOING, json!({}))));
    let mut app = start(cx, settings("10"), items);
    drawn(&mut app);
    scroll_to(&mut app, TO_DO, 10, 7.);
    scroll_to(&mut app, DOING, 12, 9.);

    // The third card moves. Both columns keep showing the same cards at the same place.
    let mut moved = item(3, DOING, json!({}));
    moved.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, changed(&[3]));
    let all = cards(&mut app);
    assert_eq!((all[TO_DO].len(), all[DOING].len()), (39, 41));
    assert_eq!(all[DOING][0], 3);
    assert_eq!(scroll_top(&mut app, TO_DO), (9, 7.));
    assert_eq!(all[TO_DO][9], 11);
    assert_eq!(scroll_top(&mut app, DOING), (13, 9.));
    assert_eq!(all[DOING][13], 53);

    // The card at the top itself goes, and the ones below it don't move.
    let top = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().top())
    };
    let before = top(&mut app, "card-AB-12");
    let mut moved = item(11, DONE, json!({}));
    moved.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, changed(&[11]));
    assert_eq!(cards(&mut app)[TO_DO][9], 12);
    assert_eq!(top(&mut app, "card-AB-12"), before);

    // Someone ranks the card at the top last, and then first. The view doesn't go with it.
    for rank in ["0|999999", "0|000000"] {
        let first = cards(&mut app)[TO_DO][20];
        scroll_to(&mut app, TO_DO, 19, 5.);
        let id = cards(&mut app)[TO_DO][19];
        let before = top(&mut app, format!("card-AB-{first}").leak());
        let mut ranked = item(id, TO_DO, json!({RANK: rank}));
        ranked.updated += TimeDelta::seconds(9);
        store(&mut app, |store| store.save_work_items(&[ranked]).unwrap());
        news(&mut app, changed(&[id]));
        assert_ne!(cards(&mut app)[TO_DO][19], id);
        let after = top(&mut app, format!("card-AB-{first}").leak());
        assert_eq!(after, before, "{rank}");
    }

    // Two changes without a frame in between, as in a minimized window. The second takes the card
    // at the top.
    scroll_to(&mut app, TO_DO, 19, 5.);
    let next = cards(&mut app)[TO_DO][20];
    let before = top(&mut app, format!("card-AB-{next}").leak());
    let area = area(&mut app);
    area.update(app.cx, |area, cx| {
        let column = &mut area.open.as_mut().unwrap().columns[TO_DO];
        let mut cards = column.cards.clone();
        cards.remove(0);
        column.show(cards.clone());
        cards.remove(18);
        column.show(cards);
        cx.notify();
    });
    app.settle();
    assert_eq!(top(&mut app, format!("card-AB-{next}").leak()), before);

    // Someone who scrolled back to the top sees a new first card.
    scroll_to(&mut app, TO_DO, 0, 0.);
    let mut new = item(81, TO_DO, json!({RANK: "0|00000"}));
    new.updated += TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[new]).unwrap());
    news(&mut app, changed(&[81]));
    assert_eq!(cards(&mut app)[TO_DO][0], 81);
    assert_eq!(scroll_top(&mut app, TO_DO), (0, 0.));
}

#[gpui_kit::test]
fn first_time_offline(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![]);
    let told = watch(&mut app);
    app.click("board-spaces-20");
    // Sync has to know at once, because without settings there is nothing to work out.
    let first = OpenBoard {
        id: "20".into(),
        asks: vec![],
        spaces: vec![],
    };
    assert!(*told.borrow() == [Some(first.clone())]);
    let title = |app: &mut TestApp| nothing(app).unwrap().0;
    assert_eq!(title(&mut app), "Getting this board from Jira");

    // Offline wins, also after sync said that this board failed.
    let failed = SyncEvent::BoardFailed {
        id: "20".into(),
        reason: "Jira can't be reached".into(),
    };
    app.sync_says(failed);
    app.sync_says(SyncEvent::Offline);
    let (title, text) = nothing(&mut app).unwrap();
    assert_eq!(
        format!("{title}. {text}"),
        "Jirst hasn't opened this board before. It needs a connection once."
    );
    app.click("try-again");
    assert!(*told.borrow() == [Some(first.clone()), Some(first)]);

    // And then it works.
    store(&mut app, |store| {
        store.save_board(&settings("20"), &[]).unwrap()
    });
    news(&mut app, SyncEvent::BoardChanged { id: "20".into() });
    assert_eq!(nothing(&mut app).unwrap().0, "No work items on this board");
}

#[gpui_kit::test]
fn board_that_fails(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![]);
    app.click("board-spaces-20");
    app.sync_says(SyncEvent::BoardFailed {
        id: "20".into(),
        reason: "Jira refused this (403)".into(),
    });
    let expected = ("Jira can't open this board", "Jira refused this (403)");
    let expected = Some((expected.0.to_string(), expected.1.to_string()));
    assert_eq!(nothing(&mut app), expected);
    app.click("open-in-browser");
    let url = "https://example.atlassian.net/secure/RapidView.jspa?rapidView=20";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    app.click("try-again");
    assert_eq!(nothing(&mut app).unwrap().0, "Getting this board from Jira");
}

#[gpui_kit::test]
fn follows_a_release(cx: &mut TestAppContext) {
    let version_2 = json!({"fixVersions": [{"id": "70", "name": "2.0"}]});
    let items = vec![item(1, DONE, version_2), item(2, DONE, json!({}))];
    let mut on_board = settings("10");
    on_board.sub_filter = Some("fixVersion in unreleasedVersions() OR fixVersion is EMPTY".into());
    let mut app = start(cx, on_board, items);
    store(&mut app, |store| {
        store.save_references(&[version(false)]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(cards(&mut app)[DONE], [1, 2]);

    // The refresh of another board can find this too, and says it the same way.
    store(&mut app, |store| {
        store.save_references(&[version(true)]).unwrap()
    });
    news(&mut app, SyncEvent::BoardChanged { id: "20".into() });
    assert_eq!(cards(&mut app)[DONE], [1, 2]);
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(cards(&mut app)[DONE], [2]);
}

#[gpui_kit::test]
fn changes_while_loading(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let area = area(&mut app);
    // Read before the change, and it arrives after the news.
    let old = store(&mut app, |store| Index::load(store).unwrap());
    let mut moved = item(1, DOING, json!({}));
    moved.updated += TimeDelta::seconds(5);
    store(&mut app, |store| {
        store
            .save_work_items(&[item(2, TO_DO, json!({})), moved])
            .unwrap()
    });
    area.update(app.cx, |area, cx| {
        area.index = None;
        area.on_sync(&changed(&[1, 2]), cx);
        area.index_is_read(Ok(Some(old)), cx);
    });
    assert_eq!(cards(&mut app), [vec![2], vec![1], vec![]]);
}

#[gpui_kit::test]
fn unreadable_copy_keeps_saying_so(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let area = area(&mut app);
    area.update(app.cx, |area, cx| {
        area.index = None;
        area.index_is_read(Err(StoreError::Damaged), cx);
    });
    news(&mut app, changed(&[1]));
    app.wait(EVERY_MINUTE);
    assert_eq!(nothing(&mut app).unwrap().0, "Jirst can't read this board");
    app.click("try-again");
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    assert_eq!(nothing(&mut app), None);
}

#[gpui_kit::test]
fn during_the_first_copy(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.sync_says(SyncEvent::Progress { done: 1, total: 9 });
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    let expected = "Still copying work items. Some cards may be missing.";
    assert_eq!(note(&mut app).0, expected);
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    assert_eq!(notes(&mut app), []);

    // Without any cards yet, it doesn't say that there are none.
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    news(&mut app, changed(&[1]));
    app.sync_says(SyncEvent::Progress { done: 1, total: 9 });
    assert_eq!(nothing(&mut app).unwrap().0, "Still copying work items");
}

#[gpui_kit::test]
fn empty_boards_say_why(cx: &mut TestAppContext) {
    let title = |app: &mut TestApp| nothing(app).unwrap().0;
    let mut app = start(cx, settings("10"), vec![]);
    assert_eq!(title(&mut app), "No work items on this board");

    let mut change = |change: fn(&mut BoardSettings)| {
        let mut all = settings("10");
        change(&mut all);
        store(&mut app, |store| store.save_board(&all, &[]).unwrap());
        news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
        nothing(&mut app).unwrap().0
    };
    let sprint = change(|all| all.kind = BoardKind::Scrum);
    assert_eq!(sprint, "No active sprint");
    let own = change(|all| all.filter = Some("assignee in membersOf(\"x\")".into()));
    assert_eq!(own, "Waiting for Jira to answer this board's filter");
    app.sync_says(SyncEvent::Offline);
    assert_eq!(
        title(&mut app),
        "Jira has to answer this board's filter, and there is no connection"
    );
    app.sync_says(SyncEvent::SignInNeeded);
    let sign_in = "Sign in again to get the cards.";
    assert_eq!(nothing(&mut app).unwrap().1, sign_in);
    let refused = Answer::Refused {
        message: "The group 'x' doesn't exist.".into(),
    };
    store(&mut app, |store| {
        store
            .save_answers("10", &[(String::new(), refused)])
            .unwrap()
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    let (title, text) = nothing(&mut app).unwrap();
    assert_eq!(title, "Jira doesn't accept this board's filter");
    assert_eq!(text, "The group 'x' doesn't exist.");
}

#[gpui_kit::test]
fn notes_are_visible(cx: &mut TestAppContext) {
    let epic = |id| {
        item(
            id,
            TO_DO,
            json!({"issuetype": {"id": "10", "name": "Epic"}}),
        )
    };
    let items = vec![item(1, TO_DO, json!({})), epic(2), epic(3), epic(4)];
    let mut app = start(cx, settings("10"), items);
    let change = |app: &mut TestApp, change: &dyn Fn(&mut BoardSettings)| {
        let mut all = settings("10");
        change(&mut all);
        store(app, |store| store.save_board(&all, &[]).unwrap());
        news(app, SyncEvent::BoardChanged { id: "10".into() });
    };
    assert_eq!(notes(&mut app), []);

    change(&mut app, &|all| {
        all.sub_filter = Some("assignee in membersOf(\"x\")".into());
    });
    let query = "assignee in membersOf(\"x\")".to_string();
    let waiting = "Waiting for Jira to answer a filter".to_string();
    assert_eq!(note(&mut app), (waiting, query.clone()));

    let answer = |app: &mut TestApp, answer: Answer| {
        store(app, |store| {
            store
                .save_answers("10", &[(query.clone(), answer)])
                .unwrap()
        });
        news(app, SyncEvent::BoardChanged { id: "10".into() });
    };
    let at = Utc::now() - TimeDelta::minutes(5);
    answer(
        &mut app,
        Answer::Ids {
            ids: vec![1, 98, 99],
            at,
        },
    );
    let texts: Vec<_> = notes(&mut app)
        .into_iter()
        .map(|it| (it.text, it.detail))
        .collect();
    assert_eq!(texts[0].0, "Jira answered part of this board 5 min ago");
    assert!(texts[0].1.contains("membersOf"), "{texts:?}");

    let message = "The group 'x' doesn't exist.".to_string();
    let detail = format!("{query}\n{message}");
    answer(&mut app, Answer::Refused { message });
    assert_eq!(
        note(&mut app),
        ("Jira doesn't accept a filter".into(), detail)
    );

    // The answers of Jira to the board's own filter can name work items that aren't here yet.
    let ids = Answer::Ids {
        ids: vec![1, 96, 97, 98, 99],
        at: Utc::now(),
    };
    change(&mut app, &|all| all.filter = None);
    store(&mut app, |store| {
        store.save_answers("10", &[(String::new(), ids)]).unwrap()
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    let texts: Vec<_> = notes(&mut app).into_iter().map(|it| it.text).collect();
    assert!(
        texts.contains(&"4 work items aren't copied yet".into()),
        "{texts:?}"
    );

    change(&mut app, &|all| {
        all.kind = BoardKind::Team {
            sprints: false,
            backlog: true,
        };
        all.backlog = Backlog::Unknown;
    });
    assert_eq!(
        note(&mut app).0,
        "Jira doesn't share which cards are in the backlog, so they are all here"
    );

    // A backlog with a status in it, so epics are most likely in the panel next to it.
    change(&mut app, &|all| {
        all.backlog = Backlog::Statuses(vec!["9".into()]);
    });
    assert_eq!(note(&mut app).0, "3 epics aren't shown");
    app.click("show-epics");
    assert_eq!(notes(&mut app), []);
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3, 4]);

    app.sync_says(SyncEvent::BoardFailed {
        id: "10".into(),
        reason: "Jira refused this (500)".into(),
    });
    let old = "Jirst couldn't refresh this board. It may be out of date.";
    let expected = (old.to_string(), "Jira refused this (500)".to_string());
    assert_eq!(note(&mut app), expected);
    let told = watch(&mut app);
    app.click("try-again");
    assert_eq!(told.borrow().len(), 1);
    app.sync_says(SyncEvent::BoardFailed {
        id: "10".into(),
        reason: "Jira refused this (500)".into(),
    });
    assert_eq!(notes(&mut app).len(), 1);
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert_eq!(notes(&mut app), []);

    store(&mut app, |store| {
        jirst_core::sync::choose_spaces(store, &["AB".into()]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(note(&mut app).0, "Only the spaces you copied are here");
}

#[gpui_kit::test]
fn limits_are_not_only_colour(cx: &mut TestAppContext) {
    let items = (1..=5).map(|id| item(id, DOING, json!({}))).collect();
    let mut on_board = settings("10");
    on_board.limits = LimitCounts::All;
    on_board.columns[TO_DO].min = Some(2);
    on_board.columns[DOING].max = Some(4);
    let mut app = start(cx, on_board, items);
    app.window(|window, _| {
        let headings = window.find_all_by_role(Role::Heading);
        let labels: Vec<_> = headings.iter().filter_map(ElementSnapshot::label).collect();
        assert_eq!(
            labels,
            ["To do: 0, min 2", "In progress: 5, max 4", "Done: 0"]
        );
    });
}

#[gpui_kit::test]
fn hidden_done(cx: &mut TestAppContext) {
    let old = (Utc::now() - TimeDelta::days(20)).to_rfc3339();
    let mut items: Vec<_> = (1..=12)
        .map(|id| item(id, DONE, json!({"updated": old})))
        .collect();
    items.push(item(13, DONE, json!({})));
    let mut app = start(cx, settings("10"), items);
    assert_eq!(cards(&mut app)[DONE], [13]);
    app.window(|window, _| {
        let line = window.find_by_label("12 finished items hidden").bounds();
        let last = window.find(("column", DONE)).bounds();
        assert!(last.contains(&line.center()), "{last:?} {line:?}");
    });
    // Also when that column is collapsed.
    let toggle = |app: &mut TestApp| {
        app.window(|window, cx| window.within(("column", DONE)).click("collapse", cx));
        app.settle();
    };
    toggle(&mut app);
    assert_eq!(note(&mut app).0, "12 finished items hidden");
    toggle(&mut app);
    assert_eq!(notes(&mut app), []);
    app.click("show-finished");
    assert_eq!(cards(&mut app)[DONE].len(), 13);
    app.restart();
    assert_eq!(cards(&mut app)[DONE].len(), 13);
}

#[gpui_kit::test]
fn thousands_of_cards(cx: &mut TestAppContext) {
    let items = (1..=10_000).map(|id| item(id, id as usize % 3, json!({})));
    let mut app = start(cx, settings("10"), items.collect());
    assert_eq!(cards(&mut app).iter().map(Vec::len).sum::<usize>(), 10_000);
    let count = drawn(&mut app).len();
    assert!((12..=60).contains(&count), "{count}");
    // Far down, and it still draws a few.
    scroll_to(&mut app, TO_DO, 3000, 0.);
    let count = drawn(&mut app).len();
    assert!((12..=60).contains(&count), "{count}");
    let id = cards(&mut app)[TO_DO][3000];
    app.window(|window, _| assert!(window.find(format!("card-AB-{id}")).visible()));
}

#[gpui_kit::test]
fn switching_twice_fast(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let mut other = settings("20");
    other.columns.truncate(1);
    store(&mut app, |store| store.save_board(&other, &[]).unwrap());
    let told = watch(&mut app);
    let shell = app.shell();
    for id in ["20", "10", "20", "10"] {
        shell.update(app.cx, |shell, cx| shell.open_board(id, cx));
    }
    app.settle();
    let ids: Vec<_> = told
        .borrow()
        .iter()
        .flatten()
        .map(|it| it.id.clone())
        .collect();
    assert_eq!(ids, ["20", "10", "20", "10"]);
    news(&mut app, SyncEvent::BoardChanged { id: "20".into() });
    app.sync_says(SyncEvent::BoardFailed {
        id: "20".into(),
        reason: "Jira refused this (500)".into(),
    });
    assert_eq!(cards(&mut app), [vec![1], vec![], vec![]]);
    assert_eq!(notes(&mut app), []);
}

/// Sync deletes the answers to queries that it isn't told about.
#[gpui_kit::test]
fn sync_hears_what_a_board_asks(cx: &mut TestAppContext) {
    let query = "assignee in membersOf(\"x\")";
    let mut on_board = settings("10");
    on_board.sub_filter = Some(query.into());
    let mut app = start(cx, on_board, vec![item(1, TO_DO, json!({}))]);
    app.quit();
    app.start_without_settling();
    let told = watch(&mut app);
    // It was opened, and the index isn't there yet.
    assert!(told.borrow().is_empty());
    app.settle();
    let expected = OpenBoard {
        id: "10".into(),
        asks: vec![query.into()],
        spaces: vec!["1".into()],
    };
    assert!(*told.borrow() == [Some(expected)]);
    // The same asks aren't news.
    news(&mut app, changed(&[1]));
    assert_eq!(told.borrow().len(), 1);
    // The board was deleted.
    store(&mut app, |store| {
        store.replace_references(RefKind::Board, &[]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(told.borrow().last() == Some(&None));
}

#[gpui_kit::test]
fn changes_come_at_most_every_100_ms(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.wait(REST);
    let add = |app: &mut TestApp, id| {
        let new = item(id, TO_DO, json!({}));
        store(app, |store| store.save_work_items(&[new]).unwrap());
        app.sync_says(changed(&[id]));
        cards(app)[TO_DO].len()
    };
    assert_eq!(add(&mut app, 2), 2);
    assert_eq!(add(&mut app, 3), 2);
    assert_eq!(add(&mut app, 4), 2);
    app.wait(REST);
    assert_eq!(cards(&mut app)[TO_DO].len(), 4);
}

/// "Finished in the last 14 days" changes without any news.
#[gpui_kit::test]
fn follows_the_clock(cx: &mut TestAppContext) {
    let almost = Utc::now() - TimeDelta::days(14) + TimeDelta::milliseconds(1500);
    let items = vec![item(1, DONE, json!({"updated": almost.to_rfc3339()}))];
    let mut app = start(cx, settings("10"), items);
    assert_eq!(cards(&mut app)[DONE], [1]);
    std::thread::sleep(Duration::from_millis(1600));
    app.wait(EVERY_MINUTE);
    assert_eq!(cards(&mut app)[DONE], Vec::<u64>::new());
}

#[gpui_kit::test]
fn clicks_on_a_card(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({})),
        subtask(2, 1, DONE),
        subtask(3, 1, TO_DO),
        item(4, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    let selected = |app: &mut TestApp| {
        let area = area(app);
        app.cx
            .read(|cx| area.read(cx).open.as_ref().unwrap().selected)
    };
    let subtasks =
        |app: &mut TestApp| app.window(|window, _| window.try_find("subtask-AB-3").is_some());
    assert_eq!(cards(&mut app)[TO_DO], [1, 4]);
    app.window(|window, _| {
        assert!(
            window
                .try_find_by_label("Show sub-tasks: 1 of 2 done")
                .is_some()
        );
    });
    // The list opens in the card, and that doesn't open the card itself.
    assert!(!subtasks(&mut app));
    app.click("subtasks");
    assert!(subtasks(&mut app));
    assert_eq!(selected(&mut app), None);
    app.click("subtask-AB-3");
    assert_eq!(selected(&mut app), Some(3));
    let marked = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).selected() == Some(true))
    };
    assert!(marked(&mut app, "subtask-AB-3") && !marked(&mut app, "card-AB-1"));
    // Out of view, its parent shows it.
    app.click("subtasks");
    assert!(marked(&mut app, "card-AB-1"));
    app.click("subtasks");
    app.click("card-AB-4");
    assert_eq!(selected(&mut app), Some(4));
    app.window(|window, _| {
        assert_eq!(window.find("card-AB-4").selected(), Some(true));
        assert_eq!(window.find("card-AB-1").selected(), Some(false));
    });
    // The key goes to the browser, and leaves the selection alone.
    app.window(|window, cx| window.within("card-AB-1").click("key", cx));
    app.settle();
    let url = "https://example.atlassian.net/browse/AB-1";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    assert_eq!(selected(&mut app), Some(4));
    app.click("subtasks");
    assert!(!subtasks(&mut app));
}

#[gpui_kit::test]
fn columns_collapse_and_stay_that_way(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let width = |app: &mut TestApp| {
        app.window(|window, _| window.find(("column", TO_DO)).bounds().size.width)
    };
    let before = width(&mut app);
    assert!(before >= px(240.), "{before}");
    app.window(|window, cx| window.within(("column", TO_DO)).click("collapse", cx));
    app.settle();
    for _ in 0..2 {
        assert_eq!(width(&mut app), px(COLLAPSED));
        assert_eq!(drawn(&mut app).len(), 0);
        app.window(|window, _| assert!(window.try_find_by_label("To do: 1").is_some()));
        app.restart();
    }
    app.window(|window, cx| window.within(("column", TO_DO)).click("collapse", cx));
    app.settle();
    assert_eq!(width(&mut app), before);
    // Anywhere on a collapsed column works too.
    app.window(|window, cx| window.within(("column", TO_DO)).click("collapse", cx));
    app.settle();
    app.window(|window, cx| window.click(("column", TO_DO), cx));
    app.settle();
    assert_eq!(width(&mut app), before);
}

#[gpui_kit::test]
fn narrow_window_scrolls_sideways(cx: &mut TestAppContext) {
    let mut on_board = settings("10");
    for name in ["Review", "Ready", "Later"] {
        let mut column = on_board.columns[TO_DO].clone();
        (column.name, column.statuses) = (name.into(), vec![]);
        on_board.columns.push(column);
    }
    let items = (1..=30).map(|id| item(id, TO_DO, json!({}))).collect();
    let mut app = start(cx, on_board, items);
    let small = size(px(900.), px(600.));
    app.cx.simulate_window_resize(app.handle, small);
    let left = |app: &mut TestApp| {
        app.window(|window, _| {
            let column = window.find(("column", TO_DO)).bounds();
            assert!(column.size.width >= px(240.) && column.bottom() < px(600.));
            column.left()
        })
    };
    let before = left(&mut app);
    // The wheel turns the column, and only shift turns the board.
    let wheel = |app: &mut TestApp, x, y| {
        app.window(|window, cx| {
            let delta = ScrollDelta::Pixels(point(px(x), px(y)));
            window.scroll(("column", TO_DO), delta, cx);
        });
    };
    wheel(&mut app, 0., -300.);
    assert_eq!(left(&mut app), before);
    assert_ne!(scroll_top(&mut app, TO_DO), (0, 0.));
    wheel(&mut app, -120., 0.);
    assert_eq!(left(&mut app), before - px(120.));
}

#[gpui_kit::test]
fn sprint_above_the_board(cx: &mut TestAppContext) {
    let mut on_board = settings("10");
    on_board.kind = BoardKind::Scrum;
    on_board.active_sprints = vec![Sprint {
        id: 7,
        name: "Sprint 7".into(),
        goal: Some("Sell tickets\nat sea".into()),
        end: Some(Utc::now()),
    }];
    let mut app = start(cx, on_board, vec![]);
    app.window(|window, _| {
        assert!(window.find(("sprint", 7u64)).visible());
    });

    let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
    for (today, text) in [
        (10, "14 days left"),
        (23, "1 day left"),
        (24, "Ends today"),
        (25, "Should have ended yesterday"),
        (27, "Should have ended 3 days ago"),
    ] {
        assert_eq!(days_left(day(24), day(today)), text);
    }
}
