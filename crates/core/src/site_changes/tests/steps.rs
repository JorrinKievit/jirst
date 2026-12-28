//! Changes that wait for edits, and those that go on later.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use super::*;
use crate::{
    edits::{Change, NewItem, StatusRef, is_new, new_id},
    fake_jira::SPRINT,
};

const TO_DO: &str = "1";
const DOING: &str = "2";
/// In the last column, but not in the category Done.
const READY: &str = "3";
/// In the category Done, but in the middle column.
const TESTED: &str = "4";
const CLOSE: &str = "POST /rest/agile/1.0/sprint/9";
const NEW_SPRINT: &str = "POST /rest/agile/1.0/sprint";
const NEW_VERSION: &str = "POST /rest/api/3/version";

fn status(id: &str) -> Value {
    let category = if id == TESTED {
        "done"
    } else {
        "indeterminate"
    };
    json!({"id": id, "name": format!("Status {id}"), "statusCategory": {"key": category}})
}

/// A work item in the active sprint.
fn in_sprint(id: u64, at: &str) -> Value {
    let mut item = item(id, TimeDelta::days(1));
    item["fields"]["status"] = status(at);
    item["fields"][SPRINT] = json!([crate::fake_jira::sprint(9, "active")]);
    item["fields"]["issuetype"] = json!({"id": "7", "name": "Story", "subtask": false});
    item
}

/// Sprint 9 is active, with 1 and 2 open and 3 done. 4 is in no sprint.
fn planned() -> Setup {
    let mut s = setup();
    let field = |id: &str, custom: &str| {
        let custom = format!("com.pyxis.greenhopper.jira:{custom}");
        json!({"id": id, "name": "Sprint", "schema": {"custom": custom, "type": "array"}})
    };
    s.fake
        .set_references(RefKind::Field, vec![field(SPRINT, "gh-sprint")]);
    let mut sprints = vec![sprint(9, "active")];
    sprints.extend(s.fake.list(RefKind::Sprint));
    s.fake.set_references(RefKind::Sprint, sprints);
    let mut out = in_sprint(4, TO_DO);
    out["fields"][SPRINT] = Value::Null;
    s.fake.set_items(vec![
        in_sprint(1, TO_DO),
        in_sprint(2, DOING),
        in_sprint(3, READY),
        out,
    ]);
    let moves = [TO_DO, DOING, READY].map(
        |to| json!({"id": format!("to-{to}"), "name": to, "to": status(to), "hasScreen": false}),
    );
    for from in [TO_DO, DOING, READY] {
        s.fake.set_transitions(from, moves.to_vec());
    }
    s.app
        .save_references(&s.syncer.client.sprints_of("3", "active,future").unwrap())
        .unwrap();
    s.syncer.round().unwrap();
    s.sent();
    s
}

fn complete(to: OpenWork) -> SiteChange {
    SiteChange::CompleteSprint {
        id: 9,
        board: "3".into(),
        last: vec![READY.into()],
        open: vec![1, 2],
        to,
    }
}

fn sprint_16() -> OpenWork {
    OpenWork::New(SprintForm {
        name: "Sprint 16".into(),
        ..SprintForm::default()
    })
}

fn release(name: &str, items: &[u64]) -> SiteChange {
    SiteChange::ReleaseFinished {
        space: "1".into(),
        version: VersionForm {
            name: name.into(),
            ..VersionForm::default()
        },
        items: items.to_vec(),
        date: "2027-01-15".parse().unwrap(),
    }
}

fn status_edit(from: &str, to: &str) -> Change {
    Change::Status {
        from: StatusRef::of(&status(from)).unwrap(),
        to: StatusRef::of(&status(to)).unwrap(),
        transition: format!("to-{to}"),
        form: None,
    }
}

fn sprint_edit(from: Value, to: Value) -> Change {
    Change::Field {
        field: SPRINT.into(),
        name: "Sprint".into(),
        from,
        to,
    }
}

impl Setup {
    fn add(&mut self, item: u64, change: Change) {
        self.app.add_edit(item, change, Utc::now()).unwrap();
    }

    /// Another round, whatever Jira asked before.
    fn round(&mut self) {
        self.syncer.next_round().unwrap();
    }

