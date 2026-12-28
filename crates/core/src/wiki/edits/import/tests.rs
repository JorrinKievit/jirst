use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, Plan, Trouble, doc},
    wiki::{
        Life,
        edits::{
            Why, WikiState,
            tests::{Page, page},
        },
    },
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n not much of a picture";

fn file(title: &str, words: &str, children: Vec<Imported>) -> Imported {
    Imported {
        title: title.into(),
        doc: doc(&[words]),
        files: Vec::new(),
        children,
        left_out: Vec::new(),
    }
}

fn with_picture(title: &str) -> Imported {
    let media = |id: &str| {
        json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [{"type": "media",
            "attrs": {"type": "file", "id": id, "collection": "", "alt": id,
                "width": 4, "height": 3}}]})
    };
    Imported {
        doc: json!({"type": "doc", "version": 1, "content": [media("roof.png"), media("gone.png")]}),
        files: vec![("roof.png".into(), Arc::new(PNG.to_vec()))],
        ..file(title, "", Vec::new())
    }
}

fn to(page: &Page, publish: bool) -> ImportTo {
    ImportTo {
        space: page.it.space,
        parent: None,
        group: None,
        publish,
        only: None,
    }
}

fn import(page: &mut Page, pages: Vec<Imported>, to: &ImportTo) -> ImportDone {
    let now = page.now();
    page.store().import(pages, to, now).unwrap().unwrap()
}

/// The titles on the site.
fn on_site(page: &Page) -> Vec<Value> {
    let all = page
        .it
        .wiki
        .send("GET /wiki/api/v2/pages?limit=250", Value::Null);
    all.1["results"].as_array().unwrap().clone()
}

fn titled(page: &Page, title: &str) -> Option<Value> {
    on_site(page).into_iter().find(|it| it["title"] == title)
}

#[test]
fn free_titles() {
    let mut page = page(&["old"]);
    let space = page.it.space;
    let long = "a".repeat(300);
    let titles = ["plan", "New", "NEW", "", &long, &long].map(String::from);
    let free = page.store().free_titles(space, &titles).unwrap();
    assert_eq!(free[..4], ["plan (2)", "New", "NEW (2)", "Untitled"]);
    assert_eq!(free[4], "a".repeat(255));
    assert_eq!(free[5], format!("{} (2)", "a".repeat(251)));
}

/// Drafts are only here, and a second time gives other titles.
#[test]
fn import_twice() {
    let mut page = page(&["old"]);
    let (space, plain) = (page.it.space, to(&page, false));
    for end in ["", " (2)"] {
        let below = vec![file("Below", "b", Vec::new())];
        let done = import(&mut page, vec![file("Top", "a", below)], &plain);
        assert_eq!((done.count, done.drafts), (2, None));
        let tree = page.store().tree(space).unwrap().rows;
        let find = |title: String| tree.iter().find(|it| it.title == title).unwrap();
        let (top, below) = (find(format!("Top{end}")), find(format!("Below{end}")));
        assert_eq!((top.id, top.status), (done.first, Life::Draft));
        assert_eq!(below.parent, Some(top.id));
    }
    page.finish();
    assert_eq!(on_site(&page).len(), 2, "the overview and Plan");
}

/// The ids are random, so only their places keep the order.
#[test]
fn in_the_order_of_the_files() {
    let mut page = page(&["old"]);
    let numbers = || (1..=10).map(|it| it.to_string());
    let files = || numbers().map(|it| file(&it, "a", Vec::new())).collect();
    let titles = |page: &mut Page, parent: Option<u64>| -> Vec<String> {
        let space = page.it.space;
        let tree = page.store().tree(space).unwrap().rows;
        let below = tree
            .into_iter()
            .filter(|it| parent.is_none_or(|id| it.parent == Some(id)));
        below.map(|it| it.title).collect()
    };
    let plain = to(&page, false);
    let now = page.now();
    let home = page.store().space(plain.space).unwrap().unwrap().home;
    let spot = Spot {
        make: MakeAs::Page,
        space: plain.space,
        parent: home,
    };
    page.store()
        .start_draft(&spot, "Mine", now)
        .unwrap()
        .unwrap();
    import(&mut page, files(), &plain);
    // Confluence made one more, with a place that is far from those here.
    let plan = page.id;
    let last = Content {
        id: 77,
        title: "Theirs".into(),
        position: Some(900),
        ..page.store().content(plan).unwrap().unwrap()
    };
    page.store().put_content(&[last]).unwrap();
    let there = titles(&mut page, None);
    let numbers: Vec<_> = numbers().collect();
    let below = page.store().children(home.unwrap()).unwrap();
    let below: Vec<_> = below.into_iter().map(|it| it.title).collect();
    for all in [&there, &below] {
        assert_eq!(all[all.len() - 11], "Mine", "{all:?}");
        assert!(all.contains(&"Theirs".to_string()), "{all:?}");
        assert!(all.ends_with(&numbers), "{all:?}");
    }
    // After what was there already.
    assert!(there.ends_with(&numbers), "{there:?}");
    let into = ImportTo {
        group: Some("Imported".into()),
        ..to(&page, true)
    };
    let group = import(&mut page, files(), &into).first;
    let again: Vec<_> = numbers.iter().map(|it| format!("{it} (2)")).collect();
    assert_eq!(titles(&mut page, Some(group)), again);
}

