use serde_json::json;

use super::*;
use crate::wiki::{
    Content, Text, Version,
    find::tests::{Site, at, page},
};

fn site() -> SiteUrl {
    SiteUrl::parse("https://example.atlassian.net").unwrap()
}

fn put_link(it: &mut Site, id: u64, mark: serde_json::Value) {
    let doc = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph",
        "content": [{"type": "text", "text": "there", "marks": [mark]}]}]});
    let version = Some(Version {
        number: 2,
        at: at(500),
    });
    let mut content = it.store.content(id).unwrap().unwrap();
    content.version = version;
    let title = content.title.clone();
    it.store.put_content(&[content]).unwrap();
    let text = Text {
        title,
        doc,
        version,
    };
    assert!(it.store.put_text(id, &text).unwrap());
}

fn read(it: &Site) -> Lines {
    Lines::read(&it.store, &it.known(), &site(), &Source::Space(7)).unwrap()
}

fn ids<'a>(all: impl IntoIterator<Item = &'a Line>) -> Vec<u64> {
    all.into_iter().map(|it| it.id).collect()
}

fn only(it: &Lines, wanted: &Wanted) -> Vec<u64> {
    let left = HashSet::from(["ann".to_string()]);
    let fits = |line: &&Line| wanted.fits(line, it, &left, "kim", at(60 * 24 * 40));
    ids(it.all.iter().filter(fits))
}

#[test]
fn everything_in_order() {
    let it = Site::new();
    let all = read(&it);
    // As the tree has it, then the blog posts, and nothing of another space.
    assert_eq!(ids(&all.all), [1, 2, 3, 4, 6, 5]);
    let menu = &all.all[3];
    assert_eq!((menu.level, &*menu.place, menu.live), (2, "Rounding", true));
    assert_eq!(all.all[2].place, "", "the home page is above everything");
    assert_eq!(menu.changed_by.as_deref(), Some("Ann Café"));
    assert!(menu.url.as_ref().unwrap().contains("/HR/"));
    assert_eq!(all.with_below(3), HashSet::from([3, 4]));
    assert_eq!(all.with_below(1).len(), 5);
    assert_eq!(all.tops(&[4, 2, 3, 5]), [2, 3, 5]);

    let known = it.known();
    // Something that isn't in the copy is left out.
    let found = Source::These(&[7, 99, 4]);
    let found = Lines::read(&it.store, &known, &site(), &found).unwrap();
    assert_eq!(ids(&found.all), [7, 4]);
    assert_eq!(found.all[1].level, 0);
    assert_eq!(found.with_below(3), HashSet::from([3, 4]));
}

#[test]
fn nothing_links_to_it() {
    let mut it = Site::new();
    let address = "https://example.atlassian.net/wiki/spaces/HR/pages/3/Rounding";
    put_link(
        &mut it,
        6,
        json!({"type": "link", "attrs": {"href": address}}),
    );
    // A link to itself doesn't count, and one from the archive does.
    let own = "https://example.atlassian.net/wiki/spaces/HR/pages/2";
    put_link(&mut it, 2, json!({"type": "link", "attrs": {"href": own}}));
    let known = it.known();
    let linked = it.store.linked(&site(), &known.content).unwrap();
    assert_eq!(linked, HashSet::from([3]));
    for page in &known.content {
        let is_linked = !it.store.links_to(&site(), page.id).unwrap().is_empty();
        assert_eq!(linked.contains(&page.id), is_linked, "{}", page.id);
    }
    let wanted = Wanted {
        unlinked: true,
        ..Wanted::default()
    };
    assert_eq!(only(&read(&it), &wanted), [1, 2, 4, 6, 5]);
}

#[test]
fn own_filters() {
    let mut it = Site::new();
    let done = PageStatus {
        name: "Done".into(),
        colour: "#36B37E".into(),
    };
    let mut two = page(2, "Invoices", &["vat"]);
    two.owner = Some("ann".into());
    two.extras.as_mut().unwrap().status = Some(done);
    let unknown = Content {
        extras: None,
        owner: Some("kim".into()),
        version: Some(Version {
            number: 3,
            at: at(60 * 24 * 39),
        }),
        ..page(10, "New", &[])
    };
    it.store.put_content(&[two, unknown]).unwrap();
    let all = read(&it);
    let choice = |id: &str| {
        Some(Choice {
            name: id.into(),
            ids: vec![id.into()],
        })
    };
    let status = |test| Wanted {
        status: Some(test),
        ..Wanted::default()
    };
    assert_eq!(only(&all, &status(Test::Any(vec![choice("Done")]))), [2]);
    // Nobody knows the status of 10, so it isn't one without a status.
    assert_eq!(only(&all, &status(Test::Any(vec![None]))), [1, 3, 4, 6, 5]);
    let not_done = status(Test::NoneOf(vec![choice("Done")]));
    assert_eq!(only(&all, &not_done), [1, 3, 4, 6, 5]);
    assert_eq!(only(&all, &status(Test::Any(vec![]))).len(), 7);
    let owner = |test| Wanted {
        owner: Some(test),
        ..Wanted::default()
    };
    let me = Test::Any(vec![choice(CURRENT_USER)]);
    assert_eq!(only(&all, &owner(me)), [10]);
    let left = Wanted {
        without_owner: true,
        ..Wanted::default()
    };
    assert_eq!(only(&all, &left), [2]);
    let quiet = Wanted {
        quiet: Some(30),
        ..Wanted::default()
    };
    assert_eq!(only(&all, &quiet), [1, 2, 3, 4, 6, 5]);
    assert_eq!(all.statuses(), [(None, 5), (Some("Done".into()), 1)]);
}

#[test]
fn sorted_with_empty_last() {
    let it = Site::new();
    let lines = read(&it);
    let order = |by, down| {
        let mut all: Vec<&Line> = lines.all.iter().collect();
        sort(&mut all, by, down);
        ids(all)
    };
    assert_eq!(order(None, false), [5, 2, 1, 3, 4, 6]);
    assert_eq!(order(None, true), [6, 4, 3, 1, 2, 5]);
    // Those without a label are behind the others both ways, in the order of the tree.
    let labels = Some(Column::Labels);
    assert_eq!(order(labels, false), [5, 3, 2, 1, 4, 6]);
    assert_eq!(order(labels, true), [2, 3, 5, 1, 4, 6]);
    assert_eq!(order(Some(Column::Views), true), [1, 2, 3, 4, 6, 5]);
}

#[test]
fn as_a_file() {
    let mut it = Site::new();
    it.store
        .put_content(&[page(2, "=SUM(A1), \"x\"", &["vat", "q1"])])
        .unwrap();
    let lines = read(&it);
    let mut out = Vec::new();
    let columns = [Column::Kind, Column::Changed, Column::Labels, Column::Views];
    let views = HashMap::from([(2, 12)]);
    let zone = chrono_tz::Europe::Amsterdam;
    csv(
        &mut out,
        &[&lines.all[1]],
        &columns,
        &views,
        zone,
        |_| "Page",
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let rows: Vec<&str> = text.lines().collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].ends_with("Title,Type,Last updated,Labels,Views,Link"));
    // A spreadsheet doesn't run it.
    assert!(rows[1].starts_with("\"'=SUM(A1), \"\"x\"\"\",Page,2026-12-01 10:02,"));
    assert!(
        rows[1].contains(",12,https://example.atlassian.net/wiki/"),
        "{}",
        rows[1]
    );
}
