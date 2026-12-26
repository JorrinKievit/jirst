//! The reports about work items: any list of them, by a field, a period or their time.

use jirst_core::{api::ApiError, dashboards::WhichTime, reports::over_time::Period};

use super::*;
use crate::{
    all_work::tests::{connect, filter},
    board::tests::subtask,
    edit::tests::Fake,
    reports::{
        ages::AverageAge,
        created::{self, TimeSince},
        frame::ReportView,
        pie::{Pie, WorkloadPie},
        time_tracking::TimeTracking,
        workload::{UserWorkload, VersionWorkload},
    },
};

const HOUR: u64 = 3600;

/// So long ago, as Jira writes it.
fn ago(days: i64) -> String {
    let at = Utc::now() - TimeDelta::days(days);
    at.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string()
}

fn who(id: &str) -> Value {
    json!({"accountId": id, "displayName": id.to_uppercase()})
}

fn version(id: &str, name: &str) -> Value {
    json!([{"id": id, "name": name}])
}

/// Four in space AB. 1 has two labels and time, 2 is its sub-task, 3 is resolved, and 4 has nothing.
fn four() -> Vec<(WorkItem, Vec<Entry>)> {
    let time = |original: u64, left: u64, spent: u64| {
        json!({"timeoriginalestimate": original * HOUR, "timeestimate": left * HOUR,
            "timespent": spent * HOUR})
    };
    let with = |mut item: WorkItem, more: &[Value]| {
        for (field, value) in more.iter().flat_map(|it| it.as_object().unwrap()) {
            item.fields[field] = value.clone();
        }
        (item, Vec::new())
    };
    vec![
        with(
            item(1, DOING, json!({"created": ago(3), "assignee": who("kim")})),
            &[
                time(8, 4, 2),
                json!({"labels": ["phone", "web"], "fixVersions": version("70", "2.0")}),
            ],
        ),
        with(
            subtask(2, 1, TO_DO),
            &[
                time(2, 3, 1),
                json!({"created": ago(2), "assignee": who("70121:sam")}),
            ],
        ),
        with(
            item(3, DONE, json!({"created": ago(5), "assignee": who("kim")})),
            &[
                time(1, 0, 1),
                json!({"resolution": {"id": "1", "name": "Fixed"}, "resolutiondate": ago(1),
                    "labels": ["web"], "fixVersions": version("70", "2.0")}),
            ],
        ),
        with(item(4, TO_DO, json!({"created": ago(1)})), &[]),
    ]
}

/// Board 10 with that, two versions, a filter and a second space without work.
fn open_four<'a>(cx: &'a mut TestAppContext) -> TestApp<'a> {
    open_with(cx, &four())
}

fn open_with<'a>(cx: &'a mut TestAppContext, work: &[(WorkItem, Vec<Entry>)]) -> TestApp<'a> {
    let kanban = BoardSettings {
        kind: BoardKind::Kanban,
        ..scrum(Vec::new())
    };
    let mut app = open(cx, kanban, &[], work);
    store(&mut app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        for (id, name, kind) in [
            ("labels", "Labels", "array"),
            ("issuetype", "Work type", "issuetype"),
            ("project", "Space", "project"),
            ("resolution", "Resolution", "resolution"),
            ("created", "Created", "datetime"),
            ("resolutiondate", "Resolved", "datetime"),
            ("updated", "Updated", "datetime"),
        ] {
            fields.push(Reference {
                kind: RefKind::Field,
                id: id.into(),
                name: name.into(),
                json: json!({"id": id, "name": name, "clauseNames": [id],
                    "schema": {"type": kind, "system": id}}),
            });
        }
        store.replace_references(RefKind::Field, &fields).unwrap();
        let version = |id: &str, name: &str, day: Option<String>| Reference {
            kind: RefKind::Version,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "projectId": 1, "released": day.is_some(),
                "releaseDate": day, "archived": false}),
        };
        let day = ago(2)[..10].to_string();
        let versions = [
            version("71", "1.0.1", Some(day.clone())),
            version("72", "1.0", Some(day)),
            version("70", "2.0", None),
        ];
        store
            .replace_references(RefKind::Version, &versions)
            .unwrap();
        let filters = [filter("40", "Phones", "labels = phone", false, true)];
        store.replace_references(RefKind::Filter, &filters).unwrap();
        let mut spaces = store.references(RefKind::Space).unwrap();
        spaces.push(Reference {
            kind: RefKind::Space,
            id: "2".into(),
            name: "Beta".into(),
            json: json!({"id": "2", "key": "CD", "name": "Beta", "projectTypeKey": "software"}),
        });
        store.replace_references(RefKind::Space, &spaces).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    news(&mut app, SyncEvent::ReferencesChanged);
    app
}

