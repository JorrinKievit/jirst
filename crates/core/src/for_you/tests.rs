use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    adf,
    edits::Change,
    log::{Entry, Logged},
    model::{RefKind, Reference},
    search,
    store::DbKey,
};

const ME: &str = "me";

fn at(day: u32, hour: u32) -> DateTime<Utc> {
    let day = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
    day.and_hms_opt(hour, 0, 0).unwrap().and_utc()
}

fn person(id: &str) -> Value {
    json!({"accountId": id, "displayName": id})
}

fn text(text: &str) -> Value {
    adf::from_markdown(text)
}

/// A document with a mention of me inside these, the outermost first.
fn mention_in(kinds: &[&str]) -> Value {
    let mention = json!({"type": "mention", "attrs": {"id": ME, "text": "@me"}});
    let inner = json!({"type": "paragraph", "content": [mention]});
    let inner = kinds.iter().rev().fold(
        inner,
        |inner, kind| json!({"type": kind, "attrs": {}, "content": [inner]}),
    );
    json!({"type": "doc", "version": 1, "content": [inner]})
}

fn comment(id: &str, by: &str, at: DateTime<Utc>, body: Value) -> Value {
    let at = at.to_rfc3339();
    json!({"id": id, "author": person(by), "updateAuthor": person(by), "body": body,
        "created": at, "updated": at})
}

fn item(id: u64, fields: Value) -> WorkItem {
    let mut all = json!({"summary": "x", "updated": at(1, 0).to_rfc3339()});
    for (name, value) in fields.as_object().unwrap() {
        all[name] = value.clone();
    }
    WorkItem {
        id,
        key: format!("AB-{id}"),
        space_key: "AB".into(),
        updated: at(1, 0),
        fields: all,
    }
}

fn with_comments(id: u64, assignee: &str, comments: &[Value]) -> WorkItem {
    let fields = json!({"assignee": person(assignee), "comment": {"comments": comments}});
    item(id, fields)
}

fn new_store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
    store.set_setting(MY_ID, ME).unwrap();
    let statuses = [("1", "new"), ("2", "indeterminate"), ("3", "done")];
    let statuses = statuses.map(|(id, category)| Reference {
        kind: RefKind::Status,
        id: id.into(),
        name: id.into(),
        json: json!({"statusCategory": {"key": category}}),
    });
    store
        .replace_references(RefKind::Status, &statuses)
        .unwrap();
    (dir, store)
}

/// The work item and comment of each.
fn waiting(store: &Store) -> Vec<(u64, String)> {
    let all = unanswered(store, at(1, 0) - LATELY).unwrap();
    all.into_iter().map(|it| (it.item, it.comment)).collect()
}

fn on(item: u64, comment: &str) -> (u64, String) {
    (item, comment.into())
}

#[test]
fn answered_by_a_comment() {
    let (_dir, mut store) = new_store();
    let asked = comment("1", "kim", at(2, 9), mention_in(&[]));
    let more = comment("2", "kim", at(2, 11), mention_in(&[]));
    let items = [with_comments(7, "kim", &[asked.clone(), more.clone()])];
    store.save_work_items(&items).unwrap();
    assert_eq!(waiting(&store), [on(7, "2"), on(7, "1")]);
    // An answer to the first one, and not to what came after it.
    let answer = comment("3", ME, at(2, 10), text("Yes"));
    let items = [with_comments(7, "kim", &[asked, more, answer])];
    store.save_work_items(&items).unwrap();
    assert_eq!(waiting(&store), [on(7, "2")]);
    // One that waits for Jira counts too, until someone takes it back.
    let body = text("On it");
    store
        .add_edit(
            7,
            Change::AddComment {
                body,
                to_customer: false,
                reply_to: None,
            },
            at(2, 12),
        )
        .unwrap();
    assert_eq!(waiting(&store), []);
    let id = store.edits().unwrap()[0].id;
    store.discard_edit(id).unwrap();
    assert_eq!(waiting(&store), [on(7, "2")]);
    store.remove_work_items(&[7]).unwrap();
    assert_eq!(waiting(&store), []);
}

#[test]
fn waits_for_who_has_it() {
    let (_dir, mut store) = new_store();
    let asked = comment("1", "kim", at(2, 9), text("Invoice?"));
    let items = [with_comments(7, "kim", &[asked])];
    store.save_work_items(&items).unwrap();
    assert_eq!(waiting(&store), []);
    let assign = |from: &str, to: &str| Change::Assignee {
        from: Person::of(&person(from)),
        to: Person::of(&person(to)),
    };
    store.add_edit(7, assign("kim", ME), at(2, 12)).unwrap();
    assert_eq!(waiting(&store), [on(7, "1")]);
    let index = Index::load(&store).unwrap();
    assert_eq!(search::find("invoice", &index, &store, 9).unwrap().len(), 1);
    store.add_edit(7, assign(ME, "kim"), at(2, 13)).unwrap();
    assert_eq!(waiting(&store), []);
}

