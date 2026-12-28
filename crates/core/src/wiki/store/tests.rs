use std::{fs, path::PathBuf};

use chrono::NaiveDate;
use rusqlite::types::ValueRef;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{
    layout::{FEATURES, Feature, update},
    *,
};
use crate::{
    edits::new_id,
    wiki::{
        calls::people::{Account, FORMER},
        *,
    },
};

struct Copy {
    _dir: TempDir,
    path: PathBuf,
    key: DbKey,
    store: Store,
}

fn copy() -> Copy {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example-wiki.db");
    let key = DbKey::random().unwrap();
    let store = Store::open(&path, &key).unwrap();
    Copy {
        _dir: dir,
        path,
        key,
        store,
    }
}

/// So many minutes after some moment.
fn at(minutes: i64) -> DateTime<Utc> {
    let start = DateTime::parse_from_rfc3339("2026-12-01T09:00:00.123Z").unwrap();
    start.to_utc() + chrono::Duration::minutes(minutes)
}

fn version(number: u64, minutes: i64) -> Version {
    Version {
        number,
        at: at(minutes),
    }
}

fn page(id: u64, title: &str) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space: 7,
        parent: None,
        position: Some(id as i64),
        title: title.into(),
        status: Life::Current,
        version: Some(version(1, 0)),
        live: false,
        made: Some(at(0)),
        made_by: Some("kim".into()),
        owner: Some("kim".into()),
        changed_by: Some("bob".into()),
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    }
}

fn below(parent: u64, id: u64, title: &str) -> Content {
    Content {
        parent: Some(parent),
        ..page(id, title)
    }
}

fn doc(words: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": words}]}]})
}

fn text(title: &str, words: &str, version: Version) -> Text {
    Text {
        title: title.into(),
        doc: doc(words),
        version: Some(version),
    }
}

fn space(id: u64, name: &str) -> Space {
    Space {
        id,
        key: format!("S{id}"),
        name: name.into(),
        personal: false,
        archived: false,
        description: "".into(),
        home: None,
        categories: None,
        starred: None,
        operations: None,
    }
}

fn comment(id: u64, page: u64, words: &str) -> Comment {
    Comment {
        id,
        page,
        parent: None,
        by: Some("kim".into()),
        at: at(1),
        version: version(1, 1),
        doc: doc(words),
        likes: Some(2),
        liked: None,
        about: Some(About {
            mark: "m1".into(),
            words: "quartz".into(),
            resolved: false,
            by: None,
            at: None,
        }),
    }
}

fn file(id: &str, page: u64, name: &str) -> FileOf {
    FileOf {
        id: id.into(),
        page,
        name: name.into(),
        kind: "image/png".into(),
        media: "0a-1b".into(),
        version: version(1, 1),
        about: Default::default(),
    }
}

fn layer(content: u64, kind: LayerKind, words: &str, minutes: i64) -> Layer {
    Layer {
        content,
        kind,
        on: Some(text("Before", "before", version(1, 0))),
        text: Text {
            version: None,
            ..text("Mine", words, version(1, 0))
        },
        changed: at(minutes),
    }
}

fn add_edit(store: &Store, content: u64, step: &str, state: &str) {
    let sql = "INSERT INTO edit (content, step, data, state, made) VALUES (?1, ?2, '{}', ?3, 0)";
    let content = content as i64;
    store
        .db
        .execute(sql, rusqlite::params![content, step, state])
        .unwrap();
}

fn found(store: &Store, typed: &str) -> Vec<u64> {
    store.words(typed).unwrap().iter().map(|it| it.id).collect()
}

/// Every value in every table, with the table it is in. Texts are unpacked, and the words are
/// only the numbers of their rows, because that table gives nothing else back.
fn everything(store: &Store) -> Vec<(String, String)> {
    let sql = "SELECT name FROM pragma_table_list
               WHERE schema = 'main' AND type IN ('table', 'virtual')";
    let mut tables = store.db.prepare(sql).unwrap();
    let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let mut all = Vec::new();
    for table in tables.map(Result::unwrap) {
        let columns = if table == "words" { "rowid" } else { "*" };
        let sql = format!("SELECT {columns} FROM \"{table}\"");
        let mut query = store.db.prepare(&sql).unwrap();
        let count = query.column_count();
        let mut rows = query.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for column in 0..count {
                let value = match row.get_ref(column).unwrap() {
                    ValueRef::Null => continue,
                    ValueRef::Integer(number) => number.to_string(),
                    ValueRef::Real(number) => number.to_string(),
                    ValueRef::Text(text) => String::from_utf8(text.to_vec()).unwrap(),
                    ValueRef::Blob(bytes) => unpack::<Value>(bytes).unwrap().to_string(),
                };
                all.push((table.clone(), value));
            }
        }
    }
    all
}

/// The tables with one of these in a value.
fn tables_with(store: &Store, any: &[&str]) -> Vec<String> {
    let all = everything(store).into_iter();
    let found = all.filter(|(_, value)| any.iter().any(|it| value.contains(it)));
    let mut tables: Vec<String> = found.map(|(table, _)| table).collect();
    tables.sort();
    tables.dedup();
    tables
}

/// A page with something in every table that is about a page.
fn fill(store: &mut Store, id: u64) {
    let extras = Extras {
        labels: vec!["obsidian".into()],
        ..Extras::default()
    };
    let content = Content {
        extras: Some(extras),
        ..page(id, "Marble")
    };
    store.put_content(&[content]).unwrap();
    let stored = store.put_text(id, &text("Marble", "granite", version(1, 0)));
    assert!(stored.unwrap());
    store
        .put_comments(&[comment(id + 1, id, "basalt")])
        .unwrap();
    store
        .put_files(&[file(&format!("att{id}"), id, "slate.png")])
        .unwrap();
    store.visit(id, at(5)).unwrap();
}

const WORDS_OF_IT: [&str; 7] = [
    "Marble", "granite", "basalt", "slate", "obsidian", "quartz", "551000",
];

#[test]
fn encrypted() {
    let mut it = copy();
    fill(&mut it.store, 551000);
    let mine = layer(551000, LayerKind::Draft, "travertine", 1);
    it.store.put_layers(551000, &[mine]).unwrap();
    let mut names = Vec::new();
    for file in fs::read_dir(it.path.parent().unwrap()).unwrap() {
        let path = file.unwrap().path();
        let bytes = fs::read(&path).unwrap();
        for word in WORDS_OF_IT.iter().chain(&["travertine", "SQLite format"]) {
            let has_it = bytes.windows(word.len()).any(|it| it == word.as_bytes());
            assert!(!has_it, "{word}");
        }
        names.push(path);
    }
    assert!(names.contains(&it.path));
    let other = DbKey::random().unwrap();
    let error = Store::open(&it.path, &other).err();
    assert!(matches!(error, Some(StoreError::WrongKey)));
}

