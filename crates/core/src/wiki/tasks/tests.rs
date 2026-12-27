use chrono::Utc;
use serde_json::{Value, json};

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, OTHER_ID, doc},
    wiki::{
        Of, WikiEvent,
        calls::tasks::tasks,
        sync::{
            Part,
            tests::{Setup, setup},
        },
    },
};

fn item(local: &str, content: Value) -> Value {
    json!({"type": "taskItem", "attrs": {"localId": local, "state": "TODO"}, "content": content})
}

fn list(items: Vec<Value>) -> Value {
    json!({"type": "doc", "version": 1, "content": [
        {"type": "taskList", "attrs": {"localId": "l"}, "content": items}]})
}

fn mention(id: &str, name: &str) -> Value {
    json!({"type": "mention", "attrs": {"id": id, "text": name}})
}

fn date(day: &str) -> Value {
    let day: NaiveDate = day.parse().unwrap();
    let at = day.and_time(NaiveTime::MIN).and_utc().timestamp_millis();
    json!({"type": "date", "attrs": {"timestamp": at.to_string()}})
}

fn words(words: &str) -> Value {
    json!({"type": "text", "text": words})
}

impl Setup {
    fn rows(&self, of: &Of) -> Vec<TaskRow> {
        let site = &self.syncer.way.site;
        let all = site.ask(|client| tasks(client, of)).unwrap();
        self.store().task_rows(all).unwrap()
    }
}

/// Kim gives a third person something, on a page that this person can read.
#[test]
fn tasks_of_a_space() {
    let mut it = setup();
    let kim = it.wiki.other_person();
    let text = list(vec![
        item(
            "a",
            json!([mention("bob", "@Bob"), words(" calls "), date("2026-12-31")]),
        ),
        item("b", json!([words("for nobody")])),
    ]);
    let page = kim.page(it.space, "Plan", text);
    it.settle();
    assert_eq!(it.store().tasks().unwrap(), [], "none of them is mine");
    let people = [
        ("bob".into(), "Bob".into()),
        (OTHER_ID.into(), "Kim".into()),
    ];
    it.syncer.store.put_people(&people).unwrap();
    let rows = it.rows(&Of::Space(it.space));
    let said: Vec<&str> = rows.iter().map(|it| &*it.words).collect();
    assert_eq!(said, ["@Bob calls 31 Dec 2026", "for nobody"]);
    let one = &rows[0];
    let names = [&one.assigned, &one.by, &one.space];
    assert_eq!(
        names.map(|it| it.as_deref()),
        [Some("Bob"), Some("Kim"), Some("Team")]
    );
    assert_eq!(one.on.as_ref().unwrap().title, "Plan");
    assert_eq!(it.rows(&Of::Page(page)), rows);
    assert_eq!(it.rows(&Of::Person("bob".into())), rows[..1]);
    assert_eq!(rows[1].assigned, None);
}

/// The day is the one that is in the text, wherever the account and this computer are.
#[test]
fn late_in_my_time_zone() {
    let task = |due: &str, content: Value| Task {
        id: 1,
        page: 2,
        local: "a".into(),
        doc: json!({"type": "doc", "version": 1,
            "content": [{"type": "paragraph", "content": content}]}),
        done: false,
        assigned: None,
        due: Some(due.parse().unwrap()),
        by: None,
        at: Utc::now(),
        done_by: None,
        done_at: None,
    };
    let day: NaiveDate = "2026-12-31".parse().unwrap();
    // The start of that day in Amsterdam, Auckland, Los Angeles and London.
    let starts = ["12-30T23:00", "12-30T11:00", "12-31T08:00", "12-31T00:00"];
    for due in starts.map(|it| format!("2026-{it}:00Z")) {
        let other = date("2026-11-02");
        let with_day = task(&due, json!([other, words("on"), date("2026-12-31")]));
        assert_eq!(with_day.day(), Some(day), "{due}");
    }
    let without = task("2026-12-30T23:00:00Z", json!([words("x")]));
    assert_eq!(without.day(), Some(day));
    let row = |done: bool| TaskRow {
        day: without.day(),
        words: without.words(),
        task: Task {
            done,
            ..without.clone()
        },
        on: None,
        space: None,
        assigned: None,
        by: None,
        done_by: None,
    };
    assert!(!row(false).is_late(day), "it is still that day");
    assert!(row(false).is_late(day.succ_opt().unwrap()));
    assert!(!row(true).is_late(day.succ_opt().unwrap()));
}

#[test]
fn task_removed_from_its_page() {
    let mut it = setup();
    let mine = || item("a", json!([mention(ACCOUNT_ID, "@Me")]));
    let page = it.wiki.page(it.space, "Plan", list(vec![mine()]));
    assert!(!it.store().knows_tasks().unwrap(), "nobody asked yet");
    it.settle();
    assert!(it.store().knows_tasks().unwrap());
    let now = Utc::now();
    let ticked = it.syncer.store.tick_task(page, "a", true, now);
    let _ = ticked.unwrap().unwrap();
    assert!(it.store().tasks().unwrap()[0].done);
    it.wiki.publish(page, doc(&["nothing to do"]));
    it.only(Part::Edits);
    it.only(Part::Tasks);
    assert_eq!(it.store().tasks().unwrap(), []);
    let ticks = it.store().ticks().unwrap();
    let tick = ticks.get(&(page, "a".to_string()));
    assert_eq!(tick.map(|it| (it.done, it.is_stopped)), Some((true, true)));
}

/// No tasks at all is something else than not knowing.
#[test]
fn no_tasks_is_news_once() {
    let mut it = setup();
    it.wiki.page(it.space, "Plan", doc(&["a"]));
    it.settle();
    let told = it.events().into_iter().filter(|it| *it == WikiEvent::Tasks);
    assert_eq!(told.count(), 1);
    it.only(Part::Tasks);
    assert!(!it.events().contains(&WikiEvent::Tasks));
}

/// More than Confluence gives at once, half of them ticked without a connection.
#[test]
fn two_hundred_tasks() {
    let mut it = setup();
    let names: Vec<String> = (0..300).map(|at| format!("t{at}")).collect();
    let all = names
        .iter()
        .map(|name| item(name, json!([mention(ACCOUNT_ID, "@Me")])));
    let page = it.wiki.page(it.space, "Plan", list(all.collect()));
    it.settle();
    assert_eq!(it.store().tasks().unwrap().len(), 300);
    for name in names.iter().step_by(2) {
        let done = it.syncer.store.tick_task(page, name, true, Utc::now());
        let _ = done.unwrap().unwrap();
    }
    let all = it.store().tasks().unwrap();
    assert_eq!(all.iter().filter(|it| it.done).count(), 150);
    let mut asked = it.rows(&Of::Space(it.space)).into_iter().map(|it| it.task);
    let mut asked: Vec<Task> = asked.by_ref().collect();
    assert!(
        asked.iter().all(|it| !it.done),
        "Confluence has none of them"
    );
    it.store().lay_ticks(&mut asked).unwrap();
    assert_eq!(asked.iter().filter(|it| it.done).count(), 150);
}
