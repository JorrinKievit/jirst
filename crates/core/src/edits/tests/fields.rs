//! Fields, lists and estimates as pending edits.

use super::*;
use crate::{
    board::{Backlog, BoardKind, BoardSettings, LimitCounts},
    duration::WorkTime,
    facts::Fact,
    fake_jira::{ESTIMATE, SPRINT, TIME_BOARD, sprint},
    forms::Purpose,
    jql::{Names, parse},
    model::{RefKind, Reference},
    search::{self, FoundIn},
    sync::CHANGES_FOCUSED,
};

const PICKER: &str = "com.atlassian.jira.plugin.system.customfieldtypes";

fn field(field: &str, from: Value, to: Value) -> Change {
    Change::Field {
        field: field.into(),
        name: field.into(),
        from,
        to,
    }
}

fn items(field: &str, add: &[&str], remove: &[&str]) -> Change {
    let values = |all: &[&str]| all.iter().map(|it| json!(it)).collect();
    Change::Items {
        field: field.into(),
        name: field.into(),
        add: values(add),
        remove: values(remove),
    }
}

fn estimate(board: &str, from: Option<f64>, to: Option<f64>) -> Change {
    Change::Estimate {
        board: board.into(),
        field: ESTIMATE.into(),
        from,
        to,
    }
}

fn named(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name})
}

/// The fields and sprints that queries and teams go by.
fn add_lists(store: &mut Store) {
    let reference = |kind, id: &str, name: &str, json: Value| Reference {
        kind,
        id: id.into(),
        name: name.into(),
        json,
    };
    let field = |id: &str, kind: &str, custom: &str| {
        let json = json!({"clauseNames": [id], "schema": {"type": kind, "custom": custom}});
        reference(RefKind::Field, id, id, json)
    };
    let fields = [
        field("priority", "priority", ""),
        field("labels", "array", ""),
        field("parent", "issuelink", ""),
        field("duedate", "date", ""),
        field(SPRINT, "array", "com.pyxis.greenhopper.jira:gh-sprint"),
        field("customfield_1", "team", &format!("{PICKER}:atlassian-team")),
        field("customfield_2", "option", &format!("{PICKER}:select")),
        field("customfield_3", "user", &format!("{PICKER}:userpicker")),
        field(ESTIMATE, "number", &format!("{PICKER}:float")),
    ];
    store.replace_references(RefKind::Field, &fields).unwrap();
    let priority = reference(RefKind::Priority, "2", "High", json!({"id": "2"}));
    store
        .replace_references(RefKind::Priority, &[priority])
        .unwrap();
    let sprints = [(3, "closed"), (4, "active"), (5, "future")]
        .map(|(id, state)| reference(RefKind::Sprint, &id.to_string(), "x", sprint(id, state)));
    store.replace_references(RefKind::Sprint, &sprints).unwrap();
}

pub(super) fn with_lists() -> Setup {
    let mut s = setup();
    add_lists(&mut s.syncer.store);
    s
}

/// Whether a query finds `AB-1` in the local copy.
fn finds(store: &Store, jql: &str) -> bool {
    let index = Index::load(store).unwrap();
    let names = Names::load(store, ACCOUNT_ID).unwrap();
    let query = parse(jql).unwrap_or_else(|_| panic!("{jql}"));
    let bound = query.bind(&names, &index, Utc::now());
    let bound = bound.unwrap_or_else(|_| panic!("only Jira can answer {jql}"));
    bound.matches(index.item(1).unwrap())
}

pub(super) fn board(id: &str, kind: BoardKind) -> BoardSettings {
    BoardSettings {
        id: id.into(),
        kind,
        filter: None,
        filter_id: None,
        sub_filter: None,
        columns: Vec::new(),
        limits: LimitCounts::None,
        custom_filters: Vec::new(),
        sprints: Vec::new(),
        backlog: Backlog::None,
        rank_field: String::new(),
        estimate: Some(ESTIMATE.into()),
    }
}

// The store.

