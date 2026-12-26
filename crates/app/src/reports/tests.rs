mod epics;
mod flow;
mod work_items;

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    ClipboardEntry, TestAppContext, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    board::{BoardKind, BoardSettings, Sprint},
    edits::{Change, StatusRef},
    log::{Entry, Fetched, Logged},
    model::{RefKind, Reference, WorkItem},
    store::Store,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, boards, changed, click_label, has_label, is_on_screen, item, lists,
        news, press, settings, store, type_text,
    },
    edit::tests::with,
    testing::TestApp,
};

pub(crate) const SPRINT: &str = "customfield_4";
pub(crate) const POINTS: &str = "customfield_6";

pub(crate) fn at(text: &str) -> DateTime<Utc> {
    format!("2026-{text}:00Z").parse().unwrap()
}

/// 8 points of work, from 5 to 16 January.
pub(crate) fn closed() -> Sprint {
    Sprint {
        id: 21,
        name: "Sprint 21".into(),
        goal: Some("Tickets on every phone".into()),
        end: Some(at("01-16T09:00")),
        active: false,
        start: Some(at("01-05T09:00")),
        board: 10,
        completed: Some(at("01-16T09:00")),
    }
}

pub(crate) fn active() -> Sprint {
    let now = Utc::now();
    Sprint {
        id: 22,
        name: "Sprint 22".into(),
        goal: None,
        end: Some(now + TimeDelta::days(5)),
        active: true,
        start: Some(now - TimeDelta::days(5)),
        board: 10,
        completed: None,
    }
}

pub(crate) fn scrum(sprints: Vec<Sprint>) -> BoardSettings {
    BoardSettings {
        kind: BoardKind::Scrum,
        estimate: Some(POINTS.into()),
        sprints,
        ..settings("10")
    }
}

pub(crate) fn in_jira(sprint: &Sprint) -> Reference {
    let time = |at: Option<DateTime<Utc>>| at.map(|at| at.to_rfc3339());
    let state = if sprint.active { "active" } else { "closed" };
    let json = json!({"id": sprint.id, "name": sprint.name, "state": state, "goal": sprint.goal,
        "startDate": time(sprint.start), "endDate": time(sprint.end),
        "completeDate": time(sprint.completed), "originBoardId": sprint.board});
    Reference {
        kind: RefKind::Sprint,
        id: sprint.id.to_string(),
        name: sprint.name.clone(),
        json,
    }
}

/// What changed: when, the field, from and to.
pub(crate) type Moved<'a> = (DateTime<Utc>, Logged, &'a str, &'a str);

fn points() -> Logged {
    Logged::Estimate(POINTS.into())
}

/// A work item from 1 January, in these sprints now.
pub(crate) fn made(
    id: u64,
    status: usize,
    (own, sprints): (Option<f64>, &[u64]),
    moves: &[Moved],
) -> (WorkItem, Vec<Entry>) {
    let sprints = sprints.iter().map(
        |id| json!({"id": id, "name": format!("Sprint {id}"), "state": "closed", "boardId": 10}),
    );
    let fields = json!({POINTS: own, SPRINT: sprints.collect::<Vec<_>>(),
        "created": "2026-01-01T09:00:00.000+0000"});
    let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let moves = moves
        .iter()
        .zip(1..)
        .map(|((at, field, from, to), n)| Entry {
            id: id * 100 + n,
            at: *at,
            by: None,
            field: field.clone(),
            from: filled(from),
            to: filled(to),
        });
    (item(id, status, fields), moves.collect())
}

/// In sprint 21: 1 is done on the 7th, 2 gets half a point more, 3 comes later and is done, and 4
/// goes. 5 was done before.
pub(crate) fn work() -> Vec<(WorkItem, Vec<Entry>)> {
    let planned = |to| (at("01-02T09:00"), Logged::Sprint, "", to);
    let done = |day: &str| (at(day), Logged::Status, "0", "2");
    vec![
        made(
            1,
            DONE,
            (Some(3.), &[21]),
            &[planned("21"), done("01-07T10:00")],
        ),
        made(
            2,
            DOING,
            (Some(3.5), &[21]),
            &[planned("21"), (at("01-08T10:00"), points(), "3", "3.5")],
        ),
        made(
            3,
            DONE,
            (Some(5.), &[21]),
            &[
                (at("01-09T10:00"), Logged::Sprint, "", "21"),
                done("01-12T10:00"),
            ],
        ),
        made(
            4,
            TO_DO,
            (Some(2.), &[]),
            &[planned("21"), (at("01-13T10:00"), Logged::Sprint, "21", "")],
        ),
        made(
            5,
            DONE,
            (Some(1.), &[21]),
            &[done("01-03T10:00"), planned("21")],
        ),
    ]
}