/// The drafts are there, so it can't say that nothing is imported: the next try would double them.
#[test]
fn disk_full_while_publishing() {
    let mut page = page(&["old"]);
    let fail = "CREATE TRIGGER full BEFORE INSERT ON edit
                    WHEN NEW.step = 'create' AND (SELECT count(*) FROM edit WHERE step = 'create') > 0
                BEGIN SELECT raise(ABORT, 'disk is full'); END";
    page.store().db.execute_batch(fail).unwrap();
    let into = to(&page, true);
    let files = ["A", "B", "C"].map(|it| file(it, "a", Vec::new()));
    let done = import(&mut page, files.to_vec(), &into);
    assert_eq!(done.count, 3);
    assert!(done.drafts.is_some());
    page.store().db.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(page.store().drafts().unwrap().len(), 2);
    page.finish();
    let there = ["A", "B", "C"].map(|it| titled(&page, it).is_some());
    assert_eq!(there, [true, false, false]);
}

/// Every page of a site can have the same title.
#[test]
fn ten_thousand_equal_titles() {
    let mut page = page(&["old"]);
    let titles = vec!["Handbook".to_string(); 10_000];
    let space = page.it.space;
    let start = std::time::Instant::now();
    let free = page.store().free_titles(space, &titles).unwrap();
    assert_eq!(free[9_999], "Handbook (10000)");
    // One by one from (2) it is 50 million titles, which takes a debug build minutes.
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn published_in_order_with_pictures() {
    let mut page = page(&["old"]);
    let below = vec![with_picture("Below")];
    let all = vec![file("First", "a", below), file("Plan", "b", Vec::new())];
    let into = ImportTo {
        group: Some("Imported".into()),
        parent: Some(page.id),
        ..to(&page, true)
    };
    let plan = page.id.to_string();
    let done = import(&mut page, all, &into);
    assert_eq!((done.count, done.drafts), (3, None));
    page.it.wiki.trouble(Trouble::LoseAfter);
    let _ = page.it.syncer.send_edits();
    page.finish();
    assert_eq!(page.states(), []);
    let [group, first, below, other] =
        ["Imported", "First", "Below", "Plan (2)"].map(|it| titled(&page, it).expect(it));
    assert_eq!(group["parentId"], *plan);
    assert_eq!(first["parentId"], group["id"]);
    assert_eq!(other["parentId"], group["id"]);
    assert_eq!(below["parentId"], first["id"]);
    let id = below["id"].as_str().unwrap().parse().unwrap();
    let text = page.it.wiki.text(id).to_string();
    // One picture has its file, and the name stands for the other.
    assert!(
        !text.contains("jirst:") && text.contains("gone.png"),
        "{text}"
    );
    assert_eq!(text.matches("mediaSingle").count(), 1, "{text}");
}

/// Nobody else sees them, also not for a moment. Without the plan for that they stay drafts.
#[test]
fn only_for_me() {
    for plan in [Plan::Paid, Plan::Free] {
        let mut page = page(&["old"]);
        page.it.wiki.plan(plan);
        let into = ImportTo {
            group: Some("Imported".into()),
            only: Some(ACCOUNT_ID.into()),
            ..to(&page, true)
        };
        import(&mut page, vec![file("Secret", "a", Vec::new())], &into);
        page.finish();
        let there = ["Imported", "Secret"].map(|it| titled(&page, it).is_some());
        if plan == Plan::Paid {
            assert_eq!((there, page.states()), ([true; 2], vec![]));
            continue;
        }
        assert_eq!(there, [false; 2]);
        let refused = WikiState::Refused(Why::CantRestrict);
        assert_eq!(page.states()[0], refused);
        // Later rounds don't let them through either.
        page.finish();
        assert!(titled(&page, "Secret").is_none());
    }
}

#[test]
fn space_that_is_gone() {
    let mut page = page(&["old"]);
    let into = ImportTo {
        space: 999,
        ..to(&page, true)
    };
    let now = page.now();
    let done = page.store().import(vec![with_picture("A")], &into, now);
    assert_eq!(done.unwrap(), Err(NotNow::NoPlace));
    assert_eq!(page.store().drafts().unwrap(), []);
}