#[test]
fn every_kind_of_field_shows() {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let group = json!({"groupId": "g-1", "name": "Developers"});
    let cascade = json!({"id": "1", "value": "Fruit", "child": {"id": "2", "value": "Pear"}});
    let parent = json!({"id": "2", "key": "AB-2", "fields": {"summary": "Epic"}});
    let level = json!({"id": "ari:1", "name": "Restricted"});
    let roles = json!({"issuerestrictions": {"projectrole": [named("1", "Admins")]}});
    let one = |id: &str, name: &str| {
        Some(Fact::Items(std::sync::Arc::new([crate::facts::Named {
            id: id.into(),
            name: name.into(),
        }])))
    };
    let team = named("0e25a1f2", "Red team");
    for (id, to, fact, jql) in [
        (
            "priority",
            named("2", "High"),
            one("2", "High"),
            "priority = High",
        ),
        (
            "customfield_2",
            json!({"id": "9", "value": "Red"}),
            one("9", "Red"),
            "customfield_2 = Red",
        ),
        (
            "customfield_3",
            kim.clone(),
            one("kim", "Kim"),
            "customfield_3 = kim",
        ),
        ("customfield_9", json!([kim]), one("kim", "Kim"), ""),
        ("customfield_9", group.clone(), one("g-1", "Developers"), ""),
        (
            "customfield_9",
            json!([group]),
            one("g-1", "Developers"),
            "",
        ),
        ("customfield_9", cascade, one("1", "Fruit - Pear"), ""),
        ("customfield_1", team, one("0e25a1f2", "Red team"), ""),
        ("parent", parent, one("2", "AB-2"), "parent = AB-2"),
        ("issuetype", named("5", "Bug"), one("5", "Bug"), ""),
        ("security", named("7", "Staff"), one("7", "Staff"), ""),
        ("customfield_9", level, one("ari:1", "Restricted"), ""),
        ("issuerestriction", roles, Some(Fact::Long("".into())), ""),
        (
            "summary",
            json!("Better"),
            Some(Fact::Text("Better".into())),
            "",
        ),
        (
            "environment",
            text("On my computer"),
            Some(Fact::Long("On my computer".into())),
            "",
        ),
        (
            "customfield_9",
            json!("https://example.com"),
            Some(Fact::Text("https://example.com".into())),
            "",
        ),
        (
            ESTIMATE,
            json!(3),
            Some(Fact::Number(3.0)),
            "customfield_10041 = 3",
        ),
        (
            "duedate",
            json!("2026-12-24"),
            Some(Fact::Date("2026-12-24".parse().unwrap())),
            "duedate = 2026-12-24",
        ),
        (
            "customfield_9",
            json!("2026-12-24T10:00:00.000+0100"),
            Some(Fact::Time("2026-12-24T09:00:00Z".parse().unwrap())),
            "",
        ),
        (
            "timeoriginalestimate",
            json!(5400),
            Some(Fact::Number(5400.0)),
            "",
        ),
        (
            SPRINT,
            sprint(4, "active"),
            one("4", "Sprint 4"),
            "customfield_10020 in openSprints()",
        ),
    ] {
        let mut s = with_lists();
        s.syncer
            .store
            .set_setting(crate::store::TIME_ZONE, "UTC")
            .unwrap();
        s.add(1, field(id, Value::Null, to.clone()));
        let shown = s.shown(1).fields[id].clone();
        let expected = if id == SPRINT { json!([to]) } else { to };
        assert_eq!(shown, expected, "{id}");
        let facts = s.syncer.store.facts("AB-1").unwrap().unwrap();
        assert!(facts.get(id) == fact.as_ref(), "{id}: {:?}", facts.get(id));
        assert!(jql.is_empty() || finds(&s.syncer.store, jql), "{jql}");
        // And away again.
        s.add(1, field(id, shown, Value::Null));
        assert_eq!(s.edits(), [], "{id}");
        s.add(1, field(id, json!("something"), Value::Null));
        assert!(s.shown(1).fields.get(id).is_none(), "{id}");
    }

    let mut s = with_lists();
    s.add(1, items("labels", &["a", "b"], &[]));
    assert_eq!(s.shown(1).fields["labels"], json!(["a", "b"]));
    assert!(finds(&s.syncer.store, "labels = a"));
    s.add(1, estimate("7", None, Some(5.0)));
    assert!(finds(&s.syncer.store, "customfield_10041 = 5"));

    // The text next to the seconds, for a site with days of its own.
    let time = WorkTime {
        hours_per_day: 6.0,
        ..WorkTime::default()
    };
    let time = serde_json::to_string(&time).unwrap();
    s.syncer
        .store
        .set_setting(crate::store::WORK_TIME, &time)
        .unwrap();
    s.add(1, field("timeestimate", Value::Null, json!(7 * 3600)));
    let shown = s.shown(1).fields["timetracking"].clone();
    assert_eq!(
        shown,
        json!({"remainingEstimate": "1d 1h", "remainingEstimateSeconds": 25200})
    );
}

#[test]
fn search_finds_new_values() {
    let mut s = setup();
    s.add(
        1,
        field(
            "summary",
            json!("Made-up work item 1"),
            json!("Zebra crossing"),
        ),
    );
    s.add(1, field("description", Value::Null, text("A long giraffe")));
    let index = Index::load(&s.syncer.store).unwrap();
    for (words, found_in) in [
        ("zebra", FoundIn::Summary),
        ("giraffe", FoundIn::Description),
    ] {
        let hits = search::find(words, &index, &s.syncer.store, 9).unwrap();
        assert_eq!((hits.len(), hits[0].id, hits[0].found_in), (1, 1, found_in));
    }
}

#[test]
fn one_edit_per_field_still() {
    let mut s = setup();
    let (low, high) = (named("4", "Low"), named("2", "High"));
    s.add(1, field("priority", low.clone(), high.clone()));
    s.add(1, field("duedate", Value::Null, json!("2026-12-24")));
    s.add(1, field("priority", high.clone(), named("1", "Highest")));
    assert_eq!(s.edits().len(), 2);
    assert_eq!(s.edits()[0].change.words(), "priority: Low to Highest");
    s.add(1, field("priority", named("1", "Highest"), low.clone()));
    assert_eq!(s.edits().len(), 1);
    // The same field, by the board and by the work item.
    s.add(1, estimate("7", None, Some(3.0)));
    s.add(1, field(ESTIMATE, json!(3), json!(5)));
    assert_eq!(s.edits().len(), 2);

    let mut s = setup();
    s.fake.set_field(1, "labels", json!(["old"]));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, items("labels", &["a", "b"], &["old"]));
    s.add(1, items("labels", &["c", "old"], &["a"]));
    assert!(s.edits()[0].change == items("labels", &["b", "c"], &[]));
    assert_eq!(s.edits().len(), 1);
    s.add(1, items("components", &["x"], &[]));
    assert_eq!(s.edits().len(), 2);
    s.add(1, items("labels", &[], &["b", "c"]));
    s.add(1, items("components", &[], &["x"]));
    s.add(1, items("labels", &[], &[]));
    assert_eq!(s.edits(), []);

    // Not while Jira can have it.
    s.add(1, items("labels", &["a"], &[]));
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.add(1, items("labels", &[], &["a"]));
    assert_eq!(s.edits().len(), 2);
    assert_eq!(s.shown(1).fields["labels"], json!(["old"]));

    // The assignee has an edit of its own.
    let mut s = setup();
    s.add(1, assign(None, Some("kim")));
    let kim = json!({"accountId": "kim", "displayName": "kim"});
    s.add(1, field("assignee", kim, Value::Null));
    assert_eq!(s.edits(), []);
}

