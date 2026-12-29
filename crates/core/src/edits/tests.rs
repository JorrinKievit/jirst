mod create;
mod fields;
mod files;
mod lifecycle;
mod moves;
mod rest;
mod service;

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_channel::Receiver;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use tempfile::TempDir;
use ureq::http::Method;

use super::*;
use crate::{
    api::{ApiError, Client},
    facts::Index,
    fake_jira::{ACCOUNT_ID, FakeJira, Trouble, comment, item},
    model::{Account, Credentials, Token},
    site::SiteUrl,
    store::{DbKey, Draft, Store},
    sync::{Command, SyncError, SyncEvent, SyncHandle, Syncer},
};

const RANK: &str = "customfield_10019";

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: Receiver<SyncEvent>,
    path: PathBuf,
    key: DbKey,
    _dir: TempDir,
}

fn account() -> Account {
    Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam Sample".into(),
    }
}

fn status(id: &str) -> StatusRef {
    StatusRef::of(&json!({"id": id, "name": format!("Status {id}")})).unwrap()
}

fn person(id: &str) -> Option<Person> {
    Some(Person {
        id: id.into(),
        name: id.into(),
        email: None,
    })
}

fn text(text: &str) -> Value {
    adf::from_markdown(text)
}

/// The move from status 1 to 2 has id `12`.
fn transition(id: &str, to: &str, has_form: bool) -> Value {
    json!({"id": id, "name": format!("Go to {to}"), "to": status(to).json, "hasScreen": has_form})
}

fn go(from: &str, to: &str) -> Change {
    fill_in(from, to, None)
}

fn fill_in(from: &str, to: &str, form: Option<Value>) -> Change {
    Change::Status {
        from: status(from),
        to: status(to),
        transition: format!("{from}{to}"),
        form,
    }
}

fn assign(from: Option<&str>, to: Option<&str>) -> Change {
    Change::Assignee {
        from: from.and_then(person),
        to: to.and_then(person),
    }
}

fn rank(place: Place, shown: &str) -> Change {
    Change::Rank {
        field: RANK.into(),
        place,
        shown: shown.into(),
    }
}

fn say(body: &str) -> Change {
    Change::AddComment {
        body: text(body),
        to_customer: false,
        reply_to: None,
    }
}

fn action() -> Change {
    Change::Action {
        transition: "11".into(),
        name: "Ping".into(),
        form: None,
    }
}

fn edit_comment(id: &str, from: &str, to: &str) -> Change {
    Change::EditComment {
        id: id.into(),
        from: text(from),
        to: text(to),
        to_customer: false,
    }
}

fn delete_comment(id: &str, from: &str) -> Change {
    Change::DeleteComment {
        id: id.into(),
        from: text(from),
    }
}

/// `AB-1` to `AB-3`, in status 1, with a comment "Old" that has id 7. Every move between
/// statuses 1 to 4 is allowed, and they have an action too.
fn setup() -> Setup {
    let fake = FakeJira::start();
    let items = (1..=3).map(|id| {
        let mut item = item(id, TimeDelta::days(30));
        item["fields"]["status"] = status("1").json;
        item["fields"][RANK] = json!(format!("0|i0000{id}:"));
        let old = comment("7", ACCOUNT_ID, text("Old"));
        item["fields"]["comment"] = json!({"comments": [old]});
        item
    });
    fake.set_items(items.collect());
    for from in 1..=4 {
        let moves = (1..=4).map(|to| transition(&format!("{from}{to}"), &to.to_string(), false));
        fake.set_transitions(&from.to_string(), moves.collect());
    }
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let store = Store::open(&path, &key).unwrap();
    let (sender, events) = async_channel::unbounded();
    let mut syncer = Syncer::new(fake.client(), store, account(), sender);
    // However busy this computer is, one round sends everything. Some tests make it stop.
    syncer.send_at_most = std::time::Duration::MAX;
    syncer.round().unwrap();
    fake.forget_requests();
    let s = Setup {
        fake,
        syncer,
        events,
        path,
        key,
        _dir: dir,
    };
    s.changed();
    s
}

impl Setup {
    fn add(&mut self, item: u64, change: Change) {
        let store = &mut self.syncer.store;
        store.add_edit(item, change, Utc::now()).unwrap();
    }

    fn send(&mut self) -> Result<(), SyncError> {
        self.send_after(0)
    }

    /// Sends as if this many seconds passed.
    fn send_after(&mut self, seconds: i64) -> Result<(), SyncError> {
        self.syncer.client.forget_wait();
        let now = Utc::now() + TimeDelta::seconds(seconds);
        self.syncer.send_edits(now)
    }

    fn edits(&self) -> Vec<Edit> {
        self.syncer.store.edits().unwrap()
    }

    /// The states of all edits, by name.
    fn states(&self) -> Vec<&'static str> {
        self.edits().iter().map(|edit| edit.state.name()).collect()
    }

    fn reason(&self) -> String {
        let edits = self.edits();
        let refused = edits.iter().find_map(|edit| match &edit.state {
            EditState::Refused { reason } => Some(reason.clone()),
            _ => None,
        });
        refused.expect("nothing is refused")
    }

    fn shown(&self, id: u64) -> WorkItem {
        let item = self.syncer.store.work_item(&format!("AB-{id}")).unwrap();
        item.unwrap()
    }

    fn status(&self) -> String {
        status_of(&self.syncer.store)
    }

    /// The texts of the comments on AB-1, as people see them.
    fn comments(&self) -> Vec<String> {
        texts(&self.shown(1).fields)
    }

    fn comments_in_jira(&self) -> Vec<String> {
        texts(&self.fake.get_item(1)["fields"])
    }

    /// The paths of the requests that wanted to change something.
    fn writes(&self) -> Vec<String> {
        self.fake
            .writes()
            .into_iter()
            .map(|(line, _)| line)
            .collect()
    }

    /// The keys that the screen was told about.
    fn changed(&self) -> HashSet<String> {
        let events = std::iter::from_fn(|| self.events.try_recv().ok());
        let keys = events.filter_map(|event| match event {
            SyncEvent::WorkItemsChanged { keys } => Some(keys),
            _ => None,
        });
        keys.flatten().collect()
    }

    /// Stops halfway and starts again from what is on disk.
    fn restart(&mut self) {
        let store = Store::open(&self.path, &self.key).unwrap();
        let (sender, events) = async_channel::unbounded();
        self.syncer = Syncer::new(self.fake.client(), store, account(), sender);
        self.events = events;
    }
}

fn status_of(store: &Store) -> String {
    let item = store.work_item("AB-1").unwrap().unwrap();
    item.fields["status"]["id"].as_str().unwrap().into()
}

fn texts(fields: &Value) -> Vec<String> {
    let comments = fields["comment"]["comments"].as_array().unwrap();
    comments.iter().map(|it| adf::plain(&it["body"])).collect()
}

fn is_sign_in(result: Result<(), SyncError>) -> bool {
    matches!(result, Err(SyncError::Api(ApiError::SignIn)))
}

fn fact(store: &Store, field: &str) -> String {
    let facts = store.facts("AB-1").unwrap().unwrap();
    facts.first(field).unwrap().id.to_string()
}

// The store.

