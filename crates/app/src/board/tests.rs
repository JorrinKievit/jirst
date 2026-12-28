mod face;
mod filters;
mod keys;
mod standup;

use std::{cell::RefCell, rc::Rc};

use chrono::{NaiveDate, TimeDelta, Utc};
use gpui_kit::{
    Entity, ListOffset, ListState, Pixels, Role, ScrollDelta, TestAppContext, point, px, size,
    test::{ElementSnapshot, TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    board::{
        Answer, Backlog, BoardKind, BoardSettings, CardColour, ColourBy, Column, CustomFilter,
        LimitCounts, NamedQuery, Sprint,
    },
    model::{RefKind, Reference, WorkItem},
    store::Store,
    sync::{OpenBoard, SyncEvent},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    testing::{TestApp, board, space},
    ui::card_colour,
};

pub(crate) const TO_DO: usize = 0;
pub(crate) const DOING: usize = 1;
pub(crate) const DONE: usize = 2;

const RANK: &str = "customfield_1";

/// A made-up work item, ranked by its id. `fields` adds to it or replaces.
pub(crate) fn item(id: u64, status: usize, fields: Value) -> WorkItem {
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

pub(crate) fn subtask(id: u64, parent: u64, status: usize) -> WorkItem {
    let parent = json!({"id": parent.to_string(), "key": format!("AB-{parent}")});
    let kind = json!({"id": "13", "name": "Sub-task"});
    item(id, status, json!({"parent": parent, "issuetype": kind}))
}

/// A kanban board without a backlog, with the columns To do, In progress and Done.
pub(crate) fn settings(id: &str) -> BoardSettings {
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
        filter_id: None,
        sub_filter: None,
        columns: vec![
            column("To do", TO_DO),
            column("In progress", DOING),
            column("Done", DONE),
        ],
        limits: LimitCounts::None,
        custom_filters: vec![],
        sprints: vec![],
        backlog: Backlog::Statuses(vec![]),
        rank_field: RANK.into(),
        estimate: None,
    }
}

pub(crate) fn lists(store: &mut Store) {
    let rank = "com.pyxis.greenhopper.jira:gh-lexo-rank";
    let field = |id: &str, name: &str, custom: &str| json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}});
    let status = |id: usize, category: &str| json!({"id": id.to_string(), "name": (["To do", "Doing", "Done"][id]), "statusCategory": {"key": category}});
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
                kind("12", "Bug", 0),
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

pub(crate) fn boards() -> Vec<Reference> {
    vec![
        space("1", "AB", "Alpha"),
        board("10", "Alpha board", Some(1), "software"),
        board("20", "Beta board", Some(1), "software"),
    ]
}

/// Board 10 with these settings and work items is open, and the first copy is complete.
pub(crate) fn start<'a>(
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

/// As a link would, so the keyboard stays where it is.
pub(crate) fn open_board(app: &mut TestApp, id: &str) {
    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |shell, cx| shell.open_board(id, window, cx)));
    app.settle();
}

pub(crate) fn area(app: &mut TestApp) -> Entity<BoardArea> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).board_area().clone())
}

/// Changes the local copy, as sync would.
pub(crate) fn store<R>(app: &mut TestApp, act: impl FnOnce(&mut Store) -> R) -> R {
    let area = area(app);
    let copy = app.cx.read(|cx| area.read(cx).copy.store.clone());
    act(copy.borrow_mut().as_mut().unwrap())
}

/// Sends news from sync, and waits until the board has rested.
pub(crate) fn news(app: &mut TestApp, event: SyncEvent) {
    app.sync_says(event);
    app.wait(REST);
}

pub(crate) fn changed(ids: &[u64]) -> SyncEvent {
    SyncEvent::WorkItemsChanged {
        keys: ids.iter().map(|id| format!("AB-{id}")).collect(),
    }
}

/// The keys of the cards per column.
pub(crate) fn cards(app: &mut TestApp) -> Vec<Vec<u64>> {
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
fn work_items_are_read_ahead(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({})), item(2, DONE, json!({}))];
    let mut app = start(cx, settings("10"), items);
    let before = cards(&mut app);
    app.quit();
    app.read_ahead();
    app.start_again();
    assert!(app.cx.read(|cx| !cx.has_global::<ReadAhead>()), "not used");
    assert_eq!(cards(&mut app), before);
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
fn a_board_without_a_sprint_leads_to_the_backlog(cx: &mut TestAppContext) {
    let mut scrum = settings("10");
    scrum.kind = BoardKind::Scrum;
    let mut app = start(cx, scrum, vec![]);
    app.click("go-to-backlog");
    assert!(app.window(|window, _| window.try_find("backlog").is_some()));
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
            [
                "Alpha board",
                "To do: 0, min 2",
                "In progress: 5, max 4",
                "Done: 0"
            ]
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
        let line = window
            .find_by_label("12 finished work items hidden")
            .bounds();
        let last = window.find(("column", DONE)).bounds();
        assert!(last.contains(&line.center()), "{last:?} {line:?}");
    });
    // Also when that column is collapsed.
    let toggle = |app: &mut TestApp| {
        app.window(|window, cx| window.within(("column", DONE)).click("collapse", cx));
        app.settle();
    };
    toggle(&mut app);
    assert_eq!(note(&mut app).0, "12 finished work items hidden");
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
    app.window(|window, cx| {
        for id in ["20", "10", "20", "10"] {
            shell.update(cx, |shell, cx| shell.open_board(id, window, cx));
        }
    });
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