#[test]
fn no_comment_in_a_service_space() {
    let project = |s: &Setup, kind: &str| {
        let project = json!({"id": "1", "key": "AB", "projectTypeKey": kind});
        s.fake.set_field(1, "project", project);
        s.syncer.client.work_items(&[1]).unwrap()
    };
    let mut s = setup();
    let item = project(&s, "service_desk");
    s.syncer.store.save_work_items(&item).unwrap();
    refuses_comments(&mut s);
    // Known only from the list of spaces.
    let mut s = setup();
    let json = json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"});
    let space = Reference {
        kind: RefKind::Space,
        id: "1".into(),
        name: "AB".into(),
        json,
    };
    let store = &mut s.syncer.store;
    store.replace_references(RefKind::Space, &[space]).unwrap();
    refuses_comments(&mut s);
    // Any other space is fine.
    let mut s = setup();
    let item = project(&s, "software");
    s.syncer.store.save_work_items(&item).unwrap();
    s.add(1, say("Hello"));
}

fn refuses_comments(s: &mut Setup) {
    let store = &mut s.syncer.store;
    let now = Utc::now();
    for change in [say("Hello"), edit_comment("7", "Old", "New")] {
        let result = store.add_edit(1, change, now);
        assert!(matches!(result, Err(EditError::ServiceSpace)));
    }
    let result = store.add_move(1, go("1", "2"), Some(say("Hello")), now);
    assert!(matches!(result, Err(EditError::ServiceSpace)));
    assert_eq!(s.edits(), []);
    // Taking one away shows nothing to anyone.
    s.add(1, delete_comment("7", "Old"));
}

#[test]
fn drafts_side_by_side() {
    let mut s = setup();
    let comment = Draft::Markdown("Still wri".into());
    let description = Draft::Document(text("Half a sto"));
    let store = &mut s.syncer.store;
    store.set_draft(1, "comment", Some(&comment)).unwrap();
    store
        .set_draft(1, "description", Some(&description))
        .unwrap();
    s.restart();
    let store = &mut s.syncer.store;
    assert_eq!(store.draft(1, "comment").unwrap(), Some(comment));
    assert_eq!(
        store.draft(1, "description").unwrap(),
        Some(description.clone())
    );
    assert_eq!(store.draft(2, "comment").unwrap(), None);
    assert_eq!(store.draft_places(1).unwrap(), ["comment", "description"]);
    assert!(store.draft_places(2).unwrap().is_empty());
    store.set_draft(1, "comment", None).unwrap();
    assert_eq!(store.draft(1, "comment").unwrap(), None);
    assert_eq!(store.draft(1, "description").unwrap(), Some(description));

    // What was written is an edit or a draft, never both.
    let comment = || Change::AddComment {
        body: text("Done"),
        to_customer: false,
        reply_to: None,
    };
    let gone = store.add_edit_of_draft(99, comment(), &["description"], Utc::now());
    assert!(gone.is_err());
    assert_eq!(store.draft_places(1).unwrap(), ["description"]);
    store
        .add_edit_of_draft(1, comment(), &["description"], Utc::now())
        .unwrap();
    assert!(store.draft_places(1).unwrap().is_empty());
    assert_eq!(store.edits().unwrap().len(), 1);
}

#[test]
fn words_for_every_kind() {
    let (low, high) = (named("4", "Low"), named("2", "High"));
    let long = "A summary that goes on and on, and then goes on a little more after that";
    let pear = json!({"id": "1", "value": "Fruit", "child": {"id": "2", "value": "Pear"}});
    let parent = json!({"id": "2", "key": "AB-2", "fields": {"summary": "Epic"}});
    let time = json!("2026-12-24T10:00:00.000+0100");
    for (change, words) in [
        (go("1", "2"), "Status: Status 1 to Status 2"),
        (action(), "Ping"),
        (assign(None, Some("kim")), "Assignee: Unassigned to kim"),
        (rank(Place::Before(3), "x"), "New place in the order"),
        (say("Hello"), "New comment: Hello"),
        (edit_comment("7", "Old", "New"), "Changed comment: New"),
        (delete_comment("7", "Old"), "Deleted comment: Old"),
        (field("Priority", low, high), "Priority: Low to High"),
        (field("Description", Value::Null, text("Hi")), "Description"),
        (field("Summary", json!("Short"), json!(long)), "Summary"),
        (field("Notes", Value::Null, json!("a\nb")), "Notes"),
        (
            field("Kind", Value::Null, pear),
            "Kind: None to Fruit - Pear",
        ),
        (field("Parent", parent, Value::Null), "Parent: AB-2 to None"),
        (
            field("Sprint", Value::Null, sprint(4, "active")),
            "Sprint: None to Sprint 4",
        ),
        (
            field("Start", Value::Null, time),
            "Start: None to 2026-12-24 10:00",
        ),
        (
            field("timeestimate", json!(0), json!(9 * 3600)),
            "timeestimate: None to 9h",
        ),
        (
            items("Labels", &["a", "b"], &["c"]),
            "Labels: add a, b; remove c",
        ),
        (estimate("7", Some(3.0), Some(2.5)), "Estimate: 3 to 2.5"),
        (estimate("7", Some(3.0), None), "Estimate: 3 to None"),
    ] {
        assert_eq!(change.words(), words);
    }
}

// Sending.

/// Jira refuses its own empty shape.
#[test]
fn no_restriction() {
    let nobody = json!({"issuerestrictions": {}, "shouldDisplay": true});
    let sent = |value: &Value| crate::edits::fields::for_jira(value, false);
    assert_eq!(sent(&nobody), Value::Null);
    // What Jirst can't read never opens the work item to everyone.
    let groups = json!({"issuerestrictions": {"group": [{"name": "Crew"}]}});
    let nameless = json!({"issuerestrictions": {"projectrole": [{"name": "Crew"}]}});
    assert!(sent(&groups) == groups && sent(&nameless) == nameless);
}

