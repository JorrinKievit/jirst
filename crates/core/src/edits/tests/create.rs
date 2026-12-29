//! New work items, and edits that wait for others.

use serde_json::Map;

use super::super::create::REAL_IDS;
use super::*;
use crate::{
    ask::{FieldKind, FormField, Questions},
    board::{BoardView, CardColour, Cover},
    fake_jira::item_in,
    forms::Purpose,
    model::{RefKind, Reference},
    search::{self, FoundIn},
    store::Viewed,
};

fn new_one(summary: &str) -> NewItem {
    NewItem {
        space: json!({"id": "1", "key": "AB", "name": "AB", "projectTypeKey": "software"}),
        work_type: json!({"id": "10", "name": "Story"}),
        fields: json!({"summary": summary}).as_object().unwrap().clone(),
        status: status("1"),
        chosen: false,
    }
}

fn below(summary: &str, parent: u64) -> NewItem {
    let mut new = new_one(summary);
    new.fields.insert("parent".into(), item_value(parent));
    new
}

fn chosen(summary: &str, id: &str) -> NewItem {
    NewItem {
        status: status(id),
        chosen: true,
        ..new_one(summary)
    }
}

/// A work item as the value of a parent.
fn item_value(id: u64) -> Value {
    let key = match is_new(id) {
        true => new_key(id),
        false => format!("AB-{id}"),
    };
    json!({"id": id.to_string(), "key": key, "fields": {"summary": "Above"}})
}

fn set(field: &str, from: Value, to: Value) -> Change {
    Change::Field {
        field: field.into(),
        name: field.into(),
        from,
        to,
    }
}

fn labels(add: &[&str], remove: &[&str]) -> Change {
    Change::Items {
        field: "labels".into(),
        name: "Labels".into(),
        add: add.iter().map(|it| json!(it)).collect(),
        remove: remove.iter().map(|it| json!(it)).collect(),
    }
}

fn high() -> Value {
    json!({"id": "2", "name": "High"})
}

fn low() -> Value {
    json!({"id": "4", "name": "Low"})
}

fn step(item: u64, change: Change, after: &[usize]) -> Step {
    Step {
        item,
        change,
        after: after.to_vec(),
    }
}

/// Stories take all of these, and bugs have no labels.
fn setup() -> Setup {
    let mut s = super::setup();
    s.fake.set_defaults(json!({"status": status("1").json}));
    let field = |id: &str| FormField {
        id: id.into(),
        name: format!("The {id}"),
        required: false,
        kind: FieldKind::Text,
        default: None,
        operations: vec!["set".into()],
    };
    for (work_type, fields) in [
        (
            "10",
            &["summary", "priority", "labels", "assignee", "parent"][..],
        ),
        ("11", &["summary", "priority", "assignee", "parent"]),
    ] {
        let fields: Vec<_> = fields.iter().map(|id| field(id)).collect();
        let store = &mut s.syncer.store;
        store
            .save_form("1", work_type, Purpose::Create, &fields, Utc::now())
            .unwrap();
    }
    let rank = Reference {
        kind: RefKind::Field,
        id: RANK.into(),
        name: "Rank".into(),
        json: json!({"schema": {"custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"}}),
    };
    let store = &mut s.syncer.store;
    store.replace_references(RefKind::Field, &[rank]).unwrap();
    s
}

impl Setup {
    fn create(&mut self, new: NewItem) -> u64 {
        let id = new_id();
        self.add(id, Change::Create(new));
        id
    }

    fn new_shown(&self, id: u64) -> WorkItem {
        let store = &self.syncer.store;
        store.work_item(&new_key(id)).unwrap().unwrap()
    }

    fn new_item(&self, id: u64) -> NewItem {
        self.syncer.store.new_item(id).unwrap().unwrap()
    }

    fn create_edit(&self, item: u64) -> Edit {
        let mut edits = self.edits().into_iter();
        edits
            .find(|edit| edit.item == item && edit.is_create())
            .unwrap()
    }

    fn try_again(&mut self, item: u64) {
        let id = self.create_edit(item).id;
        self.syncer.store.retry_edit(id, None).unwrap();
    }

    fn discard(&mut self, item: u64) {
        let id = self.create_edit(item).id;
        assert!(self.syncer.store.discard_edit(id).unwrap());
    }

    /// The only one that was made, as Jira has it.
    fn made(&self) -> Value {
        let mut made = self.fake.made();
        assert_eq!(made.len(), 1);
        made.pop().unwrap()
    }

    fn refuse_next(&mut self, reason: &'static str) {
        self.fake.trouble(Trouble::Refuse(400, reason));
        self.send().unwrap();
    }

    fn bodies(&self, path: &str) -> Vec<Value> {
        let writes = self.fake.writes().into_iter();
        let writes = writes.filter(|(line, _)| line == path);
        writes.map(|(_, body)| body).collect()
    }

    /// Everything in every table, as text.
    fn everything(&self) -> String {
        let db = &self.syncer.store.db;
        let sql = "SELECT name FROM sqlite_master WHERE type = 'table'
                   AND name NOT LIKE 'words%'";
        let mut query = db.prepare(sql).unwrap();
        let names = query.query_map([], |row| row.get::<_, String>(0)).unwrap();
        let mut all = String::new();
        for name in names.map(Result::unwrap) {
            let mut query = db.prepare(&format!("SELECT * FROM {name}")).unwrap();
            let columns = query.column_count();
            let mut rows = query.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                // The only place that keeps a temporary id, next to the real one.
                if name == "setting" && row.get_ref(0).unwrap().as_str() == Ok(REAL_IDS) {
                    continue;
                }
                for column in 0..columns {
                    all += &format!("{name} {:?}\n", row.get_ref(column).unwrap());
                    if let Ok(text) = row.get_ref(column).unwrap().as_str() {
                        all += &format!("{name} {text}\n");
                    }
                }
            }
        }
        all
    }

    fn no_temporary_id_was_sent(&self) {
        let sent = format!("{:?} {:?}", self.fake.requests(), self.fake.writes());
        for edit in self.edits() {
            assert!(!is_new(edit.item) || !sent.contains(&edit.item.to_string()));
        }
        assert!(!sent.contains("new:"), "{sent}");
        // Whole words, because 1 in 6,000 random markers has such a number in it.
        let words = sent.split(|c: char| !c.is_ascii_alphanumeric());
        let mut ids = words.filter_map(|it| it.parse().ok());
        assert_eq!(ids.find(|id| is_new(*id)), None);
    }
}