/// The same when Jirst starts on a report of that board, which has no board on the screen.
#[gpui_kit::test]
fn sync_hears_what_a_report_asks(cx: &mut TestAppContext) {
    let query = "assignee in membersOf(\"x\")";
    let mut on_board = settings("10");
    on_board.sub_filter = Some(query.into());
    let mut app = start(cx, on_board, vec![item(1, TO_DO, json!({}))]);
    crate::edit::tests::with(&mut app, |shell, window, cx| {
        let to = crate::screens::Screen::Reports {
            board: "10".into(),
            report: None,
            about: None,
        };
        shell.go(to, window, cx);
    });
    app.quit();
    app.start_without_settling();
    let told = watch(&mut app);
    assert!(told.borrow().is_empty());
    app.settle();
    let expected = OpenBoard {
        id: "10".into(),
        asks: vec![query.into()],
        spaces: vec!["1".into()],
    };
    assert!(*told.borrow() == [Some(expected)]);
    // Work in another space came in.
    let mut other = item(
        2,
        TO_DO,
        json!({"project": {"id": "2", "key": "CD", "name": "Beta"}}),
    );
    (other.key, other.space_key) = ("CD-2".into(), "CD".into());
    store(&mut app, |store| store.save_work_items(&[other]).unwrap());
    news(
        &mut app,
        SyncEvent::WorkItemsChanged {
            keys: vec!["CD-2".into()],
        },
    );
    let spaces = told.borrow().last().unwrap().clone().unwrap().spaces;
    assert_eq!(spaces, ["1", "2"]);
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
    let items = vec![item(1, DONE, json!({"updated": Utc::now().to_rfc3339()}))];
    let mut app = start(cx, settings("10"), items);
    assert_eq!(cards(&mut app)[DONE], [1]);
    let area = area(&mut app);
    area.update(app.cx, |area, _| {
        area.clock = || Utc::now() + TimeDelta::days(14);
    });
    assert_eq!(cards(&mut app)[DONE], [1]);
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
            .read(|cx| area.read(cx).open.as_ref().unwrap().selection.last())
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
    on_board.sprints = vec![Sprint {
        id: 7,
        name: "Sprint 7".into(),
        goal: Some("Sell tickets\nat sea".into()),
        end: Some(Utc::now()),
        active: true,
        start: None,
        board: 10,
        completed: None,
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

pub(crate) fn person(id: &str, name: &str) -> Value {
    json!({"assignee": {"accountId": id, "displayName": name}})
}

fn custom_filter(id: u64, name: &str, jql: &str) -> CustomFilter {
    CustomFilter {
        id,
        name: name.into(),
        jql: jql.into(),
    }
}

/// Types in the field that has the focus.
pub(crate) fn type_text(app: &mut TestApp, text: &str) {
    app.window(|window, cx| window.input(text, cx));
    app.settle();
}

pub(crate) fn press(app: &mut TestApp, key: &str) {
    // A text begins and ends there on a Mac.
    let key = match key {
        "secondary-home" if cfg!(target_os = "macos") => "cmd-up",
        "secondary-end" if cfg!(target_os = "macos") => "cmd-down",
        key => key,
    };
    app.window(|window, cx| window.press(key, cx));
    app.settle();
}

/// Types in the field with this label, instead of what was there.
fn fill(app: &mut TestApp, label: &str, text: &str) {
    click_label(app, label);
    press(app, "secondary-a");
    type_text(app, text);
}

pub(crate) fn is_on_screen(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    app.window(|window, _| window.try_find(id).is_some())
}

pub(crate) fn has_label(app: &mut TestApp, label: &str) -> bool {
    app.window(|window, _| !window.find_all_by_label(label).is_empty())
}

pub(crate) fn click_label(app: &mut TestApp, label: &str) {
    app.window(|window, cx| {
        let at = window.find_by_label(label).bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    app.settle();
}

/// For a name that something outside the menu has too.
pub(crate) fn click_in_menu(app: &mut TestApp, label: &str) {
    app.window(|window, cx| {
        let mut all = window.find_all_by_label(label).into_iter();
        let is_item = |it: &ElementSnapshot| {
            matches!(it.role(), Some(Role::MenuItem | Role::MenuItemCheckBox))
        };
        let at = all.find(is_item).unwrap().bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    app.settle();
}

fn view(app: &mut TestApp) -> BoardView {
    let area = area(app);
    app.cx
        .read(|cx| area.read(cx).open.as_ref().unwrap().view.clone())
}

pub(crate) fn change_view(app: &mut TestApp, change: impl FnOnce(&mut BoardView)) {
    area(app).update(app.cx, |area, cx| area.change_view(change, cx));
    app.settle();
}

/// Title and count of each lane, and whether its cards show.
fn lanes(app: &mut TestApp) -> Vec<(String, bool)> {
    app.window(|window, _| {
        let is_lane = |it: &ElementSnapshot| {
            let path = it.path();
            let mut path = path.iter().rev().map(ToString::to_string);
            path.next().as_deref() == Some("toggle")
        };
        let lanes = window.elements().into_iter().filter(is_lane);
        let lanes = lanes.map(|it| (it.label().unwrap().into(), it.expanded().unwrap()));
        lanes.collect()
    })
}

#[gpui_kit::test]
fn filter_bar(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, person("a", "Ann")),
        item(2, DOING, json!({"summary": "Buy a ferry"})),
    ];
    let mut app = start(cx, settings("10"), items);
    for (id, shows) in [
        ("search-board", true),
        ("person-a", true),
        ("person-", true),
        ("more-people", false),
        // Nothing to choose from.
        ("Parent", false),
        ("Label", false),
        ("WorkType", false),
        ("Sprint", false),
        ("Custom", false),
        ("clear-filters", false),
    ] {
        assert_eq!(is_on_screen(&mut app, id), shows, "{id}");
    }

    // Each key counts.
    app.click("search-board");
    type_text(&mut app, "fer");
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![]]);
    app.click("clear-filters");
    assert_eq!(cards(&mut app), [vec![1], vec![2], vec![]]);
    app.click("search-board");
    type_text(&mut app, "ab-1");
    assert_eq!(cards(&mut app), [vec![1], vec![], vec![]]);
    app.click("clear-filters");

    app.click("person-a");
    app.window(|window, _| {
        let labels = window.find_all_by_role(Role::Heading);
        let labels: Vec<_> = labels.iter().filter_map(ElementSnapshot::label).collect();
        assert_eq!(
            labels,
            ["Alpha board", "To do: 1", "In progress: 0 of 1", "Done: 0"],
            "how many a filter hides"
        );
    });
    app.click("person-");
    assert_eq!(cards(&mut app), [vec![1], vec![2], vec![]]);
    app.click("person-a");
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![]]);
    app.click("clear-filters");

    // An epic, a label and another work type.
    let epic = item(5, 9, json!({"issuetype": {"id": "10", "name": "Epic"}}));
    let parent = json!({"id": "5", "key": "AB-5"});
    let kind = json!({"id": "13", "name": "Sub-task"});
    let labelled = item(3, DONE, json!({"parent": parent, "labels": ["quay"]}));
    let other = item(4, DONE, json!({"issuetype": kind}));
    let all = [epic, labelled, other];
    store(&mut app, |store| store.save_work_items(&all).unwrap());
    news(&mut app, changed(&[3, 4, 5]));
    for id in ["Parent", "Label", "WorkType"] {
        assert!(is_on_screen(&mut app, id), "{id}");
    }
    app.click("Label");
    click_label(&mut app, "quay");
    assert_eq!(cards(&mut app), [vec![], vec![], vec![3]]);
    // The list stays open for the next one.
    click_label(&mut app, "No label");
    assert_eq!(cards(&mut app), [vec![1], vec![2], vec![3, 4]]);
    click_label(&mut app, "quay, chosen");
    assert_eq!(cards(&mut app), [vec![1], vec![2], vec![4]]);
}

#[gpui_kit::test]
fn sprints_to_filter_on(cx: &mut TestAppContext) {
    let sprint = |id| Sprint {
        id,
        name: format!("Sprint {id}"),
        goal: None,
        end: None,
        active: true,
        start: None,
        board: 10,
        completed: None,
    };
    let mut on_board = settings("10");
    on_board.kind = BoardKind::Scrum;
    on_board.sprints = vec![sprint(7)];
    let in_sprint =
        |id| json!({"customfield_2": [{"id": id, "name": "x", "state": "active", "boardId": 10}]});
    let items = vec![item(1, TO_DO, in_sprint(7)), item(2, TO_DO, in_sprint(8))];
    let mut app = start(cx, on_board.clone(), items);
    store(&mut app, |store| {
        let custom = "com.pyxis.greenhopper.jira:gh-sprint";
        let json = json!({"id": "customfield_2", "name": "Sprint", "clauseNames": ["Sprint"], "schema": {"custom": custom}});
        let field = Reference {
            kind: RefKind::Field,
            id: "customfield_2".into(),
            name: "Sprint".into(),
            json,
        };
        store.save_references(&[field]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    assert!(!is_on_screen(&mut app, "Sprint"));

    on_board.sprints.push(sprint(8));
    store(&mut app, |store| store.save_board(&on_board, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    app.click("Sprint");
    click_label(&mut app, "Sprint 8");
    assert_eq!(cards(&mut app)[TO_DO], [2]);
}

#[gpui_kit::test]
fn more_people_than_fit(cx: &mut TestAppContext) {
    let items = (1..=13).map(|id| {
        let name = format!("Person {id:02}");
        item(id, TO_DO, person(&format!("p{id:02}"), &name))
    });
    let mut items: Vec<_> = items.collect();
    // Whoever is signed in comes first.
    items.push(item(14, TO_DO, person("70121:sam", "Zoë")));
    let mut app = start(cx, settings("10"), items);
    app.window(|window, _| {
        let circles = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("person-"))
        });
        let mut circles: Vec<_> = circles.collect();
        circles.sort_by_key(|it| it.bounds().left());
        let names: Vec<_> = circles.iter().filter_map(ElementSnapshot::label).collect();
        let expected = [
            "Zoë",
            "Person 01",
            "Person 02",
            "Person 03",
            "Person 04",
            "Person 05",
        ];
        assert_eq!(names, expected);
        assert!(window.try_find_by_label("8 more people").is_some());
    });

    // The keyboard alone is enough: search, down, enter.
    app.click("more-people");
    type_text(&mut app, "son 1");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(cards(&mut app)[TO_DO], [11]);
    assert!(has_label(&mut app, "Person 11, chosen"));
    assert!(!has_label(&mut app, "Person 09"));
    press(&mut app, "escape");
    assert!(!has_label(&mut app, "Person 11, chosen"));
    assert_eq!(cards(&mut app)[TO_DO], [11]);
}

#[gpui_kit::test]
fn filters_stay_after_a_restart(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, person("a", "Ann")),
        item(2, TO_DO, json!({})),
        item(3, TO_DO, json!({"summary": "Other"})),
    ];
    let mut app = start(cx, settings("10"), items);
    app.click("person-");
    app.click("search-board");
    type_text(&mut app, "work");
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    app.restart();
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    let text = |app: &mut TestApp| {
        app.window(|window, _| {
            let search = window.find_by_label("Search this board");
            search.value().unwrap_or_default().to_string()
        })
    };
    assert_eq!(text(&mut app), "work");

    // Each board has its own.
    store(&mut app, |store| {
        store.save_board(&settings("20"), &[]).unwrap()
    });
    app.click("board-spaces-20");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
    assert_eq!(text(&mut app), "");
    app.click("board-spaces-10");
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    assert_eq!(text(&mut app), "work");
}

#[gpui_kit::test]
fn custom_filters_are_buttons(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, person("a", "Ann")),
        item(2, DOING, person("a", "Ann")),
        item(3, DOING, json!({})),
    ];
    let mut on_board = settings("10");
    on_board.custom_filters = (1..=7)
        .map(|id| custom_filter(id, &format!("Filter {id}"), "status = x"))
        .collect();
    on_board.custom_filters[0] = custom_filter(9, "Only Ann", "assignee = a");
    on_board.custom_filters[1].jql = format!("status = {DOING}");
    on_board.custom_filters[6].jql = format!("status != {DOING}");
    let mut app = start(cx, on_board, items);
    let shown =
        |app: &mut TestApp| [9u64, 2, 3, 4, 5, 6, 7].map(|id| is_on_screen(app, ("custom", id)));
    let expected = [true, true, true, true, true, false, false];
    assert_eq!(shown(&mut app), expected);
    let click = |app: &mut TestApp, id: u64| {
        app.window(|window, cx| window.click(("custom", id), cx));
        app.settle();
    };
    click(&mut app, 9);
    assert_eq!(cards(&mut app), [vec![1], vec![2], vec![]]);
    click(&mut app, 2);
    assert_eq!(cards(&mut app), [vec![], vec![2], vec![]]);
    click(&mut app, 2);
    app.click("Custom");
    assert!(has_label(&mut app, "Filter 6") && !has_label(&mut app, "Filter 5, chosen"));
    click_label(&mut app, "Filter 7");
    assert_eq!(cards(&mut app), [vec![1], vec![], vec![]]);
}

