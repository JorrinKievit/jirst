use serde_json::json;

use super::{super::fetch::tests::Db, *};
use crate::{
    fake_wiki::{ACCOUNT_ID, Trouble},
    wiki::{
        Access, Allowed, Principal, Restrictions,
        databases::{Link, Tag},
    },
};

const POST: &str = "POST ";
const PATCH: &str = "PATCH ";

fn text(text: &str) -> Value {
    Value::Text {
        plain: text.into(),
        rich: None,
    }
}

fn number(text: &str) -> Value {
    Value::Number {
        value: text.parse().unwrap(),
        text: text.into(),
    }
}

fn named(name: &str) -> BTreeMap<String, Value> {
    [("name".into(), text(name))].into()
}

impl Db {
    fn add(&mut self, names: &[&str]) -> Vec<String> {
        let all: Vec<_> = names.iter().map(|it| named(it)).collect();
        let now = self.it.syncer.now();
        let store = &mut self.it.syncer.store;
        store.add_entries(self.id, &all, now).unwrap().unwrap()
    }

    /// Changes a cell from what is on the screen.
    fn try_set(&mut self, entry: &str, field: &str, to: Value) -> Result<(), CantChange> {
        let database = self.database();
        let mut entries = database.entries.iter();
        let saw = entries.find(|it| it.id == entry).unwrap().value(field);
        let change = CellChange {
            entry: entry.into(),
            field: field.into(),
            saw: saw.clone(),
            to,
        };
        let now = self.it.syncer.now();
        let store = &mut self.it.syncer.store;
        store.change_entries(self.id, &[change], now).unwrap()
    }

    fn set(&mut self, entry: &str, field: &str, to: Value) {
        self.try_set(entry, field, to).unwrap();
    }

    fn send(&mut self) {
        self.it.syncer.send_edits().unwrap();
    }

    fn states(&self) -> Vec<WikiState> {
        let all = self.it.store().edits().unwrap();
        all.into_iter().map(|it| it.state).collect()
    }

    fn sent(&self, method: &str) -> usize {
        self.it.asked(method).len()
    }

    fn names(&self) -> Vec<Json> {
        self.wiki.cells(self.id, "name")
    }

    fn retry(&mut self) {
        let edit = self.it.store().edits().unwrap()[0].id;
        self.it.syncer.store.retry(edit).unwrap();
    }

    /// Only this person may see it.
    fn restrict(&mut self) {
        let open = Restrictions {
            access: Access::Everyone,
            all: Vec::new(),
        };
        let me = Allowed {
            who: Principal::Person(ACCOUNT_ID.into()),
            may_edit: true,
        };
        let closed = Restrictions {
            access: Access::Nothing,
            all: vec![me],
        };
        let now = self.it.syncer.now();
        let store = &mut self.it.syncer.store;
        let done = store.restrict(self.id, (&open, &closed), ACCOUNT_ID, false, now);
        let _ = done.unwrap().unwrap();
    }

    fn drop_first(&mut self) {
        self.drop_nth(0);
    }

    fn drop_nth(&mut self, at: usize) {
        let edit = self.it.store().edits().unwrap()[at].id;
        self.it.syncer.store.drop_edit(edit).unwrap().unwrap();
    }

    /// Goes past each of the looks, and sends what can go.
    fn look_all(&mut self) {
        for wait in [5, 25, 271] {
            self.wait(wait);
            self.send();
        }
    }
}

/// The site takes no changes. It says so once, and is asked again after a day.
#[test]
fn not_enabled() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    // The first site of everyone: nobody knows it yet.
    db.wiki
        .trouble_at(PATCH, Trouble::Refuse(403, "FEATURE_NOT_ENABLED"));
    db.set(&entry, "name", text("Elm"));
    db.add(&["Ash"]);
    db.send();
    let refused = WikiState::Refused(Why::NotOnThisSite);
    assert_eq!(db.states(), [refused.clone(), refused]);
    assert_eq!((db.sent(PATCH), db.sent(POST)), (1, 0));
    assert_eq!(
        db.texts("name"),
        ["Oak", "Ash"],
        "a refused change isn't shown as done"
    );
    let is_closed = Err(CantChange::NotOnThisSite);
    assert_eq!(db.try_set(&entry, "name", text("Fir")), is_closed);
    db.it.restart();
    db.wait(23 * 60 * 60);
    assert_eq!(db.try_set(&entry, "name", text("Fir")), is_closed);
    db.wait(2 * 60 * 60);
    db.set(&entry, "name", text("Fir"));
    db.send();
    assert_eq!(db.names(), ["Fir"]);
}