/// Draws it until everything it waits for is there.
fn rest(app: &mut TestApp) {
    for _ in 0..4 {
        app.window(|_, _| {});
        app.settle();
    }
}

fn shown(app: &mut TestApp, report: Report) {
    show(app, report);
    rest(app);
}

fn change<R: ReportView>(app: &mut TestApp, change: impl Fn(&mut R::Options)) {
    with(app, |shell, _, cx| {
        let view = shell.screens.view().unwrap();
        let frame = view.downcast::<Frame<R>>().ok().unwrap();
        frame.update(cx, |frame, cx| frame.change(change, cx));
    });
    rest(app);
}

fn choose(app: &mut TestApp, button: &'static str, label: &str) {
    app.click(button);
    rest(app);
    click_label(app, label);
    rest(app);
}

fn jql_here(app: &mut TestApp) -> String {
    assert_eq!(here(app), Screen::AllWork);
    with(app, |shell, _, cx| {
        let all_work = shell.screens.all_work().unwrap();
        all_work.read(cx).jql().to_string()
    })
}

#[gpui_kit::test]
fn pie_and_table(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::Pie);
    assert!(has_label(&mut app, "Work items from: Alpha"));
    assert!(has_label(&mut app, "By: assignee"));
    let by_person = [
        "KIM, Work items: 2, Share: 50%",
        "70121:SAM, Work items: 1, Share: 25%",
        "Unassigned, Work items: 1, Share: 25%",
    ];
    assert_eq!(rows(&mut app), by_person);

    choose(&mut app, "field", "Labels");
    let by_label = [
        "web, Work items: 2, Share: 50%",
        "No label, Work items: 2, Share: 50%",
        "phone, Work items: 1, Share: 25%",
    ];
    assert_eq!(rows(&mut app), by_label);
    let note = "A work item with several values in Labels is counted in each of them";
    assert!(has_label(&mut app, note));

    // A slice is a search of its own.
    app.click("row-0-0");
    assert_eq!(jql_here(&mut app), "project = AB AND labels = web");
}

#[gpui_kit::test]
fn many_slices(cx: &mut TestAppContext) {
    let label = |id: u64| {
        let labels: Vec<_> = (id..=30).map(|at| format!("l{at:02}")).collect();
        (item(id, TO_DO, json!({"labels": labels})), Vec::new())
    };
    let mut app = open_with(cx, &(1..=30).map(label).collect::<Vec<_>>());
    shown(&mut app, Report::Pie);
    change::<Pie>(&mut app, |options| options.field = Some("labels".into()));
    let (points, rows) = worked::<Pie, _>(&mut app, |numbers, _, known| {
        let sections = Pie::sections(numbers, known);
        let rows = sections[0].rows.iter().map(|it| it.at.unwrap());
        (Pie::points(numbers), rows.collect::<Vec<_>>())
    });
    // Seven with a colour, and the others together. The table has them all.
    assert_eq!((points.len(), rows.len()), (8, 30));
    assert_eq!((rows[6], rows[7], rows[29]), (6., 7., 7.));
    // Each work item once, also when several of the others are its labels.
    assert!(matches!(&points[7].1, Opens::Items(items) if items.len() == 23));
}

