//! Moves of many work items at once, and epics.

use super::{fields::with_lists, *};
use crate::{
    board::{Backlog, BoardKind, BoardSettings},
    edits::batch::batch,
    fake_jira::{COLOUR, EPIC_STATUS, SPRINT, sprint},
    model::{RefKind, Reference},
};

fn to_sprint(from: Value, to: Value) -> Change {
    Change::Field {
        field: SPRINT.into(),
        name: "Sprint".into(),
        from,
        to,
    }
}

fn into(id: u64) -> Change {
    to_sprint(Value::Null, sprint(id, "active"))
}

fn on_board(board: &str, on: bool) -> Change {
    let board = board.into();
    Change::OnBoard { board, on }
}

/// `AB-1` to this one, without comments.
fn many(count: u64) -> Setup {
    let mut s = with_lists();
    s.fake.set_items(
        (1..=count)
            .map(|id| item(id, TimeDelta::days(30)))
            .collect(),
    );
    let ids: Vec<u64> = (1..=count).collect();
    let items = s.syncer.client.work_items(&ids).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    // However slow this computer is, all of it goes in one round.
    s.syncer.send_at_most = Duration::MAX;
    s.fake.forget_requests();
    s.changed();
    s
}

/// A story `AB-1` with the sub-task `AB-2`, and `AB-3`.
fn with_subtask() -> Setup {
    let mut s = many(3);
    let subtask = json!({"id": "2", "key": "AB-2", "fields": {"summary": "Sub"}});
    s.fake.set_field_quietly(1, "subtasks", json!([subtask]));
    s.fake.set_field_quietly(
        2,
        "issuetype",
        json!({"id": "9", "name": "Subtaak", "subtask": true}),
    );
    s.fake
        .set_field_quietly(2, "parent", json!({"id": "1", "key": "AB-1"}));
    let items = s.syncer.client.work_items(&[1, 2]).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    s.fake.forget_requests();
    s.changed();
    s
}

fn chain(s: &mut Setup, all: impl IntoIterator<Item = (u64, Change)>) {
    let steps = all.into_iter().map(|(item, change)| Step {
        item,
        change,
        after: Vec::new(),
    });
    let store = &mut s.syncer.store;
    store.add_chain(steps.collect(), Utc::now()).unwrap();
}

fn sprint_in_jira(s: &Setup, id: u64) -> Value {
    s.fake.get_item(id)["fields"][SPRINT][0]["id"].clone()
}

fn count(s: &Setup, path: &str) -> usize {
    let requests = s.fake.requests();
    requests.iter().filter(|line| line.contains(path)).count()
}

#[test]
fn fifty_in_one_request() {
    let mut s = many(120);
    chain(&mut s, (1..=120).map(|id| (id, into(4))));
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(s.writes(), ["POST /rest/agile/1.0/sprint/4/issue"; 3]);
    let sizes = s.fake.writes();
    let sizes = sizes
        .iter()
        .map(|(_, body)| body["issues"].as_array().unwrap().len());
    assert_eq!(sizes.collect::<Vec<_>>(), [50, 50, 20]);
    // One to compare, and one for the new versions.
    assert_eq!(count(&s, "issue/bulkfetch"), 6);
    assert!((1..=120).all(|id| s.shown(id).fields[SPRINT][0]["id"] == 4));
    assert_eq!(s.changed().len(), 120);
}

#[test]
fn new_versions_come_in_one_request_after_a_lost_connection() {
    let mut s = many(60);
    chain(&mut s, (1..=60).map(|id| (id, into(4))));
    // The moves arrive, and what they look like now doesn't.
    let ids: Vec<i64> = s.edits().iter().map(|edit| edit.id).collect();
    s.syncer.store.edits_arrived(&ids).unwrap();
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 0));
    assert_eq!(count(&s, "issue/bulkfetch"), 2);
}

