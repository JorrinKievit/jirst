use std::{path::PathBuf, time::Duration};

use async_channel::Receiver;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    fake_jira::{ACCOUNT_ID, FakeJira, SESSIONS, history, item_in},
    log::tests::add_lists,
    model::{Account, Reference},
    store::{DbKey, Viewed},
    sync::{SyncEvent, Syncer},
};

/// Mine, reported by me, watched by me, and nothing to do with me.
const MINE: u64 = 1;
const REPORTED: u64 = 2;
const WATCHED: u64 = 3;
const OTHER: u64 = 4;

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: Receiver<SyncEvent>,
    histories: Vec<(u64, Value)>,
    last: u64,
    path: PathBuf,
    key: DbKey,
    _dir: TempDir,
}

fn me() -> Value {
    person(ACCOUNT_ID, "Sam")
}

fn person(id: &str, name: &str) -> Value {
    json!({"accountId": id, "displayName": name})
}

fn kim() -> Value {
    person("kim", "Kim")
}

fn jira_time(at: DateTime<Utc>) -> Value {
    json!(at.format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string())
}

fn text(text: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

/// A document with a mention of me in the innermost of these.
fn mention_in(kinds: &[&str]) -> Value {
    let mention = json!({"type": "mention", "attrs": {"id": ACCOUNT_ID, "text": "@Sam"}});
    let inner = json!({"type": "paragraph", "content": [mention]});
    let content = kinds.iter().rev().fold(
        inner,
        |inner, kind| json!({"type": kind, "attrs": {}, "content": [inner]}),
    );
    json!({"type": "doc", "version": 1, "content": [content]})
}

fn syncer(fake: &FakeJira, store: Store) -> (Syncer, Receiver<SyncEvent>) {
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    };
    let (sender, events) = async_channel::unbounded();
    (Syncer::new(fake.client(), store, account, sender), events)
}

/// A made-up work item with a status and someone who made it a month ago.
fn made(space: &str, id: u64, fields: Value) -> Value {
    let mut item = item_in(space, id, TimeDelta::hours(1));
    item["fields"]["status"] = json!({"id": "1", "name": "To Do"});
    item["fields"]["creator"] = kim();
    item["fields"]["created"] = jira_time(Utc::now() - TimeDelta::days(30));
    put(&mut item, &fields);
    item
}

fn put(item: &mut Value, fields: &Value) {
    for (field, value) in fields.as_object().unwrap() {
        item["fields"][field] = value.clone();
    }
}

/// The first copy is done, with its history, and notices count since a day ago.
fn setup() -> Setup {
    let mut s = before_the_copy();
    s.sync();
    s.count_since(TimeDelta::days(1));
    s
}