#[test]
fn keeps_everything_after_reopening() {
    let mut it = copy();
    let full = Content {
        extras: Some(Extras {
            emoji: Some("1f600".into()),
            labels: vec!["vat".into()],
            likes: 3,
            liked: Some(true),
            starred: true,
            status: Some(PageStatus {
                name: "In progress".into(),
                colour: "#2684ff".into(),
            }),
            wide: Some(true),
            cover: Some(crate::wiki::Cover {
                id: "f1".into(),
                position: 33.3,
            }),
        }),
        limits: Some(Limits {
            view: Who::default(),
            edit: Who {
                people: vec!["kim".into()],
                groups: vec!["team".into()],
            },
        }),
        contributed: Some(at(3)),
        operations: Some(vec!["update".into()]),
        ..below(1, 2, "Two")
    };
    it.store.put_content(std::slice::from_ref(&full)).unwrap();
    let words = text("Two", "é 日 😀", version(1, 0));
    it.store.put_text(2, &words).unwrap();
    let (one, two) = (comment(8, 2, "Hello"), file("att9", 2, "a.png"));
    it.store.put_comments(std::slice::from_ref(&one)).unwrap();
    it.store.put_files(std::slice::from_ref(&two)).unwrap();
    it.store
        .put_people(&[("kim".into(), "Kim".into()), ("kim".into(), "Kim B".into())])
        .unwrap();
    it.store.put_spaces(&[space(7, "Team")]).unwrap();
    it.store.set_setting("a", "b").unwrap();
    let mine = [
        layer(2, LayerKind::Publish, "one", 1),
        layer(2, LayerKind::Editor, "two", 2),
    ];
    it.store.put_layers(2, &mine).unwrap();
    drop(it.store);

    let store = Store::read_only(&it.path, &it.key).unwrap();
    assert_eq!(store.content(2).unwrap(), Some(full));
    assert_eq!(store.text(2).unwrap(), Some(words));
    assert_eq!(store.comments(2).unwrap(), [one]);
    assert_eq!(store.files(2).unwrap(), [two]);
    assert_eq!(store.person("kim").unwrap().as_deref(), Some("Kim B"));
    assert_eq!(store.person("bob").unwrap(), None);
    assert_eq!(store.spaces().unwrap(), [space(7, "Team")]);
    assert_eq!(store.setting("a").unwrap().as_deref(), Some("b"));
    assert_eq!(store.layers(2).unwrap(), mine);
    let children = store.children(1).unwrap();
    assert_eq!(children.iter().map(|it| it.id).collect::<Vec<_>>(), [2]);
}

#[test]
fn a_screen_only_reads() {
    let mut it = copy();
    let mut screen = Store::read_only(&it.path, &it.key).unwrap();
    assert!(screen.set_setting("a", "b").is_err());
    assert!(screen.put_content(&[page(1, "One")]).is_err());
    // It sees what sync writes later.
    it.store.put_content(&[page(1, "One")]).unwrap();
    assert!(screen.content(1).unwrap().is_some());
    // After signing out it doesn't make a new file.
    let gone = it.path.with_file_name("gone.db");
    assert!(Store::read_only(&gone, &it.key).is_err());
    assert!(!gone.exists());
}

#[test]
fn an_older_text_loses() {
    let mut it = copy();
    let five = Content {
        version: Some(version(5, 50)),
        ..page(1, "Five")
    };
    it.store.put_content(&[five]).unwrap();
    let newest = text("Five", "newest", version(5, 50));
    assert!(it.store.put_text(1, &newest).unwrap());
    let four = Content {
        version: Some(version(4, 40)),
        ..page(1, "Four")
    };
    assert_eq!(it.store.put_content(&[four]).unwrap(), [0; 0]);
    let older = text("Four", "older", version(4, 40));
    assert!(!it.store.put_text(1, &older).unwrap());
    assert_eq!(it.store.text(1).unwrap(), Some(newest));
    assert_eq!(it.store.content(1).unwrap().unwrap().title, "Five");
    assert_eq!(found(&it.store, "newest five"), [1]);
    assert_eq!(found(&it.store, "older"), [0; 0]);
    assert_eq!(found(&it.store, "four"), [0; 0]);
}

#[test]
fn version_deleted_then_edited() {
    let mut it = copy();
    let put = |store: &mut Store, number, minutes, words: &str| {
        let version = version(number, minutes);
        let content = Content {
            version: Some(version),
            ..page(1, "Page")
        };
        let changed = !store.put_content(&[content]).unwrap().is_empty();
        let stored = store.put_text(1, &text("Page", words, version)).unwrap();
        (changed, stored)
    };
    assert_eq!(put(&mut it.store, 5, 50, "first"), (true, true));
    // Someone deletes version 2.
    assert_eq!(put(&mut it.store, 4, 50, "first"), (true, true));
    assert_eq!(
        it.store.text(1).unwrap().unwrap().version.unwrap().number,
        4
    );
    assert_eq!(put(&mut it.store, 5, 60, "second"), (true, true));
    assert_eq!(found(&it.store, "second"), [1]);
    assert_eq!(found(&it.store, "first"), [0; 0]);
}

/// A comment puts its mark in the text without a new version.
#[test]
fn same_version_with_another_text() {
    let mut it = copy();
    it.store.put_content(&[page(1, "Page")]).unwrap();
    it.store
        .put_text(1, &text("Page", "a", version(1, 0)))
        .unwrap();
    let marked = text("Page", "b", version(1, 0));
    assert!(it.store.put_text(1, &marked).unwrap());
    assert_eq!(it.store.text(1).unwrap(), Some(marked));
}

