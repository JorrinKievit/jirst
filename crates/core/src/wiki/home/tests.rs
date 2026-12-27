use std::collections::HashSet;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    edits::new_id,
    store::DbKey,
    wiki::{Comment, Extras, Layer, LayerKind, Text, Version, edits::Agreed},
};

const ME: &str = "sam";
const STARRED: u64 = 7;
const OTHER: u64 = 8;

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_790_000_000, 0).unwrap()
}

/// So many hours ago.
fn ago(hours: i64) -> DateTime<Utc> {
    now() - TimeDelta::hours(hours)
}

fn page(id: u64, space: u64) -> Content {
    let version = Version {
        number: 1,
        at: ago(2000),
    };
    Content {
        id,
        kind: Kind::Page,
        space,
        parent: None,
        position: None,
        title: format!("Page {id}"),
        status: Life::Current,
        version: Some(version),
        live: false,
        made: Some(ago(2000)),
        made_by: Some("kim".into()),
        owner: Some("kim".into()),
        changed_by: Some("kim".into()),
        extras: Some(Extras::default()),
        limits: None,
        contributed: None,
        operations: None,
    }
}

fn changed(id: u64, space: u64, by: &str, hours: i64) -> Content {
    let version = Version {
        number: 3,
        at: ago(hours),
    };
    Content {
        version: Some(version),
        changed_by: Some(by.into()),
        ..page(id, space)
    }
}

fn made(id: u64, space: u64, by: &str, hours: i64, likes: u64) -> Content {
    let version = Version {
        number: 1,
        at: ago(hours),
    };
    Content {
        version: Some(version),
        made: Some(ago(hours)),
        made_by: Some(by.into()),
        changed_by: Some(by.into()),
        extras: Some(Extras {
            likes,
            ..Extras::default()
        }),
        ..page(id, space)
    }
}

fn comment(id: u64, page: u64, by: &str, hours: i64) -> Comment {
    let at = ago(hours);
    Comment {
        id,
        page,
        parent: None,
        by: Some(by.into()),
        at,
        version: Version { number: 1, at },
        doc: json!({"type": "doc", "version": 1, "content": []}),
        likes: None,
        liked: None,
        about: None,
    }
}

fn space(id: u64, name: &str) -> Space {
    Space {
        id,
        key: format!("S{id}"),
        name: name.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home: None,
        categories: None,
        starred: Some(id == STARRED),
        operations: None,
    }
}

fn store(all: &[Content], comments: &[Comment]) -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("wiki.db"), &key).unwrap();
    let spaces = [space(STARRED, "Team"), space(OTHER, "Else")];
    store.put_spaces(&spaces).unwrap();
    store.put_people(&[("kim".into(), "Kim".into())]).unwrap();
    store.put_content(all).unwrap();
    store.put_comments(comments).unwrap();
    (dir, store)
}

fn did(all: &[Mine]) -> Vec<(u64, Did, i64)> {
    let hours = |it: &Mine| (now() - it.at).num_hours();
    all.iter()
        .map(|it| (it.item.id, it.did, hours(it)))
        .collect()
}

fn draft(content: u64, title: &str, hours: i64) -> Layer {
    Layer {
        content,
        kind: LayerKind::Draft,
        on: None,
        text: Text {
            title: title.into(),
            doc: json!({"type": "doc", "version": 1, "content": []}),
            version: None,
        },
        changed: ago(hours),
    }
}

/// Also what this person did in the browser, which only `contributed` knows once someone else
/// changed the page after them.
#[test]
fn worked_on_elsewhere() {
    let elsewhere = Content {
        contributed: Some(ago(5)),
        ..changed(1, OTHER, "kim", 2)
    };
    let all = [
        elsewhere,
        changed(2, OTHER, ME, 3),
        // Confluence says that whoever made it contributed a moment later.
        Content {
            contributed: Some(ago(4) + TimeDelta::seconds(2)),
            ..made(3, OTHER, ME, 4, 0)
        },
        changed(4, OTHER, "kim", 1),
        changed(5, OTHER, ME, 30),
        page(6, OTHER),
    ];
    let comments = [comment(50, 5, ME, 6), comment(51, 6, "kim", 1)];
    let (_dir, store) = store(&all, &comments);
    let home = store.home(ME, &HashSet::new(), now()).unwrap();
    let wanted = [
        (2, Did::Changed, 3),
        (3, Did::Made, 4),
        (1, Did::Changed, 5),
        (5, Did::Commented, 6),
    ];
    assert_eq!(did(&home.worked), wanted);
    assert!(home.opened.is_empty() && !home.knows_extras);
}

