use std::{sync::Arc, time::Duration};

use gpui_kit::{
    Modifiers, TestAppContext,
    component::WindowExt,
    px, size,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    ask::FieldKind,
    model::WorkItem,
    query::{Columns, ColumnsFrom},
    site_changes::{ChangeError, SiteChange},
    store::Store,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, area, boards, changed, click_label, has_label, is_on_screen, item,
        lists, news, press, store, type_text,
    },
    edit::tests::{Fake, edits, field, jira, with},
    testing::TestApp,
};

/// The fields of a new site.
pub(crate) fn fields(store: &mut Store) {
    let all = [
        ("issuetype", "Work type", "type"),
        ("issuekey", "Key", "issuekey"),
        ("summary", "Summary", "summary"),
        ("assignee", "Assignee", "assignee"),
        ("reporter", "Reporter", "reporter"),
        ("priority", "Priority", "priority"),
        ("status", "Status", "status"),
        ("resolution", "Resolution", "resolution"),
        ("created", "Created", "created"),
        ("updated", "Updated", "updated"),
        ("duedate", "Due date", "due"),
        ("labels", "Labels", "labels"),
        ("project", "Space", "project"),
        ("thumbnail", "Images", ""),
    ];
    let fields = all.map(|(id, name, jql)| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "clauseNames": [jql]}),
    });
    store.replace_references(RefKind::Field, &fields).unwrap();
    let words = all.iter().filter(|(.., jql)| !jql.is_empty());
    let words = words.map(|(id, _, jql)| {
        json!({
            "insert": jql, "name": jql, "custom": null, "operators": [], "types": [],
            "auto": false, "sorts": *id != "labels", "searches": true,
        })
    });
    let words = json!({"fields": words.collect::<Vec<_>>(), "functions": []});
    store.set_setting("jql.words", &words.to_string()).unwrap();
}

pub(crate) fn filter(id: &str, name: &str, jql: &str, starred: bool, mine: bool) -> Reference {
    Reference {
        kind: RefKind::Filter,
        id: id.into(),
        name: name.into(),
        json: json!({
            "id": id, "name": name, "jql": jql, "favourite": starred, "isWritable": mine,
        }),
    }
}

/// Work item `id` is from day `id` of the year. The first ones are done.
fn made(id: u64, fields: Value) -> WorkItem {
    let status = if id < 3 { DONE } else { TO_DO };
    let mut all = json!({
        "created": format!("2026-01-{id:02}T10:00:00.000+0000"),
        "resolution": (id < 3).then(|| json!({"id": "1", "name": "Done"})),
    });
    for (field, value) in fields.as_object().unwrap() {
        all[field] = value.clone();
    }
    item(id, status, all)
}

fn who(name: &str) -> Value {
    json!({"accountId": name, "displayName": name})
}

pub(crate) fn five() -> Vec<WorkItem> {
    vec![
        made(
            1,
            json!({"summary": "Fix the boiler", "assignee": who("Kim")}),
        ),
        made(
            2,
            json!({"summary": "Check the roof", "labels": ["roof", "check"]}),
        ),
        made(
            3,
            json!({"summary": "Order panels", "assignee": who("Kim")}),
        ),
        made(4, json!({"summary": "Call back", "assignee": who("Ann")})),
        made(5, json!({"summary": "Draw a plan"})),
    ]
}

