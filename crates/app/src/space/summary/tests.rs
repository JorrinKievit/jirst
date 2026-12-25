use std::sync::Arc;

use chrono::TimeDelta;
use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};
use jirst_core::{
    edits::Person,
    log::{Entry, Logged},
    model::WorkItem,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    all_work::tests::frames,
    board::tests::{DOING, DONE, TO_DO, changed, has_label, is_on_screen, item, news, store},
    edit::tests::with,
    space::list::tests::{open, rows, six, start as start_list},
    testing::TestApp,
};

/// Everything that sync asks the history for.
const ALL: [&str; 16] = [
    "status",
    "resolution",
    "timeoriginalestimate",
    "timeestimate",
    "timespent",
    "fixVersions",
    "child",
    "assignee",
    "priority",
    "duedate",
    "issuetype",
    "summary",
    "components",
    "labels",
    "attachment",
    "project",
];

fn screen() -> Screen {
    Screen::Summary {
        space: "1".into(),
        board: Some("10".into()),
    }
}

fn start(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = start_list(cx, items);
    resize(&mut app, 1400., 2400.);
    open(&mut app, screen());
    app
}

fn resize(app: &mut TestApp, width: f32, height: f32) {
    let size = size(px(width), px(height));
    app.cx.simulate_window_resize(app.handle, size);
    frames(app);
}

fn view(app: &mut TestApp) -> Entity<Summary> {
    with(app, |shell, _, _| {
        shell.screens.view().unwrap().downcast().unwrap()
    })
}

fn label(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    app.window(|window, _| window.find(id).label().unwrap_or_default().to_string())
}

fn chart(app: &mut TestApp, of: fn(&Summary) -> &Entity<ChartState>) -> String {
    let view = view(app);
    let id = app.cx.read(|cx| of(view.read(cx)).entity_id());
    label(app, ("chart", id))
}

fn here(app: &mut TestApp) -> Screen {
    with(app, |shell, _, _| {
        shell.screens.here.clone().unwrap().screen
    })
}

fn click(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    app.window(|window, cx| window.click(id, cx));
    app.settle();
}

/// Changes the status of a work item, so many minutes ago.
fn entry(id: u64, minutes: i64, to: usize) -> Entry {
    Entry {
        id,
        at: Utc::now() - TimeDelta::minutes(minutes),
        by: Some(Arc::new(Person {
            id: "kim".into(),
            name: "Kim".into(),
            email: None,
        })),
        field: Logged::Status,
        from: None,
        to: Some(to.to_string()),
    }
}

fn save(app: &mut TestApp, all: &[(u64, Vec<Entry>)], fields: &[&str]) {
    let fields: Vec<String> = fields.iter().map(|it| it.to_string()).collect();
    store(app, |store| {
        let all = all.iter().map(|(id, it)| (*id, Utc::now(), it.clone()));
        let all: Vec<_> = all.collect();
        store.save_log(&all, &fields).unwrap();
    });
    let ids: Vec<u64> = all.iter().map(|it| it.0).collect();
    news(app, changed(&ids));
    frames(app);
}

#[gpui_kit::test]
fn shows_without_a_connection(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    for part in [
        "statuses",
        "priorities",
        "types",
        "people",
        "epics",
        "lately",
    ] {
        assert!(is_on_screen(&mut app, part), "{part}");
    }
    assert!(!is_on_screen(&mut app, "related-spaces"));
    assert_eq!(label(&mut app, ("note", 0usize)), "Not complete yet");

    // Once all of it is here, it says nothing about that.
    let all: Vec<_> = (1..=6).map(|id| (id, Vec::new())).collect();
    save(&mut app, &all, &ALL);
    assert!(!is_on_screen(&mut app, ("note", 0usize)));
    // Something that changed since has more to tell.
    let mut again = six().remove(1);
    again.updated = Utc::now() + TimeDelta::minutes(1);
    store(&mut app, |store| store.save_work_items(&[again]).unwrap());
    news(&mut app, changed(&[2]));
    frames(&mut app);
    assert_eq!(label(&mut app, ("note", 0usize)), "Not complete yet");
}