fn before_the_copy() -> Setup {
    let fake = FakeJira::start();
    fake.set_items(vec![
        made("AB", MINE, json!({"assignee": me()})),
        made("AB", REPORTED, json!({"reporter": me()})),
        made("AB", WATCHED, json!({"watches": {"isWatching": true}})),
        made("AB", OTHER, json!({})),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let mut store = Store::open(&path, &key).unwrap();
    add_lists(&mut store);
    let lists = store.references_in_order(RefKind::Field).unwrap();
    let fields = lists.into_iter().map(|field| field.json);
    fake.set_references(RefKind::Field, fields.collect());
    let named = |id: &str, name: &str| json!({"id": id, "name": name});
    fake.set_references(
        RefKind::Space,
        vec![json!({"id": "1", "key": "AB", "name": "One"})],
    );
    let statuses = vec![named("1", "To Do"), named("2", "Done")];
    fake.set_references(RefKind::Status, statuses);
    let priorities = vec![named("3", "Medium"), named("4", "High")];
    fake.set_references(RefKind::Priority, priorities);
    let (syncer, events) = syncer(&fake, store);
    Setup {
        fake,
        syncer,
        events,
        histories: Vec::new(),
        last: 100,
        path,
        key,
        _dir: dir,
    }
}

impl Setup {
    fn store(&mut self) -> &mut Store {
        &mut self.syncer.store
    }

    fn count_since(&mut self, ago: TimeDelta) {
        let at = (Utc::now() - ago).timestamp_millis();
        let sql = "UPDATE notice_since SET at = ?1";
        self.store().db.execute(sql, [at]).unwrap();
    }

    /// A round, and then all history that is due. Gives the notices of each event.
    fn sync(&mut self) -> Vec<Vec<String>> {
        self.syncer.round().unwrap();
        self.catch_up()
    }

    fn catch_up(&mut self) -> Vec<Vec<String>> {
        while self.syncer.history_due() == Some(Duration::ZERO) {
            self.syncer.between_rounds().unwrap();
        }
        self.events()
    }

    fn events(&mut self) -> Vec<Vec<String>> {
        let all = std::iter::from_fn(|| self.events.try_recv().ok());
        let all = all.filter_map(|event| match event {
            SyncEvent::Notices { new, .. } => Some(new),
            _ => None,
        });
        all.collect()
    }

    fn restart(&mut self) {
        let store = Store::open(&self.path, &self.key).unwrap();
        (self.syncer, self.events) = syncer(&self.fake, store);
    }

    /// Someone changes these fields, with their entry in the history. Gives its id.
    fn change(&mut self, id: u64, by: Value, fields: Value, entries: &[(&str, &str, &str)]) -> u64 {
        // Never twice in the same millisecond.
        std::thread::sleep(Duration::from_millis(2));
        let mut item = self.fake.get_item(id);
        put(&mut item, &fields);
        self.fake.put_item(item);
        let summary = self.fake.get_item(id)["fields"]["summary"].clone();
        self.fake.set_field(id, "summary", summary);
        let updated = self.fake.get_item(id)["fields"]["updated"].clone();
        self.last += 1;
        if !entries.is_empty() {
            let at = facts::time(updated.as_str().unwrap()).unwrap();
            let mut change = history(self.last, at, entries);
            change["author"] = by;
            self.histories.push((id, change));
            self.fake.set_histories(self.histories.clone(), 50);
        }
        self.last
    }

    fn assign(&mut self, id: u64, by: Value, from: &str, to: Value) -> u64 {
        let new = to["accountId"].as_str().unwrap_or_default().to_string();
        let entry = [("assignee", from, &*new)];
        self.change(id, by, json!({"assignee": to}), &entry)
    }

    fn comment(&mut self, id: u64, comment: u64, by: Value, body: Value) {
        std::thread::sleep(Duration::from_millis(2));
        self.comment_at(id, comment, by, body, Utc::now());
    }

    fn comment_at(&mut self, id: u64, comment: u64, by: Value, body: Value, at: DateTime<Utc>) {
        let mut all = self.fake.get_item(id)["fields"]["comment"]["comments"].clone();
        let new = json!({"id": comment.to_string(), "body": body, "author": by,
            "updateAuthor": by, "created": jira_time(at), "updated": jira_time(at)});
        all.as_array_mut().unwrap().push(new);
        let all = json!({"comments": all, "total": all.as_array().unwrap().len()});
        self.change(id, kim(), json!({"comment": all}), &[]);
    }

    fn correct(&mut self, id: u64, by: Value, body: Value) {
        let mut all = self.fake.get_item(id)["fields"]["comment"].clone();
        let comment = &mut all["comments"][0];
        (comment["body"], comment["updateAuthor"]) = (body, by);
        comment["updated"] = jira_time(Utc::now());
        self.change(id, kim(), json!({"comment": all}), &[]);
    }

    fn all(&mut self) -> Vec<Notice> {
        let groups = self.store().notice_groups(Which::default(), 9999).unwrap();
        let mut all: Vec<_> = groups.into_iter().flat_map(|it| it.notices).collect();
        all.sort_by_key(|it| (it.at, it.id.clone()));
        all
    }

    /// Per notice, the oldest first: "!" when it is direct, its id, who did it and the words.
    fn list(&mut self) -> Vec<String> {
        let all = self.all().into_iter().map(|it| {
            let direct = if it.direct { "!" } else { "" };
            let by = it.by.map(|by| by.name).unwrap_or_default();
            format!("{direct}{} {by}: {}", it.id, it.words)
        });
        all.collect()
    }

    fn ids(&mut self) -> Vec<String> {
        self.all().into_iter().map(|it| it.id).collect()
    }
}

const NOTHING: [&str; 0] = [];

#[test]
fn assigned() {
    let mut s = setup();
    let id = s.assign(OTHER, kim(), "", me());
    // Taken away before sync looks.
    s.assign(WATCHED, kim(), "", me());
    let away = s.assign(WATCHED, kim(), ACCOUNT_ID, kim());
    // By myself.
    s.assign(REPORTED, me(), "", me());
    s.sync();
    assert_eq!(
        s.list(),
        [
            format!("!log:{id}:assigned Kim: assigned this to you"),
            format!("log:{away}:changed Kim: changed assignee to Kim"),
        ]
    );
    s.sync();
    assert_eq!(s.ids().len(), 2);
}

#[test]
fn new_work_item_comes_in_assigned() {
    let mut s = setup();
    let now = json!({"assignee": me(), "created": jira_time(Utc::now())});
    s.fake.put_item(made("AB", 10, now.clone()));
    s.change(10, kim(), json!({}), &[]);
    // Made by Kim, and then given to me by Lee.
    s.fake.put_item(made("AB", 11, now.clone()));
    let id = s.assign(11, person("lee", "Lee"), "", me());
    // Made by me.
    let mut own = made("AB", 12, now);
    own["fields"]["creator"] = me();
    s.fake.put_item(own);
    s.change(12, me(), json!({}), &[]);
    // It was given to me a month ago, and only now I can see it.
    s.fake.put_item(made("AB", 13, json!({"assignee": me()})));
    s.change(13, kim(), json!({}), &[]);
    // Without the history nobody knows who did it.
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.ids(), NOTHING);
    s.sync();
    s.sync();
    assert_eq!(
        s.list(),
        [
            "!new:10 Kim: assigned this to you".into(),
            format!("!log:{id}:assigned Lee: assigned this to you"),
        ]
    );
}

#[test]
fn mentioned() {
    let mut s = setup();
    let table = ["table", "tableRow", "tableCell"];
    for (at, kinds) in [&[][..], &["bulletList", "listItem"], &table, &["panel"]]
        .into_iter()
        .enumerate()
    {
        s.comment(OTHER, 20 + at as u64, kim(), mention_in(kinds));
    }
    s.comment(OTHER, 30, kim(), text("Ask @Sam or Sam"));
    let description = json!({"description": mention_in(&table)});
    s.change(OTHER, kim(), description, &[]);
    s.sync();
    let all = s.all();
    let ids: Vec<&str> = all.iter().map(|it| &*it.id).collect();
    assert_eq!(
        ids[..4],
        ["mention:20", "mention:21", "mention:22", "mention:23"]
    );
    assert!(all.len() == 5 && ids[4].starts_with("text:4:"), "{ids:?}");
    assert!(all.iter().all(|it| it.direct));
    assert_eq!(
        (&all[4].by, &*all[4].words),
        (&None, "You were mentioned in the description")
    );
    assert_eq!(all[4].kind, NoticeKind::Mentioned { comment: None });
    assert_eq!(
        (&*all[0].words, &*all[0].by.as_ref().unwrap().name),
        ("@Sam", "Kim")
    );

    // The description changes elsewhere, and a mention comes with an assignment.
    let mut longer = mention_in(&["panel"]);
    let more = json!({"type": "text", "text": " more"});
    let line = &mut longer["content"][0]["content"][0]["content"];
    line.as_array_mut().unwrap().push(more);
    s.change(OTHER, kim(), json!({"description": longer}), &[]);
    s.comment(WATCHED, 31, kim(), mention_in(&[]));
    let id = s.assign(WATCHED, kim(), "", me());
    s.sync();
    assert_eq!(
        s.ids()[5..],
        ["mention:31".into(), format!("log:{id}:assigned")]
    );
}

#[test]
fn mention_in_a_new_description() {
    let mut s = setup();
    let now = json!({"description": mention_in(&[]), "created": jira_time(Utc::now())});
    s.fake.put_item(made("AB", 10, now.clone()));
    s.change(10, kim(), json!({}), &[]);
    let mut own = made("AB", 11, now);
    own["fields"]["creator"] = me();
    s.fake.put_item(own);
    s.change(11, me(), json!({}), &[]);
    s.sync();
    let ids = s.ids();
    assert!(ids.len() == 1 && ids[0].starts_with("text:10:"), "{ids:?}");
}

#[test]
fn own_mention_in_the_description() {
    let mut s = setup();
    let change = Change::Field {
        field: "description".into(),
        name: "Description".into(),
        from: Value::Null,
        to: mention_in(&[]),
    };
    s.store().add_edit(OTHER, change, Utc::now()).unwrap();
    s.sync();
    let there = s.fake.get_item(OTHER)["fields"]["description"].clone();
    assert!(mentions(&there, ACCOUNT_ID));
    assert_eq!(s.ids(), NOTHING);
    // Written in the browser, nobody knows who it was.
    s.change(MINE, me(), json!({"description": mention_in(&[])}), &[]);
    s.sync();
    assert_eq!(s.ids().len(), 1);
}

#[test]
fn edited_comment() {
    let mut s = setup();
    s.comment(OTHER, 20, kim(), mention_in(&[]));
    s.comment(MINE, 21, kim(), text("Done?"));
    s.sync();
    assert_eq!(s.ids(), ["mention:20", "comment:21"]);
    s.correct(OTHER, kim(), mention_in(&["panel"]));
    s.correct(MINE, kim(), text("Is it done?"));
    s.sync();
    assert_eq!(s.ids(), ["mention:20", "comment:21"]);
    s.correct(MINE, kim(), mention_in(&[]));
    s.sync();
    assert_eq!(s.ids(), ["mention:20", "comment:21", "mention:21"]);
}

#[test]
fn comments_by_others() {
    let mut s = setup();
    for id in [MINE, REPORTED, WATCHED, OTHER] {
        s.comment(id, 20 + id, kim(), text("Is it done?"));
        s.comment(id, 30 + id, me(), text("Yes"));
    }
    s.sync();
    assert_eq!(
        s.list(),
        [
            "!comment:21 Kim: Is it done?",
            "!comment:22 Kim: Is it done?",
            "comment:23 Kim: Is it done?",
        ]
    );
    s.comment(MINE, 40, kim(), text(&"é ".repeat(400)));
    s.sync();
    assert!(s.all()[3].words.ends_with("é…") && s.all()[3].words.chars().count() <= 301);
}

#[test]
fn other_changes() {
    let mut s = setup();
    let due = format!("{}-01-03", Utc::now().year());
    let mut words = |id, fields: Value, entries: &[(&str, &str, &str)]| {
        s.change(id, kim(), fields, entries);
        s.sync();
        let last = s.all().pop().unwrap();
        assert!(!last.direct && last.item == id);
        (last.kind, last.words)
    };
    use NoticeKind::{Attached, Changed, Status};
    let three = [
        ("priority", "3", "4"),
        ("duedate", "", &*due),
        ("summary", "x", "New one"),
    ];
    let files = json!({"attachment": [{"id": "7", "filename": "a.png"},
        {"id": "8", "filename": "b.png"}]});
    let next = json!([{"id": 22, "name": "Sprint 22", "state": "active", "boardId": 3}]);
    let sprint = "customfield_10020";
    for (id, fields, entries, kind, expected) in [
        (
            WATCHED,
            json!({}),
            &three[..],
            Changed,
            "changed priority to High, due date to 3 Jan and summary to \"New one\"",
        ),
        (
            MINE,
            json!({}),
            &[("status", "1", "2"), ("resolution", "", "1")],
            Status,
            "changed the status to Done",
        ),
        (
            REPORTED,
            files,
            &[("attachment", "", "7"), ("attachment", "", "8")],
            Attached,
            "attached a.png and b.png",
        ),
        (
            REPORTED,
            json!({}),
            &[("attachment", "6", ""), ("customfield_10021", "", "1")],
            Changed,
            "removed an attachment and added a flag",
        ),
        (
            MINE,
            json!({sprint: next}),
            &[(sprint, "21", "21, 22")],
            Changed,
            "changed sprint to Sprint 22",
        ),
        (
            MINE,
            json!({}),
            &[
                ("duedate", &*due, ""),
                ("fixVersions", "5", ""),
                ("labels", "", "a b"),
            ],
            Changed,
            "changed fix version, due date to none and labels to a, b",
        ),
        (
            MINE,
            json!({}),
            &[
                ("timeestimate", "60", "7200"),
                ("customfield_10041", "", "3.0"),
            ],
            Changed,
            "changed remaining estimate to 2h and estimate to 3",
        ),
        (
            MINE,
            json!({}),
            &[("duedate", "", "2020-01-03")],
            Changed,
            "changed due date to 3 Jan 2020",
        ),
    ] {
        let (found, words) = words(id, fields, entries);
        assert_eq!(found, kind);
        // The order of the fields in one change is that of their ids.
        let parts = |text: &str| {
            let text = text.replace(" and ", ", ").replace("changed ", "");
            let mut parts: Vec<String> = text.split(", ").map(String::from).collect();
            parts.sort();
            parts
        };
        assert_eq!(parts(&words), parts(expected), "{words}");
    }
    assert_eq!(s.ids().len(), 8);
    // Not mine.
    s.change(OTHER, kim(), json!({}), &[("priority", "3", "4")]);
    s.sync();
    assert_eq!(s.ids().len(), 8);
}

#[test]
fn noise() {
    let mut s = setup();
    s.change(MINE, kim(), json!({}), &[("customfield_10019", "a", "b")]);
    s.change(MINE, kim(), json!({}), &[("child", "", "4")]);
    let logged = [("timespent", "", "60"), ("timeestimate", "120", "60")];
    s.change(MINE, kim(), json!({}), &logged);
    s.change(
        MINE,
        person("bot", "Automation"),
        json!({}),
        &[("customfield_9", "", "1")],
    );
    s.sync();
    assert_eq!(s.ids(), NOTHING);
}

#[test]
fn not_your_own() {
    let mut s = setup();
    s.change(
        MINE,
        me(),
        json!({}),
        &[("priority", "3", "4"), ("status", "1", "2")],
    );
    s.comment(REPORTED, 20, me(), mention_in(&[]));
    s.assign(MINE, me(), ACCOUNT_ID, kim());
    s.sync();
    assert_eq!(s.ids(), NOTHING);

    // For a site with one account.
    let after = s.store().work_item_in_jira(REPORTED).unwrap().unwrap();
    let mut before = after.clone();
    before.fields["comment"] = Value::Null;
    let reader = |own| Reader {
        me: ACCOUNT_ID,
        since: Utc::now() - TimeDelta::days(1),
        own,
    };
    let texts = |own| reader(own).told_by_texts(Some(&before), &after, true).len();
    assert_eq!((texts(false), texts(true)), (0, 1));
    let entries = s.store().history_of(&[MINE]).unwrap().remove(0).1;
    let mine = s.store().work_item_in_jira(MINE).unwrap().unwrap();
    let log = |own| {
        let last = Some(Utc::now() - TimeDelta::hours(1));
        reader(own)
            .told_by_log(&mine, &entries, last, &|_, _| None)
            .len()
    };
    assert_eq!((log(false), log(true)), (0, 3));
}

#[test]
fn told_once() {
    let mut s = setup();
    let id = s.assign(OTHER, kim(), "", me());
    s.comment(OTHER, 20, kim(), text("Hi"));
    let expected = [format!("log:{id}:assigned"), "comment:20".into()];
    assert_eq!(s.sync(), std::slice::from_ref(&expected));
    // The same version, and the same history again.
    let items = s.syncer.client.work_items(&[OTHER]).unwrap();
    s.syncer.save(items).unwrap();
    let sql = "UPDATE log_state SET updated = -1";
    s.store().db.execute(sql, []).unwrap();
    s.syncer.histories.look = true;
    assert_eq!(s.catch_up(), Vec::<Vec<String>>::new());
    // Nobody showed them before it stopped.
    s.restart();
    assert_eq!(s.sync(), std::slice::from_ref(&expected));
    s.store().told(&expected, None).unwrap();
    s.restart();
    assert_eq!(s.sync(), Vec::<Vec<String>>::new());
    assert_eq!(s.ids(), expected);
    // Another change comes alone.
    let id = s.change(OTHER, kim(), json!({}), &[("priority", "3", "4")]);
    assert_eq!(s.sync(), [[format!("log:{id}:changed")]]);
}

#[test]
fn taken_away() {
    let mut s = setup();
    let id = s.assign(MINE, person("lee", "Lee"), ACCOUNT_ID, kim());
    // Not mine any more.
    s.change(MINE, kim(), json!({}), &[("status", "1", "2")]);
    s.sync();
    let gone = format!("log:{id}:unassigned Lee: assigned this to Kim");
    assert_eq!(s.list(), [&*gone]);
    s.change(MINE, kim(), json!({}), &[("status", "2", "1")]);
    s.sync();
    assert_eq!(s.list(), [gone]);
}

#[test]
fn taken_away_before_its_history_came() {
    let mut s = setup();
    let id = s.assign(MINE, kim(), ACCOUNT_ID, Value::Null);
    // Each version is saved, and only the last one gets its history.
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.change(MINE, kim(), json!({}), &[("status", "1", "2")]);
    s.sync();
    assert_eq!(
        s.list(),
        [format!("log:{id}:unassigned Kim: took this off your list")]
    );
}

#[test]
fn first_copy_is_quiet() {
    let mut s = before_the_copy();
    s.comment(MINE, 20, kim(), mention_in(&[]));
    s.assign(MINE, kim(), "", me());
    s.sync();
    // It changes once more, with everything from before still in it.
    s.change(MINE, kim(), json!({}), &[]);
    s.sync();
    assert_eq!(s.ids(), NOTHING);

    // Another space can be seen from now on.
    let there = json!({"assignee": me(), "created": jira_time(Utc::now()),
        "description": mention_in(&[])});
    s.fake.put_item(made("CD", 10, there));
    s.comment(10, 21, kim(), mention_in(&[]));
    let space = |id: &str, key: &str| json!({"id": id, "key": key, "name": key});
    let spaces = vec![space("1", "AB"), space("2", "CD")];
    s.fake.set_references(RefKind::Space, spaces);
    s.syncer.refresh_references().unwrap();
    s.sync();
    s.syncer.compare_ids().unwrap();
    s.change(10, kim(), json!({}), &[]);
    s.sync();
    assert_eq!(s.ids(), NOTHING);
    s.comment(10, 22, kim(), text("New"));
    s.sync();
    assert_eq!(s.ids(), ["comment:22"]);

    // Without that space for a while, it starts again.
    crate::sync::choose_spaces(s.store(), &["AB".into()]).unwrap();
    let mut query = s
        .store()
        .db
        .prepare("SELECT space FROM notice_since")
        .unwrap();
    let left: Vec<String> = query
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(left, ["1"]);
}

#[test]
fn newly_involved() {
    let mut s = setup();
    // Months of history that Jirst didn't have. It was mine before.
    let month = Utc::now() - TimeDelta::days(30);
    for (id, field, from, to) in [
        (1, "assignee", "", ACCOUNT_ID),
        (2, "status", "2", "1"),
        (3, "assignee", ACCOUNT_ID, "kim"),
    ] {
        let at = month + TimeDelta::days(id);
        s.histories
            .push((OTHER, history(id as u64, at, &[(field, from, to)])));
    }
    s.comment_at(OTHER, 20, kim(), text("Old"), month);
    s.sync();
    let id = s.assign(OTHER, kim(), "kim", me());
    s.sync();
    assert_eq!(s.ids(), [format!("log:{id}:assigned")]);

    // The same for one that wasn't here. Of that one only the assignment counts.
    s.fake.put_item(made("AB", 10, json!({})));
    let at = Utc::now() - TimeDelta::hours(1);
    s.histories
        .push((10, history(50, at, &[("status", "1", "2")])));
    s.comment_at(10, 21, kim(), text("Old"), month);
    s.comment(10, 22, kim(), text("New"));
    let id = s.assign(10, kim(), "", me());
    s.sync();
    assert_eq!(
        s.ids()[1..],
        ["comment:22".into(), format!("log:{id}:assigned")]
    );
}

#[test]
fn after_two_weeks() {
    let mut s = setup();
    s.count_since(TimeDelta::days(20));
    let mut expected = Vec::new();
    for days in [14, 9, 2] {
        let id = 20 + days as u64;
        let at = Utc::now() - TimeDelta::days(days);
        s.comment_at(MINE, id, kim(), text("Hi"), at);
        expected.push(format!("comment:{id}"));
    }
    let id = s.assign(OTHER, kim(), "", me());
    expected.push(format!("log:{id}:assigned"));
    s.restart();
    assert_eq!(s.sync(), std::slice::from_ref(&expected));
    let groups = s.store().notice_groups(Which::default(), 9).unwrap();
    let items: Vec<_> = groups.iter().map(|it| (it.item, it.unread)).collect();
    assert_eq!(items, [(OTHER, 1), (MINE, 3)]);
    let newest = groups[1].notices.iter().map(|it| &*it.id);
    assert_eq!(
        newest.collect::<Vec<_>>(),
        ["comment:22", "comment:29", "comment:34"]
    );
}

#[test]
fn history_comes_later() {
    let mut s = setup();
    let entries = [("status", "1", "2"), ("assignee", "", ACCOUNT_ID)];
    let id = s.change(WATCHED, kim(), json!({"assignee": me()}), &entries);
    s.comment(WATCHED, 20, kim(), text("Yours"));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.ids(), ["comment:20"]);
    s.syncer.fetch_history().unwrap();
    assert_eq!(s.ids(), ["comment:20"], "one of the two is in");
    s.restart();
    // Something makes the history old before the other one came.
    let sql = "UPDATE log_state SET updated = -1 WHERE item = ?1";
    s.store().db.execute(sql, [WATCHED as i64]).unwrap();
    let assigned = format!("log:{id}:assigned");
    let status = format!("log:{id}:status");
    let expected = [assigned, status, "comment:20".to_string()];
    assert_eq!(s.sync(), std::slice::from_ref(&expected));
    assert_eq!(s.ids(), expected);
}