#[test]
fn sends_each_field() {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let group = json!({"groupId": "g-1", "name": "Developers"});
    let pear = json!({"id": "1", "value": "Fruit", "child": {"id": "2", "value": "Pear"}});
    let parent = json!({"id": "2", "key": "AB-2", "fields": {"summary": "Epic"}});
    let roles = json!({"issuerestrictions": {"projectrole": [named("1", "Admins")]}, "shouldDisplay": true});
    let one = |field: &str, value: Value| json!({"fields": {field: value}});
    for (id, to, body) in [
        (
            "priority",
            named("2", "High"),
            one("priority", json!({"id": "2"})),
        ),
        (
            "customfield_2",
            json!({"id": "9", "value": "Red"}),
            one("customfield_2", json!({"id": "9"})),
        ),
        (
            "customfield_9",
            json!([named("9", "Red")]),
            one("customfield_9", json!([{"id": "9"}])),
        ),
        (
            "reporter",
            kim.clone(),
            one("reporter", json!({"accountId": "kim"})),
        ),
        (
            "customfield_9",
            json!([kim]),
            one("customfield_9", json!([{"accountId": "kim"}])),
        ),
        (
            "customfield_9",
            group,
            one("customfield_9", json!({"groupId": "g-1"})),
        ),
        (
            "customfield_9",
            pear,
            one("customfield_9", json!({"id": "1", "child": {"id": "2"}})),
        ),
        (
            "security",
            named("7", "Staff"),
            one("security", json!({"id": "7"})),
        ),
        (
            "customfield_9",
            named("ari:1", "Secret"),
            one("customfield_9", json!({"id": "ari:1"})),
        ),
        (
            "issuerestriction",
            roles,
            one(
                "issuerestriction",
                json!({"projectrole": [{"restrictionValue": "1"}]}),
            ),
        ),
        (
            "customfield_1",
            named("0e25a1f2", "Red team"),
            one("customfield_1", json!("0e25a1f2")),
        ),
        ("parent", parent, one("parent", json!({"id": "2"}))),
        (
            "issuetype",
            named("5", "Bug"),
            one("issuetype", json!({"id": "5"})),
        ),
        (SPRINT, sprint(4, "active"), json!({"issues": ["1"]})),
        ("summary", json!("Better"), one("summary", json!("Better"))),
        (
            "description",
            text("**Hi**"),
            one("description", text("**Hi**")),
        ),
        (
            "duedate",
            json!("2026-12-24"),
            one("duedate", json!("2026-12-24")),
        ),
        (
            "customfield_9",
            json!(2.5),
            one("customfield_9", json!(2.5)),
        ),
        (
            "timeoriginalestimate",
            json!(12600),
            one("timetracking", json!({"originalEstimate": "210m"})),
        ),
        (
            "timeestimate",
            json!(5400),
            one("timetracking", json!({"remainingEstimate": "90m"})),
        ),
    ] {
        let mut s = with_lists();
        // Something else to start with, or there would be nothing to change.
        let from = if id == "summary" {
            json!("Made-up work item 1")
        } else {
            Value::Null
        };
        s.add(1, field(id, from, to));
        s.send().unwrap();
        let request = match id {
            SPRINT => "POST /rest/agile/1.0/sprint/4/issue",
            _ => "PUT /rest/api/3/issue/1",
        };
        assert_eq!(s.fake.writes(), [(request.into(), body)], "{id}");
        assert_eq!(s.edits(), [], "{id}");
        let jira = s.syncer.client.work_items(&[1]).unwrap().remove(0);
        assert!(s.shown(1) == jira, "{id}");
    }
    // Emptied.
    for (id, was, body) in [
        (
            "parent",
            json!({"id": "2", "key": "AB-2"}),
            one("parent", Value::Null),
        ),
        (
            SPRINT,
            json!([sprint(4, "active")]),
            json!({"issues": ["1"]}),
        ),
        (
            "timeoriginalestimate",
            json!(3600),
            one("timetracking", json!({"originalEstimate": "0m"})),
        ),
    ] {
        let mut s = with_lists();
        s.fake.set_field(1, id, was.clone());
        s.add(1, field(id, was, Value::Null));
        s.send().unwrap();
        assert_eq!(s.fake.writes()[0].1, body);
        assert_eq!(s.edits(), []);
    }
}

#[test]
fn items_never_conflict() {
    let mut s = setup();
    s.fake.set_field(1, "labels", json!(["old", "keep"]));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, items("labels", &["ours"], &["old"]));
    s.fake
        .set_field(1, "labels", json!(["old", "keep", "theirs"]));
    s.send().unwrap();
    let body = json!({"update": {"labels": [{"add": "ours"}, {"remove": "old"}]}});
    assert_eq!(s.fake.writes()[0].1, body);
    assert_eq!(s.edits(), []);
    assert_eq!(
        s.shown(1).fields["labels"],
        json!(["keep", "theirs", "ours"])
    );

    // By id, and only what Jira doesn't have yet.
    s.fake
        .set_field(1, "components", json!([named("1", "API")]));
    let change = Change::Items {
        field: "components".into(),
        name: "Components".into(),
        add: vec![named("1", "Api"), named("2", "App")],
        remove: vec![named("3", "Gone")],
    };
    s.add(1, change);
    s.send().unwrap();
    let body = json!({"update": {"components": [{"add": {"id": "2"}}]}});
    assert_eq!(s.fake.writes()[1].1, body);
}

