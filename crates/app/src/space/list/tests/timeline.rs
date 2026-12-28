pub(crate) mod links;

use chrono::{NaiveDate, TimeDelta};
use gpui_kit::{Bounds, Pixels, Point, ScrollDelta, test::TestQueryExt};
use jirst_core::{
    board::{BoardKind, BoardSettings, CardColour, CustomFilter, Sprint},
    timeline::{BarColour, By, DoneParents, Zoom},
};

use super::*;
use crate::{board::tests::settings, theme::ActiveRoles, timeline::Timeline};

pub(crate) const START: &str = "customfield_2";
pub(crate) const COLOUR: &str = "customfield_3";
pub(crate) const SPRINT: &str = "customfield_4";

pub(crate) fn day(by: i64) -> NaiveDate {
    Utc::now().date_naive() + TimeDelta::days(by)
}

pub(crate) fn dates(start: i64, end: i64, more: Value) -> Value {
    let mut all = json!({START: day(start).to_string(), "duedate": day(end).to_string()});
    for (field, value) in more.as_object().unwrap() {
        all[field] = value.clone();
    }
    all
}

/// Epic 1 with stories 2 and 3, of which 2 has sub-task 5. Story 4 has no parent, and epic 6 no
/// dates.
pub(crate) fn plan() -> Vec<WorkItem> {
    let kind = json!({"id": EPIC, "name": "Epic"});
    let epic = json!({"summary": "VAT on quotes", "issuetype": kind, COLOUR: "dark_green"});
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let two = json!({"summary": "Fix the roof", "assignee": kim});
    vec![
        item(1, DOING, dates(-10, 20, epic)),
        item(2, TO_DO, dates(-5, 5, below(1, two))),
        item(
            3,
            DONE,
            dates(0, 10, below(1, json!({"summary": "Order panels"}))),
        ),
        item(4, TO_DO, json!({"summary": "Call back"})),
        subtask(5, 2, TO_DO),
        super::epic(6, "Garden"),
    ]
}

pub(crate) fn start_field() -> Reference {
    field_of(
        START,
        "Start date",
        "com.atlassian.jira.plugin.system.customfieldtypes:datepicker",
    )
}

pub(crate) fn field_of(id: &str, name: &str, custom: &str) -> Reference {
    Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "clauseNames": [id], "schema": {"custom": custom}}),
    }
}

fn begin_with<'a>(
    cx: &'a mut TestAppContext,
    settings: BoardSettings,
    items: Vec<WorkItem>,
    prepare: impl FnOnce(&mut Store) + 'static,
) -> TestApp<'a> {
    let mut app = with_dates(cx, settings, items, prepare);
    open(&mut app, timeline());
    app
}