/// Two work items in the active sprint.
pub(crate) fn work_now() -> Vec<(WorkItem, Vec<Entry>)> {
    let planned = (Utc::now() - TimeDelta::days(6), Logged::Sprint, "", "22");
    let moves = [planned];
    vec![
        made(11, TO_DO, (Some(3.), &[22]), &moves),
        made(12, DOING, (Some(5.), &[22]), &moves),
    ]
}

fn fields() -> Vec<String> {
    let all = [
        "status",
        "resolution",
        "timeoriginalestimate",
        "timeestimate",
        "timespent",
        "fixVersions",
        "child",
        SPRINT,
        POINTS,
    ];
    all.map(String::from).into()
}

pub(crate) fn fill(store: &mut Store, settings: &BoardSettings, work: &[(WorkItem, Vec<Entry>)]) {
    lists(store);
    let mut fields = store.references(RefKind::Field).unwrap();
    for (id, name, custom) in [
        (SPRINT, "Sprint", "com.pyxis.greenhopper.jira:gh-sprint"),
        (
            POINTS,
            "Story Points",
            "com.atlassian.jira.plugin.system.customfieldtypes:float",
        ),
    ] {
        fields.push(Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "clauseNames": [name],
                "schema": {"custom": custom}}),
        });
    }
    store.replace_references(RefKind::Field, &fields).unwrap();
    let items: Vec<_> = work.iter().map(|(item, _)| item.clone()).collect();
    store.save_work_items(&items).unwrap();
    store.save_board(settings, &[]).unwrap();
}

pub(crate) fn know(store: &mut Store, work: &[(WorkItem, Vec<Entry>)]) {
    let all = work
        .iter()
        .map(|(item, moves)| (item.id, item.updated, moves.clone()));
    let all: Vec<Fetched> = all.collect();
    store.save_log(&all, &fields()).unwrap();
}

/// Board 10 is open, with these closed sprints and this work, and all of its history.
pub(crate) fn open<'a>(
    cx: &'a mut TestAppContext,
    settings: BoardSettings,
    closed: &[Sprint],
    work: &[(WorkItem, Vec<Entry>)],
) -> TestApp<'a> {
    let mut app = TestApp::with_copy(cx, boards(), |store| {
        fill(store, &settings, work);
        know(store, work);
        let closed: Vec<_> = closed.iter().map(in_jira).collect();
        store.save_closed_sprints("10", &closed).unwrap();
        store.set_setting("app.recent_boards", r#"["10"]"#).unwrap();
    });
    // High enough for a chart with its whole table.
    let handle = app.handle;
    let window = gpui_kit::VisualTestContext::from_window(handle, app.cx);
    window.simulate_resize(size(px(1280.), px(1400.)));
    app.settle();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app
}

fn show(app: &mut TestApp, report: Report) {
    with(app, |shell, window, cx| {
        let to = Screen::Reports {
            board: "10".into(),
            report: Some(report),
            about: None,
        };
        shell.go(to, window, cx);
    });
}

pub(crate) fn here(app: &mut TestApp) -> Screen {
    with(app, |shell, _, _| {
        shell.screens.here.clone().unwrap().screen
    })
}

/// What a screen reader hears of elements whose id starts like this.
pub(crate) fn labels(app: &mut TestApp, start: &str) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with(start))
        });
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let report = window.elements().into_iter();
        // The sidebar has rows too.
        let rows = report.filter(|it| it.path().iter().any(|id| id.to_string() == "report"));
        let rows = rows.filter(|it| it.path().last().unwrap().to_string().starts_with("row-"));
        rows.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

pub(crate) fn has_text(app: &mut TestApp, text: &str) -> bool {
    app.window(|window, _| {
        let all = window.elements();
        all.iter()
            .any(|it| it.label().is_some_and(|it| it.contains(text)))
    })
}