    /// While sync sends edits, as in the app.
    fn change_beside_sync(&mut self, change: &SiteChange) -> Result<Option<String>, ChangeError> {
        let (ask, syncer, over) = (&self.ask, &mut self.syncer, AtomicBool::new(false));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !over.load(Ordering::Relaxed) {
                    let _ = syncer.send_edits(Utc::now());
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let result = ask.change(change);
            over.store(true, Ordering::Relaxed);
            result
        })
    }

    /// The numbers of the sprints that a work item has in Jira.
    fn sprints_in_jira(&self, item: u64) -> Vec<u64> {
        let item = self.fake.get_item(item);
        let all = item["fields"][SPRINT].as_array().cloned();
        let all = all.unwrap_or_default().into_iter();
        all.map(|it| it["id"].as_u64().unwrap()).collect()
    }

    fn state_in_jira(&self, sprint: u64) -> Value {
        let all = self.fake.list(RefKind::Sprint);
        all.iter().find(|it| it["id"] == sprint).unwrap()["state"].clone()
    }

    fn lines(&self) -> Vec<String> {
        self.sent().into_iter().map(|(line, _)| line).collect()
    }

    fn rows(&self) -> Vec<Unfinished> {
        self.app.unfinished().unwrap()
    }

    /// A new work item that Jira doesn't have yet.
    fn new_item(&mut self) -> u64 {
        let new = new_id();
        let item = NewItem {
            space: json!({"id": "1", "key": "AB", "name": "AB"}),
            work_type: json!({"id": "7", "name": "Story", "subtask": false}),
            fields: json!({"summary": "New"}).as_object().unwrap().clone(),
            status: StatusRef::of(&status(TO_DO)).unwrap(),
            chosen: false,
        };
        self.fake.set_defaults(json!({"status": status(TO_DO)}));
        self.add(new, Change::Create(item));
        new
    }

    fn write_down(&self, change: &SiteChange) {
        let home = self.ask.changing.home.as_ref().unwrap();
        let write = |store: &mut Store| store.write_down(change, &[], Utc::now());
        assert!(home.store(write).is_ok());
    }

    fn versions_named(&self, name: &str) -> Vec<Value> {
        let mut all = self.fake.list(RefKind::Version);
        all.retain(|it| it["name"] == name);
        all
    }

    /// The versions that a work item has in Jira.
    fn versions_in_jira(&self, item: u64) -> Vec<String> {
        let item = self.fake.get_item(item);
        let all = item["fields"]["fixVersions"].as_array().cloned();
        let all = all.unwrap_or_default().into_iter();
        all.map(|it| it["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// The answer to the next change gets lost, and nothing can be asked until `connect`.
    fn lose_connection(&self) {
        self.fake.trouble(Trouble::LoseAfter);
        self.fake.before_write(|fake| fake.break_reading(true));
    }

    fn connect(&self) {
        self.fake.break_reading(false);
    }
}

fn edits_first(result: Result<Option<String>, ChangeError>) -> Vec<u64> {
    match result {
        Err(ChangeError::EditsFirst { items }) => items,
        other => panic!("{other:?}"),
    }
}

#[test]
fn complete_in_steps() {
    let mut s = planned();
    let app = s.app.again().unwrap();
    s.fake.before_write(move |_| {
        let row = app.unfinished().unwrap().pop().unwrap();
        assert!(row.change == complete(sprint_16()) && row.stuck.is_none());
        assert_eq!(row.open, [1, 2, 1, 2]);
    });
    let id = s.change(complete(sprint_16())).unwrap().unwrap();
    let new: u64 = id.parse().unwrap();
    assert_eq!(s.lines(), [CLOSE, NEW_SPRINT]);
    assert_eq!(s.json(RefKind::Sprint, "9")["state"], "closed");
    assert!(s.rows().is_empty());
    let edits = s.app.edits().unwrap();
    assert_eq!(edits.iter().map(|it| it.item).collect::<Vec<_>>(), [1, 2]);
    // It shows at once.
    let shown = s.app.work_item("AB-1").unwrap().unwrap();
    assert_eq!(shown.fields[SPRINT][1]["id"], new);
    s.round();
    assert_eq!(s.sprints_in_jira(1), [9, new]);
    assert_eq!(s.sprints_in_jira(2), [9, new]);
    assert_eq!(s.sprints_in_jira(3), [9]);
    assert!(s.app.edits().unwrap().is_empty());
    assert_eq!(
        reason(s.change(complete(OpenWork::Backlog))),
        "Sprint 9 is already completed"
    );
}

#[test]
fn complete_to_the_backlog_or_another_sprint() {
    let mut s = planned();
    assert_eq!(s.change(complete(OpenWork::Backlog)).unwrap(), None);
    assert_eq!(s.lines(), [CLOSE]);
    assert!(s.app.edits().unwrap().is_empty() && s.rows().is_empty());

    s = planned();
    assert_eq!(s.change(complete(OpenWork::Sprint(12))).unwrap(), None);
    s.round();
    assert_eq!(s.sprints_in_jira(1), [9, 12]);

    // A sprint that can't take it stops it before anything changes.
    s = planned();
    s.fake
        .set_in_list(RefKind::Sprint, 12, "state", json!("closed"));
    let result = s.change(complete(OpenWork::Sprint(12)));
    assert!(reason(result).contains("gone or completed"));
    assert!(s.lines().is_empty() && s.rows().is_empty());
}

#[test]
fn complete_and_stop() {
    // Before closing.
    let mut s = planned();
    s.write_down(&complete(OpenWork::Sprint(12)));
    s.round();
    assert!(s.rows()[0].stuck.is_none());
    s.time_goes_by(TimeDelta::minutes(3));
    s.round();
    assert!(matches!(s.rows()[0].stuck, Some(Stuck::NotCompleted)));
    assert!(s.lines().is_empty());
    // It waits for the person now.
    s.round();
    let row = s.rows()[0].id;
    s.ask.go_on(row).unwrap();
    s.round();
    assert_eq!(s.sprints_in_jira(1), [9, 12]);
    assert!(s.rows().is_empty());

    // Right after closing.
    let mut s = planned();
    s.lose_connection();
    s.change(complete(sprint_16())).unwrap_err();
    s.connect();
    assert_eq!(s.lines(), [CLOSE]);
    s.round();
    s.round();
    let new = s.sprints_in_jira(1)[1];
    assert_eq!(s.sprints_in_jira(2), [9, new]);
    assert!(s.rows().is_empty());

    // After the new sprint was made.
    let mut s = planned();
    let fake = s.fake.clone();
    s.fake.before_write(move |_| {
        fake.trouble(Trouble::LoseAfter);
        fake.before_write(|fake| fake.break_reading(true));
    });
    // The first trouble is for closing, which is done all the same.
    s.fake.trouble(Trouble::DoAndAnswer(200));
    s.change(complete(sprint_16())).unwrap_err();
    s.connect();
    assert_eq!(s.lines(), [CLOSE, NEW_SPRINT]);
    s.round();
    s.round();
    assert_eq!(s.fake.list(RefKind::Sprint).len(), 7);
    assert_eq!(s.sprints_in_jira(1).len(), 2);
    assert!(!s.lines().contains(&NEW_SPRINT.to_string()));
}

#[test]
fn complete_without_a_restart() {
    for too_busy in [false, true] {
        let mut s = planned();
        match too_busy {
            false => s.lose_connection(),
            true => s.fake.before_write(|fake| {
                fake.set_in_list(RefKind::Sprint, 9, "state", json!("closed"));
                fake.set_field_quietly(1, SPRINT, json!([crate::fake_jira::sprint(9, "closed")]));
                fake.set_field_quietly(2, SPRINT, json!([crate::fake_jira::sprint(9, "closed")]));
                fake.fail_next(503, &[("Retry-After", "60")]);
            }),
        }
        let result = s.change(complete(OpenWork::Sprint(12)));
        match too_busy {
            false => assert!(matches!(result, Err(ChangeError::Offline)), "{result:?}"),
            true => assert!(
                matches!(result, Err(ChangeError::SlowDown { .. })),
                "{result:?}"
            ),
        }
        s.connect();
        s.sent();
        // Not while someone waits for one.
        let steps = s.ask.changing.steps.clone();
        let waiting = steps.lock().unwrap();
        s.round();
        assert_eq!(s.rows().len(), 1);
        drop(waiting);
        for _ in 0..3 {
            s.round();
        }
        assert_eq!(s.lines(), ["POST /rest/agile/1.0/sprint/12/issue"]);
        assert_eq!(s.sprints_in_jira(2), [9, 12]);
    }
}

#[test]
fn closing_that_never_arrived() {
    let mut s = planned();
    s.fake.trouble(Trouble::LoseBefore);
    let result = s.change(complete(OpenWork::Backlog));
    assert!(matches!(result, Err(ChangeError::Unsure { .. })));
    assert_eq!(s.rows().len(), 1);
    s.change(complete(OpenWork::Backlog)).unwrap();
    assert_eq!(s.state_in_jira(9), "closed");
    assert!(s.rows().is_empty());

    // Jira says no, so nothing is left behind.
    s = planned();
    s.fake.trouble(Trouble::Refuse(400, "Not now"));
    assert_eq!(reason(s.change(complete(OpenWork::Backlog))), "Not now");
    assert!(s.rows().is_empty());
}

#[test]
fn complete_what_is_open_now() {
    let s = planned();
    // Nobody here knows about 5 and 6 yet. 3 was taken back from done.
    s.fake.put_item(in_sprint(5, TO_DO));
    let mut subtask = in_sprint(6, TO_DO);
    subtask["fields"]["issuetype"]["subtask"] = json!(true);
    subtask["fields"]["parent"] = json!({"id": "5"});
    s.fake.put_item(subtask);
    s.fake.set_field_quietly(3, "status", status(DOING));
    for id in 100..220 {
        s.fake.put_item(in_sprint(id, TO_DO));
    }
    s.change(complete(OpenWork::Sprint(12))).unwrap();
    let mut moved: Vec<u64> = s.app.edits().unwrap().iter().map(|it| it.item).collect();
    moved.sort();
    let expected: Vec<u64> = [1, 2, 3, 5].into_iter().chain(100..220).collect();
    assert_eq!(moved, expected);

    // Three days later, with an old copy. A colleague finished 1 and moved 2.
    let mut s = planned();
    s.fake.put_item(in_sprint(5, TO_DO));
    s.fake.put_item(in_sprint(7, TO_DO));
    s.fake.put_item(in_sprint(8, TO_DO));
    s.syncer.compare_ids().unwrap();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    s.time_goes_by(TimeDelta::days(3));
    s.fake.set_field_quietly(1, "status", status(READY));
    let moved = json!([
        crate::fake_jira::sprint(9, "closed"),
        crate::fake_jira::sprint(13, "future")
    ]);
    s.fake.set_field_quietly(2, SPRINT, moved);
    // And here someone moved 7 and finished 8, which Jira doesn't have yet.
    s.add(
        7,
        sprint_edit(Value::Null, crate::fake_jira::sprint(14, "future")),
    );
    s.add(8, status_edit(TO_DO, READY));
    s.syncer.go_through_unfinished().unwrap();
    let edits = s.app.edits().unwrap();
    assert_eq!(
        edits.iter().map(|it| it.item).collect::<Vec<_>>(),
        [7, 8, 5]
    );
    s.round();
    assert_eq!(s.sprints_in_jira(7), [9, 14]);
    assert_eq!(s.sprints_in_jira(5), [9, 12]);
}

/// Its real id comes while someone completes the sprint, or just before that is written down.
#[test]
fn complete_with_one_that_was_just_made() {
    for is_real in [false, true] {
        complete_with_new(is_real);
    }
}

fn complete_with_new(is_real: bool) {
    let mut s = planned();
    let new = new_id();
    let fields = json!({"summary": "New", SPRINT: crate::fake_jira::sprint(9, "active"),
        "status": status(TO_DO)});
    let item = NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB"}),
        work_type: json!({"id": "7", "name": "Story", "subtask": false}),
        fields: fields.as_object().unwrap().clone(),
        status: StatusRef::of(&status(TO_DO)).unwrap(),
        chosen: false,
    };
    let mut item = item;
    item.fields.remove("status");
    s.fake.set_defaults(json!({"status": status(TO_DO)}));
    s.add(new, Change::Create(item));
    if is_real {
        s.syncer.send_edits(Utc::now()).unwrap();
    }
    // The next list after it is made.
    s.fake.leave_out_once(1001);
    let SiteChange::CompleteSprint {
        id, board, last, ..
    } = complete(OpenWork::Backlog)
    else {
        unreachable!()
    };
    let change = SiteChange::CompleteSprint {
        id,
        board,
        last,
        open: vec![1, 2, new],
        to: OpenWork::Sprint(12),
    };
    s.change_beside_sync(&change).unwrap();
    let made = &s.fake.made()[0];
    assert_eq!(made["id"], "1001");
    s.round();
    assert_eq!(s.sprints_in_jira(1001), [9, 12]);
    assert_eq!(s.sprints_in_jira(1), [9, 12]);
}

#[test]
fn release_one_that_was_just_made() {
    let mut s = planned();
    let new = s.new_item();
    s.syncer.send_edits(Utc::now()).unwrap();
    s.change_beside_sync(&release("2.1", &[1, new])).unwrap();
    s.round();
    let made = s.versions_named("2.1")[0]["id"].clone();
    assert_eq!(json!(s.versions_in_jira(1)), json!([made]));
    assert_eq!(json!(s.versions_in_jira(1001)), json!([made]));
}

#[test]
fn last_column_is_done() {
    let s = planned();
    s.fake.set_field_quietly(2, "status", status(TESTED));
    s.change(complete(OpenWork::Sprint(12))).unwrap();
    // 3 is in the last column, though not in the category Done.
    let edits = s.app.edits().unwrap();
    assert_eq!(edits.iter().map(|it| it.item).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn open_sub_tasks() {
    let s = planned();
    let subtask = |id: &str, at: &str| json!({"id": id, "key": format!("AB-{id}"), "fields": {"status": status(at)}});
    s.fake.set_field_quietly(
        3,
        "subtasks",
        json!([subtask("7", READY), subtask("8", TESTED)]),
    );
    // Fine, because its parent isn't done.
    s.fake
        .set_field_quietly(1, "subtasks", json!([subtask("9", TO_DO)]));
    let why = reason(s.change(complete(OpenWork::Backlog)));
    assert!(why.contains("AB-3") && !why.contains("AB-1"), "{why}");
    assert!(s.lines().is_empty() && s.rows().is_empty());
    assert_eq!(s.state_in_jira(9), "active");
}

/// The six changes that wait, with 1 as a work item that each of them is about.
fn waiting_changes() -> [(SiteChange, &'static str); 6] {
    let id = |id: &str| id.to_string();
    [
        (complete(OpenWork::Backlog), CLOSE),
        (
            SiteChange::DeleteSprint { id: 9 },
            "DELETE /rest/agile/1.0/sprint/9",
        ),
        (
            SiteChange::Release {
                id: id("21"),
                date: "2027-01-15".parse().unwrap(),
                open_to: Some(id("22")),
            },
            "PUT /rest/api/3/version/21",
        ),
        (
            SiteChange::DeleteVersion {
                id: id("21"),
                fix_to: Some(id("22")),
                affects_to: None,
            },
            "POST /rest/api/3/version/21/removeAndSwap",
        ),
        (
            SiteChange::DeleteComponent {
                id: id("31"),
                move_to: None,
            },
            "DELETE /rest/api/3/component/31",
        ),
        (release("2.1", &[1]), NEW_VERSION),
    ]
}

/// 1 is in version 21 and component 31 too.
fn planned_with_lists() -> Setup {
    let mut s = planned();
    s.fake
        .set_field(1, "fixVersions", json!([{"id": "21", "name": "21.0"}]));
    s.fake
        .set_field(1, "components", json!([{"id": "31", "name": "Quotes"}]));
    s.round();
    s
}

#[test]
fn edits_first_for_each() {
    for (at, (change, line)) in waiting_changes().into_iter().enumerate() {
        let mut s = planned_with_lists();
        s.add(1, status_edit(TO_DO, DOING));
        // This one is about another work item, so it's never in the way.
        s.add(4, status_edit(TO_DO, DOING));

        // Nobody sends them.
        s.ask.changing.patience = Some(Duration::from_millis(150));
        assert_eq!(edits_first(s.change(change.clone())), [1], "{at}");
        assert!(s.lines().is_empty() && s.rows().is_empty(), "{at}");
        // Sync was asked to, also halfway through its lists.
        assert!(s.syncer.new_edit.load(Ordering::Relaxed), "{at}");
        // Without a connection there is nothing to wait for.
        s.ask.changing.patience = None;
        s.fake.break_reading(true);
        let result = s.change(change.clone());
        assert!(
            matches!(result, Err(ChangeError::Offline)),
            "{at} {result:?}"
        );
        assert!(s.rows().is_empty(), "{at}");
        s.fake.break_reading(false);

        s.fake.trouble(Trouble::Refuse(400, "No"));
        s.syncer.send_edits(Utc::now()).unwrap();
        s.sent();
        assert_eq!(edits_first(s.change(change.clone())), [1], "{at}");
        assert!(s.lines().is_empty() && s.rows().is_empty(), "{at}");

        s.add(1, status_edit(TO_DO, DOING));
        s.change_beside_sync(&change).unwrap();
        let first = "POST /rest/api/3/issue/1/transitions";
        assert_eq!(s.lines()[..2], [first, line], "{at}");
    }
    let mut s = planned_with_lists();
    s.add(4, status_edit(TO_DO, DOING));
    s.change(SiteChange::DeleteSprint { id: 9 }).unwrap();
    assert_eq!(s.lines(), ["DELETE /rest/agile/1.0/sprint/9"]);
}

#[test]
fn edits_on_their_way_in() {
    let into = |s: &mut Setup| {
        s.add(
            4,
            sprint_edit(Value::Null, crate::fake_jira::sprint(9, "active")),
        )
    };
    let mut s = planned();
    into(&mut s);
    s.change_beside_sync(&complete(OpenWork::Sprint(12)))
        .unwrap();
    let into_it = "POST /rest/agile/1.0/sprint/9/issue";
    assert_eq!(s.lines()[..2], [into_it, CLOSE]);
    s.round();
    assert_eq!(s.sprints_in_jira(4), [9, 12]);

    let mut s = planned();
    into(&mut s);
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.syncer.send_edits(Utc::now()).unwrap();
    assert_eq!(edits_first(s.change(complete(OpenWork::Backlog))), [4]);

    let mut s = planned();
    let add = |id: &str| Change::Items {
        field: "fixVersions".into(),
        name: "Fix versions".into(),
        add: vec![json!({"id": id, "name": id})],
        remove: Vec::new(),
    };
    s.add(4, add("21"));
    s.add(1, add("22"));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.syncer.send_edits(Utc::now()).unwrap();
    let release = SiteChange::Release {
        id: "21".into(),
        date: "2027-01-15".parse().unwrap(),
        open_to: None,
    };
    assert_eq!(edits_first(s.change(release)), [4]);
}

#[test]
fn an_edit_of_a_sub_task_goes_first() {
    let mut s = planned();
    // Jira doesn't say in which sprint it is.
    let mut subtask = item(5, TimeDelta::days(1));
    subtask["fields"]["status"] = status(TO_DO);
    subtask["fields"]["parent"] = json!({"id": "3", "key": "AB-3"});
    s.fake.put_item(subtask);
    s.syncer.compare_ids().unwrap();
    s.add(5, status_edit(TO_DO, READY));
    s.change_beside_sync(&complete(OpenWork::Backlog)).unwrap();
    assert_eq!(s.lines()[1], CLOSE);
}

#[test]
fn deletes_and_releases() {
    let s = planned_with_lists();
    s.fake.set_field(3, "fixVersions", json!([{"id": "21"}]));
    let mut done = status(READY);
    done["statusCategory"]["key"] = json!("done");
    s.fake.set_field_quietly(3, "status", done);
    let [
        _,
        delete_sprint,
        release,
        delete_version,
        delete_component,
        _,
    ] = waiting_changes();
    s.change(release.0).unwrap();
    let body = json!({"released": true, "releaseDate": "2027-01-15",
        "moveUnfixedIssuesTo": "https://x/rest/api/3/version/22"});
    assert_eq!(s.sent()[0].1, body);
    let version = s.json(RefKind::Version, "21");
    assert_eq!(
        (&version["released"], &version["releaseDate"]),
        (&json!(true), &json!("2027-01-15"))
    );
    assert_eq!(s.versions_in_jira(1), ["22"]);
    assert_eq!(s.versions_in_jira(3), ["21"]);

    s.change(delete_version.0).unwrap();
    assert_eq!(s.sent()[0].1, json!({"moveFixIssuesTo": 22}));
    assert!(s.here(RefKind::Version, "21").is_none());
    assert_eq!(s.versions_in_jira(3), ["22"]);

    let moved = SiteChange::DeleteComponent {
        id: "31".into(),
        move_to: s.change(new_component("Orders")).unwrap(),
    };
    s.change(moved).unwrap();
    assert!(s.here(RefKind::Component, "31").is_none());
    assert_eq!(
        s.fake.get_item(1)["fields"]["components"][0]["name"],
        "Orders"
    );

    s.change(delete_sprint.0.clone()).unwrap();
    assert!(s.here(RefKind::Sprint, "9").is_none());
    assert!(s.sprints_in_jira(1).is_empty());
    // Someone else was first.
    s.app_forgets(RefKind::Sprint, "9");
    assert_eq!(s.change(delete_sprint.0).unwrap(), None);
    assert_eq!(s.change(delete_component.0).unwrap(), None);

    let gone = SiteChange::Release {
        id: "22".into(),
        date: "2027-01-15".parse().unwrap(),
        open_to: Some("21".into()),
    };
    assert!(reason(s.change(gone)).contains("gone"));
}

#[test]
fn release_finished() {
    let mut s = planned();
    let app = s.app.again().unwrap();
    s.fake
        .before_write(move |_| assert_eq!(app.unfinished().unwrap().len(), 1));
    let id = s.change(release("2.1", &[1, 3])).unwrap().unwrap();
    assert_eq!(s.lines(), [NEW_VERSION]);
    let edits = s.app.edits().unwrap();
    assert_eq!(edits.iter().map(|it| it.item).collect::<Vec<_>>(), [1, 3]);
    assert_eq!(s.rows()[0].made.as_ref(), Some(&id));

    // One arrives, and the other has to wait.
    s.fake.trouble(Trouble::DoAndAnswer(204));
    s.fake.trouble(Trouble::DoAndAnswer(500));
    s.fake.set_field(3, "fixVersions", Value::Null);
    s.syncer.send_edits(Utc::now()).unwrap();
    s.syncer.go_through_unfinished().unwrap();
    assert_eq!(s.versions_named("2.1")[0]["released"], false);
    s.app
        .db
        .execute("UPDATE edit SET next_try = NULL", [])
        .unwrap();
    s.sent();
    // The round that sends the last one releases it too.
    s.round();
    let path = format!("PUT /rest/api/3/version/{id}");
    assert_eq!(s.lines().last(), Some(&path));
    assert_eq!(s.versions_named("2.1")[0]["releaseDate"], "2027-01-15");
    assert_eq!(s.json(RefKind::Version, &id)["released"], true);
    assert_eq!(s.versions_in_jira(3), [&*id]);
    assert!(s.rows().is_empty());
}

#[test]
fn release_finished_with_a_refusal() {
    for anyway in [true, false] {
        let mut s = planned();
        let id = s.change(release("2.1", &[1, 3])).unwrap().unwrap();
        s.fake.trouble(Trouble::Refuse(400, "Not this one"));
        s.round();
        let row = s.rows().pop().unwrap();
        assert!(row.stuck == Some(Stuck::EditsRefused { items: vec![1] }));
        s.round();
        assert_eq!(s.versions_named("2.1")[0]["released"], false);
        if anyway {
            // Asking again with the button doesn't take that away.
            assert_eq!(edits_first(s.change(release("2.1", &[1, 3]))), [1]);
            assert!(s.rows() == [row.clone()]);
            assert_eq!(s.ask.go_on(row.id).unwrap(), Some(id));
            assert_eq!(s.app.edits().unwrap().len(), 1);
        } else {
            s.app.drop_unfinished(row.id).unwrap();
            s.round();
        }
        assert_eq!(s.versions_named("2.1")[0]["released"], anyway);
        assert!(s.rows().is_empty());
    }
}

#[test]
fn release_finished_after_a_stop() {
    // While it waited for an edit.
    let mut s = planned();
    s.add(1, status_edit(TO_DO, READY));
    s.write_down(&release("2.1", &[1]));
    s.syncer.go_through_unfinished().unwrap();
    assert!(s.lines().is_empty());
    s.round();
    s.round();
    assert_eq!(s.versions_named("2.1")[0]["released"], true);
    assert_eq!(s.versions_in_jira(1).len(), 1);

    let mut s = planned();
    s.add(1, status_edit(TO_DO, READY));
    s.write_down(&release("2.1", &[1]));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.round();
    let row = s.rows().pop().unwrap();
    assert!(row.stuck == Some(Stuck::EditsRefused { items: vec![1] }));
    assert!(s.versions_named("2.1").is_empty());
}

#[test]
fn someone_released_it_first() {
    let mut s = planned();
    s.change(release("2.1", &[1])).unwrap();
    let mut theirs = s.versions_named("2.1").remove(0);
    let id = theirs["id"].as_str().unwrap().to_string();
    assert_eq!(theirs["released"], false);
    theirs["released"] = json!(true);
    theirs["releaseDate"] = json!("2020-01-01");
    let mut all = s.fake.list(RefKind::Version);
    all.retain(|it| it["id"] != *id);
    all.push(theirs.clone());
    s.fake.set_references(RefKind::Version, all);
    s.round();
    s.round();
    assert_eq!(s.versions_named("2.1"), [theirs]);
    assert_eq!(s.versions_in_jira(1), [id]);
    assert!(s.rows().is_empty());
}

#[test]
fn another_choice_the_second_time() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    s.change(complete(OpenWork::Sprint(13))).unwrap();
    assert!(s.rows().is_empty());
    s.round();
    s.round();
    assert_eq!(s.sprints_in_jira(1), [9, 13]);
}

#[test]
fn edits_first_keeps_the_earlier_row() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    let earlier = s.rows();
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.add(2, status_edit(DOING, TO_DO));
    s.syncer.send_edits(Utc::now()).unwrap();
    assert_eq!(edits_first(s.change(complete(OpenWork::Sprint(13)))), [2]);
    assert!(s.rows() == earlier);
    s.round();
    s.round();
    assert_eq!(s.sprints_in_jira(1), [9, 12]);
}

#[test]
fn made_only_once() {
    for sync_was_first in [false, true] {
        let mut s = planned();
        // Closing works, and the answer to making the sprint is lost.
        let fake = s.fake.clone();
        s.fake.trouble(Trouble::DoAndAnswer(200));
        s.fake.before_write(move |_| {
            fake.trouble(Trouble::LoseAfter);
            fake.before_write(|fake| fake.break_reading(true));
        });
        s.change(complete(sprint_16())).unwrap_err();
        s.connect();
        if sync_was_first {
            s.round();
            reason(s.change(complete(sprint_16())));
        } else {
            s.change(complete(sprint_16())).unwrap().unwrap();
        }
        s.round();
        assert_eq!(s.fake.list(RefKind::Sprint).len(), 7);
        assert_eq!(s.sprints_in_jira(1).len(), 2);

        let mut s = planned();
        s.lose_connection();
        s.change(release("2.1", &[1])).unwrap_err();
        s.connect();
        if sync_was_first {
            s.round();
            s.round();
            s.change(release("2.1", &[1])).unwrap_err();
        } else {
            s.change(release("2.1", &[1])).unwrap().unwrap();
        }
        s.round();
        let made = s.versions_named("2.1");
        assert_eq!((made.len(), &made[0]["released"]), (1, &json!(true)));
        assert_eq!(s.versions_in_jira(1).len(), 1);
        assert!(s.rows().is_empty());
    }
}

#[test]
fn a_refused_step_waits_for_the_person() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(sprint_16())).unwrap_err();
    s.connect();
    s.fake.trouble(Trouble::Refuse(400, "Too long"));
    s.round();
    let row = s.rows().pop().unwrap();
    assert!(
        row.stuck
            == Some(Stuck::Refused {
                reason: "Too long".into()
            })
    );
    s.fake.trouble(Trouble::Refuse(400, "Still too long"));
    assert_eq!(reason(s.ask.go_on(row.id)), "Still too long");
    assert!(s.rows()[0].stuck.is_some());
    s.ask.go_on(row.id).unwrap();
    s.round();
    assert_eq!(s.sprints_in_jira(1).len(), 2);
    // It's done, so there is nothing to go on with.
    assert_eq!(s.ask.go_on(row.id).unwrap(), None);
}