#[gpui_kit::test]
fn source(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::Pie);
    choose(&mut app, "source", "Phones");
    assert!(has_label(&mut app, "Work items from: Phones"));
    assert_eq!(rows(&mut app), ["KIM, Work items: 1, Share: 100%"]);
    choose(&mut app, "source", "Beta, CD");
    assert!(rows(&mut app).is_empty());
    // The next Enter is for the same button.
    press(&mut app, "enter");
    rest(&mut app);
    assert!(is_on_screen(&mut app, "own-jql"));
    press(&mut app, "escape");

    // With JQL of your own, that starts as what was chosen.
    app.click("source");
    app.click("own-jql");
    press(&mut app, "secondary-a");
    // It isn't finished, so it says why nothing happens.
    type_text(&mut app, "assignee =");
    app.click("run-jql");
    rest(&mut app);
    assert!(is_on_screen(&mut app, "below"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "assignee is EMPTY");
    app.click("run-jql");
    rest(&mut app);
    assert!(has_label(&mut app, "Work items from: assignee is EMPTY"));
    assert_eq!(rows(&mut app), ["Unassigned, Work items: 1, Share: 100%"]);

    // It stays, and every report has its own.
    app.restart();
    rest(&mut app);
    assert!(has_label(&mut app, "Work items from: assignee is EMPTY"));
    shown(&mut app, Report::GroupBy);
    assert!(has_label(&mut app, "Work items from: Alpha"));
}

#[gpui_kit::test]
fn source_that_jira_answers(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::Pie);
    let ask = |options: &mut pie::Options| {
        let jql = "issuekey in votedIssues()";
        options.source = Some(jirst_core::reports::Source::Jql(jql.into()));
    };
    change::<Pie>(&mut app, ask);
    assert!(has_text(&mut app, "Only Jira can answer this"));
    // Another one can still be chosen.
    assert!(is_on_screen(&mut app, "source"));

    let pages = [
        Err(ApiError::Offline),
        Ok((vec![1, 4], Some("next".to_string()))),
        Ok(((100..1200).collect(), Some("more".to_string()))),
        Err(ApiError::Offline),
    ];
    let fake = Fake {
        pages: std::sync::Mutex::new(pages.into_iter().collect()),
        ..Fake::default()
    };
    let fake = connect(&mut app, fake);
    // There is a connection again, so it asks by itself, but only once.
    rest(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 1);
    app.click("ask-again");
    rest(&mut app);
    // It stops at 1,000, and never reads the rest.
    assert_eq!(fake.asked.lock().unwrap().len(), 3);
    assert!(has_text(&mut app, "Jira answered this"));
    let first = "This counts only the first 1,000 work items that Jira found";
    assert!(has_label(&mut app, first));
    assert!(has_label(&mut app, "998 work items not counted"));
    assert_eq!(rows(&mut app).len(), 2);

    // News doesn't make it ask again, and opening another report about it has its answer.
    news(&mut app, changed(&[4]));
    rest(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 3);

    // Without a connection the last answer is there. News doesn't make it forget to ask later.
    app.restart();
    rest(&mut app);
    assert!(has_text(&mut app, "Jira answered this"));
    news(&mut app, changed(&[4]));
    let pages = [Ok((vec![4], None))].into_iter().collect();
    let fake = Fake {
        pages: std::sync::Mutex::new(pages),
        ..Fake::default()
    };
    let fake = connect(&mut app, fake);
    rest(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 1);
    assert_eq!(rows(&mut app).len(), 1);
}

#[gpui_kit::test]
fn broken_sources(cx: &mut TestAppContext) {
    use jirst_core::reports::Source;
    let mut app = open_four(cx);
    shown(&mut app, Report::Pie);
    for (source, text) in [
        (
            Source::Filter("99".into()),
            "You can't see this filter any more",
        ),
        (Source::Space("99".into()), "This space isn't here any more"),
        (
            Source::Jql("labels =".into()),
            "Jirst can't read this query",
        ),
    ] {
        change::<Pie>(&mut app, |options| options.source = Some(source.clone()));
        assert!(has_text(&mut app, text), "{text}");
        assert!(is_on_screen(&mut app, "source"));
    }
}

/// The values per period that aren't 0, the oldest first.
fn counts(app: &mut TestApp) -> Vec<String> {
    let all = rows(app).into_iter().rev();
    let all = all.map(|it| it.split_once(", ").unwrap().1.to_string());
    all.filter(|it| it.chars().any(|it| ('1'..='9').contains(&it)))
        .collect()
}