const CREATE: &str = "POST /rest/api/3/issue";

// The store.

#[test]
fn temporary_ids() {
    let ids: HashSet<u64> = (0..1000).map(|_| new_id()).collect();
    assert_eq!(ids.len(), 1000);
    assert!(ids.iter().all(|id| is_new(*id)));
    assert!(!is_new(10_000) && !is_new(NOT_IN_JIRA - 1) && !is_new(u64::MAX));
    assert!(is_new(NOT_IN_JIRA) && is_new(i64::MAX as u64));
}

#[test]
fn new_item_is_everywhere() {
    let mut s = setup();
    let mut index = Index::load(&s.syncer.store).unwrap();
    let mut new = new_one("Xylophone");
    new.fields.insert("priority".into(), high());
    let id = s.create(new);
    let store = &s.syncer.store;
    index.reload(store, &[new_key(id)]).unwrap();
    assert_eq!(&*index.item(id).unwrap().first("priority").unwrap().id, "2");
    for _ in 0..2 {
        let shown = s.new_shown(id);
        assert_eq!(shown.fields["summary"], "Xylophone");
        assert_eq!(shown.fields["creator"]["accountId"], ACCOUNT_ID);
        assert_eq!(shown.space_key, "AB");
        let index = Index::load(&s.syncer.store).unwrap();
        let hits = search::find("xylo", &index, &s.syncer.store, 10).unwrap();
        assert_eq!((hits[0].id, hits[0].found_in), (id, FoundIn::Summary));
        assert_eq!(hits.len(), 1);
        s.restart();
    }
    // Under the last card, and each next one under that.
    let rank = |s: &Setup, id| s.new_shown(id).fields[RANK].as_str().unwrap().to_string();
    let second = s.create(new_one("Second"));
    assert!(*rank(&s, id) > *s.shown(3).fields[RANK].as_str().unwrap());
    assert!(rank(&s, second) > rank(&s, id));
    s.add(second, super::rank(Place::Before(2), "0|i00001i"));
    assert_eq!(rank(&s, second), "0|i00001i");
    // Another rank isn't made when it changes.
    let before = rank(&s, id);
    let store = &mut s.syncer.store;
    store.change_new(id, new_one("Changed")).unwrap();
    assert_eq!(rank(&s, id), before);
}

#[test]
fn sync_leaves_it_alone() {
    let mut s = setup();
    let refused = s.create(new_one("Refused"));
    s.refuse_next("No");
    let parent = s.create(new_one("Waits"));
    // One that can't go, because what it waits for doesn't.
    let waiting = s.create(below("Waits too", refused));
    s.discard(parent);
    s.syncer.store.set_setting("me.week_start", "x").unwrap();
    s.syncer.compare_ids().unwrap();
    s.syncer.find_week_start(Utc::now()).unwrap();
    s.restart();
    *s.syncer.cards.slot.lock().unwrap() = Some(vec![waiting, 1, refused]);
    s.syncer.round().unwrap();
    s.syncer.round().unwrap();
    let index = Index::load(&s.syncer.store).unwrap();
    for id in [refused, waiting] {
        s.new_shown(id);
        assert!(index.item(id).is_some());
    }
    assert_eq!(s.states(), ["Refused", "Waiting"]);
    s.no_temporary_id_was_sent();
    assert!(s.syncer.store.transitions(1).unwrap().is_some());

    let before = s.fake.requests().len();
    let account = account();
    let ask = crate::ask::Ask::new(s.fake.client(), &account);
    assert!(ask.transitions(refused).is_err() && ask.form(refused, "1").is_err());
    assert!(ask.edit_form(refused).is_err() && ask.pictures(refused, None).is_err());
    let key = new_key(refused);
    assert!(ask.assignable(crate::ask::Among::Item(&key), "").is_err());
    assert!(ask.mentionable(crate::ask::Among::Item(&key), "k").is_err());
    assert!(ask.find_key(&key).unwrap().is_none());
    assert_eq!(s.fake.requests().len(), before);
}

#[test]
fn not_found_as_a_key() {
    let mut s = setup();
    let id = s.create(new_one("Something"));
    let site = SiteUrl::parse("example").unwrap();
    assert!(search::read("new-12", &site) == search::Typed::Key("NEW-12".into(), None));
    let index = Index::load(&s.syncer.store).unwrap();
    for typed in ["new-12", "new", &id.to_string()[..5]] {
        let hits = search::find(typed, &index, &s.syncer.store, 10).unwrap();
        assert!(hits.iter().all(|hit| hit.id != id), "{typed}");
    }
}

#[test]
fn more_changes_to_a_new_one() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    let create = s.create_edit(id).id;
    s.add(id, set("priority", Value::Null, high()));
    s.add(id, go("1", "2"));
    s.add(id, assign(None, Some("kim")));
    s.add(id, say("Hello"));
    let shown = s.new_shown(id);
    assert_eq!(shown.fields["priority"]["id"], "2");
    assert_eq!(shown.fields["status"]["id"], "2");
    assert_eq!(shown.fields["assignee"]["accountId"], "kim");
    assert_eq!(texts(&shown.fields), ["Hello"]);
    for edit in &s.edits()[1..] {
        assert_eq!(edit.after, [create]);
    }
    s.add(id, go("2", "1"));
    s.add(id, set("priority", high(), Value::Null));
    assert_eq!(s.edits().len(), 3);
    assert_eq!(s.new_shown(id).fields["status"]["id"], "1");
}

#[test]
fn changes_while_it_is_sent() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    let create = s.create_edit(id).id;
    s.syncer.store.claim_edit(create).unwrap().unwrap();
    s.add(id, go("1", "3"));
    s.add(id, set("priority", Value::Null, high()));
    s.add(id, say("Hello"));
    let result = s.syncer.store.change_new(id, new_one("Other"));
    assert!(matches!(result, Err(EditError::BeingSent)));
    let edit = s.create_edit(id);
    let reason = "No".to_string();
    let keys = s
        .syncer
        .store
        .stop_edit(&edit, EditState::Refused { reason });
    assert_eq!(keys.unwrap(), Vec::<String>::new());
    let new = s.new_item(id);
    assert_eq!((&*new.status.id, new.chosen), ("3", true));
    assert_eq!(new.fields["priority"], high());
    s.syncer.store.change_new(id, new).unwrap();
    assert_eq!(s.states(), ["Refused", "Waiting"]);
    assert_eq!(texts(&s.new_shown(id).fields), ["Hello"]);
    assert_eq!(s.new_shown(id).fields["status"]["id"], "3");
}