#[test]
fn a_sprint_that_is_gone() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    s.fake.remove_from_list(RefKind::Sprint, 9);
    // A dead token sees nothing either.
    s.fake.set_token_valid(false);
    assert!(s.syncer.go_through_unfinished().is_err());
    assert_eq!(s.rows().len(), 1);
    s.fake.set_token_valid(true);
    s.round();
    assert!(s.rows().is_empty());
    assert!(reason(s.change(complete(OpenWork::Backlog))).contains("gone"));
}

#[test]
fn completed_twice_at_once() {
    let s = planned();
    let (sender, second) = mpsc::channel();
    let ask = s.ask.clone();
    s.fake.before_write(move |_| {
        std::thread::spawn(move || sender.send(ask.change(&complete(sprint_16())).unwrap()));
        std::thread::sleep(Duration::from_millis(100));
    });
    let first = s.change(complete(sprint_16())).unwrap();
    assert_eq!(second.recv().unwrap(), first);
    assert_eq!(s.fake.list(RefKind::Sprint).len(), 7);
}

#[test]
fn what_a_colleague_changed_later_stays() {
    let mut s = planned();
    let fake = s.fake.clone();
    s.fake.trouble(Trouble::DoAndAnswer(200));
    s.fake.before_write(move |_| {
        fake.trouble(Trouble::LoseAfter);
        fake.before_write(|fake| fake.break_reading(true));
    });
    s.change(complete(sprint_16())).unwrap_err();
    s.connect();
    let made = s.fake.list(RefKind::Sprint).pop().unwrap()["id"].as_u64();
    let made = made.unwrap();
    for (name, value) in [
        ("goal", "Theirs"),
        ("startDate", "2027-01-19T09:00:00.000Z"),
        ("endDate", "2027-02-02T09:00:00.000Z"),
        ("state", "active"),
    ] {
        s.fake
            .set_in_list(RefKind::Sprint, made, name, json!(value));
    }
    s.round();
    s.round();
    let now = s.fake.list(RefKind::Sprint).pop().unwrap();
    assert_eq!(
        (&now["goal"], &now["state"]),
        (&json!("Theirs"), &json!("active"))
    );
    assert_eq!(s.sprints_in_jira(1), [9, made]);
    assert!(s.rows().is_empty());

    let mut s = planned();
    s.lose_connection();
    s.change(release("2.1", &[1])).unwrap_err();
    s.connect();
    let made = s.versions_named("2.1")[0]["id"].as_str().unwrap().parse();
    let made: u64 = made.unwrap();
    s.fake
        .set_in_list(RefKind::Version, made, "description", json!("Theirs"));
    // Also when someone presses the button again and leaves that empty.
    s.change(release("2.1", &[1])).unwrap();
    s.round();
    let now = &s.versions_named("2.1")[0];
    assert_eq!(
        (&now["description"], &now["released"]),
        (&json!("Theirs"), &json!(true))
    );
}

