use std::{sync::Arc, time::Duration};

use gpui_kit::{
    MouseButton, Pixels, Point, TestAppContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    ask::{FieldKind, FormField},
    forms::May,
    model::WorkItem,
    site_changes::ChangeError,
    store::Store,
    sync::SyncEvent,
};
use serde_json::Value;

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, changed, click_label, has_label, is_on_screen, item, news, press,
        settings, start, store, type_text,
    },
    create::tests::{dialog, know, new_ones, story},
    edit::tests::{Fake, edits, field, jira, rows, with},
    testing::{TestApp, space},
};

const START: &str = "customfield_30";
const SPRINT: &str = "customfield_31";

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// March 2030 starts on a Friday, and has five weeks.
fn march(day: u32) -> String {
    format!("2030-03-{day:02}")
}

fn dated(id: u64, status: usize, start: &str, due: &str) -> WorkItem {
    let or_null = |text: &str| match text {
        "" => Value::Null,
        text => json!(text),
    };
    item(
        id,
        status,
        json!({START: or_null(start), DUE: or_null(due)}),
    )
}

fn save(store: &mut Store, kind: RefKind, all: Vec<Value>) {
    let mut now = store.references(kind).unwrap();
    now.extend(all.into_iter().map(|json| Reference {
        kind,
        id: id_of(&json["id"]),
        name: json["name"].as_str().unwrap().into(),
        json,
    }));
    store.replace_references(kind, &now).unwrap();
}

fn dates_on(mut form: Vec<FormField>) -> Vec<FormField> {
    form.push(field(DUE, "Due date", false, FieldKind::Date));
    form.push(field(START, "Start date", false, FieldKind::Date));
    form
}

/// The calendar of a space with these work items, in March 2030.
fn open_with(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let custom = "com.atlassian.jira.plugin.system.customfieldtypes:datepicker";
        let sprint = "com.pyxis.greenhopper.jira:gh-sprint";
        save(
            store,
            RefKind::Field,
            vec![
                json!({"id": START, "name": "Startdatum", "untranslatedName": "Start date",
                    "schema": {"custom": custom, "type": "date"}}),
                json!({"id": DUE, "name": "Due date", "schema": {"type": "date"}}),
                json!({"id": SPRINT, "name": "Sprint", "schema": {"custom": sprint}}),
                json!({"id": "priority", "name": "Priority", "schema": {"system": "priority"}}),
            ],
        );
        know(store, "1", dates_on(story()), &May::everything());
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    app.click("tab-calendar");
    act(&mut app, |it, _, cx| it.show_month(day("2030-03-01"), cx));
    app
}

fn act<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Calendar, &mut Window, &mut Context<Calendar>) -> R,
) -> R {
    let shell = app.shell();
    let calendar = app.cx.read(|cx| shell.read(cx).calendar(cx).unwrap());
    let done = app.window(|window, cx| calendar.update(cx, |it, cx| act(it, window, cx)));
    app.settle();
    done
}

fn label(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    app.window(|window, _| window.find(id).label().unwrap().to_string())
}

fn center(app: &mut TestApp, id: &str) -> Point<Pixels> {
    let id = SharedString::from(id.to_string());
    app.window(|window, _| window.find(id).bounds().center())
}

fn drag(app: &mut TestApp, from: &str, to: &str) {
    let (from, to) = (center(app, from), center(app, to));
    app.window(|window, cx| window.drag(from, to, cx));
    app.settle();
}

/// Takes something and holds it there.
fn hold(app: &mut TestApp, from: &str, to: Point<Pixels>) {
    let from = center(app, from);
    app.window(|window, cx| {
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(
            from + gpui_kit::point(px(5.), px(0.)),
            Some(MouseButton::Left),
            cx,
        );
        window.pointer_move(to, Some(MouseButton::Left), cx);
    });
    app.settle();
}

fn let_go(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    app.settle();
}

/// The changed fields that wait, such as `1 duedate 2030-03-14`.
fn changes(app: &mut TestApp) -> Vec<String> {
    let all = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::Field { field, to, .. } => {
            let to = to.as_str().unwrap_or("-");
            Some(format!("{} {field} {to}", edit.item))
        }
        _ => None,
    });
    all.collect()
}

fn dates_of(app: &mut TestApp, entry: Entry) -> Option<String> {
    act(app, |it, _, cx| {
        it.refresh(cx);
        let (start, end) = it.dates(&entry)?;
        let start = start.map_or("-".into(), |it| it.to_string());
        Some(format!("{start} {end}"))
    })
}

fn month_on_screen(app: &mut TestApp) -> String {
    label(app, "month")
}

