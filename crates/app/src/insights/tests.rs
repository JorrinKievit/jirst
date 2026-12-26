use chrono::TimeDelta;
use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};
use jirst_core::{
    backlog::{ListKind, Spot},
    board::{BoardKind, BoardSettings, HideDone, Sprint},
    log::{Entry, Logged},
    model::{RefKind, Reference, WorkItem},
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, area, change_view, changed, click_label, has_label, is_on_screen, news,
        press, settings, store,
    },
    edit::tests::with,
    reports::tests::{
        active, at, closed, has_text, here, in_panel, labels, made, open, scrum, work,
    },
    screens::Screen,
    testing::TestApp,
};

const FLAG: &str = "customfield_7";

type Work = (WorkItem, Vec<Entry>);

fn future(id: u64) -> Sprint {
    Sprint {
        id,
        name: format!("Sprint {id}"),
        active: false,
        start: None,
        end: None,
        ..active()
    }
}

/// Before sprint 21.
fn older() -> Sprint {
    Sprint {
        id: 20,
        name: "Sprint 20".into(),
        start: Some(at("01-02T09:00")),
        end: Some(at("01-04T09:00")),
        completed: Some(at("01-04T09:00")),
        ..closed()
    }
}

/// Completed: 4 points in sprint 20 and 8 in sprint 21, so 4 to 8 is usual.
fn past() -> Vec<Work> {
    let mut all = work();
    all.push(made(
        6,
        DONE,
        (Some(4.), &[20]),
        &[
            (at("01-01T10:00"), Logged::Sprint, "", "20"),
            (at("01-03T10:00"), Logged::Status, "0", "2"),
        ],
    ));
    all
}

/// In this sprint since it was planned six days ago.
fn planned(id: u64, status: usize, points: Option<f64>, sprint: u64) -> Work {
    let when = Utc::now() - TimeDelta::days(6);
    let to = sprint.to_string();
    made(
        id,
        status,
        (points, &[sprint]),
        &[(when, Logged::Sprint, "", &to)],
    )
}

fn and(mut work: Work, fields: Value) -> Work {
    for (field, value) in fields.as_object().unwrap() {
        work.0.fields[field] = value.clone();
    }
    work
}

fn child_of(epic: u64) -> Value {
    json!({"parent": {"id": epic.to_string(), "key": format!("AB-{epic}")}})
}

fn is_open(app: &mut TestApp) -> bool {
    is_on_screen(app, "insights")
}

fn heard(app: &mut TestApp, id: &str) -> String {
    let id = id.to_string();
    app.window(|window, _| {
        let id = gpui_kit::ElementId::Name(id.into());
        window.find(id).label().unwrap().to_string()
    })
}

/// To the point of a chart that these keys lead to, and opens it.
fn choose(app: &mut TestApp, of: fn(&Insights) -> &Entity<ChartState>, keys: &[&str]) {
    with(app, |shell, window, cx| {
        let chart = of(shell.insights.read(cx)).clone();
        chart.read(cx).focus_handle().focus(window, cx);
    });
    for key in keys.iter().chain(&["enter"]) {
        press(app, key);
    }
}

