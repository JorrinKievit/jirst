use std::time::Duration;

use serde_json::json;

use super::*;
use crate::{
    fake_wiki::{FakeWiki, OTHER_ID, Trouble, doc},
    wiki::sync::tests::{Setup, setup},
};

const ENTRIES: &str = "/entries?";
/// The same in what the fake remembers.
const LIST: &str = "/entries limit";

/// A database of the site that someone has open here.
pub(in crate::wiki::databases) struct Db {
    pub it: Setup,
    pub wiki: FakeWiki,
    pub id: u64,
}

impl Db {
    pub fn new(fields: &[(&str, &str)]) -> Db {
        let it = setup();
        let id = it.wiki.database(it.space, "Stock", fields);
        Db::of(it, id)
    }

    fn of(mut it: Setup, id: u64) -> Db {
        it.settle();
        let wiki = it.wiki.clone();
        wiki.takes_entries();
        Db { it, wiki, id }
    }

    /// With these texts in the field `name`.
    pub fn with(names: &[&str]) -> Db {
        let it = setup();
        let fields = [("name", "text"), ("count", "number")];
        let id = it.wiki.database(it.space, "Stock", &fields);
        for name in names {
            it.wiki.entry(id, usize::MAX, &[("name", json!(name))]);
        }
        let mut db = Db::of(it, id);
        db.open();
        db
    }

    pub fn open(&mut self) {
        self.it.look_open(self.id);
    }

    /// Time goes by here and on the site.
    pub fn wait(&mut self, seconds: i64) {
        self.it.syncer.ahead += TimeDelta::seconds(seconds);
        self.wiki.wait(Duration::from_secs(seconds as u64));
    }

    /// Reads it again when that is due.
    pub fn turn(&mut self) {
        self.it.only(Part::Databases);
    }

    pub fn refresh(&mut self) {
        self.wait(601);
        self.turn();
    }

    pub fn copy(&self) -> DatabaseCopy {
        self.it.store().database(self.id).unwrap().unwrap()
    }

    pub fn database(&self) -> Database {
        self.copy().database.unwrap()
    }

    /// What is in this field, from top to bottom.
    pub fn texts(&self, field: &str) -> Vec<String> {
        let it = self.database();
        let of = it.fields.iter().find(|it| it.id == field).unwrap();
        let text = |entry: &Entry| it.text(of, entry.value(field), chrono_tz::UTC).into_owned();
        it.entries.iter().map(|it| text(it)).collect()
    }

    pub fn ids(&self) -> Vec<String> {
        self.database()
            .entries
            .iter()
            .map(|it| it.id.clone())
            .collect()
    }
}

use super::super::Entry;

#[test]
fn kept_for_offline() {
    let mut db = Db::with(&["Oak", "Elm"]);
    assert_eq!(db.texts("name"), ["Oak", "Elm"]);
    let copy = db.copy();
    let views = [TheirView {
        id: "v".into(),
        name: "View 1".into(),
        layout: Some(Layout::Table),
    }];
    assert_eq!((copy.views, copy.is_whole), (views.to_vec(), true));
    assert!(db.it.events().contains(&WikiEvent::Changed(vec![db.id])));
    db.it.restart();
    assert_eq!(db.texts("name"), ["Oak", "Elm"]);

    // It stays fresh, and only while it is open.
    db.open();
    db.wiki.entry(db.id, 0, &[("name", json!("Ash"))]);
    db.turn();
    assert_eq!(db.it.asked(LIST), [""; 0], "not before its time");
    db.wait(61);
    db.turn();
    assert_eq!(db.texts("name"), ["Ash", "Oak", "Elm"]);
    let page = db.wiki.page(db.it.space, "Page", doc(&["a"]));
    db.it.look_open(page);
    db.refresh();
    assert_eq!(db.it.asked(LIST), [""; 0]);

    // One inside a page comes once.
    db.it.syncer.look_into(db.id, false);
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 1);
    db.open();
    db.it.look_open(page);
    db.it.syncer.look_into(db.id, false);
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 1, "right after it was open itself");
    db.refresh();
    assert_eq!(db.it.asked(LIST), [""; 0]);
}

/// Nobody opened it in a browser. After someone did, the entries come first and the fields later.
#[test]
fn never_opened_and_then_fields_later() {
    let mut it = setup();
    let id = it.wiki.closed_database(it.space, "Closed");
    it.settle();
    let mut db = Db::of(it, id);
    assert!(db.it.store().database(id).unwrap().is_none());
    db.open();
    assert!(db.copy().database.is_none());
    assert!(db.it.store().content(id).unwrap().is_some());
    db.wait(61);
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 1, "it asks again by itself");

    let mut db = Db::new(&[("name", "text")]);
    db.wiki.entry(db.id, 0, &[("name", json!("Oak"))]);
    db.wiki.gives_fields(db.id, false);
    db.open();
    let first = db.database();
    assert_eq!(
        (first.has_fields, &*first.fields[0].name),
        (false, "Field 1")
    );
    let mut asked = 1;
    for _ in 0..20 {
        db.wait(61);
        db.turn();
        asked += db.it.asked("/fields").len();
    }
    assert_eq!(asked, 10);
    db.wiki.gives_fields(db.id, true);
    db.open();
    assert_eq!(&*db.database().fields[0].name, "name");

    // Names that were there stay.
    db.wiki.gives_fields(db.id, false);
    db.refresh();
    assert!(db.database().has_fields);
}