#[test]
fn last_says_what_someone_did() {
    let mut all = vec![
        changed(1, OTHER, ME, 5),
        // Long before the last look at it.
        changed(2, OTHER, ME, 100),
        Content {
            status: Life::Archived,
            ..page(3, OTHER)
        },
        Content {
            status: Life::Trashed,
            ..page(4, OTHER)
        },
    ];
    all.extend((10..15).map(|id| page(id, OTHER)));
    let (_dir, mut store) = store(&all, &[]);
    for (id, hours) in [(1, 1), (2, 2), (3, 3), (4, 4), (10, 9), (11, 10), (12, 11)] {
        store.visit(id, ago(hours)).unwrap();
    }
    store.put_layers(10, &[draft(10, "Half", 8)]).unwrap();
    let home = store.home(ME, &HashSet::new(), now()).unwrap();
    let wanted = [
        (2, Did::Opened, 2),
        (3, Did::Opened, 3),
        (1, Did::Changed, 5),
        (10, Did::Wrote, 8),
        (11, Did::Opened, 10),
    ];
    assert_eq!(did(&home.last), wanted);
    // The page itself still has its own title.
    assert_eq!(home.last[3].item.title, "Page 10");
    assert_eq!(home.drafts[0].item.title, "Half");
    let opened: Vec<u64> = home.opened.iter().map(|it| it.item.id).collect();
    assert_eq!(opened, [1, 2, 3, 10, 11, 12]);
}

/// Only what has a star itself or is in a space with one, and never what this person did.
#[test]
fn news() {
    let starred = Content {
        extras: Some(Extras {
            starred: true,
            ..Extras::default()
        }),
        ..changed(1, OTHER, "kim", 5)
    };
    let all = [
        starred,
        changed(2, OTHER, "kim", 1),
        made(3, STARRED, "kim", 2, 0),
        changed(4, STARRED, ME, 3),
        changed(5, STARRED, ME, 6),
        page(6, STARRED),
    ];
    let comments = [
        comment(50, 3, "kim", 1),
        comment(51, 3, ME, 0),
        comment(52, 5, "kim", 7),
        comment(53, 6, "kim", 24 * 40),
    ];
    let (_dir, store) = store(&all, &comments);
    let home = store.home(ME, &HashSet::new(), now()).unwrap();
    let news = home.news.iter().map(|it| (it.item.id, it.did));
    let wanted = [(3, Did::Commented), (1, Did::Changed), (5, Did::Commented)];
    assert_eq!(news.collect::<Vec<_>>(), wanted);
    assert_eq!(home.news[0].name.as_deref(), Some("Kim"));
    assert_eq!(home.starred.len(), 1);
    assert_eq!(home.spaces.len(), 1);
}

/// The same for what this person watches: a page, or everything in a space.
#[test]
fn news_of_what_you_watch() {
    let all = [
        changed(1, OTHER, "kim", 5),
        changed(2, OTHER, "kim", 1),
        changed(3, OTHER, ME, 2),
        changed(4, 9, "kim", 3),
    ];
    let (_dir, mut store) = store(&all, &[comment(50, 1, "kim", 4)]);
    let news = |store: &Store| {
        let home = store.home(ME, &HashSet::new(), now()).unwrap();
        let news = home.news.iter().map(|it| (it.item.id, it.did));
        news.collect::<Vec<_>>()
    };
    assert_eq!(news(&store), []);
    store.put_spaces(&[space(9, "Watched")]).unwrap();
    store.set_watched(&[1, 3], &["S9".into()], now()).unwrap();
    let both = [(4, Did::Changed), (1, Did::Commented)];
    assert_eq!(news(&store), both);
    store.watches(1, false, false, now()).unwrap();
    assert_eq!(news(&store), both[..1]);
}