#[gpui_kit::test]
fn over_time_options(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::CreatedResolved);
    change::<Over<created::CreatedResolved>>(&mut app, |options| options.days = 6);
    let marks = |app: &mut TestApp| {
        worked::<Over<created::CreatedResolved>, _>(app, |numbers, _, _| {
            let marks = numbers.marks().into_iter().map(String::from);
            let drawn = numbers.drawn().into_iter().map(String::from);
            (marks.collect::<Vec<_>>(), drawn.collect::<Vec<_>>())
        })
    };
    assert_eq!(
        counts(&mut app),
        [
            "Created: 1, Resolved: 0, Open: 1",
            "Created: 0, Resolved: 0, Open: 1",
            "Created: 1, Resolved: 0, Open: 2",
            "Created: 1, Resolved: 0, Open: 3",
            "Created: 1, Resolved: 1, Open: 3",
            "Created: 0, Resolved: 0, Open: 3",
        ]
    );
    // Only major versions, and only what came in and went out.
    let drawn = vec!["Created".to_string(), "Resolved".to_string()];
    assert_eq!(marks(&mut app), (vec!["1.0".to_string()], drawn));
    choose(&mut app, "versions", "All");
    app.click("trend");
    app.click("add-up");
    rest(&mut app);
    let (versions, drawn) = marks(&mut app);
    assert_eq!((versions.len(), drawn.len()), (2, 3));
    let last = counts(&mut app).pop().unwrap();
    assert_eq!(last, "Created: 4, Resolved: 1, Open: 3");
    // A click finds everything that was added up.
    let opens = worked::<Over<created::CreatedResolved>, _>(&mut app, |numbers, _, _| {
        Over::<created::CreatedResolved>::points(numbers).pop()
    });
    assert!(matches!(opens, Some((_, Opens::Items(items))) if items.len() == 4));
    choose(&mut app, "versions", "None");
    assert!(marks(&mut app).0.is_empty());

    // Every period has its own limit, and a number over it is taken back.
    assert!(has_text(&mut app, "How many days back"));
    choose(&mut app, "per", "Year");
    change::<Over<created::CreatedResolved>>(&mut app, |options| options.days = 2000);
    choose(&mut app, "per", "Hour");
    let days = |app: &mut TestApp| {
        worked::<Over<created::CreatedResolved>, _>(app, |_, options, _| options.days)
    };
    assert_eq!(days(&mut app), 10);
    app.click("days");
    press(&mut app, "secondary-a");
    type_text(&mut app, "11");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "days: type 1 to 10"));
    assert_eq!(days(&mut app), 10);
    press(&mut app, "secondary-a");
    type_text(&mut app, "2");
    assert!(!has_label(&mut app, "days: type 1 to 10"));
    press(&mut app, "enter");
    assert_eq!(days(&mut app), 2);
}

#[gpui_kit::test]
fn ages_and_dates(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::AverageAge);
    // 3, 2 and 1 days old.
    let last = rows(&mut app).swap_remove(0);
    assert!(
        last.ends_with("Open work items: 3, Average age (days): 2"),
        "{last}"
    );
    let points = worked::<Over<AverageAge>, _>(&mut app, |numbers, _, _| {
        Over::<AverageAge>::points(numbers).len()
    });
    assert_eq!(points, 31);

    shown(&mut app, Report::ResolutionTime);
    assert_eq!(counts(&mut app), ["Resolved: 1, Average time (days): 4"]);
    shown(&mut app, Report::RecentlyCreated);
    let created = ["Resolved: 1, Open: 0", "Resolved: 0, Open: 1"];
    assert_eq!(counts(&mut app)[..2], created);

    shown(&mut app, Report::TimeSince);
    assert_eq!(counts(&mut app).len(), 4);
    choose(&mut app, "date-field", "Resolved");
    assert_eq!(counts(&mut app), ["Work items: 1"]);
    change::<Over<TimeSince>>(&mut app, |options| options.per = Period::Year);
    // One work item opens in the panel.
    let at = rows(&mut app).iter().position(|it| it.ends_with(": 1"));
    app.click(gpui_kit::SharedString::from(format!(
        "row-0-{}",
        at.unwrap()
    )));
    assert_eq!(in_panel(&mut app), Some(3));
}