#[test]
fn waits_while_jira_has_a_problem() {
    let s = planned();
    s.lose_connection();
    s.change(complete(sprint_16())).unwrap_err();
    s.connect();
    s.fake.break_path(Some(("/bulkfetch", 500)));
    s.fake.forget_requests();
    let handle = SyncHandle::start(s.syncer);
    std::thread::sleep(Duration::from_secs(2));
    let tries = s.fake.requests().into_iter();
    let tries = tries.filter(|line| line.ends_with("/bulkfetch")).count();
    assert!((1..=4).contains(&tries), "{tries}");
    handle.stop();
    assert_eq!(s.app.unfinished().unwrap().len(), 1);
}

#[test]
fn a_new_work_item_that_is_refused() {
    let mut s = planned();
    let new = s.new_item();
    s.write_down(&release("2.1", &[1, new]));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.round();
    let stuck = |s: &Setup, items: Vec<u64>| {
        assert!(s.rows()[0].stuck == Some(Stuck::EditsRefused { items }));
    };
    stuck(&s, vec![new]);
    let row = s.rows()[0].id;
    // It makes the version, and that can't get to the new one.
    s.ask.go_on(row).unwrap();
    s.round();
    stuck(&s, vec![new]);
    assert_eq!(s.versions_named("2.1")[0]["released"], false);
    // Jira takes it after all, and gives it a real id while the version is made.
    let create = s.app.edits().unwrap();
    let create = create
        .iter()
        .find(|it| matches!(it.change, Change::Create(_)));
    s.app.retry_edit(create.unwrap().id, None).unwrap();
    s.ask.go_on(row).unwrap();
    s.round();
    assert_eq!(s.versions_named("2.1")[0]["released"], true);
    let made = s.fake.made()[0]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(s.versions_in_jira(made).len(), 1);
}