/// "All work" with these work items.
pub(crate) fn start(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = TestApp::with_copy(cx, boards(), |store| {
        lists(store);
        fields(store);
        let filters = [
            filter(
                "100",
                "Of Kim",
                "assignee = Kim ORDER BY created ASC",
                true,
                true,
            ),
            filter("101", "Of someone", "assignee = Ann", false, false),
        ];
        store.replace_references(RefKind::Filter, &filters).unwrap();
        store.save_work_items(&items).unwrap();
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    // Only the columns in view are drawn.
    app.cx
        .simulate_window_resize(app.handle, size(px(2600.), px(800.)));
    app.settle();
    app.click("entry-All work");
    frames(&mut app);
    app
}

/// The rows are read and drawn in a few steps.
pub(crate) fn frames(app: &mut TestApp) {
    for _ in 0..4 {
        app.window(|_, _| {});
        app.settle();
    }
}

pub(crate) fn view(app: &mut TestApp) -> Entity<AllWork> {
    with(app, |shell, _, _| shell.screens.all_work().unwrap())
}

pub(crate) fn rows(app: &mut TestApp) -> Vec<u64> {
    let view = view(app);
    app.cx
        .read(|cx| view.read(cx).table.read(cx).ids(cx).to_vec())
}

pub(crate) fn jql(app: &mut TestApp) -> String {
    let view = view(app);
    app.cx.read(|cx| {
        let view = view.read(cx);
        assert_eq!(view.editor.read(cx).text(), view.search.jql);
        view.search.jql.clone()
    })
}

fn columns(app: &mut TestApp) -> Vec<String> {
    let view = view(app);
    app.cx.read(|cx| {
        let fields = view.read(cx).table.read(cx).fields(cx).iter();
        fields.map(|it| it.name.clone()).collect()
    })
}

fn current(app: &mut TestApp) -> Option<u64> {
    let view = view(app);
    app.cx.read(|cx| view.read(cx).table.read(cx).current(cx))
}

fn ticked(app: &mut TestApp) -> Vec<u64> {
    let view = view(app);
    app.cx.read(|cx| view.read(cx).table.read(cx).selected(cx))
}

pub(crate) fn search(app: &mut TestApp, jql: &str) {
    let view = view(app);
    let search = Search {
        jql: jql.into(),
        base: None,
    };
    app.window(|window, cx| view.update(cx, |view, cx| view.search(search, window, cx)));
    app.settle();
    frames(app);
}

/// Jira, for everything that asks it.
pub(crate) fn connect(app: &mut TestApp, fake: Fake) -> Arc<Fake> {
    let fake = jira(app, fake);
    let to_ask = fake.clone();
    area(app).update(app.cx, |area, cx| {
        area.set_questions(Some(to_ask));
        cx.notify();
    });
    frames(app);
    fake
}

/// Sends news, and waits until everything took it in.
fn sync(app: &mut TestApp, ids: &[u64]) {
    news(app, changed(ids));
    frames(app);
}

/// Clicks on a cell: the row, and the place of the column. The boxes are 0.
pub(crate) fn click_cell(app: &mut TestApp, row: usize, column: usize, with: Modifiers) {
    app.window(|window, cx| window.click_with_modifiers(cell_id(row, column), with, cx));
    frames(app);
}

/// As the kit makes it.
pub(crate) fn cell_id(row: usize, column: usize) -> gpui_kit::ElementId {
    ("table-cell", ((row as u64) << 32) | column as u64).into()
}

#[gpui_kit::test]
fn opens_with_what_you_had(cx: &mut TestAppContext) {
    let items = (1..=300).map(|id| {
        item(
            id,
            TO_DO,
            json!({"created": "2026-01-01T10:00:00.000+0000"}),
        )
    });
    let mut app = start(cx, items.collect());
    // The first time.
    assert_eq!(jql(&mut app), "ORDER BY created DESC");
    assert_eq!(rows(&mut app).len(), 300);
    assert!(has_label(&mut app, "300 work items"));

    search(&mut app, "issuekey > AB-100 ORDER BY issuekey ASC");
    assert_eq!(rows(&mut app)[0], 101);
    let to = view(&mut app);
    to.update(app.cx, |view, cx| {
        view.table.update(cx, |table, cx| table.scroll_to(60, cx));
    });
    frames(&mut app);
    app.wait(SCROLLED);
    app.restart();
    frames(&mut app);
    assert_eq!(jql(&mut app), "issuekey > AB-100 ORDER BY issuekey ASC");
    let to = view(&mut app);
    let top = app.cx.read(|cx| to.read(cx).table.read(cx).top(cx));
    assert_eq!(top, 60);
}

#[gpui_kit::test]
fn side_list(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    for (name, _) in SYSTEM_FILTERS {
        assert!(
            is_on_screen(&mut app, SharedString::from(format!("filter-{name}"))),
            "{name}"
        );
    }
    app.click("filter-Open work items");
    frames(&mut app);
    assert_eq!(rows(&mut app), [5, 4, 3]);
    let is_on = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).selected() == Some(true))
    };
    assert!(is_on(&mut app, "filter-Open work items") && !is_on(&mut app, "filter-All work items"));

    // Opened in the panel, for long enough to read it.
    app.click("filter-Viewed recently");
    frames(&mut app);
    assert_eq!(rows(&mut app), [0u64; 0]);
    for id in [2, 4] {
        with(&mut app, |shell, window, cx| {
            shell.open_item(id, window, cx)
        });
        app.wait(Duration::from_secs(5));
    }
    app.click("filter-Viewed recently");
    frames(&mut app);
    assert_eq!(rows(&mut app), [4, 2]);

    // The starred one, which is then one of the last used too.
    assert!(!is_on_screen(&mut app, "recent-filter-100"));
    app.click("starred-filter-100");
    frames(&mut app);
    assert_eq!(rows(&mut app), [1, 3]);
    assert!(is_on(&mut app, "starred-filter-100") && is_on_screen(&mut app, "recent-filter-100"));
    let viewed = store(&mut app, |store| store.viewed().unwrap());
    assert!(
        viewed
            .iter()
            .any(|(it, _)| *it == Viewed::Filter("100".into()))
    );

    app.click("toggle-filters");
    for _ in 0..2 {
        assert!(!is_on_screen(&mut app, "filters"));
        app.restart();
        frames(&mut app);
    }
    app.click("toggle-filters");
    assert!(is_on_screen(&mut app, "filters"));
}