#[gpui_kit::test]
fn nothing_matches(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.click("search-board");
    type_text(&mut app, "no such card");
    assert_eq!(nothing(&mut app).unwrap().0, "No cards match your filters");
    // The field is still there, with the focus on it.
    press(&mut app, "backspace");
    assert_eq!(view(&mut app).filters.text, "no such car");
    app.window(|window, cx| {
        let buttons = window.find_all("clear-filters");
        assert_eq!(buttons.len(), 1, "one is enough");
        window.click("clear-filters", cx);
    });
    app.settle();
    assert_eq!(nothing(&mut app), None);
    assert_eq!(cards(&mut app)[TO_DO], [1]);
}

#[gpui_kit::test]
fn gone_label_can_be_cleared(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"labels": ["quay"]})),
        item(2, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    change_view(&mut app, |view| {
        view.filters.labels = vec![Some("quay".into())]
    });
    let mut without = item(1, TO_DO, json!({}));
    without.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[without]).unwrap());
    news(&mut app, changed(&[1]));
    assert_eq!(nothing(&mut app).unwrap().0, "No cards match your filters");
    app.click("Label");
    click_label(&mut app, "quay, chosen");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
}

/// Two people with two cards each, and one card of nobody.
fn people_items() -> Vec<WorkItem> {
    vec![
        item(1, TO_DO, person("a", "Ann")),
        item(2, DOING, person("a", "Ann")),
        item(3, TO_DO, person("b", "Bo")),
        item(4, DONE, person("b", "Bo")),
        item(5, TO_DO, json!({})),
    ]
}

