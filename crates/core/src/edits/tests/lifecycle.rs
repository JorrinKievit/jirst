//! Moving, archiving and deleting.

use serde_json::Map;

use super::*;
use crate::{model::RefKind, store::Viewed};

fn space(id: &str, key: &str) -> Value {
    json!({"id": id, "key": key, "name": key, "projectTypeKey": "software"})
}

fn work_type(id: &str, subtask: bool) -> Value {
    json!({"id": id, "name": format!("Type {id}"), "subtask": subtask})
}

fn move_to() -> MoveTo {
    MoveTo {
        space: space("2", "CD"),
        work_type: work_type("20", false),
        parent: None,
        statuses: Vec::new(),
        fields: Map::new(),
        task: None,
    }
}

fn delete_with(subtasks: &[u64]) -> Change {
    let subtasks = subtasks.iter().map(|id| (*id, format!("AB-{id}")));
    Change::Delete {
        subtasks: subtasks.collect(),
    }
}

fn below(id: u64, parent: u64, subtask: bool) -> Value {
    let mut item = item(id, TimeDelta::days(20));
    item["fields"]["issuetype"] = work_type(if subtask { "11" } else { "10" }, subtask);
    item["fields"]["status"] = status("1").json;
    item["fields"]["parent"] = json!({"id": parent.to_string(), "key": format!("AB-{parent}")});
    item
}

/// AB-1 has sub-task AB-4 and child AB-5.
fn family() -> Setup {
    let mut s = setup();
    let spaces = vec![space("1", "AB"), space("2", "CD")];
    s.fake.set_references(RefKind::Space, spaces);
    let types = vec![work_type("10", false), work_type("11", true)];
    s.fake.set_references(RefKind::WorkType, types);
    let statuses = (1..=4).map(|id| status(&id.to_string()).json);
    s.fake.set_references(RefKind::Status, statuses.collect());
    s.syncer.refresh_references().unwrap();
    for mut item in [s.fake.get_item(1), below(4, 1, true), below(5, 1, false)] {
        if item["id"] == "1" {
            item["fields"]["issuetype"] = work_type("10", false);
            item["fields"]["subtasks"] = json!([{"id": "4", "key": "AB-4"}]);
        }
        s.fake.put_item(item);
    }
    let all = s.syncer.client.work_items(&[1, 4, 5]).unwrap();
    s.syncer.store.save_work_items(&all).unwrap();
    s.fake.forget_requests();
    s.changed();
    s
}

impl Setup {
    fn seen(&self) -> Vec<u64> {
        let store = &self.syncer.store;
        let index = Index::load(store).unwrap();
        let mut ids: Vec<u64> = index.iter().map(|item| item.id).collect();
        ids.sort_unstable();
        ids
    }

    fn refused_add(&mut self, item: u64, change: Change) -> EditError {
        let store = &mut self.syncer.store;
        store.add_edit(item, change, Utc::now()).unwrap_err()
    }

    fn task(&self) -> Option<String> {
        self.edits().iter().find_map(|edit| match &edit.change {
            Change::Move(to) => to.task.clone(),
            _ => None,
        })
    }

    fn moves_sent(&self) -> usize {
        let writes = self.writes();
        writes.iter().filter(|it| it.contains("/bulk/")).count()
    }

    fn key(&self, id: u64) -> String {
        self.syncer.store.key_of(id).unwrap().unwrap()
    }
}

#[test]
fn each_shows_at_once() {
    let mut s = family();
    let mut index = Index::load(&s.syncer.store).unwrap();
    let mut to = move_to();
    to.statuses = vec![("1".into(), "3".into())];
    to.fields.insert("duedate".into(), json!("2027-01-02"));
    s.add(1, Change::Move(to));
    let shown = s.shown(1);
    assert_eq!((&*shown.key, &*shown.space_key), ("AB-1", "CD"));
    assert_eq!(shown.fields["project"]["key"], "CD");
    assert_eq!(shown.fields["issuetype"]["id"], "20");
    assert_eq!(shown.fields["status"]["name"], "Status 3");
    assert_eq!(shown.fields["duedate"], "2027-01-02");
    assert_eq!(s.shown(4).space_key, "CD");
    assert_eq!(s.shown(4).fields["issuetype"]["id"], "11");
    assert_eq!(s.shown(5).space_key, "AB", "only sub-tasks go along");

    for change in [Change::Archive, delete_with(&[4])] {
        let mut s = family();
        let is_delete = change != Change::Archive;
        s.add(1, change);
        assert_eq!(s.seen(), [2, 3, 5]);
        index.reload(&s.syncer.store, &["AB-1".into()]).unwrap();
        assert!(index.item(1).is_none() && index.item(4).is_none());
        let shown = s.syncer.store.work_item("AB-4").unwrap();
        assert_eq!(shown.is_none(), is_delete);
        // Search doesn't bring them back after a restart either.
        assert!(s.syncer.store.without_words().unwrap().is_empty());
        let id = s.edits()[0].id;
        assert!(s.syncer.store.discard_edit(id).unwrap());
        assert_eq!(s.seen(), [1, 2, 3, 4, 5]);
        assert!(s.syncer.store.without_words().unwrap().is_empty());
    }
}