#[test]
fn unknown_keeps_what_is_there() {
    let mut it = copy();
    let extras = Extras {
        labels: vec!["vat".into()],
        likes: 4,
        ..Extras::default()
    };
    let known = Content {
        extras: Some(extras.clone()),
        limits: Some(Limits::default()),
        operations: Some(vec![]),
        contributed: Some(at(2)),
        ..page(1, "Page")
    };
    it.store.put_content(std::slice::from_ref(&known)).unwrap();
    // The list of all pages doesn't have them.
    assert_eq!(it.store.put_content(&[page(1, "Page")]).unwrap(), [0; 0]);
    let moved = below(9, 1, "Page");
    assert_eq!(it.store.put_content(&[moved]).unwrap(), [1]);
    let now = it.store.content(1).unwrap().unwrap();
    assert_eq!((now.parent, now.extras), (Some(9), Some(extras)));
    assert_eq!(now.limits, known.limits);
    assert_eq!(found(&it.store, "vat"), [1]);
    let none_left = Content {
        extras: Some(Extras::default()),
        ..page(1, "Page")
    };
    assert_eq!(it.store.put_content(&[none_left]).unwrap(), [1]);
    assert_eq!(found(&it.store, "vat"), [0; 0]);

    let starred = Space {
        starred: Some(true),
        categories: Some(vec!["a".into()]),
        ..space(7, "Team")
    };
    it.store.put_spaces(std::slice::from_ref(&starred)).unwrap();
    assert_eq!(it.store.put_spaces(&[space(7, "Team")]).unwrap(), [0; 0]);
    assert_eq!(it.store.space(7).unwrap(), Some(starred));

    let quiet = Comment {
        likes: None,
        ..comment(5, 1, "Hi")
    };
    it.store.put_comments(&[comment(5, 1, "Hi")]).unwrap();
    it.store.put_comments(&[quiet]).unwrap();
    assert_eq!(it.store.comments(1).unwrap()[0].likes, Some(2));
}

#[test]
fn removing_takes_everything() {
    let mut it = copy();
    fill(&mut it.store, 551000);
    let tables = tables_with(&it.store, &WORDS_OF_IT);
    for table in ["content", "text", "words", "visit", "comment", "file"] {
        assert!(tables.contains(&table.into()), "{table} is empty");
    }
    // This one stays.
    it.store.put_content(&[page(2, "Other")]).unwrap();
    it.store
        .put_text(2, &text("Other", "rest", version(1, 0)))
        .unwrap();
    let draft = layer(551000, LayerKind::Draft, "granite of mine", 1);
    it.store.put_layers(551000, &[draft]).unwrap();
    it.store
        .set_half_comment(551000, "new", Some(&doc("basalt?")))
        .unwrap();
    add_edit(&it.store, 551000, "label", "waiting");

    it.store.remove(&[551000]).unwrap();
    let left = tables_with(&it.store, &WORDS_OF_IT);
    // Only the id, so that nothing old is news when it comes back.
    assert_eq!(left, ["edit", "half_comment", "layer", "notice_gone"]);
    for word in WORDS_OF_IT {
        assert_eq!(found(&it.store, word), [0; 0], "{word}");
    }
    assert_eq!(found(&it.store, "rest"), [2]);
    assert_eq!(it.store.content(551000).unwrap(), None);
    assert_eq!(it.store.unsent().unwrap().len(), 3);

    // An answer that was on its way doesn't bring anything back.
    let late = text("Marble", "granite", version(2, 9));
    assert!(!it.store.put_text(551000, &late).unwrap());
    it.store.put_comments(&[comment(3, 551000, "a")]).unwrap();
    it.store.put_files(&[file("att3", 551000, "a")]).unwrap();
    it.store.visit(551000, at(9)).unwrap();
    assert_eq!(tables_with(&it.store, &WORDS_OF_IT), left);
}

/// Each table that has the id of a content either forgets it or keeps it on purpose. A new table
/// of a later feature makes this fail when it does neither.
#[test]
fn every_table_forgets() {
    let it = copy();
    let sql = "SELECT t.name, c.name FROM pragma_table_list t, pragma_table_info(t.name) c
               WHERE t.schema = 'main' AND t.type = 'table'";
    let mut columns = it.store.db.prepare(sql).unwrap();
    let columns = columns.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    let columns: Vec<(String, String)> = columns.unwrap().map(Result::unwrap).collect();
    let points = columns
        .iter()
        .filter(|(_, column)| ["content", "page"].contains(&&**column));
    for (table, _) in points {
        let start = format!("DELETE FROM {table} ");
        let mut forgets = FEATURES.iter().flat_map(|it| it.forget);
        let mut mine = FEATURES.iter().flat_map(|it| it.mine);
        let is_known = forgets.any(|sql| sql.starts_with(&start))
            || mine.any(|(name, rows)| name == table && *rows == "1");
        assert!(is_known, "{table} keeps content that is gone");
    }
    // `content` goes through the ids of what is in the space.
    let of_spaces = columns
        .iter()
        .filter(|(table, column)| column == "space" && table != "content");
    for table in of_spaces.map(|it| &*it.0).chain(["space"]) {
        let start = format!("DELETE FROM {table} ");
        let mut forgets = FEATURES.iter().flat_map(|it| it.forget_spaces);
        let is_known = forgets.any(|sql| sql.starts_with(&start));
        assert!(is_known, "{table} keeps spaces that are gone");
    }
}

#[test]
fn finds_a_title() {
    let mut it = copy();
    let titled = |id, title: &str, status| Content {
        status,
        ..page(id, title)
    };
    let blog = Content {
        kind: Kind::Blog,
        ..page(5, "Café")
    };
    let all = [
        titled(1, "cafe", Life::Archived),
        titled(2, "Café", Life::Trashed),
        titled(3, "CAFÉ", Life::Current),
        blog,
    ];
    it.store.put_content(&all).unwrap();
    let find = |title: &str, day: Option<u32>| {
        let day = day.map(|day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap());
        it.store.find_title(7, title, day).unwrap()
    };
    // The same one first, then one that people use now.
    assert_eq!(find("cafe", None), Some(1));
    assert_eq!(find("Cafe", None), Some(3));
    assert_eq!(find("tea", None), None);
    assert_eq!(find("Cafe", Some(2)), Some(5));
    assert_eq!(find("Cafe", Some(9)), None);
    assert_eq!(it.store.find_title(8, "cafe", None).unwrap(), None);
}

#[test]
fn space_goes() {
    let mut it = copy();
    let name = "Marble team";
    let gone = Space {
        id: 551000,
        key: "GRANITE".into(),
        categories: Some(vec!["slate".into()]),
        ..space(551000, name)
    };
    it.store.put_spaces(&[gone, space(7, "Other")]).unwrap();
    fill(&mut it.store, 40);
    let inside = Content {
        space: 551000,
        ..it.store.content(40).unwrap().unwrap()
    };
    it.store.put_content(&[inside, page(2, "Stays")]).unwrap();
    it.store.remove_spaces(&[551000]).unwrap();
    let words = [&WORDS_OF_IT[..], &["GRANITE", "att40"]].concat();
    assert_eq!(tables_with(&it.store, &words), [""; 0]);
    assert_eq!(found(&it.store, "granite"), [0; 0]);
    assert_eq!(it.store.spaces().unwrap(), [space(7, "Other")]);
    assert!(it.store.content(2).unwrap().is_some());
}

