use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    store::DbKey,
    wiki::{Extras, LeadsTo, Life, Space, Text, Version},
};

const SITE: &str = "https://example.atlassian.net/wiki";

struct Copy {
    _dir: TempDir,
    path: PathBuf,
    key: DbKey,
    store: Store,
}

fn site() -> SiteUrl {
    SiteUrl::parse("example").unwrap()
}

fn version() -> Version {
    let at: DateTime<Utc> = "2026-12-01T09:00:00Z".parse().unwrap();
    Version { number: 1, at }
}

/// The spaces HR and FIN, with an overview in the first.
fn copy() -> Copy {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example-wiki.db");
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&path, &key).unwrap();
    let space = |id: u64, key: &str, home| Space {
        id,
        key: key.into(),
        name: key.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home,
        categories: None,
        starred: None,
        operations: None,
    };
    let spaces = [space(7, "HR", Some(1)), space(8, "FIN", None)];
    store.put_spaces(&spaces).unwrap();
    store.set_copied().unwrap();
    let mut copy = Copy {
        _dir: dir,
        path,
        key,
        store,
    };
    copy.put(page(1, 7, None, "Overview"), vec![]);
    copy
}

fn page(id: u64, space: u64, parent: Option<u64>, title: &str) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space,
        parent,
        position: None,
        title: title.into(),
        status: Life::Current,
        version: Some(version()),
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

fn labelled(content: Content, labels: &[&str]) -> Content {
    let extras = Extras {
        labels: labels.iter().map(|it| it.to_string()).collect(),
        ..Extras::default()
    };
    Content {
        extras: Some(extras),
        ..content
    }
}

fn line(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

fn link(url: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": "there",
        "marks": [{"type": "strong"}, {"type": "link", "attrs": {"href": url}}]}]})
}

fn macro_of(key: &str, page: &str) -> Value {
    json!({"type": "extension", "attrs": {"extensionKey": key,
        "extensionType": "com.atlassian.confluence.macro.core",
        "parameters": {"macroParams": {"": {"value": page}}}}})
}

impl Copy {
    fn put(&mut self, content: Content, blocks: Vec<Value>) {
        let text = Text {
            title: content.title.clone(),
            doc: json!({"type": "doc", "version": 1, "content": blocks}),
            version: content.version,
        };
        let id = content.id;
        self.store.put_content(&[content]).unwrap();
        assert!(self.store.put_text(id, &text).unwrap());
    }

    fn links_to(&self, id: u64) -> Vec<u64> {
        let all = self.store.links_to(&site(), id).unwrap();
        all.iter().map(|it| it.id).collect()
    }

    fn related(&self, id: u64) -> Vec<(u64, String)> {
        let all = related(&self.store, &site(), id).unwrap().into_iter();
        all.map(|it| (it.content.id, it.why.to_string())).collect()
    }
}