#[test]
fn change_new_before_it_goes() {
    let mut s = setup();
    let id = s.create(new_one("First"));
    s.syncer.store.change_new(id, new_one("Second")).unwrap();
    assert_eq!(s.new_shown(id).fields["summary"], "Second");
    assert_eq!(s.edits()[0].summary, "Second");
    s.send().unwrap();
    assert_eq!(s.made()["fields"]["summary"], "Second");
    let result = s.syncer.store.change_new(id, new_one("Third"));
    assert!(matches!(result, Err(EditError::Gone)));
    assert!(s.syncer.store.new_item(id).unwrap().is_none());
}

#[test]
fn discard_new() {
    let mut s = setup();
    let epic = s.create(new_one("Epic"));
    let story = s.create(below("Story", epic));
    let task = s.create(below("Task", story));
    s.add(task, say("Hello"));
    s.add(1, set("parent", item_value(3), item_value(epic)));
    s.add(1, go("1", "2"));
    s.add(2, rank(Place::After(story), "0|z"));
    let other = s.create(new_one("Other"));
    let store = &mut s.syncer.store;
    let draft = Draft::Markdown("x".into());
    store.set_draft(task, "comment", Some(&draft)).unwrap();
    // Something that waits for the epic without naming it.
    let steps = vec![step(3, say("After"), &[])];
    store.add_chain(steps, Utc::now()).unwrap();
    let (epic_edit, comment) = (s.create_edit(epic).id, s.edits().last().unwrap().id);
    let sql = "INSERT INTO edit_after VALUES (?1, ?2)";
    let db = &s.syncer.store.db;
    db.execute(sql, [comment, epic_edit]).unwrap();

    let behind = s.syncer.store.behind(epic).unwrap();
    assert_eq!(behind.len(), 6);
    s.discard(epic);
    let left: Vec<u64> = s.edits().iter().map(|edit| edit.item).collect();
    assert_eq!(left, [1, other, 3]);
    assert_eq!(s.states(), ["Waiting", "Waiting", "Refused"]);
    assert_eq!(s.reason(), "The change before this one didn't go through");
    let index = Index::load(&s.syncer.store).unwrap();
    for id in [epic, story, task] {
        assert!(index.item(id).is_none());
        assert!(!s.everything().contains(&id.to_string()));
    }
    assert!(s.shown(1).fields.get("parent").is_none());
    assert_eq!(s.shown(1).fields["status"]["id"], "2");
}

#[test]
fn another_parent() {
    let mut s = setup();
    let epic = s.create(new_one("Epic"));
    let story = s.create(below("Story", epic));
    s.add(1, set("parent", Value::Null, item_value(epic)));
    s.refuse_next("No");
    assert_eq!(s.states(), ["Refused", "Waiting", "Waiting"]);
    assert_eq!(s.create_edit(story).after, [s.create_edit(epic).id]);
    // Someone gives both another one.
    s.add(story, set("parent", item_value(epic), item_value(3)));
    s.add(1, set("parent", item_value(epic), item_value(3)));
    let behind = s.syncer.store.behind(epic).unwrap();
    assert_eq!(behind.len(), 1);
    assert_eq!(s.create_edit(story).after, Vec::<i64>::new());
    let choice = |s: &Setup| {
        let mut edits = s.edits().into_iter();
        edits.find(|it| it.item == story && !it.is_create())
    };

    // Discarding the epic, and then the choice, keeps the story.
    let edit = s.create_edit(epic).id;
    s.discard(epic);
    assert!(!s.edits().iter().any(|it| it.id == edit));
    assert!(!s.everything().contains(&epic.to_string()));
    assert_eq!(s.new_shown(story).fields["parent"]["id"], "3");
    let id = choice(&s).unwrap().id;
    assert!(s.syncer.store.discard_edit(id).unwrap());
    assert!(s.new_shown(story).fields.get("parent").is_none());
    s.send().unwrap();
    assert!(s.made()["fields"].get("parent").is_none());

    let mut s = setup();
    let epic = s.create(new_one("Epic"));
    let story = s.create(below("Story", epic));
    s.add(1, set("parent", Value::Null, item_value(epic)));
    s.refuse_next("No");
    s.add(story, set("parent", item_value(epic), item_value(3)));
    s.add(1, set("parent", item_value(epic), item_value(3)));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.made()["fields"]["parent"], json!({"id": "3"}));
    assert_eq!(s.fake.get_item(1)["fields"]["parent"], json!({"id": "3"}));
    s.no_temporary_id_was_sent();
}

