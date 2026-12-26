mod sync;

use chrono::Duration;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{fetch, *};
use crate::{
    edits::{Change, NewItem, StatusRef, new_id, new_key},
    facts::{Index, time},
    model::WorkItem,
    store::DbKey,
};

const SPRINT: &str = "customfield_10020";
const POINTS: &str = "customfield_10041";
const OTHER: &str = "customfield_10052";
const NOW: &str = "2026-12-25T12:00:00Z";

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn points() -> Logged {
    Logged::Estimate(POINTS.into())
}

/// The fields and work types of the test site.
pub(crate) fn add_lists(store: &mut Store) {
    let float = "com.atlassian.jira.plugin.system.customfieldtypes:float";
    let checks = "com.atlassian.jira.plugin.system.customfieldtypes:multicheckboxes";
    let field = |id: &str, name: &str, english: &str, custom: &str| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "untranslatedName": english,
            "schema": {"custom": custom}}),
    };
    let fields = [
        field(OTHER, "Budget", "Budget", float),
        field(POINTS, "Punten", "Story Points", float),
        field(
            "customfield_10016",
            "x",
            "x",
            "com.pyxis.greenhopper.jira:jsw-story-points",
        ),
        field(
            SPRINT,
            "Sprint",
            "Sprint",
            "com.pyxis.greenhopper.jira:gh-sprint",
        ),
        field("customfield_9", "Checks", "Checks", checks),
        field("customfield_10021", "Vlag", "Flagged", checks),
    ];
    store.replace_references(RefKind::Field, &fields).unwrap();
    let kind = |id: &str, subtask: bool| Reference {
        kind: RefKind::WorkType,
        id: id.into(),
        name: "x".into(),
        json: json!({"id": id, "subtask": subtask}),
    };
    let kinds = [kind("10007", false), kind("10009", true)];
    store.replace_references(RefKind::WorkType, &kinds).unwrap();
}

pub(crate) struct Site {
    pub store: Store,
    _dir: TempDir,
}

/// Work item `AB-<id>`, made on 1 December and updated on the 20th.
fn item(id: u64, fields: Value) -> WorkItem {
    let mut all = json!({
        "summary": "x", "status": {"id": "1", "name": "x"},
        "issuetype": {"id": "10007", "name": "x"}, "project": {"id": "1", "key": "AB"},
        "created": "2026-12-01T12:00:00.000+0000", "updated": "2026-12-20T12:00:00.000+0000",
    });
    for (field, value) in fields.as_object().unwrap() {
        all[field] = value.clone();
    }
    WorkItem {
        id,
        key: format!("AB-{id}"),
        space_key: "AB".into(),
        updated: time(all["updated"].as_str().unwrap()).unwrap(),
        fields: all,
    }
}

fn parent(id: u64) -> Value {
    json!({"id": id.to_string(), "key": format!("AB-{id}")})
}

fn sprint_now(id: u64) -> Value {
    json!({"id": id, "name": "x", "state": "active", "boardId": 3})
}

fn entry(id: u64, day: &str, field: Logged, from: &str, to: &str) -> Entry {
    let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
    Entry {
        id,
        at: at(day),
        by: None,
        field,
        from: filled(from),
        to: filled(to),
    }
}

/// Noon on a day in December.
fn day(day: u32) -> DateTime<Utc> {
    at(&format!("2026-12-{day:02}T12:00:00Z"))
}

impl Site {
    fn new(items: &[WorkItem]) -> Site {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        add_lists(&mut store);
        store.save_work_items(items).unwrap();
        Site { store, _dir: dir }
    }

    fn first(&self) -> Vec<String> {
        Fields::load(&self.store).unwrap().first()
    }

    /// Saves the first set for the version that is here.
    fn log(&mut self, item: u64, entries: Vec<Entry>) {
        self.log_of(item, entries, &self.first());
    }

    fn log_of(&mut self, item: u64, entries: Vec<Entry>, fields: &[String]) {
        let updated = self.store.updated(&[item]).unwrap()[0].1;
        let all = [(item, updated, entries)];
        self.store.save_log(&all, fields).unwrap();
    }