#[test]
fn history_newer_than_the_version() {
    let mut s = setup();
    // Each is saved before the next change, and the history already has both.
    s.change(MINE, kim(), json!({}), &[("priority", "3", "4")]);
    s.assign(OTHER, kim(), "", me());
    s.syncer.fetch_changes(Utc::now()).unwrap();
    let away = s.assign(MINE, kim(), ACCOUNT_ID, person("bob", "Bob"));
    s.assign(OTHER, kim(), ACCOUNT_ID, Value::Null);
    s.catch_up();
    let early = s.ids();
    assert!(!early.contains(&format!("log:{away}:changed")), "{early:?}");
    s.sync();
    let of_mine = s.all().into_iter().filter(|it| it.item == MINE);
    let of_mine: Vec<String> = of_mine.map(|it| it.id).collect();
    let changed = format!("log:{}:changed", away - 2);
    assert_eq!(of_mine, [changed, format!("log:{away}:unassigned")]);
}

#[test]
fn comes_back() {
    let mut s = setup();
    s.comment(MINE, 20, kim(), mention_in(&[]));
    s.assign(MINE, kim(), "", me());
    s.sync();
    assert_eq!(s.ids().len(), 2);
    // Sync never saw this one before it went.
    s.comment(MINE, 22, kim(), mention_in(&[]));
    let there = s.fake.get_item(MINE);
    s.fake.remove_item(MINE);
    s.syncer.compare_ids().unwrap();
    assert_eq!(s.ids(), NOTHING);
    s.fake.put_item(there);
    s.syncer.compare_ids().unwrap();
    s.sync();
    assert_eq!(s.ids(), ["mention:22"]);
    s.comment(MINE, 21, kim(), text("Hi"));
    s.sync();
    assert_eq!(s.ids(), ["mention:22", "comment:21"]);
}