#[test]
fn only_equal_moves() {
    let mut s = many(12);
    let store = &mut s.syncer.store;
    let new = new_id();
    let step = |item, change, after| Step {
        item,
        change,
        after,
    };
    let parent = NewItem {
        space: json!({"id": "1", "key": "AB"}),
        work_type: json!({"id": "5", "name": "Task"}),
        fields: serde_json::Map::from_iter([("summary".to_string(), json!("New"))]),
        status: status("1"),
        chosen: false,
    };
    let steps = vec![
        step(1, into(4), vec![]),
        step(2, into(5), vec![]),
        step(3, into(4), vec![]),
        step(4, go("1", "2"), vec![]),
        step(5, into(4), vec![3]),
        step(new, Change::Create(parent), vec![]),
        step(new, into(4), vec![]),
        step(6, into(4), vec![]),
        step(7, on_board("5", true), vec![]),
        step(8, on_board("6", true), vec![]),
        step(9, on_board("5", false), vec![]),
        step(10, on_board("5", true), vec![]),
        step(11, into(4), vec![]),
        step(12, to_sprint(sprint(4, "active"), Value::Null), vec![]),
    ];
    store.add_chain(steps, Utc::now()).unwrap();
    // One that may have arrived.
    let tried = s.edits()[7].id;
    let store = &mut s.syncer.store;
    store.tried_edit(tried, true, Utc::now()).unwrap();
    let edits = s.edits();
    let items = |first: usize| -> Vec<u64> {
        let found = batch(&edits, first);
        found.into_iter().map(|at| edits[at].item).collect()
    };
    assert_eq!(items(0), [1, 3, 11]);
    assert_eq!(items(1), [2]);
    assert_eq!(items(3), [4]);
    assert_eq!(items(7), [6]);
    assert_eq!(items(8), [7, 10]);
    assert_eq!(items(9), [8]);
    assert_eq!(items(10), [9]);
    assert_eq!(items(13), [12]);
}

#[test]
fn an_earlier_move_goes_first() {
    let mut s = many(2);
    s.add(2, into(5));
    let id = s.edits()[0].id;
    // It is being sent, so the next choice comes after it.
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.add(1, into(4));
    s.add(2, to_sprint(sprint(5, "active"), sprint(4, "active")));
    let edits = s.edits();
    assert_eq!((edits.len(), batch(&edits, 1)), (3, vec![1]));
}

#[test]
fn to_the_backlog() {
    let mut s = many(2);
    for id in [1, 2] {
        s.fake.set_field(id, SPRINT, json!([sprint(4, "active")]));
        s.add(id, to_sprint(sprint(4, "active"), Value::Null));
    }
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let body = json!({"issues": ["1", "2"]});
    let line = "POST /rest/agile/1.0/backlog/issue".to_string();
    assert_eq!(s.fake.writes(), [(line, body)]);
    assert_eq!(sprint_in_jira(&s, 2), Value::Null);
}

#[test]
fn one_refused() {
    let mut s = many(50);
    chain(&mut s, (1..=50).map(|id| (id, into(4))));
    // Jira finds it when we look, and not when we move it.
    s.fake.before_write(|fake| fake.remove_item(7));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.edits()[0].item, 7);
    assert_eq!(
        s.reason(),
        "This work item is gone, or you can't see it any more"
    );
    // All together, and then the 49.
    assert_eq!(s.writes().len(), 50);
    assert!(
        (1..=50)
            .filter(|id| *id != 7)
            .all(|id| sprint_in_jira(&s, id) == 4)
    );

    // Its own reason, from Jira.
    let mut s = many(3);
    chain(&mut s, (1..=3).map(|id| (id, into(4))));
    for reason in ["One of them", "Not this one"] {
        s.fake.trouble(Trouble::Refuse(400, reason));
    }
    s.send().unwrap();
    assert_eq!(
        (s.states(), s.reason()),
        (vec!["Refused"], "Not this one".into())
    );
    assert_eq!((s.edits()[0].item, s.writes().len()), (1, 4));
}

#[test]
fn lost_answer() {
    let mut s = many(4);
    chain(&mut s, (1..=4).map(|id| (id, into(4))));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    assert_eq!(s.states(), ["Waiting"; 4]);
    assert!(s.edits().iter().all(|edit| edit.may_have_arrived));
    // Jira got to three of them.
    for id in 1..=3 {
        s.fake.set_field(id, SPRINT, json!([sprint(4, "active")]));
    }
    s.send_after(10).unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 2));
    assert_eq!(s.fake.writes()[1].1["issues"], json!(["4"]));
}