#[test]
fn field_conflict() {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    for (id, from, to, theirs) in [
        (
            "priority",
            named("4", "Low"),
            named("2", "High"),
            named("1", "Highest"),
        ),
        ("summary", json!("Old"), json!("Ours"), json!("Theirs")),
        ("description", text("Old"), text("Ours"), text("Theirs")),
        ("reporter", Value::Null, json!({"accountId": "lee"}), kim),
        ("timeestimate", json!(3600), json!(7200), json!(60)),
        (
            SPRINT,
            Value::Null,
            sprint(4, "active"),
            sprint(5, "future"),
        ),
    ] {
        let mut s = with_lists();
        s.fake.set_field(
            1,
            id,
            if id == SPRINT {
                json!([theirs])
            } else {
                theirs.clone()
            },
        );
        s.add(1, field(id, from, to));
        s.send().unwrap();
        assert_eq!(s.writes(), Vec::<String>::new(), "{id}");
        let edit = s.edits().remove(0);
        assert!(edit.state == EditState::Conflict { theirs }, "{id}");
        s.syncer.store.retry_edit(edit.id, None).unwrap();
        s.send().unwrap();
        assert_eq!(
            (s.edits().len(), s.writes().len()),
            (0, 1),
            "keep mine: {id}"
        );
    }
    // What only looks different.
    let kim = |name: &str| json!({"accountId": "kim", "displayName": name});
    let mut rich = text("Old");
    rich["content"][0]["attrs"] = json!({"localId": "x"});
    for (id, from, theirs, to) in [
        ("description", text("Old"), rich, text("New")),
        (
            "reporter",
            kim("Kim"),
            kim("Kim Smith"),
            json!({"accountId": "lee"}),
        ),
        (
            "priority",
            named("4", "Low"),
            named("4", "Laag"),
            named("2", "High"),
        ),
        (
            "customfield_9",
            json!("2026-12-24T10:00:00.000+0100"),
            json!("2026-12-24T09:00:00.000+0000"),
            Value::Null,
        ),
        ("customfield_9", json!(3), json!(3.0), json!(4)),
        ("customfield_9", json!(""), Value::Null, json!("x")),
        (
            "customfield_9",
            json!([named("1", "a"), named("2", "b")]),
            json!([named("2", "b"), named("1", "a")]),
            Value::Null,
        ),
    ] {
        let mut s = setup();
        s.fake.set_field(1, id, theirs);
        s.add(1, field(id, from, to));
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 1), "{id}");
    }
    // The second half of a choice counts too.
    let half =
        |child: &str| json!({"id": "1", "value": "Fruit", "child": {"id": child, "value": child}});
    let mut s = setup();
    s.fake.set_field(1, "customfield_9", half("2"));
    s.add(1, field("customfield_9", half("3"), half("4")));
    s.send().unwrap();
    assert_eq!(s.states(), ["Conflict"]);
}

#[test]
fn both_estimates_at_once() {
    let mut both = [("timeoriginalestimate", 7200), ("timeestimate", 3600)];
    for _ in 0..2 {
        let mut s = setup();
        for (id, seconds) in both {
            s.add(1, field(id, Value::Null, json!(seconds)));
        }
        s.send().unwrap();
        // Jira gave the first one to the other too in between.
        assert_eq!((s.states(), s.writes().len()), (vec![], 2));
        for (id, seconds) in both {
            assert_eq!(s.shown(1).fields[id], seconds);
        }
        both.reverse();
    }
}

#[test]
fn first_estimate_of_someone_else_is_a_conflict() {
    for id in ["timeoriginalestimate", "timeestimate"] {
        let mut s = setup();
        s.add(1, field(id, Value::Null, json!(7200)));
        // Jira gave theirs to the other one too.
        s.fake.set_field(1, "timeoriginalestimate", json!(28800));
        s.fake.set_field(1, "timeestimate", json!(28800));
        s.send().unwrap();
        assert_eq!((s.states(), s.writes().len()), (vec!["Conflict"], 0));
    }
}

#[test]
fn estimates_of_a_panel_and_a_board_at_once() {
    let mut s = setup();
    let store = &mut s.syncer.store;
    store
        .save_board(&board(TIME_BOARD, BoardKind::Scrum), &[])
        .unwrap();
    s.add(1, field("timeestimate", Value::Null, json!(3600)));
    let on_board = Change::Estimate {
        board: TIME_BOARD.into(),
        field: "timeoriginalestimate".into(),
        from: None,
        to: Some(7200.0),
    };
    s.add(1, on_board);
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 2));
}

#[test]
fn reopened_sprint_can_be_chosen() {
    // Our list still says that sprint 3 is closed.
    let mut s = with_lists();
    s.fake.set_field(1, SPRINT, json!([sprint(4, "active")]));
    s.add(1, field(SPRINT, sprint(4, "active"), sprint(3, "active")));
    s.send().unwrap();
    assert_eq!(s.writes(), ["POST /rest/agile/1.0/sprint/3/issue"]);
    let mut s = with_lists();
    s.add(
        1,
        field(SPRINT, json!([sprint(3, "closed")]), sprint(3, "active")),
    );
    assert_eq!(s.shown(1).fields[SPRINT], json!([sprint(3, "active")]));
}