/// A like has no date, so those of an old page don't make it popular this week.
#[test]
fn popular() {
    let old = Content {
        extras: Some(Extras {
            likes: 90,
            ..Extras::default()
        }),
        ..page(1, OTHER)
    };
    let all = [
        old,
        made(2, OTHER, "kim", 24, 3),
        page(3, OTHER),
        page(4, OTHER),
    ];
    let mut comments: Vec<_> = (0..5).map(|n| comment(50 + n, 3, "kim", 30)).collect();
    comments.push(comment(60, 4, "kim", 24 * 8));
    comments.push(comment(61, 1, ME, 2));
    let (_dir, store) = store(&all, &comments);
    let home = store.home(ME, &HashSet::new(), now()).unwrap();
    let popular = home.popular.iter();
    let popular: Vec<_> = popular
        .map(|it| (it.item.id, it.likes, it.comments))
        .collect();
    assert_eq!(popular, [(3, 0, 5), (2, 3, 0), (1, 0, 1)]);
}

/// As in the content tree, before Confluence has it.
#[test]
fn on_the_way_out() {
    let all = [1, 2, 3].map(|id| Content {
        owner: Some(ME.into()),
        ..changed(id, STARRED, ME, 5)
    });
    let (_dir, mut store) = store(&all, &[]);
    for id in [1, 2, 3] {
        store.visit(id, ago(1)).unwrap();
    }
    let agreed = Agreed::NotAsked;
    store.trash(&[1], &agreed, now()).unwrap().unwrap();
    store.archive(&[2], &agreed, now()).unwrap().unwrap();
    // Also when someone just took its star away.
    let home = store.home(ME, &[1, 3].into(), now()).unwrap();
    let starred = home.starred.iter().map(|it| (it.id, it.starred));
    assert_eq!(starred.collect::<Vec<_>>(), [(3, false)]);
    let owned: Vec<_> = home.owned.iter().map(|it| it.0.id).collect();
    assert_eq!(owned, [3]);
    let opened = home.opened.iter().map(|it| (it.item.id, it.item.status));
    assert_eq!(
        opened.collect::<Vec<_>>(),
        [(2, Life::Archived), (3, Life::Current)]
    );
}

#[test]
fn gone_and_waiting() {
    let mine = Content {
        owner: Some(ME.into()),
        ..changed(1, STARRED, ME, 5)
    };
    let (_dir, mut store) = store(&[mine, changed(2, STARRED, "kim", 2)], &[]);
    store.visit(1, ago(1)).unwrap();
    let new = new_id();
    store.put_layers(new, &[draft(new, "", 1)]).unwrap();
    let _ = store.star(1, true, now()).unwrap().unwrap();
    store
        .put_text(
            1,
            &Text {
                title: "Page 1".into(),
                doc: json!({"type": "doc", "version": 1, "content": []}),
                version: changed(1, STARRED, ME, 5).version,
            },
        )
        .unwrap();
    store.rename(1, "Renamed", now()).unwrap();
    let mut home = store.home(ME, &HashSet::new(), now()).unwrap();
    assert_eq!(home.owned[0].0.title, "Renamed");
    assert!(home.owned[0].0.starred);
    assert!(home.drafts[0].item.is_gone);
    // The list on the screen loses it before it is read again.
    home.forget(&[1, 2, new]);
    assert_eq!(home.drafts.len(), 1);
    let read = {
        store.remove(&[1, 2]).unwrap();
        store.home(ME, &HashSet::new(), now()).unwrap()
    };
    assert!(home.owned.is_empty() && home.starred.is_empty() && home.news.is_empty());
    assert_eq!(did(&home.last), did(&read.last));
    assert!(home.opened.is_empty() && read.opened.is_empty() && read.worked.is_empty());
}