#[test]
fn conflict_in_a_batch() {
    let mut s = many(3);
    chain(&mut s, (1..=3).map(|id| (id, into(4))));
    s.fake.set_field(2, SPRINT, json!([sprint(5, "future")]));
    s.send().unwrap();
    assert_eq!((s.states(), s.edits()[0].item), (vec!["Conflict"], 2));
    assert_eq!(s.fake.writes()[0].1["issues"], json!(["1", "3"]));
    assert_eq!(sprint_in_jira(&s, 2), 5);
}

#[test]
fn slow_down_keeps_the_batch() {
    let mut s = many(3);
    chain(&mut s, (1..=3).map(|id| (id, into(4))));
    s.fake.trouble(Trouble::Refuse(429, "Slow down"));
    s.send().unwrap_err();
    assert_eq!(s.states(), ["Waiting"; 3]);
    s.send().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 2));
}

#[test]
fn ranks_of_one_drop() {
    let drop = [
        (1, rank(Place::Before(9), "a")),
        (2, rank(Place::After(1), "b")),
        (3, rank(Place::After(2), "c")),
    ];
    let mut s = many(9);
    chain(&mut s, drop.clone());
    s.send().unwrap();
    let body =
        json!({"issues": ["1", "2", "3"], "rankBeforeIssue": "9", "rankCustomFieldId": 10019});
    let line = "PUT /rest/agile/1.0/issue/rank".to_string();
    assert_eq!((s.edits(), s.fake.writes()), (vec![], vec![(line, body)]));

    // Jira names the one that it refused.
    let mut s = many(9);
    chain(&mut s, drop.clone());
    s.fake.remove_item(2);
    s.send().unwrap();
    assert_eq!((s.states(), s.edits()[0].item), (vec!["Refused"], 2));
    assert_eq!(
        (s.reason(), s.writes().len()),
        ("It can't be ranked".into(), 1)
    );

    // Another drop in between.
    let mut s = many(9);
    let [first, second, third] = drop;
    chain(
        &mut s,
        [first, second, (5, rank(Place::After(8), "z")), third],
    );
    s.send().unwrap();
    let all = s.fake.writes();
    let all: Vec<&Value> = all.iter().map(|(_, body)| &body["issues"]).collect();
    assert_eq!(all, [&json!(["1", "2"]), &json!(["5"]), &json!(["3"])]);
}

#[test]
fn sprint_and_rank() {
    let mut s = many(52);
    let steps = (1..=50).flat_map(|id| {
        let place = match id {
            1 => Place::After(51),
            id => Place::After(id - 1),
        };
        [(id, into(4)), (id, rank(place, "x"))]
    });
    chain(&mut s, steps);
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let paths = [
        "POST /rest/agile/1.0/sprint/4/issue",
        "PUT /rest/agile/1.0/issue/rank",
    ];
    assert_eq!(s.writes(), paths);
}

#[test]
fn sub_tasks_follow() {
    let mut s = with_subtask();
    let mut index = Index::load(&s.syncer.store).unwrap();
    s.add(1, into(4));
    let shown = |s: &Setup| s.shown(2).fields[SPRINT][0]["id"].clone();
    let fact = |index: &Index| Some(index.item(2)?.first(SPRINT)?.id.to_string());
    assert_eq!(shown(&s), 4);
    // The app only knows which work item it changed.
    index.reload(&s.syncer.store, &["AB-1".into()]).unwrap();
    assert_eq!(fact(&index).as_deref(), Some("4"));
    let names = crate::jql::Names::load(&s.syncer.store, ACCOUNT_ID).unwrap();
    let query = crate::jql::parse(&format!("{SPRINT} = 4")).ok().unwrap();
    let bound = query.bind(&names, &index, Utc::now()).ok().unwrap();
    assert!(bound.matches(index.item(2).unwrap()));

    // Taken back.
    let id = s.edits()[0].id;
    s.syncer.store.discard_edit(id).unwrap();
    index.reload(&s.syncer.store, &["AB-1".into()]).unwrap();
    assert_eq!((shown(&s), fact(&index)), (Value::Null, None));

    // Sent.
    s.add(1, into(4));
    s.changed();
    s.send().unwrap();
    assert_eq!((s.edits(), shown(&s)), (vec![], json!(4)));
    let in_jira = s.syncer.store.work_item_in_jira(2).unwrap().unwrap();
    assert_eq!(in_jira.fields[SPRINT][0]["id"], 4);
    assert_eq!(s.changed(), ["AB-1".to_string(), "AB-2".into()].into());

    // Someone else moves the story. Its sub-task isn't marked as changed.
    s.fake.set_field(1, SPRINT, json!([sprint(5, "future")]));
    s.fake
        .set_field_quietly(2, SPRINT, json!([sprint(5, "future")]));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(shown(&s), 5);
    assert!(s.changed().contains("AB-2"));
}