pub(crate) fn in_panel(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| shell.panel.read(cx).item())
}

/// The names of the reports, group by group, and what one says instead of what it is for.
fn listed(app: &mut TestApp) -> Vec<String> {
    let all = labels(app, "report-");
    let short = |it: String| match it.split_once(". Needs") {
        Some((name, needs)) => format!("{name}: Needs{needs}"),
        None => it.split_once('.').unwrap().0.into(),
    };
    all.into_iter().map(short).collect()
}

#[test]
fn reports_per_board() {
    let names = |settings: &BoardSettings, has_closed| {
        let all = super::reports(settings, has_closed, true).into_iter();
        let all = all.map(|it| (it.report, it.needs));
        all.collect::<Vec<_>>()
    };
    let sprints = [Report::Burndown, Report::Burnup, Report::Sprint];
    let mut scrum = scrum(Vec::new());
    let found = names(&scrum, false);
    let needs = Some("Needs a sprint that has started");
    assert!(sprints.iter().all(|it| found.contains(&(*it, needs))));
    assert!(found.contains(&(Report::Velocity, Some("Needs a completed sprint"))));
    scrum.sprints = vec![active()];
    let found = names(&scrum, false);
    assert!(sprints.iter().all(|it| found.contains(&(*it, None))));
    assert!(names(&scrum, true).contains(&(Report::Velocity, None)));

    // What Jira lists for each kind, also before it is built.
    let has = |kind, report: Report| report.is_for(kind);
    let team = |sprints| BoardKind::Team {
        sprints,
        backlog: true,
    };
    for (report, on_scrum, on_kanban, on_team, without_sprints) in [
        (Report::Burndown, true, false, true, false),
        (Report::Velocity, true, false, true, false),
        (Report::Sprint, true, false, false, false),
        (Report::Epic, true, false, false, false),
        (Report::Flow, true, true, true, true),
        (Report::Control, true, true, false, false),
        (Report::Cycle, false, false, true, true),
        (Report::Pie, true, true, true, true),
    ] {
        assert_eq!(has(BoardKind::Scrum, report), on_scrum, "{report:?}");
        assert_eq!(has(BoardKind::Kanban, report), on_kanban, "{report:?}");
        assert_eq!(has(team(true), report), on_team, "{report:?}");
        assert_eq!(has(team(false), report), without_sprints, "{report:?}");
    }
}