    fn past(&self, items: &[u64]) -> Past {
        let index = Index::load(&self.store).unwrap();
        Past::load(&self.store, &index, items).unwrap()
    }

    fn entries(&self, item: u64) -> Vec<Entry> {
        self.store.history_of(&[item]).unwrap().remove(0).1
    }

    fn missing(&self) -> Vec<u64> {
        self.store.history_missing(&self.first(), 100).unwrap()
    }
}

/// BRPA-1 to BRPA-8 of the test site, with sprint 21.
pub(crate) fn brpa() -> Site {
    let json: Value = serde_json::from_str(include_str!("brpa.json")).unwrap();
    let items = json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|raw| WorkItem {
            id: raw["id"].as_str().unwrap().parse().unwrap(),
            key: raw["key"].as_str().unwrap().into(),
            space_key: "BRPA".into(),
            updated: time(raw["fields"]["updated"].as_str().unwrap()).unwrap(),
            fields: raw["fields"].clone(),
        });
    let mut s = Site::new(&items.collect::<Vec<_>>());
    let fields = Fields::load(&s.store).unwrap();
    let mut all = fetch::read(&json["changes"], &fields);
    for id in 10239..=10246 {
        s.log(id, all.remove(&id).unwrap());
    }
    s
}

#[test]
fn goes_back_from_now() {
    let s = brpa();
    let ids: Vec<u64> = (10239..=10246).collect();
    let past = s.past(&ids);
    assert_eq!(
        past.incomplete(&[Logged::Status, Logged::Sprint, points()]),
        0
    );
    // Per moment what BRPA-2 to BRPA-8 were: status, points and sprints. BRPA-6 and BRPA-7 are
    // work types without points, so Jira hides what they had.
    let moments = [
        ("21:38:55.000", "- - - - - - -"),
        ("21:39:00.000", "T T T T T T -"),
        ("21:39:02.200", "T3 T T T T T T"),
        ("21:39:04.500", "T3 T5 T2 T T T T"),
        ("21:39:06.000", "T3 T5 T2 T T D T"),
        ("21:39:07.000", "T3s T5s T2s Ts T D Ts"),
        ("21:39:11.000", "D3s T5s T2s Ts T D Ts"),
        ("21:39:12.000", "D3s T8s T2s Ts T D Ts"),
        ("21:39:14.000", "D3s T8s T2 Ds Ts D Ts"),
        ("21:39:18.144", "D3s T8n T2 Ps Ts D Ds"),
        ("22:00:00.000", "D3s T8n T2 Psn Ts D Ds"),
    ];
    for (time, expected) in moments {
        let at = at(&format!("2026-12-24T{time}Z"));
        let all = (10240..=10246).map(|id| {
            let mut text = match past.status(id, at) {
                None => "-".to_string(),
                Some("10006") => "T".into(),
                Some("3") => "P".into(),
                Some("10004") => "D".into(),
                Some(other) => other.into(),
            };
            if let Some(points) = past.number(id, &points(), at) {
                text += &points.to_string();
            }
            for (sprint, letter) in [("21", "s"), ("22", "n")] {
                if past.has(id, &Logged::Sprint, sprint, at) {
                    text += letter;
                }
            }
            text
        });
        assert_eq!(all.collect::<Vec<_>>().join(" "), expected, "{time}");
    }
    let who = past.changes(10240).next().unwrap().by.as_ref().unwrap();
    assert_eq!((&*who.id, &*who.name), ("sam", "Sam Sample"));
    let time = past.number(10245, &Logged::OriginalTime, at(NOW));
    assert_eq!(time, Some(5400.));
    // The epic of the test site: BRPA-3 left it, and BRPA-4 came later.
    let children = |time: &str| -> Vec<u64> {
        let at = at(&format!("2026-12-24T{time}Z"));
        let is_child = |id: &u64| past.has(10239, &Logged::Child, &id.to_string(), at);
        ids.iter().copied().filter(is_child).collect()
    };
    assert_eq!(children("21:39:00.000"), [10240, 10241, 10244]);
    assert_eq!(children("22:00:00.000"), [10240, 10242, 10244]);
}

