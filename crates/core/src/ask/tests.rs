use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_channel::Receiver;
use chrono::{TimeDelta, Utc};
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    development::PullRequestState,
    edits::{Change, StatusRef},
    fake_jira::{ACCOUNT_ID, ESTIMATE, FakeJira, item},
    forms::Purpose,
    jql,
    model::RefKind,
    query::{AnsweredBy, Results, ask_jira},
    store::{DbKey, Store},
    sync::OpenBoard,
    sync::{Command, SyncEvent, SyncHandle},
};

const SELECT: &str = "com.atlassian.jira.plugin.system.customfieldtypes";

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: Receiver<SyncEvent>,
    /// The app's own connection to the local copy.
    app: Store,
    path: std::path::PathBuf,
    key: DbKey,
    _dir: TempDir,
}

fn account() -> Account {
    Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam Sample".into(),
    }
}

fn ask(fake: &FakeJira) -> Ask {
    Ask::new(fake.client(), &account())
}

fn status(id: &str) -> Value {
    json!({"id": id, "name": format!("Status {id}")})
}

fn transition(id: &str, to: &str) -> Value {
    json!({"id": id, "name": format!("Go to {to}"), "to": status(to), "hasScreen": false})
}

/// `AB-1` and on, in status 1. From there they can go to 2, and from 2 to 1.
fn setup(count: u64) -> Setup {
    let fake = FakeJira::start();
    let items = (1..=count).map(|id| {
        let mut item = item(id, TimeDelta::days(1));
        item["fields"]["status"] = status("1");
        item
    });
    fake.set_items(items.collect());
    fake.set_transitions("1", vec![transition("12", "2")]);
    fake.set_transitions("2", vec![transition("21", "1")]);
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let store = Store::open(&path, &key).unwrap();
    let app = Store::open(&path, &key).unwrap();
    let (sender, events) = async_channel::unbounded();
    let mut syncer = Syncer::new(fake.client(), store, account(), sender);
    syncer.round().unwrap();
    fake.forget_requests();
    Setup {
        fake,
        syncer,
        events,
        app,
        path,
        key,
        _dir: dir,
    }
}

impl Setup {
    fn show(&self, cards: impl IntoIterator<Item = u64>) {
        *self.syncer.cards.slot.lock().unwrap() = Some(cards.into_iter().collect());
    }

    /// How often it asked for transitions since the last time.
    fn fetches(&self) -> usize {
        let requests = self.fake.requests();
        self.fake.forget_requests();
        let all = requests
            .iter()
            .filter(|line| line.contains("issue/bulkfetch"));
        all.count()
    }

    fn known(&self, ids: impl IntoIterator<Item = u64>) -> usize {
        let known = |id: &u64| self.app.transitions(*id).unwrap().is_some();
        ids.into_iter().filter(known).count()
    }
}