#[test]
fn real_id_takes_over() {
    let mut s = setup();
    let mut epic = new_one("Epic");
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s", "localId": "l"},
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Shared"}]}]});
    let document = json!({"type": "doc", "version": 1, "content": [source]});
    epic.fields.insert("description".into(), document);
    let id = s.create(epic);
    let story = s.create(below("Story", id));
    let found = |s: &Setup| s.syncer.store.synced_block("s").unwrap().map(|it| it.0);
    assert_eq!(found(&s), Some(id));
    s.add(id, say("Hello"));
    s.add(1, rank(Place::After(id), "0|z"));
    s.add(2, rank(Place::Before(id), "0|y"));
    s.add(3, set("parent", Value::Null, item_value(id)));
    let store = &mut s.syncer.store;
    let draft = Draft::Document(json!({"type": "doc", "about": new_key(id)}));
    store.set_draft(id, "comment", Some(&draft)).unwrap();
    store.view(&Viewed::Item(id), Utc::now()).unwrap();
    let mut view = BoardView::default();
    view.collapsed_lanes.push(format!("epic:{id}"));
    store.set_board_view("7", &view).unwrap();
    // Of a later part, which keeps ids in settings of its own.
    let widths = json!({"open": id, "key": new_key(id)});
    for name in ["app.list", "app.timeline", "app.views.list"] {
        store
            .set_setting(&format!("{name}.{id}"), &widths.to_string())
            .unwrap();
    }
    let cover = Cover::Colour(CardColour::Teal);
    store.set_cover(id, Some(&cover)).unwrap();
    let moves = [Transition::of(&transition("12", "2", true)).unwrap()];
    store.save_transitions(id, "1", &moves).unwrap();
    let web = json!({"id": 5, "object": {"url": "https://example.com", "title": "A"}});
    store.save_web_links(id, &[web]).unwrap();
    store.save_history(id, &[], Utc::now()).unwrap();
    let shown = json!({"id": id.to_string(), "key": new_key(id), "fields": {"summary": "Epic"}});
    let link = Change::Link {
        kind: json!({"id": "1", "inward": "is blocked by", "outward": "blocks"}),
        outward: true,
        other: LinkEnd { id, shown },
    };
    s.add(2, link);
    let to = MoveTo {
        space: json!({"id": "1", "key": "AB"}),
        work_type: json!({"id": "11", "subtask": true}),
        parent: Some(id),
        statuses: Vec::new(),
        fields: Map::new(),
        task: None,
    };
    s.add(3, Change::Move(to));
    let subtasks = vec![(id, new_key(id))];
    s.add(1, Change::Delete { subtasks });
    assert!(s.everything().contains(&id.to_string()));
    s.changed();

    // Only the epic, or the rest would be gone too.
    s.syncer.send_at_most = Duration::ZERO;
    let _ = s.send();
    let events: Vec<_> = std::iter::from_fn(|| s.events.try_recv().ok()).collect();
    let real = s.made()["id"].as_str().unwrap().parse::<u64>().unwrap();
    let key = format!("AB-{real}");
    let created = SyncEvent::Created {
        was: id,
        id: real,
        key: key.clone(),
    };
    assert!(events.contains(&created));
    let everything = s.everything();
    let left: Vec<&str> = everything
        .lines()
        .filter(|line| line.contains(&id.to_string()))
        .collect();
    assert_eq!(left, Vec::<&str>::new());
    let told = events.iter().find_map(|event| match event {
        SyncEvent::WorkItemsChanged { keys } if keys.contains(&key) => Some(keys.clone()),
        _ => None,
    });
    let told: HashSet<String> = told.unwrap().into_iter().collect();
    for key in [new_key(id), new_key(story), "AB-1".into(), "AB-3".into()] {
        assert!(told.contains(&key), "{key}");
    }

    assert_eq!(found(&s), Some(real));
    let store = &s.syncer.store;
    let shown = store.work_item(&key).unwrap().unwrap();
    assert_eq!(texts(&shown.fields), ["Hello"]);
    assert_eq!(shown.fields["issuelinks"][0]["inwardIssue"]["key"], "AB-2");
    let other = &s.shown(2).fields["issuelinks"][0]["outwardIssue"];
    assert_eq!(other["key"], *key);
    assert_eq!(store.web_links(real).unwrap()[0].id, 5);
    assert_eq!(store.history(real).unwrap(), Some(vec![]));
    let draft = Draft::Document(json!({"type": "doc", "about": key}));
    assert_eq!(store.draft(real, "comment").unwrap(), Some(draft));
    assert_eq!(store.viewed().unwrap()[0].0, Viewed::Item(real));
    let view = store.board_view("7").unwrap();
    assert!(view.collapsed_lanes.contains(&format!("epic:{real}")));
    for name in ["app.list", "app.timeline", "app.views.list"] {
        let widths = json!({"open": real, "key": key}).to_string();
        let setting = store.setting(&format!("{name}.{real}")).unwrap();
        assert_eq!(setting, Some(widths));
    }
    assert_eq!(s.new_shown(story).fields["parent"]["id"], real.to_string());
    assert_eq!(s.new_shown(story).fields["parent"]["key"], *key);
    assert_eq!(s.shown(3).fields["parent"]["id"], real.to_string());
    let index = Index::load(store).unwrap();
    assert_eq!(index.children(real), [3, story]);
    assert_eq!(index.cover(real), Some(&cover));
    let places: Vec<_> = s
        .edits()
        .into_iter()
        .filter_map(|edit| match edit.change {
            Change::Rank { place, .. } => Some(place),
            _ => None,
        })
        .collect();
    assert_eq!(places, [Place::After(real), Place::Before(real)]);
    let edits = s.edits();
    let subtasks = vec![(real, key)];
    assert!(edits.iter().any(|it| it.change
        == Change::Delete {
            subtasks: subtasks.clone()
        }));
    let is_below = |it: &Edit| matches!(&it.change, Change::Move(to) if to.parent == Some(real));
    assert!(edits.iter().any(is_below));
}

#[test]
fn chain_is_all_or_none() {
    let mut s = setup();
    let id = new_id();
    // Without the field of the request type, it counts as a request.
    let project = json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"});
    s.fake.set_field(1, "project", project);
    let item = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&item).unwrap();
    let steps = |last: Step| {
        vec![
            step(1, go("1", "2"), &[]),
            step(id, Change::Create(new_one("New")), &[]),
            last,
        ]
    };
    let store = &mut s.syncer.store;
    let result = store.add_chain(steps(step(1, say("Hello"), &[0])), Utc::now());
    assert!(matches!(result, Err(EditError::ServiceSpace)));
    let result = store.add_chain(steps(step(99, go("1", "2"), &[0])), Utc::now());
    assert!(matches!(result, Err(EditError::Gone)));
    let result = store.add_chain(steps(step(2, go("1", "2"), &[2])), Utc::now());
    assert!(matches!(result, Err(EditError::Store(_))));
    // A new one that isn't there.
    let gone = set("parent", Value::Null, item_value(new_id()));
    let result = store.add_chain(steps(step(2, gone, &[])), Utc::now());
    assert!(matches!(result, Err(EditError::Gone)));
    assert_eq!((s.edits(), s.status()), (vec![], "1".into()));
    assert!(s.syncer.store.work_item(&new_key(id)).unwrap().is_none());
}

#[test]
fn chain_of_two_new_ones() {
    let mut s = setup();
    let (story, task) = (new_id(), new_id());
    let steps = vec![
        step(story, Change::Create(new_one("Story")), &[]),
        step(task, Change::Create(below("Task", story)), &[]),
        step(task, say("Hello"), &[1]),
    ];
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    let edits = s.edits();
    assert_eq!(edits[1].after, [edits[0].id]);
    assert_eq!(edits[2].after, [edits[1].id]);
    let index = Index::load(&s.syncer.store).unwrap();
    assert_eq!(index.children(story), [task]);
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let made = s.fake.made();
    assert_eq!(
        made[1]["fields"]["parent"],
        json!({"id": made[0]["id"].clone()})
    );
    assert_eq!(texts(&made[1]["fields"]), ["Hello"]);
    s.no_temporary_id_was_sent();
}