#[test]
fn real_id_while_the_version_is_made() {
    let mut s = planned();
    let new = s.new_item();
    s.write_down(&release("2.1", &[new]));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.round();
    let row = s.rows()[0].id;
    let create = s.app.edits().unwrap()[0].id;
    s.app.retry_edit(create, None).unwrap();
    let (ask, syncer) = (&s.ask, &mut s.syncer);
    let (sender, made) = mpsc::channel();
    // Sync gets its turn after the version is made up, and before Jira gives it.
    s.fake.after_references(RefKind::Version, move |_| {
        sender.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    std::thread::scope(|scope| {
        scope.spawn(move || {
            made.recv().unwrap();
            // The hook holds only the answer of the other one.
            let _ = syncer.send_edits(Utc::now());
        });
        ask.go_on(row).unwrap();
    });
    assert!(s.rows()[0].open.iter().all(|id| *id == 1001 || is_new(*id)));
    s.round();
    s.round();
    assert_eq!(s.versions_in_jira(1001).len(), 1);
    assert!(s.rows().is_empty());
}

#[test]
fn another_way_to_write_the_same_name() {
    let s = planned();
    s.lose_connection();
    s.change(release("V2.1", &[1])).unwrap_err();
    s.connect();
    s.change(release("v2.1", &[1])).unwrap().unwrap();
    assert_eq!(s.fake.list(RefKind::Version).len(), 4);
}

#[test]
fn taken_back_from_done_here() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    s.fake.set_field(1, "status", status(READY));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, status_edit(READY, DOING));
    s.syncer.go_through_unfinished().unwrap();
    let edits = s.app.edits().unwrap();
    assert_eq!(
        edits.iter().map(|it| it.item).collect::<Vec<_>>(),
        [1, 1, 2]
    );
}

