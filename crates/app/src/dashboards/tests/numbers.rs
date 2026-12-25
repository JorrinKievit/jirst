//! The gadgets with charts and numbers.

use jirst_core::{
    board::Sprint,
    dashboards::{Left, SortBy},
    jql::{Names, parse},
    query::run,
};

use gpui_kit::{Role, SharedString};

use super::*;
use crate::{
    board::tests::click_label,
    dashboards::{gadgets::left_in_words, page::PREVIEW},
    reports::{
        Report,
        tests::{active, fill, know, scrum, work_now},
    },
    theme::heat_wash,
};

/// Work items 21 to 60, of which every fourth is resolved. Each has one of five labels and one of
/// two people or nobody. And two in the active sprint.
fn site(cx: &mut TestAppContext, sprints: Vec<Sprint>, gadgets: Vec<RawGadget>) -> TestApp<'_> {
    let ago = |days: i64| (Utc::now() - TimeDelta::days(days)).to_rfc3339();
    let mut work = work_now();
    let more = (21..61).map(|id: u64| {
        let day = (id % 7) as i64;
        let comment = |by: &str| json!({"author": who(by, by), "created": ago(day)});
        let person = who(&format!("p{}", id % 3), &format!("P {}", id % 3));
        let mut fields = json!({
            "labels": [format!("label {}", id % 5)], "created": ago(day + 2),
            "assignee": (!id.is_multiple_of(3)).then_some(person),
            "reporter": who("kim", "Kim"), "timeestimate": (id % 2) * 3600,
            "comment": {"comments": (0..id % 3).map(|_| comment("lee")).collect::<Vec<_>>()},
            "votes": {"votes": id % 4}});
        let is_done = id.is_multiple_of(4);
        if is_done {
            fields["resolution"] = json!({"id": "1", "name": "Done"});
            fields["resolutiondate"] = json!(ago(day));
        }
        let entry = |field, from: Option<&str>, to: &str| Entry {
            id,
            at: Utc::now() - TimeDelta::days(day),
            by: None,
            field,
            from: from.map(String::from),
            to: Some(to.into()),
        };
        let moves = match is_done {
            true => vec![
                entry(Logged::Status, Some("1"), "2"),
                entry(Logged::Resolution, None, "1"),
            ],
            false => Vec::new(),
        };
        let status = if is_done { DONE } else { TO_DO };
        (item(id, status, fields), moves)
    });
    work.extend(more);
    let mut app = TestApp::with_copy(cx, boards(), |store| {
        fill(store, &scrum(sprints), &work);
        let mut all = store.references(RefKind::Field).unwrap();
        fields(store);
        let own = store.references(RefKind::Field).unwrap();
        all.retain(|it| own.iter().all(|other| other.id != it.id));
        all.extend(own);
        store.replace_references(RefKind::Field, &all).unwrap();
        know(store, &work);
        let team = [dashboard("1", "Team", json!({}))];
        store.replace_references(RefKind::Dashboard, &team).unwrap();
        store.save_gadgets("1", &gadgets).unwrap();
        let recent = r#"["10"]"#;
        store.set_setting("app.recent_boards", recent).unwrap();
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    resize(&mut app, 2200., 1200.);
    go(&mut app, Screen::Dashboard("1".into()));
    app
}

/// Enough for every gadget with numbers.
fn about(jql: &str, field: &str) -> Setup {
    Setup {
        field: Some(field.into()),
        second_field: Some("assignee".into()),
        board: Some("10".into()),
        days: Some(14),
        ..from(jql)
    }
}

/// What a query finds, or what is in the panel.
fn count_here(app: &mut TestApp) -> usize {
    if here(app) != Screen::AllWork {
        return panel_shows(app).into_iter().count();
    }
    let jql = searched(app);
    // Only Jira answers by key in this copy.
    if let Some((_, keys)) = jql.split_once("key IN (") {
        return keys.split(',').count();
    }
    let area = area(app);
    let index = app.cx.read(|cx| area.read(cx).index().unwrap().clone());
    let names = store(app, |store| Names::load(store, ME).unwrap());
    match run(&parse(&jql).unwrap(), &names, &index, Utc::now()) {
        Ok(found) => found.ids.len(),
        Err(_) => panic!("only Jira can answer {jql}"),
    }
}

/// Back on the dashboard, without a panel.
fn back(app: &mut TestApp) {
    with(app, |shell, window, cx| shell.close_panel(window, cx));
    go(app, Screen::Dashboard("1".into()));
}

/// The first number in a text, such as 12 in "12 work items".
fn number_in(text: &str) -> usize {
    let digits = text.replace(',', "");
    let mut parts = digits.split(|it: char| !it.is_ascii_digit());
    let found = parts.find(|it| !it.is_empty());
    found
        .unwrap_or_else(|| panic!("no number in {text}"))
        .parse()
        .unwrap()
}

/// What this says, without its name.
fn said(label: &str) -> usize {
    number_in(label.rsplit(": ").next().unwrap())
}

/// Presses this, and tells how many work items it opened.
fn opened(app: &mut TestApp, id: impl Into<SharedString>) -> usize {
    app.click(id);
    frames(app);
    let count = count_here(app);
    back(app);
    count
}

fn focus_chart(app: &mut TestApp) {
    for _ in 0..40 {
        press(app, "tab");
        let is_there = app.window(|window, _| {
            window.elements().into_iter().any(|it| {
                let last = it.path().last().map(ToString::to_string);
                it.focused() == Some(true) && last.is_some_and(|id| id.starts_with("chart-"))
            })
        });
        if is_there {
            return;
        }
    }
    panic!("the keyboard can't reach the chart");
}

/// Goes to each point of the chart with the keyboard: what it says, and how many work items it
/// opens.
fn points(app: &mut TestApp) -> Vec<(String, usize)> {
    let mut all = Vec::new();
    loop {
        focus_chart(app);
        press(app, "home");
        for _ in 0..all.len() {
            press(app, "right");
        }
        let said = labels(app, "point").remove(0);
        if all.last().is_some_and(|(last, _)| *last == said) {
            return all;
        }
        press(app, "enter");
        frames(app);
        all.push((said, count_here(app)));
        back(app);
    }
}

/// The number after this name in what a point says.
fn value(said: &str, name: &str) -> f64 {
    let rest = said.split(&format!("{name}: ")).nth(1);
    let rest = rest.unwrap_or_else(|| panic!("no {name} in {said}"));
    rest.split(',').next().unwrap().parse().unwrap()
}

fn menu(app: &mut TestApp, entry: &str) {
    app.window(|window, cx| window.click(("more-gadget", 11u64), cx));
    frames(app);
    click_label(app, entry);
    frames(app);
}

/// Every kind with a chart or numbers.
const WITH_NUMBERS: [&str; 17] = [
    "stats-gadget",
    "two-dimensional-stats-gadget",
    "pie-chart-gadget",
    "heat-map-gadget",
    "workloadpie-gadget",
    "created-vs-resolved-issues-chart-gadget",
    "recently-created-chart-gadget",
    "resolution-time-gadget",
    "average-age-chart-gadget",
    "time-since-chart-gadget",
    "timeinstatus-gadget",
    "numberoftimesinstatus-gadget",
    "firstresponse-gadget",
    "bubble-chart-dashboard-item",
    "greenhopper-gadget-sprint-burndown",
    "greenhopper-gadget-sprint-days-remaining",
    "greenhopper-gadget-sprint-health",
];

#[gpui_kit::test]
fn every_kind_draws(cx: &mut TestAppContext) {
    let mut app = site(cx, vec![active()], Vec::new());
    // Nothing, one work item, and all of them.
    for jql in ["labels = nothing", "issuekey = AB-24", "project = AB"] {
        let gadgets = WITH_NUMBERS.iter().zip(0u64..).map(|(kind, id)| {
            let setup = about(jql, "labels");
            gadget(id, kind, (id / 2, id % 2), Some(setup))
        });
        let gadgets: Vec<_> = gadgets.collect();
        store(&mut app, |store| store.save_gadgets("1", &gadgets).unwrap());
        let id = Some("1".into());
        app.sync_says(SyncEvent::DashboardChanged { id });
        for width in [620., 1300., 2200.] {
            resize(&mut app, width, 9000.);
            let page = page(&mut app);
            let drawn = drawn(&mut app, &page);
            assert!(drawn.iter().all(|it| *it > 0), "{jql} {width}: {drawn:?}");
            let says = labels(&mut app, "gadget-says-");
            assert!(says.is_empty(), "{jql} {width}: {says:?}");
            // Something is in every one of them.
            for (id, kind) in WITH_NUMBERS.iter().enumerate() {
                let height = app.window(|window, _| {
                    let gadget = window.within(("gadget", id as u64));
                    gadget.find("inside").bounds().size.height
                });
                assert!(height > px(16.), "{kind} {jql} {width}");
            }
        }
    }

    // Each can be set up, with an example that shows the same.
    let page = page(&mut app);
    for (id, kind) in WITH_NUMBERS.iter().enumerate() {
        app.window(|window, cx| {
            page.update(cx, |page, cx| page.set_up(id as u64, window, cx));
        });
        frames(&mut app);
        let has_example = app.cx.read(|cx| {
            let frame = page.read(cx).frame(PREVIEW, cx).unwrap();
            frame.read(cx).filled().is_some()
        });
        let says = labels(&mut app, "gadget-says-");
        assert!(has_example && says.is_empty(), "{kind}: {says:?}");
        app.click("cancel");
        frames(&mut app);
    }
}

#[gpui_kit::test]
fn many_values(cx: &mut TestAppContext) {
    let kinds = [
        "stats-gadget",
        "two-dimensional-stats-gadget",
        "heat-map-gadget",
        "pie-chart-gadget",
    ];
    let gadgets = kinds.iter().zip(0u64..).map(|(kind, id)| {
        let setup = about("project = AB", "labels");
        gadget(id, kind, (id / 2, id % 2), Some(setup))
    });
    let mut app = site(cx, vec![], gadgets.collect());
    let ids: Vec<u64> = (100..300).collect();
    store(&mut app, |store| {
        let all = ids.iter().map(|id| {
            let label = format!("a very long label that no place has room for {id}");
            let person = who(&format!("q{id}"), &format!("Q {id}"));
            item(*id, TO_DO, json!({"labels": [label], "assignee": person}))
        });
        store.save_work_items(&all.collect::<Vec<_>>()).unwrap();
    });
    app.sync_says(changed(&ids));
    for width in [620., 1300.] {
        resize(&mut app, width, 3000.);
        // Nothing is wider than its gadget.
        for (gadget, id) in ["row-statistic-0", "grid-row-0", "heat-0", "chart"]
            .into_iter()
            .enumerate()
        {
            let (all, at) = app.window(|window, _| {
                let gadget = window.within(("gadget", gadget as u64));
                let mut inside = gadget.elements().into_iter();
                let part = inside.find(|it| {
                    let last = it.path().last().map(ToString::to_string);
                    last.is_some_and(|it| it.starts_with(id))
                });
                (gadget.find("content").bounds(), part.unwrap().bounds())
            });
            assert!(at.right() <= all.right(), "{id} {width}: {at:?} {all:?}");
        }
    }
    // Each shows a part, and more when someone asks.
    assert_eq!(labels(&mut app, "row-statistic-").len(), 20);
    assert_eq!(labels(&mut app, "heat-").len(), 60);
    let more = |app: &mut TestApp, id: u64| {
        let at = app.window(|window, _| {
            let button = window.within(("gadget", id)).find("show-more");
            button.bounds()
        });
        let frame = page(app).read_with(app.cx, |page, _| page.frames()[id as usize].clone());
        frame.update(app.cx, |frame, cx| frame.reveal(at, cx));
        frames(app);
        app.window(|window, cx| window.within(("gadget", id)).click("show-more", cx));
        frames(app);
    };
    more(&mut app, 0);
    more(&mut app, 2);
    assert_eq!(labels(&mut app, "row-statistic-").len(), 40);
    assert_eq!(labels(&mut app, "heat-").len(), 120);
}

#[gpui_kit::test]
fn statistics(cx: &mut TestAppContext) {
    let by = |count, descending| Setup {
        order: Some(SortBy { count, descending }),
        resolved: Some(true),
        ..about("labels is not EMPTY", "labels")
    };
    let one = |setup| [gadget(11, "stats-gadget", (0, 0), Some(setup))];
    let mut app = site(cx, vec![], one(by(true, true)).into());
    let rows = |app: &mut TestApp| labels(app, "row-statistic-");
    assert!(rows(&mut app)[0].ends_with(": 8 work items, 20%"));
    let change = |app: &mut TestApp, setup: Setup| {
        store(app, |store| store.save_gadgets("1", &one(setup)).unwrap());
        let id = Some("1".into());
        app.sync_says(SyncEvent::DashboardChanged { id });
        frames(app);
    };
    change(&mut app, by(false, false));
    assert!(rows(&mut app)[0].starts_with("label 0"));
    change(&mut app, by(false, true));
    assert!(rows(&mut app)[0].starts_with("label 4"));

    // Each number is what its list has, also without finished work.
    let open = Setup {
        resolved: None,
        ..by(true, true)
    };
    change(&mut app, open);
    let all = rows(&mut app);
    assert_eq!(all.len(), 5);
    for (at, row) in all.iter().enumerate() {
        assert_eq!(opened(&mut app, format!("statistic-{at}")), said(row));
    }
    assert_eq!(opened(&mut app, "statistic-total"), 30);
}

/// A board has no query of its own, so its numbers open the work items by their keys.
#[gpui_kit::test]
fn numbers_of_a_board(cx: &mut TestAppContext) {
    let setup = Setup {
        source: Some(Source::Board("10".into())),
        ..about("", "labels")
    };
    let gadgets = vec![
        gadget(11, "stats-gadget", (0, 0), Some(setup.clone())),
        gadget(12, "two-dimensional-stats-gadget", (0, 1), Some(setup)),
    ];
    let mut app = site(cx, vec![active()], gadgets);
    let row = labels(&mut app, "row-statistic-").remove(0);
    assert_eq!(opened(&mut app, "statistic-0"), said(&row), "{row}");
    let cell = labels(&mut app, "grid-0-0").remove(0);
    assert_eq!(opened(&mut app, "grid-0-0"), said(&cell), "{cell}");
}

#[gpui_kit::test]
fn two_dimensions(cx: &mut TestAppContext) {
    let setup = Setup {
        number: Some(2),
        ..about("labels is not EMPTY", "labels")
    };
    let kind = "two-dimensional-stats-gadget";
    let mut app = site(cx, vec![], vec![gadget(11, kind, (0, 0), Some(setup))]);
    let rows = |app: &mut TestApp| {
        app.window(|window, _| {
            let rows = (0..9).map(|y| format!("grid-row-{y}"));
            rows.filter(|id| window.try_find(id.clone()).is_some())
                .count()
        })
    };
    assert_eq!(rows(&mut app), 2);
    for id in ["grid-0-0", "grid-1-all", "grid-all-1", "grid-all"] {
        let label = app.window(|window, _| window.find(id).label().unwrap().to_string());
        assert_eq!(opened(&mut app, id), said(&label), "{label}");
    }
    assert!(has_label(&mut app, "Total: 40 work items"));
    app.click("show-more");
    frames(&mut app);
    assert_eq!(rows(&mut app), 3);

    // Without room for all columns there are buttons to the others.
    assert!(!is_on_screen(&mut app, "next-columns"));
    resize(&mut app, 700., 900.);
    let columns = |app: &mut TestApp| labels(app, "columns").remove(0);
    let first = columns(&mut app);
    assert!(
        first.starts_with("1–") && first.ends_with(" of 5"),
        "{first}"
    );
    // Two fit, so the last one is two pages on.
    for _ in 0..2 {
        app.click("next-columns");
        frames(&mut app);
    }
    let last = columns(&mut app);
    assert!(last.contains("–5 of"), "{last}");
}

#[gpui_kit::test]
fn heat_map(cx: &mut TestAppContext) {
    let setup = about("project = AB", "status");
    let gadgets = vec![gadget(11, "heat-map-gadget", (0, 0), Some(setup))];
    let mut app = site(cx, vec![], gadgets);
    let expected = [
        "Doing: 1 work item",
        "Done: 10 work items",
        "To do: 31 work items",
    ];
    for (at, label) in expected.into_iter().enumerate() {
        assert_eq!(labels(&mut app, &format!("heat-{at}")), [label]);
    }
    let heights = [0, 1, 2].map(|at| {
        app.window(|window, _| {
            let tile = window.find(format!("heat-{at}"));
            tile.bounds().size.height
        })
    });
    assert!(
        heights[0] <= heights[1] && heights[1] < heights[2],
        "{heights:?}"
    );
    assert_eq!(opened(&mut app, "heat-1"), 10);
    app.cx.read(|cx| {
        let roles = cx.roles();
        for step in 0..4 {
            for is_under in [false, true] {
                let back = heat_wash(roles.chart_1, step, is_under);
                let back = roles.raised.blend(back);
                assert!(contrast(roles.text, back) >= 4.5, "{step} {is_under}");
            }
        }
    });
}

#[gpui_kit::test]
fn shares(cx: &mut TestAppContext) {
    let setup = about("labels is not EMPTY", "assignee");
    let gadgets = vec![gadget(11, "pie-chart-gadget", (0, 0), Some(setup))];
    let mut app = site(cx, vec![], gadgets);
    let all = points(&mut app);
    assert_eq!(all.len(), 3);
    for (said, count) in all {
        // "P 1. 35%: 14".
        assert_eq!(
            number_in(said.rsplit(": ").next().unwrap()),
            count,
            "{said}"
        );
    }
}

#[gpui_kit::test]
fn periods(cx: &mut TestAppContext) {
    let kinds = [
        ("recently-created-chart-gadget", &["Resolved", "Open"][..]),
        ("created-vs-resolved-issues-chart-gadget", &[]),
        ("average-age-chart-gadget", &[]),
        ("resolution-time-gadget", &[]),
        ("timeinstatus-gadget", &[]),
        ("firstresponse-gadget", &[]),
        ("time-since-chart-gadget", &["Work items"]),
    ];
    let mut app = site(cx, vec![], Vec::new());
    for (kind, names) in kinds {
        let setup = Setup {
            days: Some(9),
            trend: Some(true),
            ..about("labels is not EMPTY", "labels")
        };
        let one = [gadget(11, kind, (0, 0), Some(setup))];
        store(&mut app, |store| store.save_gadgets("1", &one).unwrap());
        let id = Some("1".into());
        app.sync_says(SyncEvent::DashboardChanged { id });
        frames(&mut app);
        let all = points(&mut app);
        assert_eq!(all.len(), 10, "{kind}");
        assert!(all.iter().any(|it| it.1 > 0), "{kind}");
        for (said, count) in &all {
            if !names.is_empty() {
                let sum: f64 = names.iter().map(|name| value(said, name)).sum();
                assert_eq!(sum, *count as f64, "{kind}: {said}");
            }
        }
        match kind {
            // They add up, so the last one has everything.
            "created-vs-resolved-issues-chart-gadget" => {
                let (said, count) = all.last().unwrap();
                assert_eq!((value(said, "Created"), *count), (40., 40), "{said}");
                assert_eq!(value(said, "Resolved"), 10.);
                assert_eq!(value(said, "Open"), 30.);
            }
            "average-age-chart-gadget" => assert_eq!(all.last().unwrap().1, 30),
            // Everything with a comment, because none of those is by its reporter.
            "firstresponse-gadget" => {
                let answered = (21..61).filter(|id: &u64| !id.is_multiple_of(3)).count();
                assert_eq!(all.iter().map(|it| it.1).sum::<usize>(), answered);
            }
            "resolution-time-gadget" | "timeinstatus-gadget" => {
                assert_eq!(all.iter().map(|it| it.1).sum::<usize>(), 10, "{kind}");
            }
            _ => {}
        }
    }
}

/// An average can be 0, and that isn't the same as nothing.
#[gpui_kit::test]
fn average_of_nothing(cx: &mut TestAppContext) {
    let setup = |statuses: &[&str], jql| Setup {
        days: Some(9),
        statuses: statuses.iter().map(ToString::to_string).collect(),
        ..about(jql, "labels")
    };
    // Those that are resolved were never in 3.
    let kind = "timeinstatus-gadget";
    let gadgets = vec![
        gadget(11, kind, (0, 0), Some(setup(&["3"], "labels is not EMPTY"))),
        gadget(12, kind, (0, 1), Some(setup(&["1"], "labels = nothing"))),
    ];
    let mut app = site(cx, vec![], gadgets);
    let charts = |app: &mut TestApp, id: u64| {
        app.window(|window, _| {
            let gadget = window.within(("gadget", id));
            gadget.find_all_by_role(Role::ListBox).len()
        })
    };
    assert_eq!(charts(&mut app, 11), 1);
    assert_eq!(charts(&mut app, 12), 0);
}

/// A work item with two values that are both in "Other" is in there once.
#[gpui_kit::test]
fn other_in_a_pie(cx: &mut TestAppContext) {
    let setup = about("labels is not EMPTY", "labels");
    let gadgets = vec![gadget(11, "pie-chart-gadget", (0, 0), Some(setup))];
    let mut app = site(cx, vec![], gadgets);
    let ids: Vec<u64> = (100..110).collect();
    store(&mut app, |store| {
        let all = ids.iter().map(|id| {
            let labels = [format!("one {id}"), format!("two {id}")];
            item(*id, TO_DO, json!({"labels": labels}))
        });
        store.save_work_items(&all.collect::<Vec<_>>()).unwrap();
    });
    app.sync_says(changed(&ids));
    frames(&mut app);
    focus_chart(&mut app);
    press(&mut app, "end");
    let said = labels(&mut app, "point").remove(0);
    assert!(said.starts_with("Other"), "{said}");
    let count = number_in(said.rsplit(": ").next().unwrap());
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(count_here(&mut app), count, "{said}");
}

#[gpui_kit::test]
fn bubble(cx: &mut TestAppContext) {
    let setup = about("issuekey in (AB-21, AB-22, AB-28, AB-35)", "labels");
    let kind = "bubble-chart-dashboard-item";
    let gadgets = vec![gadget(11, kind, (0, 0), Some(setup))];
    let mut app = site(cx, vec![], gadgets);
    // 21 and 35 are in the same place across, and 28 is resolved. All can be reached.
    let mut seen = Vec::new();
    for at in 1..=3 {
        focus_chart(&mut app);
        press(&mut app, "home");
        for _ in 1..at {
            press(&mut app, "right");
        }
        let said = labels(&mut app, "point").remove(0);
        press(&mut app, "enter");
        let id = panel_shows(&mut app).unwrap();
        assert!(said.starts_with(&format!("AB-{id} ")), "{said}");
        assert_eq!(value(&said, "Comments"), (id % 3) as f64);
        seen.push(id);
        back(&mut app);
    }
    seen.sort();
    assert_eq!(seen, [21, 22, 35]);
}

#[gpui_kit::test]
fn sprint_gadgets(cx: &mut TestAppContext) {
    let kinds = ["burndown", "days-remaining", "health"];
    let gadgets = kinds.iter().zip(11u64..).map(|(kind, id)| {
        let kind = format!("greenhopper-gadget-sprint-{kind}");
        gadget(id, &kind, (id - 11, 0), Some(about("", "labels")))
    });
    let mut app = site(cx, vec![active()], gadgets.collect());
    resize(&mut app, 2200., 2000.);
    let left = labels(&mut app, "days-left").remove(0);
    assert!(left.ends_with("working days left"), "{left}");
    let label = |app: &mut TestApp, id| labels(app, id).remove(0);
    let done = label(&mut app, "work-done");
    assert_eq!(done, "Work done: 0%, 0 of 8 (Story Points)");
    assert!(label(&mut app, "time-gone").starts_with("Time gone: "));
    assert_eq!(label(&mut app, "scope-change"), "Scope change: No change");
    focus_chart(&mut app);
    press(&mut app, "home");
    assert!(label(&mut app, "point").contains("Remaining work: 8"));
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(count_here(&mut app), 2);

    for (left, words) in [
        (Left::Days(0), "No working days left"),
        (Left::Days(1), "1 working day left"),
        (Left::Days(4), "4 working days left"),
        (Left::Ended(0), "Ended today"),
        (Left::Ended(1), "Ended 1 day ago"),
        (Left::Ended(2), "Ended 2 days ago"),
    ] {
        assert_eq!(left_in_words(left), words);
    }
}

#[gpui_kit::test]
fn which_sprint(cx: &mut TestAppContext) {
    let other = Sprint {
        id: 23,
        name: "Other team".into(),
        ..active()
    };
    let kind = "greenhopper-gadget-sprint-health";
    let gadgets = vec![gadget(11, kind, (0, 0), Some(about("", "labels")))];
    let mut app = site(cx, vec![active(), other], gadgets);
    let asks = "More than one sprint is active";
    assert_eq!(labels(&mut app, "gadget-says-"), [asks]);
    app.window(|window, cx| window.click(("choose-sprint", 22u64), cx));
    frames(&mut app);
    assert!(is_on_screen(&mut app, "work-done"));
    // News doesn't make it ask again, and someone can.
    news(&mut app, changed(&[11]));
    frames(&mut app);
    assert!(is_on_screen(&mut app, "work-done"));
    app.click("another-sprint");
    frames(&mut app);
    assert_eq!(labels(&mut app, "gadget-says-"), [asks]);
}

#[gpui_kit::test]
fn charts_as_table(cx: &mut TestAppContext) {
    let setup = about("labels is not EMPTY", "assignee");
    let gadgets = vec![gadget(11, "pie-chart-gadget", (0, 0), Some(setup))];
    let mut app = site(cx, vec![], gadgets);
    menu(&mut app, "Show as table");
    let rows = labels(&mut app, "number-row-");
    assert_eq!(rows.len(), 3);
    for (at, row) in rows.iter().enumerate() {
        let count = row.split("Work items: ").nth(1).unwrap();
        assert_eq!(opened(&mut app, format!("open-{at}-0")), number_in(count));
    }
    // It stays that way.
    app.restart();
    resize(&mut app, 2200., 1200.);
    go(&mut app, Screen::Dashboard("1".into()));
    assert!(is_on_screen(&mut app, "numbers"));
    menu(&mut app, "Show as chart");
    assert!(!is_on_screen(&mut app, "numbers"));

    menu(&mut app, "Open as report");
    let Screen::Reports { board, report, .. } = here(&mut app) else {
        panic!("no report");
    };
    assert_eq!((board.as_str(), report), ("10", Some(Report::Pie)));
    frames(&mut app);
    // The same numbers.
    let report = labels(&mut app, "row-0-");
    assert_eq!(report, rows);
}

/// Starts a wallboard with the dashboard that is open.
fn on_wall(app: &mut TestApp) {
    app.click("view-as-wallboard");
    for _ in 0..4 {
        app.wait(std::time::Duration::from_millis(250));
        frames(app);
    }
}

#[gpui_kit::test]
fn on_a_wallboard(cx: &mut TestAppContext) {
    let mut app = site(cx, vec![active()], Vec::new());
    let ids: Vec<u64> = (100..300).collect();
    store(&mut app, |store| {
        let all = ids.iter().map(|id| {
            let label = format!("a very long label that no place has room for {id}");
            item(*id, TO_DO, json!({"labels": [label]}))
        });
        store.save_work_items(&all.collect::<Vec<_>>()).unwrap();
    });
    app.sync_says(changed(&ids));
    // In one to three rows.
    for (jql, kinds) in [
        ("project = AB", &WITH_NUMBERS[..]),
        ("issuekey = AB-25", &WITH_NUMBERS[..]),
    ] {
        for (part, count) in kinds.chunks(6).zip([1, 2, 3]) {
            let columns = part.len().div_ceil(count) as u64;
            let gadgets = part.iter().zip(0u64..).map(|(kind, id)| {
                let mut it = gadget(
                    id,
                    kind,
                    (id / columns, id % columns),
                    Some(about(jql, "labels")),
                );
                let colour = ["blue", "red", "green"][(id / columns) as usize];
                it.json["color"] = json!(colour);
                it
            });
            let gadgets: Vec<_> = gadgets.collect();
            store(&mut app, |store| store.save_gadgets("1", &gadgets).unwrap());
            let id = Some("1".into());
            app.sync_says(SyncEvent::DashboardChanged { id });
            let screens = [(1280., 720.), (1920., 1080.), (3840., 2160.)];
            // One work item doesn't fit differently on a larger one.
            let screens = if jql == "project = AB" {
                &screens[..]
            } else {
                &screens[..1]
            };
            for (width, height) in screens.iter().copied() {
                resize(&mut app, width, height);
                on_wall(&mut app);
                for (id, kind) in part.iter().enumerate() {
                    app.window(|window, _| {
                        let at = window.find(("gadget", id as u64)).bounds();
                        let gadget = window.within(("gadget", id as u64));
                        let mut parts = gadget.elements().into_iter();
                        // A chart, a row or a tile, in full.
                        let first = parts.find(|it| {
                            let last = it.path().last().map(ToString::to_string);
                            let last = last.unwrap_or_default();
                            let all = [
                                "chart-",
                                "row-statistic-0",
                                "grid-row-0",
                                "heat-0",
                                "days-left",
                                "work-done",
                            ];
                            all.iter().any(|it| last.starts_with(it))
                        });
                        let first = first.unwrap_or_else(|| panic!("{kind} {jql} {width}"));
                        let own = first.bounds();
                        assert!(
                            own.size.height > px(16.)
                                && own.right() <= at.right()
                                && own.bottom() <= at.bottom(),
                            "{kind} {jql} {width}: {own:?} in {at:?}"
                        );
                        assert!(gadget.try_find("show-more").is_none());
                    });
                }
                press(&mut app, "escape");
                press(&mut app, "escape");
                frames(&mut app);
            }
        }
    }
}

#[gpui_kit::test]
fn sprint_on_a_wallboard(cx: &mut TestAppContext) {
    let other = Sprint {
        id: 23,
        name: "Other team".into(),
        ..active()
    };
    let kind = "greenhopper-gadget-sprint-health";
    let gadgets = vec![gadget(11, kind, (0, 0), Some(about("", "labels")))];
    let mut app = site(cx, vec![active(), other], gadgets);
    // Nobody can choose there.
    on_wall(&mut app);
    let asks = "More than one sprint is active";
    assert_eq!(labels(&mut app, "gadget-says-"), [asks]);
    assert!(!is_on_screen(&mut app, ("choose-sprint", 22u64)));
    press(&mut app, "escape");
    press(&mut app, "escape");
    frames(&mut app);
    app.window(|window, cx| window.click(("choose-sprint", 22u64), cx));
    frames(&mut app);
    on_wall(&mut app);
    assert!(is_on_screen(&mut app, "work-done") && !is_on_screen(&mut app, "another-sprint"));
}
