//! The reports about an epic or a version.

use jirst_core::reports::epic::Prediction;

use super::*;
use crate::reports::{
    epic::{self, Epics, Progress, day},
    forecast::Burndown,
    version::Versions,
};

const EPIC_STATUS: &str = "customfield_8";

fn back(days: i64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::days(days)
}

fn epic(id: u64, name: &str, children: &[(i64, &str, &str)]) -> (WorkItem, Vec<Entry>) {
    let moves = children.iter();
    let moves: Vec<Moved> = moves
        .map(|(days, from, to)| (back(*days), Logged::Child, *from, *to))
        .collect();
    let mut made = made(id, TO_DO, (None, &[]), &moves);
    made.0.fields["summary"] = json!(name);
    made.0.fields["issuetype"] = json!({"id": "10", "name": "Epic"});
    made
}

/// Work in Harbour and in version 2.0, when they came in.
fn inside(
    id: u64,
    status: usize,
    points: Option<f64>,
    came: i64,
    moves: &[(i64, &str, &str)],
) -> (WorkItem, Vec<Entry>) {
    let moves = moves.iter();
    let moves = moves.map(|(days, from, to)| (back(*days), Logged::Status, *from, *to));
    let version = (back(came), Logged::FixVersions, "", "70");
    let all: Vec<Moved> = std::iter::once(version).chain(moves).collect();
    let mut made = made(id, status, (points, &[]), &all);
    made.0.fields["parent"] = json!({"id": "20", "key": "AB-20"});
    made.0.fields["fixVersions"] = json!([{"id": "70", "name": "2.0"}]);
    made
}

/// Harbour (20) has 1 to 5: 1 and 2 are done, 5 came later and is done, 3 is open and 4 has no
/// estimate. 7 was taken out. Quay (21) is done, and Shed (22) is empty.
fn harbour() -> Vec<(WorkItem, Vec<Entry>)> {
    let mut quay = epic(21, "Quay", &[]);
    quay.0.fields[EPIC_STATUS] = json!({"id": "1", "value": "Done"});
    let mut gone = made(
        7,
        TO_DO,
        (Some(1.), &[]),
        &[
            (back(31), Logged::FixVersions, "", "70"),
            (back(14), Logged::FixVersions, "70", ""),
        ],
    );
    gone.0.fields["fixVersions"] = json!([]);
    vec![
        epic(
            20,
            "Harbour",
            &[
                (31, "", "1"),
                (31, "", "2"),
                (31, "", "3"),
                (31, "", "4"),
                (31, "", "7"),
                (16, "", "5"),
                (14, "7", ""),
            ],
        ),
        quay,
        epic(22, "Shed", &[]),
        inside(1, DONE, Some(3.), 31, &[(28, "0", "1"), (25, "1", "2")]),
        inside(2, DONE, Some(5.), 31, &[(15, "0", "2")]),
        inside(3, TO_DO, Some(8.), 31, &[]),
        inside(4, TO_DO, None, 31, &[]),
        inside(5, DONE, Some(2.), 16, &[(12, "0", "2")]),
        gone,
    ]
}

fn sprint(id: u64, from: i64, to: i64) -> Sprint {
    Sprint {
        id,
        name: format!("Sprint {id}"),
        goal: None,
        start: Some(back(from)),
        end: Some(back(to)),
        active: to < 0,
        board: 10,
        completed: (to > 0).then(|| back(to)),
    }
}

fn versions() -> Vec<Reference> {
    let version = |id: &str, name: &str, more: Value| {
        let mut json = json!({"id": id, "name": name, "projectId": 1, "released": false,
            "archived": false});
        let more = more.as_object().unwrap().clone();
        json.as_object_mut().unwrap().extend(more);
        Reference {
            kind: RefKind::Version,
            id: id.into(),
            name: name.into(),
            json,
        }
    };
    let date = |days| back(days).date_naive().to_string();
    vec![
        version("69", "1.0", json!({"archived": true})),
        version(
            "71",
            "1.5",
            json!({"released": true, "releaseDate": date(40)}),
        ),
        version(
            "70",
            "2.0",
            json!({"startDate": date(31), "releaseDate": date(-10)}),
        ),
    ]
}