#[test]
fn a_new_page_outlives_its_space() {
    let mut it = copy();
    let new = Content {
        status: Life::Draft,
        version: None,
        ..below(1, new_id(), "Brand new")
    };
    it.store
        .put_content(&[page(1, "Old"), new.clone()])
        .unwrap();
    let draft = [layer(new.id, LayerKind::Draft, "words", 1)];
    it.store.put_layers(new.id, &draft).unwrap();
    it.store.remove_spaces(&[7]).unwrap();
    assert_eq!(it.store.content(1).unwrap(), None);
    assert_eq!(it.store.content(new.id).unwrap(), Some(new.clone()));
    assert_eq!(found(&it.store, "brand"), [new.id]);
    assert_eq!(it.store.layers(new.id).unwrap(), draft);
    // Throwing the page away does take it.
    it.store.remove(&[new.id]).unwrap();
    assert_eq!(it.store.content(new.id).unwrap(), None);
}

/// Sync and the screen open the file of a new account at the same moment.
#[test]
fn two_open_a_new_file_at_once() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let (path, key) = (dir.path().join("a.db"), DbKey::random().unwrap());
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    Store::open(&path, &key).unwrap();
                    // The one of Jira does it the same way.
                    crate::store::Store::open(&path.with_file_name("b.db"), &key).unwrap();
                });
            }
        });
    }
}

/// Many texts at once come without the names in their mentions.
#[test]
fn mention_without_a_name() {
    let mut it = copy();
    it.store.put_content(&[page(1, "Leave")]).unwrap();
    let mention = |id: &str, text: &str| {
        let attrs = json!({"id": id, "text": text});
        json!({"type": "mention", "attrs": attrs})
    };
    let line = json!([mention("kim", ""), mention("x", ""), mention("bo", "@Bo B")]);
    let line = json!({"type": "paragraph", "content": line});
    let cell = json!({"type": "panel", "content": [line]});
    let text = Text {
        doc: json!({"type": "doc", "content": [cell]}),
        ..text("Leave", "", version(1, 1))
    };
    assert!(it.store.put_text(1, &text).unwrap());
    // They can come in after the text.
    let people = [("kim".into(), "Kim".into()), ("bo".into(), "Bo".into())];
    it.store.put_people(&people).unwrap();
    let doc = it.store.text(1).unwrap().unwrap().doc;
    let line = &doc["content"][0]["content"][0]["content"];
    let name = |at: usize| line[at]["attrs"]["text"].as_str().unwrap();
    assert_eq!([name(0), name(1), name(2)], ["@Kim", "", "@Bo B"]);
}

#[test]
fn names_of_accounts() {
    let mut it = copy();
    let account = |id: &str, name: &str| Account {
        id: id.into(),
        name: name.into(),
        is_app: false,
        is_missing: false,
    };
    let missing = |id: &str| Account {
        is_missing: true,
        ..account(id, FORMER)
    };
    let kim = [("kim".into(), "Kim".into()), ("bo".into(), "Bo".into())];
    it.store.put_people(&kim).unwrap();
    assert_eq!(it.store.half_known_people().unwrap().len(), 2);
    let chat = Account {
        is_app: true,
        ..account("chat", "Chat")
    };
    let all = [missing("kim"), account("bo", FORMER), missing("x"), chat];
    // Before and after sync stores them.
    let name = |id: &str, name: &str| (id.to_string(), name.to_string());
    let wanted = [
        name("kim", "Kim"),
        name("bo", FORMER),
        name("x", FORMER),
        name("chat", "Chat"),
    ];
    assert_eq!(it.store.names_of(&all).unwrap(), wanted);
    it.store.put_accounts(&all).unwrap();
    assert_eq!(it.store.names_of(&all).unwrap(), wanted);
    let name = |id: &str| it.store.person(id).unwrap().unwrap();
    // Left out says nothing about the name, and closed does.
    assert_eq!((name("kim"), name("bo")), ("Kim".into(), FORMER.into()));
    assert_eq!((name("x"), name("chat")), (FORMER.into(), "Chat".into()));
    assert_eq!(it.store.apps().unwrap(), ["chat".to_string()].into());
    assert!(it.store.half_known_people().unwrap().is_empty());
}

#[test]
fn steps_by_name() {
    const fn feature(steps: &'static [(&'static str, &'static str)]) -> Feature {
        Feature {
            steps,
            forget: &[],
            forget_spaces: &[],
            mine: &[],
        }
    }
    const A: (&str, &str) = ("a1", "CREATE TABLE a (x);");
    const B: (&str, &str) = ("b1", "CREATE TABLE b (x);");
    const OLD: [Feature; 2] = [feature(&[A]), feature(&[B])];
    const NEW: [Feature; 2] = [
        feature(&[A, ("a2", "ALTER TABLE a ADD COLUMN y;")]),
        feature(&[B, ("b2", "ALTER TABLE b ADD COLUMN y;")]),
    ];
    let columns = |db: &Connection| -> i64 {
        let sql = "SELECT (SELECT count(*) FROM pragma_table_info('a'))
                       + (SELECT count(*) FROM pragma_table_info('b'))";
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    // Neither, or only the one of the other feature.
    for first in [None, Some(0), Some(1)] {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut db = key.connect(&dir.path().join("a.db")).unwrap();
        update(&mut db, &OLD).unwrap();
        db.execute("INSERT INTO a VALUES (1)", []).unwrap();
        match first {
            Some(0) => update(&mut db, &[NEW[0], OLD[1]]).unwrap(),
            Some(_) => update(&mut db, &[OLD[0], NEW[1]]).unwrap(),
            None => {}
        }
        for _ in 0..2 {
            update(&mut db, &NEW).unwrap();
            assert_eq!(columns(&db), 4);
        }
        // What it was before the last change, with what was written until then.
        let old = key.connect(&dir.path().join("a.db-before-update")).unwrap();
        assert_eq!(columns(&old), if first.is_some() { 3 } else { 2 });
        let kept: i64 = old
            .query_row("SELECT x FROM a", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 1);
        let kept: i64 = db
            .query_row("SELECT x FROM a", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 1);
        // An older Jirst leaves the file of a newer one alone.
        let error = update(&mut db, &OLD);
        assert!(matches!(error, Err(StoreError::NewerLayout)));
    }
    // Sync and the screen do it at the same moment. A copy that is there is a whole one.
    for _ in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let (path, key) = (dir.path().join("a.db"), DbKey::random().unwrap());
        let connect = |path: &std::path::Path| {
            let mut db = key.connect(path).unwrap();
            crate::store::wait_for_others(&mut db).unwrap();
            db
        };
        update(&mut connect(&path), &OLD).unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    update(&mut connect(&path), &NEW).unwrap();
                });
            }
        });
        assert_eq!(columns(&connect(&path)), 4);
        let old = dir.path().join("a.db-before-update");
        assert!(!old.exists() || columns(&connect(&old)) == 2);
    }

    // On a full disk the copy makes room for the change. Here there is no room for that either.
    let dir = tempfile::tempdir().unwrap();
    let mut db = DbKey::random()
        .unwrap()
        .connect(&dir.path().join("a.db"))
        .unwrap();
    update(&mut db, &OLD).unwrap();
    let pages: i64 = db
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    db.pragma_update(None, "max_page_count", pages).unwrap();
    const BIG: (&str, &str) = ("b2", "CREATE TABLE c AS SELECT zeroblob(100000) AS x;");
    let error = update(&mut db, &[OLD[0], feature(&[B, BIG])]);
    assert!(matches!(error, Err(StoreError::Sqlite(_))), "{error:?}");
    assert!(!dir.path().join("a.db-before-update").exists());
    update(&mut db, &OLD).unwrap();

    let names = || FEATURES.iter().flat_map(|it| it.steps).map(|it| it.0);
    let different: std::collections::HashSet<_> = names().collect();
    assert_eq!(different.len(), names().count(), "two steps have one name");
}