#[gpui_kit::test]
fn only_with_a_due_date(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "2030-03-05", "2030-03-07"),
        dated(2, TO_DO, "2030-03-05", ""),
    ];
    let mut app = open_with(cx, items);
    assert!(is_on_screen(&mut app, "item-1") && !is_on_screen(&mut app, "item-2"));
    app.click("unscheduled-work");
    assert!(is_on_screen(&mut app, "unscheduled-2") && !is_on_screen(&mut app, "unscheduled-1"));
}

#[gpui_kit::test]
fn drag_to_a_day(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "", &march(5)),
        dated(2, TO_DO, &march(12), &march(14)),
    ];
    let mut app = open_with(cx, items);
    drag(&mut app, "item-1", "day-2030-03-07");
    // It is there right away.
    let on = |app: &mut TestApp, id: &str| center(app, id);
    let there = on(&mut app, "item-1").x - on(&mut app, "day-2030-03-07").x;
    assert!(there.abs() < px(3.), "{there:?}");
    assert_eq!(changes(&mut app), ["1 duedate 2030-03-07"]);

    // From its middle day, so all of it moves by a week and a day.
    drag(&mut app, "item-2", "day-2030-03-21");
    let both = ["2 duedate 2030-03-22", "2 customfield_30 2030-03-20"];
    assert_eq!(changes(&mut app)[1..], both);

    drag(&mut app, "end-item-2", "day-2030-03-23");
    assert_eq!(
        dates_of(&mut app, Entry::Item(2)).unwrap(),
        "2030-03-20 2030-03-23"
    );
    // An edge stops at the other one.
    drag(&mut app, "start-item-2", "day-2030-03-30");
    assert_eq!(
        dates_of(&mut app, Entry::Item(2)).unwrap(),
        "2030-03-23 2030-03-23"
    );
    // Pulling at the left edge gives a start date.
    drag(&mut app, "start-item-1", "day-2030-03-04");
    assert_eq!(
        dates_of(&mut app, Entry::Item(1)).unwrap(),
        "2030-03-04 2030-03-07"
    );

    // Escape puts it back.
    let before = changes(&mut app);
    let to = center(&mut app, "day-2030-03-28");
    hold(&mut app, "item-1", to);
    assert!(act(&mut app, |it, _, _| it.hand.is_some()));
    press(&mut app, "escape");
    let_go(&mut app, to);
    assert!(act(&mut app, |it, _, _| it.hand.is_none()));
    // And so does something else that takes the window.
    hold(&mut app, "item-1", to);
    act(&mut app, |it, window, cx| it.put_down(window, cx));
    let_go(&mut app, to);
    assert_eq!(changes(&mut app), before);
}

#[gpui_kit::test]
fn next_month_while_dragging(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![dated(1, TO_DO, "", &march(5))]);
    let bounds = act(&mut app, |it, _, _| it.bounds.get());
    let edge = Point::new(
        bounds.right() - px(8.),
        center(&mut app, "day-2030-03-13").y,
    );
    hold(&mut app, "item-1", edge);
    app.wait(Duration::from_millis(550));
    assert_eq!(month_on_screen(&mut app), "March 2030");
    app.wait(Duration::from_millis(100));
    assert_eq!(month_on_screen(&mut app), "April 2030");
    // It goes on as long as it is there.
    app.wait(Duration::from_millis(600));
    assert_eq!(month_on_screen(&mut app), "May 2030");
    let to = center(&mut app, "day-2030-05-15");
    app.window(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    app.settle();
    app.wait(Duration::from_secs(2));
    assert_eq!(month_on_screen(&mut app), "May 2030");
    let_go(&mut app, to);
    assert_eq!(changes(&mut app), ["1 duedate 2030-05-15"]);
}