#[gpui_kit::test]
fn only_some_spaces(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let text = "Only the spaces you copied are here";
    assert!(!has_label(&mut app, text));
    store(&mut app, |store| {
        jirst_core::sync::choose_spaces(store, &["AB".into()]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    frames(&mut app);
    app.click("filter-Open work items");
    frames(&mut app);
    assert!(has_label(&mut app, text));
}

#[gpui_kit::test]
fn answered_by_jira(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let query = "status was Done ORDER BY issuekey ASC";
    search(&mut app, query);
    let nothing = "Jira has to answer this, and there's no connection";
    assert!(has_label(&mut app, nothing));

    let fake = connect(&mut app, Fake::default());
    fake.pages.lock().unwrap().extend([
        Ok((vec![2, 4], Some("more".into()))),
        Ok((vec![2, 4], Some("more".into()))),
        Ok((vec![5, 99], None)),
    ]);
    search(&mut app, "ORDER BY created DESC");
    // The old rows stay until there is an answer.
    let to = view(&mut app);
    let search_for = Search {
        jql: query.into(),
        base: None,
    };
    app.window(|window, cx| to.update(cx, |view, cx| view.search(search_for, window, cx)));
    assert_eq!(rows(&mut app), [2, 4]);
    frames(&mut app);
    assert!(has_label(&mut app, "Jira answered this just now"));
    assert!(has_label(&mut app, "Only the first 2 are here"));
    app.window(|window, _| {
        let note = window.find_by_label("Jira answered this just now");
        assert_eq!(note.description(), Some("was"));
    });
    app.click("load-rest");
    frames(&mut app);
    assert_eq!(rows(&mut app), [2, 4, 5]);
    assert!(!has_label(&mut app, "Only the first 2 are here"));
    assert!(has_label(&mut app, "1 work item isn't copied yet"));

    // Offline the last answer is still there, also in another order.
    app.sync_says(SyncEvent::Offline);
    app.click("filter-All work items");
    search(&mut app, query);
    assert_eq!(rows(&mut app), [2, 4, 5]);
    app.click("sort-created");
    frames(&mut app);
    app.click("sort-created");
    frames(&mut app);
    assert_eq!(rows(&mut app), [5, 4, 2]);
    assert!(!is_on_screen(&mut app, "ask-again"));

    // What Jira refuses, in its own words.
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    let refused = ApiError::Refused {
        messages: vec!["No such value".into()],
        status: 400,
    };
    fake.pages.lock().unwrap().push_back(Err(refused));
    search(&mut app, "status was Doing");
    app.window(|window, _| {
        let nothing = window.find("nothing");
        assert_eq!(nothing.description(), Some("No such value"));
    });
}

#[gpui_kit::test]
fn cells(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    connect(&mut app, Fake::default())
        .columns
        .lock()
        .unwrap()
        .insert(
            None,
            Columns {
                fields: [
                    "issuekey", "summary", "status", "assignee", "labels", "created",
                ]
                .map(String::from)
                .into(),
                from: ColumnsFrom::Mine,
            },
        );
    app.click("filter-My open work items");
    search(&mut app, "issuekey = AB-2");
    let labels = |app: &mut TestApp| {
        (1..=6)
            .map(|column| {
                app.window(|window, _| {
                    let cell = window.find(cell_id(0, column));
                    cell.label().unwrap_or_default().to_string()
                })
            })
            .collect::<Vec<_>>()
    };
    let view = view(&mut app);
    view.update(app.cx, |view, cx| view.ask_columns(cx));
    frames(&mut app);
    let labels = labels(&mut app);
    assert_eq!(
        labels[..5],
        ["AB-2", "Check the roof", "x", "", "roof, check"]
    );
    assert!(labels[5].contains("2026"), "{}", labels[5]);
}

fn editable(app: &mut TestApp) -> Arc<Fake> {
    let form = vec![
        field("summary", "Summary", true, FieldKind::Text),
        field("labels", "Labels", false, FieldKind::Labels),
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
fn edit_a_cell(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    editable(&mut app);
    // Work type, key and then the summary of the newest one.
    click_cell(&mut app, 0, 3, Modifiers::none());
    assert!(is_on_screen(&mut app, "editing"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Draw two plans");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "editing"));
    assert!(has_label(&mut app, "Draw two plans"));
    let edit = &edits(&mut app)[0];
    assert!(
        serde_json::to_string(&edit.change)
            .unwrap()
            .contains("Draw two plans")
    );

    // With the keyboard, and Escape puts it back.
    press(&mut app, "down");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "editing"));
    type_text(&mut app, " now");
    // An answer that comes in doesn't take the text away.
    let to = view(&mut app);
    app.window(|_, cx| to.update(cx, |view, cx| view.run(cx)));
    frames(&mut app);
    assert!(is_on_screen(&mut app, "editing"));
    assert_eq!(edits(&mut app).len(), 1);
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "editing"));
    assert_eq!((edits(&mut app).len(), current(&mut app)), (1, Some(4)));

    // Tab saves it and goes to the next cell.
    press(&mut app, "enter");
    frames(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, "Call them back");
    press(&mut app, "tab");
    frames(&mut app);
    assert_eq!(edits(&mut app).len(), 2);
    press(&mut app, "enter");
    frames(&mut app);
    // That is the assignee.
    assert!(is_on_screen(&mut app, "floating"));
    press(&mut app, "escape");

    // Jira doesn't let anyone change when it was created.
    click_cell(&mut app, 0, 9, Modifiers::none());
    assert!(!is_on_screen(&mut app, "editing"));
}

#[gpui_kit::test]
fn rows_stay(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    editable(&mut app);
    app.click("filter-Open work items");
    frames(&mut app);
    search(&mut app, "resolution = Unresolved ORDER BY summary ASC");
    assert_eq!(rows(&mut app), [4, 5, 3]);
    click_cell(&mut app, 1, 3, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "A plan");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(rows(&mut app), [4, 5, 3]);
    assert!(has_label(&mut app, "A plan"));

    // Sync brings a new one, one that is done and one that is gone.
    store(&mut app, |store| {
        let done = json!({"summary": "Order panels", "resolution": {"id": "1", "name": "Done"}});
        let new = item(9, DOING, json!({"summary": "Buy a ladder"}));
        store.save_work_items(&[made(3, done), new]).unwrap();
        store.remove_work_items(&[4]).unwrap();
    });
    sync(&mut app, &[3, 4, 9]);
    assert_eq!(rows(&mut app), [4, 5, 3]);
    assert!(has_label(&mut app, "This work item is gone"));
    assert!(has_label(&mut app, "Refresh (1 new, 2 gone)"));
    app.click("refresh");
    frames(&mut app);
    assert_eq!(rows(&mut app), [5, 9]);
    // The keyboard is still at the same one.
    assert_eq!(current(&mut app), Some(5));
    assert!(!is_on_screen(&mut app, "refresh"));
}

#[gpui_kit::test]
fn sort(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let mut click = |id: &'static str| {
        app.click(id);
        frames(&mut app);
        (rows(&mut app), jql(&mut app))
    };
    let by = |ids: [u64; 5], jql: &str| (ids.to_vec(), jql.to_string());
    assert_eq!(
        click("sort-summary"),
        by([4, 2, 5, 1, 3], "ORDER BY summary ASC")
    );
    assert_eq!(
        click("sort-summary"),
        by([3, 1, 5, 2, 4], "ORDER BY summary DESC")
    );
    // Back to how the filter does it.
    assert_eq!(
        click("sort-summary"),
        by([5, 4, 3, 2, 1], "ORDER BY created DESC")
    );
    // That is down already, so it goes up first.
    assert_eq!(
        click("sort-created"),
        by([1, 2, 3, 4, 5], "ORDER BY created ASC")
    );

    // Another one with Shift.
    click("sort-status");
    app.window(|window, cx| window.click_with_modifiers("sort-summary", Modifiers::shift(), cx));
    frames(&mut app);
    assert_eq!(jql(&mut app), "ORDER BY status ASC, summary ASC");
    assert!(has_label(&mut app, "Summary, sorted up"));
    assert!(has_label(&mut app, "Status, sorted up"));
}

fn mine(fields: &[&str]) -> Columns {
    Columns {
        fields: fields.iter().map(|it| it.to_string()).collect(),
        from: ColumnsFrom::Mine,
    }
}

#[gpui_kit::test]
fn columns_of_mine(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    // Until Jira says something else.
    assert_eq!(columns(&mut app).len(), 11);
    let is_off = |app: &mut TestApp| {
        app.window(|window, _| window.find("configure-columns").disabled() == Some(true))
    };
    assert!(is_off(&mut app));
    let fake = Fake::default();
    let three = mine(&["issuekey", "summary", "labels"]);
    fake.columns.lock().unwrap().insert(None, three);
    fake.changing.lock().unwrap().extend([Ok(None), Ok(None)]);
    let fake = connect(&mut app, fake);
    assert!(!is_off(&mut app));
    assert_eq!(columns(&mut app), ["Key", "Summary", "Labels"]);
    // Jira can't sort by labels.
    assert!(has_label(&mut app, "Sort by Summary") && !has_label(&mut app, "Sort by Labels"));

    click_label(&mut app, "Labels column");
    click_label(&mut app, "Move to first");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Labels", "Key", "Summary"]);
    let sent = |fake: &Fake| fake.changes.lock().unwrap().last().cloned();
    let ids = |all: [&str; 3]| all.map(String::from).to_vec();
    let expected = SiteChange::MyColumns(ids(["labels", "issuekey", "summary"]));
    assert!(sent(&fake) == Some(expected));

    // In the dialog, with a search. Jira has them by the time it is asked again.
    let four = mine(&["labels", "issuekey", "summary", "priority"]);
    fake.columns.lock().unwrap().insert(None, four);
    app.click("configure-columns");
    frames(&mut app);
    click_label(&mut app, "Search fields");
    type_text(&mut app, "prio");
    assert!(!is_on_screen(&mut app, "choose-status"));
    app.click("choose-priority");
    click_label(&mut app, "Save");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Labels", "Key", "Summary", "Priority"]);

    // Jira refuses, so they go back.
    fake.changing
        .lock()
        .unwrap()
        .push_back(Err(ChangeError::Offline));
    click_label(&mut app, "Priority column");
    click_label(&mut app, "Hide column");
    frames(&mut app);
    assert_eq!(columns(&mut app).len(), 4);

    // The width is of this computer.
    let width =
        |app: &mut TestApp| app.window(|window, _| window.find("sort-summary").bounds().size.width);
    let was = width(&mut app);
    click_label(&mut app, "Summary column");
    click_label(&mut app, "Wider");
    frames(&mut app);
    assert!(width(&mut app) > was);
    let wide = width(&mut app);
    app.restart();
    frames(&mut app);
    assert_eq!(width(&mut app), wide);
}

#[gpui_kit::test]
fn restore_columns(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = Fake::default();
    let of_filter = Columns {
        fields: vec!["issuekey".into(), "labels".into()],
        from: ColumnsFrom::Filter("100".into()),
    };
    let answers = [(None, mine(&["summary"])), (Some("100".into()), of_filter)];
    fake.columns.lock().unwrap().extend(answers);
    fake.changing.lock().unwrap().extend([Ok(None), Ok(None)]);
    let fake = connect(&mut app, fake);
    app.click("starred-filter-100");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Key", "Labels"]);

    // Jira has no columns for it afterwards, so it shows those of the account.
    let mut now = fake.columns.lock().unwrap();
    now.insert(Some("100".into()), mine(&["summary"]));
    drop(now);
    app.click("configure-columns");
    frames(&mut app);
    app.click("restore-columns");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Summary"]);
    app.click("filter-All work items");
    frames(&mut app);
    fake.columns
        .lock()
        .unwrap()
        .insert(None, mine(&["issuekey"]));
    app.click("configure-columns");
    frames(&mut app);
    app.click("restore-columns");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Key"]);
    let changes = fake.changes.lock().unwrap();
    let expected = [
        SiteChange::FilterColumns {
            id: "100".into(),
            columns: None,
        },
        SiteChange::MyColumns(Vec::new()),
    ];
    assert!(*changes == expected);
}

#[gpui_kit::test]
fn columns_wait_until_jirst_knows_them(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = Fake::default();
    // A field that isn't copied yet has no place in the table.
    let three = mine(&["issuekey", "customfield_999", "summary", "labels"]);
    fake.columns.lock().unwrap().insert(None, three);
    fake.changing.lock().unwrap().push_back(Ok(None));
    let fake = connect(&mut app, fake);
    assert_eq!(columns(&mut app), ["Key", "Summary", "Labels"]);
    click_label(&mut app, "Labels column");
    click_label(&mut app, "Hide column");
    frames(&mut app);
    let kept = ["issuekey", "customfield_999", "summary"].map(String::from);
    let expected = SiteChange::MyColumns(kept.to_vec());
    assert!(*fake.changes.lock().unwrap() == [expected]);

    // Two that Jira refuses, the second one built on the first. It says what is there.
    fake.changing
        .lock()
        .unwrap()
        .extend([Err(ChangeError::Offline), Err(ChangeError::Offline)]);
    let two = mine(&["issuekey", "summary"]);
    fake.columns.lock().unwrap().insert(None, two);
    for name in ["Summary column", "Key column"] {
        click_label(&mut app, name);
        click_label(&mut app, "Move to last");
    }
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Key", "Summary"]);

    // Jira didn't say whether this filter has columns of its own.
    app.click("starred-filter-100");
    frames(&mut app);
    let is_off = app.window(|window, _| window.find("configure-columns").disabled() == Some(true));
    assert!(is_off);
}

#[gpui_kit::test]
fn columns_of_a_filter_and_mine_stay_apart(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = Fake::default();
    let of_filter = Columns {
        fields: vec!["issuekey".into(), "labels".into()],
        from: ColumnsFrom::Filter("100".into()),
    };
    let answers = [(None, mine(&["summary"])), (Some("100".into()), of_filter)];
    fake.columns.lock().unwrap().extend(answers);
    fake.changing.lock().unwrap().push_back(Ok(None));
    let fake = connect(&mut app, fake);
    app.click("starred-filter-100");
    frames(&mut app);
    app.click("configure-columns");
    frames(&mut app);
    let top = |app: &mut TestApp, id| app.window(|window, _| window.find(id).bounds().top());
    let was = top(&mut app, "choose-labels");
    // A row stays when its tick goes, so a second click undoes the first.
    app.click("choose-issuekey");
    assert_eq!(top(&mut app, "choose-labels"), was);
    app.click("choose-issuekey");
    app.click("columns-mine");
    app.click("columns-filter");
    app.click("choose-issuekey");
    // A change can't be left behind.
    let is_off = app.window(|window, _| window.find("columns-mine").disabled() == Some(true));
    assert!(is_off);
    click_label(&mut app, "Save");
    frames(&mut app);
    let expected = SiteChange::FilterColumns {
        id: "100".into(),
        columns: Some(vec!["labels".into()]),
    };
    assert!(*fake.changes.lock().unwrap() == [expected]);
}

#[gpui_kit::test]
fn moving_a_column_gives_a_filter_its_own(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = Fake::default();
    let answers = [None, Some("100".into())].map(|of| (of, mine(&["summary", "issuekey"])));
    fake.columns.lock().unwrap().extend(answers);
    fake.changing.lock().unwrap().push_back(Ok(None));
    let fake = connect(&mut app, fake);
    app.click("starred-filter-100");
    frames(&mut app);
    click_label(&mut app, "Key column");
    click_label(&mut app, "Move to first");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Key", "Summary"]);
    let expected = SiteChange::FilterColumns {
        id: "100".into(),
        columns: Some(vec!["issuekey".into(), "summary".into()]),
    };
    assert!(*fake.changes.lock().unwrap() == [expected]);
    // The defaults are for every other search.
    app.click("filter-All work items");
    frames(&mut app);
    assert_eq!(columns(&mut app), ["Summary", "Key"]);
}

#[gpui_kit::test]
fn someone_elses_filter(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = connect(&mut app, Fake::default());
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.all_work().unwrap();
        let search = Search {
            jql: "assignee = Ann".into(),
            base: Some(Base::Filter("101".into())),
        };
        view.update(cx, |view, cx| view.search(search, window, cx));
    });
    frames(&mut app);
    click_label(&mut app, "Key column");
    click_label(&mut app, "Move to first");
    frames(&mut app);
    for _ in 0..2 {
        assert_eq!(columns(&mut app)[0], "Key");
        app.restart();
        frames(&mut app);
    }
    assert!(fake.changes.lock().unwrap().is_empty());
    // Only for that filter.
    app.click("filter-All work items");
    frames(&mut app);
    assert_eq!(columns(&mut app)[0], "Work type");
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let items = (1..=300).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, items.collect());
    search(&mut app, "ORDER BY issuekey ASC");
    press(&mut app, "j");
    assert_eq!(current(&mut app), Some(1));
    press(&mut app, "j");
    press(&mut app, "down");
    press(&mut app, "k");
    assert_eq!(current(&mut app), Some(2));
    press(&mut app, "pagedown");
    frames(&mut app);
    assert!(current(&mut app).unwrap() > 8);
    press(&mut app, "ctrl-end");
    frames(&mut app);
    // The header and the first column are still there.
    assert!(is_on_screen(&mut app, "sort-issuetype"));
    press(&mut app, "space");
    let one = current(&mut app).unwrap();
    assert_eq!(ticked(&mut app), [one]);
    press(&mut app, "o");
    let open = with(&mut app, |shell, _, cx| shell.panel.read(cx).item());
    assert_eq!(open, Some(one));
}