#[test]
fn moves_with_its_subtasks() {
    let mut s = family();
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!((s.key(1), s.key(4)), ("CD-1".into(), "CD-4".into()));
    let changed = s.changed();
    for key in ["AB-1", "CD-1", "AB-4", "CD-4"] {
        assert!(changed.contains(key), "{key}");
    }
    let store = &s.syncer.store;
    let shown = store.work_item("CD-1").unwrap().unwrap();
    assert_eq!(shown.fields["issuetype"]["id"], "20");
    // Jira has it there already.
    let sent = s.moves_sent();
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.moves_sent()), (0, sent));
}

#[test]
fn move_survives_a_restart() {
    let mut s = family();
    s.fake.move_takes(2);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!((s.states(), s.moves_sent()), (vec!["Waiting"], 1));
    assert!(s.task().is_some() && s.edits()[0].is_moving());
    let id = s.edits()[0].id;
    assert!(!s.syncer.store.discard_edit(id).unwrap(), "too late");
    for item in [1, 4] {
        assert!(matches!(
            s.refused_add(item, say("Late")),
            EditError::Moving
        ));
    }
    s.restart();
    s.send_after(5).unwrap();
    assert!(s.task().is_some());
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.moves_sent()), (0, 1));
    assert_eq!(s.key(1), "CD-1");

    // The answer with the task is lost, and Jira did it.
    let mut s = family();
    s.fake.trouble(Trouble::LoseAfter);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!((s.states(), s.task()), (vec!["Waiting"], None));
    s.restart();
    s.send_after(30).unwrap();
    assert_eq!((s.edits().len(), s.moves_sent()), (0, 1));

    // Or Jira never got it.
    let mut s = family();
    s.fake.trouble(Trouble::LoseBefore);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    s.send_after(60).unwrap();
    assert_eq!((s.states(), s.moves_sent()), (vec!["Waiting"], 1));
    s.send_after(200).unwrap();
    assert_eq!((s.edits().len(), s.moves_sent()), (0, 2));

    // Jira forgot the task meanwhile.
    let mut s = family();
    s.fake.move_takes(1);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    s.fake.forget_moves(true);
    s.send_after(10).unwrap();
    s.send_after(200).unwrap();
    assert_eq!((s.edits().len(), s.moves_sent()), (0, 1));

    // It never finishes.
    let mut s = family();
    s.fake.move_takes(100);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    s.send_after(3700).unwrap();
    assert_eq!((s.states(), s.task()), (vec!["Refused"], None));
}

#[test]
fn move_waits_for_its_turn() {
    let mut s = family();
    s.add(1, say("Before"));
    s.add(4, say("Also before"));
    s.add(1, Change::Move(move_to()));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    assert_eq!(s.moves_sent(), 0, "the comment isn't there yet");
    s.send_after(200).unwrap();
    assert_eq!(s.edits(), []);
    let writes = s.writes();
    assert!(writes.last().unwrap().contains("/bulk/"), "{writes:?}");
    assert!(writes.iter().all(|it| !it.contains("AB-")), "by id");
    let there = s.fake.get_item(1);
    assert_eq!(there["key"], "CD-1");
    assert_eq!(texts(&there["fields"]), ["Old", "Before"]);

    // One that Jira refused doesn't hold it up.
    let mut s = family();
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.add(1, say("Refused"));
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!((s.states(), s.key(1)), (vec!["Refused"], "CD-1".into()));
}