#[gpui_kit::test]
fn create_on_a_day(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![]);
    app.click("day-2030-03-13");
    assert_eq!(label(&mut app, "new-dates"), "Due 13 Mar 2030");
    press(&mut app, "enter");
    assert!(new_ones(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "no-summary"));
    type_text(&mut app, "Call the printer");
    press(&mut app, "enter");
    let new = new_ones(&mut app);
    let [(id, made)] = &new[..] else {
        panic!("{}", new.len())
    };
    assert_eq!(made.fields[DUE], "2030-03-13");
    assert_eq!(made.fields["summary"], "Call the printer");
    assert!(made.fields.get(START).is_none());
    let bar = label(&mut app, SharedString::from(format!("item-{id}")));
    assert!(bar.starts_with("New Call the printer"), "{bar}");
    assert!(!is_on_screen(&mut app, "calendar-popup"));

    // Over several days, also backwards.
    drag(&mut app, "day-2030-03-21", "day-2030-03-19");
    assert_eq!(label(&mut app, "new-dates"), "19 – 21 Mar 2030");
    type_text(&mut app, "Paint");
    // Another day, and what is typed goes along.
    app.click("day-2030-03-27");
    assert_eq!(label(&mut app, "new-dates"), "Due 27 Mar 2030");
    drag(&mut app, "day-2030-03-04", "day-2030-03-05");
    assert_eq!(label(&mut app, "new-dates"), "4 – 5 Mar 2030");
    let typed = act(&mut app, |it, _, cx| match &it.popup {
        Some(Popup::New(adding)) => adding.summary.read(cx).value().to_string(),
        _ => String::new(),
    });
    assert_eq!(typed, "Paint");
    app.click("add-new");
    let new = new_ones(&mut app);
    let (_, made) = &new[1];
    assert_eq!(made.fields["summary"], "Paint");
    assert_eq!(
        (&made.fields[START], &made.fields[DUE]),
        (&json!("2030-03-04"), &json!("2030-03-05"))
    );

    // It is still there after something else opened.
    let typed = |app: &mut TestApp| {
        act(app, |it, _, cx| match &it.popup {
            Some(Popup::New(adding)) => adding.summary.read(cx).value().to_string(),
            _ => String::new(),
        })
    };
    app.click("day-2030-03-27");
    type_text(&mut app, "Later");
    app.click("view-settings");
    assert!(!is_on_screen(&mut app, "calendar-popup"));
    press(&mut app, "pagedown");
    app.click("previous");
    app.click("close-side");
    app.click("day-2030-03-27");
    assert_eq!(typed(&mut app), "Later");
    press(&mut app, "escape");
    app.click("day-2030-03-27");
    assert_eq!(typed(&mut app), "");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "calendar-popup"));

    // A form that needs more opens the dialog, with the dates.
    store(&mut app, |store| {
        let mut form = dates_on(story());
        form.push(field("customfield_9", "Why", true, FieldKind::Text));
        know(store, "1", form, &May::everything());
    });
    app.click("day-2030-03-27");
    type_text(&mut app, "More");
    press(&mut app, "enter");
    assert!(dialog(&mut app));
    assert_eq!(new_ones(&mut app).len(), 2);
}

#[gpui_kit::test]
fn more_than_fits(cx: &mut TestAppContext) {
    let items = (1..=9).map(|id| dated(id, TO_DO, "", &march(13)));
    let mut app = open_with(cx, items.collect());
    let more = label(&mut app, "more-2030-03-13");
    let hidden: usize = more.split(' ').next().unwrap().parse().unwrap();
    let shown =
        (1..=9).filter(|id| is_on_screen(&mut app, SharedString::from(format!("item-{id}"))));
    assert_eq!(shown.count() + hidden, 9);
    app.click("more-2030-03-13");
    assert_eq!(label(&mut app, "calendar-popup"), "Wednesday 13 March 2030");
    assert!(is_on_screen(&mut app, "on-day-8") && !is_on_screen(&mut app, "on-day-9"));
    app.click("on-day-7");
    let panel = app.shell();
    let open = app.cx.read(|cx| panel.read(cx).panel().read(cx).item());
    assert_eq!(open, Some(8));
    assert!(!is_on_screen(&mut app, "calendar-popup"));
}

#[gpui_kit::test]
fn colours(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "", &march(5)),
        dated(2, DOING, "", &march(6)),
        dated(3, DONE, "", "2020-03-05"),
        dated(4, DOING, "2020-03-02", "2020-03-05"),
    ];
    let mut app = open_with(cx, items);
    let colours = |app: &mut TestApp, id: u64| {
        act(app, |it, _, cx| {
            it.shown(&Entry::Item(id), cx).unwrap().colours
        })
    };
    let roles = app.cx.update(|cx| cx.roles());
    assert!(colours(&mut app, 1) == (roles.todo, roles.todo_tint, None));
    assert!(colours(&mut app, 2) == (roles.in_progress, roles.in_progress_tint, None));
    assert!(colours(&mut app, 3) == (roles.done, roles.done_tint, None));
    assert!(colours(&mut app, 4) == (roles.danger, roles.danger_tint, None));
    // And in words.
    assert_eq!(
        label(&mut app, "item-1"),
        "AB-1 Work item 1, To do, 5 Mar 2030"
    );
    act(&mut app, |it, _, cx| it.show_month(day("2020-03-01"), cx));
    assert_eq!(
        label(&mut app, "item-3"),
        "AB-3 Work item 3, Done, 5 Mar 2020"
    );
    assert_eq!(
        label(&mut app, "item-4"),
        "AB-4 Work item 4, Doing, 2 – 5 Mar 2020, Overdue"
    );
}