#[gpui_kit::test]
fn menu_of_a_column_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    press(&mut app, "j");
    frames(&mut app);
    press(&mut app, "alt-down");
    frames(&mut app);
    press(&mut app, "down");
    press(&mut app, "down");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(has_label(&mut app, "Work type, sorted down"));
}

#[gpui_kit::test]
fn keys_stay_in_the_menu_of_a_column(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    search(&mut app, "ORDER BY issuekey ASC");
    click_cell(&mut app, 0, 9, Modifiers::default());
    let cell = |app: &mut TestApp| {
        let view = view(app);
        let column = app.cx.read(|cx| view.read(cx).table.read(cx).column(cx));
        (current(app), column)
    };
    let before = cell(&mut app);
    assert!(before.0.is_some());
    app.click("column-status");
    for key in ["pagedown", "end", "home", "pageup", "left", "right"] {
        press(&mut app, key);
        assert_eq!(cell(&mut app), before, "{key}");
    }
}

#[gpui_kit::test]
fn panel(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let open = |app: &mut TestApp| with(app, |shell, _, cx| shell.panel.read(cx).item());
    // The key.
    click_cell(&mut app, 0, 2, Modifiers::none());
    assert_eq!(open(&mut app), Some(5));
    assert!(is_on_screen(&mut app, "work-table"));
    press(&mut app, "down");
    frames(&mut app);
    assert_eq!(open(&mut app), Some(4));
    press(&mut app, "k");
    frames(&mut app);
    assert_eq!(open(&mut app), Some(5));
    // Escape closes it, and the keyboard is where it was.
    press(&mut app, "escape");
    frames(&mut app);
    assert_eq!((open(&mut app), current(&mut app)), (None, Some(5)));
    press(&mut app, "down");
    assert_eq!(current(&mut app), Some(4));
    assert_eq!(open(&mut app), None);
}

