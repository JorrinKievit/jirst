use chrono::Utc;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    fake_wiki::{FakeWiki, Trouble},
    model::Account,
    session::Session,
    store::DbKey,
    wiki::{Content, Kind, Version, calls::files::on_page},
};

fn ask(wiki: &FakeWiki) -> WikiAsk {
    let me = wiki.client().myself().unwrap();
    WikiAsk::new(wiki.client(), &me)
}

/// The files of a page with one picture and the bytes `old`.
fn with_picture(wiki: &FakeWiki) -> (u64, FileOf) {
    let space = wiki.space("HR", "People");
    let page = wiki.page(
        space,
        "Slate",
        json!({"type": "doc", "version": 1, "content": []}),
    );
    wiki.file(page, "a.png", b"old");
    let mut all = ask(wiki).ask(|it| on_page(it, Kind::Page, page)).unwrap();
    (page, all.pop().unwrap())
}

/// The fake's file host refuses when the login comes along, and then `FakeWiki` fails the test.
#[test]
fn login_stays_home() {
    let wiki = FakeWiki::start();
    let (_, file) = with_picture(&wiki);
    for is_preview in [false, true] {
        let bytes = fetch(&ask(&wiki), &file, Life::Current, is_preview);
        assert_eq!(bytes.unwrap(), b"old");
    }
}

#[test]
fn each_version_is_its_own() {
    let wiki = FakeWiki::start();
    let (page, old) = with_picture(&wiki);
    wiki.file(page, "a.png", b"new");
    let mut all = ask(&wiki).ask(|it| on_page(it, Kind::Page, page)).unwrap();
    let new = all.pop().unwrap();
    assert_ne!(name_of(&old), name_of(&new));
    let get = |file| fetch(&ask(&wiki), file, Life::Current, false).unwrap();
    assert_eq!((get(&old), get(&new)), (b"old".to_vec(), b"new".to_vec()));
}

#[test]
fn why_it_does_not_come() {
    let wiki = FakeWiki::start();
    let (page, file) = with_picture(&wiki);
    let get = |file: &FileOf| fetch(&ask(&wiki), file, Life::Current, false);
    let elsewhere = FileOf {
        page: page + 500,
        ..file.clone()
    };
    assert_eq!(get(&elsewhere), Err(Asked::Gone));
    // An id from Confluence goes in an address.
    let odd = FileOf {
        id: "att1/../../../user/current".into(),
        ..file.clone()
    };
    wiki.forget_requests();
    assert_eq!(get(&odd), Err(Asked::Gone));
    assert!(wiki.requests().iter().all(|it| !it.contains("attachment")));
    wiki.trouble_at("download", Trouble::SlowDown(7));
    assert!(matches!(get(&file), Err(Asked::SlowDown { .. })));
    // A login that doesn't work any more isn't a file that is gone.
    let signed_in = ask(&wiki);
    wiki.sign_out();
    let answer = fetch(&signed_in, &file, Life::Current, false);
    assert_eq!(answer, Err(Asked::SignIn));
}

fn copy(dir: &TempDir) -> (Files, Store) {
    let session = Session {
        credentials: FakeWiki::start().credentials(),
        account: Account {
            account_id: "sam".into(),
            display_name: "Sam".into(),
        },
        db_path: dir.path().join("example.db"),
        db_key: DbKey::random().unwrap(),
    };
    let store = Store::open(&session.wiki_path(), &session.db_key).unwrap();
    (Files::open(&session).unwrap(), store)
}

fn file(page: u64, id: &str) -> FileOf {
    FileOf {
        id: id.into(),
        page,
        name: "a.png".into(),
        kind: "image/png".into(),
        media: "m".into(),
        version: Version {
            number: 1,
            at: Utc::now(),
        },
        about: Default::default(),
    }
}

fn page(id: u64) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space: 7,
        parent: None,
        position: None,
        title: "Slate".into(),
        status: Life::Current,
        version: None,
        live: false,
        made: None,
        made_by: None,
        owner: None,
        changed_by: None,
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    }
}

#[test]
fn picture_of_a_restricted_page() {
    let dir = tempfile::tempdir().unwrap();
    let (mut files, mut store) = copy(&dir);
    store.put_content(&[page(1), page(12)]).unwrap();
    let (one, other) = (file(1, "att1"), file(12, "att2"));
    for it in [&one, &other] {
        assert!(keep(&mut files, &store, it, false, b"x").unwrap());
        assert!(keep(&mut files, &store, it, true, b"small").unwrap());
    }
    files.put("1", false, b"of Jira").unwrap();
    store.remove(&[1]).unwrap();
    // The first copy isn't whole yet, so what is missing can still come.
    tidy(&mut files, &store, &[]).unwrap();
    assert!(files.get(&name_of(&one), false).unwrap().is_some());
    tidy(&mut files, &store, &[1, 12]).unwrap();
    assert!(files.get(&name_of(&one), false).unwrap().is_none());
    assert!(files.get(&name_of(&other), false).unwrap().is_some());
    files.put(&name_of(&one), false, b"x").unwrap();
    store.set_copied().unwrap();
    tidy(&mut files, &store, &[]).unwrap();
    for is_preview in [false, true] {
        assert_eq!(files.get(&name_of(&one), is_preview).unwrap(), None);
        assert!(files.get(&name_of(&other), is_preview).unwrap().is_some());
    }
    assert!(files.get("1", false).unwrap().is_some());
    // It was still on its way when the page left.
    assert!(!keep(&mut files, &store, &one, false, b"late").unwrap());
    assert_eq!(files.get(&name_of(&one), false).unwrap(), None);
}