#[test]
fn sent_moves_bring_the_sub_tasks_after_a_restart() {
    let mut s = with_subtask();
    s.add(1, rank(Place::After(3), "x"));
    s.add(1, into(4));
    // Both arrived just before it.
    s.fake.set_field(1, SPRINT, json!([sprint(4, "active")]));
    s.fake
        .set_field_quietly(2, SPRINT, json!([sprint(4, "active")]));
    let ids: Vec<i64> = s.edits().iter().map(|edit| edit.id).collect();
    s.syncer.store.edits_arrived(&ids).unwrap();
    s.restart();
    s.send().unwrap();
    let in_jira = s.syncer.store.work_item_in_jira(2).unwrap().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 0));
    assert_eq!(in_jira.fields[SPRINT][0]["id"], 4);
}

/// Someone else moves the story. Its sub-task isn't marked as changed.
fn moved_by_someone(s: &mut Setup) {
    s.fake.set_field(1, SPRINT, json!([sprint(5, "future")]));
    s.fake
        .set_field_quietly(2, SPRINT, json!([sprint(5, "future")]));
}

#[test]
fn another_edit_brings_the_sub_tasks_too() {
    let mut s = with_subtask();
    let since = "INSERT OR REPLACE INTO notice_since VALUES ('1', 0)";
    s.syncer.store.db.execute(since, []).unwrap();
    moved_by_someone(&mut s);
    let me = json!({"accountId": ACCOUNT_ID, "displayName": "Sam Sample"});
    s.fake.set_field(2, "assignee", me);
    // Our own edit brings the new sprint of the story, before sync looks.
    s.add(1, rank(Place::After(3), "x"));
    s.send().unwrap();
    let wanted = "SELECT item FROM log_wanted";
    let wanted = s
        .syncer
        .store
        .db
        .query_row(wanted, [], |row| row.get::<_, i64>(0));
    assert_eq!(wanted.unwrap(), 2, "its history is fetched too");
    s.syncer.fetch_changes(Utc::now()).unwrap();
    for id in [1, 2] {
        assert_eq!(s.shown(id).fields[SPRINT][0]["id"], 5);
    }
}

#[test]
fn a_sub_task_that_the_story_doesnt_list() {
    let mut s = with_subtask();
    s.fake.set_field_quietly(1, "subtasks", json!([]));
    let items = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    s.add(1, into(4));
    let facts = |s: &Setup| s.syncer.store.facts("AB-2").unwrap().unwrap();
    assert_eq!(&*facts(&s).first(SPRINT).unwrap().id, "4");
    s.send().unwrap();
    let in_jira = s.syncer.store.work_item_in_jira(2).unwrap().unwrap();
    assert_eq!(in_jira.fields[SPRINT][0]["id"], 4);
    assert_eq!(&*facts(&s).first(SPRINT).unwrap().id, "4");
}

#[test]
fn an_older_place_goes_first() {
    let mut s = many(4);
    // It waits for a new work item.
    s.add(2, rank(Place::After(4), "old"));
    chain(
        &mut s,
        [
            (1, rank(Place::Before(3), "a")),
            (2, rank(Place::After(1), "b")),
        ],
    );
    let mut edits = s.edits();
    assert_eq!(batch(&edits, 1), [1]);
    edits[0].state = EditState::Sent;
    assert_eq!(batch(&edits, 1), [1, 2]);
}