#[gpui_kit::test]
fn unscheduled(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "", &march(5)),
        dated(2, TO_DO, "", ""),
        dated(3, DOING, "", ""),
    ];
    let mut app = open_with(cx, items);
    app.click("unscheduled-work");
    let count = |app: &mut TestApp| label(app, "unscheduled-count");
    assert_eq!(count(&mut app), "2 work items without a due date");
    app.click("search-unscheduled");
    type_text(&mut app, "item 3");
    assert_eq!(count(&mut app), "1 work item without a due date");
    assert!(!is_on_screen(&mut app, "unscheduled-2"));
    // This filter is not the one of the calendar.
    assert!(is_on_screen(&mut app, "item-1"));
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    act(&mut app, |it, window, cx| {
        let filter = FieldFilter {
            field: "status".into(),
            test: Test::Any(vec![Some(Choice {
                name: "To do".into(),
                ids: vec![TO_DO.to_string()],
            })]),
        };
        it.unscheduled.set(filter, window, cx);
    });
    assert!(is_on_screen(&mut app, "unscheduled-2") && !is_on_screen(&mut app, "unscheduled-3"));

    drag(&mut app, "unscheduled-2", "day-2030-03-14");
    assert_eq!(changes(&mut app), ["2 duedate 2030-03-14"]);
    assert!(is_on_screen(&mut app, "item-2"));
    drag(&mut app, "item-1", "calendar-side");
    assert_eq!(changes(&mut app)[1..], ["1 duedate -"]);
    assert!(is_on_screen(&mut app, "unscheduled-1") && !is_on_screen(&mut app, "item-1"));
}

/// Sprint 5 of board 10 is from 11 to 22 March, 6 is closed, and 7 is of another board.
fn with_sprints(app: &mut TestApp) {
    store(app, |store| {
        let sprint = |id: u64, state: &str, board: u64, from: u32, to: u32| {
            json!({"id": id, "name": format!("Sprint {id}"), "state": state,
                "originBoardId": board,
                "startDate": format!("2030-03-{from:02}T09:00:00.000Z"),
                "endDate": format!("2030-03-{to:02}T17:00:00.000Z")})
        };
        let all = vec![
            sprint(5, "active", 10, 11, 22),
            sprint(6, "closed", 10, 1, 8),
            sprint(7, "future", 99, 25, 29),
        ];
        save(store, RefKind::Sprint, all);
        let version = |id: u64, space: u64, more: Value| {
            let mut json = json!({"id": id.to_string(), "name": format!("{id}.0"),
                "projectId": space, "released": false, "archived": false});
            let more = more.as_object().unwrap().clone();
            json.as_object_mut().unwrap().extend(more);
            json
        };
        let all = vec![
            version(70, 1, json!({"releaseDate": "2030-03-27"})),
            version(
                71,
                1,
                json!({"releaseDate": "2030-03-27", "archived": true}),
            ),
            version(72, 2, json!({"releaseDate": "2030-03-28"})),
        ];
        save(store, RefKind::Version, all);
    });
    news(app, SyncEvent::ReferencesChanged);
}

fn answers(app: &mut TestApp, answers: Vec<Result<Option<String>, ChangeError>>) -> Arc<Fake> {
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    jira(app, fake)
}