#[gpui_kit::test]
fn without_history(cx: &mut TestAppContext) {
    let work = four();
    let mut app = open_with(cx, &[]);
    store(&mut app, |store| {
        let items: Vec<_> = work.iter().map(|it| it.0.clone()).collect();
        store.save_work_items(&items).unwrap();
    });
    news(&mut app, changed(&[1, 2, 3, 4]));
    // Counting doesn't need it, and ages do.
    shown(&mut app, Report::Pie);
    assert_eq!(rows(&mut app).len(), 3);
    shown(&mut app, Report::AverageAge);
    assert!(rows(&mut app).is_empty());
    assert!(has_text(&mut app, "Reading the history of your work items"));
}

#[gpui_kit::test]
fn group_by(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::GroupBy);
    assert!(has_label(&mut app, "KIM: 2 work items, 50% done"));
    assert!(has_label(&mut app, "1 to do, 0 in progress, 0 done"));
    assert!(has_label(&mut app, "0 to do, 1 in progress, 1 done"));
    assert!(has_label(&mut app, "Unassigned: 1 work item, 0% done"));
    let first = "AB-3, Work item 3, Story, Hoog, Done";
    assert_eq!(rows(&mut app)[0], first);
    app.click("more-report");
    assert!(!has_label(&mut app, "Copy as picture") && !has_label(&mut app, "Working days"));
    press(&mut app, "escape");
}

#[gpui_kit::test]
fn many_groups(cx: &mut TestAppContext) {
    let label = |id: u64| {
        let label = format!("l{:02}", id % 11);
        (item(id, TO_DO, json!({"labels": [label]})), Vec::new())
    };
    let mut app = open_with(cx, &(1..=1010).map(label).collect::<Vec<_>>());
    shown(&mut app, Report::GroupBy);
    change::<group_by::GroupBy>(&mut app, |options| {
        *options = serde_json::from_value(json!({"field": "labels"})).unwrap();
    });
    let note = "Only the first 1,000 of 1,010 work items are here";
    assert!(has_label(&mut app, note));
    // Eleven names, until someone opens one.
    assert!(rows(&mut app).is_empty());
    assert_eq!(labels(&mut app, "fold-").len(), 11);
    click_label(&mut app, "Open l00");
    assert!(!rows(&mut app).is_empty());

    // `print_size`: what is folded or out of view goes along.
    app.click("more-report");
    click_label(&mut app, "Copy as table");
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied.lines().count(), 1001);

    click_label(&mut app, "Close l00");
    assert!(rows(&mut app).is_empty());
}

#[gpui_kit::test]
fn time_tracking(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::TimeTracking);
    // The next version, and its sub-task has none.
    assert!(has_label(&mut app, "Version: 2.0"));
    let row = |id, status: &str, times: &str| {
        let kind = if id == 2 { "Sub-task" } else { "Story" };
        format!("AB-{id}, Work item {id}, {kind}, Hoog, {status}, {times}")
    };
    let one = row(
        1,
        "Doing",
        "Estimate: 1d, Left: 4h, Logged: 2h, Accuracy: 2h ahead",
    );
    let three = row(
        3,
        "Done",
        "Estimate: 1h, Left: 0h, Logged: 1h, Accuracy: On track",
    );
    let total = "Total, Estimate: 1d 1h, Left: 4h, Logged: 3h, Accuracy: 2h ahead";
    assert_eq!(rows(&mut app), [three, one.clone(), total.into()]);
    assert!(has_label(&mut app, "Progress: 3h logged, 4h left (43%)"));
    assert!(has_label(
        &mut app,
        "Accuracy: 2h ahead, of 1d 1h estimated"
    ));

    choose(&mut app, "sub-tasks", "All");
    app.click("only-open");
    rest(&mut app);
    let two = row(
        2,
        "To do",
        "Estimate: 2h, Left: 3h, Logged: 1h, Accuracy: 2h behind",
    );
    let sums = "Estimate: 1d 2h, Left: 7h, Logged: 3h, Accuracy: On track";
    let together = format!("Together, AB-1 and the sub-tasks above, {sums}");
    let total = format!("Total, {sums}");
    assert_eq!(rows(&mut app), [one, two, together, total]);

    choose(&mut app, "version", "No version");
    assert_eq!(rows(&mut app).len(), 3);
    choose(&mut app, "version", "1.0");
    assert!(has_text(&mut app, "No work items in this version"));
    let options = worked::<TimeTracking, _>(&mut app, |_, options, _| json!(options));
    assert_eq!(options["version"], "72");
}