#[gpui_kit::test]
fn lanes_collapse(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("view-settings");
    app.click("group-by");
    click_in_menu(&mut app, "Assignee");
    let lane = |name: &str, count: &str, is_open| (format!("{name}, {count}"), is_open);
    let all = |a, b, c| {
        [
            lane("Ann", "2 work items", a),
            lane("Bo", "2 work items", b),
            lane("Unassigned", "1 work item", c),
        ]
    };
    assert_eq!(lanes(&mut app), all(true, true, true));
    app.click("unassigned");
    click_label(&mut app, "Above the people");
    assert_eq!(lanes(&mut app)[0], lane("Unassigned", "1 work item", true));
    app.click("unassigned");
    click_label(&mut app, "Below the people");
    assert_eq!(lanes(&mut app), all(true, true, true));
    assert_eq!(drawn(&mut app).len(), 5);
    app.window(|window, _| {
        // The titles of the columns are above the lanes, once.
        let titles = window.find_all_by_role(Role::Heading);
        let labels: Vec<_> = titles.iter().filter_map(ElementSnapshot::label).collect();
        assert_eq!(
            labels,
            ["Alpha board", "To do: 3", "In progress: 1", "Done: 1"]
        );
        let card = window.find("card-AB-2").bounds();
        let title = window.find(("column", DOING)).bounds();
        assert!(title.bottom() < card.top());
        assert!(title.left() < card.left() && card.right() < title.right());
    });

    click_label(&mut app, "Ann, 2 work items");
    for _ in 0..2 {
        assert_eq!(lanes(&mut app), all(false, true, true));
        assert_eq!(drawn(&mut app).len(), 3);
        app.restart();
    }
    app.click("all-lanes");
    assert_eq!(lanes(&mut app), all(false, false, false));
    app.restart();
    assert_eq!(lanes(&mut app), all(false, false, false));
    // Other lanes have their own, also the one for the rest.
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Priority);
    assert_eq!(lanes(&mut app), [lane("Hoog", "5 work items", true)]);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Epic);
    let rest = lane("Work items without parent", "5 work items", true);
    assert_eq!(lanes(&mut app), [rest]);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    app.click("all-lanes");
    assert_eq!(lanes(&mut app), all(true, true, true));
    assert_eq!(view(&mut app).collapsed_lanes, Vec::<String>::new());
}

/// Where the highest card in view starts and the lowest ends, in the frame that is on the screen.
fn span(app: &mut TestApp) -> (Pixels, Pixels) {
    let cards = app.peek(|window, _| window.find_all_by_role(Role::ListItem));
    let cards = cards.iter().map(ElementSnapshot::bounds);
    let in_view = cards.filter(|it| it.bottom() > px(120.) && it.top() < px(770.));
    let cards: Vec<_> = in_view.collect();
    assert!(!cards.is_empty(), "nothing in view");
    let top = cards.iter().map(|it| it.top()).min().unwrap();
    (top, cards.iter().map(|it| it.bottom()).max().unwrap())
}

/// Fails when a column of a lane misses cards in the middle.
fn check_gaps(app: &mut TestApp) {
    let mut cards: Vec<_> = drawn(app).iter().map(|it| it.bounds()).collect();
    cards.sort_by_key(|it| (it.left(), it.top()));
    for pair in cards.windows(2) {
        let gap = pair[1].top() - pair[0].bottom();
        let is_next = pair[0].left() == pair[1].left();
        assert!(!is_next || gap < px(20.), "a gap of {gap}");
    }
}

/// 1,000 cards of Ann and 1,000 of Bo in one column. The filter "keep" leaves five of Ann.
fn two_big_lanes(cx: &mut TestAppContext) -> (TestApp<'_>, ListState) {
    let items = (1..=2000).map(|id| {
        let mut fields = match id {
            ..=1000 => person("a", "Ann"),
            _ => person("b", "Bo"),
        };
        let stays = id <= 5 || id > 1000;
        fields["summary"] = json!(if stays { "keep" } else { "drop" });
        item(id, TO_DO, fields)
    });
    let mut app = start(cx, settings("10"), items.collect());
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let area = area(&mut app);
    let list = app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        open.lanes.list.clone()
    });
    (app, list)
}

#[gpui_kit::test]
fn filter_deep_in_a_lane(cx: &mut TestAppContext) {
    let (mut app, list) = two_big_lanes(cx);
    let deep = ListOffset {
        item_ix: 1,
        offset_in_item: px(50_000.),
    };
    list.scroll_to(deep);
    app.window(|_, _| {});
    app.settle();
    change_view(&mut app, |view| view.filters.text = "keep".into());
    let (top, bottom) = span(&mut app);
    assert!(top < px(284.) && bottom > px(774.), "{top} {bottom}");
}

/// Cards 1 to 60 are Ann's, 101 to 160 Bo's and 201 to 300 Cy's. The label "keep" is on those
/// that `keeps` says.
fn three_lanes(cx: &mut TestAppContext, keeps: impl Fn(u64) -> bool) -> (TestApp<'_>, ListState) {
    let ids = (1..=60).chain(101..=160).chain(201..=300);
    let items = ids.map(|id| {
        let mut fields = match id / 100 {
            0 => person("a", "Ann"),
            1 => person("b", "Bo"),
            _ => person("c", "Cy"),
        };
        fields["labels"] = json!(if keeps(id) { vec!["keep"] } else { vec![] });
        item(id, TO_DO, fields)
    });
    let mut app = start(cx, settings("10"), items.collect());
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let area = area(&mut app);
    let list = app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        open.lanes.list.clone()
    });
    (app, list)
}

/// Not by text, because then the field draws the board a second time.
fn keep() -> Vec<Option<String>> {
    vec![Some("keep".into())]
}

fn go_to(app: &mut TestApp, list: &ListState, item_ix: usize, offset: f32) {
    let offset_in_item = px(offset);
    list.scroll_to(ListOffset {
        item_ix,
        offset_in_item,
    });
    app.window(|_, _| {});
    app.settle();
}

/// Filters, and gives where something on the screen was and is now.
fn filter_and_find(app: &mut TestApp, id: &'static str) -> (Pixels, Pixels) {
    let mut top = || app.peek(|window, _| window.find(id).bounds().top());
    let before = top();
    change_view(app, |view| view.filters.labels = keep());
    app.settle();
    let after = app.peek(|window, _| window.find(id).bounds().top());
    (before, after)
}

#[gpui_kit::test]
fn lane_above_shrinks_too(cx: &mut TestAppContext) {
    let (mut app, list) = three_lanes(cx, |id| id <= 5 || id > 107);
    // All of Ann's cards are drawn once.
    for at in 0..12 {
        go_to(&mut app, &list, 1, at as f32 * 400.);
    }
    go_to(&mut app, &list, 3, 250.);
    let (before, after) = filter_and_find(&mut app, "card-AB-108");
    assert_eq!(before, after);
    assert!(span(&mut app).0 < px(250.));
}

#[gpui_kit::test]
fn lane_above_was_never_drawn(cx: &mut TestAppContext) {
    let (mut app, list) = three_lanes(cx, |id| id <= 60 || id > 107);
    go_to(&mut app, &list, 3, 250.);
    change_view(&mut app, |view| view.filters.labels = keep());
    app.settle();
    let (top, bottom) = span(&mut app);
    assert!(top < px(284.) && bottom > px(774.), "{top} {bottom}");
}

#[gpui_kit::test]
fn end_of_a_board_that_shrinks(cx: &mut TestAppContext) {
    let (mut app, list) = three_lanes(cx, |id| id <= 60);
    go_to(&mut app, &list, 5, 50_000.);
    go_to(&mut app, &list, 5, 6_000.);
    change_view(&mut app, |view| view.filters.labels = keep());
    app.settle();
    let (top, bottom) = span(&mut app);
    assert!(top < px(250.) && bottom > px(690.), "{top} {bottom}");
}