/// Closing works, and the answer to making the sprint is lost.
fn lose_the_new_sprint(s: &Setup) {
    let fake = s.fake.clone();
    s.fake.trouble(Trouble::DoAndAnswer(200));
    s.fake.before_write(move |_| {
        fake.trouble(Trouble::LoseAfter);
        fake.before_write(|fake| fake.break_reading(true));
    });
}

#[test]
fn what_was_filled_in_the_second_time_arrives() {
    let with_goal = |goal: &str| {
        let OpenWork::New(form) = sprint_16() else {
            unreachable!()
        };
        let goal = goal.into();
        complete(OpenWork::New(SprintForm { goal, ..form }))
    };
    for status in [400, 503] {
        let mut s = planned();
        lose_the_new_sprint(&s);
        s.change(with_goal("First")).unwrap_err();
        s.connect();
        s.fake.trouble(Trouble::Refuse(status, "Not this goal"));
        s.change(with_goal("Second")).unwrap_err();
        if status == 400 {
            // Sync hears the same, and then it's up to the person.
            s.fake.trouble(Trouble::Refuse(status, "Not this goal"));
            s.round();
            let row = s.rows().pop().unwrap();
            assert!(matches!(row.stuck, Some(Stuck::Refused { .. })));
            assert!(row.open.contains(&1) && row.open.contains(&2));
            s.change(with_goal("Third")).unwrap();
        }
        s.round();
        s.round();
        let all = s.fake.list(RefKind::Sprint);
        assert_eq!(all.len(), 7);
        let goal = if status == 400 { "Third" } else { "Second" };
        assert_eq!(all[6]["goal"], goal);
        assert_eq!(s.sprints_in_jira(1).len(), 2);
        assert!(s.rows().is_empty());
    }

    let mut s = planned();
    s.lose_connection();
    s.change(release("2.1", &[1])).unwrap_err();
    s.connect();
    let mut again = release("2.1", &[1]);
    if let SiteChange::ReleaseFinished { version, .. } = &mut again {
        version.description = "Second".into();
    }
    s.fake.trouble(Trouble::Refuse(503, "Later"));
    s.change(again).unwrap_err();
    s.round();
    s.round();
    let version = &s.versions_named("2.1")[0];
    assert_eq!(version["description"], "Second");
    assert_eq!(version["released"], true);
}