#[gpui_kit::test]
fn list_with_groups(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &work_now());
    app.click("tab-reports");
    assert!(is_on_screen(&mut app, "Agile"));
    let first = [
        "Burndown chart",
        "Burnup chart",
        "Sprint report",
        "Velocity chart: Needs a completed sprint",
    ];
    assert_eq!(listed(&mut app)[..4], first);
    // One that needs something doesn't open.
    app.click("report-Velocity");
    assert!(is_on_screen(&mut app, "report-Velocity"));

    app.click("report-Sprint");
    assert!(has_label(&mut app, "Sprint report"));
    app.click("to-reports");
    assert_eq!(listed(&mut app)[..2], ["Sprint report", "Burndown chart"]);

    // A closed sprint comes in while the list is open.
    store(&mut app, |store| {
        store
            .save_closed_sprints("10", &[in_jira(&closed())])
            .unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert!(listed(&mut app).contains(&"Velocity chart".to_string()));
}

#[gpui_kit::test]
fn history_is_coming(cx: &mut TestAppContext) {
    let work = work();
    let settings = BoardSettings {
        filter: Some("assignee is EMPTY".into()),
        ..scrum(Vec::new())
    };
    // The history of another board is here already.
    let mut other = made(9, DOING, (None, &[]), &[]);
    other.0.fields["assignee"] = json!({"accountId": "kim", "displayName": "Kim"});
    let mut app = open(cx, settings.clone(), &[closed()], &[other]);
    store(&mut app, |store| fill(store, &settings, &work));
    news(&mut app, changed(&[1, 2, 3, 4, 5]));
    show(&mut app, Report::Burndown);
    assert!(rows(&mut app).is_empty());
    assert!(has_text(&mut app, "Reading the history of your work items"));

    store(&mut app, |store| know(store, &work[..4]));
    let ids = vec![1, 2, 3, 4];
    let state = store(&mut app, |store| store.history_state().unwrap());
    news(&mut app, SyncEvent::HistoryChanged { items: ids, state });
    // There is no Jira here to ask.
    let note = "The history of 1 work item isn't here yet. It needs a connection.";
    assert!(has_label(&mut app, note));
    assert!(!rows(&mut app).is_empty());

    store(&mut app, |store| know(store, &work));
    let state = store(&mut app, |store| store.history_state().unwrap());
    let items = vec![5];
    news(&mut app, SyncEvent::HistoryChanged { items, state });
    assert!(!has_label(&mut app, note));
}

/// Of sprint 21, without the first and last ones.
const STEPS: [&str; 7] = [
    "5 Jan 2026, 09:00, 3 work items, Sprint started, Up: 8, Left: 8",
    "7 Jan 2026, 10:00, AB-1, Completed, Work item 1, Down: 3, Left: 5",
    "8 Jan 2026, 10:00, AB-2, Estimate changed from 3 to 3.5, Work item 2, Up: 0.5, Left: 5.5",
    "9 Jan 2026, 10:00, AB-3, Added to the sprint, Work item 3, Up: 5, Left: 10.5",
    "12 Jan 2026, 10:00, AB-3, Completed, Work item 3, Down: 5, Left: 5.5",
    "13 Jan 2026, 10:00, AB-4, Removed from the sprint, Work item 4, Down: 2, Left: 3.5",
    "16 Jan 2026, 09:00, AB-2, Sprint completed, Work item 2, Left: 3.5",
];

#[gpui_kit::test]
fn burndown(cx: &mut TestAppContext) {
    let mut work = work();
    work.extend(work_now());
    let mut app = open(cx, scrum(vec![active()]), &[closed()], &work);
    show(&mut app, Report::Burndown);
    // The active one first.
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
    assert!(has_label(&mut app, "Count by: Story Points"));
    app.click("sprint");
    click_label(&mut app, "Sprint 21");
    assert!(has_label(&mut app, "Sprint: Sprint 21"));
    assert_eq!(rows(&mut app), STEPS);

    app.click("count-by");
    click_label(&mut app, "Work items");
    let first = "5 Jan 2026, 09:00, 3 work items, Sprint started, Up: 3, Left: 3";
    assert_eq!(rows(&mut app)[0], first);

    // The bands go, and the guideline stays flat on them.
    let bands = |app: &mut TestApp| {
        worked::<burndown::Burndown, _>(app, |_, options, _| options.hides_days_off)
    };
    assert!(!bands(&mut app));
    app.click("days-off");
    assert!(bands(&mut app));
}

/// Looks at the open report.
fn worked<R: frame::ReportView, T>(
    app: &mut TestApp,
    look: impl FnOnce(&R::Numbers, &R::Options, &known::Known) -> T,
) -> T {
    with(app, |shell, _, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<R>>().expect("another report");
        frame.read(cx).look(look)
    })
}

#[gpui_kit::test]
fn last_closed_sprint_without_an_active_one(cx: &mut TestAppContext) {
    let mut older = closed();
    (older.id, older.name) = (20, "Sprint 20".into());
    older.completed = Some(at("01-04T09:00"));
    let mut app = open(cx, scrum(Vec::new()), &[older, closed()], &work());
    show(&mut app, Report::Burndown);
    assert!(has_label(&mut app, "Sprint: Sprint 21"));
}

#[gpui_kit::test]
fn time_left(cx: &mut TestAppContext) {
    let hour = 3600.;
    let mut one = made(
        1,
        DOING,
        (None, &[21]),
        &[(at("01-02T09:00"), Logged::Sprint, "", "21")],
    );
    for (field, value) in [("timeestimate", 4. * hour), ("timespent", 2. * hour)] {
        one.0.fields[field] = json!(value);
    }
    for (n, field, from, to) in [
        (7, Logged::TimeLeft, "21600", "14400"),
        (8, Logged::TimeSpent, "", "7200"),
    ] {
        one.1.push(Entry {
            id: n,
            at: at("01-08T10:00"),
            by: None,
            field,
            from: (!from.is_empty()).then(|| from.into()),
            to: Some(to.into()),
        });
    }
    let settings = BoardSettings {
        estimate: Some("timeestimate".into()),
        ..scrum(Vec::new())
    };
    let mut app = open(cx, settings, &[closed()], &[one]);
    show(&mut app, Report::Burndown);
    let found = rows(&mut app);
    assert_eq!(
        found[1],
        "8 Jan 2026, 10:00, AB-1, Time logged, Work item 1, Down: 2h, Left: 4h"
    );
    let spent = worked::<burndown::Burndown, _>(&mut app, |numbers, _, _| {
        let spent = numbers.report.spent.clone().unwrap();
        spent.last().unwrap().1
    });
    assert_eq!(spent, 2. * hour);
}