#[gpui_kit::test]
fn insights_panel(cx: &mut TestAppContext) {
    let work = [
        planned(11, TO_DO, Some(3.), 22),
        planned(12, DOING, Some(5.), 22),
    ];
    let mut app = open(cx, scrum(vec![active()]), &[], &work);
    assert!(!is_open(&mut app));
    with(&mut app, |shell, window, cx| {
        shell.open_item(11, window, cx)
    });
    assert!(is_on_screen(&mut app, "panel"));

    // In the place of the work item, which comes back.
    app.click("insights-button");
    assert!(is_open(&mut app) && !is_on_screen(&mut app, "panel"));
    // Nothing goes to a work item that nobody sees, such as a pasted file.
    assert_eq!(in_panel(&mut app), None);
    app.click("close-insights");
    assert!(!is_open(&mut app) && is_on_screen(&mut app, "panel"));
    app.click("insights-button");

    // A work item that opens now is over them, until it closes.
    with(&mut app, |shell, window, cx| {
        shell.open_item(12, window, cx)
    });
    assert!(is_on_screen(&mut app, "panel") && !is_open(&mut app));
    app.click("close-panel");
    assert!(is_open(&mut app));

    // Escape on the board leaves them, and in them it closes them.
    press(&mut app, "escape");
    assert!(is_open(&mut app));
    app.restart();
    assert!(is_open(&mut app));
    app.click("tab-reports");
    assert!(!is_open(&mut app));
    app.click("tab-backlog");
    assert!(is_open(&mut app));
    with(&mut app, |shell, window, cx| {
        let focus = shell.insights.read(cx).focus.clone();
        focus.focus(window, cx);
    });
    press(&mut app, "escape");
    assert!(!is_open(&mut app));
    app.restart();
    assert!(!is_open(&mut app));
}

#[gpui_kit::test]
fn without_room_for_both(cx: &mut TestAppContext) {
    let mut app = open(
        cx,
        scrum(vec![active()]),
        &[],
        &[planned(11, TO_DO, None, 22)],
    );
    app.click("insights-button");
    let small = |app: &mut TestApp| {
        let handle = app.handle;
        let window = gpui_kit::VisualTestContext::from_window(handle, app.cx);
        window.simulate_resize(size(px(760.), px(800.)));
        app.settle();
    };
    // The room goes, and the board stays.
    small(&mut app);
    assert!(!is_open(&mut app) && is_on_screen(&mut app, "board"));
    app.click("insights-button");
    // In the place of the board, with a way back.
    assert!(is_open(&mut app) && !is_on_screen(&mut app, "board"));
    app.click("close-insights");
    assert!(is_on_screen(&mut app, "board"));
    app.click("insights-button");
    // They come back after a work item.
    with(&mut app, |shell, window, cx| {
        shell.open_item(11, window, cx)
    });
    assert!(!is_open(&mut app) && in_panel(&mut app) == Some(11));
    app.click("close-panel");
    assert!(is_open(&mut app));
    // Going somewhere shows that, and not the insights about it.
    app.click("board-spaces-20");
    assert!(!is_open(&mut app) && is_on_screen(&mut app, "board"));
    app.click("board-spaces-10");
    app.click("insights-button");
    app.restart();
    small(&mut app);
    // Nobody asked for them there.
    assert!(is_on_screen(&mut app, "board") && !is_open(&mut app));
}

#[gpui_kit::test]
fn back_to_the_row(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &trouble(11, Some(22)));
    more_names(&mut app);
    app.click("insights-button");
    let to = |app: &mut TestApp, of: fn(&Shell, &App) -> FocusHandle| {
        with(app, |shell, window, cx| {
            of(shell, cx).focus(window, cx);
        });
    };
    let is_focused = |app: &mut TestApp| {
        app.window(|window, _| window.find("attention-12").focused() == Some(true))
    };
    // A click on a row leaves the keyboard where it was.
    app.click("attention-12");
    assert_eq!(in_panel(&mut app), Some(12));
    press(&mut app, "escape");
    assert!(is_open(&mut app) && is_focused(&mut app));

    // That row can be gone by then.
    press(&mut app, "enter");
    assert_eq!(in_panel(&mut app), Some(12));
    let one = planned(12, DONE, None, 22).0;
    store(&mut app, |store| store.save_work_items(&[one]).unwrap());
    news(&mut app, changed(&[12]));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(is_open(&mut app) && !labels(&mut app, "attention-").is_empty());
    // Escape closes them only when the keyboard is in them.
    press(&mut app, "escape");
    assert!(!is_open(&mut app));

    // It can also go after that, with the keyboard on it.
    app.click("insights-button");
    app.click("attention-11");
    press(&mut app, "escape");
    let one = planned(11, DONE, None, 22).0;
    store(&mut app, |store| store.save_work_items(&[one]).unwrap());
    news(&mut app, changed(&[11]));
    app.wait(Duration::from_secs(1));
    let left = labels(&mut app, "attention-");
    assert!(
        is_open(&mut app) && !left.iter().any(|it| it.starts_with("AB-11")),
        "{left:?}"
    );
    press(&mut app, "escape");
    assert!(!is_open(&mut app));

    // From the board, the keyboard goes back there.
    app.click("insights-button");
    to(&mut app, |shell, cx| {
        shell.board_area.read(cx).focus.clone()
    });
    with(&mut app, |shell, window, cx| {
        shell.open_item(11, window, cx);
    });
    press(&mut app, "escape");
    press(&mut app, "escape");
    assert!(is_open(&mut app));
}