#[test]
fn value_without_an_entry() {
    let fields =
        json!({POINTS: 5.0, SPRINT: [sprint_now(7)], "fixVersions": [{"id": "3", "name": "x"}]});
    let mut s = Site::new(&[item(1, fields)]);
    s.log(1, vec![]);
    let past = s.past(&[1]);
    for (time, is_there) in [(day(1) - Duration::seconds(1), false), (day(1), true)] {
        assert_eq!(past.status(1, time).is_some(), is_there);
        assert_eq!(past.number(1, &points(), time).is_some(), is_there);
        assert_eq!(past.has(1, &Logged::Sprint, "7", time), is_there);
        assert_eq!(past.has(1, &Logged::FixVersions, "3", time), is_there);
    }
    assert_eq!(past.created(1), Some(day(1)));
    assert_eq!((past.created(2), past.status(2, day(5))), (None, None));
}

#[test]
fn sub_task_follows_its_parent() {
    let subtask = json!({"issuetype": {"id": "10009", "name": "x"}, "parent": parent(1),
        "created": "2026-12-03T12:00:00.000+0000"});
    let mut s = Site::new(&[item(1, json!({SPRINT: [sprint_now(8)]})), item(2, subtask)]);
    let moves = vec![
        entry(1, "2026-12-05T12:00:00Z", Logged::Sprint, "", "7"),
        entry(2, "2026-12-08T12:00:00Z", Logged::Sprint, "7", "7, 8"),
        entry(3, "2026-12-09T12:00:00Z", Logged::Sprint, "7, 8", "8"),
    ];
    s.log(1, moves);
    s.log(2, vec![]);
    // Also when nobody asked for the parent.
    let past = s.past(&[2]);
    let sprints = |time| ["7", "8"].map(|id| past.has(2, &Logged::Sprint, id, time));
    assert_eq!(sprints(day(4)), [false, false]);
    assert_eq!(sprints(day(6)), [true, false]);
    assert_eq!(sprints(day(8)), [true, true]);
    assert_eq!(sprints(day(10)), [false, true]);
    assert!(!past.has(2, &Logged::Sprint, "7", day(2)));
}

#[test]
fn children_from_the_parent() {
    let child = |id, created: &str| {
        let created = format!("2026-12-{created}T12:00:00.000+0000");
        item(id, json!({"parent": parent(1), "created": created}))
    };
    let items = [
        item(1, json!({})),
        child(2, "02"),
        child(3, "05"),
        item(4, json!({})),
    ];
    let mut s = Site::new(&items);
    s.log(
        1,
        vec![
            entry(1, "2026-12-04T12:00:00Z", Logged::Child, "", "2"),
            entry(2, "2026-12-06T12:00:00Z", Logged::Child, "4", ""),
        ],
    );
    let past = s.past(&[1]);
    let children = |time| ["2", "3", "4"].map(|id| past.has(1, &Logged::Child, id, time));
    assert_eq!(children(day(3)), [false, false, true]);
    assert_eq!(children(day(4)), [true, false, true]);
    assert_eq!(children(day(5)), [true, true, true]);
    assert_eq!(children(day(6)), [true, true, false]);
}

#[test]
fn parent_is_asked_again() {
    let above = |id: u64, fields: Value| item(id, fields);
    let mut s = Site::new(&[
        above(1, json!({})),
        above(2, json!({})),
        above(3, json!({})),
    ]);
    for id in 1..=3 {
        s.log(id, vec![]);
    }
    let save = |s: &mut Site, id, fields: Value| {
        let mut item = item(id, fields);
        item.updated += Duration::minutes(1);
        s.store.save_work_items(&[item]).unwrap();
        let mut missing = s.missing();
        missing.retain(|other| *other != id);
        missing.sort();
        missing
    };
    assert_eq!(save(&mut s, 9, json!({"parent": parent(1)})), [1]);
    s.log(1, vec![]);
    assert_eq!(save(&mut s, 9, json!({"parent": parent(2)})), [1, 2]);
    // What is known stays until the new history is here.
    assert!(s.store.status_history(1).unwrap().is_some());
    s.log(1, vec![]);
    s.log(2, vec![]);
    assert_eq!(
        save(&mut s, 9, json!({"parent": parent(2)})),
        Vec::<u64>::new()
    );
    assert_eq!(save(&mut s, 9, json!({})), [2]);
}