#[test]
fn copy_again_keeps_drafts() {
    let mut it = copy();
    fill(&mut it.store, 551000);
    let new = Content {
        status: Life::Draft,
        version: None,
        ..below(551000, new_id(), "Brand new")
    };
    it.store.put_content(std::slice::from_ref(&new)).unwrap();
    it.store.put_spaces(&[space(7, "Team")]).unwrap();
    it.store.set_setting("sync.first_copy_done", "yes").unwrap();
    let one = [layer(551000, LayerKind::Draft, "one", 1)];
    let two = [layer(new.id, LayerKind::Draft, "two", 2)];
    it.store.put_layers(551000, &one).unwrap();
    it.store.put_layers(new.id, &two).unwrap();
    it.store
        .set_half_comment(551000, "new", Some(&doc("half")))
        .unwrap();
    add_edit(&it.store, 551000, "label", "waiting");

    it.store.copy_again().unwrap();
    assert_eq!(it.store.layers(551000).unwrap(), one);
    assert_eq!(it.store.layers(new.id).unwrap(), two);
    assert_eq!(it.store.unsent().unwrap().len(), 4);
    // Where the new page goes is only known here.
    assert_eq!(it.store.content(new.id).unwrap(), Some(new.clone()));
    assert_eq!(found(&it.store, "brand"), [new.id]);
    assert_eq!(it.store.content(551000).unwrap(), None);
    assert_eq!(it.store.spaces().unwrap(), []);
    assert_eq!(it.store.setting("sync.first_copy_done").unwrap(), None);
    assert_eq!(found(&it.store, "granite"), [0; 0]);
    let mut tables: Vec<String> = everything(&it.store).into_iter().map(|it| it.0).collect();
    tables.sort();
    tables.dedup();
    let kept = ["content", "edit", "half_comment", "layer", "layout"];
    let kept = [&kept[..], &["sqlite_schema", "sqlite_sequence", "words"]].concat();
    assert_eq!(tables, kept);

    // It is still a copy that works.
    drop(it.store);
    let mut store = Store::open(&it.path, &it.key).unwrap();
    fill(&mut store, 551000);
    assert_eq!(found(&store, "granite"), [551000]);
}

#[test]
fn unsent_names_and_counts() {
    let mut it = copy();
    let counts = |store: &Store| -> Vec<(u64, Option<String>)> {
        let all = store.unsent().unwrap().into_iter();
        all.map(|it| (it.content, it.title)).collect()
    };
    assert_eq!(counts(&it.store), []);
    it.store.put_content(&[page(1, "One")]).unwrap();
    use LayerKind::*;
    let layers = [Publish, Done, Draft, Editor].map(|kind| layer(1, kind, "x", 1));
    it.store.put_layers(1, &layers).unwrap();
    // The edit of the publish that waits is the same thing.
    add_edit(&it.store, 1, "publish", "waiting");
    add_edit(&it.store, 1, "label", "sent");
    assert_eq!(counts(&it.store), vec![(1, Some("Mine".into())); 4]);

    it.store.put_layers(1, &[]).unwrap();
    assert_eq!(counts(&it.store), [(1, Some("One".into()))]);
    for state in ["sending", "refused", "conflict", "unsure"] {
        add_edit(&it.store, 1, "label", state);
    }
    it.store
        .set_half_comment(3, "new", Some(&doc("half")))
        .unwrap();
    let all = counts(&it.store);
    assert_eq!((all.len(), all.last()), (6, Some(&(3, None))));
    it.store.set_half_comment(3, "new", None).unwrap();
    assert_eq!(counts(&it.store).len(), 5);
}

#[test]
fn unsent_tells_changes_apart() {
    let mut it = copy();
    use LayerKind::*;
    let mut what = |layers: &[Layer]| -> Vec<String> {
        it.store.put_layers(1, layers).unwrap();
        let all = it.store.unsent().unwrap().into_iter();
        all.map(|it| it.what).collect()
    };
    let editor = what(&[layer(1, Editor, "a", 1)]);
    // Closing the editor makes it the draft, a little later.
    assert_eq!(what(&[layer(1, Draft, "a", 2)]), editor);
    assert_ne!(what(&[layer(1, Editor, "b", 1)]), editor);
    what(&[]);
    let comment = |store: &mut Store, place: &str, words: &str| {
        let doc = doc(words);
        store.set_half_comment(1, place, Some(&doc)).unwrap();
        let what = store.unsent().unwrap().remove(0).what;
        store.set_half_comment(1, place, None).unwrap();
        what
    };
    let one = comment(&mut it.store, "new", "a");
    assert_eq!(comment(&mut it.store, "new", "a"), one);
    assert_ne!(comment(&mut it.store, "new", "b"), one);
    assert_ne!(comment(&mut it.store, "reply 1", "a"), one);
    add_edit(&it.store, 1, "label", "waiting");
    add_edit(&it.store, 1, "label", "waiting");
    let edits = it.store.unsent().unwrap();
    assert_ne!(edits[0].what, edits[1].what);
}