/// Another reason for a 403 isn't about the whole site.
#[test]
fn only_reading() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    db.set(&entry, "name", text("Elm"));
    db.wiki.forbid("update");
    db.send();
    assert_eq!(db.states(), [WikiState::Refused(Why::NotAllowed)]);
    db.open();
    let not_allowed = Err(CantChange::NotAllowed);
    assert_eq!(db.try_set(&entry, "name", text("Fir")), not_allowed);
}

/// Confluence shows the new entry ten seconds later.
#[test]
fn lost_answer_adding() {
    let mut db = Db::with(&["Oak"]);
    db.wiki.entries_lag(Duration::from_secs(10));
    let was = db.add(&["Elm"])[0].clone();
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    assert_eq!(db.states(), [WikiState::Sending]);
    db.it.restart();
    db.wait(5);
    db.send();
    assert_eq!(db.states(), [WikiState::Sending]);
    assert_eq!(db.texts("name"), ["Oak", "Elm"]);
    db.it.events();
    db.wait(25);
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![], 1));
    assert_eq!(db.names(), ["Oak", "Elm"]);
    assert_eq!(db.texts("name"), ["Oak", "Elm"]);
    let id = db.ids()[1].clone();
    let database = db.id;
    let made = WikiEvent::MadeEntry {
        database,
        was: was.clone(),
        id,
    };
    assert!(db.it.events().contains(&made));
    // A screen that still has the temporary id.
    let change = CellChange {
        entry: was,
        field: "name".into(),
        saw: text("Elm"),
        to: text("Ash"),
    };
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store
        .change_entries(database, &[change], now)
        .unwrap()
        .unwrap();
    db.send();
    assert_eq!(db.names(), ["Oak", "Ash"]);
}

/// It never sends by itself again. "Try again" does, unless the first one came after all.
#[test]
fn adding_that_nobody_sees() {
    for comes_late in [false, true] {
        let mut db = Db::with(&["Oak"]);
        db.add(&["Elm"]);
        db.add(&["Ash"]);
        db.wiki.trouble(Trouble::LoseBefore);
        db.send();
        db.look_all();
        // The other one waits, because it could be taken for this one.
        assert_eq!(db.states(), [WikiState::Unsure, WikiState::Waiting]);
        assert_eq!((db.sent(POST), db.names().len()), (1, 1));
        db.wait(24 * 60 * 60);
        db.send();
        assert_eq!(db.sent(POST), 1);
        if comes_late {
            db.wiki.arrive_late();
        }
        db.retry();
        db.send();
        assert_eq!(db.states(), []);
        assert_eq!(db.names(), ["Oak", "Elm", "Ash"], "{comes_late}");
        assert_eq!(db.sent(POST), if comes_late { 2 } else { 3 });
    }
}

/// A colleague adds the same while the answer is missing: nobody can tell which one is mine.
#[test]
fn two_with_the_same_words() {
    let mut db = Db::with(&["Oak"]);
    db.add(&["Elm"]);
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    db.wiki.entry(db.id, 9, &[("name", json!("Elm"))]);
    db.wait(5);
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![WikiState::Unsure], 1));
    db.drop_first();
    assert_eq!(db.texts("name"), ["Oak", "Elm", "Elm"]);
}

/// The same twice in one request, and one with more in it.
#[test]
fn lost_answer_with_several() {
    let mut db = Db::with(&["Oak"]);
    let more = [("name".into(), text("Elm")), ("count".into(), number("2"))];
    let all = [named("Elm"), more.into(), named("Elm")];
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.add_entries(db.id, &all, now).unwrap().unwrap();
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    db.wait(5);
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![], 1));
    assert_eq!(db.texts("count"), ["", "", "2", ""]);
}

