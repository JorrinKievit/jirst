//! Cumulative flow, control chart and cycle time.

use gpui_kit::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Role, point,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    board::{Answer, Backlog, BoardView, CustomFilter, NamedQuery},
    reports::Window as Time,
};

use super::*;
use crate::reports::{control::ControlChart, cycle::CycleTime, flow::Flow, frame::ReportView};

/// So many days ago.
fn ago(days: f64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::minutes((days * 1440.) as i64)
}

/// A work item that was created in "To do" and then went through these statuses.
fn went(id: u64, created: f64, moves: &[(f64, usize)]) -> (WorkItem, Vec<Entry>) {
    let names = ["0", "1", "2"];
    let mut from = TO_DO;
    let moves: Vec<Moved> = moves
        .iter()
        .map(|(days, to)| {
            let was = std::mem::replace(&mut from, *to);
            (ago(*days), Logged::Status, names[was], names[*to])
        })
        .collect();
    let (mut item, entries) = made(id, from, (None, &[]), &moves);
    let created = ago(created).format("%Y-%m-%dT%H:%M:%S%.3f+0000");
    item.fields["created"] = json!(created.to_string());
    (item, entries)
}

/// 1 and 2 are done after 4 and 2 days in progress, 3 is in progress, and 4 is new.
fn five_days() -> Vec<(WorkItem, Vec<Entry>)> {
    vec![
        went(1, 20., &[(9., DOING), (5., DONE)]),
        went(2, 20., &[(5., DOING), (3., DONE)]),
        went(3, 20., &[(2., DOING)]),
        went(4, 20., &[]),
    ]
}

fn kanban() -> BoardSettings {
    BoardSettings {
        custom_filters: vec![
            CustomFilter {
                id: 1,
                name: "Not the first".into(),
                jql: "key != AB-1".into(),
            },
            CustomFilter {
                id: 2,
                name: "Of the group".into(),
                jql: "assignee in membersOf(x)".into(),
            },
        ],
        ..settings("10")
    }
}

fn team() -> BoardSettings {
    BoardSettings {
        kind: BoardKind::Team {
            sprints: false,
            backlog: false,
        },
        ..settings("10")
    }
}

/// How many are in each column at the end of the last day.
fn today(app: &mut TestApp) -> String {
    rows(app)[0].split_once(", ").unwrap().1.into()
}

/// By its place, because a tab or a table can have the same name.
fn flip_column(app: &mut TestApp, at: usize) {
    app.window(|window, cx| window.click(("refine-column", at), cx));
    app.settle();
}