fn tick(app: &mut TestApp, row: usize) {
    app.window(|window, cx| window.click(("tick", row), cx));
    app.settle();
}

#[gpui_kit::test]
fn several(cx: &mut TestAppContext) {
    let items = (1..=1200).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, items.collect());
    search(&mut app, "issuekey <= AB-248 ORDER BY issuekey ASC");
    tick(&mut app, 1);
    assert_eq!(ticked(&mut app), [2]);
    assert!(is_on_screen(&mut app, "several"));
    click_cell(&mut app, 4, 3, Modifiers::shift());
    assert_eq!(ticked(&mut app), [2, 3, 4, 5]);
    assert!(has_label(&mut app, "4 selected"));
    // What was already ticked goes first.
    app.click("tick-all");
    assert_eq!(ticked(&mut app), [0u64; 0]);
    assert!(has_label(&mut app, "Select all 248"));
    app.click("tick-all");
    assert_eq!(ticked(&mut app).len(), 248);
    press(&mut app, "escape");
    assert_eq!(ticked(&mut app), [0u64; 0]);

    tick(&mut app, 0);
    tick(&mut app, 1);
    app.click("several-assign");
    assert!(is_on_screen(&mut app, "floating"));
    press(&mut app, "escape");
    app.click("several-clear");
    assert!(!is_on_screen(&mut app, "several"));

    search(&mut app, "ORDER BY issuekey ASC");
    app.click("tick-all");
    frames(&mut app);
    assert_eq!(ticked(&mut app).len(), 1000);
    // It says that these are not all of them.
    assert_eq!(app.window(|window, cx| window.notifications(cx).len()), 1);
}