#[test]
fn version_swapped() {
    let mut s = Site::new(&[item(1, json!({"fixVersions": [{"id": "6", "name": "x"}]}))]);
    s.log(
        1,
        vec![
            entry(4, "2026-12-05T12:00:00Z", Logged::FixVersions, "5", ""),
            entry(4, "2026-12-05T12:00:00Z", Logged::FixVersions, "", "6"),
        ],
    );
    assert_eq!(s.entries(1).len(), 2);
    let past = s.past(&[1]);
    let versions = |time| ["5", "6"].map(|id| past.has(1, &Logged::FixVersions, id, time));
    assert_eq!(versions(day(4)), [true, false]);
    assert_eq!(versions(day(5)), [false, true]);
    assert_eq!(past.changes(1).count(), 2);
}

#[test]
fn sets_side_by_side() {
    let mut s = Site::new(&[item(1, json!({}))]);
    let second = Fields::load(&s.store).unwrap().second();
    assert_eq!((s.first().len(), second.len()), (10, 10));
    let status = || entry(4, "2026-12-05T12:00:00Z", Logged::Status, "2", "1");
    let assignee = entry(4, "2026-12-05T12:00:00Z", Logged::Assignee, "", "kim");
    s.log(1, vec![status()]);
    assert_eq!(s.store.history_missing(&second, 9).unwrap(), [1]);
    s.log_of(1, vec![assignee], &second);
    assert_eq!(s.entries(1).len(), 2);
    let both = [s.first(), second.clone()].concat();
    assert_eq!(
        s.store.history_missing(&both, 9).unwrap(),
        Vec::<u64>::new()
    );

    let mut newer = item(1, json!({}));
    newer.updated += Duration::minutes(1);
    s.store.save_work_items(&[newer]).unwrap();
    assert_eq!(s.missing(), [1]);
    // An old one is still a history.
    let past = s.past(&[1]);
    assert!(past.incomplete(&[Logged::Status]) == 1 && past.has_history());
    s.log(1, vec![status()]);
    assert_eq!(s.missing(), Vec::<u64>::new());
    assert_eq!(s.store.history_missing(&second, 9).unwrap(), [1]);
    assert_eq!(s.entries(1).len(), 2);
    assert_eq!(s.past(&[1]).incomplete(&[Logged::Status]), 0);
    assert_eq!(s.past(&[1]).incomplete(&[Logged::Assignee]), 1);
}

#[test]
fn another_estimate_field() {
    let mut s = Site::new(&[item(1, json!({OTHER: 8.0}))]);
    let other = Logged::Estimate(OTHER.into());
    s.log(1, vec![]);
    let past = s.past(&[1]);
    assert_eq!(past.incomplete(&[Logged::Status, points()]), 0);
    assert_eq!(past.incomplete(&[Logged::Status, other.clone()]), 1);
    assert_eq!(past.number(1, &other, day(19)), None);
    assert_eq!(past.number(1, &other, day(20)), Some(8.));
    let change = entry(3, "2026-12-05T12:00:00Z", other.clone(), "2", "8");
    s.log_of(1, vec![change], &[OTHER.into()]);
    let past = s.past(&[1]);
    assert_eq!(past.incomplete(&[Logged::Status, other.clone()]), 0);
    assert_eq!(past.number(1, &other, day(4)), Some(2.));
    assert_eq!(past.number(1, &other, day(5)), Some(8.));
    // Without any history nobody knows what it was.
    let s = Site::new(&[item(1, json!({POINTS: 3}))]);
    let past = s.past(&[1]);
    assert_eq!((past.status(1, day(5)), past.incomplete(&[])), (None, 1));
    assert!(!past.has_history());
    assert_eq!(past.status(1, day(21)), Some("1"));
}