#[test]
fn lost_answer_and_a_colleague_changes() {
    // The first arrives, and then Kim changes the other cell of the same change, or this one.
    let mut db = Db::with(&["Oak", "Elm"]);
    let ids = db.ids();
    let changes: Vec<_> = [("Oak", 0), ("Elm", 1)]
        .iter()
        .map(|(saw, at)| CellChange {
            entry: ids[*at].clone(),
            field: "name".into(),
            saw: text(saw),
            to: text("Mine"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    db.wiki.set_cell(db.id, &ids[1], "name", json!("Kim"));
    db.it.restart();
    db.wait(5);
    db.send();
    assert_eq!((db.states(), db.sent(PATCH)), (vec![], 1));
    assert_eq!(db.names(), ["Mine", "Kim"]);
    assert_eq!(db.texts("name"), ["Mine", "Kim"]);

    // With one cell nobody can tell, so it asks, and theirs stays until there is an answer.
    db.set(&ids[0], "name", text("Again"));
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    db.wiki.set_cell(db.id, &ids[0], "name", json!("Kim too"));
    db.look_all();
    assert_eq!(
        (db.states(), db.sent(PATCH)),
        (vec![WikiState::Conflict], 2)
    );
    assert_eq!(db.texts("name"), ["Kim too", "Kim"]);
    let edit = db.copy().edits.remove(0);
    assert_eq!(
        (edit.mine, edit.theirs),
        (Some(text("Again")), Some(text("Kim too")))
    );
}

/// A change that never arrives isn't sent twice either.
#[test]
fn change_that_nobody_sees() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    db.set(&entry, "name", text("Elm"));
    db.wiki.trouble(Trouble::LoseBefore);
    db.send();
    db.look_all();
    assert_eq!((db.states(), db.sent(PATCH)), (vec![WikiState::Unsure], 1));
    // Something else goes on meanwhile, and another value is an answer too.
    db.set(&entry, "count", number("3"));
    db.set(&entry, "name", text("Ash"));
    db.send();
    assert_eq!(db.states(), []);
    assert_eq!(
        (db.names(), db.texts("count")),
        (vec![json!("Ash")], vec!["3".into()])
    );
}

/// Two people change one entry: each field on its own.
#[test]
fn other_field_changed() {
    let mut db = Db::with(&["Oak", "Elm"]);
    let ids = db.ids();
    db.set(&ids[0], "name", text("Mine"));
    db.wiki.set_cell(db.id, &ids[0], "count", json!("7"));
    db.send();
    assert_eq!(
        (db.states(), db.names()[0].clone()),
        (vec![], json!("Mine"))
    );
    assert_eq!(db.wiki.cells(db.id, "count")[0], "7");

    // The same field: a conflict, and the rest of what I changed goes.
    for answer in ["mine", "theirs", "other"] {
        db.wiki.set_cell(db.id, &ids[0], "name", json!("Oak"));
        db.refresh();
        db.set(&ids[0], "name", text("Mine"));
        db.set(&ids[1], "count", number("5"));
        db.wiki.set_cell(db.id, &ids[0], "name", json!("Kim"));
        db.send();
        assert_eq!(db.states(), [WikiState::Conflict], "{answer}");
        assert_eq!(db.texts("name")[0], "Kim");
        assert_eq!(db.texts("count")[1], "5");
        match answer {
            "mine" => db.retry(),
            "theirs" => db.drop_first(),
            _ => db.set(&ids[0], "name", text("Third")),
        }
        db.send();
        let wanted = match answer {
            "mine" => "Mine",
            "theirs" => "Kim",
            _ => "Third",
        };
        assert_eq!(
            (db.states(), db.names()[0].clone()),
            (vec![], json!(wanted))
        );
        db.set(&ids[1], "count", number("4"));
        db.send();
    }
}

/// One change of several cells, where each has something else going on.
#[test]
fn one_cell_doesnt_hold_up_the_rest() {
    let mut db = Db::with(&["A", "B", "C", "D"]);
    let ids = db.ids();
    let changes: Vec<_> = ["A", "B", "C", "D"]
        .iter()
        .zip(&ids)
        .map(|(saw, id)| CellChange {
            entry: id.clone(),
            field: "name".into(),
            saw: text(saw),
            to: text("Mine"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    db.wiki.set_cell(db.id, &ids[1], "name", json!("Kim"));
    db.wiki.set_cell(db.id, &ids[2], "name", json!("Mine"));
    db.wiki.remove_entry(db.id, &ids[3]);
    db.send();
    let gone = WikiState::Refused(Why::EntryGone);
    assert_eq!(db.states(), [WikiState::Conflict, gone]);
    assert_eq!(db.names(), ["Mine", "Kim", "Mine"]);

    db.set(&ids[0], "name", text("Last"));
    db.wiki.remove_field(db.id, "name");
    db.send();
    assert!(db.states().contains(&WikiState::Refused(Why::FieldGone)));
}

/// Confluence takes 100 in a request.
#[test]
fn two_hundred_entries() {
    let mut db = Db::with(&["Oak"]);
    let names: Vec<String> = (0..200).map(|it| format!("E{it}")).collect();
    db.add(&names.iter().map(|it| &**it).collect::<Vec<_>>());
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![], 2));
    let made = db.names();
    assert_eq!(
        (made.len(), &made[1], &made[200]),
        (201, &json!("E0"), &json!("E199"))
    );
    assert_eq!(db.texts("name")[200], "E199");

    let changes: Vec<_> = db.ids()[1..]
        .iter()
        .zip(&names)
        .map(|(id, name)| CellChange {
            entry: id.clone(),
            field: "name".into(),
            saw: text(name),
            to: text("Same"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    db.send();
    assert_eq!((db.states(), db.sent(PATCH)), (vec![], 2));
    assert_eq!(db.names().iter().filter(|it| **it == "Same").count(), 200);
}

/// Everything without a connection: a new entry that changes, a cell twice, one there and back.
#[test]
fn offline_change() {
    let mut db = Db::with(&["Oak", "Elm"]);
    let ids = db.ids();
    let new = db.add(&["New"])[0].clone();
    db.set(&new, "count", number("1"));
    db.set(&new, "name", text("Newer"));
    db.set(&ids[0], "name", text("One"));
    db.set(&ids[0], "name", text("Two"));
    db.set(&ids[1], "name", text("Away"));
    db.set(&ids[1], "name", text("Elm"));
    assert_eq!(db.states().len(), 2);
    assert_eq!(db.texts("name"), ["Two", "Elm", "Newer"]);
    db.wiki.trouble_at("/entries", Trouble::Refuse(500, "oops"));
    db.send();
    db.it.restart();
    assert_eq!(db.texts("name"), ["Two", "Elm", "Newer"]);
    db.wait(10);
    db.send();
    assert_eq!((db.states(), db.sent(POST), db.sent(PATCH)), (vec![], 1, 1));
    assert_eq!(db.names(), ["Two", "Elm", "Newer"]);
    assert_eq!(
        db.wiki.cells(db.id, "count"),
        [Json::Null, Json::Null, json!("1")]
    );
}

/// Changed again while the first one is on its way.
#[test]
fn changed_while_it_goes_out() {
    for arrives in [true, false] {
        let trouble = if arrives {
            Trouble::LoseAfter
        } else {
            Trouble::LoseBefore
        };
        let mut db = Db::with(&["Oak"]);
        let entry = db.ids()[0].clone();
        db.set(&entry, "name", text("One"));
        db.wiki.trouble(trouble);
        db.send();
        db.set(&entry, "name", text("Two"));
        assert_eq!(db.texts("name"), ["Two"]);
        db.look_all();
        assert_eq!(
            (db.states(), db.names()),
            (vec![], vec![json!("Two")]),
            "{arrives}"
        );

        // The same with an entry that Confluence doesn't have yet.
        let new = db.add(&["New"])[0].clone();
        db.wiki.trouble(trouble);
        db.send();
        db.set(&new, "name", text("Newer"));
        assert_eq!(db.texts("name"), ["Two", "Newer"]);
        db.look_all();
        if !arrives {
            assert_eq!(db.states(), [WikiState::Unsure]);
            assert_eq!(db.texts("name"), ["Two", "Newer"]);
            db.retry();
            db.send();
        }
        assert_eq!(
            (db.states(), db.names()),
            (vec![], vec![json!("Two"), json!("Newer")])
        );
    }
}

/// Reading is behind after a change: the old value doesn't come back, and isn't someone else's.
#[test]
fn reading_is_behind() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    db.wiki.entries_lag(Duration::from_secs(60));
    db.set(&entry, "name", text("Elm"));
    db.add(&["Ash"]);
    db.send();
    db.wait(6);
    db.turn();
    assert_eq!(db.texts("name"), ["Elm", "Ash"]);
    db.set(&entry, "name", text("Fir"));
    let ash = db.ids()[1].clone();
    db.set(&ash, "count", number("2"));
    db.send();
    assert_eq!(
        (db.states(), db.names()),
        (vec![], vec![json!("Fir"), json!("Ash")])
    );
    // It is up to date, and then someone puts the old one back.
    db.wait(61);
    db.turn();
    db.wiki.set_cell(db.id, &entry, "name", json!("Elm"));
    db.wait(61);
    db.turn();
    assert_eq!(db.texts("name"), ["Elm", "Ash"]);
}

/// The documentation says that nothing is saved then, so it goes again by itself.
#[test]
fn write_failed() {
    let mut db = Db::with(&["Oak"]);
    db.add(&["Elm"]);
    db.wiki.trouble(Trouble::Refuse(500, "WRITE_FAILED"));
    db.send();
    assert_eq!(db.states(), [WikiState::Waiting]);
    db.wait(6);
    db.send();
    assert_eq!((db.states(), db.names().len()), (vec![], 2));
    // This one can have done it.
    db.add(&["Ash"]);
    db.wiki.trouble(Trouble::DoAndAnswer(504));
    db.send();
    db.look_all();
    assert_eq!((db.states(), db.names().len()), (vec![], 3));
}

/// A login that stopped working loses nothing, and says nothing about the site.
#[test]
fn dead_login_while_sending() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    db.set(&entry, "name", text("Elm"));
    db.wiki.before(1, PATCH, |wiki| wiki.sign_out());
    let halt = db.it.syncer.send_edits().unwrap_err();
    assert!(matches!(halt, Halt::Asked(Asked::SignIn)));
    assert_eq!(db.states(), [WikiState::Waiting]);
    db.wiki.sign_in();
    db.send();
    assert_eq!(db.names(), ["Elm"]);
}

/// Every kind that can be written goes out as the documentation wants it, and comes back.
#[test]
fn every_kind() {
    let fields = [
        ("name", "text"),
        ("count", "number"),
        ("done", "checkbox"),
        ("day", "date"),
        ("tags", "select"),
        ("site", "hyperlink"),
    ];
    let mut db = Db::new(&fields);
    db.wiki.entry(db.id, 0, &[]);
    db.open();
    let entry = db.ids()[0].clone();
    let tag = |id: &str, label: &str| Tag {
        id: id.into(),
        label: label.into(),
    };
    let time = chrono::DateTime::parse_from_rfc3339("2026-12-27T10:30:00+01:00").unwrap();
    let values = [
        ("name", text("one\r\ntwo\u{7}"), json!("one\ntwo")),
        ("name", text("a\tb"), json!("a b")),
        ("count", number("1e-7"), json!("0.0000001")),
        ("count", number("-0.05"), json!("-0.05")),
        ("done", Value::Checked(true), json!(true)),
        (
            "day",
            Value::Day("2026-12-27".parse().unwrap()),
            json!("2026-12-27"),
        ),
        (
            "day",
            Value::Time(time),
            json!("2026-12-27T10:30:00.000+01:00"),
        ),
        (
            "tags",
            Value::Tags(vec![tag("b", "B"), tag("a", "A"), tag("b", "B")]),
            json!([{"id": "b", "label": "B"}, {"id": "a", "label": "A"}]),
        ),
    ];
    for (field, value, wanted) in values {
        db.set(&entry, field, value);
        db.send();
        assert_eq!(
            (db.states(), &db.wiki.cells(db.id, field)[0]),
            (vec![], &wanted)
        );
    }
    for (field, _) in &fields[..5] {
        db.set(&entry, field, Value::Empty);
        db.send();
        let cells = db.wiki.cells(db.id, field);
        assert_eq!((db.states(), &cells[0]), (vec![], &Json::Null), "{field}");
    }
    let link = Value::Links(vec![Link {
        url: "https://x.nl".into(),
        label: None,
    }]);
    assert_eq!(db.try_set(&entry, "site", link), Err(CantChange::Field));
    let long = text(&"x".repeat(100_001));
    assert_eq!(db.try_set(&entry, "name", long), Err(CantChange::TooLong));
    let rich = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "a", "marks": [{"type": "strong"}]}]}]});
    let change = CellChange {
        entry,
        field: "name".into(),
        saw: Value::Text {
            plain: "a".into(),
            rich: Some(rich),
        },
        to: text("b"),
    };
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    let answer = store.change_entries(db.id, &[change], now).unwrap();
    assert_eq!(answer, Err(CantChange::Formatted));
    // Without a value at all.
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store
        .add_entries(db.id, &[BTreeMap::new()], now)
        .unwrap()
        .unwrap();
    db.send();
    assert_eq!((db.states(), db.ids().len()), (vec![], 2));
}