fn many(count: usize) -> Db {
    let names: Vec<String> = (0..count).map(|it| format!("E{it}")).collect();
    Db::with(&names.iter().map(|it| &**it).collect::<Vec<_>>())
}

/// Someone moves an entry from the second answer to the first while that is read: one comes twice
/// and the moved one not at all.
#[test]
fn pages_shift() {
    let mut db = many(300);
    db.wait(601);
    let id = db.id;
    db.wiki
        .before(2, ENTRIES, move |wiki| wiki.move_entry(id, 280, 0));
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 4);
    let names = db.texts("name");
    assert_eq!((names.len(), &*names[0]), (300, "E280"));
    assert!(db.copy().is_whole);

    // An entry that goes from the first answer has another one slip away without a double.
    let first = db.ids()[0].clone();
    db.wait(601);
    db.wiki
        .before(2, ENTRIES, move |wiki| wiki.remove_entry(id, &first));
    db.turn();
    let names = db.texts("name");
    assert_eq!(names.len(), 299);
    assert!(names.contains(&"E249".into()) && !names.contains(&"E280".into()));

    // It never stops: nothing is lost, and it says so.
    db.wait(601);
    for n in [2, 4, 6] {
        db.wiki
            .before(n, ENTRIES, move |wiki| wiki.move_entry(id, 280, 0));
    }
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 6);
    assert_eq!((db.texts("name").len(), db.copy().is_whole), (299, false));
    db.refresh();
    assert_eq!((db.texts("name").len(), db.copy().is_whole), (299, true));
}

#[test]
fn dead_login_isnt_not_found() {
    let mut db = Db::with(&["Oak"]);
    for part in ["/entries?", "/fields?"] {
        db.it.look_open(db.id);
        db.wait(601);
        let id = db.id;
        db.wiki.before(1, part, |wiki| wiki.sign_out());
        let halt = db.it.syncer.fetch_databases().unwrap_err();
        assert!(matches!(halt, Halt::Asked(Asked::SignIn)), "{part}");
        assert_eq!(db.texts("name"), ["Oak"]);
        assert!(db.it.store().content(id).unwrap().is_some());
        db.wiki.sign_in();
    }
    // With a live one it says that nobody opened it, and what was here stays.
    db.wiki
        .trouble_at(ENTRIES, Trouble::Refuse(404, "DATABASE_NOT_FOUND"));
    db.refresh();
    assert_eq!(db.texts("name"), ["Oak"]);
}

#[test]
fn database_goes_and_trouble_passes() {
    let mut db = Db::with(&["Oak"]);
    db.wiki.trouble_at(ENTRIES, Trouble::Refuse(500, "oops"));
    db.refresh();
    let cant = WikiEvent::CantOpen(db.id, Asked::Offline);
    assert!(db.it.events().contains(&cant));
    assert_eq!(db.texts("name"), ["Oak"]);
    db.wait(6);
    db.turn();
    assert_eq!(db.it.asked(LIST).len(), 1, "it tries again by itself");

    db.wiki.leave(db.it.space);
    db.refresh();
    assert!(db.it.store().content(db.id).unwrap().is_none());
    assert!(db.it.store().database(db.id).unwrap().is_none());
    assert!(db.it.events().contains(&WikiEvent::Gone(vec![db.id])));
}

/// A cell has the id, and the name comes from the copy.
#[test]
fn names_come_from_the_copy() {
    let mut db = Db::new(&[
        ("name", "text"),
        ("who", "user"),
        ("page", "pageLink"),
        ("to", "entryLink"),
    ]);
    let page = db.wiki.page(db.it.space, "Quotes", doc(&["a"]));
    db.it.only(Part::Changes);
    let oak = db.wiki.entry(db.id, 0, &[("name", json!("Oak"))]);
    let cells = [
        ("who", json!([{"accountId": OTHER_ID}])),
        ("page", json!([{"contentId": page.to_string()}])),
        ("to", json!([{"entryId": oak}])),
    ];
    db.wiki.entry(db.id, 9, &cells);
    db.open();
    let texts = ["who", "page", "to"].map(|it| db.texts(it)[1].clone());
    assert_eq!(texts, ["Kim Kindly", "Quotes", "Oak"]);
}