#[test]
fn edit_shows_at_once() {
    let mut s = setup();
    let mut index = Index::load(&s.syncer.store).unwrap();
    s.add(1, go("1", "2"));
    s.add(1, assign(None, Some("kim")));
    let store = &s.syncer.store;
    index.reload(store, &["AB-1".into()]).unwrap();
    let in_index = index.item(1).unwrap().first("status").unwrap();
    assert_eq!(
        (status_of(store), fact(store, "status")),
        ("2".into(), "2".into())
    );
    assert_eq!(
        (&*in_index.id, fact(store, "assignee")),
        ("2", "kim".into())
    );
    let all = store.work_items().unwrap();
    let ours = all.iter().find(|item| item.id == 1).unwrap();
    assert_eq!(ours.fields["status"]["id"], "2");
    let jira = store.work_item_in_jira(1).unwrap().unwrap();
    assert_eq!(jira.fields["status"]["id"], "1");
    assert!(jira.fields.get("assignee").is_none());
}

#[test]
fn every_kind_shows() {
    let mut s = setup();
    s.add(1, rank(Place::Before(3), "0|i00002i"));
    s.add(1, say("New"));
    assert_eq!(s.shown(1).fields[RANK], "0|i00002i");
    assert_eq!(s.comments(), ["Old", "New"]);
    let new = s.shown(1).fields["comment"]["comments"][1].clone();
    assert_eq!(new["id"], format!("edit-{}", s.edits()[1].id));
    assert_eq!(new["author"]["displayName"], "Sam Sample");
    assert_eq!(s.shown(1).fields["comment"]["total"], 2);
    s.add(1, edit_comment("7", "Old", "Better"));
    assert_eq!(s.comments(), ["Better", "New"]);
    s.add(1, delete_comment("7", "Better"));
    assert_eq!(s.comments(), ["New"]);
}

/// Filters go by this date, such as the one for parents that were finished a while ago.
#[test]
fn new_category_has_its_date() {
    let mut s = setup();
    let category = |status: &mut StatusRef, key: &str| {
        status.json["statusCategory"] = json!({"key": key});
    };
    let store = &mut s.syncer.store;
    let mut item = store.work_item("AB-1").unwrap().unwrap();
    item.fields["status"]["statusCategory"] = json!({"key": "new"});
    item.fields["statuscategorychangedate"] = json!("2020-01-01T10:00:00.000+0000");
    store.save_work_items(&[item]).unwrap();
    let mut moved_to = |to: &str, key: &str| {
        let mut change = go("1", to);
        if let Change::Status { from, to, .. } = &mut change {
            category(from, "new");
            category(to, key);
        }
        store.add_edit(1, change, Utc::now()).unwrap();
        let item = store.work_item("AB-1").unwrap().unwrap();
        item.fields["statuscategorychangedate"].as_str().unwrap()[..4].to_string()
    };
    assert_eq!(moved_to("2", "new"), "2020");
    assert_ne!(moved_to("3", "done"), "2020");
}

#[test]
fn edit_counts_as_a_change() {
    let mut s = setup();
    let before = s.shown(1).updated;
    assert!(before < Utc::now() - TimeDelta::days(29));
    let made = DateTime::from_timestamp_millis(Utc::now().timestamp_millis()).unwrap();
    let store = &mut s.syncer.store;
    store.add_edit(1, go("1", "2"), made).unwrap();
    assert_eq!(s.shown(1).updated, made);
    let facts = s.syncer.store.facts("AB-1").unwrap().unwrap();
    assert!(facts.get("updated") == Some(&crate::facts::Fact::Time(made)));
    // Not one from before the last change.
    let old = before - TimeDelta::days(1);
    let store = &mut s.syncer.store;
    store.add_edit(2, go("1", "2"), old).unwrap();
    assert!(s.shown(2).updated > old);
}

#[test]
fn newer_version_keeps_the_edit() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.fake.set_field(1, "summary", json!("Someone else's"));
    let newer = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&newer).unwrap();
    assert_eq!(s.shown(1).fields["summary"], "Someone else's");
    assert_eq!(
        (s.status(), fact(&s.syncer.store, "status")),
        ("2".into(), "2".into())
    );
    assert_eq!(s.edits()[0].summary, "Someone else's");
}

#[test]
fn sync_compares_with_jira() {
    let mut s = setup();
    s.add(1, action());
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    assert_eq!(s.states(), ["Unsure"], "so it stays on the work item");
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.changed(), HashSet::from(["AB-1".into()]));
    // Jira gives the same version again.
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.changed(), HashSet::new());
}

#[test]
fn one_edit_per_field() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, go("2", "3"));
    s.add(1, assign(None, Some("kim")));
    let edits = s.edits();
    assert_eq!(edits.len(), 2);
    let Change::Status { from, to, .. } = &edits[0].change else {
        panic!("not a status");
    };
    assert_eq!((&*from.id, &*to.id), ("1", "3"));
    s.add(1, go("3", "1"));
    s.add(1, assign(Some("kim"), None));
    assert_eq!(s.edits(), []);
    assert_eq!(fact(&s.syncer.store, "status"), "1");
    s.add(1, go("1", "1"));
    assert_eq!(s.edits(), []);

    // Not while Jira can have it.
    for state in [EditState::Sending, EditState::Sent, EditState::Waiting] {
        let mut s = setup();
        s.add(1, go("1", "2"));
        let id = s.edits()[0].id;
        let store = &mut s.syncer.store;
        store.claim_edit(id).unwrap().unwrap();
        store.trying_edit(id, Utc::now()).unwrap();
        match state {
            EditState::Sent => store.edit_arrived(id).unwrap(),
            EditState::Waiting => store.release_edit(id).unwrap(),
            _ => {}
        }
        s.add(1, go("2", "1"));
        assert_eq!((s.states().len(), s.status()), (2, "1".into()), "{state:?}");
    }

    let mut s = setup();
    s.add(1, action());
    s.add(1, action());
    s.add(1, rank(Place::Before(2), "a"));
    s.add(3, rank(Place::Before(1), "b"));
    s.add(1, rank(Place::Before(3), "c"));
    assert_eq!(s.edits().len(), 5);
}

#[test]
fn action_replaces_a_refused_one() {
    let mut s = setup();
    let action = || Change::Action {
        transition: "9".into(),
        name: "Remind".into(),
        form: Some(json!({"resolution": {"id": "1"}})),
    };
    let store = &mut s.syncer.store;
    store
        .add_move(1, action(), Some(say("Because")), Utc::now())
        .unwrap();
    let id = store.edits().unwrap()[0].id;
    let reason = "No".into();
    let state = EditState::Refused { reason };
    store.set_edit_state(id, state, false, None).unwrap();
    // The next form has the answers and the comment.
    store.add_edit(1, action(), Utc::now()).unwrap();
    assert_eq!(s.states(), ["Waiting"]);
}

#[test]
fn new_choice_replaces_a_refused_one() {
    let refused = |form: Option<Value>, comment: Option<&str>| {
        let mut s = setup();
        let store = &mut s.syncer.store;
        let change = fill_in("1", "2", form);
        store
            .add_move(1, change, comment.map(say), Utc::now())
            .unwrap();
        s.fake.trouble(Trouble::Refuse(400, "No"));
        s.send().unwrap();
        s
    };
    let form = || Some(json!({"resolution": {"id": "1"}}));
    // Nothing was typed.
    let mut s = refused(None, None);
    s.add(1, go("1", "3"));
    assert_eq!(s.states(), ["Waiting"]);
    // The next form has it.
    let mut s = refused(form(), Some("Because"));
    assert_eq!(s.states(), ["Refused", "Refused"]);
    s.add(1, fill_in("1", "3", form()));
    assert_eq!(s.states(), ["Waiting"]);
    // There is no next form.
    let mut s = refused(form(), Some("Because"));
    s.add(1, go("1", "3"));
    assert_eq!(s.states(), ["Refused", "Refused", "Waiting"]);
    assert_eq!(s.status(), "3");
}