#[test]
fn nothing_while_moving() {
    let mut s = family();
    s.add(1, Change::Move(move_to()));
    for (item, change) in [
        (1, say("Late")),
        (1, go("1", "2")),
        (1, delete_with(&[4])),
        (1, Change::Move(move_to())),
        (4, say("Late")),
    ] {
        assert!(matches!(s.refused_add(item, change), EditError::Moving));
    }
    s.add(5, say("A child that stays"));
    // Nor with the parent of a sub-task that goes elsewhere.
    let mut other = family();
    other.add(4, Change::Move(move_to()));
    for change in [delete_with(&[4]), Change::Archive, Change::Move(move_to())] {
        assert!(matches!(other.refused_add(1, change), EditError::Moving));
    }
    other.add(1, say("Fine"));
    // "Try again" doesn't get around that.
    let mut other = family();
    other.fake.trouble(Trouble::Refuse(403, "No"));
    other.add(1, delete_with(&[4]));
    other.send().unwrap();
    other.add(4, Change::Move(move_to()));
    let id = other.edits()[0].id;
    let result = other.syncer.store.retry_edit(id, None);
    assert!(matches!(result, Err(EditError::Moving)));
    let id = s.edits()[0].id;
    let store = &mut s.syncer.store;
    let steps = vec![
        Step {
            item: 2,
            change: Change::Move(move_to()),
            after: Vec::new(),
        },
        Step {
            item: 2,
            change: say("In the same chain"),
            after: Vec::new(),
        },
    ];
    let result = store.add_chain(steps, Utc::now());
    assert!(matches!(result, Err(EditError::Moving)));
    let result = store.add_after(id, say("Late"), Utc::now());
    assert!(matches!(result, Err(EditError::Moving)));
    assert!(store.discard_edit(id).unwrap());
    s.add(1, say("Allowed again"));
    s.add(4, say("Here too"));

    let mut s = family();
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    s.add(1, say("Allowed again"));
    // What was written since goes before a new try.
    let id = s.edits()[0].id;
    s.syncer.store.retry_edit(id, None).unwrap();
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert!(s.writes().last().unwrap().contains("/bulk/"));
}

#[test]
fn retry_waits_too() {
    let mut s = family();
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.add(1, say("Refused"));
    s.send().unwrap();
    s.fake.move_takes(1);
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    let id = s.edits()[0].id;
    let result = s.syncer.store.retry_edit(id, None);
    assert!(matches!(result, Err(EditError::Moving)));
}

#[test]
fn moved_partly() {
    let mut s = family();
    s.fake.fail_move(4, "Sub-task can't go there");
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.reason(), "Sub-task can't go there");
    assert_eq!((s.key(1), s.key(4)), ("CD-1".into(), "AB-4".into()));
    let shown = s.syncer.store.work_item("CD-1").unwrap().unwrap();
    assert_eq!(shown.space_key, "CD");
    assert_eq!(s.task(), None);
    // The sub-task isn't there, so this isn't done.
    s.fake
        .set_field(1, "subtasks", json!([{"id": "4", "key": "AB-4"}]));
    s.fake.fail_move(4, "Still not");
    let id = s.edits()[0].id;
    s.syncer.store.retry_edit(id, None).unwrap();
    s.send().unwrap();
    assert_eq!((s.reason(), s.moves_sent()), ("Still not".into(), 2));

    let mut s = family();
    s.fake.fail_move(1, "Not this one");
    s.add(1, Change::Move(move_to()));
    s.send().unwrap();
    assert_eq!(
        (s.reason(), s.key(1)),
        ("Not this one".into(), "AB-1".into())
    );
    assert_eq!(s.shown(1).space_key, "AB");
}

#[test]
fn other_status_in_the_new_space() {
    let mut s = family();
    let mut to = move_to();
    let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
    to.statuses = vec![pair("1", "3"), pair("2", "3")];
    let rich = text("Why");
    to.fields = serde_json::from_value(json!({
        "customfield_1": rich, "customfield_2": {"id": "7", "value": "Big"},
        "labels": ["a", "b"], "customfield_3": 5,
    }))
    .unwrap();
    s.add(1, Change::Move(to));
    s.send().unwrap();
    let body = &s.fake.writes()[0].1["targetToSourcesMapping"]["2,20"];
    assert_eq!(body["issueIdsOrKeys"], json!(["1"]));
    assert_eq!(body["inferStatusDefaults"], false);
    assert_eq!(
        body["targetStatus"],
        json!([{"statuses": {"3": ["1", "2"]}}])
    );
    let field = |kind: &str, value: Value| json!({"retain": false, "type": kind, "value": value});
    assert_eq!(
        body["targetMandatoryFields"],
        json!([{"fields": {
            "customfield_1": field("adf", rich), "customfield_2": field("raw", json!(["7"])),
            "labels": field("raw", json!(["a", "b"])), "customfield_3": field("raw", json!(["5"])),
        }}])
    );
    let shown = s.syncer.store.work_item("CD-1").unwrap().unwrap();
    assert_eq!(shown.fields["status"]["id"], "3");

    // Without anything to choose, Jira does it. As a sub-task it needs its parent.
    let mut s = family();
    let mut to = move_to();
    (to.work_type, to.parent) = (work_type("21", true), Some(3));
    s.add(2, Change::Move(to));
    assert_eq!(s.shown(2).fields["parent"]["key"], "AB-3");
    s.send().unwrap();
    let body = &s.fake.writes()[0].1["targetToSourcesMapping"]["2,21,3"];
    assert_eq!(body["inferStatusDefaults"], true);
    assert_eq!(body["inferFieldDefaults"], true);
    assert_eq!(s.edits(), []);
}