/// What someone types after they restrict it doesn't go before that, and not at all without it.
#[test]
fn restriction_goes_first() {
    let mut db = Db::with(&["Oak"]);
    let entry = db.ids()[0].clone();
    db.set(&entry, "name", text("Elm"));
    let new = db.add(&["New"])[0].clone();
    db.restrict();
    db.set(&entry, "name", text("Secret"));
    db.set(&new, "name", text("Secret"));
    assert_eq!(db.texts("name"), ["Secret", "Secret"]);
    // The free plan refuses it.
    db.send();
    assert_eq!(db.names(), ["Elm", "New"]);
    db.drop_first();
    let stopped = WikiState::Refused(Why::NotRestricted);
    assert!(!db.states().is_empty() && db.states().iter().all(|it| *it == stopped));
    db.send();
    assert_eq!(db.names(), ["Elm", "New"]);
}

/// Changed after its answer got lost, and the first one comes after the last look.
#[test]
fn changed_and_then_it_arrives() {
    let mut db = Db::with(&["Oak"]);
    let new = db.add(&["New"])[0].clone();
    db.wiki.trouble(Trouble::LoseBefore);
    db.send();
    db.set(&new, "name", text("Newer"));
    db.set(&new, "count", number("2"));
    db.look_all();
    assert_eq!(db.states(), [WikiState::Unsure]);
    db.wiki.arrive_late();
    db.retry();
    db.send();
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![], 1));
    assert_eq!(db.names(), ["Oak", "Newer"]);
    assert_eq!(db.wiki.cells(db.id, "count")[1], "2");
}