#[test]
fn refused_edit_is_undone() {
    let mut s = setup();
    s.add(1, say("A long story"));
    s.fake.trouble(Trouble::Refuse(400, "Too long"));
    s.send().unwrap();
    assert_eq!(s.comments(), ["Old"]);
    let edits = s.edits();
    assert_eq!(s.reason(), "Too long");
    assert!(
        matches!(&edits[0].change, Change::AddComment { body, .. } if *body == text("A long story"))
    );

    for state in [
        EditState::Waiting,
        EditState::Sending,
        EditState::Sent,
        EditState::Conflict { theirs: json!({}) },
        EditState::NeedsForm,
    ] {
        let mut s = setup();
        s.add(1, go("1", "2"));
        let mut item = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
        let mut edits = s.edits();
        edits[0].state = state;
        let (db, me) = (&s.syncer.store.db, person("me").unwrap());
        apply(db, &mut item, &edits, &me, &WorkTime::default()).unwrap();
        assert_eq!(item.fields["status"]["id"], "2");
    }
}

#[test]
fn discard_while_sending() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    assert!(!s.syncer.store.discard_edit(id).unwrap());
    s.syncer.store.retry_edit(id, None).unwrap();
    s.syncer.store.edit_arrived(id).unwrap();
    assert!(!s.syncer.store.discard_edit(id).unwrap());
    assert_eq!((s.states(), s.status()), (vec!["Sent"], "2".into()));

    let mut s = setup();
    s.add(1, go("1", "2"));
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.syncer.store.trying_edit(id, Utc::now()).unwrap();
    s.syncer.store.release_edit(id).unwrap();
    assert!(s.edits()[0].may_have_arrived);
    assert!(s.syncer.store.discard_edit(id).unwrap());
    assert_eq!((s.edits().len(), s.status()), (0, "1".into()));
    assert_eq!(fact(&s.syncer.store, "status"), "1");
}

#[test]
fn comment_that_isnt_sent_yet() {
    let mut s = setup();
    s.add(1, say("First"));
    let id = s.edits()[0].id;
    let own = format!("edit-{id}");
    s.add(1, edit_comment(&own, "First", "Second"));
    assert_eq!(
        (s.edits().len(), s.comments()),
        (1, vec!["Old".into(), "Second".into()])
    );
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    for change in [
        edit_comment(&own, "Second", "Third"),
        delete_comment(&own, "Second"),
    ] {
        let error = s.syncer.store.add_edit(1, change, Utc::now());
        assert!(matches!(error, Err(EditError::BeingSent)));
    }
    s.syncer.store.release_edit(id).unwrap();
    s.add(1, delete_comment(&own, "Second"));
    assert_eq!((s.edits(), s.comments()), (vec![], vec!["Old".into()]));
}

fn answer(to: &str, body: &str) -> Change {
    Change::AddComment {
        body: text(body),
        to_customer: false,
        reply_to: Some(to.into()),
    }
}

#[test]
fn reply_in_a_thread() {
    let mut s = setup();
    let parents = |s: &Setup| -> Vec<Value> {
        let item = s.fake.get_item(1);
        let all = item["fields"]["comment"]["comments"].as_array().unwrap();
        all.iter().map(|it| it["parentId"].clone()).collect()
    };
    s.add(1, answer("7", "One"));
    let own = format!("edit-{}", s.edits()[0].id);
    assert_eq!(s.shown(1).fields["comment"]["comments"][1]["parentId"], "7");
    // It stays an answer when someone changes it before it goes.
    s.add(1, edit_comment(&own, "One", "Two"));
    s.send().unwrap();
    assert_eq!(parents(&s), [Value::Null, json!(7)]);

    // Jira has threads of one level.
    let item = s.fake.get_item(1);
    let reply = item["fields"]["comment"]["comments"][1]["id"].clone();
    s.add(1, answer(reply.as_str().unwrap(), "Three"));
    // The comment can be gone. The answer isn't.
    s.add(1, answer("99", "Four"));
    s.send().unwrap();
    s.send_after(400).unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(parents(&s), [Value::Null, json!(7), json!(7), Value::Null]);
    assert_eq!(s.comments_in_jira(), ["Old", "Two", "Three", "Four"]);
}

#[test]
fn edits_survive() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(2, say("Hello"));
    let moves = [Transition::of(&transition("12", "2", true)).unwrap()];
    let store = &mut s.syncer.store;
    store.save_transitions(1, "1", &moves).unwrap();
    let draft = Draft::Markdown("Still wri".into());
    store.set_draft(1, "comment", Some(&draft)).unwrap();
    let before = s.edits();
    s.restart();
    let store = &mut s.syncer.store;
    assert_eq!(store.edits().unwrap(), before);
    assert_eq!(store.transitions(1).unwrap().as_deref(), Some(&moves[..]));
    assert_eq!(store.draft(1, "comment").unwrap(), Some(draft));
    store.set_draft(1, "comment", None).unwrap();
    assert_eq!(store.draft(1, "comment").unwrap(), None);

    store.remove_work_items(&[1, 2]).unwrap();
    assert_eq!(store.edits().unwrap(), before);
    let error = store.add_edit(1, go("1", "3"), Utc::now());
    assert!(matches!(error, Err(EditError::Gone)));
    // It becomes visible again.
    let back = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&back).unwrap();
    assert_eq!(s.status(), "2");
}

#[test]
fn two_writers() {
    let s = setup();
    let (path, key) = (s.path.clone(), s.key.clone());
    let app = std::thread::spawn(move || {
        let mut store = Store::open(&path, &key).unwrap();
        for _ in 0..200 {
            store.add_edit(2, action(), Utc::now()).unwrap();
        }
    });
    let mut store = s.syncer.store;
    let mut item = store.work_item_in_jira(1).unwrap().unwrap();
    for _ in 0..200 {
        item.updated += TimeDelta::seconds(1);
        store.save_work_items(&[item.clone()]).unwrap();
    }
    app.join().unwrap();
    assert_eq!(store.edits().unwrap().len(), 200);
}

#[test]
fn transitions_belong_to_a_status() {
    let mut s = setup();
    assert_eq!(s.syncer.store.transitions(1).unwrap(), None);
    let mut looped = transition("11", "1", false);
    looped["isLooped"] = json!(true);
    let moves = [looped, transition("12", "2", true)];
    let moves = moves.map(|it| Transition::of(&it).unwrap());
    assert!(moves[0].looped && !moves[1].looped && moves[1].has_form);
    s.syncer.store.save_transitions(1, "1", &moves).unwrap();
    s.add(1, go("1", "2"));
    let stored = s.syncer.store.transitions(1).unwrap();
    assert_eq!(stored.as_deref(), Some(&moves[..]));
    s.send().unwrap();
    assert_eq!(s.syncer.store.transitions(1).unwrap(), None);
}

#[test]
fn texts_never_in_debug() {
    let mut s = setup();
    s.add(1, say("Secret"));
    s.add(1, assign(None, Some("kim")));
    let mut edit = s.edits().remove(0);
    edit.summary = "Secret".into();
    edit.state = refused_with("Secret");
    let name = Person {
        id: "1".into(),
        name: "Secret".into(),
        email: Some("Secret".into()),
    };
    let debug = format!("{edit:?} {name:?} {:?}", edit.change);
    assert!(!debug.contains("Secret"), "{debug}");
    assert!(debug.contains("AB-1"), "{debug}");
}

