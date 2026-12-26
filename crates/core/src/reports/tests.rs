use serde_json::{Value, json};

use super::*;
use crate::{
    board::{Answer, Answers, Backlog, BoardKind, Column, LimitCounts},
    model::{RefKind, Reference, WorkItem},
    store::{DbKey, Store},
};

fn now() -> DateTime<Utc> {
    "2026-12-24T12:00:00Z".parse().unwrap()
}

fn settings(filter: Option<&str>, estimate: Option<&str>) -> BoardSettings {
    BoardSettings {
        id: "3".into(),
        kind: BoardKind::Scrum,
        filter: filter.map(String::from),
        filter_id: None,
        sub_filter: None,
        columns: vec![Column {
            name: "To Do".into(),
            statuses: vec!["1".into()],
            min: None,
            max: None,
        }],
        limits: LimitCounts::None,
        custom_filters: vec![],
        sprints: vec![],
        backlog: Backlog::None,
        rank_field: String::new(),
        estimate: estimate.map(String::from),
    }
}

/// Work items in status 1, 2 and so on, with these fields.
fn site(items: &[Value]) -> (Index, Names, Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
    let field = |id: &str, name: &str| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "clauseNames": [name]}),
    };
    let typed = |id: &str, name: &str, kind: &str, english: &str| {
        let mut field = field(id, name);
        field.json["schema"] = json!({"type": "number", "custom": format!("com.x:{kind}")});
        field.json["untranslatedName"] = json!(english);
        field
    };
    let fields = [
        typed("customfield_1", "Points", "float", "Story Points"),
        typed(
            "customfield_2",
            "Team points",
            "jsw-story-points",
            "Story point estimate",
        ),
        typed("customfield_3", "Number", "float", "Number"),
        field("timeoriginalestimate", "Original estimate"),
        field("timeestimate", "Time left"),
        field("labels", "labels"),
    ];
    store.replace_references(RefKind::Field, &fields).unwrap();
    let items = items.iter().zip(1..).map(|(fields, id)| {
        let mut fields = fields.clone();
        fields["status"] = json!({"id": id.to_string(), "name": "x"});
        WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated: now(),
            fields,
        }
    });
    store.save_work_items(&items.collect::<Vec<_>>()).unwrap();
    let index = Index::load(&store).unwrap();
    let names = Names::load(&store, "me").unwrap();
    (index, names, store, dir)
}

#[test]
fn the_boards_own_measure_first() {
    let look = |items: &[Value], estimate: Option<&str>| -> Vec<(Measure, String)> {
        let (index, names, ..) = site(items);
        measures(&settings(None, estimate), &index, &names)
    };
    let items = (Measure::Items, "Work items".to_string());
    let points = (Measure::Number("customfield_1".into()), "Points".into());
    let original = (Measure::OriginalTime, "Original estimate".into());
    let left = (Measure::TimeLeft, "Time left".into());
    assert_eq!(look(&[], None), std::slice::from_ref(&items));
    assert_eq!(
        look(&[], Some("customfield_1")),
        [points.clone(), items.clone()]
    );
    let timed = json!({"timeoriginalestimate": 60, "timeestimate": 30});
    let all = look(std::slice::from_ref(&timed), Some("customfield_1"));
    assert_eq!(all, [points, items.clone(), original.clone(), left.clone()]);
    let all = look(&[timed], Some("timeoriginalestimate"));
    assert_eq!(all, [original.clone(), items.clone(), left.clone()]);
    // The board estimates in time, and someone also fills in story points.
    let both = json!({"timeoriginalestimate": 60, "customfield_1": 3, "customfield_2": 5});
    let team = (
        Measure::Number("customfield_2".into()),
        "Team points".into(),
    );
    let all = look(&[both], Some("timeoriginalestimate"));
    let points = (Measure::Number("customfield_1".into()), "Points".into());
    assert_eq!(all, [original, items, team, points]);
}

#[test]
fn items_outside_the_columns_too() {
    let label = |label: &str| json!({"labels": [label]});
    let (index, names, store, _dir) = site(&[label("a"), label("b"), label("a")]);
    let look = |filter: Option<&str>, answers: &Answers| {
        items_of(&settings(filter, None), &index, &names, answers, now())
    };
    let none = Answers::default();
    // The third isn't in a column.
    assert_eq!(look(Some("labels = a"), &none).unwrap(), [3, 1]);
    // Jirst can't answer this one.
    let hard = Some("labels in membersOf(x)");
    assert!(look(hard, &none).is_err());
    let (ids, at) = (vec![9, 2], now());
    let answers: Answers = [(String::new(), Answer::Ids { ids, at })]
        .into_iter()
        .collect();
    assert_eq!(look(hard, &answers).unwrap(), [2, 9]);
    assert_eq!(look(None, &answers).unwrap(), [2, 9]);

    let settings = settings(None, None);
    let items = [2, 9];
    let about = About {
        settings: &settings,
        items: &items,
        past: &Past::load(&store, &index, &items).unwrap(),
        index: &index,
        names: &names,
        days: &Days {
            zone: Tz::UTC,
            off: vec![Weekday::Sat, Weekday::Sun],
        },
        now: now(),
    };
    let missing = Missing {
        history: 1,
        not_copied: 1,
    };
    assert_eq!(Missing::of(&about, &[Logged::Status]), missing);
}