#[gpui_kit::test]
fn lane_in_view_goes_away(cx: &mut TestAppContext) {
    let (mut app, list) = three_lanes(cx, |id| id <= 5 || id > 200);
    for at in 0..12 {
        go_to(&mut app, &list, 1, at as f32 * 400.);
    }
    // The end of Bo's cards, with the title of the next lane in view.
    list.scroll_to(ListOffset {
        item_ix: 4,
        offset_in_item: px(0.),
    });
    list.scroll_by(px(-300.));
    app.window(|_, _| {});
    app.settle();
    let (before, after) = filter_and_find(&mut app, "lane-c");
    assert_eq!(before, after);
    // From the middle, where that title is far below, it comes to the top.
    change_view(&mut app, |view| view.filters.labels.clear());
    app.settle();
    go_to(&mut app, &list, 3, 2_000.);
    change_view(&mut app, |view| view.filters.labels = keep());
    app.settle();
    let (top, bottom) = span(&mut app);
    assert!(top < px(284.) && bottom > px(774.), "{top} {bottom}");
}

#[gpui_kit::test]
fn changes_above_dont_move_a_lane(cx: &mut TestAppContext) {
    let (mut app, list) = two_big_lanes(cx);
    let deep = ListOffset {
        item_ix: 1,
        offset_in_item: px(20_000.),
    };
    list.scroll_to(deep);
    app.window(|_, _| {});
    app.settle();
    let before = drawn(&mut app)[4].clone();
    let moved = [2, 3].map(|id| {
        let mut item = item(id, DONE, person("a", "Ann"));
        item.updated += TimeDelta::seconds(5);
        item
    });
    store(&mut app, |store| store.save_work_items(&moved).unwrap());
    news(&mut app, changed(&[2, 3]));
    let mut after = drawn(&mut app).into_iter();
    let after = after.find(|it| it.path() == before.path()).unwrap();
    assert_eq!(after.bounds().top(), before.bounds().top());
}

#[gpui_kit::test]
fn cards_in_lanes_get_lower(cx: &mut TestAppContext) {
    let mut items: Vec<_> = (1..=40)
        .map(|id| item(id, TO_DO, person("a", "Ann")))
        .collect();
    let subtasks = (1..=6).flat_map(|parent| {
        let all = (0..30).map(move |nth| subtask(100 * parent + nth, parent, DOING));
        all.collect::<Vec<_>>()
    });
    items.extend(subtasks);
    let mut app = start(cx, settings("10"), items);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let area = area(&mut app);
    for expanded in [1..7, 0..0] {
        area.update(app.cx, |area, cx| {
            area.open.as_mut().unwrap().expanded = expanded.collect();
            cx.notify();
        });
        app.settle();
        // Only frames that the app asks for itself.
        let (_, bottom) = span(&mut app);
        assert!(bottom > px(740.), "{bottom}");
        check_gaps(&mut app);
    }
}

#[gpui_kit::test]
fn thousands_of_cards_in_lanes(cx: &mut TestAppContext) {
    // One huge lane, and 500 small ones after it.
    let items = (1..=10_000).map(|id| {
        let who = match id {
            ..=9000 => json!({"assignee": {"accountId": "0", "displayName": "0 Everyone"}}),
            _ => person(
                &format!("{}", id % 500 + 1),
                &format!("Person {:03}", id % 500),
            ),
        };
        item(id, id as usize % 3, who)
    });
    let mut app = start(cx, settings("10"), items.collect());
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let area = area(&mut app);
    let list = app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        open.lanes.list.clone()
    });
    let check = |app: &mut TestApp| {
        app.window(|_, _| {});
        let count = drawn(app).len();
        assert!((8..=90).contains(&count), "{count}");
        // Nothing but cards from the top of the columns to the bottom.
        span(app)
    };
    let (_, bottom) = check(&mut app);
    assert!(bottom > px(740.), "{bottom}");
    // Deep in the huge lane.
    for offset in [5_000., 150_000.] {
        list.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(offset),
        });
        let (top, bottom) = check(&mut app);
        check_gaps(&mut app);
        assert!(top < px(160.) && bottom > px(740.), "{top} {bottom}");
    }
    // Among the small ones.
    list.scroll_to(ListOffset {
        item_ix: 601,
        offset_in_item: px(0.),
    });
    let (top, bottom) = check(&mut app);
    // "+ Create" and the title of the next lane can be below the last card.
    assert!(top < px(250.) && bottom > px(650.), "{top} {bottom}");
    // Collapsing the lane at the top while far down in it.
    list.scroll_to(ListOffset {
        item_ix: 1,
        offset_in_item: px(150_000.),
    });
    app.window(|_, _| {});
    app.click("all-lanes");
    assert_eq!(drawn(&mut app).len(), 0);
    assert!(lanes(&mut app).len() > 10);
}

/// "Group" above the board and "Group by" in "View settings" are one choice.
#[gpui_kit::test]
fn group_above_the_board(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    assert!(!is_on_screen(&mut app, "no-group"));
    app.click("group");
    click_in_menu(&mut app, "Assignee");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::Assignee);
    assert_eq!(lanes(&mut app).len(), 3);
    assert_eq!(
        face::find(&mut app, "group").label(),
        Some("Group: Assignee")
    );
    assert!(!is_on_screen(&mut app, "settings-panel"));
    app.click("view-settings");
    let of_panel = |app: &mut TestApp| face::find(app, "group-by").label().map(String::from);
    assert_eq!(of_panel(&mut app).as_deref(), Some("Group by: Assignee"));
    app.click("group-by");
    click_in_menu(&mut app, "Epic");
    assert_eq!(face::find(&mut app, "group").label(), Some("Group: Epic"));
    app.click("no-group");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::None);
    assert_eq!(of_panel(&mut app).as_deref(), Some("Group by: None"));
    assert_eq!(face::find(&mut app, "group").label(), Some("Group"));
    assert!(!is_on_screen(&mut app, "no-group"));

    // The button that stops it goes away, so the keyboard goes to the one beside it.
    app.click("close-settings");
    app.click("group");
    click_in_menu(&mut app, "Priority");
    app.click("search-board");
    for _ in 0..12 {
        if face::find(&mut app, "no-group").focused() != Some(true) {
            press(&mut app, "tab");
        }
    }
    press(&mut app, "enter");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::None);
    assert_eq!(face::find(&mut app, "group").focused(), Some(true));
}