#[test]
fn drafts_are_what_is_not_published() {
    let mut it = copy();
    use LayerKind::*;
    it.store
        .put_layers(1, &[layer(1, Publish, "goes by itself", 9)])
        .unwrap();
    let two = [layer(2, Publish, "a", 1), layer(2, Draft, "b", 2)];
    it.store.put_layers(2, &two).unwrap();
    let three = [layer(3, Draft, "c", 3), layer(3, Editor, "d", 4)];
    it.store.put_layers(3, &three).unwrap();
    let new = Layer {
        on: None,
        ..layer(4, Editor, "e", 1)
    };
    it.store.put_layers(4, std::slice::from_ref(&new)).unwrap();
    let [_, second] = two;
    let [_, third] = three;
    let all = [third, second, new].map(|it| Unpublished {
        content: it.content,
        title: it.text.title.clone(),
        changed: it.changed,
        text: Some(it.text),
    });
    assert_eq!(it.store.drafts().unwrap(), all);

    let sql = "UPDATE layer SET text = x'00' WHERE content = 3";
    it.store.db.execute(sql, []).unwrap();
    let [mut third, second, new] = all;
    third.text = None;
    assert_eq!(it.store.drafts().unwrap(), [third, second, new]);
    assert!(it.store.layers(3).is_err());
}

fn shape(nodes: &[Node]) -> Vec<(u64, usize)> {
    nodes.iter().map(|it| (it.id, it.level)).collect()
}

#[test]
fn tree_in_order() {
    let mut it = copy();
    let at = |position, content: Content| Content {
        position,
        ..content
    };
    let all = [
        at(Some(2), page(1, "Second")),
        at(Some(1), page(2, "First")),
        at(None, below(1, 3, "Without a place")),
        at(Some(-5), below(1, 4, "Child")),
        at(Some(0), below(4, 5, "Grandchild")),
        Content {
            kind: Kind::Blog,
            ..page(6, "Post")
        },
        Content {
            status: Life::Trashed,
            ..page(7, "Trash")
        },
        Content {
            status: Life::Archived,
            ..page(8, "b")
        },
        Content {
            status: Life::Archived,
            ..below(1, 9, "Á")
        },
        Content {
            space: 8,
            ..page(10, "Elsewhere")
        },
    ];
    it.store.put_content(&all).unwrap();
    let tree = it.store.tree(7).unwrap();
    let rows = [(2, 0), (1, 0), (4, 1), (5, 2), (3, 1)];
    assert_eq!(shape(&tree.rows), rows);
    assert_eq!(shape(&tree.other), []);
    assert_eq!(shape(&tree.archived), [(9, 0), (8, 0)]);
    let trashed = Content {
        status: Life::Trashed,
        ..below(1, 11, "Trash")
    };
    it.store.put_content(&[trashed]).unwrap();
    let children = it.store.children(1).unwrap();
    assert_eq!(children.iter().map(|it| it.id).collect::<Vec<_>>(), [4, 3]);
}

#[test]
fn tree_shows_locks() {
    let mut it = copy();
    let kim = Who {
        people: vec!["kim".into()],
        groups: vec![],
    };
    let team = Who {
        people: vec![],
        groups: vec!["team".into()],
    };
    let limits = [(None, None), (None, Some(kim)), (Some(team), None)];
    let limits = limits.map(|(view, edit)| Limits {
        view: view.unwrap_or_default(),
        edit: edit.unwrap_or_default(),
    });
    let mut all = vec![page(1, "One")];
    all.extend(limits.into_iter().zip(2..).map(|(limits, id)| Content {
        limits: Some(limits),
        extras: Some(Extras {
            emoji: Some("1f4a1".into()),
            ..Extras::default()
        }),
        ..page(id, "More")
    }));
    it.store.put_content(&all).unwrap();
    let rows = it.store.tree(7).unwrap().rows;
    let locks: Vec<Lock> = rows.iter().map(|it| it.lock).collect();
    use Lock::*;
    assert_eq!(locks, [Unknown, Open, ForEditing, ForSeeing]);
    assert_eq!(rows[0].emoji, None);
    assert_eq!(rows[1].emoji.as_deref(), Some("1f4a1"));
    assert_eq!(rows[1].changed, Some(at(0)));
}

#[test]
fn parent_out_of_sight() {
    let mut it = copy();
    let all = [
        page(1, "Top"),
        below(99, 2, "Below a restricted page"),
        below(2, 3, "Below that"),
    ];
    it.store.put_content(&all).unwrap();
    let tree = it.store.tree(7).unwrap();
    assert_eq!(shape(&tree.rows), [(1, 0)]);
    assert_eq!(shape(&tree.other), [(2, 0), (3, 1)]);
    // A page that goes leaves what was below it in the tree.
    it.store.remove(&[2]).unwrap();
    assert_eq!(shape(&it.store.tree(7).unwrap().other), [(3, 0)]);
}

#[test]
fn loop_in_the_tree() {
    let mut it = copy();
    let all = [
        page(1, "Top"),
        below(3, 2, "One"),
        below(2, 3, "Other"),
        below(3, 4, "Below the loop"),
        below(5, 5, "Its own parent"),
    ];
    it.store.put_content(&all).unwrap();
    let tree = it.store.tree(7).unwrap();
    assert_eq!(shape(&tree.rows), [(1, 0)]);
    assert_eq!(shape(&tree.other), [(2, 0), (3, 1), (4, 2), (5, 0)]);
}

#[test]
fn very_deep_tree() {
    let mut it = copy();
    let all: Vec<Content> = (1..=20_000)
        .map(|id| Content {
            parent: (id > 1).then(|| id - 1),
            ..page(id, "Deep")
        })
        .collect();
    it.store.put_content(&all).unwrap();
    let rows = it.store.tree(7).unwrap().rows;
    assert_eq!((rows.len(), rows[19_999].level), (20_000, 19_999));
}

#[test]
fn finds_words() {
    let mut it = copy();
    let extras = Extras {
        labels: vec!["finance".into()],
        ..Extras::default()
    };
    let labelled = Content {
        extras: Some(extras),
        ..page(3, "Notes")
    };
    let all = [page(1, "Lunch"), page(2, "Café Rounding"), labelled];
    it.store.put_content(&all).unwrap();
    let texts = [
        (
            1,
            text("Lunch", "At the cafe, rounding down", version(1, 0)),
        ),
        (3, text("Notes", "Nothing", version(1, 0))),
        (9, text("Not here", "cafe", version(1, 0))),
    ];
    assert_eq!(it.store.put_texts(&texts).unwrap(), [1, 3]);
    // The title counts for more than the text.
    assert_eq!(found(&it.store, "cafe"), [2, 1]);
    assert_eq!(found(&it.store, "CAFÉ round"), [2, 1]);
    assert_eq!(found(&it.store, "\"rounding down\""), [1]);
    assert_eq!(found(&it.store, "\"down rounding\""), [0; 0]);
    assert_eq!(found(&it.store, "finance"), [3]);
    for strange in ["", "\"", "*", "(", "a:b", "-", "title:x"] {
        assert_eq!(found(&it.store, strange), [0; 0], "{strange}");
    }
    // A word like any other, here the start of "Notes".
    assert_eq!(found(&it.store, "NOT"), [3]);
    // Another title keeps the words of the text.
    let renamed = Content {
        version: Some(version(2, 1)),
        ..page(1, "Dinner")
    };
    it.store.put_content(&[renamed]).unwrap();
    assert_eq!(found(&it.store, "dinner rounding"), [1]);
    assert_eq!(found(&it.store, "lunch"), [0; 0]);
    // A text can come before the list with its title.
    let newer = text("Supper", "rounding", version(3, 2));
    it.store.put_text(1, &newer).unwrap();
    assert_eq!(found(&it.store, "supper"), [1]);
    assert_eq!(found(&it.store, "dinner"), [0; 0]);
}