#[test]
#[ignore = "measures time, so it needs a release build"]
fn thousand_in_one_chain() {
    let mut s = setup();
    let items: Vec<WorkItem> = (1..=1000)
        .map(|id| {
            let mut raw = item_in("AB", id, TimeDelta::days(1));
            raw["fields"]["status"] = status("1").json;
            s.syncer.client.complete(raw).unwrap()
        })
        .collect();
    s.syncer.store.save_work_items(&items).unwrap();
    let steps = (1..=1000).map(|id| step(id, go("1", "2"), &[])).collect();
    let start = Instant::now();
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    let took = start.elapsed();
    assert_eq!(s.edits().len(), 1000);
    assert!(took < Duration::from_millis(200), "{took:?}");
}

// Sending.

#[test]
fn makes_it() {
    let mut s = setup();
    let mut new = below("New", 3);
    new.fields.insert("priority".into(), high());
    new.fields.insert("labels".into(), json!(["one"]));
    let hours = json!(3 * 3600);
    new.fields.insert("timeoriginalestimate".into(), hours);
    let id = s.create(new);
    let marker = s.edits()[0].marker.clone();
    s.send().unwrap();
    let body = json!({
        "fields": {
            "project": {"id": "1"}, "issuetype": {"id": "10"}, "summary": "New",
            "priority": {"id": "2"}, "labels": ["one"], "parent": {"id": "3"},
            "timetracking": {"originalEstimate": "180m"},
        },
        "properties": [{"key": "jirst.edit", "value": {"id": marker}}],
    });
    assert_eq!(s.fake.writes(), [(CREATE.to_string(), body)]);
    let key = s.made()["key"].as_str().unwrap().to_string();
    let ours = s.syncer.store.work_item(&key).unwrap().unwrap();
    assert_eq!(ours.fields["summary"], "New");
    assert!(!s.everything().contains(&id.to_string()));
    s.no_temporary_id_was_sent();
}

#[test]
fn created_once() {
    for trouble in [Trouble::LoseAfter, Trouble::DoAndAnswer(504)] {
        for restart in [false, true] {
            let mut s = setup();
            s.create(new_one("New"));
            s.fake.trouble(trouble);
            let _ = s.send();
            assert_eq!(
                (s.states(), s.edits()[0].may_have_arrived),
                (vec!["Waiting"], true)
            );
            if restart {
                s.restart();
            }
            s.send_after(10).unwrap();
            assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
            let key = s.made()["key"].as_str().unwrap().to_string();
            assert!(s.syncer.store.work_item(&key).unwrap().is_some());
        }
    }
    // Jira answered, and the connection was lost before its version came.
    let mut s = setup();
    s.create(new_one("New"));
    s.fake.search_is_behind(true);
    s.fake
        .before_write(|fake| fake.break_path(Some(("bulkfetch", 503))));
    let _ = s.send();
    s.fake.break_path(None);
    s.restart();
    s.send_after(1000).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));

    // Whatever Jira says about that version, it never makes a second one.
    let mut s = setup();
    s.create(new_one("New"));
    s.fake
        .before_write(|fake| fake.break_path(Some(("bulkfetch", 400))));
    s.send().unwrap();
    assert_eq!(s.states(), ["Waiting"]);
    s.fake.break_path(None);
    s.send_after(1000).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
}

#[test]
fn changed_after_a_lost_answer() {
    for sync_first in [false, true] {
        let mut s = setup();
        let mut new = new_one("New");
        new.fields.insert("priority".into(), high());
        let id = s.create(new);
        s.fake.trouble(Trouble::LoseAfter);
        let _ = s.send();
        s.add(id, set("priority", high(), low()));
        s.add(id, labels(&["one"], &[]));
        let bug = json!({"id": "11", "name": "Bug"});
        let story = json!({"id": "10", "name": "Story"});
        s.add(id, set("issuetype", story, bug));
        let result = s.syncer.store.change_new(id, new_one("Other"));
        assert!(matches!(result, Err(EditError::BeingSent)));
        s.restart();
        if sync_first {
            // Before that, the edits go. So sync saves it here.
            let real = s.made()["id"].as_str().unwrap().parse().unwrap();
            let items = s.syncer.client.work_items(&[real]).unwrap();
            s.syncer.save(items).unwrap();
            let index = Index::load(&s.syncer.store).unwrap();
            assert_eq!(index.iter().count(), 4);
            assert_eq!(s.edits().len(), 3);
        }
        s.send_after(10).unwrap();
        assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
        let made = s.made();
        assert_eq!(made["fields"]["priority"]["id"], "4");
        assert_eq!(made["fields"]["labels"], json!(["one"]));
        assert_eq!(made["fields"]["issuetype"]["id"], "11");
    }
}

#[test]
fn created_but_not_found_yet() {
    let mut s = setup();
    s.create(new_one("New"));
    s.fake.search_is_behind(true);
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.send_after(60).unwrap();
    assert_eq!((s.states(), s.bodies(CREATE).len()), (vec!["Waiting"], 1));
    // Sync brings it in first.
    s.fake.search_is_behind(false);
    s.syncer.compare_ids().unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
    let count = |s: &Setup| Index::load(&s.syncer.store).unwrap().iter().count();
    assert_eq!(count(&s), 4);
    s.syncer.round().unwrap();
    assert_eq!(count(&s), 4);
    // Search doesn't have it at once, and it stays here.
    s.fake.search_is_behind(true);
    s.syncer.compare_ids().unwrap();
    assert_eq!(count(&s), 4);
    let later = Utc::now() + TimeDelta::minutes(6);
    assert_eq!(s.syncer.store.just_made(later).unwrap(), HashSet::new());

    // It didn't arrive.
    let mut s = setup();
    s.create(new_one("New"));
    s.fake.trouble(Trouble::LoseBefore);
    let _ = s.send();
    s.send_after(60).unwrap();
    assert_eq!((s.states(), s.bodies(CREATE).len()), (vec!["Waiting"], 1));
    s.send_after(130).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 2));
    s.made();

    // With a dead token, nothing is there.
    let mut s = setup();
    s.create(new_one("New"));
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.fake.answer_as_anonymous(true);
    assert!(is_sign_in(s.send_after(200)));
    s.fake.answer_as_anonymous(false);
    s.send_after(400).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
}