fn refused_with(reason: &str) -> EditState {
    EditState::Refused {
        reason: reason.into(),
    }
}

// Sending.

#[test]
fn sends_each_kind() {
    let issue = "/rest/api/3/issue/1";
    let form = json!({"resolution": {"id": "5"}});
    for (change, request, body) in [
        (
            go("1", "2"),
            format!("POST {issue}/transitions"),
            json!({"transition": {"id": "12"}}),
        ),
        (
            fill_in("1", "2", Some(form.clone())),
            format!("POST {issue}/transitions"),
            json!({"transition": {"id": "12"}, "fields": form}),
        ),
        (
            action(),
            format!("POST {issue}/transitions"),
            json!({"transition": {"id": "11"}}),
        ),
        (
            assign(None, Some("kim")),
            format!("PUT {issue}/assignee"),
            json!({"accountId": "kim"}),
        ),
        (
            rank(Place::Before(3), "x"),
            "PUT /rest/agile/1.0/issue/rank".into(),
            json!({"issues": ["1"], "rankBeforeIssue": "3", "rankCustomFieldId": 10019}),
        ),
        (
            rank(Place::After(2), "x"),
            "PUT /rest/agile/1.0/issue/rank".into(),
            json!({"issues": ["1"], "rankAfterIssue": "2", "rankCustomFieldId": 10019}),
        ),
        (
            edit_comment("7", "Old", "New"),
            format!("PUT {issue}/comment/7"),
            json!({"body": text("New")}),
        ),
        (
            delete_comment("7", "Old"),
            format!("DELETE {issue}/comment/7"),
            Value::Null,
        ),
    ] {
        let mut s = setup();
        s.add(1, change);
        s.send().unwrap();
        assert_eq!(s.fake.writes(), [(request, body)]);
        assert_eq!(s.edits(), []);
        assert_eq!(s.changed(), HashSet::from(["AB-1".into()]));
        let jira = s.syncer.client.work_items(&[1]).unwrap().remove(0);
        assert!(s.shown(1) == jira);
        assert!(s.shown(1).updated > Utc::now() - TimeDelta::minutes(1));
    }
    let mut s = setup();
    s.add(1, say("New"));
    let marker = s.edits()[0].marker.clone();
    assert_eq!(marker.len(), 32);
    s.send().unwrap();
    let (request, body) = s.fake.writes().remove(0);
    assert_eq!(request, format!("POST {issue}/comment"));
    let property = json!([{"key": "jirst.edit", "value": {"id": marker}}]);
    assert_eq!(body, json!({"body": text("New"), "properties": property}));
    assert_eq!(
        (s.edits().len(), s.comments()),
        (0, vec!["Old".into(), "New".into()])
    );

    // Nobody any more.
    let mut s = setup();
    s.fake.set_field(1, "assignee", json!({"accountId": "kim"}));
    s.add(1, assign(Some("kim"), None));
    s.send().unwrap();
    assert_eq!(s.fake.writes()[0].1, json!({"accountId": null}));
    assert!(s.shown(1).fields.get("assignee").is_none());
}

#[test]
fn nothing_flickers() {
    let mut s = setup();
    let done = Arc::new(AtomicBool::new(false));
    s.add(1, go("1", "2"));
    s.add(1, say("New"));
    let reader = std::thread::spawn({
        let (done, store) = (done.clone(), Store::open(&s.path, &s.key).unwrap());
        move || {
            let mut reads = 0;
            while !done.load(Ordering::Relaxed) {
                let item = store.work_item("AB-1").unwrap().unwrap();
                assert_eq!(item.fields["status"]["id"], "2");
                assert_eq!(texts(&item.fields), ["Old", "New"]);
                assert_eq!(fact(&store, "status"), "2");
                reads += 1;
            }
            reads
        }
    });
    s.send().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    done.store(true, Ordering::Relaxed);
    assert!(reader.join().unwrap() > 10);
    assert_eq!(s.edits(), []);
}

#[test]
fn conflict() {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    for (change, field, theirs) in [
        (go("1", "2"), "status", status("3").json),
        (assign(None, Some("lee")), "assignee", kim),
        (edit_comment("7", "Old", "Ours"), "comment", text("Theirs")),
        (delete_comment("7", "Old"), "comment", text("Theirs")),
    ] {
        let mut s = setup();
        let value = match field {
            "comment" => json!({"comments": [comment("7", ACCOUNT_ID, theirs.clone())]}),
            _ => theirs.clone(),
        };
        s.fake.set_field(1, field, value);
        s.add(1, change.clone());
        s.changed();
        s.send().unwrap();
        assert_eq!(s.writes(), Vec::<String>::new());
        let edit = s.edits().remove(0);
        let expected = EditState::Conflict { theirs };
        assert!(edit.state == expected, "{:?}", edit.state);
        assert_eq!(s.changed(), HashSet::from(["AB-1".into()]));
        // It waits for the person, however often sync comes by.
        s.send_after(1000).unwrap();
        assert_eq!((s.states(), s.writes().len()), (vec!["Conflict"], 0));

        s.syncer.store.retry_edit(edit.id, None).unwrap();
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 1), "keep mine");
    }
    let mut s = setup();
    s.fake.set_field(1, "status", status("3").json);
    s.add(1, go("1", "2"));
    s.send().unwrap();
    // Another choice starts from what Jira has now, and theirs leaves nothing to do.
    s.add(1, go("2", "3"));
    assert_eq!(s.edits(), []);
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.status(), "3");
}

#[test]
fn already_done() {
    let mut s = setup();
    s.fake.set_field(1, "status", status("2").json);
    s.add(1, go("1", "2"));
    s.send().unwrap();
    assert_eq!(
        (s.edits().len(), s.writes().len(), s.status()),
        (0, 0, "2".into())
    );

    // What was filled in isn't in Jira.
    let mut s = setup();
    s.fake.set_field(1, "status", status("2").json);
    let form = Some(json!({"resolution": {"id": "5"}}));
    s.add(1, fill_in("1", "2", form.clone()));
    s.send().unwrap();
    assert_eq!(s.writes().len(), 0);
    let reason = "It already has this status, so what you filled in wasn't sent";
    assert_eq!(s.reason(), reason);

    // Unless it was ours that arrived.
    let mut s = setup();
    s.add(1, fill_in("1", "2", form));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    assert!(s.edits()[0].may_have_arrived);
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn action_is_always_sent() {
    let mut s = setup();
    s.add(1, action());
    s.send().unwrap();
    assert_eq!((s.writes().len(), s.edits().len()), (1, 0));

    for trouble in [
        Trouble::LoseAfter,
        Trouble::LoseBefore,
        Trouble::DoAndAnswer(504),
        Trouble::DoAndAnswer(302),
    ] {
        let mut s = setup();
        s.add(1, action());
        s.fake.trouble(trouble);
        s.send().unwrap();
        s.send_after(1000).unwrap();
        assert_eq!(
            (s.states(), s.writes().len()),
            (vec!["Unsure"], 1),
            "{trouble:?}"
        );
        let id = s.edits()[0].id;
        s.syncer.store.retry_edit(id, None).unwrap();
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 2));
    }

    // A restart halfway.
    let mut s = setup();
    s.add(1, action());
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.syncer.store.trying_edit(id, Utc::now()).unwrap();
    s.restart();
    s.send().unwrap();
    assert_eq!((s.states(), s.writes().len()), (vec!["Unsure"], 0));
    assert!(s.syncer.store.discard_edit(id).unwrap());

    // Jira didn't do these.
    for status in [429, 409] {
        let mut s = setup();
        s.add(1, action());
        s.fake.trouble(Trouble::Refuse(status, "Busy"));
        let _ = s.send();
        assert_eq!(s.states(), ["Waiting"]);
        s.send_after(60).unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 2));
    }
}