#[test]
fn long_texts_arent_lost() {
    let description = |from: &str, to: &str| field("description", text(from), text(to));
    let mut s = setup();
    s.add(1, description("Old", "A long story"));
    s.fake.trouble(Trouble::Refuse(400, "Too long"));
    s.fake.set_field(1, "description", text("Old"));
    s.send().unwrap();
    s.add(1, description("Old", "Old, without a typo"));
    assert_eq!(s.states(), ["Refused", "Waiting"]);

    // Writing on isn't a choice against the other person.
    for change in [description, |from: &str, to: &str| {
        edit_comment("7", from, to)
    }] {
        let mut s = setup();
        s.fake.set_field(1, "description", text("Theirs"));
        let theirs = json!({"comments": [comment("7", ACCOUNT_ID, text("Theirs"))]});
        s.fake.set_field(1, "comment", theirs);
        s.add(1, change("Old", "Ours"));
        s.send().unwrap();
        s.add(1, change("Ours", "Ours, and more"));
        assert_eq!((s.states(), s.edits().len()), (vec!["Conflict"], 1));
        let id = s.edits()[0].id;
        s.syncer.store.retry_edit(id, None).unwrap();
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 1), "keep mine");

        // Someone who saw theirs and changed that is done with the conflict.
        s.fake.set_field(1, "description", text("Theirs"));
        let theirs = json!({"comments": [comment("7", ACCOUNT_ID, text("Theirs"))]});
        s.fake.set_field(1, "comment", theirs);
        s.add(1, change("Older", "Ours"));
        s.send().unwrap();
        assert_eq!(s.states(), ["Conflict"]);
        s.add(1, change("Theirs", "Both"));
        assert_eq!(s.states(), ["Waiting"]);
    }
}

#[test]
fn typing_on_keeps_a_conflict() {
    // Short texts too, and also when they get empty.
    for (id, old, ours, theirs, more) in [
        (
            "summary",
            json!("Old"),
            json!("Ours"),
            json!("Theirs"),
            json!("Ours, more"),
        ),
        (
            "description",
            text("Old"),
            text("Ours"),
            text("Theirs"),
            Value::Null,
        ),
        (
            "customfield_9",
            Value::Null,
            json!("Ours"),
            json!("Theirs"),
            json!("O"),
        ),
    ] {
        let in_conflict = || {
            let mut s = setup();
            s.fake.set_field(1, id, theirs.clone());
            s.add(1, field(id, old.clone(), ours.clone()));
            s.send().unwrap();
            s
        };
        let mut s = in_conflict();
        s.add(1, field(id, ours.clone(), more));
        s.send().unwrap();
        assert_eq!((s.states(), s.writes().len()), (vec!["Conflict"], 0));

        // Back to how it was, so theirs can stay.
        let mut s = in_conflict();
        s.add(1, field(id, ours.clone(), old.clone()));
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 0), "{id}");
    }
    // Deleting a comment isn't a choice against a text that nobody saw.
    let mut s = setup();
    let theirs = json!({"comments": [comment("7", ACCOUNT_ID, text("Theirs"))]});
    s.fake.set_field(1, "comment", theirs);
    s.add(1, edit_comment("7", "Old", "Ours"));
    s.send().unwrap();
    s.add(1, delete_comment("7", "Ours"));
    s.send().unwrap();
    assert_eq!((s.states(), s.writes().len()), (vec!["Conflict"], 0));
    s.add(1, delete_comment("7", "Theirs"));
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn same_refused_list_change_is_there_once() {
    let mut s = setup();
    for _ in 0..2 {
        s.add(1, items("labels", &["a b"], &[]));
        s.fake.trouble(Trouble::Refuse(400, "No spaces"));
        s.send().unwrap();
    }
    assert_eq!(s.states(), ["Refused"]);
}

#[test]
fn someone_else_did_the_same_to_a_list() {
    let in_jira = |s: &mut Setup, labels: Value| {
        s.fake.set_field(1, "labels", labels);
        s.syncer
            .store
            .save_work_items(&s.syncer.client.work_items(&[1]).unwrap())
            .unwrap();
    };
    let mut s = setup();
    s.add(1, items("labels", &["a"], &[]));
    in_jira(&mut s, json!(["a"]));
    s.add(1, items("labels", &[], &["a"]));
    assert!(s.shown(1).fields.get("labels").is_none());
    s.send().unwrap();
    assert_eq!(s.fake.get_item(1)["fields"]["labels"], json!([]));

    s.add(1, items("labels", &["b"], &[]));
    s.send().unwrap();
    s.add(1, items("labels", &[], &["b"]));
    in_jira(&mut s, json!([]));
    s.add(1, items("labels", &["b"], &[]));
    s.send().unwrap();
    assert_eq!(s.fake.get_item(1)["fields"]["labels"], json!(["b"]));
}

#[test]
fn changes_come_before_more_edits() {
    let mut s = setup();
    for number in 1..=20 {
        s.add(
            1,
            field(&format!("customfield_{number}"), Value::Null, json!("x")),
        );
    }
    s.syncer.send_at_most = Duration::ZERO;
    s.syncer.round().unwrap();
    assert!(s.syncer.more_to_send);
    for _ in 0..3 {
        s.fake.forget_requests();
        s.syncer.round().unwrap();
        let requests = s.fake.requests();
        assert!(requests[0].contains("/search/jql"), "{}", requests[0]);
        assert!(requests.iter().any(|line| line.starts_with("PUT")));
    }
    // Jira can't give the changes, and the edits still go.
    let hour = Duration::from_secs(60 * 60);
    (s.syncer.send_at_most, s.syncer.sending) = (hour, hour);
    s.fake.break_path(Some(("/search/jql", 500)));
    assert!(s.syncer.round().is_err());
    assert!(s.syncer.round().is_err());
    assert_eq!(s.edits(), []);
}

#[test]
fn estimate_of_a_brand_new_work_item() {
    for (age, state) in [
        (TimeDelta::seconds(5), "Waiting"),
        (TimeDelta::days(1), "Refused"),
    ] {
        let mut s = setup();
        s.fake
            .set_field(1, "created", json!(jira_time(Utc::now() - age)));
        s.syncer.fetch_changes(Utc::now()).unwrap();
        s.add(1, estimate("7", None, Some(3.0)));
        s.fake.break_path(Some(("/estimation", 400)));
        s.send().unwrap();
        assert_eq!(s.states(), [state]);
    }
}