#[test]
fn delete_only_what_was_named() {
    let mut s = family();
    s.add(1, delete_with(&[4]));
    let mut other = below(6, 1, true);
    other["fields"]["status"] = status("1").json;
    s.fake.put_item(other);
    let both = json!([{"id": "4", "key": "AB-4"}, {"id": "6", "key": "AB-6"}]);
    s.fake.set_field(1, "subtasks", both);
    s.send().unwrap();
    assert_eq!((s.states(), s.writes().len()), (vec!["Conflict"], 0));
    let edit = s.edits().remove(0);
    let EditState::Conflict { theirs } = &edit.state else {
        panic!("no conflict");
    };
    let words = ("AB-4".to_string(), "AB-4, AB-6".to_string());
    assert_eq!(edit.change.both(theirs), Some(words));
    s.syncer.store.retry_edit(edit.id, None).unwrap();
    assert_eq!(s.edits()[0].change, delete_with(&[4, 6]));
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert!([1, 4, 6].iter().all(|id| !s.fake.has_item(*id)));
    let line = s.fake.requests();
    let line = line.iter().find(|it| it.starts_with("DELETE")).unwrap();
    assert!(line.ends_with("deleteSubtasks=true"));

    // One that is gone doesn't matter, and without any Jira itself has to refuse a new one.
    let mut s = family();
    s.fake.remove_item(4);
    s.fake.set_field(1, "subtasks", json!([]));
    s.add(1, delete_with(&[4]));
    s.fake.before_write(|fake| fake.put_item(below(6, 1, true)));
    s.send().unwrap();
    assert_eq!(s.reason(), "It has sub-tasks");
    assert!(s.fake.has_item(1) && s.fake.has_item(6));
    assert!(s.seen().contains(&1));
}

#[test]
fn delete_and_what_waits() {
    let mut s = family();
    s.add(1, say("Never mind"));
    s.add(4, say("Never mind"));
    s.add(2, say("Stays"));
    // As offline, or the comments would be there first.
    s.add(1, delete_with(&[4]));
    let delete = s.edits().pop().unwrap();
    s.fake.remove_item(1);
    s.fake.remove_item(4);
    let store = &mut s.syncer.store;
    store.claim_edit(delete.id).unwrap().unwrap();
    store.edit_arrived(delete.id).unwrap();
    s.syncer.fetch_sent(&[delete], Utc::now()).unwrap();
    let edits = s.edits();
    assert_eq!((edits.len(), edits[0].item), (1, 2));
    assert_eq!(s.seen(), [2, 3, 5]);
    assert_eq!(s.syncer.store.key_of(4).unwrap(), None);
    assert!(s.changed().contains("AB-4"));

    let mut s = family();
    s.fake.remove_item(2);
    s.add(2, delete_with(&[]));
    s.send().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 0));

    // A sub-task that someone gave another parent is still there, with what waits for it.
    let mut s = family();
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.add(4, say("Mine"));
    s.send().unwrap();
    let draft = Draft::Markdown("Also mine".into());
    let store = &mut s.syncer.store;
    store.set_draft(4, "comment", Some(&draft)).unwrap();
    s.fake
        .set_field(4, "parent", json!({"id": "2", "key": "AB-2"}));
    s.fake.set_field(1, "subtasks", json!([]));
    s.add(1, delete_with(&[4]));
    s.send().unwrap();
    assert!(!s.fake.has_item(1) && s.fake.has_item(4));
    assert_eq!((s.states(), s.seen()), (vec!["Refused"], vec![2, 3, 4, 5]));
    assert_eq!(s.shown(4).fields["parent"]["key"], "AB-2");
    let kept = s.syncer.store.draft(4, "comment").unwrap();
    assert_eq!(kept, Some(draft));

    // A dead token gives 404 too.
    let mut s = family();
    s.add(2, delete_with(&[]));
    s.fake.answer_as_anonymous(true);
    assert!(is_sign_in(s.send()));
    s.fake.answer_as_anonymous(false);
    assert_eq!(s.states(), ["Waiting"]);

    let mut s = family();
    s.fake.trouble(Trouble::Refuse(403, "Only an admin"));
    s.add(1, delete_with(&[4]));
    s.send().unwrap();
    assert_eq!(s.reason(), "Only an admin");
    assert_eq!(s.seen(), [1, 2, 3, 4, 5]);
    assert!(s.syncer.store.without_words().unwrap().is_empty());

    // The answer is lost.
    let mut s = family();
    s.fake.trouble(Trouble::LoseAfter);
    s.add(2, delete_with(&[]));
    s.send().unwrap();
    s.send_after(10).unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 1));
}