/// The new entry has its real id, and a change of it still waits behind something else.
#[test]
fn change_that_waited_for_its_entry() {
    let mut db = Db::with(&["Oak"]);
    let new = db.add(&["New"])[0].clone();
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    let label = store.add_edit(db.id, ("label", "x"), json!({"to": true}), now);
    let label = label.unwrap().unwrap();
    db.set(&new, "name", text("Newer"));
    db.wait(5);
    db.wiki.trouble_at("/label", Trouble::Refuse(400, "no"));
    db.send();
    let states = db.states();
    assert!(matches!(
        states[..],
        [WikiState::Refused(_), WikiState::Waiting]
    ));
    assert_eq!(db.texts("name"), ["Oak", "Newer"]);
    let id = db.ids()[1].clone();
    assert_ne!(id, new);
    db.set(&id, "name", text("Third"));
    assert_eq!(db.states().len(), 2);
    db.it.syncer.store.drop_edit(label).unwrap().unwrap();
    db.send();
    assert_eq!(
        (db.states(), db.names()),
        (vec![], vec![json!("Oak"), json!("Third")])
    );
}

/// A change that was stopped, and the new entry itself has a newer value.
#[test]
fn newer_than_a_stopped_change() {
    let mut db = Db::with(&["Oak"]);
    let new = db.add(&["New"])[0].clone();
    db.wiki.trouble(Trouble::LoseBefore);
    db.send();
    db.look_all();
    db.restrict();
    db.set(&new, "name", text("Older"));
    db.drop_nth(1);
    db.set(&new, "name", text("Newer"));
    db.wiki.arrive_late();
    db.retry();
    db.send();
    assert_eq!(db.texts("name"), ["Oak", "Newer"]);
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![], 1));
    assert_eq!(db.names(), ["Oak", "Newer"]);
}