/// Without a query there are no lanes, so someone has to make one first.
#[gpui_kit::test]
fn group_by_queries_opens_them(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("group");
    click_in_menu(&mut app, "Queries");
    assert!(is_on_screen(&mut app, "settings-panel"));
    assert_eq!(view(&mut app).queries.len(), 1);
    assert!(has_label(&mut app, "JQL of swimlane 1"));
    // With one, the panel isn't needed.
    app.click("close-settings");
    app.click("no-group");
    app.click("group");
    click_in_menu(&mut app, "Queries");
    assert!(!is_on_screen(&mut app, "settings-panel"));
    assert_eq!(view(&mut app).queries.len(), 1);

    // They also come into view in a panel that is open and scrolled down.
    app.click("no-group");
    change_view(&mut app, |view| view.queries.clear());
    app.click("view-settings");
    let down = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-300.)));
    app.window(|window, cx| window.scroll("settings-panel", down, cx));
    app.settle();
    app.click("group");
    click_in_menu(&mut app, "Queries");
    app.window(|window, _| {
        let first = window.find("group-by").bounds();
        let top = window.find("settings-panel").bounds().top();
        assert!(first.top() >= top, "{first:?} {top:?}");
    });
}

#[gpui_kit::test]
fn group_from_the_palette(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    let run = |app: &mut TestApp, name: &str| {
        press(app, "secondary-k");
        type_text(app, name);
        press(app, "enter");
    };
    run(&mut app, "swimlanes by epic");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::Epic);
    run(&mut app, "swimlane");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::Assignee);
    run(&mut app, "stop grouping");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::None);
    // From the keyboard, someone can type the query at once.
    run(&mut app, "group by queries");
    assert_eq!(view(&mut app).swimlanes, Swimlanes::Queries);
    app.window(|window, _| {
        let name = window.find_by_label("Name of swimlane 1");
        assert_eq!(name.focused(), Some(true));
    });
}

#[gpui_kit::test]
fn lane_query_with_a_mistake(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("view-settings");
    app.click("group-by");
    click_label(&mut app, "Queries");
    // The highest priority of this site, and nothing has it.
    let queries = view(&mut app).queries;
    assert_eq!(queries[0].name, "Expedite");
    assert_eq!(queries[0].jql, "priority = \"x\"");
    let expected = |name: &str| {
        [
            (format!("{name}, 2 work items"), true),
            ("Everything else, 3 work items".to_string(), true),
        ]
    };
    fill(&mut app, "Name of swimlane 1", "Of Ann");
    fill(&mut app, "JQL of swimlane 1", "assignee = a");
    // Not while typing: half a query is another query.
    assert_eq!(lanes(&mut app).len(), 1);
    press(&mut app, "enter");
    assert_eq!(lanes(&mut app), expected("Of Ann"));

    let about = |app: &mut TestApp| {
        app.window(|window, _| {
            let about = window.within("settings").try_find("about");
            about.and_then(|it| it.label().map(String::from))
        })
    };
    assert_eq!(about(&mut app), None);
    fill(&mut app, "JQL of swimlane 1", "assignee = (");
    press(&mut app, "enter");
    let message = jirst_core::jql::parse("assignee = (")
        .err()
        .unwrap()
        .message;
    assert_eq!(about(&mut app).as_deref(), Some(message));
    assert_eq!(lanes(&mut app), expected("Of Ann"));
    // It goes as soon as the mistake is gone.
    fill(&mut app, "JQL of swimlane 1", "assignee = b");
    assert_eq!(about(&mut app), None);
    // Closing the panel is also a way to be done.
    app.click("close-settings");
    assert_eq!(view(&mut app).queries[0].jql, "assignee = b");

    app.click("view-settings");
    app.click("add-Lanes");
    type_text(&mut app, "Nobody");
    fill(&mut app, "JQL of swimlane 2", "assignee is EMPTY");
    press(&mut app, "enter");
    let titles = |app: &mut TestApp| -> Vec<String> {
        let lanes = lanes(app).into_iter();
        lanes
            .map(|(title, _)| title.split(',').next().unwrap().into())
            .collect()
    };
    assert_eq!(titles(&mut app), ["Of Ann", "Nobody", "Everything else"]);
    click_label(&mut app, "Move up: swimlane 2");
    assert_eq!(titles(&mut app), ["Nobody", "Of Ann", "Everything else"]);
    app.window(|window, _| {
        let name = window.find_by_label("Name of swimlane 1");
        assert_eq!(name.value(), Some("Nobody"));
    });
    click_label(&mut app, "Remove: swimlane 2");
    assert_eq!(titles(&mut app), ["Nobody", "Everything else"]);
}

#[gpui_kit::test]
fn queries_know_this_site(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("view-settings");
    app.click("group-by");
    click_label(&mut app, "Queries");
    fill(&mut app, "Name of swimlane 1", "");
    press(&mut app, "backspace");
    fill(&mut app, "JQL of swimlane 1", "assignee = an");
    // The list stands under the text, whose place is known a frame later.
    app.peek(|_, _| ());
    app.window(|window, _| {
        let first = window.find(("jql-suggestion", 0usize));
        assert_eq!(first.label(), Some("Ann"));
    });
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, ("jql-suggestion", 0usize)));
    // It took the suggestion, and didn't run yet.
    assert_eq!(view(&mut app).queries[0].jql, "priority = \"x\"");
    press(&mut app, "shift-enter");
    type_text(&mut app, "AND assignee is not EMPTY");
    press(&mut app, "secondary-enter");
    let query = "assignee = a\nAND assignee is not EMPTY";
    assert_eq!(view(&mut app).queries[0].jql, query);
    let title = "assignee = a AND assignee is not EMPTY, 2 work items";
    assert_eq!(lanes(&mut app)[0], (title.to_string(), true));

    // Jira refuses the next one, so the last one stays when someone leaves the field.
    let jira = std::sync::Arc::new(crate::jql_editor::sample::Jira::default());
    area(&mut app).update(app.cx, |area, _| area.questions = Some(jira));
    type_text(&mut app, " AND harbor = 1");
    // Before Jira was asked.
    click_label(&mut app, "Name of swimlane 1");
    assert_eq!(view(&mut app).queries[0].jql, query);
}

#[gpui_kit::test]
fn typed_query_survives_quitting(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("view-settings");
    app.click("group-by");
    click_label(&mut app, "Queries");
    fill(&mut app, "JQL of swimlane 1", "assignee = a");
    app.restart();
    assert_eq!(view(&mut app).queries[0].jql, "assignee = a");
    // Its lane stays collapsed when the query changes.
    click_label(&mut app, "Expedite, 2 work items");
    app.click("view-settings");
    fill(&mut app, "JQL of swimlane 1", "assignee = b");
    press(&mut app, "enter");
    assert_eq!(
        lanes(&mut app)[0],
        ("Expedite, 2 work items".to_string(), false)
    );
    // An empty query has no lane, so it takes nothing over from "Everything else".
    click_label(&mut app, "Everything else, 3 work items");
    app.click("add-Lanes");
    fill(&mut app, "JQL of swimlane 2", "assignee = a");
    press(&mut app, "enter");
    let expected = [
        ("Expedite, 2 work items", false),
        ("assignee = a, 2 work items", true),
        ("Everything else, 1 work item", false),
    ];
    let expected = expected.map(|(title, is_open)| (title.to_string(), is_open));
    assert_eq!(lanes(&mut app), expected);
}

