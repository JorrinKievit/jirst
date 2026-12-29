use async_channel::Receiver;
use chrono::{TimeDelta, Utc};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    adf,
    agents::{FIELD_TYPE, State, read},
    edits::{Change, Person, StatusRef},
    fake_jira::{ACCOUNT_ID, FakeJira, SESSIONS, item, item_in},
    model::{Account, RefKind},
    store::{DbKey, Store},
    sync::{SyncEvent, choose_spaces},
};

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: Receiver<SyncEvent>,
    _dir: TempDir,
}

fn field() -> Value {
    json!({"id": SESSIONS, "name": "Agentsessies", "clauseNames": ["AgentSessions", "cf[10300]"],
        "schema": {"type": "array", "custom": format!("com.atlassian:{FIELD_TYPE}")}})
}

fn syncer(fake: &FakeJira, store: Store) -> (Syncer, Receiver<SyncEvent>) {
    let (sender, events) = async_channel::unbounded();
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    };
    (Syncer::new(fake.client(), store, account, sender), events)
}

/// Work items 1 to 3 of a month ago, before the first round.
fn new_setup(fields: Vec<Value>) -> Setup {
    let fake = FakeJira::start();
    fake.set_items((1..=3).map(|id| item(id, TimeDelta::days(30))).collect());
    let space = |id: &str, key: &str| json!({"id": id, "key": key, "name": key});
    fake.set_references(RefKind::Space, vec![space("1", "AB"), space("2", "CD")]);
    fake.set_references(RefKind::Field, fields);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("copy.db"), &DbKey::random().unwrap()).unwrap();
    let (syncer, events) = syncer(&fake, store);
    Setup {
        fake,
        syncer,
        events,
        _dir: dir,
    }
}

/// The same after two rounds, so nothing else is due.
fn setup() -> Setup {
    let mut s = new_setup(vec![field()]);
    s.settle();
    s
}

/// What Robin does, as Jira gives it. It changed this long ago.
fn session(category: &str, ago: TimeDelta) -> Value {
    let at = (Utc::now() - ago).to_rfc3339();
    json!([{
        "sessionId": format!("s{}", ago.num_minutes()), "state": category,
        "stateCategory": category, "authorAccountId": ACCOUNT_ID, "agentAccountId": "robin",
        "invocationType": "ISSUE_ASSIGNMENT", "startTime": at, "lastStateChangeAt": at,
    }])
}

fn working() -> Value {
    session("WORKING", TimeDelta::zero())
}

fn robin() -> Person {
    Person {
        id: "robin".into(),
        name: "Robin".into(),
        email: None,
    }
}

impl Setup {
    fn settle(&mut self) {
        self.syncer.round().unwrap();
        self.syncer.round().unwrap();
        self.fake.forget_requests();
        self.changed();
    }

    fn changed(&self) -> Vec<String> {
        let events = std::iter::from_fn(|| self.events.try_recv().ok());
        let changed = events.filter_map(|event| match event {
            SyncEvent::WorkItemsChanged { keys } => Some(keys),
            _ => None,
        });
        changed.flatten().collect()
    }

    /// The searches since the last time.
    fn searches(&self) -> Vec<String> {
        let all = self.fake.requests();
        self.fake.forget_requests();
        let mut all: Vec<_> = all;
        all.retain(|line| line.contains("/search/jql"));
        all
    }

    fn state(&self, id: u64) -> Option<State> {
        let item = self.syncer.store.work_item_in_jira(id).unwrap().unwrap();
        Some(read(&item.fields[SESSIONS])?.first()?.state)
    }

    fn edit(&mut self, change: Change) {
        let store = &mut self.syncer.store;
        store.add_edit(1, change, Utc::now()).unwrap();
        self.syncer.send_edits(Utc::now()).unwrap();
    }

    fn is_fast(&self) -> bool {
        let due = self.syncer.sessions_due();
        assert!(due.is_none_or(|due| due <= FAST));
        due.is_some()
    }
}

#[test]
fn a_session_that_changes_is_noticed() {
    let mut s = setup();
    s.syncer.round().unwrap();
    let quiet = s.searches();
    assert!(quiet[0].contains("AgentSessions[lastStateChangeAt]"));
    s.fake.set_sessions(2, working());
    s.syncer.round().unwrap();
    assert_eq!(s.changed(), ["AB-2"]);
    assert_eq!(s.state(2), Some(State::Working));
    assert_eq!(s.searches().len(), quiet.len());
}