#[test]
fn chosen_status() {
    for lost in [false, true] {
        let mut s = setup();
        s.create(chosen("New", "3"));
        s.restart();
        if lost {
            s.fake.trouble(Trouble::LoseAfter);
            let _ = s.send();
            s.restart();
        }
        s.send_after(10).unwrap();
        assert_eq!(s.edits(), []);
        assert_eq!(s.made()["fields"]["status"]["id"], "3");
        assert_eq!(s.bodies(CREATE).len(), 1);
    }
    // Between creating and moving.
    let mut s = setup();
    s.create(chosen("New", "3"));
    s.syncer.send_at_most = Duration::ZERO;
    s.send().unwrap();
    s.restart();
    let key = s.made()["key"].as_str().unwrap().to_string();
    let shown = |s: &Setup| {
        let item = s.syncer.store.work_item(&key).unwrap().unwrap();
        item.fields["status"]["id"].as_str().unwrap().to_string()
    };
    assert_eq!((s.states(), shown(&s)), (vec!["Waiting"], "3".into()));
    s.fake
        .set_transitions("1", vec![transition("13", "3", true)]);
    s.send().unwrap();
    assert_eq!((s.states(), shown(&s)), (vec!["NeedsForm"], "3".into()));

    let mut s = setup();
    s.fake.set_transitions("1", vec![]);
    s.create(chosen("New", "3"));
    s.send().unwrap();
    assert_eq!(s.reason(), "Jira doesn't allow this move any more");
    let key = s.made()["key"].as_str().unwrap().to_string();
    let item = s.syncer.store.work_item(&key).unwrap().unwrap();
    assert_eq!(item.fields["status"]["id"], "1");
}

#[test]
fn guessed_status() {
    let mut s = setup();
    s.fake.set_defaults(json!({"status": status("2").json}));
    let id = s.create(new_one("New"));
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.add(id, go("1", "3"));
    s.send_after(10).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
    assert_eq!(s.made()["fields"]["status"]["id"], "3");

    let mut s = setup();
    s.fake.set_defaults(json!({"status": status("2").json}));
    s.create(new_one("New"));
    s.send().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 1));
    let key = s.made()["key"].as_str().unwrap().to_string();
    let item = s.syncer.store.work_item(&key).unwrap().unwrap();
    assert_eq!(item.fields["status"]["id"], "2");
}

#[test]
fn chosen_and_then_moved() {
    for (to, moves) in [("4", 1), ("1", 0)] {
        let mut s = setup();
        let id = s.create(chosen("New", "3"));
        s.fake.trouble(Trouble::LoseAfter);
        let _ = s.send();
        s.add(id, go("3", to));
        s.restart();
        s.send_after(10).unwrap();
        assert_eq!((s.edits(), s.writes().len()), (vec![], 1 + moves));
        assert_eq!(s.made()["fields"]["status"]["id"], *to);
    }
}

#[test]
fn taken_along_when_it_goes() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    s.add(id, set("priority", Value::Null, high()));
    s.add(id, labels(&["one"], &[]));
    s.add(id, go("1", "2"));
    s.add(id, set("customfield_9", Value::Null, json!("Not on it")));
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let writes = s.writes();
    let real = s.made()["id"].as_str().unwrap().to_string();
    let path = format!("/rest/api/3/issue/{real}");
    let expected = [
        CREATE.to_string(),
        format!("PUT {path}"),
        format!("POST {path}/transitions"),
    ];
    assert_eq!(writes, expected);
    let sent = s.bodies(CREATE)[0]["fields"].clone();
    assert_eq!(sent["priority"], json!({"id": "2"}));
    assert_eq!(sent["labels"], json!(["one"]));
    assert!(sent.get("customfield_9").is_none());
    assert_eq!(s.made()["fields"]["customfield_9"], "Not on it");
    assert_eq!(s.made()["fields"]["status"]["id"], "2");

    // Bugs have no labels.
    let mut s = setup();
    let mut new = new_one("New");
    new.fields.insert("labels".into(), json!(["one", "two"]));
    let id = s.create(new);
    s.add(id, labels(&["three"], &["one"]));
    let story = json!({"id": "10", "name": "Story"});
    let bug = json!({"id": "11", "name": "Bug"});
    s.add(id, set("issuetype", story, bug));
    assert_eq!(s.new_item(id).work_type["id"], "11");
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let sent = s.bodies(CREATE)[0]["fields"].clone();
    assert_eq!(sent["issuetype"], json!({"id": "11"}));
    assert!(sent.get("labels").is_none());
    assert_eq!(s.made()["fields"]["labels"], json!(["two", "three"]));
}

#[test]
fn last_choice_wins() {
    let failures: [fn(&mut Setup); 3] = [
        |s| {
            // Not a connection at all.
            s.fake.trouble(Trouble::Refuse(409, "Busy"));
            let _ = s.send();
        },
        |s| {
            s.fake.trouble(Trouble::Refuse(429, "Slow down"));
            let _ = s.send();
        },
        |s| {
            s.fake.trouble(Trouble::LoseBefore);
            let _ = s.send();
        },
    ];
    for fail in failures {
        let mut s = setup();
        let id = s.create(new_one("New"));
        s.add(id, set("priority", Value::Null, high()));
        fail(&mut s);
        s.add(id, set("priority", high(), low()));
        s.add(id, go("1", "2"));
        s.add(id, go("2", "3"));
        s.send_after(1000).unwrap();
        assert_eq!(s.edits(), []);
        let made = s.made();
        assert_eq!(made["fields"]["priority"]["id"], "4");
        assert_eq!(made["fields"]["status"]["id"], "3");
        let last = s.bodies(CREATE).pop().unwrap();
        assert_eq!(last["fields"]["priority"], json!({"id": "4"}));
        // One request for the work item and one for the status.
        assert_eq!(s.writes().len(), 3);
    }
}

#[test]
fn comment_behind_a_change() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    let store = &mut s.syncer.store;
    let comment = Some(say("Because"));
    store
        .add_move(id, go("1", "2"), comment, Utc::now())
        .unwrap();
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(texts(&s.made()["fields"]), ["Because"]);
    assert_eq!(s.made()["fields"]["status"]["id"], "2");
}

#[test]
fn defaults_from_jira() {
    let medium = json!({"id": "3", "name": "Medium"});
    let sam = json!({"accountId": "sam", "displayName": "Sam"});
    for (to, writes) in [(high(), 3), (medium.clone(), 2)] {
        let mut s = setup();
        let defaults =
            json!({"status": status("1").json, "priority": medium.clone(), "assignee": sam});
        s.fake.set_defaults(defaults);
        let id = s.create(new_one("New"));
        s.fake.trouble(Trouble::LoseAfter);
        let _ = s.send();
        s.add(id, set("priority", Value::Null, to.clone()));
        s.add(id, assign(None, Some("kim")));
        s.send_after(10).unwrap();
        assert_eq!((s.edits(), s.writes().len()), (vec![], writes));
        let made = s.made();
        assert_eq!(made["fields"]["priority"]["id"], to["id"]);
        assert_eq!(made["fields"]["assignee"]["accountId"], "kim");
    }
}