#[test]
fn common_words_put_titles_first() {
    let mut it = copy();
    let all: Vec<Content> = (1..=1_200)
        .map(|id| page(id, if id == 600 { "Granite" } else { "Page" }))
        .collect();
    it.store.put_content(&all).unwrap();
    let texts: Vec<(u64, Text)> = (1..=1_200)
        .map(|id| (id, text("Page", "granite", version(1, -1))))
        .collect();
    it.store.put_texts(&texts).unwrap();
    let found = found(&it.store, "granite");
    assert_eq!(found.len(), 1_200);
    assert_eq!(found[..3], [600, 1_200, 1_199]);
}

#[test]
fn visits_last_first() {
    let mut it = copy();
    let all = [page(1, "a"), page(2, "b"), page(3, "c")];
    it.store.put_content(&all).unwrap();
    for (id, minute) in [(1, 1), (2, 2), (3, 3), (1, 4), (2, 1)] {
        it.store.visit(id, at(minute)).unwrap();
    }
    let all = [(1, at(4)), (3, at(3)), (2, at(2))];
    assert_eq!(it.store.visits().unwrap(), all);
}

#[test]
fn older_comment_and_file_lose() {
    let mut it = copy();
    it.store.put_content(&[page(1, "Page")]).unwrap();
    let edited = Comment {
        version: version(2, 9),
        ..comment(5, 1, "new")
    };
    it.store
        .put_comments(std::slice::from_ref(&edited))
        .unwrap();
    it.store.put_comments(&[comment(5, 1, "old")]).unwrap();
    assert_eq!(
        it.store.comments(1).unwrap()[..],
        *std::slice::from_ref(&edited)
    );
    // Resolving leaves the version as it was.
    let mut resolved = edited;
    resolved.about.as_mut().unwrap().resolved = true;
    it.store
        .put_comments(std::slice::from_ref(&resolved))
        .unwrap();
    assert_eq!(it.store.comments(1).unwrap(), [resolved]);
    it.store.remove_comments(&[5]).unwrap();
    assert_eq!(it.store.comments(1).unwrap(), []);

    let newer = FileOf {
        version: version(2, 9),
        ..file("att1", 1, "new.png")
    };
    it.store.put_files(std::slice::from_ref(&newer)).unwrap();
    it.store.put_files(&[file("att1", 1, "old.png")]).unwrap();
    assert_eq!(it.store.files(1).unwrap(), [newer]);
    it.store.remove_files(&["att1".into()]).unwrap();
    assert_eq!(it.store.files(1).unwrap(), []);
}

/// A damaged row is an error, never an empty page, and the next answer of Confluence mends it.
#[test]
fn damaged_is_not_empty() {
    let mut it = copy();
    fill(&mut it.store, 1);
    let sql = "UPDATE content SET data = '{'; UPDATE text SET doc = x'00';";
    it.store.db.execute_batch(sql).unwrap();
    assert!(matches!(it.store.content(1), Err(StoreError::Damaged)));
    assert!(matches!(it.store.text(1), Err(StoreError::Damaged)));
    // The page comes first. Then its text is missing instead of damaged, so sync asks for it.
    assert_eq!(it.store.put_content(&[page(1, "Page")]).unwrap(), [1]);
    assert_eq!(it.store.text(1).unwrap(), None);
    let text = text("Page", "whole", version(1, 0));
    assert_eq!(it.store.put_texts(&[(1, text)]).unwrap(), [1]);
    assert!(it.store.content(1).unwrap().is_some());
    assert!(it.store.text(1).unwrap().is_some());
}

/// A table of a later feature that has the id of a content also gets the real one of a new page,
/// or it is here with the reason why it doesn't.
#[test]
fn new_content_is_everywhere() {
    // Only of what Confluence has. The layers go together, because their places would clash.
    let others = [
        "comment",
        "comments_read",
        // A database is made in the browser.
        "database_copy",
        "made_entry",
        "file",
        "macro_result",
        // Only of texts that Confluence has.
        "part",
        "task",
        "text",
        "text_again",
        "layer",
    ];
    let it = copy();
    let sql = "SELECT t.name, c.name FROM pragma_table_list t, pragma_table_info(t.name) c
               WHERE t.schema = 'main' AND t.type = 'table'";
    let mut columns = it.store.db.prepare(sql).unwrap();
    let columns = columns.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    let columns: Vec<(String, String)> = columns.unwrap().map(Result::unwrap).collect();
    for (table, column) in &columns {
        let points = ["content", "page"].contains(&&**column);
        let is_known = new::TEMPORARY.contains(&(table, column)) || others.contains(&&**table);
        assert!(!points || is_known, "{table} keeps a temporary id");
    }
}

/// Undo leaves what someone moved again, and only that.
#[test]
fn moved_since() {
    use crate::wiki::edits::Target;
    let mut it = copy();
    let to = |parent| Target {
        space: page(1, "").space,
        parent: Some(parent),
        before: None,
    };
    let folder = new_id();
    let all = [page(1, "Old"), page(2, "Other"), page(folder, "Folder")];
    it.store.put_content(&all).unwrap();
    let put = |it: &mut Copy, parent| {
        it.store.put_content(&[below(parent, 7, "Moved")]).unwrap();
    };
    let is_moved = |it: &Copy| {
        let moved = it.store.moved_since(&[(7, to(1))], &[(7, to(folder))]);
        moved.unwrap().contains(&7)
    };
    put(&mut it, folder);
    assert!(!is_moved(&it));
    put(&mut it, 2);
    assert!(is_moved(&it));
    // Confluence refused it, so it is back.
    put(&mut it, 1);
    assert!(!is_moved(&it));
    // The folder has its real id by now.
    let change = it.store.change().unwrap();
    new::take_real_id(&change, folder, &page(9, "Folder")).unwrap();
    change.commit().unwrap();
    put(&mut it, 9);
    assert!(!is_moved(&it));
    put(&mut it, 2);
    assert!(is_moved(&it));
    // The folder is gone, and what was in it went up.
    let gone = Content {
        status: Life::Trashed,
        ..page(9, "Folder")
    };
    it.store.put_content(&[gone]).unwrap();
    assert!(!is_moved(&it));
}