/// Jira's reports leave out what a work item doesn't show.
#[test]
fn hidden_estimate() {
    let set = |id, day: &str, from, to| entry(id, day, points(), from, to);
    let mut s = Site::new(&[item(1, json!({})), item(2, json!({}))]);
    s.log(1, vec![set(1, "2026-12-05T12:00:00Z", "", "1")]);
    // This one was cleared, so it had it for a while.
    let cleared = set(3, "2026-12-07T12:00:00Z", "1", "");
    s.log(2, vec![set(2, "2026-12-05T12:00:00Z", "", "1"), cleared]);
    let past = s.past(&[1, 2]);
    let all = |id| [4, 6, 8].map(|it| past.number(id, &points(), day(it)));
    assert_eq!(all(1), [None; 3]);
    assert_eq!(all(2), [None, Some(1.), None]);
}

#[test]
fn numbers_with_a_point() {
    let s = Site::new(&[]);
    let change = |id: u64, from: Value, to: Value| {
        json!({"id": id.to_string(), "created": day(id as u32).timestamp_millis(), "items":
            [{"field": "Punten", "fieldId": POINTS, "fromString": from, "toString": to}]})
    };
    let changes = [
        change(5, json!(null), json!("2.5")),
        change(6, json!("2.5"), json!("")),
        change(7, json!(""), json!("0")),
    ];
    let answer = json!({"issueChangeLogs": [{"issueId": "1", "changeHistories": changes}]});
    let entries = fetch::read(&answer, &Fields::load(&s.store).unwrap());
    let mut s = Site::new(&[item(1, json!({POINTS: 0}))]);
    s.log(1, entries[&1].clone());
    let past = s.past(&[1]);
    let points = [4, 5, 6, 7].map(|it| past.number(1, &points(), day(it)));
    assert_eq!(points, [None, Some(2.5), None, Some(0.)]);
}

#[test]
fn the_log_and_now_disagree() {
    let now = json!({"status": {"id": "3", "name": "x"}, SPRINT: [sprint_now(8)],
        "fixVersions": [{"id": "6", "name": "x"}]});
    let mut s = Site::new(&[item(1, now)]);
    let time = "2026-12-05T12:00:00Z";
    s.log(
        1,
        vec![
            entry(1, time, Logged::Status, "1", "2"),
            entry(1, time, Logged::Sprint, "", "7"),
            entry(1, time, Logged::FixVersions, "", "5"),
            entry(2, time, Logged::FixVersions, "6", ""),
        ],
    );
    let past = s.past(&[1]);
    let all = |time| {
        let sprints = ["7", "8"].map(|id| past.has(1, &Logged::Sprint, id, time));
        let versions = ["5", "6"].map(|id| past.has(1, &Logged::FixVersions, id, time));
        (past.status(1, time).unwrap(), sprints, versions)
    };
    assert_eq!(all(day(4)), ("1", [false, false], [false, true]));
    assert_eq!(all(day(19)), ("2", [true, false], [true, false]));
    assert_eq!(all(day(20)), ("3", [false, true], [false, true]));
}

#[test]
fn an_old_log_says_nothing_about_now() {
    let mut s = Site::new(&[item(1, json!({})), item(2, json!({}))]);
    let was = entry(1, "2026-12-05T12:00:00Z", Logged::FixVersions, "", "5");
    s.log(1, vec![was]);
    s.log(2, vec![]);
    // The first change of these fields, and its history isn't here yet.
    let version = |id: &str| json!({"id": id, "name": "x"});
    let now = json!({"status": version("2"), POINTS: 8, SPRINT: [sprint_now(7)],
        "fixVersions": [version("5"), version("6")], "updated": "2026-12-22T12:00:00.000+0000"});
    let child = json!({"parent": parent(2), "updated": "2026-12-22T12:00:00.000+0000"});
    s.store
        .save_work_items(&[item(1, now), item(3, child)])
        .unwrap();
    let past = s.past(&[1, 2]);
    assert_eq!(past.incomplete(&[Logged::Status]), 2);
    let all = |time| {
        let has = |field, id| past.has(1, &field, id, time);
        let versions = ["5", "6"].map(|id| has(Logged::FixVersions, id));
        let status = past.status(1, time);
        let sprint = has(Logged::Sprint, "7");
        let is_child = past.has(2, &Logged::Child, "3", time);
        (
            status,
            past.number(1, &points(), time),
            sprint,
            versions,
            is_child,
        )
    };
    assert_eq!(all(day(21)), (None, None, false, [true, false], false));
    let after = (Some("2"), Some(8.), true, [true, true], true);
    assert_eq!(all(day(22)), after);
}