#[gpui_kit::test]
fn sprints_and_versions(cx: &mut TestAppContext) {
    let in_sprint = json!({DUE: march(5), SPRINT: [{"id": 5, "name": "Sprint 5"}],
        "fixVersions": [{"id": "70", "name": "70.0"}]});
    let mut app = open_with(cx, vec![item(1, DONE, in_sprint)]);
    with_sprints(&mut app);
    // They show when someone turns them on.
    assert!(!is_on_screen(&mut app, "sprint-5") && !is_on_screen(&mut app, "version-70"));
    app.click("view-settings");
    app.click("sprints");
    app.click("releases");
    app.click("close-side");
    assert!(is_on_screen(&mut app, "sprint-5") && is_on_screen(&mut app, "sprint-6"));
    assert!(!is_on_screen(&mut app, "sprint-7"));
    assert!(is_on_screen(&mut app, "version-70") && !is_on_screen(&mut app, "version-71"));

    app.click("sprint-5");
    for text in ["Active", "11 – 22 Mar 2030", "Alpha"] {
        let popup = label(&mut app, "calendar-popup");
        assert_eq!(popup, "Sprint 5");
        let about = act(&mut app, |it, _, cx| {
            let shown = it.shown(&Entry::Sprint(5), cx).unwrap();
            [shown.about.join(", "), it.space_name("1", cx)].join(", ")
        });
        assert!(about.contains(text), "{about}");
    }
    assert_eq!(
        label(&mut app, "entry-progress"),
        "0 to do, 0 in progress, 1 done"
    );
    press(&mut app, "escape");

    // Jira takes it.
    let fake = answers(&mut app, vec![Ok(None)]);
    act(&mut app, |it, _, cx| {
        it.move_by(&Entry::Sprint(5), Grip::Whole, 1, cx)
    });
    let sent = fake.changes.lock().unwrap().pop();
    let Some(SiteChange::EditSprint { id: 5, from, to }) = sent else {
        panic!("no sprint")
    };
    assert_eq!((to.start.unwrap() - from.start.unwrap()).num_hours(), 24);
    assert_eq!((to.end.unwrap() - from.end.unwrap()).num_hours(), 24);
    // It stays there while the news is on its way.
    assert!(act(&mut app, |it, _, _| it
        .moving
        .as_ref()
        .unwrap()
        .is_done));
    assert!(label(&mut app, "sprint-5").contains("12 – 23 Mar 2030, Saving…"));
    // News about something else doesn't end it.
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(act(&mut app, |it, _, _| it.moving.is_some()));
    let moved = |app: &mut TestApp, days: (u32, u32)| {
        store(app, |store| {
            let mut all = store.references(RefKind::Sprint).unwrap();
            let sprint = all.iter_mut().find(|it| it.id == "5").unwrap();
            sprint.json["startDate"] = json!(format!("2030-03-{}T09:00:00.000Z", days.0));
            sprint.json["endDate"] = json!(format!("2030-03-{}T17:00:00.000Z", days.1));
            store.replace_references(RefKind::Sprint, &all).unwrap();
        });
        news(app, SyncEvent::ReferencesChanged);
    };
    moved(&mut app, (12, 23));
    assert!(act(&mut app, |it, _, _| it.moving.is_none()));

    // When it never comes, it doesn't stay that way.
    answers(&mut app, vec![Ok(None)]);
    act(&mut app, |it, _, cx| {
        it.move_by(&Entry::Sprint(5), Grip::Whole, 1, cx)
    });
    app.wait(NEWS);
    assert!(act(&mut app, |it, _, _| it.moving.is_none()));

    // Jira doesn't, so it goes back.
    let fake = answers(&mut app, vec![Err(ChangeError::Offline)]);
    drag(&mut app, "version-70", "day-2030-03-29");
    let sent = fake.changes.lock().unwrap().pop();
    let Some(SiteChange::EditVersion { to, .. }) = sent else {
        panic!("no version")
    };
    assert!(to.release == Some(day("2030-03-29")) && to.start.is_none());
    assert!(label(&mut app, "version-70").contains("27 Mar 2030"));
    assert!(act(&mut app, |it, _, _| it.moving.is_none()));

    // A closed one stays.
    drag(&mut app, "sprint-6", "day-2030-03-27");
    assert!(label(&mut app, "sprint-6").ends_with("This sprint is closed"));
    // And everything does without permission.
    store(&mut app, |store| {
        let may = May {
            edit: true,
            ..May::default()
        };
        know(store, "1", dates_on(story()), &may);
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    drag(&mut app, "sprint-5", "day-2030-03-27");
    drag(&mut app, "version-70", "day-2030-03-14");
    assert!(fake.changes.lock().unwrap().is_empty());
    assert!(!is_on_screen(&mut app, "end-sprint-5"));
}

#[gpui_kit::test]
fn releases_of_other_spaces(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![]);
    store(&mut app, |store| {
        let mut spaces = store.references(RefKind::Space).unwrap();
        let mut business = space("3", "BU", "Office");
        business.json["projectTypeKey"] = json!("business");
        spaces.push(business);
        let others = (10..=15).chain([2]).map(|id| {
            let id = id.to_string();
            space(&id, &format!("S{id}"), &format!("Space {id}"))
        });
        spaces.extend(others);
        store.replace_references(RefKind::Space, &spaces).unwrap();
    });
    with_sprints(&mut app);
    store(&mut app, |store| {
        let version = |id: u64| json!({"id": format!("9{id}"), "name": "1.0", "projectId": id});
        save(store, RefKind::Version, (10..=15).map(version).collect());
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    with(&mut app, |shell, window, cx| {
        let to = crate::screens::Screen::Calendar {
            space: "3".into(),
            board: None,
        };
        shell.go(to, window, cx);
    });
    act(&mut app, |it, _, cx| it.show_month(day("2030-03-01"), cx));
    app.click("view-settings");
    assert!(!is_on_screen(&mut app, "sprints") && !is_on_screen(&mut app, "releases"));
    app.click("versions-of-2");
    assert!(label(&mut app, "version-72").starts_with("Space 2: 72.0"));
    for id in 10..=13 {
        app.click(SharedString::from(format!("versions-of-{id}")));
    }
    // Not a sixth.
    app.click("versions-of-14");
    let chosen = |app: &mut TestApp| act(app, |it, _, _| it.view.spaces.clone());
    assert_eq!(chosen(&mut app), ["2", "10", "11", "12", "13"]);
    app.click("versions-of-10");
    app.restart();
    assert_eq!(chosen(&mut app), ["2", "11", "12", "13"]);
}

#[gpui_kit::test]
fn no_start_field(cx: &mut TestAppContext) {
    let items = vec![dated(1, TO_DO, &march(12), &march(14))];
    let mut app = open_with(cx, items);
    // The local copy has no form for changes, so Jira says what is on it.
    let on_form = |app: &mut TestApp, fields: Vec<FormField>| {
        let fake = Fake::default();
        *fake.edit_form.lock().unwrap() = Some(fields);
        jira(app, fake);
        act(app, |it, _, cx| {
            it.forms.clear();
            it.rights.clear();
            cx.notify();
        });
    };
    let mut form = story();
    form.push(field(DUE, "Due date", false, FieldKind::Date));
    on_form(&mut app, form);
    assert!(!is_on_screen(&mut app, "start-item-1") && is_on_screen(&mut app, "end-item-1"));
    assert!(label(&mut app, "item-1").ends_with(START_NOT_ON_FORM));
    drag(&mut app, "item-1", "day-2030-03-15");
    assert_eq!(changes(&mut app), ["1 duedate 2030-03-16"]);
    // Jira takes a due date before the start, so nothing changes what someone chose.
    act(&mut app, |it, _, cx| {
        it.move_to(&Entry::Item(1), day("2030-03-10"), cx)
    });
    assert_eq!(changes(&mut app), ["1 duedate 2030-03-10"]);

    // Without the field on this site.
    store(&mut app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        fields.retain(|it| it.id != START);
        store.replace_references(RefKind::Field, &fields).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(label(&mut app, "item-1").ends_with(NO_START));

    // Without the due date there is nothing to take.
    on_form(&mut app, story());
    assert!(!is_on_screen(&mut app, "end-item-1"));
    drag(&mut app, "item-1", "day-2030-03-20");
    assert_eq!(changes(&mut app).len(), 1);
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "", &march(14)),
        dated(2, TO_DO, &march(20), &march(21)),
        dated(3, TO_DO, "", &march(21)),
    ];
    let mut app = open_with(cx, items);
    act(&mut app, |it, _, cx| it.point_at(day("2030-03-05"), cx));
    let cursor = |app: &mut TestApp| act(app, |it, _, _| it.cursor.to_string());
    press(&mut app, "down");
    press(&mut app, "right");
    assert_eq!(cursor(&mut app), march(13));
    press(&mut app, "right");
    // The shortcuts are about the work item there, and not about a card of the board.
    let selected = with(&mut app, |shell, window, cx| {
        shell.selected_item(window, cx)
    });
    assert_eq!(selected, Some(1));
    press(&mut app, "enter");
    let open = |app: &mut TestApp| {
        let shell = app.shell();
        app.cx.read(|cx| shell.read(cx).panel().read(cx).item())
    };
    assert_eq!(open(&mut app), Some(1));
    act(&mut app, |it, window, cx| {
        it.focus.focus(window, cx);
        it.point_at(day("2030-03-21"), cx);
    });
    // Two of them, so it asks which.
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "on-day-1"));
    let selected =
        |app: &mut TestApp| with(app, |shell, window, cx| shell.selected_item(window, cx));
    assert_eq!(selected(&mut app), Some(2));
    press(&mut app, "down");
    assert_eq!(selected(&mut app), Some(3));
    press(&mut app, "enter");
    assert_eq!(open(&mut app), Some(3));
    assert!(!is_on_screen(&mut app, "calendar-popup"));
    act(&mut app, |it, window, cx| it.focus.focus(window, cx));
    press(&mut app, "enter");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "calendar-popup"));
    press(&mut app, "left");
    press(&mut app, "left");
    press(&mut app, "enter");
    assert_eq!(label(&mut app, "new-dates"), "Due 19 Mar 2030");
    press(&mut app, "escape");

    press(&mut app, "pagedown");
    assert_eq!(month_on_screen(&mut app), "April 2030");
    press(&mut app, "pageup");
    press(&mut app, "pageup");
    assert_eq!(month_on_screen(&mut app), "February 2030");
    press(&mut app, "t");
    let today = Utc::now().format("%B %Y").to_string();
    assert_eq!(month_on_screen(&mut app), today);

    // What dragging does, without a mouse.
    act(&mut app, |it, window, cx| {
        it.show_month(day("2030-03-01"), cx);
        it.point_at(day("2030-03-20"), cx);
        it.focus.focus(window, cx);
    });
    press(&mut app, "shift-f10");
    assert!(has_label(&mut app, "Remove due date"));
    click_label(&mut app, "Move to a date");
    assert!(is_on_screen(&mut app, "move-to-form"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "2030-03-28");
    app.click("move-now");
    assert!(!is_on_screen(&mut app, "move-to-form"));
    let both = ["2 duedate 2030-03-28", "2 customfield_30 2030-03-27"];
    assert_eq!(changes(&mut app), both);
    assert_eq!(rows(&mut app), [""; 0]);
}