#[test]
fn repaired_in_the_panel() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    s.refuse_next("Priority is required.");
    assert_eq!(s.reason(), "Priority is required.");
    s.add(id, set("priority", Value::Null, high()));
    s.send().unwrap();
    assert_eq!(s.bodies(CREATE).len(), 1);
    s.try_again(id);
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(s.made()["fields"]["priority"], json!({"id": "2"}));
}

#[test]
fn create_refused() {
    let mut s = setup();
    let mut new = new_one("New");
    new.fields.insert("labels".into(), json!(["one"]));
    let id = s.create(new.clone());
    s.add(id, say("Hello"));
    s.add(1, rank(Place::After(id), "0|z"));
    s.add(1, rank(Place::After(3), "0|zz"));
    s.add(2, rank(Place::After(3), "0|y"));
    s.refuse_next("No");
    // It still shows, with the comment.
    assert_eq!(texts(&s.new_shown(id).fields), ["Hello"]);
    assert!(s.new_item(id) == new);
    assert_eq!(s.states(), ["Refused", "Waiting", "Waiting", "Waiting"]);
    let places = s.bodies("PUT /rest/agile/1.0/issue/rank");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0]["issues"], json!(["2"]));
    new.fields.insert("summary".into(), json!("Better"));
    s.syncer.store.change_new(id, new).unwrap();
    s.try_again(id);
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let made = s.made();
    assert_eq!(made["fields"]["summary"], "Better");
    assert_eq!(texts(&made["fields"]), ["Hello"]);
    let places = s.bodies("PUT /rest/agile/1.0/issue/rank");
    assert_eq!(places[1]["rankAfterIssue"], made["id"]);
    // 2 went after 3 later than 1 did, so it stays between them.
    assert_eq!(places[2]["rankAfterIssue"], "2");
    s.no_temporary_id_was_sent();
}

#[test]
fn behind_a_refusal() {
    let mut s = setup();
    let steps = vec![
        step(1, set("priority", Value::Null, high()), &[]),
        step(2, set("priority", Value::Null, high()), &[0]),
        step(3, say("Last"), &[1]),
    ];
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    s.changed();
    s.refuse_next("No");
    assert_eq!(s.states(), ["Refused", "Refused", "Refused"]);
    let reason = "The change before this one didn't go through";
    assert!(
        s.edits()[1..]
            .iter()
            .all(|it| it.state == refused_with(reason))
    );
    let told = s.changed();
    assert!(told.contains("AB-2") && told.contains("AB-3"));
    assert!(s.shown(2).fields.get("priority").is_none());
    let id = s.edits()[0].id;
    s.syncer.store.retry_edit(id, None).unwrap();
    assert_eq!(s.states(), ["Waiting", "Waiting", "Waiting"]);
    assert_eq!(s.shown(2).fields["priority"], high());
    s.send().unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 4));
}

#[test]
fn late_one_keeps_its_place() {
    // As after a split: the last one goes below 1 first, and the others in between.
    let mut s = setup();
    let new = [new_id(), new_id(), new_id()];
    let mut steps: Vec<Step> = new
        .iter()
        .map(|id| step(*id, Change::Create(new_one("Part")), &[]))
        .collect();
    let ranks = (0..3).rev();
    steps.extend(ranks.map(|at| step(new[at], rank(Place::After(1), "0|z"), &[at])));
    let store = &mut s.syncer.store;
    store.add_chain(steps, Utc::now()).unwrap();
    let ids: Vec<i64> = store.edits().unwrap().iter().map(|it| it.id).collect();
    let place = |store: &Store, at: usize| match store.edits().unwrap()[at].change {
        Change::Rank { place, .. } => place,
        _ => unreachable!(),
    };
    // Jira refuses the second one at first, so its place comes after that of the first.
    store.edits_arrived(&[ids[3]]).unwrap();
    store.edits_arrived(&[ids[5]]).unwrap();
    assert_eq!(place(store, 4), Place::After(new[0]));
    assert_eq!(place(store, 3), Place::After(1));
}

#[test]
fn chain_goes_in_order() {
    let mut s = setup();
    let steps = vec![
        step(1, set("priority", Value::Null, high()), &[]),
        step(1, assign(None, Some("kim")), &[0]),
        step(2, say("Third"), &[0, 1]),
        step(3, say("By itself"), &[]),
    ];
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    s.fake.break_path(Some(("/issue/1", 500)));
    s.send().unwrap();
    assert_eq!(s.states(), ["Waiting", "Waiting", "Waiting"]);
    assert_eq!(s.writes(), ["POST /rest/api/3/issue/3/comment"]);
    s.fake.break_path(None);
    s.send_after(10).unwrap();
    assert_eq!(s.edits(), []);
    let writes = s.writes();
    let expected = [
        "PUT /rest/api/3/issue/1",
        "PUT /rest/api/3/issue/1/assignee",
        "POST /rest/api/3/issue/2/comment",
    ];
    assert_eq!(writes[1..], expected);
}

#[test]
fn comment_for_an_edit_that_is_there() {
    let mut s = setup();
    s.add(1, go("1", "2"));
    let id = s.edits()[0].id;
    let store = &mut s.syncer.store;
    store.add_after(id, say("Because"), Utc::now()).unwrap();
    assert_eq!(s.edits()[1].after, [id]);
    s.send().unwrap();
    assert_eq!((s.edits(), s.comments_in_jira().len()), (vec![], 2));
    let result = s.syncer.store.add_after(id, say("Late"), Utc::now());
    assert!(matches!(result, Err(EditError::Gone)));
}

#[test]
fn new_parent() {
    for in_dialog in [false, true] {
        let mut s = setup();
        let story = s.create(new_one("Story"));
        let epic = s.create(new_one("Epic"));
        if in_dialog {
            let store = &mut s.syncer.store;
            store.change_new(story, below("Story", epic)).unwrap();
        } else {
            s.add(story, set("parent", Value::Null, item_value(epic)));
        }
        assert_eq!(s.create_edit(story).after, [s.create_edit(epic).id]);
        s.send().unwrap();
        assert_eq!(s.edits(), []);
        let made = s.fake.made();
        assert_eq!(made[0]["fields"]["summary"], "Epic");
        let parent = json!({"id": made[0]["id"].clone()});
        assert_eq!(made[1]["fields"]["parent"], parent);
        assert_eq!(s.writes().len(), 2);
        s.no_temporary_id_was_sent();
    }
}