#[test]
fn refused_history_holds_up_nothing() {
    let mut s = setup();
    s.fake.refuse_history(Some(MINE));
    s.comment(MINE, 20, kim(), text("Hi"));
    assert_eq!(s.sync(), [["comment:20"]]);

    // Only the description: the rest is told without it.
    s.fake.refuse_history_of(WATCHED, "description");
    let new = json!({"description": text("New")});
    let changes = [("description", "a", "b"), ("priority", "3", "4")];
    let id = s.change(WATCHED, kim(), new, &changes);
    s.sync();
    assert!(s.ids().contains(&format!("log:{id}:changed")));
}

#[test]
fn gone() {
    let mut s = setup();
    for id in [MINE, REPORTED, WATCHED] {
        s.comment(id, 20 + id, kim(), text("Hi"));
    }
    s.sync();
    s.store().mute(MINE, true).unwrap();
    s.fake.remove_item(MINE);
    s.syncer.compare_ids().unwrap();
    assert_eq!(s.ids(), ["comment:22", "comment:23"]);
    assert_eq!(s.store().muted().unwrap(), Vec::<u64>::new());
    // Moved: another key, and the same id.
    let mut moved = s.fake.get_item(REPORTED);
    moved["key"] = json!("AB-99");
    s.fake.put_item(moved);
    s.change(REPORTED, kim(), json!({}), &[]);
    s.sync();
    assert_eq!(s.store().key_of(REPORTED).unwrap().unwrap(), "AB-99");
    assert_eq!(s.ids(), ["comment:22", "comment:23"]);
    // One that waits to be deleted isn't shown.
    let delete = Change::Delete { subtasks: vec![] };
    s.store().add_edit(WATCHED, delete, Utc::now()).unwrap();
    assert_eq!(s.ids(), ["comment:22"]);
    assert_eq!(s.store().unread().unwrap(), (1, 0));
}