/// The same without opening it.
pub(crate) fn with_dates<'a>(
    cx: &'a mut TestAppContext,
    settings: BoardSettings,
    items: Vec<WorkItem>,
    prepare: impl FnOnce(&mut Store) + 'static,
) -> TestApp<'a> {
    let places = vec![
        space("1", "AB", "Alpha"),
        business(),
        board("10", "Alpha board", Some(1), "software"),
    ];
    let mut app = TestApp::with_copy(cx, places, move |store| {
        lists(store);
        fields(store);
        let mut all = store.references(RefKind::Field).unwrap();
        // The filter of the board uses its name.
        let rank = all.iter_mut().find(|it| it.name == "Rank").unwrap();
        rank.json["clauseNames"] = json!(["Rank"]);
        all.push(start_field());
        all.push(field_of(
            COLOUR,
            "Issue color",
            "com.pyxis.greenhopper.jira:jsw-issue-color",
        ));
        all.push(field_of(
            SPRINT,
            "Sprint",
            "com.pyxis.greenhopper.jira:gh-sprint",
        ));
        store.replace_references(RefKind::Field, &all).unwrap();
        store.save_work_items(&items).unwrap();
        store.save_board(&settings, &[]).unwrap();
        know(store, "1", story(), &May::everything());
        prepare(store);
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.cx
        .simulate_window_resize(app.handle, size(px(2000.), px(934.)));
    app.settle();
    app
}

fn begin(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    begin_with(cx, settings("10"), items, |_| {})
}

fn timeline() -> Screen {
    Screen::Timeline {
        space: "1".into(),
        board: Some("10".into()),
    }
}

fn chart(app: &mut TestApp) -> Entity<Timeline> {
    let list = view(app);
    app.cx.read(|cx| list.read(cx).chart().unwrap().clone())
}

/// The first day in view, and how many pixels a day has.
fn seen(app: &mut TestApp) -> (NaiveDate, f64) {
    let chart = chart(app);
    app.cx.read(|cx| chart.read(cx).seen())
}

pub(crate) fn bounds(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> Bounds<Pixels> {
    let id = id.into();
    app.window(|window, _| window.find(id).bounds())
}

fn x(app: &mut TestApp, row: usize) -> f32 {
    bounds(app, ("bar", row)).left().into()
}

fn down(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    app.settle();
}

fn to(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    app.settle();
}

fn up(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    app.settle();
    frames(app);
}

/// Drags something this many pixels to the right.
pub(crate) fn pull(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>, by: f32) {
    let from = bounds(app, id).center();
    down(app, from);
    to(app, from + point(px(by / 2.), px(0.)));
    to(app, from + point(px(by), px(0.)));
    up(app, from + point(px(by), px(0.)));
}

/// The last message.
pub(crate) fn said(app: &mut TestApp) -> String {
    with(app, |shell, _, _| shell.last_said())
}

fn is_there(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    app.window(|window, _| window.try_find(id).is_some())
}

/// What was changed, such as `2 duedate "2026-01-01"`.
fn moves(app: &mut TestApp) -> Vec<String> {
    let mut all = texts(&edits(app));
    all.sort();
    all
}

fn set(id: u64, field: &str, by: i64) -> String {
    format!("{id} {field} \"{}\"", day(by))
}

fn set_time(app: &mut TestApp, act: impl FnOnce(&mut TimelineView)) {
    change(app, |list, _| act(list.view.time.as_mut().unwrap()));
}

fn choose(app: &mut TestApp, path: &[&str]) {
    app.click("timeline-settings");
    for label in path {
        // A column can have the same name.
        app.window(|window, cx| {
            let all = window.find_all_by_label(label);
            let at = all.last().unwrap().bounds().center();
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        app.settle();
        frames(app);
    }
}

#[gpui_kit::test]
fn opens_on_today(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    assert!(has_label(&mut app, "Today"));
    let area = bounds(&mut app, "bars");
    let line = bounds(&mut app, "today-line").center().x - area.left();
    let third = area.size.width / 3.;
    assert!((f32::from(line - third)).abs() < 12., "{line} {third}");
    // After that it is where you left it.
    app.window(|window, cx| {
        window.scroll("bars", ScrollDelta::Pixels(point(px(-240.), px(0.))), cx)
    });
    frames(&mut app);
    let there = seen(&mut app);
    open(&mut app, Screen::AllWork);
    open(&mut app, timeline());
    assert_eq!(seen(&mut app), there);
    press(&mut app, "t");
    assert_eq!(seen(&mut app).0, there.0 - TimeDelta::days(20));
}

#[gpui_kit::test]
fn zoom(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    for (key, name, width) in [
        ("w", "Weeks", 40.),
        ("m", "Months", 12.),
        ("q", "Quarters", 4.),
        ("y", "Years", 1.),
    ] {
        press(&mut app, key);
        frames(&mut app);
        assert_eq!(seen(&mut app).1, width);
        app.click("Months");
        frames(&mut app);
        assert_eq!(seen(&mut app).1, 12.);
        app.click(name);
        frames(&mut app);
        assert_eq!(seen(&mut app).1, width);
    }
    press(&mut app, "m");
    press(&mut app, "t");
    frames(&mut app);
    // The day under the pointer stays there.
    let before = bounds(&mut app, "bars").center().x;
    let was = bounds(&mut app, "today-line").center().x;
    let at_pointer = |x: Pixels, width: f64| f64::from(f32::from(before - x)) / width;
    app.window(|window, cx| {
        window.set_modifiers(Modifiers::secondary_key(cx));
        window.scroll("bars", ScrollDelta::Pixels(point(px(0.), px(40.))), cx);
        window.set_modifiers(Modifiers::none());
    });
    frames(&mut app);
    assert_eq!(seen(&mut app).1, 40.);
    let chart = chart(&mut app);
    let today = app.cx.read(|cx| chart.read(cx).x_of_today(cx));
    let left = bounds(&mut app, "bars").left();
    let now = at_pointer(left + px(today), 40.);
    assert!((now - at_pointer(was, 12.)).abs() < 0.6, "{now}");

    // A period of your own fills the width.
    press(&mut app, "x");
    frames(&mut app);
    let style = crate::fields::DateStyle::of_system();
    press(&mut app, "secondary-a");
    type_text(&mut app, &style.write(day(0)));
    press(&mut app, "tab");
    press(&mut app, "secondary-a");
    type_text(&mut app, &style.write(day(9)));
    press(&mut app, "enter");
    frames(&mut app);
    let (first, width) = seen(&mut app);
    assert_eq!(first, day(0));
    let all = f32::from(bounds(&mut app, "bars").size.width);
    assert!((width - f64::from(all) / 10.).abs() < 0.1);
    app.restart();
    open(&mut app, timeline());
    assert_eq!(seen(&mut app).0, day(0));
}

#[gpui_kit::test]
fn rows_and_bars_move_together(cx: &mut TestAppContext) {
    let mut items = plan();
    items.extend((100..200).map(|id| item(id, TO_DO, dates(0, 3, below(1, json!({}))))));
    let mut app = begin(cx, items);
    let tops = |app: &mut TestApp, row: usize| {
        let bar = bounds(app, ("line", row)).top();
        (bar, bounds(app, cell_id(row, 1)).top())
    };
    let (bar, cell) = tops(&mut app, 12);
    assert_eq!(bar, cell);
    let left = x(&mut app, 0);
    app.window(|window, cx| {
        window.scroll("bars", ScrollDelta::Pixels(point(px(0.), px(-100.))), cx)
    });
    frames(&mut app);
    let (bar, now) = tops(&mut app, 12);
    assert_eq!((bar, now), (cell - px(100.), cell - px(100.)));
    // Over the rows too.
    app.window(|window, cx| {
        window.scroll(
            cell_id(12, 1),
            ScrollDelta::Pixels(point(px(0.), px(100.))),
            cx,
        )
    });
    frames(&mut app);
    assert_eq!(tops(&mut app, 12), (cell, cell));
    // Sideways only the bars.
    let title = bounds(&mut app, cell_id(0, 1)).left();
    app.window(|window, cx| {
        window.scroll("bars", ScrollDelta::Pixels(point(px(-24.), px(0.))), cx)
    });
    frames(&mut app);
    assert_eq!(x(&mut app, 0), left - 24.);
    assert_eq!(bounds(&mut app, cell_id(0, 1)).left(), title);

    let was = bounds(&mut app, "bars").left();
    pull(&mut app, "split-grip", 120.);
    assert_eq!(bounds(&mut app, "bars").left(), was + px(120.));
    app.restart();
    open(&mut app, timeline());
    let now = bounds(&mut app, "bars").left();
    assert!((f32::from(now - was) - 120.).abs() < 1.);
}

#[gpui_kit::test]
fn only_what_you_see(cx: &mut TestAppContext) {
    let items = (1..=10_000).map(|id| match id % 10 {
        1 => epic(id, "Epic"),
        rest => item(
            id,
            TO_DO,
            dates(0, 3, below(id - rest.max(2) + 1, json!({}))),
        ),
    });
    let mut app = begin(cx, items.collect());
    assert!(is_there(&mut app, ("bar", 5usize)));
    assert!(!is_there(&mut app, ("line", 200usize)));
}

#[gpui_kit::test]
fn bars(cx: &mut TestAppContext) {
    let mut items = plan();
    // Its dates come from its children, of which one has no end.
    items.push(epic(7, "From below"));
    items.push(item(8, TO_DO, dates(2, 6, below(7, json!({})))));
    items.push(item(9, TO_DO, below(7, json!({START: day(1).to_string()}))));
    items.push(item(
        10,
        TO_DO,
        dates(400, 410, below(7, json!({"summary": "Later"}))),
    ));
    let mut app = begin(cx, items);
    assert_eq!(
        rows(&mut app),
        ["1", "  2", "  3", "6", "7", "  8", "  9", "  10"]
    );
    let bar = bounds(&mut app, ("bar", 0usize));
    assert_eq!(bar.size.width, px(31. * 12.));
    let line = bounds(&mut app, ("line", 0usize));
    assert!((f32::from(bar.center().y - line.center().y)).abs() <= 1.);
    let today = bounds(&mut app, "today-line").center().x;
    assert!((f32::from(today - bar.left()) - 126.).abs() <= 1.);
    // No dates is no bar, and one date is a dot.
    assert!(!is_there(&mut app, ("bar", 3usize)));
    assert!(bounds(&mut app, ("bar", 6usize)).size.width < px(250.));
    // Out of view it has an arrow that goes there.
    assert!(is_there(&mut app, ("show-bar", 7usize)));
    assert!(!is_there(&mut app, ("show-bar", 0usize)));
    app.window(|window, cx| window.click(("show-bar", 7usize), cx));
    frames(&mut app);
    assert!(is_there(&mut app, ("bar", 7usize)));
    assert!(!is_there(&mut app, ("show-bar", 7usize)));
    assert!(is_there(&mut app, ("show-bar", 0usize)));
}

#[gpui_kit::test]
fn drag_and_stretch(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let left = x(&mut app, 1);
    let from = bounds(&mut app, ("bar", 1usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(20.), px(0.)));
    // Whole days, with both dates beside it.
    assert_eq!(x(&mut app, 1), left + 24.);
    let short = |by: i64| day(by).format("%-d %b").to_string();
    assert!(has_label(&mut app, &short(-3)) && has_label(&mut app, &short(7)));
    assert!(moves(&mut app).is_empty());
    // Escape puts it back.
    press(&mut app, "escape");
    assert_eq!(x(&mut app, 1), left);
    up(&mut app, from + point(px(20.), px(0.)));
    assert!(moves(&mut app).is_empty());

    down(&mut app, from);
    to(&mut app, from + point(px(36.), px(0.)));
    app.window(|window, cx| {
        window.pointer_up(from + point(px(36.), px(0.)), MouseButton::Left, cx)
    });
    // It is there on the first frame after it.
    assert_eq!(x(&mut app, 1), left + 36.);
    frames(&mut app);
    assert_eq!(x(&mut app, 1), left + 36.);
    assert_eq!(moves(&mut app), [set(2, START, -2), set(2, "duedate", 8)]);

    // An edge, which stops at the other one.
    pull(&mut app, ("end", 2usize), 24.);
    assert!(moves(&mut app).contains(&set(3, "duedate", 12)));
    pull(&mut app, ("start", 2usize), 400.);
    assert!(moves(&mut app).contains(&set(3, START, 12)));

    // Another window takes the keyboard.
    let from = bounds(&mut app, ("bar", 0usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(60.), px(0.)));
    let chart = chart(&mut app);
    assert!(app.cx.read(|cx| chart.read(cx).in_hand()).is_some());
    let count = moves(&mut app).len();
    app.window(|_, cx| chart.update(cx, |chart, cx| chart.let_go(cx)));
    up(&mut app, from + point(px(60.), px(0.)));
    assert_eq!(moves(&mut app).len(), count);
    // Without a drag it opens.
    let from = bounds(&mut app, ("bar", 0usize)).center();
    down(&mut app, from);
    up(&mut app, from);
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(1));
}

#[gpui_kit::test]
fn change_during_a_drag(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let left = x(&mut app, 1);
    let from = bounds(&mut app, ("bar", 1usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(24.), px(0.)));
    let two = item(
        2,
        TO_DO,
        dates(-1, 9, below(1, json!({"summary": "Fix the roof"}))),
    );
    store(&mut app, |store| store.save_work_items(&[two]).unwrap());
    crate::board::tests::news(&mut app, crate::board::tests::changed(&[2]));
    frames(&mut app);
    assert_eq!(x(&mut app, 1), left + 24.);
    up(&mut app, from + point(px(24.), px(0.)));
    // It is where it was dropped, and the edit starts from the new value.
    assert_eq!(x(&mut app, 1), left + 24.);
    assert_eq!(moves(&mut app), [set(2, START, -3), set(2, "duedate", 7)]);
    let was = edits(&mut app).into_iter().map(|edit| match edit.change {
        Change::Field { from, .. } => from,
        _ => Value::Null,
    });
    let was: Vec<Value> = was.collect();
    assert!(was.contains(&json!(day(9).to_string())), "{was:?}");

    // It goes while someone holds it.
    let from = bounds(&mut app, ("bar", 2usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(24.), px(0.)));
    let count = messages(&mut app);
    store(&mut app, |store| store.remove_work_items(&[3]).unwrap());
    crate::board::tests::news(&mut app, crate::board::tests::changed(&[3]));
    frames(&mut app);
    assert_eq!(messages(&mut app), count + 1);
    let chart = chart(&mut app);
    assert_eq!(app.cx.read(|cx| chart.read(cx).in_hand()), None);
}

#[gpui_kit::test]
fn parent_with_children(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let (left, child) = (x(&mut app, 0), x(&mut app, 1));
    let from = bounds(&mut app, ("bar", 0usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(36.), px(0.)));
    assert_eq!((x(&mut app, 0), x(&mut app, 1)), (left + 36., child + 36.));
    up(&mut app, from + point(px(36.), px(0.)));
    assert_eq!(moves(&mut app).len(), 6);
    assert!(moves(&mut app).contains(&set(3, "duedate", 13)));
    assert_eq!(messages(&mut app), 1);
}

#[gpui_kit::test]
fn children_that_stay(cx: &mut TestAppContext) {
    let mut items = plan();
    let other = json!({"id": "5", "key": "MK", "name": "Marketing"});
    items.push(item(
        20,
        TO_DO,
        dates(1, 2, below(1, json!({"project": other}))),
    ));
    let mut app = begin_with(cx, settings("10"), items, |store| {
        let may = May {
            schedule: false,
            ..May::everything()
        };
        know(store, "5", story(), &may);
    });
    pull(&mut app, ("bar", 0usize), 24.);
    assert_eq!(moves(&mut app).len(), 6);
    // It names the one that stays.
    assert_eq!(messages(&mut app), 1);
}

pub(crate) fn sprint(id: u64, state: &str, first: i64, last: i64) -> Reference {
    let name = format!("Sprint {id}");
    let at = |by: i64| format!("{}T10:00:00.000Z", day(by));
    Reference {
        kind: RefKind::Sprint,
        id: id.to_string(),
        name: name.clone(),
        json: json!({"id": id, "name": name, "state": state, "startDate": at(first),
            "endDate": at(last), "originBoardId": 10, "boardId": 10, "goal": "Ship it"}),
    }
}

pub(crate) fn scrum() -> BoardSettings {
    let at = |by: i64| Some(Utc::now() + TimeDelta::days(by));
    let one = |id: u64, active: bool, first: i64, last: i64| Sprint {
        id,
        name: format!("Sprint {id}"),
        goal: Some("Ship it".into()),
        start: at(first),
        end: at(last),
        active,
        board: 10,
        completed: None,
    };
    BoardSettings {
        kind: BoardKind::Scrum,
        sprints: vec![one(31, true, -7, 6), one(32, false, 7, 20)],
        ..settings("10")
    }
}

fn in_sprints(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut items = plan();
    let sprint = json!([{"id": 31, "name": "Sprint 31", "state": "active", "boardId": 10}]);
    items[1].fields[SPRINT] = sprint;
    begin_with(cx, scrum(), items, |store| {
        let all = [
            self::sprint(31, "active", -7, 6),
            self::sprint(32, "future", 7, 20),
        ];
        store.replace_references(RefKind::Sprint, &all).unwrap();
    })
}

#[gpui_kit::test]
fn sprint_zones(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    assert_eq!(bounds(&mut app, ("bar", 1usize)).size.width, px(14. * 12.));
    // It has no edges to pull.
    assert!(!is_there(&mut app, ("end", 1usize)));
    let from = bounds(&mut app, ("bar", 1usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(200.), px(0.)));
    assert!(is_there(&mut app, ("zone", 31u64)) && is_there(&mut app, ("zone", 32u64)));
    let over = |app: &mut TestApp| {
        app.window(|window, _| window.find("held-sprint").label().map(String::from))
    };
    assert_eq!(over(&mut app).unwrap(), "Sprint 32");
    to(&mut app, from + point(px(700.), px(0.)));
    assert_eq!(over(&mut app).unwrap(), "No sprint here");
    to(&mut app, from + point(px(200.), px(0.)));
    up(&mut app, from + point(px(200.), px(0.)));
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert!(matches!(&all[0].change, Change::Field { field, .. } if field == SPRINT));
    assert!(!is_there(&mut app, ("zone", 31u64)));
}

#[gpui_kit::test]
fn sprints_and_releases_on_top(cx: &mut TestAppContext) {
    let mut items = plan();
    items[1].fields["fixVersions"] = json!([{"id": "70", "name": "2.0"}]);
    items[2].fields["fixVersions"] = json!([{"id": "70", "name": "2.0"}]);
    let mut app = begin_with(cx, scrum(), items, |store| {
        let all = [
            self::sprint(30, "closed", -21, -8),
            self::sprint(31, "active", -7, 6),
        ];
        store.replace_references(RefKind::Sprint, &all).unwrap();
        let version = |id: &str, by: i64, more: Value| {
            let mut json = json!({"id": id, "name": format!("Release {id}"), "projectId": 1,
                "releaseDate": day(by).to_string(), "description": "Quotes with VAT"});
            for (field, value) in more.as_object().unwrap() {
                json[field] = value.clone();
            }
            Reference {
                kind: RefKind::Version,
                id: id.into(),
                name: format!("Release {id}"),
                json,
            }
        };
        let all = [
            version("70", 4, json!({})),
            version("71", 5, json!({"released": true})),
            version("72", -4, json!({})),
            version("73", 3, json!({"archived": true})),
        ];
        store.replace_references(RefKind::Version, &all).unwrap();
    });
    for label in [
        "Sprint 30, Closed",
        "Sprint 31, Active",
        "Sprint 32, Future",
        "Release 70, Unreleased",
        "Release 71, Released",
        "Release 72, Overdue",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    assert!(!has_label(&mut app, "Release 73, Unreleased"));
    // They would lie over each other, so each has a line of its own.
    let top = |app: &mut TestApp, id: &'static str| bounds(app, id).top();
    assert!(top(&mut app, "version-70") != top(&mut app, "version-71"));
    assert_eq!(top(&mut app, "sprint-31"), top(&mut app, "sprint-32"));
    app.click("version-70");
    frames(&mut app);
    assert!(is_there(&mut app, "about-top"));
    let texts = app.window(|window, _| window.find("about-top").label().map(String::from));
    assert_eq!(texts.as_deref(), Some("Release 70"));
    press(&mut app, "escape");
    choose(&mut app, &["Releases"]);
    assert!(!has_label(&mut app, "Release 70, Unreleased"));
}

#[gpui_kit::test]
fn create(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    assert!(has_label(&mut app, "Create epic"));
    // Between two rows, with the same parent.
    app.window(|window, cx| {
        window.hover(("open-item", 1usize), cx);
        window.click(("add-after", 1usize), cx);
    });
    frames(&mut app);
    assert_eq!(edits(&mut app).len(), 0);
    type_text(&mut app, "Sand");
    press(&mut app, "enter");
    frames(&mut app);
    let (new, made) = new_ones(&mut app).remove(0);
    assert_eq!(made.fields["parent"]["key"], "AB-1");
    assert_eq!(
        rows(&mut app),
        [
            "1".into(),
            "  2".into(),
            format!("  {new}"),
            "  3".into(),
            "6".into()
        ]
    );
    press(&mut app, "escape");
    app.window(|window, cx| window.click(("add-child", 0usize), cx));
    frames(&mut app);
    press(&mut app, "escape");
    // At the end, it is an epic.
    click_label(&mut app, "Create epic");
    frames(&mut app);
    type_text(&mut app, "Attic");
    press(&mut app, "enter");
    frames(&mut app);
    let (_, made) = new_ones(&mut app).pop().unwrap();
    assert_eq!(made.work_type["id"], EPIC);
}

#[gpui_kit::test]
fn menu_of_a_bar(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    menu_at(&mut app, 1);
    // Also what every work item has.
    assert!(has_label(&mut app, "Copy link"));
    assert!(!has_label(&mut app, "Change colour"));
    click_label(&mut app, "Change dates");
    frames(&mut app);
    click_label(&mut app, "Clear both dates");
    frames(&mut app);
    assert_eq!(
        moves(&mut app),
        [format!("2 {START} null"), "2 duedate null".into()]
    );
    assert!(!is_there(&mut app, ("bar", 1usize)));
}

#[gpui_kit::test]
fn colour_of_an_epic(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let at = bounds(&mut app, ("bar", 0usize)).center();
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    frames(&mut app);
    click_label(&mut app, "Change colour");
    frames(&mut app);
    assert!(has_label(&mut app, "Dark teal"));
    click_label(&mut app, "Orange");
    frames(&mut app);
    assert_eq!(edits(&mut app).len(), 1);
    assert_eq!(edits(&mut app)[0].item, 1);
    // Its children have it too.
    let chart = chart(&mut app);
    let colours = app
        .cx
        .read(|cx| [1, 2].map(|item| chart.read(cx).fill_of(item, cx)));
    let orange = app.cx.read(|cx| crate::ui::bar_colour("orange", cx).fill);
    assert_eq!(colours, [Some(orange); 2]);
}

/// Opens the menu of a bar with the right button.
fn menu_at(app: &mut TestApp, row: usize) {
    let at = bounds(app, ("bar", row)).center();
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    app.settle();
    frames(app);
}

#[gpui_kit::test]
fn change_sprint_in_the_menu(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    menu_at(&mut app, 1);
    // Its dates are those of its sprint.
    assert!(!has_label(&mut app, "Change dates"));
    click_label(&mut app, "Change sprint");
    frames(&mut app);
    click_label(&mut app, "No sprint");
    frames(&mut app);
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert!(matches!(&all[0].change, Change::Field { field, to, .. }
        if field == SPRINT && to.is_null()));
}

/// The press that closes a menu isn't for the empty line below it.
#[gpui_kit::test]
fn closing_a_menu_changes_nothing(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let line = bounds(&mut app, ("line", 3usize)).center().y;
    let at = point(bounds(&mut app, "today-line").center().x, line);
    menu_at(&mut app, 1);
    down(&mut app, at);
    up(&mut app, at);
    assert!(!has_label(&mut app, "Copy link"));
    assert!(moves(&mut app).is_empty());
    app.click("legend");
    frames(&mut app);
    assert!(is_there(&mut app, "legend-lines"));
    down(&mut app, at);
    up(&mut app, at);
    assert!(!is_there(&mut app, "legend-lines"));
    assert!(moves(&mut app).is_empty());
    // Nor the one that ends the edit of a date, with its calendar.
    editable(&mut app);
    change(&mut app, |list, _| {
        list.view.columns[1].field = "duedate".into()
    });
    frames(&mut app);
    click_cell(&mut app, 1, 2, Modifiers::none());
    frames(&mut app);
    let is_editing = |app: &mut TestApp| {
        app.window(|window, _| {
            let places = window.context_stack();
            places.iter().any(|it| it.contains("FieldEditor"))
        })
    };
    assert!(is_editing(&mut app));
    down(&mut app, at);
    up(&mut app, at);
    assert!(!is_editing(&mut app));
    assert!(moves(&mut app).is_empty());
    // The next one does.
    down(&mut app, at);
    up(&mut app, at);
    assert_eq!(moves(&mut app).len(), 2);
}

/// Sync brings the board while its timeline is open for the first time.
#[gpui_kit::test]
fn sprints_come_later(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    open(&mut app, Screen::AllWork);
    // Another board of the space, which this computer doesn't have yet.
    let later = Screen::Timeline {
        space: "1".into(),
        board: Some("11".into()),
    };
    open(&mut app, later);
    let by = |app: &mut TestApp| {
        let list = view(app);
        app.cx
            .read(|cx| list.read(cx).view.time.as_ref().unwrap().by)
    };
    assert_eq!(by(&mut app), By::Dates);
    // Another change doesn't make that a choice.
    press(&mut app, "q");
    let mut board = scrum();
    board.id = "11".into();
    store(&mut app, |store| store.save_board(&board, &[]).unwrap());
    app.sync_says(SyncEvent::BoardChanged { id: "11".into() });
    frames(&mut app);
    assert_eq!(by(&mut app), By::Sprints);
}

/// Sync brings a board whose sprint has no dates yet, and later they are there.
#[gpui_kit::test]
fn first_sprint_comes_later(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    let later = Screen::Timeline {
        space: "1".into(),
        board: Some("11".into()),
    };
    open(&mut app, later.clone());
    let news = |app: &mut TestApp, board: &BoardSettings| {
        store(app, |store| store.save_board(board, &[]).unwrap());
        app.sync_says(SyncEvent::BoardChanged { id: "11".into() });
        frames(app);
        let list = view(app);
        let time = app.cx.read(|cx| list.read(cx).view.time.clone());
        time.unwrap().by
    };
    let mut board = scrum();
    board.id = "11".into();
    let with_dates = board.clone();
    for sprint in &mut board.sprints {
        (sprint.start, sprint.end) = (None, None);
    }
    assert_eq!(news(&mut app, &board), By::Dates);
    // This is saved, but not as a choice of dates. The same after a restart.
    press(&mut app, "q");
    app.restart();
    open(&mut app, later);
    assert_eq!(news(&mut app, &board), By::Dates);
    assert_eq!(news(&mut app, &with_dates), By::Sprints);
}

/// Jira gives a new work item its id while someone holds its bar.
#[gpui_kit::test]
fn real_during_a_drag(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    click_label(&mut app, "Create epic");
    frames(&mut app);
    type_text(&mut app, "Attic");
    press(&mut app, "enter");
    frames(&mut app);
    press(&mut app, "escape");
    frames(&mut app);
    let (new, _) = new_ones(&mut app).remove(0);
    let row = rows(&mut app);
    let row = row.iter().position(|it| *it == new.to_string()).unwrap();
    let line = bounds(&mut app, ("line", row)).center().y;
    let at = point(bounds(&mut app, "today-line").center().x, line);
    down(&mut app, at);
    up(&mut app, at);
    let left = x(&mut app, row);
    let from = bounds(&mut app, ("bar", row)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(24.), px(0.)));
    let real = item(77, TO_DO, dates(0, 13, json!({"summary": "Attic"})));
    crate::create::tests::is_made(&mut app, new, real);
    frames(&mut app);
    assert_eq!(x(&mut app, row), left + 24.);
    let chart = chart(&mut app);
    assert_eq!(app.cx.read(|cx| chart.read(cx).in_hand()), Some((77, 2)));
    up(&mut app, from + point(px(24.), px(0.)));
    let all = moves(&mut app);
    assert!(
        all.contains(&set(77, START, 2)) && all.contains(&set(77, "duedate", 15)),
        "{all:?}"
    );
}

#[gpui_kit::test]
fn view_settings(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    assert_eq!(rows(&mut app), ["1", "  2", "  3", "6"]);
    app.click("timeline-settings");
    assert!(has_label(&mut app, "Finished parents"));
    // Only a board with sprints has that choice.
    assert!(!has_label(&mut app, "Dates of work items"));
    click_label(&mut app, "Show inline hierarchy");
    frames(&mut app);
    // One flat list, with all of it.
    assert_eq!(rows(&mut app), ["1", "2", "5", "3", "4", "6"]);
    app.click("timeline-settings");
    assert!(!has_label(&mut app, "Finished parents"));
    press(&mut app, "escape");
    app.restart();
    open(&mut app, timeline());
    assert_eq!(rows(&mut app).len(), 6);
    choose(&mut app, &["Show inline hierarchy"]);
    set_time(&mut app, |view| view.done_parents = DoneParents::Never);
    assert_eq!(rows(&mut app), ["1", "  2", "  3", "6"]);
    choose(&mut app, &["Colour of the bars", "Status"]);
    let list = view(&mut app);
    let colour = app
        .cx
        .read(|cx| list.read(cx).view.time.clone().unwrap().colour);
    assert_eq!(colour, BarColour::Status);
}

#[gpui_kit::test]
fn legend(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    app.click("legend");
    frames(&mut app);
    for text in [
        "The colour of its epic",
        "The dates come from its child items",
        "A child item has no date at this side",
        "Only one date",
        "A version that is late",
    ] {
        assert!(has_label(&mut app, text), "{text}");
    }
    press(&mut app, "escape");
    set_time(&mut app, |view| {
        view.colour = BarColour::Field("assignee".into(), Default::default());
    });
    app.click("legend");
    frames(&mut app);
    assert!(has_label(&mut app, "Kim"));
    app.click("colour-kim");
    frames(&mut app);
    let name = app.window(|_, cx| crate::ui::card_colour(CardColour::Red, cx).0);
    click_label(&mut app, name);
    let list = view(&mut app);
    let colour = app
        .cx
        .read(|cx| list.read(cx).view.time.clone().unwrap().colour);
    let BarColour::Field(_, all) = colour else {
        panic!("no field")
    };
    assert_eq!(all["kim"], CardColour::Red);
}

#[gpui_kit::test]
fn columns(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    // One of its two children is done.
    assert!(is_there(&mut app, ("progress", 1u64)));
    assert!(has_label(&mut app, "1 of 2 done"));
    assert!(!is_there(&mut app, ("progress", 3u64)));
    choose(&mut app, &["Progress"]);
    assert!(!is_there(&mut app, ("progress", 1u64)));
    let list = view(&mut app);
    let ids = app.cx.read(|cx| {
        let fields = list.read(cx).table.read(cx).fields(cx).iter();
        fields.map(|it| it.id.clone()).collect::<Vec<_>>()
    });
    assert_eq!(ids, [WORK, "status", "assignee"]);
}

#[gpui_kit::test]
fn filters(cx: &mut TestAppContext) {
    let filter = CustomFilter {
        id: 3,
        name: "Mine".into(),
        jql: "assignee = kim".into(),
    };
    let settings = BoardSettings {
        custom_filters: vec![filter],
        ..settings("10")
    };
    let mut app = begin_with(cx, settings, plan(), |_| {});
    app.click("board-filters");
    click_label(&mut app, "Mine");
    frames(&mut app);
    // The parent of a match stays, muted.
    assert_eq!(rows(&mut app), ["1~", "  2"]);
    app.click("clear-all");
    frames(&mut app);
    assert_eq!(rows(&mut app).len(), 4);
}

#[gpui_kit::test]
fn no_start_field(cx: &mut TestAppContext) {
    let mut app = begin_with(cx, settings("10"), plan(), |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.retain(|it| it.id != START);
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    assert!(has_label(&mut app, "This space has no start date"));
    let bar = bounds(&mut app, ("bar", 1usize));
    let today = bounds(&mut app, "today-line").center().x;
    assert!((f32::from(bar.left() - today) - 60.).abs() < 10.);
    app.click("no-start");
    assert!(app.cx.opened_url().is_some());
}

#[gpui_kit::test]
fn empty(cx: &mut TestAppContext) {
    let lone = vec![item(4, TO_DO, json!({})), item(5, TO_DO, json!({}))];
    let mut app = begin(cx, lone);
    assert!(has_label(&mut app, "No epics on this board"));
    app.click("one-list");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["4", "5"]);
}

#[gpui_kit::test]
fn nothing_at_all(cx: &mut TestAppContext) {
    let mut app = begin(cx, Vec::new());
    assert!(has_label(&mut app, "No work items yet"));
    app.click("create-first");
    let is_open = app.window(|window, cx| window.has_active_dialog(cx));
    assert!(is_open || has_label(&mut app, "Summary"));
}

/// Many kanban boards leave epics out with their filter.
#[gpui_kit::test]
fn epics_left_out(cx: &mut TestAppContext) {
    let settings = BoardSettings {
        filter: Some("issuetype != 10 ORDER BY Rank".into()),
        ..settings("10")
    };
    let mut app = begin_with(cx, settings, plan(), |_| {});
    assert!(has_label(
        &mut app,
        "The filter of this board may leave out epics"
    ));
    app.click("flat-epics");
    frames(&mut app);
    assert_eq!(rows(&mut app), ["2", "5", "3", "4"]);
}

#[gpui_kit::test]
fn board_that_needs_jira(cx: &mut TestAppContext) {
    let hard = BoardSettings {
        filter: Some("text ~ roof ORDER BY Rank".into()),
        ..settings("10")
    };
    let mut app = begin_with(cx, hard, plan(), |_| {});
    let offline = "Jira has to answer this board's filter, and there is no connection";
    assert!(has_label(&mut app, offline));
    connect(&mut app, Fake::default());
    crate::board::tests::news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    frames(&mut app);
    let waiting = "Waiting for Jira to answer this board's filter";
    assert!(has_label(&mut app, waiting));
    store(&mut app, |store| {
        let ids = jirst_core::board::Answer::Ids {
            ids: vec![1, 2],
            at: Utc::now(),
        };
        store.save_answers("10", &[(String::new(), ids)]).unwrap();
    });
    crate::board::tests::news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    frames(&mut app);
    assert_eq!(rows(&mut app), ["1", "  2"]);
}

#[gpui_kit::test]
fn may_not_change(cx: &mut TestAppContext) {
    let mut app = begin_with(cx, settings("10"), plan(), |store| {
        let may = May {
            schedule: false,
            ..May::everything()
        };
        know(store, "1", story(), &may);
    });
    assert!(!is_there(&mut app, ("end", 1usize)));
    pull(&mut app, ("bar", 1usize), 48.);
    press(&mut app, "shift-right");
    assert!(moves(&mut app).is_empty());
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let chart = chart(&mut app);
    app.window(|window, cx| chart.update(cx, |chart, cx| chart.take_focus(window, cx)));
    press(&mut app, "down");
    press(&mut app, "down");
    frames(&mut app);
    press(&mut app, "shift-right");
    frames(&mut app);
    assert_eq!(moves(&mut app), [set(2, START, -4), set(2, "duedate", 6)]);
    press(&mut app, "alt-right");
    frames(&mut app);
    assert!(moves(&mut app).contains(&set(2, "duedate", 7)));
    press(&mut app, "alt-left");
    press(&mut app, "shift-left");
    frames(&mut app);
    let first = seen(&mut app).0;
    press(&mut app, "right");
    frames(&mut app);
    assert!(seen(&mut app).0 > first);
    press(&mut app, "left");
    frames(&mut app);
    assert_eq!(seen(&mut app).0, first);
    press(&mut app, "enter");
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(2));
}

#[gpui_kit::test]
fn keyboard_by_sprint(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    let chart = chart(&mut app);
    app.window(|window, cx| chart.update(cx, |chart, cx| chart.take_focus(window, cx)));
    press(&mut app, "down");
    press(&mut app, "down");
    press(&mut app, "alt-right");
    frames(&mut app);
    assert_eq!(said(&mut app), "Its dates come from its sprint");
    press(&mut app, "shift-right");
    frames(&mut app);
    assert_eq!(said(&mut app), "Moved to Sprint 32");
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert!(matches!(&all[0].change, Change::Field { field, to, .. }
        if field == SPRINT && to["id"] == 32));
    press(&mut app, "shift-right");
    frames(&mut app);
    assert_eq!(said(&mut app), "There is no other open sprint that way");
    assert_eq!(edits(&mut app).len(), 1);
}

/// The keyboard brings a bar in view, and a narrow bar is all for moving it.
#[gpui_kit::test]
fn bars_out_of_view_and_narrow_ones(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let chart = chart(&mut app);
    app.window(|window, cx| chart.update(cx, |chart, cx| chart.take_focus(window, cx)));
    app.window(|window, cx| {
        window.scroll("bars", ScrollDelta::Pixels(point(px(-3000.), px(0.))), cx)
    });
    frames(&mut app);
    assert!(x(&mut app, 1) < 0.);
    press(&mut app, "down");
    press(&mut app, "down");
    frames(&mut app);
    let (bars, bar) = (bounds(&mut app, "bars"), bounds(&mut app, ("bar", 1usize)));
    assert!(bar.right() > bars.left() && bar.left() < bars.right());

    assert!(is_there(&mut app, ("end", 1usize)));
    press(&mut app, "y");
    frames(&mut app);
    assert!(is_there(&mut app, ("bar", 1usize)) && !is_there(&mut app, ("end", 1usize)));
    // A hand that isn't steady still clicks.
    let from = bounds(&mut app, ("bar", 1usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(3.), px(0.)));
    up(&mut app, from + point(px(3.), px(0.)));
    assert!(moves(&mut app).is_empty());
}

#[gpui_kit::test]
fn click_an_empty_line(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let today = bounds(&mut app, "today-line").center().x;
    let line = bounds(&mut app, ("line", 3usize)).center().y;
    let at = point(today, line);
    down(&mut app, at);
    up(&mut app, at);
    assert_eq!(moves(&mut app), [set(6, START, 0), set(6, "duedate", 13)]);
}

#[gpui_kit::test]
fn reorder_rows(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    drag(&mut app, 2, 3, 0.5);
    let all = moves(&mut app);
    assert_eq!(all, ["3 parent AB-6"]);
}

#[gpui_kit::test]
fn several(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    app.window(|window, cx| window.click(("tick", 1usize), cx));
    app.window(|window, cx| window.click(("tick", 2usize), cx));
    app.settle();
    let ticked = with(&mut app, |shell, _, cx| shell.several(cx));
    assert_eq!(ticked, [2, 3]);
}

#[gpui_kit::test]
fn sprints_or_dates(cx: &mut TestAppContext) {
    let mut app = in_sprints(cx);
    choose(&mut app, &["Dates of work items", "Their own"]);
    let list = view(&mut app);
    let by = app
        .cx
        .read(|cx| list.read(cx).view.time.clone().unwrap().by);
    assert_eq!(by, By::Dates);
    assert_eq!(bounds(&mut app, ("bar", 1usize)).size.width, px(11. * 12.));
    let zoom = app
        .cx
        .read(|cx| list.read(cx).view.time.clone().unwrap().zoom);
    assert_eq!(zoom, Zoom::Months);
}

#[gpui_kit::test]
fn for_a_screen_reader(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let long = |by: i64| {
        let day = day(by);
        let format = match day.format("%Y").to_string() == Utc::now().format("%Y").to_string() {
            true => "%-d %B",
            false => "%-d %B %Y",
        };
        day.format(format).to_string()
    };
    let text = format!(
        "AB-1, VAT on quotes, {} to {}, x, Assignee: Unassigned, 1 of 2 done",
        long(-10),
        long(20)
    );
    let line = app.window(|window, _| window.find(("line", 0usize)).label().map(String::from));
    assert_eq!(line.unwrap(), text);
}

/// The bars take their colours from the theme, light and dark.
#[gpui_kit::test]
fn colours_differ(cx: &mut TestAppContext) {
    let app = &mut begin(cx, plan());
    app.window(|_, cx| {
        let fills = ["purple", "dark_purple", "green"].map(|it| crate::ui::bar_colour(it, cx).fill);
        assert!(fills[0] != fills[1] && fills[1] != fills[2] && fills[0] != cx.roles().page);
    });
}

/// The names get the room that the other columns leave, and give it back.
#[gpui_kit::test]
fn names_take_the_room(cx: &mut TestAppContext) {
    let mut app = begin(cx, plan());
    let width = |app: &mut TestApp| bounds(app, cell_id(1, 1)).size.width;
    let own = width(&mut app);
    let by = |app: &mut TestApp, by: f32| {
        pull(app, "split-grip", by);
        frames(app);
    };
    // Two columns beside it, which didn't all fit.
    by(&mut app, 200.);
    let wide = width(&mut app);
    assert!(wide > own + px(60.), "{wide} {own}");
    let last = bounds(&mut app, cell_id(1, 3)).right();
    let split = bounds(&mut app, "split-grip").left();
    assert!(last <= split && last > split - px(20.), "{last} {split}");
    // Pulled narrower than that room: it stays, and is not kept.
    let list = view(&mut app);
    let table = app.cx.read(|cx| list.read(cx).table.clone());
    let pulled = vec![px(36.), wide - px(50.)];
    app.window(|_, cx| table.update(cx, |table, cx| table.drag_to(pulled, cx)));
    frames(&mut app);
    assert_eq!(width(&mut app), wide);
    by(&mut app, -200.);
    assert_eq!(width(&mut app), own);
    // Nobody chose that width.
    let kept = app.cx.read(|cx| list.read(cx).view.columns[0].width);
    assert_eq!(kept, Some(310.));
}

/// A board that can have sprints, but has none with dates yet.
#[gpui_kit::test]
fn no_sprints_yet(cx: &mut TestAppContext) {
    let by = |app: &mut TestApp| {
        let list = view(app);
        app.cx
            .read(|cx| list.read(cx).view.time.as_ref().unwrap().by)
    };
    // Jira makes the first one itself, without dates.
    let mut none = scrum();
    none.sprints.remove(0);
    (none.sprints[0].start, none.sprints[0].end) = (None, None);
    let mut app = begin_with(cx, none, plan(), |store| {
        let json = json!({"state": "future", "originBoardId": 10});
        let all = [Reference {
            json,
            ..sprint(32, "future", 0, 0)
        }];
        store.replace_references(RefKind::Sprint, &all).unwrap();
    });
    assert_eq!(by(&mut app), By::Dates);
    assert!(is_there(&mut app, ("bar", 1usize)));
}

/// Between two sprints there are only closed ones.
#[gpui_kit::test]
fn only_closed_sprints(cx: &mut TestAppContext) {
    let none = BoardSettings {
        sprints: vec![],
        ..scrum()
    };
    let mut app = begin_with(cx, none, plan(), |store| {
        let all = [sprint(30, "closed", -20, -8)];
        store.replace_references(RefKind::Sprint, &all).unwrap();
    });
    let list = view(&mut app);
    let by = app
        .cx
        .read(|cx| list.read(cx).view.time.as_ref().unwrap().by);
    assert_eq!(by, By::Sprints);
}

#[gpui_kit::test]
fn a_bar_in_a_tab(cx: &mut TestAppContext) {
    use crate::window_tabs::tests::tabs;
    use gpui_kit::{MouseButton, test::TestEventExt};
    let mut app = begin(cx, plan());
    let chart = chart(&mut app);
    app.window(|window, cx| {
        let at = window.find(("bar", 1usize)).bounds().center();
        window.pointer_down(at, MouseButton::Middle, cx);
        window.pointer_up(at, MouseButton::Middle, cx);
    });
    frames(&mut app);
    assert_eq!(tabs(&mut app), ["*Timeline: Alpha board", "AB-2"]);
    app.window(|window, cx| chart.update(cx, |chart, cx| chart.take_focus(window, cx)));
    press(&mut app, "down");
    press(&mut app, "secondary-enter");
    frames(&mut app);
    let all = ["*Timeline: Alpha board", "AB-2", "AB-1"];
    assert_eq!(tabs(&mut app), all);
}