fn with_epics<'a>(
    cx: &'a mut TestAppContext,
    work: &[(WorkItem, Vec<Entry>)],
    closed: &[Sprint],
    kind: BoardKind,
) -> TestApp<'a> {
    let settings = BoardSettings {
        kind,
        ..scrum(vec![sprint(32, 10, -4)])
    };
    let mut app = open(cx, settings, closed, work);
    store(&mut app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        fields.push(Reference {
            kind: RefKind::Field,
            id: EPIC_STATUS.into(),
            name: "Epic Status".into(),
            json: json!({"id": EPIC_STATUS, "name": "Epic Status", "clauseNames": ["x"],
                "schema": {"type": "option", "custom": "com.pyxis.greenhopper.jira:gh-epic-status"}}),
        });
        store.replace_references(RefKind::Field, &fields).unwrap();
        store
            .replace_references(RefKind::Version, &versions())
            .unwrap();
        // The fields say how Epic Status is read.
        let items: Vec<_> = work.iter().map(|(item, _)| item.clone()).collect();
        store.save_work_items(&items).unwrap();
        know(store, work);
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    news(&mut app, SyncEvent::ReferencesChanged);
    app
}

fn board(cx: &mut TestAppContext) -> TestApp<'_> {
    let closed = [sprint(30, 30, 20), sprint(31, 20, 10)];
    with_epics(cx, &harbour(), &closed, BoardKind::Scrum)
}

fn pick_about(app: &mut TestApp, name: &str) {
    app.click("about");
    type_text(app, name);
    press(app, "enter");
}

fn facts(app: &mut TestApp) -> String {
    labels(app, "facts").join("")
}

/// The names in the lists, with how much is in them.
fn list_names(app: &mut TestApp) -> Vec<String> {
    labels(app, "title-")
}

#[gpui_kit::test]
fn choose_an_epic(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::Epic);
    assert!(has_label(&mut app, "Epic: Harbour"));
    let names = |app: &mut TestApp| {
        worked::<Progress<Epics>, _>(app, |_, options, known| {
            let all = <Epics as epic::Kind>::all(known).into_iter();
            let all = all.map(|it| (it.name, it.is_over)).collect::<Vec<_>>();
            (all, options.hides_over)
        })
    };
    let all = [("Harbour", false), ("Shed", false), ("Quay", true)];
    let all = all.map(|(name, is_over)| (name.to_string(), is_over));
    assert_eq!(names(&mut app), (all.to_vec(), false));

    pick_about(&mut app, "qua");
    assert!(has_label(&mut app, "Epic: Quay"));
    // The one that is open stays. After another choice it is gone from the list.
    app.click("hide-over");
    assert!(names(&mut app).1);
    assert!(has_label(&mut app, "Epic: Quay"));
    pick_about(&mut app, "shed");
    pick_about(&mut app, "qua");
    press(&mut app, "escape");
    assert!(has_label(&mut app, "Epic: Shed"));
    app.restart();
    assert!(has_label(&mut app, "Epic: Shed"));
}

#[gpui_kit::test]
fn epic_report(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::Epic);
    assert_eq!(
        facts(&mut app),
        "10 of 18 points done (55%). 3 of 5 work items done. 1 open work item without an estimate"
    );
    assert_eq!(
        list_names(&mut app),
        [
            "Completed work items: 3 work items",
            "Work items not completed: 1 work item",
            "Open work items without an estimate: 1 work item"
        ]
    );
    // Before 5 came and 7 went, and now.
    let days = worked::<Progress<Epics>, _>(&mut app, |numbers, _, _| {
        let days = &numbers.report.as_ref().unwrap().days;
        let show = |it: &jirst_core::reports::epic::WholeDay| {
            (it.total, it.done, it.items, it.without_estimate)
        };
        (show(&days[days.len() - 20]), show(days.last().unwrap()))
    });
    assert_eq!(days, ((17., 3., 5, 1), (18., 10., 5, 1)));
    app.click("count-by");
    click_label(&mut app, "Work items");
    assert_eq!(facts(&mut app), "3 of 5 work items done (60%)");
}

#[gpui_kit::test]
fn version_report(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::Version);
    // The archive isn't there, and what is still to come is first.
    let names = worked::<Progress<Versions>, _>(&mut app, |_, _, known| {
        let all = <Versions as epic::Kind>::all(known).into_iter();
        all.map(|it| it.name).collect::<Vec<_>>()
    });
    assert_eq!(names, ["2.0", "1.5"]);
    let (first, release) = worked::<Progress<Versions>, _>(&mut app, |numbers, _, _| {
        let report = numbers.report.as_ref().unwrap();
        (report.days[0].day, report.release)
    });
    assert_eq!(first, back(31).date_naive());
    let Some(Prediction::Dates {
        early,
        expected,
        late,
    }) = release
    else {
        panic!("{release:?}");
    };
    let [early, expected, late] = [early, expected, late].map(day);
    let said = facts(&mut app);
    assert!(
        said.starts_with(&format!("Expected on {expected}, ")),
        "{said}"
    );
    assert!(said.contains(" after the release date. "), "{said}");
    let ends = format!("At the earliest on {early} and at the latest on {late}. ");
    assert!(said.contains(&ends), "{said}");
    assert!(said.contains("10 of 18 points done (55%)"), "{said}");

    pick_about(&mut app, "1.5");
    assert!(has_text(
        &mut app,
        "Nothing on this board is in this version yet"
    ));

    // Nearly nothing is done.
    store(&mut app, |store| {
        let mut large = inside(3, TO_DO, Some(200.), 31, &[]);
        large.0.updated += TimeDelta::seconds(5);
        store.save_work_items(&[large.0.clone()]).unwrap();
        know(store, &[large]);
    });
    news(&mut app, changed(&[3]));
    pick_about(&mut app, "2.0");
    let said = facts(&mut app);
    assert!(said.contains("At least 10% has to be done first"), "{said}");
}