/// The board estimates in time, and its work has story points too.
#[gpui_kit::test]
fn story_points_beside_time(cx: &mut TestAppContext) {
    let settings = BoardSettings {
        estimate: Some("timeoriginalestimate".into()),
        ..scrum(Vec::new())
    };
    let mut app = open(cx, settings, &[closed()], &work());
    store(&mut app, |store| {
        let mut points = store.references(RefKind::Field).unwrap();
        points.retain(|it| it.id == POINTS);
        points[0].json["schema"] = json!({"type": "number", "custom": "x:float"});
        points[0].json["untranslatedName"] = json!("Story Points");
        store.save_references(&points).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    for report in [Report::Burndown, Report::Burnup] {
        show(&mut app, report);
        app.click("count-by");
        click_label(&mut app, "Story Points");
        assert!(has_label(&mut app, "Count by: Story Points"));
        let first = &rows(&mut app)[0];
        assert!(first.contains(": 8"), "{first}");
    }
}

#[gpui_kit::test]
fn burnup(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Burnup);
    let found = rows(&mut app);
    let first = "5 Jan 2026, 09:00, 3 work items, Sprint started, Completed: 0, Scope: 8";
    let last = "16 Jan 2026, 09:00, AB-2, Sprint completed, Work item 2, Completed: 8, Scope: 11.5";
    assert_eq!((found[0].as_str(), found[6].as_str()), (first, last));
}

#[gpui_kit::test]
fn sprint_report(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Sprint);
    for text in [
        "Tickets on every phone",
        "Completed on 16 Jan 2026",
        "5 Jan 2026 – 16 Jan 2026",
    ] {
        assert!(has_text(&mut app, text), "{text}");
    }
    let note = "1 of the commitment was done before the sprint started, so it isn't in the chart";
    assert!(has_label(&mut app, note));
    // Everything is on the page, but not always on the screen.
    let lists = worked::<sprint::SprintReport, _>(&mut app, |numbers, _, known| {
        let all = <sprint::SprintReport as frame::ReportView>::sections(numbers, known);
        let all = all.iter().map(|section| {
            let rows = section.rows.iter().map(|row| {
                let cells = row.cells.iter().map(|it| match it.star {
                    Some(star) => format!("{} ({star})", it.text),
                    None => it.text.to_string(),
                });
                cells.collect::<Vec<_>>().join(", ")
            });
            (
                section.title.clone().unwrap().text,
                rows.collect::<Vec<_>>(),
            )
        });
        all.collect::<Vec<_>>()
    });
    let row = |id, status: &str, points: &str| {
        format!("AB-{id}, Work item {id}, Story, Hoog, {status}, {points}")
    };
    let added = row(3, "Done", "5").replace("AB-3", "AB-3 (Added after the sprint started)");
    assert_eq!(
        lists,
        [
            (
                "Completed work items".into(),
                vec![row(1, "Done", "3"), added]
            ),
            (
                "Work items not completed".into(),
                vec![row(2, "Doing", "3 → 3.5")]
            ),
            (
                "Completed outside of this sprint".into(),
                vec![row(5, "Done", "1")]
            ),
            (
                "Removed from this sprint".into(),
                vec![row(4, "To do", "2")]
            ),
        ]
    );

    // A list without work items isn't there.
    store(&mut app, |store| {
        let all = work().split_off(4);
        let (mut five, moves) = all.into_iter().next().unwrap();
        five.updated += TimeDelta::seconds(5);
        five.fields[SPRINT] = Value::Null;
        store.save_work_items(&[five.clone()]).unwrap();
        know(store, &[(five, moves[..1].to_vec())]);
    });
    news(&mut app, changed(&[5]));
    assert!(!has_label(
        &mut app,
        "Completed outside of this sprint: 1 work item"
    ));
    assert!(has_label(&mut app, "Completed work items: 2 work items"));

    click_label(&mut app, "Completed work items: open in All work");
    assert_eq!(here(&mut app), Screen::AllWork);
    let jql = with(&mut app, |shell, _, cx| {
        let all_work = shell.screens.all_work().unwrap();
        all_work.read(cx).jql().to_string()
    });
    assert_eq!(jql, "key IN (AB-1, AB-3)");
}