#[test]
fn real_id_takes_over() {
    let mut it = copy();
    let was = new_id();
    let new = Content {
        status: Life::Draft,
        version: None,
        ..page(was, "New")
    };
    it.store
        .put_content(&[new, below(was, 5, "Child")])
        .unwrap();
    add_edit(&it.store, was, "label", "waiting");
    it.store
        .set_half_comment(was, "new", Some(&doc("x")))
        .unwrap();
    it.store.visit(was, at(1)).unwrap();
    let layers = [layer(was, LayerKind::Draft, "x", 1)];
    it.store.put_layers(was, &layers).unwrap();
    // The page came with the changes already, and someone opened it.
    it.store.put_content(&[page(9, "New")]).unwrap();
    it.store.visit(9, at(0)).unwrap();
    it.store.put_files(&[file("att9", 9, "a")]).unwrap();
    it.store.put_comments(&[comment(3, 9, "a")]).unwrap();
    let change = it.store.change().unwrap();
    new::take_real_id(&change, was, &page(9, "New")).unwrap();
    change.commit().unwrap();

    let left = everything(&it.store).into_iter();
    let left: Vec<_> = left
        .filter(|(table, row)| table != "made" && row.contains(&was.to_string()))
        .collect();
    assert_eq!(left, []);
    // Whoever still has the old one finds and writes the same.
    for id in [was, 9] {
        assert_eq!(it.store.content(id).unwrap().unwrap().id, 9);
        assert_eq!(it.store.layers(id).unwrap().len(), 1);
        assert!(it.store.half_comment(id, "new").unwrap().is_some());
        assert_eq!(it.store.files(id).unwrap().len(), 1);
        assert_eq!(it.store.comments(id).unwrap().len(), 1);
    }
    it.store.put_layers(was, &[]).unwrap();
    assert_eq!(it.store.layers(9).unwrap(), []);
    assert_eq!(it.store.content(5).unwrap().unwrap().parent, Some(9));
    assert_eq!(it.store.edits().unwrap()[0].content, 9);
    it.store.copy_again().unwrap();
    assert_eq!(it.store.real_id(was).unwrap(), 9);
}

fn post(id: u64, minutes: i64) -> Content {
    Content {
        kind: Kind::Blog,
        made: Some(at(minutes)),
        ..page(id, &format!("Post {id}"))
    }
}

#[test]
fn newest_post_first() {
    let mut store = copy().store;
    let with = |id, status| Content {
        status,
        ..post(id, 9)
    };
    let all = [
        post(1, 5),
        post(2, 7),
        Content {
            made: None,
            made_by: None,
            ..post(3, 0)
        },
        page(4, "A page"),
        with(5, Life::Draft),
        with(6, Life::Archived),
        with(7, Life::Trashed),
        Content {
            space: 8,
            ..post(8, 1)
        },
        post(9, 6),
        post(10, 6),
    ];
    store.put_content(&all).unwrap();
    store.put_people(&[("kim".into(), "Kim".into())]).unwrap();
    let ids = |store: &Store| -> Vec<u64> {
        let all = store.posts(7).unwrap();
        all.iter().map(|it| it.id).collect()
    };
    assert_eq!(ids(&store), [2, 10, 9, 1, 3]);
    let all = store.posts(7).unwrap();
    assert_eq!(all[0].name.as_deref(), Some("Kim"));
    assert_eq!((&all[4].by, all[4].made), (&None, None));

    // What waits to be sent already shows.
    add_edit(&store, 2, "trash", "waiting");
    add_edit(&store, 7, "restore", "waiting");
    assert_eq!(ids(&store), [7, 10, 9, 1, 3]);
    let text = text("Post 9", "", version(1, 0));
    store.put_text(9, &text).unwrap();
    store.rename(9, "Better", Utc::now()).unwrap().unwrap();
    assert_eq!(store.posts(7).unwrap()[2].title, "Better");
    // Also without its text, or with one that can't be read.
    store.rename(10, "Bare", Utc::now()).unwrap().unwrap();
    let sql = "UPDATE text SET doc = x'00'";
    store.db.execute_batch(sql).unwrap();
    let titles: Vec<_> = store
        .posts(7)
        .unwrap()
        .into_iter()
        .map(|it| it.title)
        .collect();
    assert_eq!(titles.len(), 5);
    assert_eq!(titles[1..3], ["Bare", "Better"]);
}

#[test]
fn start_of_a_text() {
    let mut store = copy().store;
    store.put_content(&[post(1, 5), post(2, 5)]).unwrap();
    let words =
        |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let doc = json!({"type": "doc", "version": 1, "content": [
        {"type": "extension", "attrs": {"extensionKey": "toc", "text": "Contents"}},
        words("We  have\na new"), words("office."), words(&"long ".repeat(200))]});
    let text = Text {
        doc,
        ..text("Post 1", "", version(1, 0))
    };
    store.put_text(1, &text).unwrap();
    let start = store.start_of(1).unwrap().unwrap();
    assert!(start.starts_with("We have a new office. long"), "{start}");
    assert_eq!(start.chars().count(), 300);
    assert_eq!(store.start_of(2).unwrap(), None);
}

/// What someone made, and what they changed last after someone made it. Not what is in the trash.
#[test]
fn work_of_a_person() {
    let mut it = copy();
    let by = |id: u64, made: &str, changed: &str, number: u64| Content {
        made_by: Some(made.into()),
        changed_by: Some(changed.into()),
        version: Some(version(number, id as i64)),
        made: Some(at(id as i64)),
        ..below(1, id, "Page")
    };
    let trashed = Content {
        status: Life::Trashed,
        ..by(6, "kim", "kim", 2)
    };
    let all = [
        by(2, "kim", "kim", 1),
        by(3, "kim", "sam", 2),
        by(4, "sam", "kim", 3),
        by(5, "sam", "kim", 2),
        trashed,
    ];
    it.store.put_content(&all).unwrap();
    let ids = |all: Vec<Content>| all.iter().map(|it| it.id).collect::<Vec<_>>();
    assert_eq!(ids(it.store.made_by("kim", 9).unwrap()), [3, 2]);
    assert_eq!(ids(it.store.changed_last_by("kim", 9).unwrap()), [5, 4]);
    assert_eq!(ids(it.store.changed_last_by("kim", 1).unwrap()), [5]);
}