#[gpui_kit::test]
fn queries_stay_with_their_board(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    store(&mut app, |store| {
        store.save_board(&settings("20"), &[]).unwrap()
    });
    app.click("view-settings");
    app.click("group-by");
    click_label(&mut app, "Queries");
    fill(&mut app, "JQL of swimlane 1", "assignee = a");
    // Opened from the keyboard or by a link, so the field keeps the focus.
    open_board(&mut app, "20");
    assert!(view(&mut app).queries.is_empty());
    assert!(!has_label(&mut app, "JQL of swimlane 1"));
    open_board(&mut app, "10");
    assert_eq!(view(&mut app).queries[0].jql, "assignee = a");
    assert!(has_label(&mut app, "JQL of swimlane 1"));
}

#[gpui_kit::test]
fn lane_query_for_jira(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    let told = watch(&mut app);
    app.click("view-settings");
    app.click("group-by");
    click_label(&mut app, "Queries");
    let query = "summary ~ item";
    fill(&mut app, "JQL of swimlane 1", query);
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Jira answers this one"));
    let asks = told.borrow().last().unwrap().as_ref().unwrap().asks.clone();
    assert_eq!(asks, [query]);
    assert_eq!(lanes(&mut app).len(), 1);

    let answer = |app: &mut TestApp, answer: Answer| {
        store(app, |store| {
            store.save_answers("10", &[(query.into(), answer)]).unwrap()
        });
        news(app, SyncEvent::BoardChanged { id: "10".into() });
    };
    let (ids, at) = (vec![2, 3], Utc::now());
    answer(&mut app, Answer::Ids { ids, at });
    let first = ("Expedite, 2 work items".to_string(), true);
    assert_eq!(lanes(&mut app)[0], first);
    assert!(has_label(&mut app, "Jira answers this one"));

    let message = "The field 'summary' is off today.".to_string();
    answer(
        &mut app,
        Answer::Refused {
            message: message.clone(),
        },
    );
    assert!(has_label(&mut app, &message));
    assert!(!has_label(&mut app, "Jira answers this one"));
}

#[gpui_kit::test]
fn settings_are_only_mine(cx: &mut TestAppContext) {
    let old = (Utc::now() - TimeDelta::days(20)).to_rfc3339();
    let mut items = people_items();
    items.push(item(6, DONE, json!({"updated": old})));
    items.push(subtask(7, 1, DOING));
    let mut app = start(cx, settings("10"), items);
    app.click("view-settings");
    let mine = "Only you see these settings. Jira doesn't share its own with other apps.";
    assert!(has_label(&mut app, mine));
    // Only a kanban board with a backlog guesses about epics.
    assert!(!is_on_screen(&mut app, "epics"));

    assert!(has_label(&mut app, "Hide finished work after: 14 days"));
    app.click("hide-done");
    click_label(&mut app, "28 days");
    assert_eq!(cards(&mut app)[DONE], [4, 6]);
    assert!(has_label(&mut app, "Show sub-tasks: In their parent"));
    app.click("show-subtasks");
    click_label(&mut app, "As cards");
    // By rank, in which a sub-task comes right after its parent.
    assert_eq!(cards(&mut app)[DOING], [7, 2]);

    let mut on_board = settings("10");
    on_board.backlog = Backlog::Statuses(vec!["9".into()]);
    store(&mut app, |store| store.save_board(&on_board, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    app.click("epics");
    assert_eq!(view(&mut app).epics, Some(true));
    // A sprint board keeps finished work until the sprint ends.
    on_board.kind = BoardKind::Scrum;
    on_board.sprints = vec![];
    store(&mut app, |store| store.save_board(&on_board, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert!(!is_on_screen(&mut app, "hide-done"));
}

#[gpui_kit::test]
fn colours_on_cards(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    let colour = |app: &mut TestApp, id: u64| {
        let area = area(app);
        app.cx.read(|cx| {
            let columns = &area.read(cx).open.as_ref().unwrap().columns;
            let mut cards = columns.iter().flat_map(|it| &it.cards);
            cards.find(|it| it.id == id).unwrap().colour
        })
    };
    assert_eq!(colour(&mut app, 1), None);
    app.click("view-settings");
    app.click("colours");
    click_in_menu(&mut app, "Assignee");
    assert_eq!(colour(&mut app, 1), colour(&mut app, 2));
    assert_eq!(colour(&mut app, 5), Some(CardColour::Grey));

    let first = colour(&mut app, 1).unwrap();
    assert_ne!(first, CardColour::Yellow);
    let pick = |app: &mut TestApp, colour: CardColour| {
        app.click("colour-a");
        let name = app.cx.read(|cx| card_colour(colour, cx).0);
        click_label(app, name);
    };
    pick(&mut app, CardColour::Yellow);
    assert_eq!(colour(&mut app, 1), Some(CardColour::Yellow));
    assert_eq!(view(&mut app).colours.assignees.len(), 1);
    // The usual one isn't stored, so it can change with a later version.
    pick(&mut app, first);
    assert_eq!(colour(&mut app, 1), Some(first));
    assert!(view(&mut app).colours.assignees.is_empty());
    pick(&mut app, CardColour::Yellow);

    app.click("colours");
    click_label(&mut app, "Queries");
    assert_eq!(view(&mut app).colours.queries.len(), 1);
    // The first one is ready to be filled in.
    type_text(&mut app, "assignee = b");
    press(&mut app, "enter");
    assert_eq!(colour(&mut app, 3), Some(CardColour::Red));
    assert_eq!(colour(&mut app, 1), Some(CardColour::Grey));
    // What was chosen for people is still there.
    change_view(&mut app, |view| view.colours.by = ColourBy::Assignee);
    assert_eq!(colour(&mut app, 1), Some(CardColour::Yellow));
}

#[gpui_kit::test]
fn new_queries_are_in_view(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    change_view(&mut app, |view| view.colours.by = ColourBy::Queries);
    app.click("view-settings");
    for count in 1..=12 {
        app.click("add-Colours");
        app.window(|window, _| {
            let panel = window.find("settings-panel").bounds();
            let field = window.find_by_label(&format!("JQL of colour {count}"));
            let field = field.bounds();
            assert!(field.top() > panel.top() && field.bottom() < panel.bottom());
        });
        type_text(&mut app, "assignee = a");
    }
    assert_eq!(view(&mut app).colours.queries.len(), 12);
}

#[gpui_kit::test]
fn lane_says_the_parent_once(cx: &mut TestAppContext) {
    let parent = json!({"parent": {"id": "1", "key": "AB-1"}});
    let items = vec![item(1, DONE, json!({})), item(2, TO_DO, parent)];
    let mut app = start(cx, settings("10"), items);
    let says_parent = |app: &mut TestApp| {
        app.window(|window, _| {
            let card = window.find("card-AB-2");
            card.description().unwrap().contains("Parent")
        })
    };
    assert!(says_parent(&mut app));
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Epic);
    assert!(!says_parent(&mut app));
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Priority);
    assert!(says_parent(&mut app));
}

#[gpui_kit::test]
fn titles_are_as_wide_as_their_lanes(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    app.window(|window, _| {
        for at in 0..3usize {
            let title = window.find(("column", at)).bounds();
            for cell in window.find_all(("cell", at)) {
                let cell = cell.bounds();
                assert_eq!((cell.left(), cell.right()), (title.left(), title.right()));
            }
        }
    });
}

#[gpui_kit::test]
fn keyboard_keeps_its_place(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    app.click("search-board");
    type_text(&mut app, "item 1");
    let is_focused = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).focused() == Some(true))
    };
    for _ in 0..12 {
        if !is_focused(&mut app, "clear-filters") {
            press(&mut app, "tab");
        }
    }
    press(&mut app, "enter");
    type_text(&mut app, "item 2");
    assert_eq!(view(&mut app).filters.text, "item 2");

    let query = |name: &str| NamedQuery {
        name: name.into(),
        jql: "assignee = a".into(),
    };
    change_view(&mut app, |view| {
        view.swimlanes = Swimlanes::Queries;
        view.queries = ["One", "Two", "Three"].map(query).into();
    });
    app.click("view-settings");
    let names = |app: &mut TestApp| -> Vec<String> {
        let queries = view(app).queries;
        queries.into_iter().map(|query| query.name).collect()
    };
    // Goes down twice, instead of down and up again.
    click_label(&mut app, "Name of swimlane 1");
    for key in ["tab", "enter", "enter"] {
        press(&mut app, key);
    }
    assert_eq!(names(&mut app), ["Two", "Three", "One"]);
    // Removing one goes to the query that is next to it.
    for key in ["tab", "enter", "secondary-a"] {
        press(&mut app, key);
    }
    type_text(&mut app, "assignee = b");
    press(&mut app, "enter");
    assert_eq!(names(&mut app), ["Two", "Three"]);
    assert_eq!(view(&mut app).queries[1].jql, "assignee = b");

    // Escape closes an open menu, then the panel. Enter opens it again, at its first control.
    app.click("show-subtasks");
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "settings-panel"));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "settings-panel"));
    assert!(is_focused(&mut app, "view-settings"));
    press(&mut app, "enter");
    assert!(is_focused(&mut app, "group-by"));
    // Also from a field.
    click_label(&mut app, "Name of swimlane 1");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "settings-panel"));
    assert!(is_focused(&mut app, "view-settings"));
}