#[test]
fn muted() {
    let mut s = setup();
    s.comment(MINE, 20, kim(), text("Hi"));
    s.sync();
    s.store().mute(MINE, true).unwrap();
    assert_eq!(s.store().muted().unwrap(), [MINE]);
    assert_eq!(s.store().unread().unwrap(), (1, 0));
    s.comment(MINE, 21, kim(), text("Hi"));
    s.comment(MINE, 22, kim(), mention_in(&[]));
    s.change(MINE, kim(), json!({}), &[("status", "1", "2")]);
    s.sync();
    assert_eq!(s.ids(), ["comment:20", "mention:22"]);
    s.store().mute(MINE, false).unwrap();
    s.comment(MINE, 23, kim(), text("Hi"));
    s.sync();
    assert_eq!(s.ids(), ["comment:20", "mention:22", "comment:23"]);
}

#[test]
fn by_wish() {
    let mut s = setup();
    assert_eq!(s.store().wishes().unwrap(), Wishes::default());
    let nothing = Wishes {
        status: Wish::Nothing,
        commented: Wish::Nothing,
        ..Wishes::default()
    };
    s.store().set_wishes(&nothing).unwrap();
    assert_eq!(s.store().wishes().unwrap(), nothing);
    s.comment(MINE, 20, kim(), text("Hi"));
    let id = s.change(
        MINE,
        kim(),
        json!({}),
        &[("status", "1", "2"), ("priority", "3", "4")],
    );
    s.sync();
    s.store().set_wishes(&Wishes::default()).unwrap();
    s.change(MINE, kim(), json!({}), &[]);
    s.sync();
    assert_eq!(s.ids(), [format!("log:{id}:changed")]);
    // Only direct ones go to the desktop, until they are read.
    s.comment(MINE, 21, kim(), text("Hi"));
    s.sync();
    let mut all = s.all();
    let on_desktop = |it: &Notice| Wishes::default().on_desktop(it, None);
    assert_eq!((on_desktop(&all[0]), on_desktop(&all[1])), (false, true));
    all[1].read = true;
    assert!(!on_desktop(&all[1]));
}