#[gpui_kit::test]
fn velocity_chart(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Velocity);
    // What was done before the start is in the commitment, as in Jira.
    assert_eq!(rows(&mut app), ["Sprint 21, Commitment: 9, Completed: 8"]);
    let average = worked::<velocity::Velocity, _>(&mut app, |numbers, _, _| numbers.average());
    assert_eq!(average, Some(8.));
    // The report of that sprint has the work items behind a bar.
    app.click("row-0-0");
    let report = Screen::Reports {
        board: "10".into(),
        report: Some(Report::Sprint),
        about: None,
    };
    assert_eq!(here(&mut app), report);
    assert!(has_label(&mut app, "Sprint: Sprint 21"));

    store(&mut app, |store| {
        store.save_closed_sprints("10", &[]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    show(&mut app, Report::Velocity);
    assert!(rows(&mut app).is_empty());
    let empty = app.window(|window, _| {
        let all = window.elements();
        all.iter().any(|it| {
            it.label()
                .is_some_and(|it| it.starts_with("Velocity chart. Needs a completed sprint"))
        })
    });
    assert!(empty);
}

#[gpui_kit::test]
fn opens_work_items(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Burndown);
    app.click("row-0-1");
    assert_eq!(in_panel(&mut app), Some(1));
    with(&mut app, |shell, window, cx| shell.close_panel(window, cx));

    // The second point with the keyboard, which is the same step.
    focus_chart(&mut app);
    press(&mut app, "right");
    press(&mut app, "right");
    // The point says what happened there.
    let point = "Wed 7 Jan 2026, 10:00. Remaining work: 5";
    let points = labels(&mut app, "point");
    assert!(points[0].starts_with(point), "{points:?}");
    assert!(points[0].ends_with("AB-1: Completed"), "{points:?}");
    press(&mut app, "enter");
    assert_eq!(in_panel(&mut app), Some(1));
    with(&mut app, |shell, window, cx| shell.close_panel(window, cx));

    app.click("row-0-0");
    assert_eq!(here(&mut app), Screen::AllWork);
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    assert!(matches!(here(&mut app), Screen::Reports { .. }));
}

/// Someone who opens a report with the keyboard goes on in that report, not above it.
#[gpui_kit::test]
fn the_keyboard_goes_along(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Burndown);
    focus_chart(&mut app);
    app.click("to-reports");
    press(&mut app, "tab");
    press(&mut app, "enter");
    assert!(matches!(
        here(&mut app),
        Screen::Reports {
            report: Some(_),
            ..
        }
    ));
    press(&mut app, "tab");
    let back = app.window(|window, _| window.find("to-reports").focused());
    assert_eq!(back, Some(true));
}

fn focus_chart(app: &mut TestApp) {
    with(app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<burndown::Burndown>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
}

#[gpui_kit::test]
fn options_stay(cx: &mut TestAppContext) {
    let mut work = work();
    work.extend(work_now());
    let mut app = open(cx, scrum(vec![active()]), &[closed()], &work);
    show(&mut app, Report::Burndown);
    app.click("sprint");
    click_label(&mut app, "Sprint 21");
    app.click("count-by");
    click_label(&mut app, "Work items");
    app.restart();
    assert!(has_label(&mut app, "Sprint: Sprint 21"));
    assert!(has_label(&mut app, "Count by: Work items"));

    // Each report has its own choices.
    show(&mut app, Report::Burnup);
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));

    // Someone deleted that sprint.
    store(&mut app, |store| {
        store.save_closed_sprints("10", &[]).unwrap()
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    show(&mut app, Report::Burndown);
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
}

#[gpui_kit::test]
fn working_days(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work());
    show(&mut app, Report::Burndown);
    let off = |app: &mut TestApp| {
        worked::<burndown::Burndown, _>(app, |numbers, _, _| numbers.report.off.len())
    };
    // One weekend.
    assert_eq!(off(&mut app), 1);
    with(&mut app, |shell, _, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<burndown::Burndown>>().ok().unwrap();
        frame.update(cx, |frame, cx| {
            frame.turn_day(chrono::Weekday::Sat, cx);
            frame.turn_day(chrono::Weekday::Sun, cx);
            frame.turn_day(chrono::Weekday::Wed, cx);
        });
    });
    assert_eq!(off(&mut app), 2);
    show(&mut app, Report::Burnup);
    let other = worked::<burnup::Burnup, _>(&mut app, |numbers, _, _| numbers.report.off.len());
    assert_eq!(other, 2);
    app.restart();
    let other = worked::<burnup::Burnup, _>(&mut app, |numbers, _, _| numbers.report.off.len());
    assert_eq!(other, 2);
}