#[gpui_kit::test]
fn forecast_bars(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::EpicBurndown);
    assert_eq!(
        rows(&mut app),
        [
            "Sprint 30, Completed: 3, Left: 14, Added: 0, Removed: 0",
            "Sprint 31, Completed: 7, Left: 8, Added: 2, Removed: 1",
            "Sprint 32, Completed: 0, Left: 8, Added: 0, Removed: 0",
        ]
    );
    let said = facts(&mut app);
    let words = "About 2 more sprints at 5 points per sprint, including the one that is running";
    assert!(said.starts_with(words), "{said}");
    assert!(said.contains("8 points left"), "{said}");
    // The running one does 5 of the 8.
    let to_come = worked::<Burndown<Epics>, _>(&mut app, |numbers, _, _| numbers.to_come());
    assert_eq!(to_come, [3.]);
}

#[gpui_kit::test]
fn forecast_details(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::EpicBurndown);
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<Burndown<Epics>>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "right");
    press(&mut app, "right");
    let point = labels(&mut app, "point").join("");
    for text in [
        "Sprint 31",
        "Left from before: 8",
        "Completed: 7",
        "2 points added and completed in this sprint",
        "1 point removed",
    ] {
        assert!(point.contains(text), "{point}");
    }
    press(&mut app, "enter");
    assert_eq!(here(&mut app), Screen::AllWork);
    let jql = with(&mut app, |shell, _, cx| {
        let all_work = shell.screens.all_work().unwrap();
        all_work.read(cx).jql().to_string()
    });
    assert!(jql.contains("AB-5") && !jql.contains("AB-1,"), "{jql}");
}

#[gpui_kit::test]
fn too_few_estimates(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::EpicBurndown);
    let bad = |app: &mut TestApp| {
        worked::<Burndown<Epics>, _>(app, |numbers, _, known| {
            let said = numbers.said(known.unit(&numbers.by));
            let mut said = said.into_iter().filter(|it| it.text.contains('%'));
            said.next().map(|it| (it.text, it.is_bad))
        })
    };
    let few = "20% of the work has no estimate".to_string();
    assert_eq!(bad(&mut app), Some((few, false)));
    store(&mut app, |store| {
        let mut two = inside(2, DONE, None, 31, &[(15, "0", "2")]);
        two.0.updated += TimeDelta::seconds(5);
        store.save_work_items(&[two.0.clone()]).unwrap();
        know(store, &[two]);
    });
    news(&mut app, changed(&[2]));
    let many = "40% of the work has no estimate, so this says little".to_string();
    assert_eq!(bad(&mut app), Some((many, true)));
}

/// The sentences never say more than the numbers do.
#[gpui_kit::test]
fn careful_words(cx: &mut TestAppContext) {
    let open = || inside(3, DOING, Some(8.), 45, &[(39, "0", "1")]);
    let slow = [
        epic(20, "Harbour", &[(45, "", "2"), (45, "", "3")]),
        inside(2, DONE, Some(1.), 45, &[(25, "0", "2")]),
        open(),
    ];
    let closed = [40, 30, 20].map(|from| sprint(from as u64, from, from - 10));
    let mut app = with_epics(cx, &slow, &closed, BoardKind::Scrum);
    show(&mut app, Report::EpicBurndown);
    let words = "No forecast, because less than 1 point per sprint was completed. 8 points left";
    assert_eq!(facts(&mut app), words);

    // The only open work leaves.
    store(&mut app, |store| {
        let (mut gone, moves) = open();
        gone.fields["parent"] = json!(null);
        gone.updated += TimeDelta::seconds(5);
        let mut done = slow[1].0.clone();
        done.fields["parent"] = json!(null);
        done.updated += TimeDelta::seconds(5);
        let moves = [(gone, moves), (done, slow[1].1.clone())];
        let items: Vec<_> = moves.iter().map(|(item, _)| item.clone()).collect();
        store.save_work_items(&items).unwrap();
        let left = [(45, "", "2"), (45, "", "3"), (5, "2", ""), (5, "3", "")];
        let mut epic = epic(20, "Harbour", &left);
        epic.0.updated += TimeDelta::seconds(5);
        store.save_work_items(&[epic.0.clone()]).unwrap();
        know(store, &moves);
        know(store, &[epic]);
    });
    news(&mut app, changed(&[2, 3, 20]));
    assert!(facts(&mut app).starts_with("Nothing is in it any more"));
    show(&mut app, Report::Epic);
    assert_eq!(facts(&mut app), "Nothing is in it any more");
}