#[test]
fn children_of_a_deleted_parent() {
    let mut s = family();
    s.add(1, delete_with(&[4]));
    s.send().unwrap();
    assert!(s.shown(5).fields.get("parent").is_none());
    assert!(s.changed().contains("AB-5"));

    // Someone else does it.
    let mut s = family();
    s.fake.remove_item(1);
    s.fake.remove_item(4);
    s.fake.set_field_quietly(5, "parent", Value::Null);
    s.syncer.compare_ids().unwrap();
    assert_eq!(s.seen(), [2, 3, 5]);
    assert!(s.shown(5).fields.get("parent").is_none());
}

#[test]
fn archived_is_not_gone_for_good() {
    let mut s = family();
    let store = &mut s.syncer.store;
    store.view(&Viewed::Item(1), Utc::now()).unwrap();
    s.add(1, say("First"));
    s.add(1, Change::Archive);
    s.send().unwrap();
    assert_eq!((s.edits(), s.seen()), (vec![], vec![2, 3, 5]));
    assert_eq!(s.comments_in_jira(), ["Old", "First"]);
    assert_eq!(s.syncer.store.viewed().unwrap(), []);
    // Still there for who has its key, also after a look at what is gone.
    s.syncer.compare_ids().unwrap();
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.shown(1).fields["softArchived"]["isArchived"], true);
    assert_eq!(s.seen(), [2, 3, 5]);

    s.add(1, Change::Restore);
    assert_eq!(s.seen(), [1, 2, 3, 4, 5]);
    // Jira's search doesn't have it now, and a while after it came back.
    s.syncer.compare_ids().unwrap();
    assert_eq!(s.seen(), [1, 2, 3, 4, 5]);
    s.send().unwrap();
    assert_eq!((s.edits(), s.seen()), (vec![], vec![1, 2, 3, 4, 5]));
    let just_made = s.syncer.store.just_made(Utc::now()).unwrap();
    assert_eq!(just_made, HashSet::from([1, 4]));

    // What was changed after a try that failed goes first too.
    s.fake.trouble(Trouble::LoseBefore);
    s.add(1, Change::Archive);
    s.send().unwrap();
    s.add(1, say("Second"));
    s.send_after(10).unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(s.comments_in_jira(), ["Old", "First", "Second"]);
    s.add(1, Change::Restore);
    s.send().unwrap();

    // Restored before it's clear whether the archive arrived.
    for trouble in [Trouble::LoseBefore, Trouble::LoseAfter] {
        let mut s = family();
        s.fake.trouble(trouble);
        s.add(1, Change::Archive);
        s.send().unwrap();
        s.add(1, Change::Restore);
        assert_eq!(s.states(), ["Waiting", "Waiting"]);
        s.send_after(10).unwrap();
        assert_eq!(s.edits(), [], "{trouble:?}");
        assert_eq!(s.seen(), [1, 2, 3, 4, 5]);
        let there = s.fake.get_item(1);
        assert_eq!(there["fields"]["softArchived"]["isArchived"], false);
    }

    // One that didn't go yet is taken back, and Jira hears nothing of it.
    let writes = s.writes().len();
    s.add(1, Change::Archive);
    s.add(1, Change::Restore);
    assert_eq!((s.edits(), s.seen().len()), (vec![], 5));
    s.send().unwrap();
    assert_eq!(s.writes().len(), writes);

    let mut s = family();
    s.fake.trouble(Trouble::Refuse(403, "Not on this plan"));
    s.add(1, Change::Archive);
    s.send().unwrap();
    assert_eq!((s.reason(), s.seen().len()), ("Not on this plan".into(), 5));
}