#[test]
fn every_colour() {
    let all = "dark_grey, dark_yellow, yellow, dark_blue, dark_teal, green, purple, dark_purple, \
               orange, blue, teal, grey, dark_green, dark_orange";
    for (at, colour) in all.split(", ").enumerate() {
        let body = crate::edits::epics::body(Some(colour), None).unwrap();
        assert_eq!(body, json!({"color": {"key": format!("color_{}", at + 1)}}));
    }
}

#[test]
fn sub_task_has_no_sprint_of_its_own() {
    let mut s = with_subtask();
    let store = &mut s.syncer.store;
    let result = store.add_edit(2, into(4), Utc::now());
    assert!(matches!(result, Err(EditError::SprintOfSubtask)));
    assert_eq!(s.edits(), []);
}

fn team_board(items: Vec<u64>) -> BoardSettings {
    let kind = BoardKind::Team {
        sprints: false,
        backlog: true,
    };
    let mut board = super::fields::board("5", kind);
    board.backlog = Backlog::Items(items);
    board
}

#[test]
fn on_board_and_back() {
    let mut s = many(3);
    let backlog = |s: &Setup| match s.syncer.store.board_settings("5").unwrap().unwrap().backlog {
        Backlog::Items(ids) => ids,
        _ => panic!("no list"),
    };
    let store = &mut s.syncer.store;
    store.save_board(&team_board(vec![1, 2]), &[]).unwrap();
    chain(&mut s, [1, 2].map(|id| (id, on_board("5", true))));
    s.add(3, on_board("5", false));
    assert_eq!(backlog(&s), [3]);
    // An older list from Jira doesn't undo it.
    let store = &mut s.syncer.store;
    store.save_board(&team_board(vec![2, 1]), &[]).unwrap();
    assert_eq!(backlog(&s), [3]);
    s.send().unwrap();
    assert_eq!((s.edits(), backlog(&s)), (vec![], vec![3]));
    let expected = [
        (
            "POST /rest/agile/1.0/board/5/issue".into(),
            json!({"issues": ["1", "2"]}),
        ),
        (
            "POST /rest/agile/1.0/backlog/5/issue".into(),
            json!({"issues": ["3"]}),
        ),
    ];
    assert_eq!(s.fake.writes(), expected);
    // Jira's own list replaces that.
    let store = &mut s.syncer.store;
    store.save_board(&team_board(vec![2]), &[]).unwrap();
    assert_eq!(backlog(&s), [2]);
    // Refused, so it stays where it was. And the last choice counts.
    s.add(2, on_board("5", true));
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.send().unwrap();
    assert_eq!((s.states(), backlog(&s)), (vec!["Refused"], vec![2]));
    s.add(2, on_board("5", true));
    s.add(2, on_board("5", false));
    assert_eq!((s.states(), backlog(&s)), (vec!["Waiting"], vec![2]));
}

/// With the fields of an epic, and `AB-1` in a space of this kind.
fn with_epic(simplified: bool) -> Setup {
    let mut s = many(2);
    let field = |id: &str, name: &str, custom: &str| {
        let custom = format!("com.pyxis.greenhopper.jira:{custom}");
        Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"clauseNames": [id], "schema": {"type": "string", "custom": custom}}),
        }
    };
    let fields = [
        field(COLOUR, "Issue color", "jsw-issue-color"),
        field(EPIC_STATUS, "Epic Status", "gh-epic-status"),
    ];
    s.syncer.store.save_references(&fields).unwrap();
    let mut project = s.fake.get_item(1)["fields"]["project"].clone();
    project["simplified"] = json!(simplified);
    s.fake.set_field(1, "project", project);
    s.fake.set_field(1, COLOUR, json!("blue"));
    let items = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    s
}