#[gpui_kit::test]
fn nothing_found(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    search(&mut app, "assignee = Ann AND assignee is EMPTY");
    assert!(has_label(&mut app, "No work items match"));
    app.click("clear-filters");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 5);
    app.sync_says(SyncEvent::Progress { done: 1, total: 9 });
    frames(&mut app);
    assert!(has_label(
        &mut app,
        "Still copying. Some work items may be missing."
    ));
}

/// Goes to the query and types this instead.
fn type_query(app: &mut TestApp, text: &str) {
    app.click("mode-jql");
    let view = view(app);
    app.window(|window, cx| {
        let editor = view.read(cx).editor.clone();
        gpui_kit::Focusable::focus_handle(&editor, cx).focus(window, cx);
    });
    press(app, "secondary-a");
    type_text(app, text);
}

#[gpui_kit::test]
fn runs(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = connect(&mut app, Fake::default());
    // A mistake keeps the old results.
    type_query(&mut app, "status = = 3");
    press(&mut app, "enter");
    app.wait(TYPING);
    assert_eq!(rows(&mut app).len(), 5);
    let shown = view(&mut app);
    let text = |app: &mut TestApp| app.cx.read(|cx| shown.read(cx).search.jql.clone());
    assert_eq!(text(&mut app), "ORDER BY created DESC");

    // Jira gets a query when it is finished, and not before.
    type_query(&mut app, "status was Done ");
    app.wait(TYPING);
    assert!(fake.asked.lock().unwrap().is_empty());
    fake.pages.lock().unwrap().push_back(Ok((vec![2], None)));
    press(&mut app, "secondary-enter");
    frames(&mut app);
    assert_eq!(rows(&mut app), [2]);
}

#[gpui_kit::test]
fn runs_while_typing(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    type_query(&mut app, "assignee is EMPTY ");
    assert_eq!(rows(&mut app).len(), 5);
    app.wait(TYPING);
    frames(&mut app);
    assert_eq!(rows(&mut app), [5, 2]);
    // The field keeps the keyboard.
    type_text(&mut app, "ORDER BY created ASC ");
    app.wait(TYPING);
    frames(&mut app);
    assert_eq!(rows(&mut app), [2, 5]);
}

#[gpui_kit::test]
fn basic(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    for id in ["by-project", "by-issuetype", "by-status", "by-assignee"] {
        assert!(is_on_screen(&mut app, id), "{id}");
    }
    app.click("by-assignee");
    // "Current user" and "Unassigned" are at the top.
    press(&mut app, "down");
    press(&mut app, "down");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(jql(&mut app), "assignee is EMPTY ORDER BY created DESC");
    assert_eq!(rows(&mut app), [5, 2]);
    press(&mut app, "escape");

    // Any other field, which can go away again.
    app.click("more-fields");
    type_text(&mut app, "labels");
    press(&mut app, "enter");
    frames(&mut app);
    type_text(&mut app, "roof");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(rows(&mut app), [2]);
    app.click("remove-field");
    frames(&mut app);
    assert_eq!(rows(&mut app), [5, 2]);
    app.click("clear-all");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 5);

    // Jira looks for words.
    let fake = connect(&mut app, Fake::default());
    fake.pages.lock().unwrap().push_back(Ok((vec![1], None)));
    click_label(&mut app, "Search work items");
    type_text(&mut app, "boiler");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(rows(&mut app), [1]);
    assert_eq!(jql(&mut app), "text ~ \"boiler\" ORDER BY created DESC");
}

