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
    let fields = [
        field("customfield_1", "Points"),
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
    assert_eq!(all, [original, items, left]);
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