#[gpui_kit::test]
fn a_work_item_comes_back_as_it_was(cx: &mut TestAppContext) {
    let work = [
        planned(11, TO_DO, None, 22),
        planned(12, TO_DO, None, 22),
        planned(13, TO_DO, None, 22),
    ];
    let mut app = open(cx, scrum(vec![active()]), &[], &work);
    with(&mut app, |shell, window, cx| {
        shell.open_item(11, window, cx);
        shell.panel.update(cx, |panel, cx| {
            panel.go_to(12, cx);
            panel.go_to(13, cx);
        });
    });
    app.click("insights-button");
    app.click("close-insights");
    assert_eq!(in_panel(&mut app), Some(13));
    let back = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            shell.panel.update(cx, |panel, cx| panel.back(cx));
        });
        in_panel(app)
    };
    assert_eq!(back(&mut app), Some(12));
    assert_eq!(back(&mut app), Some(11));
    assert_eq!(back(&mut app), Some(11));
}

#[gpui_kit::test]
fn sprint_commitment(cx: &mut TestAppContext) {
    let mut work = past();
    work.push(planned(11, TO_DO, Some(9.), 23));
    let sprints = vec![active(), future(23)];
    let mut app = open(cx, scrum(sprints), &[older(), closed()], &work);
    app.click("tab-backlog");
    app.click("insights-button");
    let verdict = |app: &mut TestApp| heard(app, "verdict");
    assert_eq!(verdict(&mut app), "Above your usual range of 4 to 8 points");
    assert_eq!(heard(&mut app, "about-bar"), "Sprint 23: 9 points planned");

    choose(&mut app, |it| &it.commitment, &["home"]);
    let text = "Sprint 20: 4 points completed (100%), 0 points not completed";
    assert_eq!(heard(&mut app, "about-bar"), text);
    choose(&mut app, |it| &it.commitment, &["right"]);
    let text = "Sprint 21: 8 points completed (70%), 3.5 points not completed";
    assert_eq!(heard(&mut app, "about-bar"), text);

    let points = |app: &mut TestApp, value: f64| {
        let one = planned(11, TO_DO, Some(value), 23).0;
        store(app, |store| store.save_work_items(&[one]).unwrap());
        news(app, changed(&[11]));
    };
    points(&mut app, 8.);
    assert_eq!(
        verdict(&mut app),
        "Within your usual range of 4 to 8 points"
    );
    points(&mut app, 3.);
    assert_eq!(verdict(&mut app), "Below your usual range of 4 to 8 points");
}

#[gpui_kit::test]
fn one_completed_sprint(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![future(23)]), &[closed()], &work());
    app.click("tab-backlog");
    app.click("insights-button");
    assert!(heard(&mut app, "verdict").starts_with("Needs two completed sprints"));
    assert_eq!(
        heard(&mut app, "types"),
        "Add work items to this sprint first"
    );
}