/// Jira's own reports have the key of the space in their address.
fn in_space(app: &mut TestApp) {
    store(app, |store| {
        let mut board = crate::testing::board("10", "Team", Some(1), "software");
        board.json["location"]["projectKey"] = json!("AB");
        store.save_references(&[board]).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

#[gpui_kit::test]
fn flow_chart(cx: &mut TestAppContext) {
    let mut app = open(cx, kanban(), &[], &five_days());
    show(&mut app, Report::Flow);
    assert_eq!(today(&mut app), "To do: 1, In progress: 1, Done: 2");
    // The last days first, for as long as there is work.
    assert_eq!(rows(&mut app).len(), 21);
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<Flow>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "end");
    let point = labels(&mut app, "point").remove(0);
    // As high as they are drawn, and without a time.
    assert!(
        point.ends_with(". To do: 1, In progress: 1, Done: 2"),
        "{point}"
    );
    assert!(!point.split('.').next().unwrap().contains(':'), "{point}");

    // With more columns in progress it says how many they are together.
    let mut settings = kanban();
    settings.columns.insert(2, settings.columns[1].clone());
    settings.columns[2].name = "Review".into();
    settings.columns[2].statuses = vec!["9".into()];
    store(&mut app, |store| {
        store.save_board(&settings, &[]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    press(&mut app, "end");
    let point = labels(&mut app, "point").remove(0);
    assert!(point.ends_with("Done: 2, All in progress: 1"), "{point}");
}

#[gpui_kit::test]
fn flow_range(cx: &mut TestAppContext) {
    let mut app = open(cx, kanban(), &[], &five_days());
    show(&mut app, Report::Flow);
    app.click("time");
    click_label(&mut app, "Past week");
    assert_eq!(rows(&mut app).len(), 7);

    // The first handle of the overview, a day back and then to the start.
    let time = |app: &mut TestApp| worked::<Flow, _>(app, |_, options, _| options.time);
    click_label(&mut app, "First day");
    press(&mut app, "left");
    assert_eq!(rows(&mut app).len(), 8);
    press(&mut app, "home");
    assert_eq!(rows(&mut app).len(), 21);
    assert!(matches!(time(&mut app), Time::Own(..)));

    app.click("dates");
    press(&mut app, "secondary-a");
    let style = crate::fields::DateStyle::of_system();
    let day = |back| style.write(ago(back).date_naive());
    type_text(&mut app, &day(3.));
    press(&mut app, "enter");
    assert_eq!(rows(&mut app).len(), 4);
    app.click("dates");
    press(&mut app, "secondary-a");
    type_text(&mut app, "x");
    press(&mut app, "enter");
    // It stays open.
    assert!(is_on_screen(&mut app, "show-dates"));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "show-dates"));
    app.restart();
    assert_eq!(rows(&mut app).len(), 4);

    // One day by itself still has its numbers.
    app.click("dates");
    press(&mut app, "secondary-a");
    type_text(&mut app, &day(0.));
    press(&mut app, "enter");
    assert_eq!(today(&mut app), "To do: 1, In progress: 1, Done: 2");
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<Flow>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "end");
    let point = labels(&mut app, "point").remove(0);
    assert!(
        point.ends_with(". To do: 1, In progress: 1, Done: 2"),
        "{point}"
    );
}

#[gpui_kit::test]
fn refine(cx: &mut TestAppContext) {
    let mut settings = kanban();
    settings.backlog = Backlog::Statuses(vec!["9".into()]);
    let mut app = open(cx, settings, &[], &five_days());
    let lane = |name: &str, jql: &str| NamedQuery {
        name: name.into(),
        jql: jql.into(),
    };
    store(&mut app, |store| {
        let view = BoardView {
            queries: vec![lane("Third", "key = AB-3")],
            ..store.board_view("10").unwrap()
        };
        store.set_board_view("10", &view).unwrap();
        // Without this field only Jira could answer these.
        let key = Reference {
            kind: RefKind::Field,
            id: "issuekey".into(),
            name: "Key".into(),
            json: json!({"id": "issuekey", "name": "Key", "clauseNames": ["key"]}),
        };
        store.save_references(&[key]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    show(&mut app, Report::Flow);
    app.click("refine");
    // The backlog is off at first.
    flip_column(&mut app, 0);
    assert_eq!(
        today(&mut app),
        "Backlog: 0, To do: 1, In progress: 1, Done: 2"
    );
    flip_column(&mut app, 0);
    flip_column(&mut app, 1);
    click_label(&mut app, "Not the first");
    assert_eq!(today(&mut app), "In progress: 1, Done: 1");
    click_label(&mut app, "Third");
    assert_eq!(today(&mut app), "In progress: 0, Done: 1");
    assert!(has_label(
        &mut app,
        "Refine: 1 column, 1 filter, 1 swimlane"
    ));

    // Nobody answered this one, so it does nothing and says so.
    click_label(&mut app, "Of the group");
    let note = "The custom filter \"Of the group\" isn't used yet, because only Jira can answer it";
    assert!(has_label(&mut app, note));
    assert_eq!(today(&mut app), "In progress: 0, Done: 1");
    store(&mut app, |store| {
        let answer = Answer::Ids {
            ids: vec![1, 3],
            at: Utc::now(),
        };
        let jql = "assignee in membersOf(x)";
        store.save_answers("10", &[(jql.into(), answer)]).unwrap();
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    assert!(!has_label(&mut app, note));
    assert!(rows(&mut app).is_empty());

    click_label(&mut app, "Reset");
    assert!(has_label(&mut app, "Refine"));
    assert_eq!(today(&mut app), "To do: 1, In progress: 1, Done: 2");
}

#[gpui_kit::test]
fn control_chart(cx: &mut TestAppContext) {
    let mut app = open(cx, kanban(), &[], &five_days());
    show(&mut app, Report::Control);
    let items = |app: &mut TestApp| {
        worked::<ControlChart, _>(app, |numbers, _, _| {
            let items = numbers.items().into_iter();
            items
                .map(|(id, days)| (id, days.round()))
                .collect::<Vec<_>>()
        })
    };
    // Whatever day it is today.
    app.click("days-off");
    // Only the time in progress, and 3 is still there.
    assert_eq!(items(&mut app), [(1, 4.), (2, 2.)]);
    let facts = "Average 3 days, Median 3 days, Counted 2 work items";
    assert!(has_label(&mut app, facts));
    let first = &rows(&mut app)[0];
    assert!(first.starts_with("AB-1, Work item 1"), "{first}");
    assert!(first.ends_with("Elapsed time: 4 days"), "{first}");

    // With "To do" it is the time since they were created.
    app.click("refine");
    click_label(&mut app, "To do");
    press(&mut app, "escape");
    assert_eq!(items(&mut app), [(1, 15.), (2, 17.)]);
    app.click("time");
    click_label(&mut app, "Past week");
    app.click("row-0-0");
    assert_eq!(in_panel(&mut app), Some(2));
}

#[gpui_kit::test]
fn control_dots(cx: &mut TestAppContext) {
    // Two at nearly the same moment, and one by itself.
    let work = [
        went(1, 20., &[(9., DOING), (5., DONE)]),
        went(2, 20., &[(9., DOING), (4.99, DONE)]),
        went(3, 20., &[(9., DOING), (1., DONE)]),
    ];
    let mut app = open(cx, kanban(), &[], &work);
    show(&mut app, Report::Control);
    app.click("days-off");
    let focus = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let view = shell.screens.view().unwrap();
            let frame = view.downcast::<Frame<ControlChart>>().ok().unwrap();
            let focus = frame.read(cx).chart_focus(cx);
            focus.focus(window, cx);
        })
    };
    focus(&mut app);
    press(&mut app, "home");
    let point = labels(&mut app, "point").remove(0);
    assert!(point.contains("2 work items, average: 4"), "{point}");
    press(&mut app, "enter");
    let list = labels(&mut app, "in-dot");
    assert!(
        list.iter().any(|it| it == "AB-1, Work item 1, 4 days"),
        "{list:?}"
    );
    click_label(&mut app, "AB-2");
    assert_eq!(in_panel(&mut app), Some(2));
    with(&mut app, |shell, window, cx| shell.close_panel(window, cx));

    // One work item opens at once.
    focus(&mut app);
    press(&mut app, "end");
    press(&mut app, "enter");
    assert_eq!(in_panel(&mut app), Some(3));
}

/// Someone presses at one part of the width of the chart, moves to another, and lets go.
fn drag_over(app: &mut TestApp, from: f32, to: f32, lets_go: bool) {
    let bounds = app.window(|window, _| {
        let all = window.find_all_by_role(Role::ListBox).into_iter();
        let mut chart = all.filter(|it| it.label().is_some_and(|it| it == "Control chart"));
        chart.next_back().unwrap().bounds()
    });
    let at = |part: f32| bounds.origin + point(bounds.size.width * part, bounds.size.height / 3.);
    let button = MouseButton::Left;
    let down = PlatformInput::MouseDown(MouseDownEvent {
        position: at(from),
        button,
        click_count: 1,
        ..Default::default()
    });
    let moved = |part| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(part),
            pressed_button: Some(button),
            ..Default::default()
        })
    };
    let up = PlatformInput::MouseUp(MouseUpEvent {
        position: at(to),
        button,
        click_count: 1,
        ..Default::default()
    });
    let send = |app: &mut TestApp, event| {
        app.window(|window, cx| {
            window.dispatch_event(event, cx);
        });
        app.settle();
    };
    for event in [down, moved((from + to) / 2.), moved(to)] {
        send(app, event);
    }
    if !lets_go {
        press(app, "escape");
    }
    send(app, up);
}

#[gpui_kit::test]
fn zoom(cx: &mut TestAppContext) {
    let work = [
        went(1, 20., &[(13., DOING), (12., DONE)]),
        went(2, 20., &[(13., DOING), (2., DONE)]),
    ];
    let mut app = open(cx, kanban(), &[], &work);
    show(&mut app, Report::Control);
    app.click("days-off");
    let look = |app: &mut TestApp| {
        worked::<ControlChart, _>(app, |numbers, options, _| {
            let items: Vec<u64> = numbers.items().into_iter().map(|it| it.0).collect();
            (items, options.time)
        })
    };
    assert_eq!(look(&mut app), (vec![1, 2], Time::TwoWeeks));
    assert!(!is_on_screen(&mut app, "zoom-out"));

    // From right to left is the same. Two weeks end with today.
    drag_over(&mut app, 0.99, 0.6, true);
    let (items, time) = look(&mut app);
    assert_eq!(items, [2]);
    let Time::Own(from, to) = time else {
        panic!("{time:?}")
    };
    let today = worked::<ControlChart, _>(&mut app, |_, _, known| known.days.day(Utc::now()));
    assert_eq!(to, today);
    assert!((4..=6).contains(&(to - from).num_days()), "{from}");
    // The end of the drag isn't a click on a dot.
    assert_eq!(in_panel(&mut app), None);

    // Further in, and then all the way out.
    drag_over(&mut app, 0.3, 0.7, true);
    assert_ne!(look(&mut app).1, time);
    app.click("zoom-out");
    assert_eq!(look(&mut app), (vec![1, 2], Time::TwoWeeks));
    assert!(!is_on_screen(&mut app, "zoom-out"));

    // Escape stops it, and a hand that shakes doesn't start it.
    drag_over(&mut app, 0.2, 0.99, false);
    assert_eq!(in_panel(&mut app), None);
    drag_over(&mut app, 0.5, 0.501, true);
    assert_eq!(look(&mut app).1, Time::TwoWeeks);

    // On the numbers beside the chart is on its first day.
    drag_over(&mut app, 0.002, 0.3, true);
    let Time::Own(from, _) = look(&mut app).1 else {
        panic!("no days")
    };
    assert_eq!((today - from).num_days(), 13);
    app.click("zoom-out");

    // Another time is a new start.
    drag_over(&mut app, 0.6, 0.99, true);
    app.click("time");
    click_label(&mut app, "Past month");
    assert!(!is_on_screen(&mut app, "zoom-out"));

    // The keyboard goes to the chart when the button goes.
    drag_over(&mut app, 0.6, 0.99, true);
    app.click("zoom-out");
    press(&mut app, "end");
    press(&mut app, "enter");
    assert!(in_panel(&mut app).is_some());
}

#[gpui_kit::test]
fn long_list_of_a_dot(cx: &mut TestAppContext) {
    let work: Vec<_> = (1..=15)
        .map(|id| went(id, 20., &[(9., DOING), (5., DONE)]))
        .collect();
    let mut app = open(cx, kanban(), &[], &work);
    show(&mut app, Report::Control);
    app.click("days-off");
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<ControlChart>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "home");
    press(&mut app, "enter");
    let is_in_view = |app: &mut TestApp, at: usize| {
        app.window(|window, _| {
            let list = window.find("in-dot-list").bounds();
            let row = window.find(("in-dot", at)).bounds();
            row.top() >= list.top() && row.bottom() <= list.bottom()
        })
    };
    assert!(is_in_view(&mut app, 0) && !is_in_view(&mut app, 14));
    // The keyboard goes past all of them.
    let mut seen = false;
    for _ in 0..20 {
        press(&mut app, "tab");
        seen |= is_in_view(&mut app, 14);
    }
    assert!(seen);
}