#[gpui_kit::test]
fn filtering_doesnt_move_the_board(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), people_items());
    let top = |app: &mut TestApp| {
        app.window(|window, _| {
            let title = window.find(("column", TO_DO)).bounds();
            (title.top(), window.find("view-settings").bounds().left())
        })
    };
    let before = top(&mut app);
    app.click("search-board");
    type_text(&mut app, "item");
    assert!(is_on_screen(&mut app, "clear-filters"));
    assert_eq!(top(&mut app), before);
}

#[gpui_kit::test]
fn long_lane_title_fits(cx: &mut TestAppContext) {
    let title = "A long title ".repeat(20);
    let parent = json!({"parent": {"id": "1", "key": "AB-1"}});
    let items = vec![
        item(1, DONE, json!({"summary": title})),
        item(2, TO_DO, parent),
    ];
    let mut app = start(cx, settings("10"), items);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Epic);
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(480.)));
    app.settle();
    for _ in 0..2 {
        // With the panel next to the board there is even less room.
        app.peek(|window, _| {
            let panel = window.try_find("settings-panel");
            let end = panel.map_or(px(720.), |panel| panel.bounds().left());
            let link = window.within("lane-1").find("key").bounds();
            let lane = window.find("lane-1").bounds();
            assert!(link.right() <= end, "{link:?} {lane:?} {end}");
        });
        let area = area(&mut app);
        app.peek(|window, cx| area.update(cx, |area, cx| area.toggle_panel(window, cx)));
        app.settle();
    }
}

/// Next to a panel the filters keep the width, and the buttons go below them.
#[gpui_kit::test]
fn filter_bar_in_little_room(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({"labels": ["ferry"]}))];
    let mut app = start(cx, settings("10"), items);
    let heights = |app: &mut TestApp, width: f32| {
        app.cx
            .simulate_window_resize(app.handle, size(px(width), px(700.)));
        app.settle();
        app.window(|window, _| {
            let buttons = window.find("board-buttons").bounds();
            assert!(buttons.right() <= px(width), "{width}: {buttons:?}");
            f32::from(window.find("filters").bounds().size.height)
        })
    };
    assert!(heights(&mut app, 1280.) < 48.);
    // The longest choice, with the buttons that stop it and collapse the lanes.
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    assert!(heights(&mut app, 1600.) < 48.);
    assert!(heights(&mut app, 720.) < 160.);
    // Two lines of filters and one of buttons, with all that a kanban board can have.
    let mut full = settings("10");
    let names = ["Only my work items", "Recently updated"];
    let filters = (1..)
        .zip(names)
        .map(|(id, name)| custom_filter(id, name, "status = x"));
    full.custom_filters = filters.collect();
    store(&mut app, |store| store.save_board(&full, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    area(&mut app).update(app.cx, |area, _| area.releases = Some("1".into()));
    // The letters in a test are wider than those of the app, where 860 and "Assignee" fit too.
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Epic);
    assert!(heights(&mut app, 870.) < 120.);
    assert!(is_on_screen(&mut app, "release"));
}

/// The room that "Clear filters" keeps is no reason for an empty line below the filters.
#[gpui_kit::test]
fn filter_bar_without_an_empty_line(cx: &mut TestAppContext) {
    let people = (1..=8).map(|id| {
        let mut fields = person(&format!("p{id}"), &format!("Person {id}"));
        fields["labels"] = json!(["ferry"]);
        item(id, TO_DO, fields)
    });
    let mut app = start(cx, settings("10"), people.collect());
    for width in (1040..=1700).step_by(20) {
        app.cx
            .simulate_window_resize(app.handle, size(px(width as f32), px(700.)));
        app.settle();
        app.window(|window, _| {
            let bar = window.find("filters").bounds();
            let shown = ["search-board", "Label", "board-buttons"];
            let last = shown.map(|id| window.find(id).bounds().bottom());
            let last = last.into_iter().max().unwrap();
            assert!(bar.bottom() - last < px(12.), "{width}: {bar:?} {last:?}");
        });
    }
}

/// The panel takes a part of the board, and the card that opened it can lie there.
#[gpui_kit::test]
fn clicked_card_stays_in_view(cx: &mut TestAppContext) {
    let items = vec![item(1, DONE, json!({}))];
    let mut app = start(cx, settings("10"), items);
    app.cx
        .simulate_window_resize(app.handle, size(px(1080.), px(700.)));
    app.settle();
    app.click("card-AB-1");
    app.settle();
    app.window(|window, _| {
        let card = window.find("card-AB-1").bounds();
        let panel = window.find("panel").bounds();
        assert!(card.right() <= panel.left(), "{card:?} {panel:?}");
    });
}