#[gpui_kit::test]
fn which_sprint(cx: &mut TestAppContext) {
    let mut work = past();
    work.push(planned(11, TO_DO, Some(2.), 22));
    work.push(made(12, TO_DO, (Some(5.), &[]), &[]));
    let sprints = vec![active(), future(23), future(24)];
    let mut app = open(cx, scrum(sprints), &[older(), closed()], &work);
    app.click("tab-backlog");
    app.click("insights-button");
    // The first one that hasn't started.
    assert_eq!(heard(&mut app, "about-bar"), "Sprint 23: 0 points planned");
    let area = area(&mut app);
    let to = ListKind::Sprint(23);
    area.update(app.cx, |area, cx| {
        area.move_items(&[12], to, Spot::Bottom, cx)
    });
    app.settle();
    app.wait(std::time::Duration::from_secs(1));
    assert_eq!(heard(&mut app, "about-bar"), "Sprint 23: 5 points planned");

    app.click("insights-sprint");
    click_label(&mut app, "Sprint 22 (active)");
    assert_eq!(heard(&mut app, "about-bar"), "Sprint 22: 2 points planned");
    // A filter that comes later wins.
    change_view(&mut app, |view| view.filters.sprints = vec![24]);
    assert_eq!(heard(&mut app, "about-bar"), "Sprint 24: 0 points planned");
}

#[gpui_kit::test]
fn range_of_work_items(cx: &mut TestAppContext) {
    let first = Sprint {
        id: 19,
        name: "Sprint 19".into(),
        ..older()
    };
    let settings = BoardSettings {
        estimate: None,
        ..scrum(vec![future(23)])
    };
    let mut app = open(cx, settings, &[first, older(), closed()], &past());
    app.click("tab-backlog");
    app.click("insights-button");
    // Completed 0, 1 and 2.
    let text = "Below your usual range of 0.2 to 1.8 work items";
    assert_eq!(heard(&mut app, "verdict"), text);
}

#[gpui_kit::test]
fn types_of_work(cx: &mut TestAppContext) {
    let bug = json!({"issuetype": {"id": "12", "name": "Bug"}});
    let work = [
        planned(11, TO_DO, None, 23),
        planned(12, TO_DO, None, 23),
        and(planned(13, TO_DO, None, 23), bug),
    ];
    let mut app = open(cx, scrum(vec![future(23)]), &[], &work);
    app.click("tab-backlog");
    app.click("insights-button");
    assert_eq!(labels(&mut app, "type-"), ["Story: 2, 67%", "Bug: 1, 33%"]);
    let common = "Most common: Story, 2 of 3 work items";
    assert_eq!(heard(&mut app, "most-common"), common);
}

#[gpui_kit::test]
fn sprint_progress(cx: &mut TestAppContext) {
    let work = [
        planned(11, TO_DO, Some(5.), 22),
        planned(12, DOING, Some(3.), 22),
        planned(13, DONE, Some(2.), 22),
        // Of another sprint.
        planned(14, TO_DO, Some(9.), 23),
    ];
    let settings = scrum(vec![active(), future(23)]);
    let mut app = open(cx, settings, &[], &work);
    app.click("insights-button");
    for text in ["Done: 20%", "In progress: 30%", "Not started: 50%"] {
        assert!(has_label(&mut app, text), "{text}");
    }
    let all = "5 points not started, 3 points in progress, 2 points done";
    assert_eq!(heard(&mut app, "progress"), all);
    assert_eq!(heard(&mut app, "insights-days-left"), "5 days left");
}