#[test]
fn edit_from_before_the_last_change() {
    let mut s = Site::new(&[item(1, json!({"status": {"id": "3", "name": "x"}}))]);
    let time = "2026-12-18T12:00:00Z";
    s.log(1, vec![entry(1, time, Logged::Status, "1", "3")]);
    s.store.add_edit(1, go("3", "2"), day(16)).unwrap();
    let past = s.past(&[1]);
    let status = [17, 18, 24].map(|it| past.status(1, day(it)).unwrap());
    assert_eq!(status, ["1", "2", "2"]);
}

fn status(id: &str) -> StatusRef {
    StatusRef::of(&json!({"id": id, "name": "x"})).unwrap()
}

fn go(from: &str, to: &str) -> Change {
    Change::Status {
        from: status(from),
        to: status(to),
        transition: "1".into(),
        form: None,
    }
}

fn set(field: &str, from: Value, to: Value) -> Change {
    Change::Field {
        field: field.into(),
        name: field.into(),
        from,
        to,
    }
}

#[test]
fn edits_count() {
    let mut closed = sprint_now(6);
    closed["state"] = json!("closed");
    let mut s = Site::new(&[item(
        1,
        json!({POINTS: 3.0, SPRINT: [closed, sprint_now(7)]}),
    )]);
    s.log(1, vec![]);
    let estimate = Change::Estimate {
        board: "3".into(),
        field: POINTS.into(),
        from: Some(3.),
        to: Some(5.),
    };
    let move_on = set(SPRINT, sprint_now(7), sprint_now(8));
    for change in [go("1", "2"), estimate, move_on] {
        s.store.add_edit(1, change, day(22)).unwrap();
    }
    let look = |s: &Site| {
        let past = s.past(&[1]);
        [21, 22].map(|it| {
            let sprints = ["6", "7", "8"].map(|id| past.has(1, &Logged::Sprint, id, day(it)));
            let status = past.status(1, day(it)).map(String::from);
            (status, past.number(1, &points(), day(it)), sprints)
        })
    };
    let before = (Some("1".into()), Some(3.), [true, true, false]);
    let after = (Some("2".into()), Some(5.), [true, false, true]);
    assert_eq!(look(&s), [before.clone(), after]);
    // Jira refuses them.
    let refused = r#"UPDATE edit SET state = '{"Refused":{"reason":"No"}}'"#;
    s.store.db.execute(refused, []).unwrap();
    let raw = s.store.work_item_in_jira(1).unwrap().unwrap();
    s.store.save_work_items(&[raw]).unwrap();
    assert_eq!(look(&s), [before.clone(), before]);
}

#[test]
fn new_work_item() {
    let mut s = Site::new(&[item(1, json!({}))]);
    s.log(1, vec![]);
    let id = new_id();
    let fields = json!({"summary": "New", POINTS: 2.0, "parent": parent(1)});
    let new = NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB"}),
        work_type: json!({"id": "10007", "name": "Story"}),
        fields: fields.as_object().unwrap().clone(),
        status: status("1"),
        chosen: false,
    };
    s.store.add_edit(id, Change::Create(new), day(22)).unwrap();
    s.store.add_edit(id, go("1", "2"), day(23)).unwrap();
    assert!(s.store.work_item(&new_key(id)).unwrap().is_some());
    let past = s.past(&[1, id]);
    let statuses = [21, 22, 23].map(|it| past.status(id, day(it)));
    assert_eq!(statuses, [None, Some("1"), Some("2")]);
    assert_eq!(past.number(id, &points(), day(22)), Some(2.));
    let is_child = |it| past.has(1, &Logged::Child, &id.to_string(), day(it));
    assert!(!is_child(21) && is_child(22));
    assert_eq!(past.incomplete(&[Logged::Status]), 0);
    assert!(!s.missing().contains(&id));
    assert_eq!(s.store.history_state().unwrap().all, 1);
}