#[test]
fn mention_added_later() {
    let (_dir, mut store) = new_store();
    store
        .db
        .execute("INSERT INTO notice_since (space, at) VALUES ('1', 0)", [])
        .unwrap();
    let asked = comment("1", "kim", at(2, 9), text("Who knows?"));
    let answer = comment("2", ME, at(2, 10), text("Not me"));
    let mut save = |comments: &[Value]| {
        let mut item = with_comments(7, "kim", comments);
        item.fields["project"] = json!({"id": "1"});
        store.save_work_items(&[item]).unwrap();
        waiting(&store)
    };
    assert_eq!(save(&[asked.clone(), answer.clone()]), []);
    let mut again = asked;
    again["body"] = mention_in(&[]);
    again["updated"] = json!(at(2, 11).to_rfc3339());
    assert_eq!(save(&[again.clone(), answer.clone()]), [on(7, "1")]);
    // Answered, and then only corrected.
    let more = comment("3", ME, at(2, 12), text("Yes"));
    again["updated"] = json!(at(2, 13).to_rfc3339());
    assert_eq!(save(&[again, answer, more]), []);
}

#[test]
fn your_own_words_dont_count() {
    let (_dir, mut store) = new_store();
    let mine = comment("1", ME, at(2, 9), mention_in(&[]));
    let theirs = comment("2", "kim", at(2, 10), text("Hello"));
    let nobody = json!({"id": "4", "created": at(2, 11).to_rfc3339(), "body": text("Hi")});
    let items = [
        with_comments(1, ME, &[mine]),
        with_comments(2, "kim", std::slice::from_ref(&theirs)),
        with_comments(3, ME, &[theirs, nobody]),
    ];
    store.save_work_items(&items).unwrap();
    let all = unanswered(&store, at(1, 0)).unwrap();
    assert_eq!(waiting(&store), [on(3, "4"), on(3, "2")]);
    assert_eq!(all[0].by, None);
    assert_eq!(all[1].by.as_ref().unwrap().name, "kim");
    assert_eq!((&*all[1].words, all[1].mentions_me), ("Hello", false));
    assert_eq!(format!("{:?}", all[1]), "Talk(2 on 3)");
    // It stops being mine, also before Jira has that.
    let change = Change::Assignee {
        from: Person::of(&person(ME)),
        to: None,
    };
    store.add_edit(3, change, at(3, 0)).unwrap();
    assert_eq!(waiting(&store), []);
}

#[test]
fn mention_in_everything() {
    let (_dir, mut store) = new_store();
    let places: [&[&str]; 5] = [
        &[],
        &["bulletList", "listItem"],
        &["table", "tableRow", "tableCell"],
        &["panel"],
        &["expand", "blockquote"],
    ];
    let mut all: Vec<Value> = (0..)
        .zip(places)
        .map(|(id, kinds)| comment(&id.to_string(), "kim", at(2, id), mention_in(kinds)))
        .collect();
    // A reply says what it is a reply to.
    let mut reply = comment("5", "kim", at(2, 5), mention_in(&[]));
    reply["parentId"] = json!(0);
    all.push(reply);
    all.push(comment(
        "6",
        "kim",
        at(2, 6),
        text("@me, me and [me](https://me)"),
    ));
    let items = [with_comments(1, "kim", &all)];
    store.save_work_items(&items).unwrap();
    let expected = ["5", "4", "3", "2", "1", "0"].map(|id| on(1, id));
    assert_eq!(waiting(&store), expected);
    assert!(unanswered(&store, at(1, 0)).unwrap()[0].mentions_me);
}

#[test]
fn thirty_days() {
    let (_dir, mut store) = new_store();
    let now = at(31, 12);
    let at = |hours: i64| now - LATELY + TimeDelta::hours(hours);
    let old = comment("1", "kim", at(-1), text("Old"));
    let new = comment("2", "kim", at(1), text("New"));
    let items = [with_comments(1, ME, &[old, new])];
    store.save_work_items(&items).unwrap();
    let found = unanswered(&store, now - LATELY).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].comment, "2");
}