#[gpui_kit::test]
fn small_burndown(cx: &mut TestAppContext) {
    let day = |days: i64| Utc::now() - TimeDelta::days(days);
    let later = |id: u64, days| {
        made(
            id,
            TO_DO,
            (Some(2.), &[22]),
            &[(day(days), Logged::Sprint, "", "22")],
        )
    };
    let gone = made(
        13,
        TO_DO,
        (Some(4.), &[]),
        &[
            (day(6), Logged::Sprint, "", "22"),
            (day(2), Logged::Sprint, "22", ""),
        ],
    );
    let work = [planned(11, TO_DO, Some(3.), 22), later(12, 3), gone];
    let mut app = open(cx, scrum(vec![active()]), &[], &work);
    app.click("insights-button");
    // Only what changed the scope, the last one first.
    let changes = labels(&mut app, "change-");
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes[0].starts_with("AB-13 Work item 13: Removed, −4, "));
    assert!(changes[1].starts_with("AB-12 Work item 12: Added, +2, "));
    assert_eq!(
        heard(&mut app, "scope-changes"),
        "2 changes to the work in this sprint"
    );
    app.click("change-0");
    assert_eq!(in_panel(&mut app), Some(12));
    app.click("close-panel");

    choose(&mut app, |it| &it.burndown, &["home"]);
    assert!(matches!(
        here(&mut app),
        Screen::Reports {
            report: Some(_),
            ..
        }
    ));
    assert!(has_label(&mut app, "Sprint: Sprint 22 (active)"));
}