#[test]
fn refusal_asks_the_permissions_again() {
    let mut s = setup();
    let mut item = s.fake.get_item(1);
    item["fields"]["issuetype"] = json!({"id": "5"});
    item["editmeta"] = json!({"fields": {}});
    s.fake.put_item(item);
    s.add(1, assign(None, Some("kim")));
    s.fake.trouble(Trouble::Refuse(403, "No"));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    let form = s.syncer.store.form("1", "5", Purpose::Edit).unwrap();
    assert!(form.is_some());
}

#[test]
fn closed_sprints_dont_count() {
    let finds_closed = |s: &Setup| finds(&s.syncer.store, "customfield_10020 in closedSprints()");
    let in_sprints = |s: &mut Setup, sprints: Value| {
        s.fake.set_field(1, SPRINT, sprints);
        s.syncer.fetch_changes(Utc::now()).unwrap();
        // The fake doesn't have the lists that sync asked for.
        add_lists(&mut s.syncer.store);
    };
    let mut s = with_lists();
    in_sprints(&mut s, json!([sprint(3, "closed")]));
    s.add(1, field(SPRINT, Value::Null, sprint(4, "active")));
    assert!(finds_closed(&s) && finds(&s.syncer.store, "customfield_10020 in openSprints()"));
    let names = Names::load(&s.syncer.store, ACCOUNT_ID).unwrap();
    assert_eq!(open_sprint(&s.shown(1), &names), Some(4));
    // Arrived, and the new version isn't here yet.
    let id = s.edits()[0].id;
    s.syncer.store.claim_edit(id).unwrap().unwrap();
    s.syncer.store.edit_arrived(id).unwrap();
    assert!(finds_closed(&s));
    s.syncer.store.put_back_edit(id, None).unwrap();

    let mut s = with_lists();
    in_sprints(&mut s, json!([sprint(3, "closed")]));
    // The screen can give all sprints of the work item.
    s.add(
        1,
        field(SPRINT, json!([sprint(3, "closed")]), sprint(4, "active")),
    );
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
    assert_eq!(s.shown(1).fields[SPRINT].as_array().unwrap().len(), 2);
    assert!(finds_closed(&s));

    // The one it was in is closed now.
    let mut s = with_lists();
    in_sprints(&mut s, json!([sprint(4, "active")]));
    s.add(
        1,
        field(SPRINT, json!([sprint(4, "active")]), sprint(5, "future")),
    );
    s.fake.set_field(1, SPRINT, json!([sprint(4, "closed")]));
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));

    // Taken out of it by someone else: that is a conflict.
    let mut s = with_lists();
    in_sprints(&mut s, json!([sprint(4, "active")]));
    s.add(1, field(SPRINT, sprint(4, "active"), sprint(5, "future")));
    s.fake.set_field(1, SPRINT, json!([]));
    s.send().unwrap();
    assert_eq!(s.states(), ["Conflict"]);

    // The list knows that a sprint is closed before the work item says so.
    let mut s = with_lists();
    in_sprints(&mut s, json!([sprint(3, "active")]));
    let names = Names::load(&s.syncer.store, ACCOUNT_ID).unwrap();
    assert_eq!(open_sprint(&s.shown(1), &names), None);
    s.add(1, field(SPRINT, Value::Null, sprint(4, "active")));
    assert_eq!(s.shown(1).fields[SPRINT].as_array().unwrap().len(), 2);
}

#[test]
fn already_the_same() {
    for (id, to) in [
        ("priority", named("2", "High")),
        ("description", text("Hi")),
        ("timeestimate", json!(3600)),
        (SPRINT, sprint(4, "active")),
    ] {
        let mut s = with_lists();
        s.fake.set_field(
            1,
            id,
            if id == SPRINT {
                json!([to])
            } else {
                to.clone()
            },
        );
        s.add(1, field(id, Value::Null, to));
        s.send().unwrap();
        assert_eq!((s.edits().len(), s.writes().len()), (0, 0), "{id}");
    }
    let mut s = setup();
    s.fake.set_field(1, "labels", json!(["a"]));
    s.add(1, items("labels", &["a"], &["b"]));
    s.send().unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 0));

    // And ours, when only the answer got lost.
    let mut s = setup();
    s.add(1, field("priority", Value::Null, named("2", "High")));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    s.send_after(10).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));
}

#[test]
fn field_that_is_gone() {
    let mut s = setup();
    let mut item = s.fake.get_item(1);
    item["fields"]["issuetype"] = json!({"id": "5"});
    item["editmeta"] = json!({"fields": {"summary": {"name": "Summary",
        "schema": {"type": "string", "system": "summary"}, "operations": ["set"]}}});
    s.fake.put_item(item);
    s.add(1, field("customfield_9", Value::Null, json!("x")));
    let reason = "Field 'customfield_9' cannot be set.";
    s.fake.trouble(Trouble::Refuse(400, reason));
    s.send().unwrap();
    assert_eq!((s.states(), s.reason()), (vec!["Refused"], reason.into()));
    assert!(s.shown(1).fields.get("customfield_9").is_none());
    let form = s
        .syncer
        .store
        .form("1", "5", Purpose::Edit)
        .unwrap()
        .unwrap();
    assert_eq!(form.fields.len(), 1);
    assert_eq!(form.fields[0].id, "summary");

    // A new choice takes its place.
    s.add(1, field("customfield_9", Value::Null, json!("y")));
    assert_eq!(s.states(), ["Waiting"]);
    let mut s = setup();
    s.add(1, items("labels", &["a b"], &[]));
    s.fake.trouble(Trouble::Refuse(400, "No spaces"));
    s.send().unwrap();
    s.add(1, items("labels", &["ab"], &[]));
    // Something in the refused one can be fine, so it stays until someone looks at it.
    assert_eq!(s.states(), ["Refused", "Waiting"]);
    assert_eq!(s.shown(1).fields["labels"], json!(["ab"]));
}