#[test]
fn due() {
    let (_dir, mut store) = new_store();
    let due = |id, day: &str, who: &str, status: &str| {
        let status = json!({"id": status, "name": status});
        let fields = json!({"duedate": day, "assignee": person(who), "status": status});
        item(id, fields)
    };
    let items = [
        due(1, "2026-12-17", ME, "1"),
        due(2, "2026-12-10", ME, "2"),
        due(3, "2026-12-01", ME, "2"),
        due(4, "2026-12-18", ME, "1"),
        due(5, "2026-12-10", ME, "3"),
        due(6, "2026-12-10", "kim", "1"),
        item(7, json!({"assignee": person(ME)})),
    ];
    store.save_work_items(&items).unwrap();
    let index = Index::load(&store).unwrap();
    let names = Names::load(&store, ME).unwrap();
    let due = |today: u32| due_soon(&index, &names, ME, at(today, 0).date_naive());
    assert_eq!(due(10), [3, 2, 1]);
    assert_eq!(due(11), [3, 2, 1, 4]);
}

#[test]
fn assigned_by_category() {
    let (_dir, mut store) = new_store();
    let assigned_to = |id, who: &str, status: &str, day| {
        let status = json!({"id": status, "name": status});
        let updated = at(day, 0).to_rfc3339();
        let fields = json!({"assignee": person(who), "status": status, "updated": updated});
        item(id, fields)
    };
    let items = [
        assigned_to(1, ME, "1", 1),
        assigned_to(2, ME, "2", 2),
        assigned_to(3, ME, "3", 3),
        assigned_to(4, "kim", "1", 4),
        assigned_to(5, ME, "1", 5),
    ];
    store.save_work_items(&items).unwrap();
    let index = Index::load(&store).unwrap();
    let names = Names::load(&store, ME).unwrap();
    assert_eq!(assigned(&index, &names, ME), [vec![2], vec![5, 1]]);
}

#[test]
fn my_agents_in_order() {
    let (_dir, mut store) = new_store();
    let field = json!({"id": "customfield_8", "name": "Agents",
        "schema": {"type": "array", "custom": "x:agent-sessions"}});
    let field = Reference {
        kind: RefKind::Field,
        id: "customfield_8".into(),
        name: "Agents".into(),
        json: field,
    };
    let mut fields = store.references(RefKind::Field).unwrap();
    fields.push(field);
    store.replace_references(RefKind::Field, &fields).unwrap();
    let session = |id: &str, by: &str, state: &str, started: DateTime<Utc>, changed: u32| {
        json!({"sessionId": id, "state": state, "stateCategory": state, "authorAccountId": by,
            "agentAccountId": "robin", "startTime": started.to_rfc3339(),
            "lastStateChangeAt": at(changed, 0).to_rfc3339()})
    };
    let old = at(2, 0) - TimeDelta::days(1);
    let with = |id, all: Value| item(id, json!({"customfield_8": all}));
    let items = [
        with(
            1,
            json!([
                session("a", ME, "FINISHED", at(5, 0), 6),
                session("b", ME, "WORKING", at(5, 0), 7)
            ]),
        ),
        with(
            2,
            json!([
                session("c", ME, "NEEDS_INPUT", at(3, 0), 4),
                session("d", "kim", "WORKING", at(9, 0), 9)
            ]),
        ),
        with(3, json!([session("e", ME, "NEEDS_INPUT", old, 8)])),
        with(4, json!([session("f", ME, "FAILED", at(5, 0), 9)])),
    ];
    store.save_work_items(&items).unwrap();
    let index = Index::load(&store).unwrap();
    let names = Names::load(&store, ME).unwrap();
    let mine = my_agents(&index, &names, ME, at(30, 0));
    let mine: Vec<_> = mine.iter().map(|(id, it)| (*id, &*it.id)).collect();
    assert_eq!(mine, [(2, "c"), (1, "b"), (4, "f"), (1, "a")]);
}