#[test]
fn site_without_the_field_asks_as_before() {
    let mut s = new_setup(vec![]);
    s.syncer.round().unwrap();
    s.syncer.round().unwrap();
    let requests = s.fake.requests();
    assert!(!requests.iter().any(|it| it.contains("AgentSessions")));
    let count = |s: &mut Setup| {
        s.settle();
        s.syncer.round().unwrap();
        s.fake.requests().len()
    };
    assert_eq!(count(&mut s), count(&mut setup()));
}

#[test]
fn refused_query_falls_back() {
    let mut s = setup();
    s.fake.put_item(item(3, TimeDelta::zero()));
    let before = crate::sync::changes_since(&s.syncer.store);
    s.fake.fail_next(400, &[]);
    s.syncer.round().unwrap();
    assert_eq!(s.changed(), ["AB-3"]);
    assert!(crate::sync::changes_since(&s.syncer.store) > before);
    let has_sessions = |s: &Setup| -> Vec<bool> {
        let searches = s.searches();
        searches
            .iter()
            .map(|it| it.contains("AgentSessions"))
            .collect()
    };
    assert_eq!(has_sessions(&s), [true, false]);
    s.syncer.round().unwrap();
    assert_eq!(has_sessions(&s), [false]);
    // What an agent did meanwhile is longer ago than the next query looks back.
    s.fake
        .set_sessions(1, session("FINISHED", TimeDelta::minutes(30)));
    s.syncer.refresh_references().unwrap();
    s.syncer.round().unwrap();
    assert!(has_sessions(&s).iter().all(|it| *it));
    assert_eq!(s.state(1), Some(State::Finished));
}

#[test]
fn fast_only_while_an_agent_works() {
    let mut s = setup();
    assert!(!s.is_fast());
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    assert!(s.is_fast());
    s.syncer.focused = false;
    assert!(!s.is_fast());
    s.syncer.focused = true;
    s.fake
        .set_sessions(1, session("NEEDS_INPUT", TimeDelta::zero()));
    s.syncer.fetch_sessions().unwrap();
    assert_eq!(s.state(1), Some(State::NeedsInput));
    assert!(!s.is_fast());
}

#[test]
fn session_that_hangs_doesnt_keep_it_fast() {
    for (hours, is_fast) in [(23, true), (25, false)] {
        let mut s = new_setup(vec![field()]);
        s.fake
            .set_sessions(1, session("WORKING", TimeDelta::hours(hours)));
        s.settle();
        assert_eq!(s.is_fast(), is_fast, "{hours}");
    }
}

#[test]
fn work_item_that_is_gone_doesnt_keep_it_fast() {
    let mut s = setup();
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    s.syncer.store.remove_work_items(&[1]).unwrap();
    s.fake.set_items(vec![]);
    s.syncer.fetch_sessions().unwrap();
    assert!(!s.is_fast());
}

#[test]
fn fast_after_giving_work() {
    let mention = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph",
        "content": [{"type": "mention", "attrs": {"id": "robin", "text": "@Robin"}}]}]});
    let say = |body: Value| Change::AddComment {
        body,
        to_customer: false,
        reply_to: None,
    };
    let status = |id: &str| StatusRef::of(&json!({"id": id, "name": id})).unwrap();
    let go = Change::Status {
        from: status("1"),
        to: status("2"),
        transition: "12".into(),
        form: None,
    };
    let assign = |to: Person| Change::Assignee {
        from: None,
        to: Some(to),
    };
    let kim = Person {
        id: "kim".into(),
        ..robin()
    };
    for (change, has_agents, is_fast) in [
        (assign(robin()), true, true),
        (assign(kim), true, false),
        (say(mention), true, true),
        (say(adf::from_markdown("Hi")), true, false),
        (go.clone(), true, true),
        (go, false, false),
    ] {
        let mut s = new_setup(vec![field()]);
        let mut first = item(1, TimeDelta::days(30));
        first["fields"]["status"] = status("1").json;
        s.fake.put_item(first);
        let to = json!({"id": "12", "name": "Go", "to": status("2").json, "hasScreen": false});
        s.fake.set_transitions("1", vec![to]);
        if has_agents {
            let done = session("FINISHED", TimeDelta::days(60));
            s.fake.set_sessions(2, done);
        }
        s.settle();
        assert!(!s.is_fast());
        s.edit(change.clone());
        assert_eq!(s.is_fast(), is_fast);
        if is_fast {
            let left = s.syncer.agents.work_until.unwrap() - Instant::now();
            assert!(left <= AFTER_WORK && left > AFTER_WORK / 2);
            s.syncer.agents.work_until = Some(Instant::now());
            assert!(!s.is_fast());
        }
    }
}