#[test]
fn starts_in_progress() {
    let stage = |name: &str, status: &str, is_backlog| jirst_core::reports::Stage {
        name: name.into(),
        statuses: (!status.is_empty())
            .then(|| status.into())
            .into_iter()
            .collect(),
        is_backlog,
    };
    let all = [
        stage("Backlog", "9", true),
        stage("Empty", "", false),
        stage("To do", "1", false),
        stage("Doing", "2", false),
        stage("Review", "3", false),
        stage("Done", "4", false),
    ];
    let on = |all: &[_]| crate::reports::refine::in_progress(all);
    assert_eq!(on(&all), [false, true, false, true, true, false]);
    // Without one in the middle, the time until it was done.
    assert_eq!(on(&[all[2].clone(), all[5].clone()]), [true, false]);
}

#[gpui_kit::test]
fn cycle_time(cx: &mut TestAppContext) {
    let work = [
        // Six days in the weeks before, and one in this week. That is done now, because a moment
        // ago is last week just after midnight on a Monday.
        went(1, 40., &[(30., DOING), (24., DONE)]),
        went(2, 40., &[(1., DOING), (0., DONE)]),
    ];
    let mut app = open(cx, team(), &[], &work);
    in_space(&mut app);
    show(&mut app, Report::Cycle);
    assert!(has_label(&mut app, "Week: This week"));
    let facts = "Median 1 day, 5 days faster than the 12 weeks before";
    assert!(
        has_label(&mut app, facts),
        "{:?}",
        labels(&mut app, "cycle-facts")
    );
    assert_eq!(rows(&mut app).len(), 1);
    assert!(rows(&mut app)[0].ends_with("Elapsed time: 1 day"));
    let ours = "From In progress to Done. Jira measures from the first commit to the deployment, \
        and doesn't share that.";
    assert!(has_label(&mut app, ours));
    app.click("jira-report");
    let url = app.cx.opened_url().unwrap();
    assert!(
        url.ends_with("/jira/software/projects/AB/boards/10/reports/cycle-time"),
        "{url}"
    );

    // A click on the bar of the week in which 1 was done.
    let chosen = |app: &mut TestApp| {
        worked::<CycleTime, _>(app, |numbers, _, _| CycleTime::subject(numbers).unwrap())
    };
    let before = chosen(&mut app);
    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<CycleTime>>().ok().unwrap();
        let focus = frame.read(cx).chart_focus(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "end");
    for _ in 0..12 {
        let row = rows(&mut app);
        if row.iter().any(|it| it.starts_with("AB-1")) {
            break;
        }
        press(&mut app, "end");
        press(&mut app, "left");
        press(&mut app, "enter");
    }
    assert!(rows(&mut app)[0].starts_with("AB-1"));
    assert_ne!(chosen(&mut app), before);
    // The menu opens at the chosen week, so this one can be out of sight.
    app.click("week");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(chosen(&mut app), before);
}

#[gpui_kit::test]
fn deployments(cx: &mut TestAppContext) {
    let mut app = open(cx, team(), &[], &five_days());
    in_space(&mut app);
    app.click("tab-reports");
    app.click("report-Deployments");
    let url = app.cx.opened_url().unwrap();
    assert!(
        url.ends_with("/boards/10/reports/deployment-frequency"),
        "{url}"
    );
    // The list stays.
    assert!(is_on_screen(&mut app, "report-Flow"));
    assert!(!is_on_screen(&mut app, "report-Control"));
}