#[gpui_kit::test]
fn workloads(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    shown(&mut app, Report::UserWorkload);
    // Whoever is signed in.
    assert!(has_label(&mut app, "Person: 70121:SAM"));
    let row = "Alpha, Work items: 1, Without estimate: 0, Time left: 3h";
    assert_eq!(rows(&mut app), [row]);
    choose(&mut app, "person", "KIM");
    // Resolved work isn't work any more.
    let row = "Alpha, Work items: 1, Without estimate: 0, Time left: 4h";
    assert_eq!(rows(&mut app), [row]);
    let person = worked::<UserWorkload, _>(&mut app, |_, options, _| json!(options));
    assert_eq!(person["person"], "kim");
    app.click("row-0-0");
    let jql = "assignee = kim AND resolution = Unresolved AND project = 1";
    assert_eq!(jql_here(&mut app), jql);

    shown(&mut app, Report::VersionWorkload);
    assert!(has_label(&mut app, "KIM: 1 work item, 4h left"));
    let row = "Story, Work items: 1, Without estimate: 0, Time left: 4h";
    assert_eq!(rows(&mut app), [row]);
    let options = worked::<VersionWorkload, _>(&mut app, |_, options, _| json!(options));
    assert_eq!(options["version"], Value::Null);
    // With one person, theirs is the total.
    assert!(!has_label(&mut app, "Everyone: 1 work item, 4h left"));
    choose(&mut app, "version", "No version");
    assert!(has_label(&mut app, "Everyone: 2 work items, 3h left"));
    let first = rows(&mut app)[..3].to_vec();
    let of = |name: &str, count, without, left: &str| {
        format!("{name}, Work items: {count}, Without estimate: {without}, Time left: {left}")
    };
    let all = [
        of("Story", 1, 1, "–"),
        of("Sub-task", 1, 0, "3h"),
        of("Total", 2, 1, "3h"),
    ];
    assert_eq!(first, all);

    shown(&mut app, Report::WorkloadPie);
    let left = [
        "KIM, Work items: 2, Time left: 4h, Share: 57%",
        "70121:SAM, Work items: 1, Time left: 3h, Share: 43%",
        "Unassigned, Work items: 1, Time left: 0h, Share: 0%",
    ];
    assert_eq!(rows(&mut app), left);
    assert!(has_label(
        &mut app,
        "1 work item has no time left filled in"
    ));
    choose(&mut app, "which-time", "Time logged");
    let which = worked::<WorkloadPie, _>(&mut app, |numbers, _, _| numbers.0);
    assert_eq!(which, WhichTime::Spent);
    assert!(rows(&mut app)[0].contains("Time logged: 3h"));
}

/// Every report opens, with and without work.
#[gpui_kit::test]
fn all_of_them(cx: &mut TestAppContext) {
    let mut app = open_four(cx);
    for has_work in [true, false] {
        if !has_work {
            store(&mut app, |store| {
                store.remove_work_items(&[1, 2, 3, 4]).unwrap();
            });
            news(&mut app, changed(&[1, 2, 3, 4]));
        }
        for (report, _) in BUILT.iter().filter(|it| it.0.group() == Group::WorkItems) {
            shown(&mut app, *report);
            assert!(has_label(&mut app, report.name()), "{report:?}");
            assert_eq!(rows(&mut app).is_empty(), !has_work, "{report:?}");
        }
        if !has_work {
            return;
        }
        shown(&mut app, Report::Pie);
        app.click("more-report");
        click_label(&mut app, "Copy as picture");
        let copied = app.cx.read_from_clipboard().unwrap();
        assert!(matches!(copied.entries()[0], ClipboardEntry::Image(_)));
    }
}