#[test]
fn wishes_of_one_space() {
    let mut s = setup();
    let own = Wishes {
        status: Wish::Nothing,
        commented: Wish::List,
        ..Wishes::default()
    };
    let wishes = Wishes {
        spaces: [("1".to_string(), own)].into(),
        ..Wishes::default()
    };
    s.store().set_wishes(&wishes).unwrap();
    assert_eq!(s.store().wishes().unwrap(), wishes);
    let entries = [("status", "1", "2"), ("priority", "3", "4")];
    let id = s.change(MINE, kim(), json!({}), &entries);
    s.comment(MINE, 20, kim(), text("Hi"));
    s.sync();
    assert_eq!(s.ids(), [format!("log:{id}:changed"), "comment:20".into()]);
    let comment = &s.all()[1];
    assert!(!wishes.on_desktop(comment, Some("1")));
    assert!(wishes.on_desktop(comment, Some("2")) && wishes.on_desktop(comment, None));

    // Another space goes on as before.
    let other = [("2".to_string(), wishes.spaces["1"].clone())].into();
    let wishes = Wishes {
        spaces: other,
        ..Wishes::default()
    };
    s.store().set_wishes(&wishes).unwrap();
    let id = s.change(MINE, kim(), json!({}), &[("status", "2", "1")]);
    s.sync();
    assert_eq!(s.ids()[2..], [format!("log:{id}:status")]);
}

#[test]
fn changed_description() {
    let mut s = setup();
    let texts = [("description", "old", "a text of someone")];
    let asked = |s: &Setup| {
        let all = s.fake.asked_histories().into_iter();
        let all = all.filter(|(fields, _)| *fields == ["description"]);
        all.flat_map(|(_, items)| items).collect::<Vec<_>>()
    };
    asked(&s);
    let written = |words: &str| json!({"description": text(words)});
    let mut ids = Vec::new();
    for id in [MINE, REPORTED, WATCHED, OTHER] {
        ids.push(s.change(id, kim(), written("One"), &texts));
    }
    s.sync();
    let told = |id: &u64| format!("log:{id}:changed Kim: changed description");
    let expected: Vec<_> = ids[..3].iter().map(told).collect();
    assert_eq!(s.list(), expected);
    let mut items = asked(&s);
    items.sort();
    assert_eq!(items, [MINE, REPORTED, WATCHED]);

    // The text isn't kept, and nobody asks who changed it when nobody did.
    let log = s.store().history_of(&[MINE]).unwrap().remove(0).1;
    assert!(log.iter().all(|it| it.from.is_none() && it.to.is_none()));
    s.change(MINE, kim(), json!({}), &[("priority", "3", "4")]);
    s.sync();
    assert_eq!((asked(&s), s.ids().len()), (vec![], 4));

    // By me in the browser.
    s.change(MINE, me(), written("Two"), &texts);
    s.sync();
    assert_eq!((asked(&s), s.ids().len()), (vec![MINE], 4));

    // Together with something else it is one notice, also when another version comes in between
    // and Jirst starts again before the history is there.
    let both = [texts[0], ("duedate", "2026-01-03", "")];
    let id = s.change(MINE, kim(), written("Three"), &both);
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.restart();
    s.comment(MINE, 20, kim(), text("Look"));
    s.sync();
    let words = "changed description and due date to none";
    assert_eq!(
        s.list()[4..],
        [
            format!("log:{id}:changed Kim: {words}"),
            "!comment:20 Kim: Look".into()
        ]
    );
}

fn notice(id: usize, item: u64, at: DateTime<Utc>) -> Notice {
    Notice {
        id: id.to_string(),
        item,
        kind: NoticeKind::Status,
        by: None,
        at,
        words: "x".into(),
        direct: id.is_multiple_of(2),
        read: false,
    }
}

#[test]
fn kept_for_90_days() {
    let mut s = setup();
    let now = Utc::now();
    let ago = |id: usize| now - TimeDelta::minutes(id as i64);
    let mut all: Vec<Notice> = (0..5_010).map(|id| notice(id, MINE, ago(id))).collect();
    all.push(notice(6_000, MINE, now - TimeDelta::days(91)));
    s.store().add_notices(&all[..5]).unwrap();
    s.store().add_notices(&all[5_010..]).unwrap();
    s.store().drop_old_notices(now).unwrap();
    assert_eq!(s.ids(), ["4", "3", "2", "1", "0"]);
    s.store().add_notices(&all[..5_010]).unwrap();
    s.store().drop_old_notices(now).unwrap();
    let left = s.ids();
    assert_eq!((left.len(), &*left[0]), (5_000, "4999"));
}