#[test]
fn moved_to_a_service_space() {
    for change in [say("Hello"), edit_comment("7", "Old", "New")] {
        let mut s = setup();
        s.add(1, change);
        let project = json!({"id": "2", "key": "CD", "projectTypeKey": "service_desk"});
        s.fake.set_field(1, "project", project);
        s.send().unwrap();
        assert_eq!(s.writes(), Vec::<String>::new());
        let reason = "Jira would show this comment to the customer";
        assert_eq!(s.reason(), reason);
    }
}

#[test]
fn estimates() {
    let mut s = setup();
    let store = &mut s.syncer.store;
    let team = BoardKind::Team {
        sprints: true,
        backlog: true,
    };
    store
        .save_board(&board("7", BoardKind::Scrum), &[])
        .unwrap();
    store.save_board(&board("8", team), &[]).unwrap();
    s.add(1, estimate("7", None, Some(2.5)));
    s.send().unwrap();
    let request = String::from("PUT /rest/agile/1.0/issue/1/estimation");
    assert_eq!(s.fake.writes(), [(request, json!({"value": "2.5"}))]);
    let requests = s.fake.requests();
    let put = "PUT /rest/agile/1.0/issue/1/estimation boardId=7";
    assert!(requests.iter().any(|line| line == put));
    assert_eq!(
        (s.edits().len(), &s.shown(1).fields[ESTIMATE]),
        (0, &json!(2.5))
    );

    s.add(1, estimate("8", Some(2.5), Some(3.0)));
    s.send().unwrap();
    let request = String::from("PUT /rest/api/3/issue/1");
    assert_eq!(
        s.fake.writes()[1],
        (request, json!({"fields": {ESTIMATE: 3.0}}))
    );

    s.add(1, estimate("7", Some(1.0), Some(8.0)));
    s.send().unwrap();
    let theirs = json!(3.0);
    assert!(s.edits()[0].state == EditState::Conflict { theirs });
    let id = s.edits()[0].id;
    s.syncer.store.discard_edit(id).unwrap();
    s.add(1, estimate("7", Some(3.0), None));
    s.send().unwrap();
    assert_eq!(s.fake.writes()[2].1, json!({"value": null}));
    assert_eq!(s.edits(), []);
}

#[test]
fn leaves_time_for_changes() {
    const EDITS: usize = 10;
    let mut s = setup();
    for number in 1..=EDITS {
        let change = field(&format!("customfield_{number}"), Value::Null, json!("x"));
        s.add(1 + number as u64 % 3, change);
    }
    // Then one goes each time, on a fast computer too.
    s.syncer.send_at_most = Duration::ZERO;
    let app = Store::open(&s.path, &s.key).unwrap();
    let sync = SyncHandle::start(s.syncer);
    let (mut left, mut last, mut shortest) = (EDITS, Instant::now(), Duration::MAX);
    while left > 0 {
        let now = app.edits().unwrap().len();
        if now < left {
            // Nothing is known about the wait for the first one.
            if left < EDITS {
                shortest = shortest.min(last.elapsed());
            }
            (left, last) = (now, Instant::now());
        }
        // Only to end a test that would never end.
        assert!(last.elapsed() < CHANGES_FOCUSED * 20, "it stopped sending");
        std::thread::sleep(Duration::from_millis(2));
    }
    sync.stop();
    // On a busy computer some take long, but not all of them. Half, because this can see one late,
    // and then the next seems to come sooner.
    assert!(
        shortest < CHANGES_FOCUSED / 2,
        "it rests after each edit, as it does without them"
    );
    assert_eq!(s.fake.writes().len(), EDITS);
    // Between every two edits, it asked what changed in Jira.
    let mut asked = true;
    for line in s.fake.requests() {
        if line.starts_with("PUT") {
            assert!(asked, "two edits in a row, the second is {line}");
            asked = false;
        }
        asked |= line.contains("/search/jql") && line.contains("updated >= ");
    }
}

/// A form keeps the names, for when Jira refuses it, and goes to Jira by id.
#[test]
fn sends_a_form_by_id() {
    let mut s = with_lists();
    let form = json!({
        "resolution": named("5", "Done"),
        "labels": ["a"],
        "customfield_1": named("t-1", "Captains"),
        "customfield_9": [{"accountId": "kim", "displayName": "Kim"}],
        SPRINT: sprint(4, "active"),
        "timeoriginalestimate": 12600,
        "timeestimate": 5400,
        "duedate": null,
    });
    s.add(1, fill_in("1", "2", Some(form.clone())));
    assert!(matches!(&s.edits()[0].change, Change::Status { form: Some(it), .. } if *it == form));
    s.send().unwrap();
    let fields = json!({
        "resolution": {"id": "5"},
        "labels": ["a"],
        "customfield_1": "t-1",
        "customfield_9": [{"accountId": "kim"}],
        SPRINT: 4,
        "timetracking": {"originalEstimate": "210m", "remainingEstimate": "90m"},
        "duedate": null,
    });
    let body = json!({"transition": {"id": "12"}, "fields": fields});
    let request = String::from("POST /rest/api/3/issue/1/transitions");
    assert_eq!(s.fake.writes(), [(request, body)]);
}

#[test]
fn a_date_as_people_write_it() {
    let shown = |field, value| super::super::fields::one_line(field, &value);
    let day = json!("2026-12-24");
    assert_eq!(shown("duedate", day.clone()).unwrap(), "24 Dec 2026");
    // Someone's own words stay as they are.
    assert_eq!(shown("summary", day.clone()).unwrap(), "2026-12-24");
    assert_eq!(shown("labels", json!([day])).unwrap(), "2026-12-24");
    assert_eq!(
        shown("customfield_1", json!("2026-1-5")).unwrap(),
        "2026-1-5"
    );
}