#[test]
fn epic_colour() {
    let mut s = with_epic(true);
    let change = s.syncer.store.epic_colour(1, "purple").unwrap().unwrap();
    assert!(
        matches!(&change, Change::Field { field, to, .. } if field == COLOUR && to == "purple")
    );
    s.add(1, change);
    s.send().unwrap();
    let body = json!({"fields": {COLOUR: "purple"}});
    assert_eq!(s.fake.writes(), [("PUT /rest/api/3/issue/1".into(), body)]);

    let mut s = with_epic(false);
    assert!(s.syncer.store.epic_colour(1, "pink").unwrap().is_none());
    let change = s.syncer.store.epic_colour(1, "dark_grey").unwrap().unwrap();
    assert_eq!(change.words(), "Colour: blue to dark grey");
    s.add(1, change);
    assert_eq!(s.shown(1).fields[COLOUR], "dark_grey");
    s.send().unwrap();
    let body = json!({"color": {"key": "color_1"}});
    let line = "POST /rest/agile/1.0/epic/1".to_string();
    assert_eq!((s.edits(), s.fake.writes()), (vec![], vec![(line, body)]));
    let in_jira = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    assert_eq!(in_jira.fields[COLOUR], "dark_grey");

    // Someone else chose another one.
    let change = s.syncer.store.epic_colour(1, "purple").unwrap().unwrap();
    s.add(1, change);
    s.fake.set_field(1, COLOUR, json!("teal"));
    s.send().unwrap();
    assert_eq!(s.states(), ["Conflict"]);
    let id = s.edits()[0].id;
    s.syncer.store.retry_edit(id, None).unwrap();
    s.send().unwrap();
    assert_eq!(
        (s.edits(), &s.shown(1).fields[COLOUR]),
        (vec![], &json!("purple"))
    );
}

#[test]
fn epic_is_done() {
    let mut s = with_epic(false);
    let both = Change::Epic {
        colour: Some(("blue".into(), "purple".into())),
        done: Some(true),
    };
    s.add(1, both);
    assert_eq!(s.edits().len(), 2);
    assert_eq!(s.shown(1).fields[EPIC_STATUS]["value"], "Done");
    assert_eq!(s.shown(1).fields[COLOUR], "purple");
    // Another colour doesn't touch the rest.
    let change = s.syncer.store.epic_colour(1, "dark_grey").unwrap().unwrap();
    s.add(1, change);
    s.send().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 2));
    let shown = s.shown(1).fields;
    assert_eq!(
        (&shown[EPIC_STATUS]["value"], &shown[COLOUR]),
        (&json!("Done"), &json!("dark_grey"))
    );
    let done = Some(false);
    s.add(1, Change::Epic { colour: None, done });
    assert!(s.shown(1).fields.get(EPIC_STATUS).is_none());
    s.send().unwrap();
    assert_eq!(s.edits(), []);
}

/// Dropping 50 stories with five sub-tasks each.
#[test]
#[ignore = "measures time, so run it in release"]
fn fifty_at_once_in_time() {
    let mut s = with_lists();
    let all = (1..=300).map(|id| {
        let mut item = item(id, TimeDelta::days(30));
        let fields = &mut item["fields"];
        fields["description"] = text(&"Some words about this work item. ".repeat(20));
        if id <= 50 {
            let subtasks = (0..5).map(|at| 51 + (id - 1) * 5 + at);
            let subtasks =
                subtasks.map(|id| json!({"id": id.to_string(), "key": format!("AB-{id}")}));
            fields["subtasks"] = json!(subtasks.collect::<Vec<_>>());
        } else {
            let parent = (id - 51) / 5 + 1;
            fields["issuetype"] = json!({"id": "9", "subtask": true});
            fields["parent"] = json!({"id": parent.to_string(), "key": format!("AB-{parent}")});
        }
        item
    });
    s.fake.set_items(all.collect());
    let ids: Vec<u64> = (1..=300).collect();
    let items = s.syncer.client.work_items(&ids).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    let mut index = Index::load(&s.syncer.store).unwrap();
    let start = Instant::now();
    let steps = (1..=50).flat_map(|id| [(id, into(4)), (id, rank(Place::After(60), "x"))]);
    chain(&mut s, steps);
    let saved = start.elapsed();
    let keys: Vec<String> = (1..=50).map(|id| format!("AB-{id}")).collect();
    index.reload(&s.syncer.store, &keys).unwrap();
    let time = start.elapsed();
    println!("dropped in {time:?}, of which {saved:?} to save");
    assert!(time.as_millis() < 100, "{time:?}");
}