#[gpui_kit::test]
fn click_a_number(cx: &mut TestAppContext) {
    let done = |id: u64, at: &str| {
        item(
            id,
            DONE,
            json!({"statuscategorychangedate": at, "resolutiondate": at}),
        )
    };
    let mut items = six();
    items.extend([
        done(7, &Utc::now().to_rfc3339()),
        done(8, &Utc::now().to_rfc3339()),
        done(9, "2020-01-01T10:00:00Z"),
    ]);
    let mut app = start(cx, items);
    let title = "2 completed in the last 7 days";
    assert_eq!(label(&mut app, "completed"), title);
    app.click("completed");
    frames(&mut app);
    let Screen::SpaceList { only, board, .. } = here(&mut app) else {
        panic!("not in the list");
    };
    let only = only.unwrap();
    assert_eq!((&*only.0, board.as_deref()), (title, Some("10")));
    let mut shown = rows(&mut app);
    shown.sort();
    assert_eq!(shown, ["7", "8"]);
    app.click("clear-only");
    frames(&mut app);
    assert!(rows(&mut app).len() > 5);

    // The other parts too, and nothing for a zero.
    open(&mut app, screen());
    app.click("due");
    assert_eq!(here(&mut app), screen());
    click(&mut app, ("epic-children", 0usize));
    frames(&mut app);
    let Screen::SpaceList { only, .. } = here(&mut app) else {
        panic!("not in the list");
    };
    assert_eq!(only, Some(("2 work items in AB-1".into(), vec![2, 3])));
    open(&mut app, screen());
    click(&mut app, ("epic", 0usize));
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(1));
}

#[gpui_kit::test]
fn what_happened_lately(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let first: Vec<Entry> = (1..=30)
        .map(|at| entry(at, 100 - at as i64, DOING))
        .collect();
    save(&mut app, &[(2, first), (3, vec![entry(40, 5, DONE)])], &ALL);
    assert_eq!(
        label(&mut app, ("change", 0usize)),
        "Kim changed the status to Done, AB-3 Order panels, 5 min ago"
    );
    assert!(label(&mut app, ("change", 1usize)).ends_with("AB-2 Fix the roof, 1 h ago"));
    assert!(
        is_on_screen(&mut app, ("change", 19usize)) && !is_on_screen(&mut app, ("change", 20usize))
    );
    app.click("more-changes");
    frames(&mut app);
    assert!(
        is_on_screen(&mut app, ("change", 30usize)) && !is_on_screen(&mut app, ("change", 31usize))
    );
    assert!(!is_on_screen(&mut app, "more-changes"));
    click(&mut app, ("change", 0usize));
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(3));
}

#[gpui_kit::test]
fn nothing_yet(cx: &mut TestAppContext) {
    let mut app = start(cx, Vec::new());
    assert_eq!(label(&mut app, "nothing"), "No work items yet");
    app.click("create-here");
    frames(&mut app);
    assert!(with(&mut app, |shell, _, _| shell.creating.is_some()));
}

#[gpui_kit::test]
fn numbers_for_a_screen_reader(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let text = chart(&mut app, |it| &it.pie);
    assert_eq!(text, "Status overview: To do 4, Doing 1");
    let text = chart(&mut app, |it| &it.bars);
    assert_eq!(text, "Priorities: x 6");
    assert_eq!(label(&mut app, ("types", 0usize)), "Story: 3, 50%");
    assert_eq!(label(&mut app, ("people", 0usize)), "Kim: 1, 20%");
    assert_eq!(label(&mut app, ("people", 1usize)), "Unassigned: 4, 80%");
    assert_eq!(
        label(&mut app, ("epic-children", 0usize)),
        "AB-1: 1 to do, 1 in progress, 0 done"
    );
    assert_eq!(
        label(&mut app, ("epic-children", 1usize)),
        "AB-6: No child items"
    );
}

#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let place = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().origin)
    };
    let is_beside = |app: &mut TestApp, a, b| place(app, a).y == place(app, b).y;
    assert!(is_beside(&mut app, "completed", "due"));
    assert!(is_beside(&mut app, "statuses", "priorities"));
    resize(&mut app, 900., 2400.);
    assert!(is_beside(&mut app, "completed", "updated"));
    assert!(is_beside(&mut app, "created", "due"));
    assert!(place(&mut app, "completed").y < place(&mut app, "created").y);
    assert_eq!(
        place(&mut app, "statuses").x,
        place(&mut app, "priorities").x
    );
}