/// The other way around: the change that was stopped is the newest.
#[test]
fn older_than_a_stopped_change() {
    let mut db = Db::with(&["Oak"]);
    let new = db.add(&["New"])[0].clone();
    db.wiki.trouble(Trouble::LoseBefore);
    db.send();
    db.look_all();
    db.set(&new, "name", text("Older"));
    db.restrict();
    db.set(&new, "name", text("Newer"));
    db.drop_nth(1);
    db.wiki.arrive_late();
    db.retry();
    db.send();
    db.send();
    let stopped = WikiState::Refused(Why::NotRestricted);
    assert_eq!((db.states(), db.sent(POST)), (vec![stopped], 1));
    assert_eq!(db.names(), ["Oak", "Older"]);
    db.retry();
    db.send();
    assert_eq!(
        (db.states(), db.names()),
        (vec![], vec![json!("Oak"), json!("Newer")])
    );
}

/// The answer got lost, and at the first look this person can't see the database.
#[test]
fn lost_answer_and_then_no_access() {
    for (status, code) in [(404, "DATABASE_NOT_FOUND"), (403, "FORBIDDEN")] {
        let mut db = Db::with(&["Oak"]);
        db.add(&["New"]);
        db.wiki.trouble(Trouble::LoseAfter);
        db.send();
        db.wait(5);
        db.wiki
            .trouble_at("/entries?", Trouble::Refuse(status, code));
        db.send();
        let states = db.states();
        assert!(matches!(states[..], [WikiState::Refused(_)]), "{states:?}");
        db.retry();
        db.send();
        assert_eq!((db.states(), db.sent(POST)), (vec![], 1), "{code}");
        assert_eq!(db.names(), ["Oak", "New"]);
    }
}