#[gpui_kit::test]
fn planned_dates(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, Report::ReleaseBurndown);
    let [start, release] = [31, -10].map(|days| day(back(days).date_naive()));
    let said = facts(&mut app);
    let planned = format!("Start date {start}. Release date {release}");
    assert!(said.ends_with(&planned), "{said}");
}

#[gpui_kit::test]
fn nothing_yet(cx: &mut TestAppContext) {
    // Without a finished sprint.
    let mut app = with_epics(cx, &harbour(), &[], BoardKind::Scrum);
    show(&mut app, Report::EpicBurndown);
    let words = "Needs a completed sprint to say how many more it takes";
    assert!(facts(&mut app).starts_with(words));
    for report in [Report::EpicBurndown, Report::Epic] {
        show(&mut app, report);
        pick_about(&mut app, "shed");
        assert!(rows(&mut app).is_empty());
        assert!(has_text(
            &mut app,
            "Nothing on this board is in this epic yet"
        ));
    }

    // Everything is done.
    store(&mut app, |store| {
        let done = [
            inside(3, DONE, Some(8.), 31, &[(9, "0", "2")]),
            inside(4, DONE, None, 31, &[(8, "0", "2")]),
        ];
        for (mut item, moves) in done {
            item.updated += TimeDelta::seconds(5);
            store.save_work_items(&[item.clone()]).unwrap();
            know(store, &[(item, moves)]);
        }
    });
    news(&mut app, changed(&[3, 4]));
    pick_about(&mut app, "harb");
    let done = format!("Everything was done on {}", day(back(8).date_naive()));
    let said = facts(&mut app);
    assert!(said.contains("(100%)") && said.ends_with(&done), "{said}");
    show(&mut app, Report::EpicBurndown);
    pick_about(&mut app, "harb");
    assert!(facts(&mut app).starts_with("Everything is done"));
}

#[gpui_kit::test]
fn from_elsewhere(cx: &mut TestAppContext) {
    let mut app = board(cx);
    let is_at = |app: &mut TestApp, report: Report, about: &str| {
        let expected = Screen::Reports {
            board: "10".into(),
            report: Some(report),
            about: None,
        };
        assert_eq!(here(app), expected);
        assert!(has_label(app, about), "{about}");
    };
    let page = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let to = Screen::Releases {
                space: "1".into(),
                board: Some("10".into()),
                version: Some("71".into()),
            };
            shell.go(to, window, cx);
        });
        app.click("more-version");
    };
    for (report, name) in [
        (Report::Version, "Version report"),
        (Report::ReleaseBurndown, "Release burndown"),
    ] {
        page(&mut app);
        click_label(&mut app, name);
        is_at(&mut app, report, "Version: 1.5");
    }

    // The panel next to the backlog.
    for (panel, menu, name, report, about) in [
        (
            "epics",
            "more-epic-22",
            "Epic report",
            Report::Epic,
            "Epic: Shed",
        ),
        (
            "epics",
            "more-epic-22",
            "Epic burndown",
            Report::EpicBurndown,
            "Epic: Shed",
        ),
        (
            "versions",
            "more-version-70",
            "Version report",
            Report::Version,
            "Version: 2.0",
        ),
    ] {
        with(&mut app, |shell, window, cx| {
            shell.go(Screen::Backlog("10".into()), window, cx);
        });
        let side = match panel {
            "epics" => jirst_core::backlog::SidePanel::Epics,
            _ => jirst_core::backlog::SidePanel::Versions,
        };
        crate::board::tests::change_view(&mut app, |view| view.backlog.panel = Some(side));
        app.click(menu);
        click_label(&mut app, name);
        is_at(&mut app, report, about);
    }
}

/// Only a scrum board has them, as in Jira.
#[gpui_kit::test]
fn not_on_kanban(cx: &mut TestAppContext) {
    let mut app = with_epics(cx, &harbour(), &[], BoardKind::Kanban);
    app.click("tab-reports");
    assert!(!is_on_screen(&mut app, "report-Epic"));
    assert!(!is_on_screen(&mut app, "report-ReleaseBurndown"));
    let offered = with(&mut app, |shell, _, _| {
        shell.report_about(Report::Version, Subject::Version("70".into()))
    });
    assert_eq!(offered, None);
}