fn move_with_comment(s: &mut Setup) -> i64 {
    let store = &mut s.syncer.store;
    let form = Some(json!({"resolution": {"id": "5"}}));
    store
        .add_move(1, fill_in("1", "2", form), Some(say("Because")), Utc::now())
        .unwrap();
    s.edits()[0].id
}

#[test]
fn comment_after_the_move() {
    let mut s = setup();
    move_with_comment(&mut s);
    assert_eq!(s.comments(), ["Old", "Because"]);
    s.send().unwrap();
    let last = s.writes();
    assert!(last[0].ends_with("/transitions") && last[1].ends_with("/comment"));
    assert_eq!(s.edits(), []);

    // While the move waits, so does the comment.
    let mut s = setup();
    let id = move_with_comment(&mut s);
    s.fake.trouble(Trouble::DoAndAnswer(500));
    s.fake.break_path(Some(("transitions", 500)));
    s.send().unwrap();
    assert_eq!(
        (s.states(), s.writes().len()),
        (vec!["Waiting", "Waiting"], 1)
    );
    s.fake.break_path(None);
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.send_after(10).unwrap();
    assert_eq!(s.states(), ["Refused", "Refused"]);
    let reason = s.edits()[1].state.clone();
    assert!(reason == refused_with("The move didn't go through"));
    // Trying again takes it along.
    s.syncer.store.retry_edit(id, None).unwrap();
    assert_eq!(s.states(), ["Waiting", "Waiting"]);
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.comments_in_jira().len()), (0, 2));

    // Taken back in both ways.
    for discard in [true, false] {
        let mut s = setup();
        let id = move_with_comment(&mut s);
        match discard {
            true => assert!(s.syncer.store.discard_edit(id).unwrap()),
            false => s.add(1, go("2", "1")),
        }
        assert_eq!(s.states(), ["Refused"]);
        s.send().unwrap();
        assert_eq!(s.writes().len(), 0);
        // It can still go by itself.
        let id = s.edits()[0].id;
        s.syncer.store.retry_edit(id, None).unwrap();
        s.send().unwrap();
        assert_eq!(s.comments_in_jira(), ["Old", "Because"]);
    }

    // An action that is done according to the person.
    let mut s = setup();
    let store = &mut s.syncer.store;
    store
        .add_move(1, action(), Some(say("Because")), Utc::now())
        .unwrap();
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    assert_eq!(s.states(), ["Unsure", "Waiting"]);
    let id = s.edits()[0].id;
    assert!(s.syncer.store.discard_edit(id).unwrap());
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.comments_in_jira().len()), (0, 2));
}

#[test]
fn move_and_comment_together() {
    let mut s = setup();
    let fail = "CREATE TRIGGER full BEFORE INSERT ON edit WHEN NEW.change LIKE '%AddComment%'
                BEGIN SELECT raise(ABORT, 'disk is full'); END";
    s.syncer.store.db.execute_batch(fail).unwrap();
    let store = &mut s.syncer.store;
    let result = store.add_move(1, go("1", "2"), Some(say("Because")), Utc::now());
    assert!(matches!(result, Err(EditError::Store(_))));
    assert_eq!((s.edits().len(), s.status()), (0, "1".into()));
    s.syncer
        .store
        .db
        .execute_batch("DROP TRIGGER full")
        .unwrap();
    move_with_comment(&mut s);
    s.restart();
    assert_eq!(s.edits().len(), 2);
}

#[test]
fn different_fields_never_conflict() {
    let mut s = setup();
    s.fake.set_field(
        1,
        "assignee",
        json!({"accountId": "kim", "displayName": "Kim"}),
    );
    s.add(1, go("1", "2"));
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(s.status(), "2");
    assert_eq!(s.shown(1).fields["assignee"]["accountId"], "kim");
}

#[test]
fn transition_by_status() {
    let mut s = setup();
    let others = vec![transition("88", "2", true), transition("99", "2", false)];
    s.fake.set_transitions("1", others);
    s.add(1, go("1", "2"));
    s.send().unwrap();
    assert_eq!(s.fake.writes()[0].1["transition"]["id"], "99");
    assert_eq!(s.edits(), []);

    let mut s = setup();
    // The same id leads somewhere else now.
    s.fake
        .set_transitions("1", vec![transition("12", "3", false)]);
    s.add(1, go("1", "2"));
    s.send().unwrap();
    assert_eq!(s.reason(), "Jira doesn't allow this move any more");
    assert_eq!((s.writes().len(), s.status()), (0, "1".into()));

    // What was filled in doesn't disappear without a word.
    let mut s = setup();
    s.fake
        .set_transitions("1", vec![transition("99", "2", false)]);
    let form = Some(json!({"resolution": {"id": "5"}}));
    s.add(1, fill_in("1", "2", form));
    s.send().unwrap();
    assert_eq!((s.states(), s.writes().len()), (vec!["Refused"], 0));
}

#[test]
fn form_turns_up_later() {
    // On the transition that was chosen, and on the only other one.
    for id in ["12", "88"] {
        let mut s = setup();
        s.fake.set_transitions("1", vec![transition(id, "2", true)]);
        s.add(1, go("1", "2"));
        s.send().unwrap();
        assert_eq!((s.states(), s.writes().len()), (vec!["NeedsForm"], 0));
        let edit = s.edits().remove(0);
        assert!(matches!(&edit.change, Change::Status { transition, .. } if transition == id));
        let form = json!({"resolution": {"id": "5"}});
        s.syncer
            .store
            .retry_edit(edit.id, Some(form.clone()))
            .unwrap();
        s.send().unwrap();
        assert_eq!(s.fake.writes()[0].1["fields"], form);
        assert_eq!(s.edits(), []);
    }
}

#[test]
fn refused_with_reason() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, assign(None, Some("kim")));
    s.fake.trouble(Trouble::Refuse(400, "Set a due date first"));
    s.send().unwrap();
    assert_eq!(
        (s.states(), s.reason()),
        (vec!["Refused"], "Set a due date first".into())
    );
    assert_eq!(
        (s.status(), fact(&s.syncer.store, "status")),
        ("1".into(), "1".into())
    );
    assert_eq!(s.fake.get_item(1)["fields"]["assignee"]["accountId"], "kim");
    assert!(s.changed().contains("AB-1"));
}

#[test]
fn dead_token_refuses_nothing() {
    let mut s = setup();
    let all = [
        go("1", "2"),
        assign(None, Some("kim")),
        rank(Place::Before(2), "x"),
        say("New"),
        delete_comment("7", "Old"),
        action(),
    ];
    for change in all {
        let mut one = setup();
        one.add(1, change.clone());
        let before = one.edits();
        one.fake.set_token_valid(false);
        assert!(is_sign_in(one.send()), "{change:?}");
        let mut after = one.edits();
        // Except when it was last tried.
        (after[0].first_try, after[0].last_try) = (None, None);
        assert_eq!(after, before);
        s.add(1, change);
    }
    s.fake.set_token_valid(false);
    let sync = SyncHandle::start(s.syncer);
    wait_for(&s.events, |event| *event == SyncEvent::SignInNeeded);
    sync.stop();
    s.fake.set_token_valid(true);
    let store = Store::open(&s.path, &s.key).unwrap();
    assert_eq!(store.edits().unwrap().len(), 6);
}