#[test]
fn removed_with_the_work_item() {
    let mut s = Site::new(&[item(1, json!({})), item(2, json!({}))]);
    for id in [1, 2] {
        s.log(id, vec![entry(1, NOW, Logged::Status, "2", "1")]);
    }
    s.store
        .db
        .execute("INSERT INTO log_wanted VALUES (1), (2)", [])
        .unwrap();
    s.store.remove_work_items(&[1]).unwrap();
    // Another one takes over the key of the second.
    let mut other = item(3, json!({}));
    other.key = "AB-2".into();
    s.store.save_work_items(&[other]).unwrap();
    // A request that was on its way when it went.
    s.store
        .save_log(&[(1, day(20), vec![])], &s.first())
        .unwrap();
    for table in ["log", "log_state", "log_wanted"] {
        let sql = format!("SELECT count(*) FROM {table}");
        let count: i64 = s.store.db.query_row(&sql, [], |row| row.get(0)).unwrap();
        assert_eq!(count, 0, "{table}");
    }
}

#[test]
fn same_moment() {
    let mut s = Site::new(&[item(1, json!({"status": {"id": "4", "name": "x"}}))]);
    let time = "2026-12-05T12:00:00Z";
    s.log(
        1,
        vec![
            entry(10, time, Logged::Status, "3", "4"),
            entry(9, time, Logged::Status, "2", "3"),
            entry(8, time, Logged::Status, "1", "2"),
        ],
    );
    let ids: Vec<u64> = s.entries(1).iter().map(|it| it.id).collect();
    assert_eq!(ids, [8, 9, 10]);
    let past = s.past(&[1]);
    assert_eq!(
        (past.status(1, day(4)), past.status(1, day(5))),
        (Some("1"), Some("4"))
    );
    assert_eq!(past.changes(1).count(), 3);
}

#[test]
fn jira_content_never_in_debug() {
    let entry = entry(1, NOW, Logged::Summary, "Made-up before", "Made-up after");
    assert!(!format!("{entry:?}").contains("Made-up"));
}

/// Run with `--release -- --ignored`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn past_in_time() {
    let items: Vec<WorkItem> = (1..=10_000)
        .map(|id| item(id, json!({POINTS: 3, SPRINT: [sprint_now(id % 9)]})))
        .collect();
    let mut s = Site::new(&items);
    let fields = s.first();
    let all = items.iter().map(|item| {
        let entries = (1..=10u64).map(|n| {
            let field = [Logged::Status, Logged::Sprint, points()][n as usize % 3].clone();
            let mut entry = entry(item.id * 100 + n, NOW, field, "1", "2");
            entry.at = day(1 + n as u32);
            entry.by = Some(Arc::new(Person {
                id: format!("70121:d1076f6b-9d28-4edc-845f-{}", n % 5),
                name: "Kim".into(),
                email: None,
            }));
            entry
        });
        (item.id, item.updated, entries.collect())
    });
    let all: Vec<Fetched> = all.collect();
    let time = std::time::Instant::now();
    s.store.save_log(&all, &fields).unwrap();
    println!("saved 100,000 changes in {:?}", time.elapsed());
    let time = std::time::Instant::now();
    let index = Index::load(&s.store).unwrap();
    println!("read the index in {:?}", time.elapsed());
    let time = std::time::Instant::now();
    s.store.all_status_histories().unwrap();
    println!("of which status changes {:?}", time.elapsed());
    let time = std::time::Instant::now();
    assert!(s.missing().is_empty());
    println!("looked for what is missing in {:?}", time.elapsed());
    let ids: Vec<u64> = (1..=10_000).collect();
    // The best of five, because other work on the computer only makes it slower.
    let took = (0..5).map(|_| {
        let time = std::time::Instant::now();
        let past = Past::load(&s.store, &index, &ids).unwrap();
        let took = time.elapsed();
        assert_eq!(past.incomplete(&[Logged::Status]), 0);
        took
    });
    let took = took.min().unwrap();
    println!("Past in {took:?}");
    assert!(took.as_millis() < 100, "{took:?}");
}