#[gpui_kit::test]
fn view_settings(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![dated(1, TO_DO, "", &march(16))]);
    let first = |app: &mut TestApp| {
        act(app, |it, _, cx| {
            it.refresh(cx);
            it.weeks.as_ref().unwrap()[0].day(0).to_string()
        })
    };
    // The site's, when nothing is chosen.
    assert_eq!(first(&mut app), "2030-02-25");
    store(&mut app, |store| {
        store.set_setting("me.week_start", "Sunday").unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(first(&mut app), "2030-02-24");
    app.click("view-settings");
    app.click("first-day");
    click_label(&mut app, "Saturday");
    assert_eq!(first(&mut app), "2030-02-23");

    assert!(is_on_screen(&mut app, "day-2030-03-16") && is_on_screen(&mut app, "item-1"));
    app.click("weekends");
    assert!(!is_on_screen(&mut app, "day-2030-03-16") && !is_on_screen(&mut app, "item-1"));
    assert!(is_on_screen(&mut app, "day-2030-03-15"));
    app.restart();
    act(&mut app, |it, _, cx| it.show_month(day("2030-03-01"), cx));
    assert!(!is_on_screen(&mut app, "day-2030-03-16"));
    assert_eq!(first(&mut app), "2030-02-23");
}

#[gpui_kit::test]
fn filters(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, "", &march(5)),
        dated(2, TO_DO, "", &march(6)),
    ];
    let mut app = open_with(cx, items);
    app.click("search-calendar");
    type_text(&mut app, "ab-2");
    assert!(!is_on_screen(&mut app, "item-1") && is_on_screen(&mut app, "item-2"));
    // A new one that the filter hides says so.
    app.click("day-2030-03-13");
    type_text(&mut app, "Something else");
    press(&mut app, "enter");
    let hidden = "Your filters on this calendar hide it";
    let said = app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut all = all.filter_map(|it| it.label().map(ToString::to_string));
        all.any(|it| it.ends_with(hidden))
    });
    assert!(said);
    app.click("clear-filters");
    assert!(is_on_screen(&mut app, "item-1"));
    assert!(!is_on_screen(&mut app, "clear-filters"));
    // News from sync shows too.
    let mut moved = dated(1, TO_DO, "", &march(20));
    moved.updated += chrono::TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, changed(&[1]));
    let dates = dates_of(&mut app, Entry::Item(1)).unwrap();
    assert_eq!(dates, "- 2030-03-20");
}