#[test]
fn the_small_search_changes_only_sessions() {
    let mut s = setup();
    let before = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    let mut new = item(1, TimeDelta::zero());
    new["fields"]["summary"] = json!("Changed");
    s.fake.put_item(new);
    s.fake.set_sessions(1, working());
    s.syncer.fetch_sessions().unwrap();
    assert_eq!(s.changed(), ["AB-1"]);
    let searches = s.searches();
    assert_eq!(searches.len(), 1);
    assert!(searches[0].contains(&format!("fields={SESSIONS} ")));
    let after = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    assert_eq!(s.state(1), Some(State::Working));
    assert_eq!(after.updated, before.updated);
    assert_eq!(after.fields["summary"], before.fields["summary"]);
    // Nothing new, so nobody hears of it.
    s.syncer.fetch_sessions().unwrap();
    assert_eq!(s.changed(), Vec::<String>::new());
    s.syncer.round().unwrap();
    let after = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    assert_eq!(after.fields["summary"], "Changed");
}

#[test]
fn unknown_item_is_left_alone() {
    let mut s = setup();
    s.fake.put_item(item_in("CD", 9, TimeDelta::zero()));
    s.fake.set_sessions(9, working());
    s.syncer.fetch_sessions().unwrap();
    assert!(s.syncer.store.work_item_in_jira(9).unwrap().is_none());
    choose_spaces(&mut s.syncer.store, &["AB".into()]).unwrap();
    s.searches();
    s.syncer.fetch_sessions().unwrap();
    assert!(s.searches()[0].contains("project in (1)"));
}

#[test]
fn slow_down_rests_the_fast_check() {
    let mut s = setup();
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    assert!(s.is_fast());
    s.fake.fail_next(429, &[("Retry-After", "1")]);
    assert!(s.syncer.fetch_sessions().is_err());
    assert!(!s.is_fast());
    let left = s.syncer.agents.rest_until.unwrap() - Instant::now();
    assert!(left <= REST && left > REST / 2);
    s.fake.set_sessions(2, working());
    s.syncer.next_round().unwrap();
    assert_eq!(s.state(2), Some(State::Working));
    assert!(!s.is_fast());
    s.syncer.agents.rest_until = Some(Instant::now());
    assert!(s.is_fast());
    // Also when something else was too much.
    s.fake.fail_next(429, &[("Retry-After", "1")]);
    assert!(s.syncer.round().is_err());
    assert!(!s.is_fast());
}

/// Or sync would go round without a pause.
#[test]
fn site_that_loses_the_field_isnt_asked_again_and_again() {
    let mut s = setup();
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    s.syncer
        .store
        .replace_references(RefKind::Field, &[])
        .unwrap();
    s.syncer.agents.asked = None;
    assert_eq!(s.syncer.sessions_due(), Some(Duration::ZERO));
    s.syncer.fetch_sessions().unwrap();
    assert!(s.syncer.sessions_due().unwrap() > FAST / 2);
}

#[test]
fn trouble_with_sessions_doesnt_stop_the_rest() {
    let mut s = setup();
    for status in [400, 403, 500] {
        s.fake.fail_next(status, &[]);
        s.syncer.fetch_sessions().unwrap();
    }
}

#[test]
fn between_rounds_looks_when_it_is_due() {
    let mut s = setup();
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    s.searches();
    s.syncer.between_rounds().unwrap();
    assert_eq!(s.searches().len(), 0, "it just looked");
    s.syncer.agents.asked = None;
    s.fake
        .set_sessions(1, session("FINISHED", TimeDelta::zero()));
    s.syncer.between_rounds().unwrap();
    assert_eq!(s.searches().len(), 1);
    assert_eq!(s.state(1), Some(State::Finished));
}