#[gpui_kit::test]
fn follows_changes(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &work_now());
    show(&mut app, Report::Burndown);
    let left = |app: &mut TestApp| {
        worked::<burndown::Burndown, _>(app, |numbers, _, _| {
            numbers.report.steps.last().unwrap().left
        })
    };
    assert_eq!(left(&mut app), 8.);
    focus_chart(&mut app);
    press(&mut app, "right");
    let marked = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.elements().into_iter();
            let mut rows = all.filter(|it| it.selected() == Some(true));
            rows.find_map(|it| {
                let label = it.label()?.to_string();
                label.contains("Sprint started").then_some(label)
            })
        })
    };
    assert!(marked(&mut app).is_some());

    let status = |id: usize, name: &str| StatusRef {
        id: id.to_string(),
        name: name.into(),
        json: json!({"id": id.to_string(), "name": name}),
    };
    let change = Change::Status {
        from: status(TO_DO, "To do"),
        to: status(DONE, "Done"),
        transition: "1".into(),
        form: None,
    };
    with(&mut app, |shell, _, cx| assert!(shell.edit(11, change, cx)));
    // Drawn once to read it, once to work it out and once with the answer.
    for _ in 0..3 {
        app.window(|_, _| {});
        app.settle();
    }
    assert_eq!(left(&mut app), 5.);
    assert!(marked(&mut app).is_some());
}

#[gpui_kit::test]
fn save_and_copy(cx: &mut TestAppContext) {
    let mut work = work();
    work[0].0.fields["summary"] = json!("=1+1");
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work);
    show(&mut app, Report::Burndown);
    app.click("more-report");
    click_label(&mut app, "Copy as table");
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    let lines: Vec<_> = copied.lines().take(3).collect();
    assert_eq!(
        lines,
        [
            "Date\tWork item\tWhat happened\tSummary\tUp\tDown\tLeft",
            "2026-01-05 09:00\t3 work items\tSprint started\t\t8\t\t8",
            "2026-01-07 10:00\tAB-1\tCompleted\t'=1+1\t\t3\t5",
        ]
    );

    app.click("more-report");
    click_label(&mut app, "Copy as picture");
    let copied = app.cx.read_from_clipboard().unwrap();
    let is_png = |it: &ClipboardEntry| match it {
        ClipboardEntry::Image(image) => image.bytes.starts_with(b"\x89PNG"),
        _ => false,
    };
    assert!(copied.entries().iter().any(is_png));

    app.click("more-report");
    click_label(&mut app, "Save as CSV…");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.csv");
    let to = path.clone();
    app.cx.simulate_new_path_selection(move |_| Some(to));
    app.settle();
    let file = std::fs::read_to_string(path).unwrap();
    assert!(file.starts_with("\u{feff}Date,Work item,What happened,Summary,Up,Down,Left\r\n"));
    assert!(file.contains("2026-01-07 10:00,AB-1,Completed,'=1+1,,3,5\r\n"));
}

#[gpui_kit::test]
fn in_the_palette(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &work_now());
    press(&mut app, "secondary-k");
    type_text(&mut app, "burnd");
    press(&mut app, "enter");
    let report = Screen::Reports {
        board: "10".into(),
        report: Some(Report::Burndown),
        about: None,
    };
    assert_eq!(here(&mut app), report);
    // The other tabs are still there.
    app.click("tab-board");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
}