/// Changes several entries, of which one is gone while Jirst thinks that reading is behind.
#[test]
fn one_gone_doesnt_stop_the_others() {
    let mut db = Db::with(&["Oak", "Elm"]);
    db.add(&["New"]);
    db.send();
    let ids = db.ids();
    let changes: Vec<_> = ["Oak", "Elm", "New"]
        .iter()
        .zip(&ids)
        .map(|(saw, id)| CellChange {
            entry: id.clone(),
            field: "name".into(),
            saw: text(saw),
            to: text("Mine"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    db.wiki.remove_entry(db.id, &ids[2]);
    db.send();
    db.send();
    assert_eq!(db.names(), ["Mine", "Mine"]);
    for _ in 0..50 {
        db.wait(10);
        db.send();
    }
    assert_eq!(db.states(), [WikiState::Refused(Why::EntryGone)]);
}

/// Confluence doesn't know the entry yet that it just made.
#[test]
fn new_entry_that_isnt_known_yet() {
    let mut db = Db::with(&["Oak"]);
    db.wiki.entries_lag(std::time::Duration::from_secs(60));
    db.add(&["New"]);
    db.send();
    let id = db.ids()[1].clone();
    db.set(&id, "name", text("Newer"));
    let trouble = || Trouble::Refuse(404, "ENTRY_NOT_FOUND");
    db.wiki.trouble_at(PATCH, trouble());
    db.send();
    db.wiki.trouble_at(PATCH, trouble());
    db.wait(5);
    db.send();
    assert_eq!(db.states(), [WikiState::Waiting]);
    assert_eq!(db.texts("name"), ["Oak", "Newer"]);
    db.wait(10);
    db.send();
    assert_eq!(
        (db.states(), db.names()),
        (vec![], vec![json!("Oak"), json!("Newer")])
    );
}

/// Someone deletes an entry that was just made here, so its first absence can be reading that is
/// behind.
#[test]
fn new_entry_that_is_deleted() {
    let mut db = Db::with(&["Oak"]);
    db.add(&["New"]);
    db.send();
    let id = db.ids()[1].clone();
    db.set(&id, "name", text("Newer"));
    db.wiki.remove_entry(db.id, &id);
    for _ in 0..500 {
        db.send();
        db.wait(1);
    }
    assert_eq!(db.states(), [WikiState::Refused(Why::EntryGone)]);
    assert!(db.sent(PATCH) < 7);
    assert_eq!(db.texts("name"), ["Oak"]);
}

/// Nobody can tell which one is mine, so "Try again" doesn't add another one.
#[test]
fn try_again_with_two_of_them() {
    let mut db = Db::with(&["Oak"]);
    db.add(&["Elm"]);
    db.wiki.trouble(Trouble::LoseAfter);
    db.send();
    db.wiki.entry(db.id, 9, &[("name", json!("Elm"))]);
    db.wait(5);
    db.send();
    db.retry();
    db.send();
    assert_eq!((db.states(), db.sent(POST)), (vec![WikiState::Unsure], 1));
}

/// Two changes of one cell with something else between them. Only the last one can be a conflict.
#[test]
fn one_conflict_per_cell() {
    let mut db = Db::with(&["A", "B"]);
    let ids = db.ids();
    let changes: Vec<_> = ["A", "B"]
        .iter()
        .zip(&ids)
        .map(|(saw, id)| CellChange {
            entry: id.clone(),
            field: "name".into(),
            saw: text(saw),
            to: text("First"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    store
        .add_edit(db.id, ("label", "x"), json!({"to": true}), now)
        .unwrap();
    db.set(&ids[0], "name", text("Last"));
    db.wiki.set_cell(db.id, &ids[0], "name", json!("Kim"));
    db.wiki.trouble_at("/label", Trouble::Refuse(500, "oops"));
    db.send();
    db.wait(400);
    db.send();
    let edits = db.copy().edits;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].mine, Some(text("Last")));
    assert_eq!(db.names(), ["Kim", "First"]);
}

/// All readings miss an entry that Kim changed. What the copy has of it isn't what it is now.
#[test]
fn compares_with_what_is_there() {
    let names: Vec<String> = (0..300).map(|it| format!("E{it}")).collect();
    let mut db = Db::with(&names.iter().map(|it| &**it).collect::<Vec<_>>());
    let ids = db.ids();
    let changes: Vec<_> = [280, 281, 282, 283]
        .iter()
        .map(|at| CellChange {
            entry: ids[*at].clone(),
            field: "name".into(),
            saw: text(&names[*at]),
            to: text("Mine"),
        })
        .collect();
    let now = db.it.syncer.now();
    let store = &mut db.it.syncer.store;
    store.change_entries(db.id, &changes, now).unwrap().unwrap();
    db.wiki.set_cell(db.id, &ids[280], "name", json!("Kim"));
    let id = db.id;
    for n in 1..=6 {
        let (from, to) = if n % 2 == 0 { (280, 0) } else { (0, 280) };
        if n > 1 {
            db.wiki
                .before(n, "/entries?", move |wiki| wiki.move_entry(id, from, to));
        }
    }
    db.send();
    assert_eq!(db.states(), [WikiState::Conflict]);
    assert!(db.names().contains(&json!("Kim")));
}