#[test]
fn a_late_refusal_keeps_the_open_work() {
    let mut s = planned();
    s.lose_connection();
    s.change(complete(OpenWork::Sprint(12))).unwrap_err();
    s.connect();
    // Without the fields of the site, Jirst can't move anything.
    let fields = s.app.references(RefKind::Field).unwrap();
    s.app.replace_references(RefKind::Field, &[]).unwrap();
    s.syncer.go_through_unfinished().unwrap();
    let row = s.rows().pop().unwrap();
    assert!(row.stuck.is_some() && row.open.contains(&2));
    s.app.replace_references(RefKind::Field, &fields).unwrap();
    s.ask.go_on(row.id).unwrap();
    s.round();
    assert_eq!(s.sprints_in_jira(2), [9, 12]);
}

#[test]
fn waits_for_the_parent_of_a_new_one() {
    let mut s = planned();
    let (parent, child) = (s.new_item(), new_id());
    let fields = json!({"summary": "Below", "parent": {"id": parent.to_string()}});
    let item = NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB"}),
        work_type: json!({"id": "7", "name": "Story", "subtask": false}),
        fields: fields.as_object().unwrap().clone(),
        status: StatusRef::of(&status(TO_DO)).unwrap(),
        chosen: false,
    };
    s.add(child, Change::Create(item));
    s.write_down(&release("2.1", &[child]));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.round();
    let items = vec![parent];
    assert!(s.rows()[0].stuck == Some(Stuck::EditsRefused { items }));
}