/// The calendar and the list beside it look in descriptions too.
#[gpui_kit::test]
fn words_in_descriptions(cx: &mut TestAppContext) {
    let about = |mut item: WorkItem, text: &str| {
        item.fields["description"] = json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": text}]},
        ]});
        item
    };
    let items = vec![
        about(dated(1, TO_DO, "", &march(5)), "Scaffolding from Monday"),
        dated(2, TO_DO, "", &march(6)),
        about(dated(3, TO_DO, "", ""), "Return the scaffolding"),
        dated(4, TO_DO, "", ""),
    ];
    let mut app = open_with(cx, items);
    app.click("search-calendar");
    type_text(&mut app, "scaffold");
    assert!(is_on_screen(&mut app, "item-1") && !is_on_screen(&mut app, "item-2"));
    app.click("unscheduled-work");
    app.click("search-unscheduled");
    type_text(&mut app, "scaffold");
    assert!(is_on_screen(&mut app, "unscheduled-3") && !is_on_screen(&mut app, "unscheduled-4"));
}

/// Shortcuts are only about what someone sees.
#[gpui_kit::test]
fn only_what_shows(cx: &mut TestAppContext) {
    // 1 June 2030 is a Saturday.
    let items = vec![
        dated(1, TO_DO, "", "2030-06-01"),
        dated(2, TO_DO, &march(4), &march(6)),
        dated(3, TO_DO, &march(4), ""),
        dated(4, TO_DO, "", ""),
    ];
    let mut app = open_with(cx, items);
    act(&mut app, |it, _, cx| {
        it.change_view(|view| view.weekends = false, cx);
        it.point_at(day("2030-06-01"), cx);
    });
    let selected = |app: &mut TestApp| act(app, |it, _, _| (it.cursor, it.current()));
    assert_eq!(selected(&mut app), (day("2030-06-03"), None));
    act(&mut app, |it, _, cx| it.point_at(day("2030-08-31"), cx));
    assert_eq!(selected(&mut app).0, day("2030-08-30"));

    act(&mut app, |it, _, cx| it.point_at(day("2030-03-06"), cx));
    assert_eq!(selected(&mut app).1, Some(2));
    app.click("search-calendar");
    type_text(&mut app, "nothing");
    assert_eq!(selected(&mut app).1, None);
    // It still knows the dates, so moving it isn't a conflict in Jira.
    act(&mut app, |it, _, cx| {
        it.move_to(&Entry::Item(2), day("2030-03-08"), cx)
    });
    let sent = edits(&mut app);
    assert!(sent.iter().any(|it| matches!(&it.change,
        Change::Field { field, from, .. } if field == DUE && *from == "2030-03-06")));
    let both = ["2 duedate 2030-03-08", "2 customfield_30 2030-03-06"];
    assert_eq!(changes(&mut app), both);

    // The list beside it goes by keyboard too.
    app.click("unscheduled-work");
    act(&mut app, |it, window, cx| {
        it.unscheduled.focus.focus(window, cx)
    });
    press(&mut app, "down");
    assert_eq!(selected(&mut app).1, Some(3));
    press(&mut app, "down");
    press(&mut app, "down");
    assert_eq!(selected(&mut app).1, Some(4));
    press(&mut app, "enter");
    let shell = app.shell();
    let open = app.cx.read(|cx| shell.read(cx).panel().read(cx).item());
    assert_eq!(open, Some(4));
    // One with a start shows from there.
    let lands =
        |it: &mut Calendar, cx: &App| it.lands(&Held::Unscheduled(3), day("2030-03-07"), cx);
    let lands = act(&mut app, |it, _, cx| lands(it, cx));
    assert_eq!(lands, (Some(day("2030-03-04")), day("2030-03-07")));
}