#[test]
fn new_token_sends_what_waited() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, say("New"));
    s.fake.set_token_valid(false);
    assert!(is_sign_in(s.send()));
    s.fake.set_token_valid(true);
    s.restart();
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.status()), (0, "2".into()));
    assert_eq!(s.comments_in_jira(), ["Old", "New"]);
}

#[test]
fn deleted_work_item() {
    for change in [
        go("1", "2"),
        assign(None, Some("kim")),
        edit_comment("7", "Old", "New"),
    ] {
        let mut s = setup();
        s.add(1, change);
        s.fake.remove_item(1);
        s.send().unwrap();
        assert_eq!(
            s.reason(),
            "This work item is gone, or you can't see it any more"
        );
    }
    let mut s = setup();
    s.fake.set_field(1, "comment", json!({"comments": []}));
    s.add(1, edit_comment("7", "Old", "New"));
    s.send().unwrap();
    assert_eq!(
        s.reason(),
        "This comment is gone, or you can't see it any more"
    );
}

#[test]
fn hidden_by_the_edit() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, say("Too late"));
    // It goes away between the move and the comment.
    s.fake
        .before_write(|fake| fake.before_write(|fake| fake.remove_item(1)));
    s.fake.break_path(Some(("bulkfetch", 500)));
    s.send().unwrap();
    s.fake.break_path(None);
    s.send_after(10).unwrap();
    assert_eq!(s.states(), ["Refused"], "only the comment is left");
    assert!(s.syncer.store.work_item("AB-1").unwrap().is_none());
    assert!(s.syncer.store.facts("AB-1").unwrap().is_none());
    s.fake.forget_requests();
    s.send_after(1000).unwrap();
    assert_eq!(s.fake.requests(), Vec::<String>::new());
}

#[test]
fn deleted_comment_arrived() {
    let mut s = setup();
    s.add(1, delete_comment("7", "Old"));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    assert_eq!((s.states(), s.comments().len()), (vec!["Waiting"], 0));
    s.send_after(10).unwrap();
    assert_eq!(
        (s.edits().len(), s.writes().len(), s.comments().len()),
        (0, 1, 0)
    );
}

#[test]
fn edited_comment_arrived() {
    let mut s = setup();
    s.add(1, edit_comment("7", "Old", "Hi [@Kim](mention:70121:kim)"));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    // Jira puts in the real name.
    let mut item = s.fake.get_item(1);
    let body = &mut item["fields"]["comment"]["comments"][0]["body"];
    let mention = &mut body["content"][0]["content"][1];
    assert_eq!(mention["type"], "mention");
    mention["attrs"]["text"] = json!("@Kim de Vries");
    mention["attrs"]["accessLevel"] = json!("");
    s.fake.put_item(item);
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn comment_arrives_once() {
    for restart in [false, true] {
        let mut s = setup();
        s.add(1, say("New"));
        s.fake.trouble(Trouble::LoseAfter);
        s.send().unwrap();
        // Someone who syncs sees it once, although we don't know yet that it is ours.
        let newer = s.syncer.client.work_items(&[1]).unwrap();
        s.syncer.store.save_work_items(&newer).unwrap();
        assert_eq!(s.comments(), ["Old", "New"]);
        if restart {
            s.restart();
        }
        s.send_after(10).unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
        assert_eq!(s.comments_in_jira(), ["Old", "New"]);
    }
    // Stopped while Jira was busy with it.
    let mut s = setup();
    s.add(1, say("New"));
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.syncer.store.trying_edit(id, Utc::now()).unwrap();
    let store = Store::open(&s.path, &s.key).unwrap();
    let marker = json!([{"key": "jirst.edit", "value": {"id": store.edits().unwrap()[0].marker}}]);
    let body = json!({"body": text("New"), "properties": marker});
    let arrived = s.syncer.client.change(
        ureq::http::Method::POST,
        "/rest/api/3/issue/1/comment",
        Some(&body),
    );
    assert!(arrived.is_ok());
    s.restart();
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn comment_that_did_not_arrive() {
    let mut s = setup();
    s.add(1, say("New"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    for seconds in [6, 20, 45, 110] {
        s.send_after(seconds).unwrap();
        assert_eq!(
            (s.states(), s.writes().len()),
            (vec!["Waiting"], 1),
            "{seconds}"
        );
    }
    // It doesn't wait longer than it has to.
    let next = s.edits()[0].next_try.unwrap();
    assert!(next < Utc::now() + TimeDelta::seconds(121), "{next}");
    s.send_after(125).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 2));
    assert_eq!(s.comments_in_jira(), ["Old", "New"]);
}

#[test]
fn slow_jira() {
    let mut s = setup();
    s.add(1, say("New"));
    s.fake.trouble(Trouble::Refuse(504, "Too slow"));
    s.send().unwrap();
    s.send_after(10).unwrap();
    assert_eq!(s.states(), ["Waiting"]);
    s.fake.do_last_write();
    s.send_after(130).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
    assert_eq!(s.comments_in_jira(), ["Old", "New"]);
}

#[test]
fn busy_work_item() {
    let mut s = setup();
    s.add(1, say("New"));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    let mut item = s.fake.get_item(1);
    let comments = item["fields"]["comment"]["comments"]
        .as_array_mut()
        .unwrap();
    for id in 0..250 {
        let author = if id % 2 == 0 { ACCOUNT_ID } else { "kim" };
        comments.push(comment(&(200_000 + id).to_string(), author, text("More")));
    }
    s.fake.put_item(item);
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn sent_but_not_fetched() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, assign(None, Some("kim")));
    s.fake.break_path(Some(("bulkfetch", 500)));
    s.send().unwrap();
    assert_eq!((s.states(), s.status()), (vec!["Sent", "Sent"], "2".into()));
    s.restart();
    s.fake.break_path(None);
    s.fake.forget_requests();
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.status()), (0, "2".into()));
    // One version has both.
    assert_eq!(s.fake.requests(), ["POST /rest/api/3/issue/bulkfetch"]);
    assert_eq!(s.writes().len(), 2);
}

#[test]
fn one_that_keeps_failing() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(1, assign(None, Some("kim")));
    s.add(2, go("1", "2"));
    s.fake.break_path(Some(("issue/1/transitions", 500)));
    s.fake.put_item(item(4, TimeDelta::zero()));
    s.syncer.round().unwrap();
    assert_eq!(s.states(), ["Waiting"]);
    assert!(s.syncer.store.work_item("AB-4").unwrap().is_some());

    let mut waits = Vec::new();
    for _ in 0..7 {
        let edit = s.edits().remove(0);
        let next = edit.next_try.unwrap();
        let writes = s.writes().len();
        // A moment too early.
        s.syncer.send_edits(next - TimeDelta::seconds(1)).unwrap();
        assert_eq!(s.writes().len(), writes);
        waits.push((next - edit.last_try.unwrap()).num_seconds());
        let at = next + TimeDelta::milliseconds(1);
        s.syncer.send_edits(at).unwrap();
        assert_eq!(s.writes().len(), writes + 1);
    }
    let expected = [5, 10, 20, 60, 300, 300, 300];
    // It asks who we are before it waits, which takes longer on a busy computer.
    let near = waits
        .iter()
        .zip(expected)
        .all(|(a, b)| (b..b + 4).contains(a));
    assert!(near, "{waits:?}");
    assert_eq!((s.states(), s.status()), (vec!["Waiting"], "2".into()));
    s.fake.break_path(None);
    let id = s.edits()[0].id;
    // "Try now".
    s.syncer.store.retry_edit(id, None).unwrap();
    s.send().unwrap();
    assert_eq!(s.edits(), []);
}