fn is_bulk(line: &str) -> bool {
    line.contains("/user/bulk")
}

#[test]
fn agents_have_names() {
    let mut s = setup();
    let people = |name: &str| json!({"values": [{"accountId": "robin", "displayName": name}], "isLast": true});
    s.fake
        .set_answer("/rest/api/3/user/bulk", 200, people("Robin"));
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    s.syncer.round().unwrap();
    let asked: Vec<_> = s
        .fake
        .requests()
        .into_iter()
        .filter(|it| is_bulk(it))
        .collect();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains("accountId=robin"));
    assert_eq!(s.syncer.store.agents().unwrap(), [robin()]);
    assert_eq!(*s.syncer.agents.people.lock().unwrap(), [robin()]);
    let told = std::iter::from_fn(|| s.events.try_recv().ok());
    let is_told = |it| it == SyncEvent::ReferencesChanged;
    assert_eq!(told.filter(|it| is_told(it.clone())).count(), 1);
    // After a restart it still knows, and it notices another name a day later.
    let store = s.syncer.store.again().unwrap();
    (s.syncer, s.events) = syncer(&s.fake, store);
    s.syncer.round().unwrap();
    assert_eq!(s.fake.requests().iter().filter(|it| is_bulk(it)).count(), 1);
    assert_eq!(*s.syncer.agents.people.lock().unwrap(), [robin()]);
    s.fake
        .set_answer("/rest/api/3/user/bulk", 200, people("Robin 2"));
    s.syncer
        .name_agents(Utc::now() + TimeDelta::hours(25))
        .unwrap();
    assert_eq!(s.syncer.store.agents().unwrap()[0].name, "Robin 2");
}

#[test]
fn agent_without_a_name_is_still_one() {
    let mut s = setup();
    s.fake.set_answer("/rest/api/3/user/bulk", 403, json!({}));
    s.fake.set_sessions(1, working());
    s.syncer.round().unwrap();
    s.syncer.round().unwrap();
    assert_eq!(s.fake.requests().iter().filter(|it| is_bulk(it)).count(), 1);
    let agents = s.syncer.store.agents().unwrap();
    assert_eq!((&*agents[0].id, &*agents[0].name), ("robin", "Agent"));
}

#[test]
fn damaged_copy_of_one_doesnt_stop_it() {
    let mut s = setup();
    for id in [1, 2] {
        s.fake.set_sessions(id, working());
    }
    s.syncer.round().unwrap();
    let sql = "UPDATE work_item SET fields = 'no' WHERE id = 1";
    s.syncer.store.db.execute(sql, []).unwrap();
    s.syncer.agents = Agents::default();
    s.syncer.round().unwrap();
    assert!(s.is_fast());
}

/// An older Jirst copied the work items when it didn't notice sessions, or the site had none.
#[test]
fn old_copy_catches_up_once() {
    let mut s = new_setup(vec![]);
    let many = (1..=150).map(|id| item(id, TimeDelta::days(30)));
    s.fake.set_items(many.collect());
    s.settle();
    for id in 1..=120 {
        s.fake
            .set_sessions(id, session("FINISHED", TimeDelta::days(20)));
    }
    s.fake
        .set_sessions(130, session("NEEDS_INPUT", TimeDelta::days(40)));
    s.fake
        .set_sessions(140, session("FINISHED", TimeDelta::days(400)));
    s.fake
        .set_sessions(141, session("FINISHED", TimeDelta::days(100)));
    s.syncer.round().unwrap();
    assert_eq!(s.state(1), None);
    s.fake.set_references(RefKind::Field, vec![field()]);
    s.syncer.refresh_references().unwrap();
    s.searches();
    s.syncer.round().unwrap();
    assert_eq!(s.state(1), Some(State::Finished));
    assert_eq!(s.state(120), Some(State::Finished));
    assert_eq!(s.state(130), Some(State::NeedsInput));
    assert_eq!(s.state(140), None);
    assert_eq!(s.state(141), Some(State::Finished));
    let catches_up = |line: &&String| line.contains("stateCategory");
    assert_eq!(s.searches().iter().filter(catches_up).count(), 2);
    let store = s.syncer.store.again().unwrap();
    s.syncer = syncer(&s.fake, store).0;
    s.syncer.round().unwrap();
    assert_eq!(s.searches().iter().filter(catches_up).count(), 0);
}