/// A field for flags and the link type "Blocks".
fn more_names(app: &mut TestApp) {
    store(app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let flag = json!({"id": FLAG, "name": "Flagged", "untranslatedName": "Flagged",
            "clauseNames": ["Flagged"], "schema": {"custom":
            "com.atlassian.jira.plugin.system.customfieldtypes:multicheckboxes"}});
        let named = |kind, id: &str, name: &str, json| Reference {
            kind,
            id: id.into(),
            name: name.into(),
            json,
        };
        fields.push(named(RefKind::Field, FLAG, "Flagged", flag));
        store.replace_references(RefKind::Field, &fields).unwrap();
        let blocks = json!({"id": "1", "name": "Blocks", "inward": "is blocked by",
            "outward": "blocks"});
        let blocks = named(RefKind::LinkType, "1", "Blocks", blocks);
        store
            .replace_references(RefKind::LinkType, &[blocks])
            .unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

/// Ten that were a day in "To do", one that is there for six days, one that waits for it, and
/// `flagged` with a flag.
fn trouble(flagged: u64, sprint: Option<u64>) -> Vec<Work> {
    let day = |days: i64| Utc::now() - TimeDelta::days(days);
    let sprints: Vec<u64> = sprint.into_iter().collect();
    let fields = |days: i64, more: Value| {
        let mut all =
            json!({"created": day(days).format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string()});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    let quick = (31..41).map(|id| {
        let moves = [(day(8), Logged::Status, "0", "2")];
        and(made(id, DONE, (None, &[]), &moves), fields(9, json!({})))
    });
    let waits = json!({"issuelinks": [{"id": "5", "type": {"id": "1"},
        "inwardIssue": {"id": "11", "key": "AB-11"}}]});
    let mut all: Vec<Work> = quick.collect();
    all.push(and(
        made(11, TO_DO, (None, &sprints), &[]),
        fields(6, json!({})),
    ));
    all.push(and(
        made(12, TO_DO, (None, &sprints), &[]),
        fields(0, waits),
    ));
    let flag = json!({FLAG: [{"id": "1", "value": "Impediment"}]});
    all.extend((13..13 + flagged).map(|id| {
        and(
            made(id, TO_DO, (None, &sprints), &[]),
            fields(0, flag.clone()),
        )
    }));
    all
}

#[gpui_kit::test]
fn attention(cx: &mut TestAppContext) {
    let mut app = open(cx, scrum(vec![active()]), &[], &trouble(11, Some(22)));
    more_names(&mut app);
    app.click("insights-button");
    for text in ["All 13", "Stuck 1", "Blocked 1", "Flagged 11"] {
        assert!(has_label(&mut app, text), "{text}");
    }
    let found = labels(&mut app, "attention-");
    assert_eq!(found.len(), 10);
    let stuck = "AB-11 Work item 11: To do for 6 days, longer than 85% of work here";
    assert_eq!(found[0], stuck);
    assert_eq!(found[1], "AB-12 Work item 12: Blocked by AB-11");
    assert_eq!(found[2], "AB-13 Work item 13: Flagged");
    app.click("all-attention");
    assert_eq!(labels(&mut app, "attention-").len(), 13);
    app.click("tab-blocked");
    assert_eq!(labels(&mut app, "attention-").len(), 1);
    app.click("attention-12");
    assert_eq!(in_panel(&mut app), Some(12));
}

#[gpui_kit::test]
fn time_in_status_and_epics(cx: &mut TestAppContext) {
    let epic = json!({"issuetype": {"id": "10", "name": "Epic"}, "summary": "Tickets"});
    let day = |days: i64| Utc::now() - TimeDelta::days(days);
    let moved = made(
        12,
        DOING,
        (Some(6.), &[22]),
        &[
            (day(6), Logged::Sprint, "", "22"),
            (day(2), Logged::Status, "0", "1"),
        ],
    );
    let work = [
        and(made(1, TO_DO, (None, &[]), &[]), epic),
        and(planned(11, DONE, Some(2.), 22), child_of(1)),
        and(moved, child_of(1)),
        planned(13, TO_DO, None, 22),
    ];
    let mut app = open(cx, scrum(vec![active()]), &[], &work);
    app.click("insights-button");
    let found = labels(&mut app, "status-");
    assert!(
        found[0].starts_with("To do: ") && found[1] == "Doing: 2 days",
        "{found:?}"
    );
    // By the points of the board, and not by how many there are.
    let epics = labels(&mut app, "epic-");
    assert!(
        epics.contains(&"Tickets: 25% done. 0 not started, 6 in progress, 2 points done".into())
    );
    assert!(
        epics.contains(&"Without an epic: – done. No estimates".into()),
        "{epics:?}"
    );
    app.click("epic-1");
    assert_eq!(in_panel(&mut app), Some(1));
}

#[gpui_kit::test]
fn kanban_board(cx: &mut TestAppContext) {
    let mut app = open(cx, settings("10"), &[], &trouble(1, None));
    more_names(&mut app);
    change_view(&mut app, |view| view.hide_done_after = HideDone::Never);
    app.click("insights-button");
    assert!(has_label(&mut app, "All 3"));
    assert!(!labels(&mut app, "status-").is_empty());
    for part in ["Sprint progress", "Burndown chart", "Epics in this sprint"] {
        assert!(!is_on_screen(&mut app, part), "{part}");
    }

    // Without sprints there is nothing to plan in the backlog.
    let team = BoardSettings {
        kind: BoardKind::Team {
            sprints: false,
            backlog: true,
        },
        ..settings("10")
    };
    store(&mut app, |store| store.save_board(&team, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    app.click("tab-backlog");
    assert!(!is_open(&mut app) && !is_on_screen(&mut app, "insights-button"));
}

#[gpui_kit::test]
fn filters_count(cx: &mut TestAppContext) {
    let kim = json!({"assignee": {"accountId": "kim", "displayName": "Kim"}});
    let work = [
        planned(11, TO_DO, Some(5.), 22),
        and(planned(12, DONE, Some(3.), 22), kim),
    ];
    let mut app = open(cx, scrum(vec![active()]), &[], &work);
    app.click("insights-button");
    let note = "Only about the work items that your filters leave";
    assert!(!has_text(&mut app, note));
    let to_do = "5 points not started, 0 points in progress, 3 points done";
    assert_eq!(heard(&mut app, "progress"), to_do);
    change_view(&mut app, |view| {
        view.filters.assignees = vec![Some("kim".into())]
    });
    assert!(has_text(&mut app, note));
    let theirs = "0 points not started, 0 points in progress, 3 points done";
    assert_eq!(heard(&mut app, "progress"), theirs);
}