#[test]
fn try_again_checks_first() {
    let mut s = setup();
    s.add(1, say("New"));
    s.fake.trouble(Trouble::DoAndAnswer(504));
    s.send().unwrap();
    let edit = s.edits().remove(0);
    s.syncer.store.retry_edit(edit.id, None).unwrap();
    assert!(s.edits()[0].may_have_arrived);
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
    assert_eq!(s.comments_in_jira(), ["Old", "New"]);
}

#[test]
fn power_cut() {
    let mut s = setup();
    let sync: i64 = s
        .syncer
        .store
        .db
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .unwrap();
    assert_eq!(sync, 2, "every commit has to reach the disk");
    s.add(1, say("New"));
    let copy = tempfile::tempdir().unwrap();
    let to = copy.path().join("copy.db");
    let copied = Arc::new(Mutex::new(false));
    s.fake.before_write({
        let (from, to, copied) = (s.path.clone(), to.clone(), copied.clone());
        move |_| {
            for end in ["", "-wal"] {
                let name = |path: &PathBuf| format!("{}{end}", path.display());
                std::fs::copy(name(&from), name(&to)).unwrap();
            }
            *copied.lock().unwrap() = true;
        }
    });
    s.send().unwrap();
    assert!(*copied.lock().unwrap());
    let edit = Store::open(&to, &s.key).unwrap().edits().unwrap().remove(0);
    assert!(edit.state == EditState::Sending && edit.may_have_arrived);
}

#[test]
fn other_answers() {
    let mut s = setup();
    s.add(1, assign(None, Some("kim")));
    s.fake.trouble(Trouble::Refuse(409, "Busy"));
    s.send().unwrap();
    let edit = s.edits().remove(0);
    assert!(edit.next_try.is_some() && !edit.may_have_arrived);
    s.send_after(10).unwrap();
    assert_eq!(s.edits(), []);
    for status in [400, 403, 404, 413, 422, 451] {
        let mut s = setup();
        s.add(1, assign(None, Some("kim")));
        s.fake.trouble(Trouble::Refuse(status, "Jira says no"));
        s.send().unwrap();
        assert_eq!(s.reason(), "Jira says no", "{status}");
        assert!(!s.edits()[0].may_have_arrived);
    }
}

#[test]
fn waits_when_asked() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.add(2, go("1", "2"));
    s.fake.trouble(Trouble::Refuse(429, "Slow down"));
    let slow = |result| matches!(result, Err(SyncError::Api(ApiError::SlowDown { .. })));
    assert!(slow(s.syncer.send_edits(Utc::now())));
    let edit = s.edits().remove(0);
    assert_eq!(
        (edit.tries, edit.next_try, edit.may_have_arrived),
        (0, None, false)
    );
    s.fake.forget_requests();
    assert!(slow(s.syncer.send_edits(Utc::now())));
    assert!(slow(s.syncer.round()));
    // A question is asked with a copy of the client.
    let question = s.syncer.client.clone();
    assert!(matches!(question.myself(), Err(ApiError::SlowDown { .. })));
    assert_eq!(s.fake.requests(), Vec::<String>::new());
    question.forget_wait();
    s.fake.fail_next(429, &[("Retry-After", "9")]);
    assert!(question.myself().is_err());
    s.fake.forget_requests();
    assert!(slow(s.syncer.round()));
    assert_eq!(s.fake.requests(), Vec::<String>::new());
    s.send().unwrap();
    assert_eq!(s.edits(), []);
}

#[test]
fn during_the_first_copy() {
    let mut s = setup();
    let items = (1..=250).map(|id| {
        let mut item = item(id, TimeDelta::hours(id as i64));
        item["fields"]["status"] = status("1").json;
        item
    });
    s.fake.set_items(items.collect());
    s.syncer
        .store
        .set_setting("sync.first_copy_oldest", "")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let store = Store::open(&path, &key).unwrap();
    let (sender, _events) = async_channel::unbounded();
    let mut syncer = Syncer::new(s.fake.client(), store, account(), sender);
    let moved = Arc::new(Mutex::new(None));
    s.fake.before_page(2, {
        let (path, key) = (path.clone(), key.clone());
        move |_| {
            let mut store = Store::open(&path, &key).unwrap();
            store.add_edit(1, go("1", "2"), Utc::now()).unwrap();
        }
    });
    s.fake.before_page(3, {
        let moved = moved.clone();
        move |fake| *moved.lock().unwrap() = Some(fake.get_item(1)["fields"]["status"].clone())
    });
    syncer.first_copy(Utc::now).unwrap();
    assert_eq!(moved.lock().unwrap().take().unwrap()["id"], "2");
}

#[test]
fn edits_in_order() {
    // A rank that fails holds up the later ones, also of other work items.
    let mut s = setup();
    s.add(1, rank(Place::Before(3), "a"));
    s.add(2, rank(Place::Before(1), "b"));
    s.add(2, say("Hello"));
    s.fake.trouble(Trouble::Refuse(500, "Oops"));
    s.send().unwrap();
    assert_eq!(s.states(), ["Waiting", "Waiting"]);
    assert_eq!(s.writes().len(), 2, "the comment goes");
    s.send_after(10).unwrap();
    let ranked: Vec<Value> = s.fake.writes().into_iter().map(|(_, body)| body).collect();
    assert_eq!(
        (&ranked[2]["issues"][0], &ranked[3]["issues"][0]),
        (&json!("1"), &json!("2"))
    );

    // Two moves of which the first is on its way.
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    s.add(1, go("2", "3"));
    s.send().unwrap();
    assert_eq!(s.writes().len(), 1);
    s.send_after(10).unwrap();
    let moves: Vec<Value> = s.fake.writes().into_iter().map(|(_, body)| body).collect();
    let ids: Vec<&Value> = moves.iter().map(|body| &body["transition"]["id"]).collect();
    assert_eq!(ids, ["12", "12", "23"]);
    assert_eq!((s.edits().len(), s.status()), (0, "3".into()));

    // A conflict is only about the status.
    let mut s = setup();
    s.fake.set_field(1, "status", status("4").json);
    s.add(1, go("1", "2"));
    s.add(1, say("Hello"));
    s.send().unwrap();
    assert_eq!(
        (s.states(), s.comments_in_jira().len()),
        (vec!["Conflict"], 2)
    );
}

#[test]
fn after_a_refusal() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    // The move of a person who sees status 2, from the status that Jira has.
    s.add(
        1,
        Change::Status {
            from: status("2"),
            to: status("3"),
            transition: "13".into(),
            form: None,
        },
    );
    s.fake.trouble(Trouble::Refuse(400, "Not allowed"));
    s.send_after(10).unwrap();
    assert_eq!((s.states(), s.status()), (vec!["Refused"], "3".into()));
    assert_eq!(s.fake.get_item(1)["fields"]["status"]["id"], "3");
    // "Try again" goes on from there.
    let id = s.edits()[0].id;
    s.syncer.store.retry_edit(id, None).unwrap();
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.status()), (0, "2".into()));
}

#[test]
fn rank_answers() {
    let mut s = setup();
    s.add(1, rank(Place::Before(2), "x"));
    s.fake.remove_item(1);
    s.send().unwrap();
    assert_eq!(s.reason(), "It can't be ranked");
    let mut s = setup();
    s.add(1, rank(Place::Before(2), "x"));
    s.fake.remove_item(2);
    s.send().unwrap();
    assert_eq!(s.reason(), "The issue to rank by is gone");
    assert_eq!(s.shown(1).fields[RANK], "0|i00001:");
}