#[test]
fn links_to_this_page() {
    let mut it = copy();
    it.put(page(2, 7, None, "Rounding: half"), vec![line("x")]);
    let ways = [
        (
            "a id",
            link(&format!("{SITE}/spaces/HR/pages/2/Old+title#x")),
        ),
        (
            "b old",
            link(&format!("{SITE}/pages/viewpage.action?pageId=2")),
        ),
        ("c short", link("/wiki/spaces/HR/pages/2")),
        (
            "d title",
            link(&format!("{SITE}/display/hr/rounding%3A+half")),
        ),
        ("e include", macro_of("include", "Rounding: half")),
        (
            "f excerpt",
            macro_of("excerpt-include", "HR:rounding: half"),
        ),
        (
            "g card",
            json!({"type": "blockCard", "attrs": {"url": format!("{SITE}/spaces/HR/pages/2")}}),
        ),
    ];
    let mut wanted = Vec::new();
    for (at, (title, block)) in ways.into_iter().enumerate() {
        let id = 10 + at as u64;
        // A place deep in the text counts too.
        let block = json!({"type": "panel", "content": [block]});
        it.put(page(id, 7, None, title), vec![line("first"), block]);
        wanted.push(id);
    }
    let others = [
        link("https://other.atlassian.net/wiki/spaces/HR/pages/2"),
        link(&format!("{SITE}/spaces/HR/pages/21")),
        link(&format!("{SITE}/display/FIN/rounding%3A+half")),
        macro_of("children", "Rounding: half"),
        line(&format!("{SITE}/spaces/HR/pages/2")),
    ];
    it.put(page(30, 7, None, "others"), others.to_vec());
    // The same title means the page in the own space.
    let include = vec![macro_of("include", "Rounding: half")];
    it.put(page(31, 8, None, "elsewhere"), include);
    // Itself, the archive and the trash.
    let own = vec![link(&format!("{SITE}/spaces/HR/pages/2"))];
    it.put(page(2, 7, None, "Rounding: half"), own.clone());
    for (id, status) in [(32, Life::Archived), (33, Life::Trashed)] {
        let content = Content {
            status,
            ..page(id, 7, None, "gone")
        };
        it.put(content, own.clone());
    }
    assert_eq!(it.links_to(2), wanted);

    // A new text without the link, and a page that left the copy.
    it.put(page(10, 7, None, "a id"), vec![line("first")]);
    it.store.remove(&[11]).unwrap();
    assert_eq!(it.links_to(2), wanted[2..]);
    // The title is that of now.
    it.put(page(2, 7, None, "Renamed"), own);
    assert_eq!(it.links_to(2), [12, 16]);
}

#[test]
fn leads_to_other_places() {
    let mut it = copy();
    it.put(page(2, 7, None, "Rounding"), vec![line("x")]);
    it.put(page(3, 8, None, "Budget"), vec![line("x")]);
    it.put(page(5, 8, None, "Rules"), vec![line("x")]);
    let blocks = vec![
        link("/wiki/spaces/HR/pages/2"),
        link(&format!("{SITE}/display/HR/Rounding")),
        link("#down-here"),
        link("javascript:alert(1)"),
        macro_of("include", "FIN:Budget"),
        macro_of("include", "Not here"),
        macro_of(
            "include",
            r#"<ri:page ri:space-key="FIN" ri:content-title="Rules" />"#,
        ),
        link("https://example.atlassian.net/browse/AB-3"),
        link(&format!("{SITE}/spaces/HR/pages/99")),
        link(&format!("{SITE}/spaces/HR/pages/4")),
    ];
    it.put(page(4, 7, None, "Links"), blocks);
    let all = it.store.leads_to(&site(), 4).unwrap().into_iter();
    let all: Vec<_> = all
        .map(|it| match it {
            LeadsTo::Content(it) => it.title,
            LeadsTo::Address { url, words } => format!("{words} {url}"),
        })
        .collect();
    let wanted = [
        "Rounding".to_string(),
        "Budget".into(),
        "Rules".into(),
        "there https://example.atlassian.net/browse/AB-3".into(),
        format!("there {SITE}/spaces/HR/pages/99"),
    ];
    assert_eq!(all, wanted);
}

/// A copy from before Jirst kept links asks for its texts again, and says so until they are here.
#[test]
fn older_copy() {
    let mut it = copy();
    it.put(page(2, 7, None, "Rounding"), vec![line("x")]);
    it.put(
        page(3, 7, None, "Other"),
        vec![macro_of("include", "Rounding")],
    );
    assert!(it.store.knows_all_links().unwrap());
    let sql = "DROP TABLE link; DELETE FROM layout WHERE name = 'links'";
    it.store.db.execute_batch(sql).unwrap();
    it.store = Store::open(&it.path, &it.key).unwrap();
    assert!(it.links_to(2).is_empty());
    assert!(!it.store.knows_all_links().unwrap());
    assert_eq!(it.store.texts_missing().unwrap().len(), 3);
    for id in [1, 2, 3] {
        let text = it.store.text(id).unwrap().unwrap();
        it.store.put_text(id, &text).unwrap();
    }
    assert_eq!(it.links_to(2), [3]);
    assert!(it.store.knows_all_links().unwrap());
    // A page that changed can have a new link, until its text is here.
    let mut newer = page(3, 7, None, "Other");
    newer.version = Some(Version {
        number: 2,
        ..version()
    });
    it.store.put_content(&[newer]).unwrap();
    assert!(!it.store.knows_all_links().unwrap());
}