/// Next to a panel there can be too little room for days.
#[gpui_kit::test]
fn small_window(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![dated(1, TO_DO, "", &march(31))]);
    let small = gpui_kit::size(px(720.), px(480.));
    app.cx.simulate_window_resize(app.handle, small);
    app.settle();
    act(&mut app, |it, _, cx| it.point_at(day("2030-03-31"), cx));
    assert_eq!(act(&mut app, |it, _, _| it.current()), Some(1));
    app.click("view-settings");
    assert!(!is_on_screen(&mut app, "days"));
    // Nothing is about a work item under the panel.
    assert_eq!(act(&mut app, |it, _, _| it.current()), None);
    app.click("close-side");
    assert!(is_on_screen(&mut app, "days"));
    // The keyboard's day comes into view.
    act(&mut app, |it, _, cx| it.point_at(day("2030-03-31"), cx));
    let offset = act(&mut app, |it, _, _| it.scroll.offset().y);
    assert!(offset < px(0.), "{offset:?}");
    act(&mut app, |it, _, cx| it.point_at(day("2030-03-01"), cx));
    assert_eq!(act(&mut app, |it, _, _| it.scroll.offset().y), px(0.));
}

/// A date that starts after its end, and one over a month.
#[gpui_kit::test]
fn odd_dates(cx: &mut TestAppContext) {
    let items = vec![
        dated(1, TO_DO, &march(20), &march(5)),
        dated(2, TO_DO, "2030-01-01", "2030-06-01"),
    ];
    let mut app = open_with(cx, items);
    let bar = label(&mut app, "item-1");
    assert!(
        bar.contains("Due 5 Mar 2030, but starts 20 Mar 2030"),
        "{bar}"
    );
    let width = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().size.width)
    };
    let days = width(&mut app, "item-2-2030-03-04") / width(&mut app, "day-2030-03-05");
    assert!((6.9..7.1).contains(&days), "{days}");
    assert_eq!(
        range(Some(day("2029-12-30")), day("2030-01-02"), false),
        "30 Dec 2029 – 2 Jan"
    );
    assert_eq!(
        range(Some(day("2030-02-27")), day("2030-03-02"), true),
        "27 Feb – 2 Mar 2030"
    );
}

/// Where someone can create nothing, a key on an empty day says so.
#[gpui_kit::test]
fn nothing_to_create(cx: &mut TestAppContext) {
    let mut app = open_with(cx, vec![]);
    store(&mut app, |store| {
        store
            .save_space("1", &[], &vec![], &May::everything(), Utc::now())
            .unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    act(&mut app, |it, window, cx| {
        it.point_at(day("2030-03-13"), cx);
        it.focus.focus(window, cx);
    });
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "calendar-popup"));
    // The keyboard is on the days again after a popup goes away by itself.
    know_all(&mut app);
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "new-summary"));
    act(&mut app, |it, _, cx| {
        it.leave_popup();
        cx.notify();
    });
    assert!(act(&mut app, |it, window, _| it.focus.is_focused(window)));
}

fn know_all(app: &mut TestApp) {
    store(app, |store| {
        know(store, "1", dates_on(story()), &May::everything());
    });
    news(app, SyncEvent::ReferencesChanged);
}