#[test]
fn reading_and_the_desktop() {
    let mut s = setup();
    let now = Utc::now();
    let ago = |hours| now - TimeDelta::hours(hours);
    let all = [
        notice(1, MINE, ago(4)),
        notice(2, WATCHED, ago(3)),
        notice(4, MINE, ago(2)),
        notice(5, OTHER, ago(1)),
    ];
    s.store().add_notices(&all).unwrap();
    let shown = |s: &mut Setup, direct, unread_only, max| -> Vec<String> {
        let which = Which {
            direct,
            unread_only,
        };
        let groups = s.store().notice_groups(which, max).unwrap();
        let groups = groups.into_iter().map(|it| {
            let ids: Vec<&str> = it.notices.iter().map(|it| &*it.id).collect();
            format!("{}: {} ({})", it.item, ids.join(" "), it.unread)
        });
        groups.collect()
    };
    assert_eq!(shown(&mut s, None, false, 2), ["4: 5 (1)", "1: 4 1 (2)"]);
    assert_eq!(
        shown(&mut s, Some(true), false, 9),
        ["1: 4 (1)", "3: 2 (1)"]
    );
    assert_eq!(s.store().unread().unwrap(), (2, 2));
    // Opening a work item reads its notices.
    s.store().view(&Viewed::Item(MINE), now).unwrap();
    assert_eq!(s.store().unread().unwrap(), (1, 1));
    assert_eq!(shown(&mut s, None, true, 9), ["4: 5 (1)", "3: 2 (1)"]);
    let ids = |all: &[&str]| all.iter().map(|it| it.to_string()).collect::<Vec<_>>();
    s.store().mark_unread(&ids(&["1", "4"])).unwrap();
    assert_eq!(s.store().unread().unwrap(), (2, 2));
    s.store().mark_read(&[MINE], Some(true)).unwrap();
    assert_eq!(s.store().unread().unwrap(), (1, 2));
    s.store().mark_read(&[MINE], None).unwrap();
    assert_eq!(s.store().unread().unwrap(), (1, 1));
    let none = s.store().mark_all_read(false, &ids(&["5"])).unwrap();
    assert!(none.is_empty(), "{none:?}");
    let mut marked = s.store().mark_all_read(true, &[]).unwrap();
    assert_eq!(s.store().unread().unwrap(), (0, 1));
    marked.extend(s.store().mark_all_read(false, &[]).unwrap());
    assert_eq!(marked.len(), 2);
    assert_eq!(s.store().unread().unwrap(), (0, 0));
    // Only what was unread before comes back.
    s.store().mark_unread(&marked).unwrap();
    assert_eq!(shown(&mut s, None, true, 9), ["4: 5 (1)", "3: 2 (1)"]);

    s.store().told(&ids(&["2"]), Some("one")).unwrap();
    s.store().told(&ids(&["1", "4", "5"]), Some("two")).unwrap();
    let both = [
        ("one".into(), vec![WATCHED]),
        ("two".into(), vec![MINE, OTHER]),
    ];
    assert_eq!(s.store().desktop_tags().unwrap(), both);
    // What is unread about 4 isn't direct, so nothing keeps the second one there.
    assert_eq!(s.store().finished_tags().unwrap(), ["two"]);
    let found = s.store().notices(&ids(&["1", "5", "gone"])).unwrap();
    assert_eq!(
        found.iter().map(|it| &*it.id).collect::<Vec<_>>(),
        ["5", "1"]
    );
    assert_eq!(
        format!("{:?}", found[1]),
        format!("Notice(1 on 1 at {})", found[1].at)
    );
    // The message can still be there when the work item is gone.
    s.store().remove_work_items(&[WATCHED]).unwrap();
    assert_eq!(s.store().desktop_tags().unwrap().len(), 2);
    assert_eq!(s.store().finished_tags().unwrap(), ["one", "two"]);
    s.store().forget_tag("one").unwrap();
    assert_eq!(s.store().desktop_tags().unwrap(), both[1..]);
}