#[gpui_kit::test]
fn board_without_sprints(cx: &mut TestAppContext) {
    let kanban = BoardSettings {
        kind: BoardKind::Kanban,
        ..scrum(Vec::new())
    };
    let mut app = open(cx, kanban, &[], &work_now());
    app.click("tab-reports");
    assert!(is_on_screen(&mut app, "Work items") && !is_on_screen(&mut app, "report-Burndown"));
    assert!(is_on_screen(&mut app, "report-UserWorkload"));

    // Nobody logs time on this site.
    store(&mut app, |store| {
        store.set_setting("site.tracks_time", "false").unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    news(&mut app, SyncEvent::ReferencesChanged);
    let listed = listed(&mut app);
    assert!(listed.contains(&"Pie chart report".into()));
    assert!(
        !listed
            .iter()
            .any(|it| it.contains("ime tracking") || it.contains("orkload"))
    );

    // Jira can turn the tab off for a space.
    store(&mut app, |store| {
        store.set_features("1", &["-jsw.classic.reports"]).unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    assert!(!is_on_screen(&mut app, "tab-reports"));
}

#[gpui_kit::test]
fn without_estimates(cx: &mut TestAppContext) {
    let work = vec![made(
        1,
        DOING,
        (None, &[21]),
        &[(at("01-02T09:00"), Logged::Sprint, "", "21")],
    )];
    let mut app = open(cx, scrum(Vec::new()), &[closed()], &work);
    show(&mut app, Report::Burndown);
    let guide = "No guideline, because the work added up to 0 when the sprint started";
    assert!(has_label(&mut app, guide));
    assert!(has_label(
        &mut app,
        "1 work item has no estimate and counts as 0"
    ));
    app.click("count-by");
    click_label(&mut app, "Work items");
    assert!(!has_label(&mut app, guide));
}

#[gpui_kit::test]
fn board_that_only_jira_knows(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &work_now());
    with(&mut app, |shell, _, cx| {
        let source = shell.reports.clone();
        source.update(cx, |source, cx| {
            source.fail("10", known::Trouble::AskJira, cx)
        });
    });
    show(&mut app, Report::Burndown);
    assert!(has_text(&mut app, "Jira has to answer the filter"));
    let (id, reason) = ("10".into(), "You can't see this board".into());
    news(&mut app, SyncEvent::BoardFailed { id, reason });
    assert!(has_text(&mut app, "You can't see this board"));
    app.click("try-again");
    assert!(!has_text(&mut app, "You can't see this board"));
}

#[gpui_kit::test]
fn opens_with_a_sprint_once(cx: &mut TestAppContext) {
    let mut work = work();
    work.extend(work_now());
    let mut app = open(cx, scrum(vec![active()]), &[closed()], &work);
    let from_velocity = |app: &mut TestApp| {
        show(app, Report::Velocity);
        app.click("row-0-0");
        assert!(has_label(app, "Sprint: Sprint 21"));
    };
    from_velocity(&mut app);
    // From the list it is the one that someone chose, or the active one.
    app.click("to-reports");
    app.click("report-Sprint");
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
    from_velocity(&mut app);
    // This isn't about the sprint, so that isn't what someone chose.
    app.click("count-by");
    click_label(&mut app, "Work items");
    let stored = |app: &mut TestApp| {
        store(app, |store| {
            let stored = store.setting("app.report.10.Sprint").unwrap().unwrap();
            serde_json::from_str::<Value>(&stored).unwrap()["sprint"].clone()
        })
    };
    assert_eq!(stored(&mut app), Value::Null);

    app.click("sprint");
    click_label(&mut app, "Sprint 22 (active)");
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
    // Not its id, so the next sprint takes over.
    assert_eq!(stored(&mut app), Value::Null);
    from_velocity(&mut app);
    app.restart();
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
}

#[gpui_kit::test]
fn board_that_jira_refuses(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &work_now());
    show(&mut app, Report::Burndown);
    let (id, reason) = ("10".into(), "You can't see this board".into());
    news(&mut app, SyncEvent::BoardFailed { id, reason });
    let note = "Jirst couldn't refresh this board. It may be out of date.";
    assert!(has_label(&mut app, note));
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert!(!has_label(&mut app, note));
}