#[test]
fn words_of_a_new_one() {
    assert_eq!(Change::Create(new_one("Secret")).words(), "New Story");
    let new = new_one("Secret");
    assert!(!format!("{new:?} {:?}", Change::Create(new.clone())).contains("Secret"));
}

#[test]
fn refused_search_never_makes_a_second_one() {
    for path in ["search/jql", "bulkfetch"] {
        let mut s = setup();
        s.create(new_one("New"));
        s.fake.trouble(Trouble::LoseAfter);
        let _ = s.send();
        s.fake.break_path(Some((path, 400)));
        s.send_after(200).unwrap();
        assert_eq!(
            (s.states(), s.edits()[0].may_have_arrived),
            (vec!["Waiting"], true)
        );
        let edit = &s.edits()[0];
        let at = edit.last_try.unwrap() + TimeDelta::seconds(200);
        assert!(edit.next_try.unwrap() > at, "asks {path} without a pause");
        s.fake.break_path(None);
        s.send_after(1000).unwrap();
        assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
    }
}

#[test]
fn made_but_not_given_yet() {
    let mut s = setup();
    s.create(chosen("New", "3"));
    let nothing = json!({"issues": []});
    s.fake
        .set_answer("/rest/api/3/issue/bulkfetch", 200, nothing);
    s.send().unwrap();
    assert_eq!(s.states(), ["Waiting"]);
    s.fake.clear_answer("/rest/api/3/issue/bulkfetch");
    s.send_after(60).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
    assert_eq!(s.made()["fields"]["status"]["id"], "3");
}

#[test]
fn made_and_never_visible() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    let nothing = json!({"issues": []});
    s.fake
        .set_answer("/rest/api/3/issue/bulkfetch", 200, nothing);
    s.send().unwrap();
    s.send_after(200).unwrap();
    assert_eq!((s.edits(), s.bodies(CREATE).len()), (vec![], 1));
    assert!(s.syncer.store.work_item(&new_key(id)).unwrap().is_none());
}

#[test]
fn choice_of_a_parent_that_waits() {
    let mut s = setup();
    let epic = s.create(new_one("Epic"));
    let story = s.create(below("Story", epic));
    s.refuse_next("No");
    let steps = vec![
        step(story, go("1", "2"), &[]),
        step(story, set("parent", item_value(epic), item_value(3)), &[0]),
    ];
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused"]);
    assert_eq!(s.made()["fields"]["parent"], json!({"id": "3"}));
    s.no_temporary_id_was_sent();
}

#[test]
fn never_wait_for_each_other() {
    let mut s = setup();
    let a = s.create(new_one("A"));
    let b = s.create(below("B", a));
    let before = s.edits();
    let store = &mut s.syncer.store;
    let change = set("parent", Value::Null, item_value(b));
    let result = store.add_edit(a, change, Utc::now());
    assert!(matches!(result, Err(EditError::Circle)));
    let result = store.change_new(a, below("A", b));
    assert!(matches!(result, Err(EditError::Circle)));
    assert_eq!(s.edits(), before);

    // Taking back what kept them apart.
    s.add(b, set("parent", item_value(a), item_value(3)));
    let choice = s.edits().last().unwrap().id;
    s.add(a, set("parent", Value::Null, item_value(b)));
    let result = s.syncer.store.discard_edit(choice);
    assert!(matches!(result, Err(EditError::Circle)));
    s.send().unwrap();
    assert_eq!((s.edits(), s.fake.made().len()), (vec![], 2));
}

#[test]
fn never_wait_for_each_other_after_a_refusal() {
    for is_refused_by_jira in [false, true] {
        let mut s = setup();
        let a = s.create(new_one("A"));
        let b = s.create(below("B", a));
        let steps = vec![
            step(1, go("1", "2"), &[]),
            step(b, set("parent", item_value(a), item_value(3)), &[0]),
        ];
        s.syncer.store.add_chain(steps, Utc::now()).unwrap();
        s.add(a, set("parent", Value::Null, item_value(b)));
        let edits = s.edits();
        let first = edits.iter().find(|edit| edit.item == 1).unwrap();
        let store = &mut s.syncer.store;
        if is_refused_by_jira {
            let reason = "No".into();
            store
                .stop_edit(first, EditState::Refused { reason })
                .unwrap();
        } else {
            assert!(store.discard_edit(first.id).unwrap());
        }

        // Neither choice can happen, and both go again only when that makes no circle.
        let choice = |s: &Setup, item| {
            let mut edits = s.edits().into_iter();
            edits.rfind(|edit| edit.item == item).unwrap()
        };
        assert!(choice(&s, a).is_refused() && choice(&s, b).is_refused());
        let id = choice(&s, a).id;
        let result = s.syncer.store.retry_edit(id, None);
        assert!(matches!(result, Err(EditError::Circle)));
        s.send().unwrap();
        assert_eq!(s.fake.made().len(), 2);
    }
}

#[test]
fn own_refusal_stays() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    s.refuse_next("No");
    let store = &mut s.syncer.store;
    let comment = Some(say("For the first move"));
    store
        .add_move(id, go("1", "2"), comment, Utc::now())
        .unwrap();
    s.add(id, go("1", "3"));
    assert_eq!(s.states().last(), Some(&"Refused"));
    s.try_again(id);
    assert_eq!(s.states().last(), Some(&"Refused"));
    s.send().unwrap();
    assert_eq!(texts(&s.made()["fields"]), Vec::<String>::new());
}

#[test]
fn place_next_to_one_that_waits() {
    let mut s = setup();
    let id = s.create(new_one("New"));
    s.refuse_next("No");
    s.add(1, rank(Place::After(id), "0|z"));
    s.add(2, rank(Place::After(1), "0|zz"));
    s.add(3, rank(Place::After(2), "0|zzz"));
    s.send().unwrap();
    s.try_again(id);
    s.send().unwrap();
    assert_eq!(s.edits(), []);
    let places = s.bodies("PUT /rest/agile/1.0/issue/rank");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0]["issues"], json!(["1", "2", "3"]));
}

#[test]
fn told_to_wait_and_changed_again() {
    let mut s = setup();
    let id = new_id();
    let steps = vec![
        step(id, Change::Create(new_one("New")), &[]),
        step(1, set("priority", Value::Null, high()), &[0]),
    ];
    s.syncer.store.add_chain(steps, Utc::now()).unwrap();
    s.add(1, set("priority", high(), low()));
    assert_eq!(s.edits()[1].after, [s.create_edit(id).id]);
}