#[test]
fn worked() {
    let (_dir, mut store) = new_store();
    let made = |id, day| {
        let created = at(day, 0).to_rfc3339();
        item(id, json!({"creator": person(ME), "created": created}))
    };
    let logged = json!({"author": person(ME), "created": at(4, 0).to_rfc3339()});
    let logged = json!({"worklog": {"worklogs": [logged]}});
    let theirs = with_comments(6, ME, &[comment("1", "kim", at(20, 0), text("Hi"))]);
    let items = [
        made(1, 2),
        with_comments(2, "kim", &[comment("1", ME, at(3, 0), text("Hi"))]),
        item(3, logged),
        item(4, json!({})),
        item(5, json!({"updated": at(6, 0).to_rfc3339()})),
        theirs,
        item(7, json!({"updated": at(30, 0).to_rfc3339()})),
        item(8, json!({})),
    ];
    store.save_work_items(&items).unwrap();
    let change = Change::Items {
        field: "labels".into(),
        name: "Labels".into(),
        add: vec![json!("new")],
        remove: vec![],
    };
    store.add_edit(4, change, at(5, 0)).unwrap();
    let me = Person::of(&person(ME)).unwrap();
    let watch = Change::Watch {
        person: me,
        on: true,
    };
    store.add_edit(8, watch, at(5, 0)).unwrap();
    // The history says when I changed it, and that it was someone else after that.
    let entry = |id, by: &str, day| Entry {
        id,
        at: at(day, 0),
        by: Some(std::sync::Arc::new(Person {
            id: by.into(),
            name: by.into(),
            email: None,
        })),
        field: Logged::Status,
        from: None,
        to: Some("1".into()),
    };
    let entries = vec![entry(1, ME, 7), entry(2, "kim", 30)];
    store
        .save_log(&[(7, at(1, 0), entries)], &["status".into()])
        .unwrap();

    let index = Index::load(&store).unwrap();
    let worked = |in_jira: &[u64], since| {
        let found = worked_on(&store, &index, ME, in_jira, (since, since)).unwrap();
        found.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(worked(&[], at(1, 0)), [4, 3, 2, 1]);
    // Each once, and not one that isn't here.
    assert_eq!(worked(&[5, 7, 1, 99], at(1, 0)), [7, 5, 4, 3, 2, 1]);
    assert_eq!(worked(&[5], at(3, 12)), [5, 4, 3]);
    // I made this one long before I changed it in a browser.
    let old = item(
        9,
        json!({"creator": person(ME), "created": at(1, 0).to_rfc3339(),
        "updated": at(8, 0).to_rfc3339()}),
    );
    let mut store = store;
    store.save_work_items(&[old]).unwrap();
    let index = Index::load(&store).unwrap();
    let found = worked_on(&store, &index, ME, &[9], (at(6, 0), at(6, 0))).unwrap();
    assert_eq!(found, [(9, at(8, 0))]);
    // When Jira answered, my own moment was still in its days. The later one is someone else's.
    let found = worked_on(
        &store,
        &index,
        ME,
        &[9],
        (at(1, 0) - chrono::TimeDelta::days(1), at(6, 0)),
    )
    .unwrap();
    assert_eq!(found, []);
    let query = changed_by("70121:a");
    assert!(query.contains("updatedBy(70121:a, \"-30d\")"), "{query}");
    assert!(crate::jql::parse(&query).is_ok());
}

#[test]
fn old_copy_gets_talk() {
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let mut store = Store::open(&path, &key).unwrap();
    store.set_setting(MY_ID, ME).unwrap();
    let items = [with_comments(
        1,
        ME,
        &[comment("1", "kim", at(2, 0), text("Hi"))],
    )];
    store.save_work_items(&items).unwrap();
    store
        .db
        .execute_batch(
            "DROP TRIGGER talk_deleted; DROP TABLE talk; DROP TABLE worked;
             DROP TABLE talk_left; DROP TRIGGER synced_deleted; DROP TABLE synced;
             DROP TABLE waiting_change; ALTER TABLE notice_state DROP COLUMN has_new_text;
             PRAGMA user_version = 19;",
        )
        .unwrap();
    drop(store);
    let mut store = Store::open(&path, &key).unwrap();
    assert_eq!(waiting(&store), []);
    // Sync does this together with the words, in the background.
    let left = store.without_words().unwrap();
    assert_eq!(left, [1]);
    store.add_words(&left).unwrap();
    assert_eq!(waiting(&store), [on(1, "1")]);
    assert_eq!(store.without_words().unwrap(), Vec::<u64>::new());
}

#[test]
fn whose_copy_it_is_comes_later() {
    let (_dir, mut store) = new_store();
    store
        .db
        .execute("DELETE FROM setting WHERE name = ?1", [MY_ID])
        .unwrap();
    let hi = [comment("1", "kim", at(2, 0), text("Hi"))];
    store.save_work_items(&[with_comments(1, ME, &hi)]).unwrap();
    assert_eq!(waiting(&store), []);
    store.set_setting(MY_ID, ME).unwrap();
    let left = store.without_words().unwrap();
    assert_eq!(left, [1]);
    store.add_words(&left).unwrap();
    assert_eq!(waiting(&store), [on(1, "1")]);
}