#[test]
fn older_copy_starts_now() {
    let mut s = setup();
    let space = |id: &str| Reference {
        kind: RefKind::Space,
        id: id.into(),
        name: id.into(),
        json: json!({}),
    };
    let spaces = [space("1"), space("2")];
    s.store()
        .replace_references(RefKind::Space, &spaces)
        .unwrap();
    let now = Utc::now();
    start_notices(&s.syncer.store.db, now).unwrap();
    let mut since = |space: &str| {
        let sql = "SELECT at FROM notice_since WHERE space = ?1";
        let db = &s.store().db;
        db.query_row(sql, [space], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert!(since("1") < now.timestamp_millis());
    assert_eq!(since("2"), now.timestamp_millis());
    // Nothing starts before the first copy is done.
    let mut s = before_the_copy();
    s.store()
        .replace_references(RefKind::Space, &spaces)
        .unwrap();
    start_notices(&s.syncer.store.db, now).unwrap();
    let count = "SELECT count(*) FROM notice_since";
    let count = s
        .store()
        .db
        .query_row(count, [], |row| row.get::<_, i64>(0));
    assert_eq!(count.unwrap(), 0);
}

/// For "What happened lately": everything in one change, also by yourself.
#[test]
fn one_change_in_words() {
    let mut s = setup();
    let mut words = |entries: &[(&str, &str, &str)]| {
        s.change(OTHER, me(), json!({}), entries);
        s.sync();
        s.store().want_more_history(&[OTHER]).unwrap();
        s.syncer.histories.look = true;
        s.catch_up();
        let all = s.store().history_of(&[OTHER]).unwrap().remove(0).1;
        let change = all.chunk_by(|a, b| a.id == b.id).last().unwrap();
        s.store().words_of(OTHER, change).unwrap()
    };
    assert_eq!(
        words(&[
            ("status", "1", "2"),
            ("resolution", "", "1"),
            ("priority", "3", "4")
        ]),
        "changed the status to Done and changed priority to High"
    );
    assert_eq!(words(&[("assignee", "", "gone")]), "changed assignee");
    assert_eq!(
        words(&[("timespent", "", "60"), ("timeestimate", "60", "0")]),
        "logged time"
    );
    assert_eq!(words(&[("child", "", "9")]), "added a child item");
}

/// It runs for everything that sync brings in, also with 10,000 work items.
#[test]
fn counting_starts_at_the_notices() {
    let mut s = setup();
    let store = s.store();
    let is_here = <Store as NoticeStore>::IS_HERE;
    let sql = format!("EXPLAIN QUERY PLAN SELECT * FROM notice WHERE NOT read AND {is_here}");
    let mut query = store.db.prepare(&sql).unwrap();
    let steps = query.query_map([], |row| row.get::<_, String>("detail"));
    let steps: Vec<String> = steps.unwrap().map(Result::unwrap).collect();
    assert_eq!(steps[0], "SCAN notice", "{steps:?}");
}

/// The same as [`setup`] on a site with agents.
fn with_agents() -> Setup {
    let mut s = before_the_copy();
    let fields = s.store().references_in_order(RefKind::Field).unwrap();
    let mut fields: Vec<Value> = fields.into_iter().map(|it| it.json).collect();
    fields.push(
        json!({"id": SESSIONS, "name": "Agents", "clauseNames": ["AgentSessions"],
        "schema": {"type": "array", "custom": "x:agent-sessions"}}),
    );
    s.fake.set_references(RefKind::Field, fields);
    s.sync();
    s.count_since(TimeDelta::days(1));
    s
}

/// What Robin does for someone, as Jira gives it. It changed this many seconds ago.
fn session(by: &str, category: &str, state: &str, seconds: i64) -> Value {
    let at = |ago: i64| jira_time(Utc::now() - TimeDelta::seconds(ago));
    json!([{"sessionId": "s1", "state": state, "stateCategory": category,
        "authorAccountId": by, "agentAccountId": "robin", "startTime": at(seconds + 300),
        "lastStateChangeAt": at(seconds)}])
}

fn words(s: &mut Setup) -> Vec<String> {
    let all = s.all().into_iter();
    all.map(|it| {
        format!(
            "{} {}{}",
            it.by.unwrap().name,
            it.words,
            if it.direct { "!" } else { "" }
        )
    })
    .collect()
}

#[test]
fn my_agent_tells_how_it_goes() {
    let mut s = with_agents();
    let mut expected = Vec::new();
    // It isn't my work: I only started it.
    for (category, state, seconds, says) in [
        ("WORKING", "WORKING", 60, None),
        (
            "NEEDS_INPUT",
            "INPUT_REQUIRED",
            2,
            Some("Agent needs input!"),
        ),
        ("WORKING", "WORKING", 20, None),
        ("FINISHED", "FAILED", 0, Some("Agent failed!")),
    ] {
        s.fake
            .set_sessions(OTHER, session(ACCOUNT_ID, category, state, seconds));
        s.sync();
        expected.extend(says);
        assert_eq!(words(&mut s), expected);
    }
    s.fake
        .set_sessions(MINE, session(ACCOUNT_ID, "FINISHED", "COMPLETED", 0));
    s.sync();
    assert!(words(&mut s).contains(&"Agent finished!".to_string()));
    let kind = s.all().last().unwrap().kind.clone();
    let session = "s1".to_string();
    assert_eq!(kind, NoticeKind::Agent { session });
}

/// Sync hears of an agent and what it did at once, and asks for its name after that.
#[test]
fn agent_gets_its_name_later() {
    let mut s = with_agents();
    let robin = json!({"accountId": "robin", "displayName": "Robin"});
    let people = json!({"values": [robin], "isLast": true});
    s.fake.set_answer("/rest/api/3/user/bulk", 200, people);
    s.fake
        .set_sessions(OTHER, session(ACCOUNT_ID, "FINISHED", "COMPLETED", 0));
    s.sync();
    assert_eq!(words(&mut s), ["Robin finished!"]);
}

#[test]
fn agents_of_others_are_quiet() {
    let mut s = with_agents();
    s.fake
        .set_sessions(MINE, session("kim", "NEEDS_INPUT", "INPUT_REQUIRED", 0));
    s.sync();
    assert_eq!(s.ids(), NOTHING);
}

#[test]
fn agent_is_told_once() {
    let mut s = with_agents();
    s.fake.set_sessions(
        MINE,
        session(ACCOUNT_ID, "NEEDS_INPUT", "INPUT_REQUIRED", 60),
    );
    assert_eq!(s.sync().len(), 1);
    assert_eq!(s.sync().len(), 0);
    s.restart();
    s.sync();
    s.change(
        MINE,
        kim(),
        json!({"summary": "Other"}),
        &[("summary", "Old", "Other")],
    );
    s.sync();
    let agent = |s: &mut Setup| s.ids().iter().filter(|it| it.starts_with("agent:")).count();
    assert_eq!(agent(&mut s), 1);
    // The next time that it needs something is news.
    s.fake.set_sessions(
        MINE,
        session(ACCOUNT_ID, "NEEDS_INPUT", "INPUT_REQUIRED", 0),
    );
    s.sync();
    assert_eq!(agent(&mut s), 2);
}

#[test]
fn old_sessions_are_quiet() {
    // In the first copy.
    let mut s = before_the_copy();
    s.fake
        .set_sessions(MINE, session(ACCOUNT_ID, "FINISHED", "COMPLETED", 0));
    s.sync();
    assert_eq!(s.ids(), NOTHING);
    // When an older Jirst didn't notice them.
    let mut s = with_agents();
    let sql = "DELETE FROM setting WHERE name = 'sync.sessions_caught_up'";
    assert_eq!(s.store().db.execute(sql, []).unwrap(), 1);
    s.fake
        .set_sessions(MINE, session(ACCOUNT_ID, "FINISHED", "COMPLETED", 18_000));
    s.sync();
    assert!(!agents::of(&s.store().work_item_in_jira(MINE).unwrap().unwrap()).is_empty());
    assert_eq!(s.ids(), NOTHING);
    // From before notices count.
    let mut s = with_agents();
    s.count_since(TimeDelta::zero());
    s.fake
        .set_sessions(MINE, session(ACCOUNT_ID, "FINISHED", "COMPLETED", 60));
    s.sync();
    assert_eq!(s.ids(), NOTHING);
}

#[test]
fn no_wish_for_agents() {
    let mut s = with_agents();
    let mut wishes = Wishes::default();
    assert_eq!(wishes.agents, Wish::ListAndDesktop);
    wishes.agents = Wish::Nothing;
    s.store().set_wishes(&wishes).unwrap();
    s.fake.set_sessions(
        MINE,
        session(ACCOUNT_ID, "NEEDS_INPUT", "INPUT_REQUIRED", 0),
    );
    s.sync();
    assert_eq!(s.ids(), NOTHING);
}