#[gpui_kit::test]
fn types_and_statuses_follow_the_space(cx: &mut TestAppContext) {
    let mut other = item(
        9,
        DOING,
        json!({"project": {"id": "2", "key": "CD", "name": "Beta"}}),
    );
    (other.key, other.space_key) = ("CD-9".into(), "CD".into());
    let mut items = five();
    items.push(other);
    let mut app = start(cx, items);
    store(&mut app, |store| {
        let spaces = [("1", "AB", "Alpha"), ("2", "CD", "Beta")];
        let spaces = spaces.map(|(id, key, name)| crate::testing::space(id, key, name));
        store.replace_references(RefKind::Space, &spaces).unwrap();
        // Another status that is called the same.
        let mut all = store.references(RefKind::Status).unwrap();
        let mut twin = all.iter().find(|it| it.id == "0").unwrap().clone();
        twin.id = "7".into();
        twin.json["id"] = "7".into();
        all.push(twin);
        store.replace_references(RefKind::Status, &all).unwrap();
        let there = json!({"status": {"id": "7", "name": "To do"}, "summary": "Draw a plan"});
        store.save_work_items(&[made(5, there)]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    sync(&mut app, &[5]);
    let offered = |app: &mut TestApp| {
        app.click("by-status");
        frames(app);
        let rows = crate::edit::tests::rows(app);
        press(app, "escape");
        rows
    };
    assert_eq!(offered(&mut app).len(), 3);
    search(&mut app, "project = AB ORDER BY created DESC");
    let rows = offered(&mut app);
    // The two of one name are one.
    assert_eq!(rows, ["Done", "To do"]);
    app.click("by-status");
    type_text(&mut app, "to do");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(self::rows(&mut app), [5, 4, 3]);
}

#[gpui_kit::test]
fn switch(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    search(
        &mut app,
        "assignee = Kim AND status = Done ORDER BY created ASC",
    );
    assert!(is_on_screen(&mut app, "by-status"));
    let was = (jql(&mut app), rows(&mut app));
    app.click("mode-jql");
    assert!(!is_on_screen(&mut app, "by-status"));
    app.click("mode-basic");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "by-status"));
    assert_eq!((jql(&mut app), rows(&mut app)), was);

    // What someone is still typing goes along.
    type_query(&mut app, "assignee = Ann ");
    app.click("mode-basic");
    frames(&mut app);
    assert_eq!(rows(&mut app), [4]);

    type_query(&mut app, "assignee = Ann OR assignee = Kim ");
    app.wait(TYPING);
    app.click("mode-basic");
    let text = "This query is too complex for Basic";
    assert!(has_label(&mut app, text) && !is_on_screen(&mut app, "by-status"));
    app.click("stay-in-jql");
    assert!(!has_label(&mut app, text));
    // It opens in JQL by itself, and someone who wants Basic gets it for the next one.
    app.click("filter-All work items");
    app.click("mode-basic");
    search(&mut app, "assignee = Ann OR assignee = Kim");
    assert!(!is_on_screen(&mut app, "by-status"));
    app.click("filter-All work items");
    assert!(is_on_screen(&mut app, "by-status"));
}

/// Chooses something from the menu "Export", and saves it as `name`.
fn export(app: &mut TestApp, what: &str, name: &str) -> std::path::PathBuf {
    app.click("export");
    click_label(app, what);
    save_as(app, name)
}

fn save_as(app: &mut TestApp, name: &str) -> std::path::PathBuf {
    let path = app.dir.path().join(name);
    let to = path.clone();
    app.cx.simulate_new_path_selection(move |_| Some(to));
    frames(app);
    path
}

fn lines(path: &std::path::Path) -> Vec<String> {
    let file = std::fs::read_to_string(path).unwrap();
    let file = file.strip_prefix('\u{feff}').unwrap();
    file.lines().map(String::from).collect()
}

#[gpui_kit::test]
fn export_choices(cx: &mut TestAppContext) {
    let mut items = five();
    items[0].fields["summary"] = json!("=HYPERLINK(1)");
    let mut app = start(cx, items);
    search(&mut app, "ORDER BY issuekey ASC");
    let these = lines(&export(&mut app, export::THESE, "these.csv"));
    let head = "Work type,Key,Summary,Assignee,Reporter,Priority,Status,Resolution,Created,\
                Updated,Due date";
    assert_eq!((&*these[0], these.len()), (head, 6));
    assert!(
        these[1].contains(",AB-1,'=HYPERLINK(1),Kim,"),
        "{}",
        these[1]
    );
    assert!(has_label(&mut app, "Export"));

    let all = lines(&export(&mut app, export::ALL, "all.csv"));
    assert_eq!(all[0], format!("{head},Images,Labels,Space"));
    assert!(all[2].contains("\"roof, check\""), "{}", all[2]);

    tick(&mut app, 3);
    tick(&mut app, 1);
    app.click("export");
    assert!(has_label(&mut app, "Only the 2 selected"));
    click_label(&mut app, "More in browser");
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/issues/?jql=ORDER+BY+issuekey+ASC"), "{url}");
    let some = lines(&export(&mut app, export::THESE, "some.csv"));
    assert_eq!(some.len(), 3);
    assert!(some[1].contains("AB-2") && some[2].contains("AB-4"));

    // Also from the palette.
    press(&mut app, "secondary-k");
    type_text(&mut app, "export");
    let label = "Export to CSV, these columns, Only the 2 selected";
    assert!(has_label(&mut app, label));
    press(&mut app, "enter");
    let path = save_as(&mut app, "palette.csv");
    assert_eq!(lines(&path), some);
}

#[gpui_kit::test]
fn export_file(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let named = |app: &mut TestApp| {
        let view = view(app);
        app.cx.read(|cx| view.read(cx).file_name(cx))
    };
    let today = Utc::now().date_naive();
    assert_eq!(named(&mut app), format!("All work items {today}.csv"));
    store(&mut app, |store| {
        let odd = filter("100", "Of: Kim/Ann", "assignee = Kim", true, true);
        store.replace_references(RefKind::Filter, &[odd]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    frames(&mut app);
    app.click("starred-filter-100");
    frames(&mut app);
    assert_eq!(named(&mut app), format!("Of_ Kim_Ann {today}.csv"));

    let long = "é".repeat(200);
    store(&mut app, |store| {
        let long = filter("100", &long, "assignee = Kim", true, true);
        store.replace_references(RefKind::Filter, &[long]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    frames(&mut app);
    assert!(named(&mut app).ends_with(&format!("é {today}.csv")));
    // Of another query it isn't the name.
    let to = view(&mut app);
    app.window(|window, cx| {
        to.update(cx, |it, cx| it.change_query("assignee = Ann", window, cx));
    });
    frames(&mut app);
    assert_eq!(named(&mut app), format!("Work items {today}.csv"));

    // A name without an ending, and the second time that file is there.
    export(&mut app, export::THESE, "Acme B.V");
    let first = app.dir.path().join("Acme B.V.csv");
    assert_eq!(lines(&first).len(), 2);
    std::fs::write(&first, "mine").unwrap();
    export(&mut app, export::THESE, "Acme B.V");
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "mine");
    let said = |app: &mut TestApp| app.window(|window, cx| window.notifications(cx).len());
    let before = said(&mut app);

    // Someone cancels.
    app.click("export");
    click_label(&mut app, export::THESE);
    let view = view(&mut app);
    assert!(app.cx.read(|cx| view.read(cx).export.is_some()));
    app.cx.simulate_new_path_selection(|_| None);
    frames(&mut app);
    assert!(app.cx.read(|cx| view.read(cx).export.is_none()));
    assert_eq!(said(&mut app), before);

    // What can't be written leaves nothing behind.
    let files = app.files().len();
    export(&mut app, export::THESE, "gone/a.csv");
    assert_eq!(said(&mut app), before + 1);
    assert_eq!(app.files().len(), files);
}

#[gpui_kit::test]
fn export_progress(cx: &mut TestAppContext) {
    let items = (1..=1200).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, items.collect());
    app.click("export");
    click_label(&mut app, export::THESE);
    let to = view(&mut app);
    let progress = |app: &mut TestApp| {
        app.cx
            .read(|cx| to.read(cx).export.as_ref().unwrap().progress.clone())
    };
    let now = progress(&mut app);
    // Nothing to stop while someone chooses where.
    app.wait(Duration::from_millis(100));
    assert!(!is_on_screen(&mut app, "stop-export"));
    now.is_going.store(true, Relaxed);
    app.wait(Duration::from_millis(100));
    assert!(has_label(&mut app, "Getting work items from Jira"));
    now.total.store(10_000, Relaxed);
    now.done.store(4_200, Relaxed);
    app.wait(Duration::from_millis(100));
    assert!(has_label(&mut app, "Writing 4,200 of 10,000"));
    // Everything else goes on.
    click_cell(&mut app, 0, 2, Modifiers::default());
    app.click("stop-export");
    assert!(has_label(&mut app, "Stopping…"));
    let path = save_as(&mut app, "stopped.csv");
    assert!(!path.exists());
    assert!(
        !app.files()
            .iter()
            .any(|it| it.extension() == Some("part".as_ref()))
    );
    assert!(!is_on_screen(&mut app, "stop-export"));
    let path = export(&mut app, export::THESE, "whole.csv");
    assert_eq!(lines(&path).len(), 1201);
}

#[gpui_kit::test]
fn export_loads_the_rest(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    let fake = connect(&mut app, Fake::default());
    type Page = Result<(Vec<u64>, Option<String>), ApiError>;
    let answers = |pages: Vec<Page>| {
        fake.pages.lock().unwrap().extend(pages);
    };
    let first = || Ok((vec![2, 4], Some("more".into())));
    answers(vec![first()]);
    search(&mut app, "status was Done ORDER BY issuekey ASC");
    assert!(has_label(&mut app, "Only the first 2 are here"));

    // These messages stay, over the button.
    let close = |app: &mut TestApp| {
        app.click("close-note");
        app.wait(Duration::from_secs(1));
        assert_eq!(app.window(|window, cx| window.notifications(cx).len()), 0);
    };
    // Half of them would look like all of them.
    answers(vec![first(), Err(ApiError::Offline)]);
    assert!(!export(&mut app, export::THESE, "half.csv").exists());
    assert_eq!(app.window(|window, cx| window.notifications(cx).len()), 1);
    close(&mut app);

    answers(vec![first(), Ok((vec![99, 5], None))]);
    let all = lines(&export(&mut app, export::THESE, "all.csv"));
    assert_eq!(all.len(), 5);
    assert!(
        all[3].contains(",99,This work item isn't copied,"),
        "{}",
        all[3]
    );
    assert!(all[4].contains(",AB-5,"));
    close(&mut app);

    // The same when they are here already: 99 stays where it was. One that is deleted goes.
    answers(vec![Ok((vec![2, 99, 5, 4], None))]);
    search(&mut app, "status was Doing ORDER BY issuekey ASC");
    store(&mut app, |store| store.remove_work_items(&[5]).unwrap());
    let all = lines(&export(&mut app, export::THESE, "here.csv"));
    let keys: Vec<_> = all[1..]
        .iter()
        .map(|it| it.split(',').nth(1).unwrap())
        .collect();
    assert_eq!(keys, ["AB-2", "99", "AB-4"]);
    close(&mut app);

    answers(vec![first()]);
    search(&mut app, "status was Done ORDER BY issuekey ASC");
    // Selected rows are all here.
    tick(&mut app, 0);
    app.sync_says(SyncEvent::Offline);
    assert_eq!(lines(&export(&mut app, export::THESE, "one.csv")).len(), 2);
    tick(&mut app, 0);
    let to = view(&mut app);
    let why_not = app.cx.read(|cx| to.read(cx).why_not_exported(cx));
    assert!(why_not.unwrap().contains("no connection"));
}

#[gpui_kit::test]
fn copy_rows(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    search(&mut app, "ORDER BY issuekey ASC");
    let copied = |app: &mut TestApp| {
        press(app, "secondary-c");
        app.cx.read_from_clipboard().unwrap().text().unwrap()
    };
    click_cell(&mut app, 1, 9, Modifiers::default());
    let link = "https://example.atlassian.net/browse";
    let second = format!("AB-2 Check the roof {link}/AB-2");
    assert_eq!(copied(&mut app), second);
    tick(&mut app, 3);
    tick(&mut app, 1);
    let both = format!("{second}\nAB-4 Call back {link}/AB-4");
    assert_eq!(copied(&mut app), both);
}

#[gpui_kit::test]
fn a_row_in_a_tab(cx: &mut TestAppContext) {
    let mut app = start(cx, five());
    editable(&mut app);
    click_cell(&mut app, 0, 3, Modifiers::none());
    press(&mut app, "escape");
    press(&mut app, "secondary-enter");
    frames(&mut app);
    let all = crate::window_tabs::tests::tabs(&mut app);
    assert!(all.len() == 2 && all[0].starts_with('*'), "{all:?}");
    // The same with the mouse.
    let keys = app.cx.update(|cx| Modifiers::secondary_key(cx));
    click_cell(&mut app, 1, 1, keys);
    assert_eq!(crate::window_tabs::tests::tabs(&mut app).len(), 3);
}