#[gpui_kit::test]
fn filters(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let filter = |app: &mut TestApp, field: &str, test: Test| {
        let view = view(app);
        let field = field.to_string();
        let bar = app.cx.read(|cx| view.read(cx).bar.clone());
        app.window(|_, cx| {
            bar.update(cx, |_, cx| {
                cx.emit(FilterChanged(FieldFilter { field, test }));
            });
        });
        app.settle();
        frames(app);
    };
    let of = |name: &str| {
        let ids = vec![name.to_lowercase()];
        Test::Any(vec![Some(Choice {
            name: name.into(),
            ids,
        })])
    };
    filter(&mut app, "assignee", of("Kim"));
    assert_eq!(label(&mut app, ("types", 0usize)), "Story: 1, 100%");
    assert_eq!(label(&mut app, "updated"), "1 updated in the last 7 days");
    let month = Test::Last {
        amount: 1,
        unit: 'M',
    };
    filter(&mut app, DATES, month);
    assert_eq!(label(&mut app, "updated"), "1 updated in the last month");
    filter(&mut app, "assignee", of("Nobody here"));
    assert!(is_on_screen(&mut app, "gone"));
    filter(&mut app, "assignee", of("Kim"));
    filter(&mut app, "status", of("2"));
    assert_eq!(label(&mut app, "nothing"), "No work items match");
    app.click("clear-here");
    frames(&mut app);
    assert_eq!(label(&mut app, "updated"), "6 updated in the last 7 days");

    // The dates have no "Empty".
    app.click("by-dates");
    frames(&mut app);
    app.click("mode");
    frames(&mut app);
    assert!(has_label(&mut app, "This week") && !has_label(&mut app, "Empty"));
}

fn press(app: &mut TestApp, key: &str) {
    app.window(|window, cx| window.press(key, cx));
    app.settle();
}

/// The part and row that have the keyboard. All of the row has to be in view.
fn focused(app: &mut TestApp, row: &'static str) -> Option<(&'static str, usize)> {
    let view = view(app);
    // Without another frame, because nobody asks for one after a key.
    app.peek(|window, cx| {
        let here = view.read(cx).stops.here;
        if let Some((_, at)) = here {
            let screen = window.find("summary-parts").bounds();
            let place = window.find((row, at)).bounds();
            assert!(place.top() >= screen.top() && place.bottom() <= screen.bottom());
        }
        here
    })
}

#[gpui_kit::test]
fn arrow_keys_go_through_a_part(cx: &mut TestAppContext) {
    let mut app = start(cx, six());
    let entries = (1..=15).map(|at| entry(at, 100 - at as i64, DOING));
    save(&mut app, &[(2, entries.collect())], &ALL);
    // So low that the last part is out of sight.
    resize(&mut app, 1400., 500.);
    let part = |app: &mut TestApp| {
        let view = view(app);
        app.peek(|_, cx| view.read(cx).stops.here.map(|it| it.0))
    };
    for _ in 0..40 {
        if part(&mut app) == Some("changes") {
            break;
        }
        press(&mut app, "tab");
    }
    assert_eq!(focused(&mut app, "change"), Some(("changes", 0)));
    press(&mut app, "up");
    assert_eq!(focused(&mut app, "change"), Some(("changes", 0)));
    press(&mut app, "end");
    assert_eq!(focused(&mut app, "change"), Some(("changes", 14)));
    press(&mut app, "up");
    press(&mut app, "up");
    press(&mut app, "down");
    assert_eq!(focused(&mut app, "change"), Some(("changes", 13)));

    // The part is one stop, and keeps its place.
    press(&mut app, "shift-tab");
    assert_eq!(focused(&mut app, "people"), Some(("people", 0)));
    press(&mut app, "tab");
    assert_eq!(focused(&mut app, "change"), Some(("changes", 13)));
    press(&mut app, "home");
    press(&mut app, "enter");
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(2));
}

/// Too many statuses for the colours of a chart.
#[gpui_kit::test]
fn many_statuses(cx: &mut TestAppContext) {
    let status = |id: u64| -> Value {
        json!({"status": {"id": (100 + id).to_string(), "name": format!("Status {id:02}")}})
    };
    let items = (1..=10).map(|id| item(id, TO_DO, status(id))).collect();
    let mut app = start(cx, items);
    let text = chart(&mut app, |it| &it.pie);
    assert!(text.ends_with("Status 07 1, Other 3"), "{text}");
}