#[test]
#[ignore = "run in release"]
fn reports_in_time() {
    use super::over_time::{InStatus, Period};
    let made = made::Made::large();
    let (about, look, items) = (made.about(), made.lookup(), &*made.items);
    let year = || Window::Year.range(&about);
    let statuses = ["1", "3", "4", "2"].map(String::from);
    let time = |name: &str, act: &dyn Fn()| {
        let took = crate::rows::tests::best_of_ten(act);
        println!("{name}: {took:?}");
        (took, name.to_string())
    };
    let (day, days) = (Period::Day, 300);
    let dots = control::control(&about, &[1], year()).dots;
    // About 800 by 400 pixels.
    let close = |a: &control::Dot, b: &control::Dot| {
        let x = (a.at - b.at).num_minutes() as f64 / 525_600. * 800.;
        x.hypot((a.days - b.days) * 10.) < 6.
    };
    let day_of = |week: i64| {
        let at = made::at("06-01T09") + chrono::TimeDelta::weeks(week);
        at.format("%m-%dT%H:%M").to_string()
    };
    let sprints: Vec<_> = (1..=12)
        .map(|id| {
            let (start, end) = (day_of(id - 1), day_of(id));
            made::a_sprint(id as u64, &start, &end, Some(&end))
        })
        .collect();
    let points = Measure::Number(made::POINTS.into());
    let (epic, version) = (epic::Whole::Epic(1), epic::Whole::Version("72".into()));
    let all = [
        time("sprint", &|| {
            let report = sprint::sprint(&about, &sprints[5], &points);
            assert!(report.steps.len() > 500);
        }),
        time("sprint by time", &|| {
            drop(sprint::sprint(&about, &sprints[5], &Measure::TimeLeft))
        }),
        time("velocity", &|| {
            drop(velocity::velocity(&about, &sprints, &points))
        }),
        time("epic", &|| {
            assert!(!epic::whole(&about, &epic, &points).days.is_empty())
        }),
        time("version", &|| {
            assert!(!epic::whole(&about, &version, &points).days.is_empty())
        }),
        time("epic burndown", &|| {
            let found = forecast::burndown(&about, &epic, &sprints, &points);
            assert!(found.bars.len() > 5);
        }),
        time("release burndown", &|| {
            drop(forecast::burndown(&about, &version, &sprints, &points))
        }),
        time("commitment", &|| {
            drop(insights::commitment(&about, &sprints[5], &sprints, &points))
        }),
        time("work types", &|| drop(insights::work_types(&about, items))),
        time("progress", &|| {
            assert!(insights::progress(&about, items, &points)[2] > 0.)
        }),
        time("attention", &|| drop(insights::attention(&about, items))),
        time("time in status", &|| {
            drop(insights::time_in_status(&about, items))
        }),
        time("epics", &|| drop(insights::epics(&about, items, &points))),
        time("flow", &|| drop(flow::flow(&about, &[0, 1, 2], year()))),
        time("control", &|| drop(control::control(&about, &[1], year()))),
        time("cluster", &|| drop(control::cluster(&dots, close))),
        time("cycle", &|| {
            drop(cycle::cycle(&about, made.days.day(made.now)))
        }),
        time("by_field", &|| {
            drop(count::by_field(items, "labels", &look))
        }),
        time("by_two", &|| {
            drop(count::by_two(items, "labels", "assignee", &look))
        }),
        time("tracking", &|| {
            drop(time::tracking(
                items,
                &look,
                time::SubTasks::All,
                true,
                time::Order::MostLeft,
            ))
        }),
        time("workload", &|| {
            drop(time::workload(items, &look, "assignee", true))
        }),
        time("created", &|| {
            drop(over_time::created_resolved(items, &look, day, days, true))
        }),
        time("age", &|| {
            drop(over_time::average_age(items, &look, day, days))
        }),
        time("recent", &|| {
            drop(over_time::recently_created(items, &look, day, days))
        }),
        time("since", &|| {
            drop(over_time::time_since(
                items, "created", &look, day, days, true,
            ))
        }),
        time("refine", &|| {
            let (index, names, now) = (&made.index, &made.names, made.now);
            let found = refine(
                items,
                &["labels = \"label 1\""],
                (&["type = Story"], &[String::new()]),
                index,
                names,
                &Answers::default(),
                now,
            );
            assert!(!found.items.is_empty());
        }),
        time("different labels", &|| {
            assert_eq!(count::by_field(items, made::TAGS, &look).len(), 3_000)
        }),
        time("resolution", &|| {
            drop(over_time::resolution_time(items, &look, day, days))
        }),
        time("status", &|| {
            drop(over_time::in_status(
                items,
                &look,
                day,
                days,
                InStatus::Time,
                &statuses,
            ))
        }),
    ];
    let slowest = all.iter().max().unwrap();
    assert!(slowest.0.as_millis() < 50, "{slowest:?}");
}