fn wait_for(events: &Receiver<SyncEvent>, wanted: impl Fn(&SyncEvent) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        match events.try_recv() {
            Ok(event) if wanted(&event) => return,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("the event didn't come");
}

fn wait_until_known(app: &Store, id: u64) {
    let end = Instant::now() + Duration::from_secs(30);
    while app.transitions(id).unwrap().is_none() {
        assert!(Instant::now() < end, "the transitions didn't come");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The kinds of the fields in a form, as `id: kind`, where `*` means required.
fn describe(fields: &[FormField]) -> Vec<String> {
    let kind = |kind: &FieldKind| match kind {
        FieldKind::Choice(all) => format!("one of {}", all.len()),
        FieldKind::Choices(all) => format!("some of {}", all.len()),
        FieldKind::Person => "person".into(),
        FieldKind::Text => "text".into(),
        FieldKind::LongText => "long text".into(),
        FieldKind::Number => "number".into(),
        FieldKind::Date => "date".into(),
        FieldKind::DateTime => "time".into(),
        FieldKind::Labels => "labels".into(),
        FieldKind::People => "people".into(),
        FieldKind::Cascade(all) => {
            let below: usize = all.iter().map(|(_, below)| below.len()).sum();
            format!("one of {}, with {below} below", all.len())
        }
        FieldKind::Group => "group".into(),
        FieldKind::Groups => "groups".into(),
        FieldKind::Versions(all) => format!("versions, {}", all.len()),
        FieldKind::Components(all) => format!("components, {}", all.len()),
        FieldKind::Sprint => "sprint".into(),
        FieldKind::Team => "team".into(),
        FieldKind::Parent => "parent".into(),
        FieldKind::WorkType(all) => format!("work type, {}", all.len()),
        FieldKind::Time => "duration".into(),
        FieldKind::Url => "link".into(),
        FieldKind::Security(all) => format!("security, {}", all.len()),
        FieldKind::Restriction => "restriction".into(),
        FieldKind::Classification => "classification".into(),
        FieldKind::Goals => "goals".into(),
        FieldKind::AtlassianProject => "atlassian project".into(),
        FieldKind::Unknown => "unknown".into(),
    };
    let describe = |field: &FormField| {
        let mark = if field.required { "*" } else { "" };
        format!("{}{mark}: {}", field.id, kind(&field.kind))
    };
    fields.iter().map(describe).collect()
}

fn form_of(fields: Value) -> Vec<FormField> {
    let fake = FakeJira::start();
    let mut there = transition("41", "4");
    there["fields"] = fields;
    let path = "/rest/api/3/issue/1/transitions";
    fake.set_full_answer(path, json!({"transitions": [there]}));
    ask(&fake).form(1, "41").unwrap()
}

/// As the test site gives it.
#[test]
fn form_of_done_in_bthr() {
    let resolution = |id: &str, name: &str| {
        let own = format!("https://example.atlassian.net/rest/api/3/resolution/{id}");
        json!({"self": own, "id": id, "name": name})
    };
    let fields = form_of(json!({
        "fixVersions": {
            "required": false, "name": "Fix versions", "key": "fixVersions",
            "schema": {"type": "array", "items": "version", "system": "fixVersions"},
            "operations": ["set", "add", "remove"], "allowedValues": [],
        },
        "assignee": {
            "required": false, "name": "Assignee", "key": "assignee",
            "schema": {"type": "user", "system": "assignee"}, "operations": ["set"],
            "autoCompleteUrl": "https://example.atlassian.net/rest/api/3/user/assignable/search?query=",
        },
        "worklog": {
            "required": false, "name": "Log work", "key": "worklog",
            "schema": {"type": "array", "items": "worklog", "system": "worklog"},
            "operations": ["add"],
        },
        "resolution": {
            "required": true, "name": "Resolution", "key": "resolution",
            "schema": {"type": "resolution", "system": "resolution"}, "operations": ["set"],
            "allowedValues": [
                resolution("10000", "Done"), resolution("10001", "Won't Do"),
                resolution("10002", "Duplicate"), resolution("10003", "Cannot Reproduce"),
            ],
        },
    }));
    assert_eq!(
        describe(&fields),
        [
            "resolution*: one of 4",
            "assignee: person",
            "fixVersions: versions, 0",
            "worklog: unknown",
        ]
    );
    assert_eq!(fields[0].name, "Resolution");
    let FieldKind::Choice(all) = &fields[0].kind else {
        panic!("not a choice");
    };
    assert_eq!((&*all[1].id, &*all[1].name), ("10001", "Won't Do"));
    assert!(!format!("{fields:?}").contains("Resolution"));
}

#[test]
fn each_field_kind() {
    let custom =
        |kind: &str, name: &str| json!({"type": kind, "custom": format!("{SELECT}:{name}")});
    let list = |items: &str, name: &str| json!({"type": "array", "items": items, "custom": format!("{SELECT}:{name}")});
    let system = |kind: &str, name: &str| json!({"type": kind, "system": name});
    let options = json!([{"id": "1", "value": "Red"}, {"id": "2", "value": "Blue"}]);
    let with_child =
        json!([{"id": "1", "value": "Red", "children": [{"id": "3", "value": "Dark"}]}]);
    let none = Value::Null;
    let kinds = [
        (custom("option", "select"), &options, "one of 2"),
        (system("priority", "priority"), &options, "one of 2"),
        (custom("version", "version"), &options, "one of 2"),
        (list("option", "multicheckboxes"), &options, "some of 2"),
        (
            json!({"type": "array", "items": "component", "system": "components"}),
            &options,
            "components, 2",
        ),
        (
            json!({"type": "array", "items": "version", "system": "fixVersions"}),
            &options,
            "versions, 2",
        ),
        (custom("user", "userpicker"), &none, "person"),
        (custom("string", "textfield"), &none, "text"),
        (system("string", "summary"), &none, "text"),
        (custom("string", "textarea"), &none, "long text"),
        (system("string", "description"), &none, "long text"),
        (system("string", "environment"), &none, "long text"),
        (custom("number", "float"), &none, "number"),
        (custom("date", "datepicker"), &none, "date"),
        (custom("datetime", "datetime"), &none, "time"),
        (
            json!({"type": "array", "items": "string", "system": "labels"}),
            &none,
            "labels",
        ),
        (list("string", "labels"), &none, "labels"),
        (list("user", "multiuserpicker"), &none, "people"),
        (custom("group", "grouppicker"), &none, "group"),
        (list("group", "multigrouppicker"), &none, "groups"),
        (
            custom("option-with-child", "cascadingselect"),
            &with_child,
            "one of 1, with 1 below",
        ),
        (
            json!({"type": "array", "items": "json", "custom": "com.pyxis.greenhopper.jira:gh-sprint"}),
            &none,
            "sprint",
        ),
        (custom("team", "atlassian-team"), &none, "team"),
        (system("issuelink", "parent"), &none, "parent"),
        (custom("string", "url"), &none, "link"),
        (system("securitylevel", "security"), &options, "security, 2"),
        (
            system("issuerestriction", "issuerestriction"),
            &none,
            "restriction",
        ),
        (custom("data-classification", "x"), &none, "classification"),
        // What isn't for us to guess.
        (list("json", "something-new"), &none, "unknown"),
        (system("issuelink", "issuelinks"), &none, "unknown"),
        (
            custom("option-with-child", "cascadingselect"),
            &json!([{"id": "1", "value": "Red", "children": [{"id": "3", "value": 7}]}]),
            "unknown",
        ),
        (custom("option", "select"), &with_child, "unknown"),
        (custom("option", "select"), &none, "unknown"),
        (list("string", "something-new"), &none, "unknown"),
        (custom("made-up", "made-up"), &none, "unknown"),
        (json!({}), &none, "unknown"),
    ];
    for (schema, values, expected) in kinds {
        let mut field =
            json!({"required": false, "name": "Field", "schema": schema, "operations": ["set"]});
        if !values.is_null() {
            field["allowedValues"] = values.clone();
        }
        let fields = form_of(json!({"field": field}));
        assert_eq!(
            describe(&fields),
            [format!("field: {expected}")],
            "{schema}"
        );
    }
    // Jira shows it, and doesn't take a value for it.
    let fixed = json!({"name": "Field", "schema": {"type": "string"}, "operations": []});
    assert_eq!(
        describe(&form_of(json!({"field": fixed}))),
        ["field: unknown"]
    );
    // Except for a work type, which Jira does take.
    let work_type = json!({"name": "Work type", "operations": [],
        "schema": {"type": "issuetype", "system": "issuetype"}, "allowedValues": options});
    let fields = form_of(json!({"issuetype": work_type}));
    assert_eq!(describe(&fields), ["issuetype: work type, 2"]);

    // One field to Jira, and two to people.
    let time = json!({"name": "Time tracking", "required": true, "operations": ["set", "edit"],
        "schema": {"type": "timetracking", "system": "timetracking"}});
    let default = json!({"id": "3", "name": "Medium"});
    let priority = json!({"name": "Priority", "operations": ["set"], "defaultValue": default,
        "schema": {"type": "priority", "system": "priority"}, "allowedValues": options});
    let fields = form_of(json!({"timetracking": time, "priority": priority}));
    assert_eq!(
        describe(&fields),
        [
            "timeoriginalestimate*: duration",
            "priority: one of 2",
            "timeestimate: duration"
        ]
    );
    assert_eq!(fields[1].default, Some(default));
    assert_eq!(fields[0].operations, ["set", "edit"]);
}

#[test]
fn form_of_a_move_that_is_gone() {
    let s = setup(1);
    assert_eq!(ask(&s.fake).form(1, "12").unwrap(), []);
    assert_eq!(ask(&s.fake).form(1, "99"), Err(ApiError::NotFound));
}

#[test]
fn transitions_for_the_open_board() {
    let mut s = setup(1200);
    s.show(1..=1200);
    s.syncer.fetch_transitions().unwrap();
    assert_eq!(s.fetches(), 10);
    assert_eq!(s.known(1..=1200), 1000);
    assert_eq!(s.known([1000]), 1, "the first ones on the board");
    let moves = s.app.transitions(1).unwrap().unwrap();
    assert_eq!((&*moves[0].id, &*moves[0].to.id), ("12", "2"));
    s.syncer.fetch_transitions().unwrap();
    assert_eq!(s.fetches(), 0);

    // Another status.
    s.fake.set_field(5, "status", status("2"));
    s.syncer.round().unwrap();
    assert_eq!(s.fetches(), 1);
    assert_eq!(s.app.transitions(5).unwrap().unwrap()[0].id, "21");

    // Old.
    let later = |minutes| Utc::now() + TimeDelta::minutes(minutes);
    let due = |minutes| {
        let store = &s.syncer.store;
        store.without_transitions(&[7, 8], later(minutes)).unwrap()
    };
    assert_eq!(due(59), Vec::<u64>::new());
    assert_eq!(due(61), [7, 8]);

    // The same cards once more, and one that wasn't there.
    s.show([3, 1100]);
    s.syncer.fetch_transitions().unwrap();
    assert_eq!((s.fetches(), s.known([1100])), (1, 1));
}

#[test]
fn another_board_stops_the_first() {
    for (next, fetches) in [(vec![901], 3), (Vec::new(), 2)] {
        let mut s = setup(1000);
        s.show(1..=1000);
        let (slot, cards) = (s.syncer.cards.slot.clone(), next.clone());
        s.fake
            .before_moves(2, move |_| *slot.lock().unwrap() = Some(cards));
        s.syncer.fetch_transitions().unwrap();
        assert_eq!(s.fetches(), fetches);
        assert_eq!(s.known(1..=1000), 200 + next.len());
    }
}

#[test]
fn cards_that_jira_doesnt_give() {
    let mut s = setup(3);
    s.fake.remove_item(2);
    s.show([1, 2, 3]);
    s.syncer.fetch_transitions().unwrap();
    assert_eq!((s.fetches(), s.known(1..=3)), (1, 2));
    s.syncer.fetch_transitions().unwrap();
    assert_eq!(s.fetches(), 0, "it isn't asked for again and again");

    // With a dead token, Jira gives none of them.
    let mut s = setup(3);
    s.show([1]);
    s.fake.set_token_valid(false);
    let result = s.syncer.fetch_transitions();
    assert!(matches!(result, Err(SyncError::Api(ApiError::SignIn))));
    s.fake.set_token_valid(true);
    s.syncer.fetch_transitions().unwrap();
    assert_eq!(s.known([1]), 1);

    // In a public space, it gives them without their moves.
    let mut s = setup(3);
    s.show([1]);
    s.fake.before_moves(1, |fake| {
        fake.set_token_valid(false);
        let seen = json!({"id": "1", "fields": {"status": status("1")}, "transitions": []});
        fake.fail_next_with(200, &[], &json!({"issues": [seen]}).to_string());
    });
    let result = s.syncer.fetch_transitions();
    assert!(matches!(result, Err(SyncError::Api(ApiError::SignIn))));
    assert_eq!(s.known([1]), 0);
}

#[test]
fn failing_transitions_dont_stop_sync() {
    let mut s = setup(3);
    s.show([1]);
    s.fake.before_moves(1, |fake| fake.fail_next(500, &[]));
    s.fake.remove_item(3);
    s.syncer.ids_due = Instant::now();
    s.syncer.round().unwrap();
    assert_eq!((s.fetches(), s.known([1])), (1, 0));
    assert_eq!(s.app.work_item_count().unwrap(), 2, "the rest went on");
    s.syncer.round().unwrap();
    assert_eq!(s.fetches(), 0, "not again right away");
    let again = s.syncer.cards.not_before.unwrap() - Instant::now();
    assert!(again > Duration::from_secs(4 * 60));
    s.syncer.cards.not_before = Some(Instant::now());
    s.syncer.round().unwrap();
    assert_eq!((s.fetches(), s.known([1])), (1, 1));

    // Or when the cards change.
    let mut s = setup(3);
    s.show([1]);
    s.fake.before_moves(1, |fake| fake.fail_next(500, &[]));
    s.syncer.round().unwrap();
    s.fake.forget_requests();
    s.show([1]);
    s.syncer.round().unwrap();
    assert_eq!((s.fetches(), s.known([1])), (1, 1));
}

/// Runs sync on its own thread, so these are the real waits.
#[test]
fn cards_without_a_connection() {
    let s = setup(3);
    let is_offline = |event: &SyncEvent| *event == SyncEvent::Offline;
    s.fake.break_path(Some(("/", 503)));
    let sync = SyncHandle::start(s.syncer);
    wait_for(&s.events, is_offline);
    s.fake.forget_requests();
    sync.open_cards(Vec::new());
    sync.open_cards(vec![1]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.fake.requests(), Vec::<String>::new(), "it still waits");
    sync.send(Command::Now);
    wait_for(&s.events, is_offline);
    s.fake.break_path(None);
    sync.send(Command::Now);
    wait_until_known(&s.app, 1);
    sync.stop();
}

/// The connection drops just when the transitions are due.
#[test]
fn connection_drops_between_two_requests() {
    let mut s = setup(3);
    s.show([1]);
    s.fake
        .before_moves(1, |fake| fake.break_path(Some(("/", 503))));
    let result = s.syncer.round();
    assert!(matches!(result, Err(SyncError::Api(ApiError::Offline))));
    s.fake.break_path(None);
    s.syncer.round().unwrap();
    assert_eq!(s.known([1]), 1);
}

#[test]
fn status_that_changed_without_a_trace() {
    let mut s = setup(3);
    s.fake.set_field_quietly(2, "status", status("2"));
    s.show([1, 2]);
    s.syncer.round().unwrap();
    let item = s.app.work_item("AB-2").unwrap().unwrap();
    assert_eq!(item.fields["status"]["id"], "2");
    assert_eq!(s.app.transitions(2).unwrap().unwrap()[0].id, "21");
    s.fake.forget_requests();
    s.syncer.round().unwrap();
    assert_eq!(s.fetches(), 0);
}

/// In a public space, a dead token gives the work item with less in it. Nothing would bring the
/// rest back, because it has the same `updated`.
#[test]
fn token_dies_before_the_stale_ones() {
    let mut s = setup(1);
    s.fake
        .set_field_quietly(1, "description", json!("Only for us"));
    let full = s.fake.client().work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&full).unwrap();
    s.show([1]);
    let mut seen = json!({"id": "1", "key": "AB-1", "fields": full[0].fields});
    seen["fields"]["status"] = status("2");
    seen["fields"]["description"] = Value::Null;
    seen["transitions"] = json!([transition("21", "1")]);
    s.fake.before_moves(1, move |fake| {
        let answer = json!({"issues": [seen]}).to_string();
        fake.fail_next_with(200, &[], &answer);
        fake.fail_next_with(200, &[], &answer);
        fake.set_token_valid(false);
    });
    let result = s.syncer.fetch_transitions();
    assert!(matches!(result, Err(SyncError::Api(ApiError::SignIn))));
    let item = s.app.work_item("AB-1").unwrap().unwrap();
    assert_eq!(item.fields["description"], "Only for us");
}

#[test]
fn edits_go_between() {
    let mut s = setup(1000);
    s.show(1..=1000);
    let mut app = s.app;
    s.fake.before_moves(4, move |_| {
        let status = |id| StatusRef::of(&status(id)).unwrap();
        let change = Change::Status {
            from: status("1"),
            to: status("2"),
            transition: "12".into(),
            form: None,
        };
        app.add_edit(500, change, Utc::now()).unwrap();
    });
    s.syncer.fetch_transitions().unwrap();
    let requests = s.fake.requests();
    let at = |line: &str| requests.iter().position(|it| it.contains(line)).unwrap();
    let before = requests[..at("POST /rest/api/3/issue/500/transitions")].iter();
    let before = before.filter(|line| line.contains("bulkfetch"));
    assert_eq!(before.count(), 4);
    assert_eq!(s.fake.get_item(500)["fields"]["status"]["id"], "2");
}

#[test]
fn cards_are_fetched_at_once() {
    let s = setup(3);
    let sync = SyncHandle::start(s.syncer);
    wait_for(&s.events, |event| matches!(event, SyncEvent::Synced { .. }));
    sync.open_cards(vec![1, 2]);
    wait_until_known(&s.app, 2);
    sync.stop();
}

#[test]
fn ask_and_dead_token() {
    let s = setup(3);
    let ask = ask(&s.fake);
    let people = "/rest/api/3/user/assignable/search";
    s.fake.set_answer(people, 200, json!([]));
    assert_eq!(ask.assignable(Among::Item("AB-1"), "zz").unwrap(), []);
    let everything = crate::sync::EVERYTHING;
    assert_eq!(ask.query(everything, 2).unwrap(), [1, 2]);

    s.fake.set_token_valid(false);
    let dead = Err(ApiError::SignIn);
    assert_eq!(ask.query(everything, 2), dead);
    assert_eq!(ask.find_key("AB-1"), Err(ApiError::SignIn));
    assert_eq!(ask.transitions(1), Err(ApiError::SignIn));
    assert_eq!(ask.form(1, "12"), Err(ApiError::SignIn));
    assert_eq!(
        ask.assignable(Among::Item("AB-1"), ""),
        Err(ApiError::SignIn)
    );
    assert_eq!(ask.pictures(1, None), Err(ApiError::SignIn));
    s.fake.fail_next(403, &[]);
    assert_eq!(ask.file("1", true), Err(ApiError::SignIn));

    let unknown = r#"{"errorMessages":["Field 'Team' does not exist"]}"#;
    s.fake.fail_next_with(400, &[], unknown);
    assert_eq!(ask.query("Team = 1", 2), Err(ApiError::SignIn));
    s.fake.set_token_valid(true);
    s.fake.fail_next_with(400, &[], unknown);
    let refused = ask.query("Team = 1", 2);
    assert!(matches!(refused, Err(ApiError::Refused { .. })));

    // The token belongs to someone else now.
    let other = Account {
        account_id: "other".into(),
        display_name: "Other".into(),
    };
    let ask = Ask::new(s.fake.client(), &other);
    assert_eq!(
        ask.assignable(Among::Item("AB-1"), "zz"),
        Err(ApiError::SignIn)
    );
}

#[test]
fn query_reads_pages() {
    let fake = FakeJira::start();
    let items = (1..=6000).map(|id| item(id, TimeDelta::zero()));
    fake.set_items(items.collect());
    let ask = ask(&fake);
    let everything = crate::sync::EVERYTHING;
    assert_eq!(ask.query(everything, 7000).unwrap().len(), 6000);
    // Two pages, and who we are.
    assert_eq!(fake.requests().len(), 3);
    assert_eq!(ask.query(everything, 5500).unwrap().len(), 5500);
    // The token stops working between two pages.
    fake.before_page(2, |fake| fake.answer_as_anonymous(true));
    assert_eq!(ask.query(everything, 7000), Err(ApiError::SignIn));
}

#[test]
fn people() {
    let fake = FakeJira::start();
    let person = |id: &str, kind: &str, email: Value| json!({"accountId": id, "displayName": "Kim", "accountType": kind, "emailAddress": email});
    let all = json!([
        person("a", "atlassian", json!("kim@example.com")),
        person("b", "atlassian", Value::Null),
        person("c", "app", Value::Null),
    ]);
    for name in ["assignable", "viewissue"] {
        fake.set_answer(&format!("/rest/api/3/user/{name}/search"), 200, all.clone());
    }
    let ids = |all: Vec<Person>| all.into_iter().map(|it| it.id).collect::<Vec<_>>();
    let ask = ask(&fake);
    let found = ask.assignable(Among::Item("AB-1"), "ki m").unwrap();
    assert_eq!(found[0].email.as_deref(), Some("kim@example.com"));
    assert_eq!(ids(found), ["a", "b", "c"]);
    let line = "GET /rest/api/3/user/assignable/search issueKey=AB-1 maxResults=1000 query=ki m";
    assert_eq!(fake.requests(), [line]);

    assert_eq!(
        ids(ask.mentionable(Among::Item("AB-1"), "kim").unwrap()),
        ["a", "b"]
    );
    fake.forget_requests();
    assert_eq!(ask.mentionable(Among::Item("AB-1"), " ").unwrap(), []);
    assert_eq!(fake.requests(), Vec::<String>::new());
}

#[test]
fn agents_can_be_mentioned() {
    let fake = FakeJira::start();
    let app =
        |id: &str, name: &str| json!({"accountId": id, "displayName": name, "accountType": "app"});
    let all = json!([app("robin", "Robin"), app("rules", "Robot rules")]);
    fake.set_answer("/rest/api/3/user/viewissue/search", 200, all);
    let agent = |id: &str, name: &str| Person {
        id: id.into(),
        name: name.into(),
        email: None,
    };
    let known = vec![
        agent("robin", "Robin"),
        agent("rose", "Rose"),
        agent("max", "Max"),
    ];
    let ask = ask(&fake).knowing(Arc::new(Mutex::new(known)));
    let found = ask.mentionable(Among::Item("AB-1"), "Ro").unwrap();
    let ids: Vec<_> = found.iter().map(|it| &*it.id).collect();
    assert_eq!(ids, ["robin", "rose"]);
}

#[test]
fn column_agents() {
    let fake = FakeJira::start();
    let ask = ask(&fake);
    let robin = json!([{"agent": {"accountId": "robin", "name": "Robin"}}, {"agent": null}]);
    let columns = json!([
        {"node": {"name": "To do", "transitionAgents": null}},
        {"node": {"name": "Doing", "transitionAgents": robin}},
        {"node": {}},
    ]);
    let answer = json!({"data": {"jira_view": {"columns": {"edges": columns}}}});
    fake.answer_homes_with(Some(answer));
    let found = ask.column_agents("10").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((&*found[0].0, &*found[0].1[0].id), ("Doing", "robin"));
    assert_eq!(found[0].1.len(), 1);
    // As the page about it says, for a board that isn't there.
    let error = json!({"data": {"jira_view": {"__typename": "QueryError"}}});
    fake.answer_homes_with(Some(error));
    assert_eq!(ask.column_agents("10").unwrap(), []);
}

#[test]
fn pull_requests() {
    let fake = FakeJira::start();
    let ask = ask(&fake);
    let one = |name: &str, url: &str, status: &str, at: &str| json!({"name": name, "entityUrl": url, "status": status, "lastUpdated": at});
    let all = json!([
        one(
            "Old",
            "https://example.com/pull/1",
            "MERGED",
            "2026-01-01T10:00:00Z"
        ),
        one("Bad", "javascript:alert(1)", "OPEN", "2026-01-02T10:00:00Z"),
        one(
            "",
            "https://example.com/pull/3",
            "DRAFT",
            "2026-01-03T10:00:00Z"
        ),
    ]);
    let item = json!({"issueById": {"linkedPullRequests": {"details": all}}});
    fake.answer_homes_with(Some(json!({"data": {"jira": item}})));
    let found = ask.pull_requests(1).unwrap();
    let words = |it: &PullRequest| (it.name.clone(), it.state, it.is_draft);
    assert_eq!(
        found.iter().map(words).collect::<Vec<_>>(),
        [
            (
                "https://example.com/pull/3".into(),
                Some(PullRequestState::Open),
                true
            ),
            ("Old".into(), Some(PullRequestState::Merged), false),
        ]
    );
    // One that this person can't see.
    fake.answer_homes_with(Some(json!({"data": {"jira": {"issueById": null}}})));
    assert!(ask.pull_requests(1).is_err());
}

#[test]
fn waits_together() {
    let is_slow = |answer| matches!(answer, Err(ApiError::SlowDown { .. }));
    // On a question.
    let mut s = setup(1);
    let ask = Ask::new(s.syncer.client.clone(), &account());
    s.fake.fail_next(429, &[("Retry-After", "30")]);
    assert!(is_slow(ask.transitions(1)));
    s.fake.forget_requests();
    let result = s.syncer.round();
    assert!(matches!(
        result,
        Err(SyncError::Api(ApiError::SlowDown { .. }))
    ));
    assert_eq!(s.fake.requests(), Vec::<String>::new());

    // On sync, also with the client that the app gets.
    let mut s = setup(1);
    s.fake.fail_next(429, &[("Retry-After", "30")]);
    assert!(s.syncer.round().is_err());
    s.fake.forget_requests();
    let sync = SyncHandle::start(s.syncer);
    assert!(is_slow(sync.ask().transitions(1)));
    sync.stop();
    assert_eq!(s.fake.requests(), Vec::<String>::new());
}

#[test]
fn old_key() {
    let s = setup(3);
    s.fake.set_old_key("CD-9", 2);
    let ask = ask(&s.fake);
    assert_eq!(ask.find_key("AB-2").unwrap(), Some(2));
    assert_eq!(ask.find_key("CD-9").unwrap(), Some(2));
    assert_eq!(ask.find_key("CD-10").unwrap(), None);
    s.fake.forget_requests();
    for not_a_key in [
        "",
        "AB",
        "AB-",
        "-1",
        "AB-1/comment",
        "AB-1?x=1",
        "../AB-1",
        "AB-1-2",
    ] {
        assert_eq!(ask.find_key(not_a_key).unwrap(), None, "{not_a_key}");
    }
    assert_eq!(s.fake.requests(), Vec::<String>::new());
}

#[test]
fn file_comes_from_the_site() {
    let (fake, elsewhere) = (FakeJira::start(), FakeJira::start());
    let ask = ask(&fake);
    fake.fail_next_with(200, &[], "bytes that aren't JSON");
    assert_eq!(ask.file("7", false).unwrap(), b"bytes that aren't JSON");
    fake.fail_next_with(200, &[], "small");
    assert_eq!(ask.file("7", true).unwrap(), b"small");
    let expected = [
        "GET /rest/api/3/attachment/content/7 redirect=false",
        "GET /rest/api/3/attachment/thumbnail/7 redirect=false",
    ];
    assert_eq!(fake.requests(), expected);

    let target = format!("{}/file", elsewhere.address());
    fake.fail_next(303, &[("Location", &target)]);
    assert!(matches!(ask.file("7", false), Err(ApiError::Unexpected(_))));
    assert_eq!(elsewhere.requests(), Vec::<String>::new());
    assert_eq!(ask.file("8", false), Err(ApiError::NotFound));
}

#[test]
fn file_is_too_large() {
    let fake = FakeJira::start();
    let too_large = Err(ApiError::Unexpected("too much data".into()));
    // Only the start of it ever comes, so waiting for the rest would fail in another way.
    let length = (100 * 1024 * 1024 + 1).to_string();
    fake.fail_next_with(200, &[("Content-Length", &length)], "start");
    assert_eq!(ask(&fake).file("7", false), too_large);
}

/// From the test site. The first two are in the description of BTHR-4, the rest is what else
/// people put in a text.
#[test]
fn pictures_in_order() {
    let wide = r#"<p><span class="image-wrap" style=""><img src="https://example.atlassian.net/rest/api/3/attachment/content/10000" alt="b03-picture.png" width="50%" style="border: 0px solid black" /></span></p>"#;
    let small = |id: &str| {
        let site = "https://example.atlassian.net/rest/api/3/attachment/thumbnail";
        format!(
            r#"<p><span class="image-wrap" style=""><a id="{id}_thumb" href="/rest/api/3/attachment/content/{id}" title="a.png" file-preview-type="image"><jira-attachment-thumbnail url="{site}/{id}?default=false" jira-url="{site}/{id}" filename="a.png"><img src="{site}/{id}" data-attachment-name="a.png" /></jira-attachment-thumbnail></a></span></p>"#
        )
    };
    let bthr_4 = format!(
        "<h2><a name=\"Everything\"></a>Everything</h2>\n\n{wide}\n\n{}\n\n<!-- ADF macro (type = 'table') -->",
        small("10000")
    );
    let file = r#"<p>inline <span class="nobr"><a href="/rest/api/3/attachment/content/10011" title="notes.txt attached to AB-1" data-attachment-type="file" rel="noreferrer">notes.txt<sup><img class="rendericon" src="/images/icons/link_attachment_7.gif" alt="" border="0"/></sup></a></span></p>"#;
    let pasted = r#"<p><a href="https://example.atlassian.net/rest/api/3/attachment/content/10009" class="external-link" rel="nofollow noreferrer">a link</a></p>"#;
    let typed =
        r#"<p>/attachment/content/77 &lt;img src="/rest/api/3/attachment/content/78"&gt;</p>"#;
    let table = format!(
        "<table><tbody><tr><td class='confluenceTd'>{}</td></tr></tbody></table>",
        small("10012")
    );
    let comment = [file, pasted, typed, &table, &small("10010")].concat();

    let fake = FakeJira::start();
    fake.set_items(vec![item(1, TimeDelta::zero()), item(2, TimeDelta::zero())]);
    let path = "/rest/api/3/issue/1";
    let description = json!({"id": "1", "renderedFields": {"description": bthr_4}});
    fake.set_full_answer(path, description);
    let rendered = json!({"id": "5", "renderedBody": comment});
    fake.set_full_answer(&format!("{path}/comment/5"), rendered);
    let ask = ask(&fake);
    assert_eq!(ask.pictures(1, None).unwrap(), ["10000", "10000"]);
    assert_eq!(
        ask.pictures(1, Some("5")).unwrap(),
        ["10011", "10012", "10010"]
    );
    // Without a description.
    assert_eq!(ask.pictures(2, None).unwrap(), Vec::<String>::new());
    let requests = fake.requests();
    assert!(requests[0].ends_with("expand=renderedFields fields=description"));
    assert!(requests[1].ends_with("comment/5 expand=renderedBody"));
}

#[test]
fn pages_from_jira() {
    let fake = FakeJira::start();
    // Jira's order isn't the one of the ids.
    let all: Vec<u64> = (1..=12_000).map(|id| id * 7 % 12_001).collect();
    let items = all.iter().map(|id| item(*id, TimeDelta::zero()));
    fake.set_items(items.collect());
    let ask = ask(&fake);
    let query = jql::parse("created >= -1w ORDER BY created ASC").unwrap();
    let now = Utc::now();
    let run = |each: &mut dyn FnMut(&Results) -> bool| {
        ask_jira(&ask, &query, "votes", |id| id > 10, now, each)
    };

    let mut pages = Vec::new();
    let results = run(&mut |results| {
        pages.push(results.ids.len());
        true
    });
    let results = results.unwrap();
    assert_eq!(pages, [5_000, 10_000, 12_000]);
    assert!(results.ids == all && results.complete && results.missing == 10);
    let part = "votes".into();
    assert!(results.by == AnsweredBy::Jira { part, at: now });

    // Someone stops it after the second page.
    let two = run(&mut |results| results.ids.len() < 10_000).unwrap();
    assert!(two.ids == all[..10_000] && !two.complete && !two.failed);

    // The token stops working, and the last page has only what everyone can see.
    fake.before_page(3, |fake| fake.answer_as_anonymous(true));
    let two = run(&mut |_| true).unwrap();
    assert!(two.ids == all[..10_000] && two.failed);
    fake.answer_as_anonymous(false);

    // The connection drops after the second page.
    fake.before_page(3, |fake| fake.fail_next(500, &[]));
    let two = run(&mut |_| true).unwrap();
    assert!(two.ids == all[..10_000] && !two.complete);

    fake.fail_next(500, &[]);
    assert!(run(&mut |_| true).err() == Some(ApiError::Offline));
    fake.answer_as_anonymous(true);
    assert!(run(&mut |_| true).err() == Some(ApiError::SignIn));
}

#[test]
fn what_is_wrong_with_a_query() {
    let fake = FakeJira::start();
    let path = "/rest/api/3/jql/parse";
    let ask = ask(&fake);
    let errors = json!({"queries": [{"query": "foo = 1", "errors": ["No field foo"]}]});
    fake.set_answer(path, 200, errors);
    assert_eq!(ask.check("foo = 1").unwrap(), ["No field foo"]);
    fake.set_answer(path, 200, json!({"queries": [{"query": "a = 1"}]}));
    assert_eq!(ask.check("a = 1").unwrap(), Vec::<String>::new());
    fake.set_answer(path, 200, json!({}));
    assert!(matches!(ask.check("a"), Err(ApiError::Unexpected(_))));
}

#[test]
fn suggestions_of_jira() {
    let fake = FakeJira::start();
    let path = "/rest/api/3/jql/autocompletedata/suggestions";
    let answer = json!({"results": [
        {"value": "\"To Do\"", "displayName": "To <b>Do</b>"},
        {"value": "70121:kim", "displayName": "Kim &lt;kim&gt;"},
    ]});
    fake.set_answer(path, 200, answer);
    let ask = ask(&fake);
    let all = ask.suggestions("status", "do", None).unwrap();
    let shown: Vec<_> = all.iter().map(|it| (&*it.text, &*it.insert)).collect();
    assert_eq!(shown, [("To Do", "\"To Do\""), ("Kim <kim>", "70121:kim")]);
    ask.suggestions("status", "ki", Some("by")).unwrap();
    let requests = fake.requests();
    assert!(requests[0].ends_with("suggestions fieldName=status fieldValue=do"));
    let by = "fieldName=status fieldValue=ki predicateName=by predicateValue=ki";
    assert!(requests[1].ends_with(by));
}

#[test]
fn columns_of_a_filter_or_mine() {
    let fake = FakeJira::start();
    let column = |id: &str| json!({"label": "x", "value": id});
    let mine = json!([column("issuekey"), column("summary")]);
    fake.set_answer("/rest/api/3/user/columns", 200, mine);
    let path = "/rest/api/3/filter/5/columns";
    fake.set_answer(path, 200, json!([column("customfield_1")]));
    let ask = ask(&fake);
    let mine = Columns {
        fields: vec!["issuekey".into(), "summary".into()],
        from: ColumnsFrom::Mine,
    };
    assert_eq!(ask.columns(None).unwrap(), mine);
    let own = Columns {
        fields: vec!["customfield_1".into()],
        from: ColumnsFrom::Filter("5".into()),
    };
    assert_eq!(ask.columns(Some("5")).unwrap(), own);
    // One without columns of its own.
    assert_eq!(ask.columns(Some("6")).unwrap(), mine);
    fake.set_answer(path, 500, json!({}));
    assert_eq!(ask.columns(Some("5")), Err(ApiError::Offline));
}

#[test]
fn threads_of_comments() {
    let fake = FakeJira::start();
    let comments = json!({"total": 2, "comments": [{"id": "5"}, {"id": "6", "parentId": 5}]});
    fake.set_full_answer("/rest/api/3/issue/1/comment", comments);
    let threads = ask(&fake).threads(1).unwrap();
    assert_eq!(threads.len(), 2);
    assert_eq!((&threads["5"], &threads["6"]), (&None, &Some("5".into())));
}

#[test]
fn estimate_of_a_board() {
    let fake = FakeJira::start();
    fake.put_item(item(1, TimeDelta::zero()));
    assert_eq!(ask(&fake).estimate(1, "7"), Ok(None));
    fake.set_field(1, ESTIMATE, json!(2.5));
    assert_eq!(ask(&fake).estimate(1, "7"), Ok(Some(2.5)));
}

#[test]
fn stand_in_reaches_nothing() {
    let sync = SyncHandle::stand_in(|_| {});
    assert_eq!(sync.ask().query("anything", 1), Err(ApiError::Offline));
    sync.stop();
}

#[test]
fn people_for_a_new_one() {
    let fake = FakeJira::start();
    let kim = json!([{"accountId": "kim", "displayName": "Kim", "accountType": "atlassian"}]);
    for name in ["assignable", "viewissue"] {
        fake.set_answer(&format!("/rest/api/3/user/{name}/search"), 200, kim.clone());
    }
    let ask = ask(&fake);
    assert_eq!(ask.assignable(Among::Space("AB"), "k").unwrap().len(), 1);
    assert_eq!(ask.mentionable(Among::Space("AB"), "k").unwrap().len(), 1);
    assert_eq!(
        fake.requests(),
        [
            "GET /rest/api/3/user/assignable/search maxResults=1000 project=AB query=k",
            "GET /rest/api/3/user/viewissue/search maxResults=1000 projectKey=AB query=k",
        ]
    );
}

#[test]
fn empty_sprints() {
    let mut s = setup(1);
    let board = |id: u64| json!({"id": id, "name": format!("Board {id}"), "type": "scrum"});
    let boards = vec![board(1), board(2), board(3), board(4)];
    s.fake.set_references(RefKind::Board, boards);
    let sprint = |id: u64, state: &str| json!({"id": id, "name": format!("Sprint {id}"), "state": state, "originBoardId": 1});
    let sprints = |board: u64, status, all: Value| {
        let path = format!("/rest/agile/1.0/board/{board}/sprint");
        s.fake.set_answer(&path, status, all);
    };
    let page = |all: Vec<Value>| json!({"values": all, "isLast": true});
    sprints(1, 200, page(vec![sprint(1, "active"), sprint(2, "future")]));
    sprints(
        2,
        400,
        json!({"errorMessages": ["This board has no sprints"]}),
    );
    // Of a team-managed space, and with one of another board.
    sprints(3, 200, page(vec![sprint(2, "future"), sprint(3, "future")]));
    let learned = s.syncer.forms.learned.clone();
    let ask = ask(&s.fake).leaving(learned, None);
    let found = ask.sprints("7").unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|it| (it.id, it.active, &*it.board, it.json()["state"].clone()))
        .collect();
    assert_eq!(
        found,
        [
            (1, true, "Board 1", json!("active")),
            (2, false, "Board 1", json!("future")),
            (3, false, "Board 3", json!("future")),
        ]
    );
    let requests = s.fake.requests();
    assert!(requests[0].contains("projectKeyOrId=7"), "{requests:?}");
    assert!(requests[1].contains("state=active,future"), "{requests:?}");
    // Queries know them from then on.
    s.syncer.round().unwrap();
    assert_eq!(s.app.references(RefKind::Sprint).unwrap().len(), 3);
    s.fake.break_path(Some(("/board/3/sprint", 503)));
    assert!(ask.sprints("7").is_err());
}

#[test]
fn levels() {
    let mut s = setup(1);
    let path = "/rest/api/3/classification-levels";
    let asked = |s: &Setup| {
        let requests = s.fake.requests();
        requests.iter().filter(|line| line.contains(path)).count()
    };
    let ask_with = |s: &Setup, levels| ask(&s.fake).leaving(s.syncer.forms.learned.clone(), levels);
    s.fake.set_answer(path, 403, json!({}));
    let ask = ask_with(&s, None);
    assert!(ask.levels().unwrap().is_empty());
    let level = json!({"id": "ari:1", "name": "Restricted", "color": "RED", "description": ""});
    let answer = json!({"classifications": [level]});
    s.fake.set_answer(path, 200, answer);
    let found = ask.levels().unwrap().remove(0);
    assert_eq!(
        (&*found.name, found.colour.as_deref()),
        ("Restricted", Some("RED"))
    );
    assert_eq!(found.description, None);
    assert_eq!(asked(&s), 2);
    assert_eq!(ask.levels().unwrap().len(), 1);
    assert_eq!(asked(&s), 2);

    // The next start has them too, for a day. After that an error leaves the old ones.
    s.syncer.round().unwrap();
    let (at, all) = s.app.levels().unwrap().unwrap();
    assert_eq!(all.len(), 1);
    s.fake.set_answer(path, 403, json!({}));
    let ask = ask_with(&s, Some((at, all.clone())));
    assert_eq!((ask.levels().unwrap().len(), asked(&s)), (1, 2));
    let ask = ask_with(&s, Some((at - TimeDelta::days(2), all)));
    assert_eq!((ask.levels().unwrap().len(), asked(&s)), (1, 3));
}

#[test]
fn labels_and_groups() {
    let fake = FakeJira::start();
    let found = json!({"results": [{"value": "plain"}, {"value": "\"q\\\"r\""}]});
    fake.set_answer("/rest/api/3/jql/autocompletedata/suggestions", 200, found);
    let found = json!({"groups": [{"name": "devs", "groupId": "g-1"}]});
    fake.set_answer("/rest/api/3/groups/picker", 200, found);
    let ask = ask(&fake);
    assert_eq!(ask.labels("p").unwrap(), ["plain", "q\"r"]);
    assert_eq!(&*ask.groups("d").unwrap()[0].id, "g-1");
}

/// What Jira answers about a space, with work types 5 and 6.
fn forms_of_a_space(fake: &FakeJira, space: &str) {
    let base = &format!("/rest/api/3/issue/createmeta/{space}/issuetypes");
    let types = json!([{"id": "5", "name": "Task"}, {"id": "6", "name": "Bug"}]);
    fake.set_answer(base, 200, json!({"issueTypes": types, "total": 2}));
    for id in ["5", "6"] {
        let summary = json!({"fieldId": "summary", "name": "Summary", "required": true,
            "schema": {"type": "string", "system": "summary"}, "operations": ["set"]});
        let reporter = json!({"fieldId": "reporter", "name": "Reporter", "required": true,
            "hasDefaultValue": true, "schema": {"type": "user", "system": "reporter"},
            "operations": ["set"]});
        let answer = json!({"fields": [reporter, summary], "total": 2});
        fake.set_answer(&format!("{base}/{id}"), 200, answer);
    }
    let statuses = json!([{"id": "5", "name": "Task", "statuses": [status("1"), status("2")]}]);
    let url = format!("/rest/api/3/project/{space}/statuses");
    fake.set_answer(&url, 200, statuses);
    let may = json!({"permissions": {"EDIT_ISSUES": {"havePermission": true},
        "DELETE_ISSUES": {"havePermission": false}}});
    fake.set_answer("/rest/api/3/mypermissions", 200, may);
}

#[test]
fn forms_of_the_open_board() {
    let mut s = setup(1);
    forms_of_a_space(&s.fake, "1");
    let open = |s: &Setup| {
        let board = OpenBoard {
            id: "9".into(),
            asks: Vec::new(),
            spaces: vec!["1".into()],
        };
        *s.syncer.boards.slot.lock().unwrap() = Some(Some(board));
    };
    let asked = |s: &Setup| {
        let requests = s.fake.requests();
        s.fake.forget_requests();
        let asked = |line: &&String| line.contains("createmeta") || line.contains("mypermissions");
        requests.iter().filter(asked).count()
    };
    s.syncer.round().unwrap();
    assert_eq!(asked(&s), 0);
    open(&s);
    s.syncer.round().unwrap();
    assert_eq!(asked(&s), 4);
    let form = |s: &Setup, work_type| s.app.form("1", work_type, Purpose::Create).unwrap();
    let task = form(&s, "5").unwrap();
    assert_eq!(
        describe(&task.fields),
        ["summary*: text", "reporter: person"]
    );
    assert_eq!(task.statuses.len(), 2);
    assert!(form(&s, "6").unwrap().statuses.is_empty());
    assert!(form(&s, "7").is_none());
    assert!(s.app.form("1", "5", Purpose::Edit).unwrap().is_none());
    let may = s.app.may("1").unwrap().unwrap();
    assert!(may.edit && !may.delete && !may.create);
    assert!(s.app.may("2").unwrap().is_none());
    // A business space has a list, and no board.
    forms_of_a_space(&s.fake, "2");
    *s.syncer.boards.space.lock().unwrap() = vec!["2".into()];
    s.syncer.fetch_forms(Utc::now()).unwrap();
    assert!(s.app.may("2").unwrap().is_some());
    *s.syncer.boards.space.lock().unwrap() = Vec::new();
    s.fake.forget_requests();

    // Once a day.
    s.syncer.fetch_forms(Utc::now()).unwrap();
    assert_eq!(asked(&s), 0);
    s.syncer
        .fetch_forms(Utc::now() + TimeDelta::hours(25))
        .unwrap();
    assert_eq!(asked(&s), 4);

    // A dead token gives empty ones, and they don't replace what is here.
    s.fake.answer_as_anonymous(true);
    let later = Utc::now() + TimeDelta::hours(60);
    assert!(s.syncer.fetch_forms(later).is_err());
    assert!(s.app.may("1").unwrap().unwrap().edit);
}

/// Such as from a page. The next one can be without a connection.
#[test]
fn forms_of_where_someone_creates() {
    let mut s = setup(1);
    forms_of_a_space(&s.fake, "1");
    let new = crate::edits::NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB", "projectTypeKey": "software"}),
        work_type: json!({"id": "5", "name": "Task"}),
        fields: json!({"summary": "New"}).as_object().unwrap().clone(),
        status: StatusRef::of(&status("1")).unwrap(),
        chosen: false,
    };
    let id = crate::edits::new_id();
    let new = Change::Create(new);
    s.app.add_edit(id, new, Utc::now()).unwrap();
    assert!(s.app.create_types("1").unwrap().is_none());
    s.syncer.fetch_forms(Utc::now()).unwrap();
    assert!(s.app.create_types("1").unwrap().is_some());

    // Also after a restart they don't get old.
    let store = Store::open(&s.path, &s.key).unwrap();
    let mut again = Syncer::new(
        s.fake.client(),
        store,
        account(),
        async_channel::unbounded().0,
    );
    s.fake.forget_requests();
    again
        .fetch_forms(Utc::now() + TimeDelta::hours(25))
        .unwrap();
    let asked = s.fake.requests();
    assert!(asked.iter().any(|line| line.contains("createmeta")));

    // A space that is gone isn't asked for again.
    let url = "/rest/api/3/project/1/statuses";
    s.fake.set_answer(url, 404, json!({}));
    again
        .fetch_forms(Utc::now() + TimeDelta::hours(50))
        .unwrap();
    again.forms.not_before.clear();
    s.fake.forget_requests();
    again
        .fetch_forms(Utc::now() + TimeDelta::hours(75))
        .unwrap();
    assert!(s.fake.requests().is_empty());
}