/// Words with marks of their own in one link, and two links to the same place below each other.
#[test]
fn words_of_a_link() {
    let to = |text: &str, bold: bool| {
        let mut marks = vec![json!({"type": "link", "attrs": {"href": "https://a.nl"}})];
        marks.extend(bold.then(|| json!({"type": "strong"})));
        json!({"type": "text", "text": text, "marks": marks})
    };
    let paragraph = |all: Vec<Value>| json!({"type": "paragraph", "content": all});
    let plain = json!({"type": "text", "text": " or "});
    let doc = json!({"type": "doc", "content": [
        paragraph(vec![to("Our ", false), to("board", true), plain, to("this", false)]),
        paragraph(vec![to("Planning", false)]),
    ]});
    let words = crate::wiki::links::in_text(&doc)
        .into_iter()
        .map(|it| match it {
            crate::wiki::links::InText::Address { words, .. } => words,
            crate::wiki::links::InText::Shows(_) => unreachable!(),
        });
    assert_eq!(words.collect::<Vec<_>>(), ["Our board", "this", "Planning"]);
}

#[test]
fn related_without_labels() {
    let mut it = copy();
    let about = "The nacalculatie of an omvormer comes after the installatie";
    it.put(page(2, 7, Some(5), "Here"), vec![line(about)]);
    it.put(
        page(3, 7, None, "Words"),
        vec![line("Omvormer and NACALCULATIE")],
    );
    it.put(page(4, 7, None, "One word"), vec![line("Only omvormer")]);
    it.put(page(5, 7, None, "Parent"), vec![line("x")]);
    it.put(page(6, 7, Some(5), "Sibling"), vec![line("x")]);
    it.put(
        page(7, 8, None, "Links"),
        vec![link(&format!("{SITE}/spaces/HR/pages/2"))],
    );
    assert_eq!(
        it.related(2),
        [
            (7, "Links to this page".to_string()),
            (3, "Both mention nacalculatie, omvormer".into()),
            (6, "In the same place in the tree".into()),
        ]
    );
    // No words of its own.
    it.put(
        page(6, 7, Some(5), "Sibling"),
        vec![macro_of("children", "")],
    );
    assert_eq!(it.related(6), []);
    it.put(page(1, 7, None, "Overview"), vec![line(about)]);
    assert!(it.related(3).iter().all(|it| it.0 != 1));
}

#[test]
fn related_by_labels() {
    let mut it = copy();
    let here = labelled(page(2, 7, None, "Here"), &["vat", "team"]);
    it.put(here, vec![line("word")]);
    // Half the site has the other label.
    for id in 100..200 {
        let content = labelled(page(id, 7, None, "Team page"), &["team"]);
        it.store.put_content(&[content]).unwrap();
    }
    it.put(labelled(page(3, 7, None, "Vat"), &["vat"]), vec![]);
    let all = it.related(2);
    assert_eq!(all.len(), 5);
    assert_eq!(all[0], (3, "Both have the label vat".into()));
}

/// Someone lost a page, or it went to the trash.
#[test]
fn restricted_related() {
    let mut it = copy();
    it.put(page(2, 7, None, "Here"), vec![line("word")]);
    let there = vec![link(&format!("{SITE}/spaces/HR/pages/2"))];
    it.put(page(3, 7, None, "Secret"), there.clone());
    it.put(page(4, 7, None, "Trash"), there);
    assert_eq!(it.related(2).len(), 2);
    it.store.remove(&[3]).unwrap();
    let trashed = Content {
        status: Life::Trashed,
        ..page(4, 7, None, "Trash")
    };
    it.store.put_content(&[trashed]).unwrap();
    assert_eq!(it.related(2), []);
}