#[test]
fn keeps_the_restriction() {
    for reply in [false, true] {
        let mut s = setup();
        s.add(1, edit_comment("7", "Old", "New"));
        // Someone restricted it in the meantime.
        let admins =
            json!({"type": "role", "value": "Administrators", "identifier": "Administrators"});
        let mut old = comment("7", ACCOUNT_ID, text("Old"));
        old["visibility"] = admins;
        if reply {
            old["parentId"] = json!(6);
        }
        s.fake.set_field(1, "comment", json!({"comments": [old]}));
        s.send().unwrap();
        assert_eq!(s.edits(), []);
        let sent = &s.fake.writes()[0].1;
        assert_eq!(sent["body"], text("New"));
        match reply {
            true => assert!(sent.get("visibility").is_none()),
            false => {
                let by_name = json!({"type": "role", "identifier": "Administrators"});
                assert_eq!(sent["visibility"], by_name);
            }
        }
    }
}

fn wait_for(events: &Receiver<SyncEvent>, wanted: impl Fn(&SyncEvent) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        match events.try_recv() {
            Ok(event) if wanted(&event) => return,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("the event didn't come");
}

/// Waits until there are no edits, and gives how long that took.
fn wait_until_sent(store: &Store) -> Duration {
    let start = Instant::now();
    while !store.edits().unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(12), "it isn't sent");
        std::thread::sleep(Duration::from_millis(5));
    }
    start.elapsed()
}

#[test]
fn a_new_edit_goes_at_once() {
    let s = setup();
    let mut app = Store::open(&s.path, &s.key).unwrap();
    let sync = SyncHandle::start(s.syncer);
    wait_for(&s.events, |event| matches!(event, SyncEvent::Synced { .. }));
    std::thread::sleep(Duration::from_millis(100));
    s.fake.forget_requests();
    app.add_edit(1, go("1", "2"), Utc::now()).unwrap();
    sync.send(Command::Send);
    assert!(wait_until_sent(&app) < Duration::from_secs(5));
    let requests = s.fake.requests();
    let checks = requests.iter().filter(|it| it.contains("search/jql"));
    assert_eq!(checks.count(), 0, "the rest of sync waits for its own time");

    // One that fails goes again after 5 seconds, before the next check for changes.
    s.fake.trouble(Trouble::Refuse(500, "Oops"));
    app.add_edit(1, go("2", "3"), Utc::now()).unwrap();
    sync.send(Command::Send);
    let took = wait_until_sent(&app);
    assert!(
        took > Duration::from_secs(4) && took < Duration::from_secs(10),
        "{took:?}"
    );
    sync.stop();
}

/// A client that can't find the address of the site.
fn without_dns() -> Client {
    Client::for_tests(Credentials {
        site: SiteUrl::for_tests("http://jirst-does-not-exist.invalid"),
        email: "a@example.com".into(),
        token: Token::new("x"),
    })
}

#[test]
fn never_left_without_dns() {
    let failed = without_dns().change(Method::POST, "/x", Some(&json!({})));
    assert!(!failed.unwrap_err().may_have_arrived);

    let mut s = setup();
    s.add(1, action());
    s.add(1, say("Frist"));
    let online = std::mem::replace(&mut s.syncer.client, without_dns());
    assert!(s.send().is_err());
    assert_eq!(s.states(), ["Waiting", "Waiting"]);
    // Still ours to change, and it goes out as soon as there is a connection.
    let own = format!("edit-{}", s.edits()[1].id);
    s.add(1, edit_comment(&own, "Frist", "First"));
    s.syncer.client = online;
    s.send().unwrap();
    assert_eq!(s.states(), Vec::<&str>::new());
    assert_eq!(s.comments_in_jira(), ["Old", "First"]);
}

/// Everyone can see a public space, so there a dead token still gives a work item, with less in
/// it: no moves, and no comments that only some can see.
#[test]
fn dead_token_in_a_public_space() {
    for change in [
        go("1", "2"),
        assign(Some("kim"), None),
        edit_comment("7", "Old", "New"),
        delete_comment("7", "Old"),
    ] {
        let mut s = setup();
        if matches!(change, Change::Assignee { .. }) {
            s.fake.set_field(1, "assignee", json!({"accountId": "kim"}));
        }
        s.add(1, change.clone());
        let before = s.edits();
        s.fake.set_token_valid(false);
        let fields = json!({"status": status("1").json, "assignee": null});
        let seen = json!({"id": "1", "key": "AB-1", "fields": fields, "transitions": []});
        s.fake.set_answer("/rest/api/3/issue/1", 200, seen);
        assert!(is_sign_in(s.send()), "{change:?}");
        assert_eq!(s.edits(), before);
        s.fake.set_token_valid(true);
        s.send().unwrap();
        assert!(s.edits().is_empty() && s.writes().len() == 1, "{change:?}");
    }
}

#[test]
fn use_theirs_with_a_later_edit() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    s.add(1, go("2", "3"));
    s.fake.set_field(1, "status", status("4").json);
    s.send_after(10).unwrap();
    assert_eq!(s.states(), ["Conflict", "Waiting"]);
    let id = s.edits()[0].id;
    assert!(s.syncer.store.discard_edit(id).unwrap());
    // It starts from theirs, so it's no conflict too.
    s.send_after(20).unwrap();
    assert_eq!((s.edits().len(), s.status()), (0, "3".into()));
}

#[test]
fn new_choice_counts_from_now() {
    let mut s = setup();
    let weeks_ago = Utc::now() - TimeDelta::weeks(3);
    let store = &mut s.syncer.store;
    store.add_edit(1, go("1", "2"), weeks_ago).unwrap();
    store.add_edit(1, go("1", "3"), Utc::now()).unwrap();
    let edits = s.edits();
    assert_eq!(edits.len(), 1);
    assert!(edits[0].made > weeks_ago + TimeDelta::weeks(2));

    // Back to where it was, but with a form that someone filled in.
    let mut back = go("1", "1");
    if let Change::Status { form, .. } = &mut back {
        *form = Some(json!({"resolution": {"id": "1"}}));
    }
    s.add(1, back);
    assert_eq!(s.states(), ["Waiting"]);
}

/// What a try gives says nothing about the one before it.
#[test]
fn earlier_try_can_still_arrive() {
    let mut s = setup();
    s.add(1, say("New"));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    // The token stops working, and everyone can see the work item, but not the comment.
    s.fake.set_token_valid(false);
    let nothing = json!({"comments": [], "total": 0});
    s.fake
        .set_answer("/rest/api/3/issue/1/comment", 200, nothing);
    assert!(is_sign_in(s.send_after(200)));
    s.fake.set_token_valid(true);
    s.send_after(400).unwrap();
    assert_eq!(s.comments_in_jira(), ["Old", "New"]);
    assert!(s.edits().is_empty());

    let mut s = setup();
    let mut change = go("1", "2");
    if let Change::Status { form, .. } = &mut change {
        *form = Some(json!({"resolution": {"id": "1"}}));
    }
    s.add(1, change);
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    s.fake
        .trouble(Trouble::Refuse(409, "Someone is busy with it"));
    s.send_after(10).unwrap();
    // Now Jira is done with the first one.
    s.fake.set_field(1, "status", status("2").json);
    s.send_after(60).unwrap();
    assert_eq!(s.states(), Vec::<&str>::new());
}