#[test]
fn a_space_without_forms_doesnt_stop_sync() {
    let mut s = setup(1);
    let board = OpenBoard {
        id: "9".into(),
        asks: Vec::new(),
        spaces: vec!["1".into()],
    };
    *s.syncer.boards.slot.lock().unwrap() = Some(Some(board));
    s.syncer.round().unwrap();
    s.fake.forget_requests();
    s.syncer.round().unwrap();
    let requests = s.fake.requests();
    assert!(!requests.iter().any(|line| line.contains("mypermissions")));
}

#[test]
fn edit_form_is_kept() {
    let mut s = setup(1);
    let mut item = s.fake.get_item(1);
    item["fields"]["issuetype"] = json!({"id": "5"});
    item["editmeta"] = json!({"fields": {
        "timetracking": {"name": "Time", "schema": {"type": "timetracking"}, "operations": ["set"]},
    }});
    s.fake.put_item(item);
    let field = json!({"id": "timeoriginalestimate", "name": "Oorspronkelijke schatting"});
    s.fake.set_references(RefKind::Field, vec![field]);
    s.syncer.refresh_references().unwrap();
    let ask = ask(&s.fake).leaving(s.syncer.forms.learned.clone(), None);
    assert_eq!(ask.edit_form(1).unwrap().len(), 2);
    s.syncer.round().unwrap();
    let form = s.app.form("1", "5", Purpose::Edit).unwrap().unwrap();
    // In the language of the site where Jira gives one.
    let names: Vec<_> = form.fields.iter().map(|field| &*field.name).collect();
    assert_eq!(names, ["Oorspronkelijke schatting", "Remaining estimate"]);
    assert!(form.at > Utc::now() - TimeDelta::minutes(1));
}
