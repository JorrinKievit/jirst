use chrono::TimeDelta;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    store::DbKey,
    wiki::{Extras, Life, Text, Version},
};

const ME: &str = "70121:kim";

pub(in crate::wiki) struct Site {
    _dir: TempDir,
    pub store: Store,
}

pub(in crate::wiki) fn at(minutes: i64) -> DateTime<Utc> {
    let start = DateTime::parse_from_rfc3339("2026-12-01T09:00:00Z").unwrap();
    start.to_utc() + TimeDelta::minutes(minutes)
}

fn now() -> Now {
    Now {
        at: at(60 * 24 * 20),
        zone: chrono_tz::Europe::Amsterdam,
        me: ME.into(),
        week_start: None,
        space: None,
    }
}

pub(in crate::wiki) fn page(id: u64, title: &str, labels: &[&str]) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space: 7,
        parent: Some(1),
        position: Some(id as i64),
        title: title.into(),
        status: Life::Current,
        version: Some(Version {
            number: 1,
            at: at(id as i64),
        }),
        live: false,
        made: Some(at(0)),
        made_by: Some("ann".into()),
        owner: None,
        changed_by: Some("ann".into()),
        extras: Some(Extras {
            labels: labels.iter().map(|it| it.to_string()).collect(),
            ..Extras::default()
        }),
        limits: None,
        contributed: None,
        operations: None,
    }
}

fn space(id: u64, key: &str, name: &str) -> Space {
    Space {
        id,
        key: key.into(),
        name: name.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home: (id == 7).then_some(1),
        categories: None,
        starred: None,
        operations: None,
    }
}

impl Site {
    /// Two spaces, one of them archived, and a text for each page except 6.
    pub fn new() -> Site {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example-wiki.db");
        let mut store = Store::open(&path, &DbKey::random().unwrap()).unwrap();
        let old = Space {
            archived: true,
            ..space(8, "OLD", "Old invoices")
        };
        store.put_spaces(&[space(7, "HR", "People"), old]).unwrap();
        store
            .put_people(&[("ann".into(), "Ann Café".into()), (ME.into(), "Kim".into())])
            .unwrap();
        let all = [
            (
                Content {
                    parent: None,
                    ..page(1, "Overview", &[])
                },
                "Welcome",
            ),
            (
                page(2, "Invoices", &["vat", "q1"]),
                "How we round amounts on a bill",
            ),
            (
                page(3, "Rounding", &["vat"]),
                "Every invoice has two companies on it",
            ),
            (
                Content {
                    parent: Some(3),
                    live: true,
                    ..page(4, "The Café menu", &[])
                },
                "Soup, better butter",
            ),
            (
                Content {
                    kind: Kind::Blog,
                    parent: None,
                    made_by: Some(ME.into()),
                    ..page(5, "IJsland trip", &["q1"])
                },
                "invoice and butter",
            ),
            (page(6, "Without text", &[]), ""),
            (
                Content {
                    space: 8,
                    parent: None,
                    ..page(7, "Invoice of 1999", &["vat"])
                },
                "old",
            ),
        ];
        for (content, words) in all {
            let id = content.id;
            store.put_content(std::slice::from_ref(&content)).unwrap();
            if id == 6 {
                continue;
            }
            let doc = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph",
                "content": [{"type": "text", "text": words}]}]});
            let text = Text {
                title: content.title,
                doc,
                version: content.version,
            };
            assert!(store.put_text(id, &text).unwrap());
        }
        let file = FileOf {
            id: "att21".into(),
            page: 3,
            name: "invoice-2026.pdf".into(),
            kind: "application/pdf".into(),
            media: "m".into(),
            version: Version {
                number: 1,
                at: at(0),
            },
            about: Default::default(),
        };
        store.put_files(&[file]).unwrap();
        for done in ["sync.lists_done", "sync.extras_done", "sync.files_done"] {
            store.set_setting(done, "yes").unwrap();
        }
        Site { _dir: dir, store }
    }

    pub fn known(&self) -> Known {
        Known::read(&self.store).unwrap()
    }

    fn quick(&self, typed: &str) -> Quick {
        quick(&self.store, &self.known(), typed, 10).unwrap()
    }

    fn quick_ids(&self, typed: &str) -> Vec<u64> {
        self.quick(typed).content.iter().map(|it| it.0).collect()
    }

    fn find(&self, search: &Search) -> Found {
        advanced(&self.store, &self.known(), search, &now())
            .unwrap()
            .unwrap()
    }

    /// The ids, with files and spaces as minus their number.
    fn ids(&self, search: &Search) -> Vec<i64> {
        let id = |it: &Hit| match it.what {
            What::File | What::Space => -(it.id as i64),
            _ => it.id as i64,
        };
        self.find(search).hits.iter().map(id).collect()
    }

    fn typed(&self, words: &str) -> Vec<i64> {
        self.ids(&Search::Filters(Filters {
            words: words.into(),
            ..Filters::default()
        }))
    }
}

fn any(field: &str, ids: &[&str]) -> FieldFilter {
    let choice = |id: &&str| {
        Some(Choice {
            name: "?".into(),
            ids: vec![id.to_string()],
        })
    };
    FieldFilter {
        field: field.into(),
        test: Test::Any(ids.iter().map(choice).collect()),
    }
}

fn none_of(field: &str, ids: &[&str]) -> FieldFilter {
    let Test::Any(all) = any(field, ids).test else {
        unreachable!()
    };
    FieldFilter {
        field: field.into(),
        test: Test::NoneOf(all),
    }
}

fn with(fields: Vec<FieldFilter>) -> Search {
    Search::Filters(Filters {
        fields,
        ..Filters::default()
    })
}

fn sorted(mut ids: Vec<i64>) -> Vec<i64> {
    ids.sort();
    ids
}

#[test]
fn titles_before_texts() {
    let mut site = Site::new();
    // In the title, at the start; then in the texts. Not in the archived space.
    let found = site.quick("invoice");
    assert_eq!(found.content[0], (2, Some(0)));
    let texts: HashSet<_> = found.content[1..].iter().copied().collect();
    assert_eq!(texts, HashSet::from([(3, None), (5, None)]));
    assert_eq!(found.files, [(0, 0)]);
    assert!(found.spaces.is_empty());
    assert_eq!(site.quick("peop").spaces, [(7, 0)]);
    assert_eq!(site.quick("hr").spaces, [(7, 0)]);
    assert_eq!(site.quick("cafe").people, [("ann".into(), 1)]);
    // Of two that fit as well, the one that someone opened comes first, and otherwise the newest.
    site.store
        .put_content(&[page(12, "Plan a", &[]), page(13, "Plan b", &[])])
        .unwrap();
    assert_eq!(site.quick_ids("plan"), [13, 12]);
    site.store.visit(12, at(1)).unwrap();
    assert_eq!(site.quick_ids("plan"), [12, 13]);
    // A word that starts with it before one that only contains it.
    site.store.put_content(&[page(14, "Airplan", &[])]).unwrap();
    assert_eq!(site.quick_ids("plan"), [12, 13, 14]);
}

#[test]
fn opened_last() {
    let mut site = Site::new();
    assert!(site.quick("").content.is_empty());
    for (id, minute) in [(3, 1), (2, 2), (7, 3)] {
        site.store.visit(id, at(minute)).unwrap();
    }
    assert_eq!(site.quick_ids(" "), [2, 3]);
}

#[test]
fn accents() {
    let site = Site::new();
    assert_eq!(site.quick_ids("cafe"), [4]);
    assert_eq!(site.quick_ids("CAFÉ"), [4]);
    assert_eq!(site.quick_ids("ijs"), [5]);
    assert_eq!(site.quick_ids("ij"), [5]);
    assert_eq!(site.typed("cafe"), [4]);
}

#[test]
fn strange_input() {
    let site = Site::new();
    for typed in [
        "\"",
        "*",
        "?",
        "NOT",
        "(",
        ")",
        "\\",
        "'",
        "a AND",
        "\"a",
        "-",
        "😀",
        "OR OR",
        "{title}:x",
        "^a",
        "a:b",
    ] {
        site.quick(typed);
        let search = Search::Filters(Filters {
            words: typed.into(),
            ..Filters::default()
        });
        let done = advanced(&site.store, &site.known(), &search, &now()).unwrap();
        // What it says to Confluence is fine too.
        assert!(cql::parse(&search.cql()).is_ok(), "{typed}");
        assert!(done.is_ok(), "{typed}");
    }
    let wrong = Search::Filters(Filters {
        words: "*hum".into(),
        ..Filters::default()
    });
    assert!(
        advanced(&site.store, &site.known(), &wrong, &now())
            .unwrap()
            .is_err()
    );
}

#[test]
fn syntax_of_the_help_page() {
    let site = Site::new();
    // The title first, then the file, and then the texts.
    let found = site.typed("invoice");
    assert_eq!(found[..2], [2, -21]);
    assert_eq!(sorted(found[2..].to_vec()), [3, 5]);
    assert_eq!(sorted(site.typed("soup OR rounding")), [3, 4]);
    assert_eq!(site.typed("invoice AND butter"), [5]);
    assert_eq!(sorted(site.typed("invoice NOT butter")), [-21, 2, 3]);
    assert_eq!(site.typed("(soup OR invoice) AND butter").len(), 2);
    assert_eq!(site.typed("\"round amounts\""), [2]);
    assert!(site.typed("\"amounts round\"").is_empty());
    // All words in the title before one of them, also when that is the name of a space.
    let mut both = Site::new();
    both.store
        .put_spaces(&[space(9, "MENU", "Menu of all")])
        .unwrap();
    let found = both.typed("cafe menu");
    assert_eq!((found[0], found.last()), (4, Some(&-9)));
    // An exact phrase has no plural, and a word does.
    assert!(site.typed("\"company\"").is_empty());
    assert_eq!(site.typed("company"), [3]);
    assert_eq!(sorted(site.typed("b?tter")), [4, 5]);
    assert_eq!(site.typed("b*l"), [2]);
    assert_eq!(sorted(site.typed("butt*")), [4, 5]);
    assert_eq!(site.typed("two-companies"), [3]);
    // The last word can be half typed.
    assert_eq!(site.typed("compan"), [3]);
    let titles = |words: &str| {
        Search::Filters(Filters {
            words: words.into(),
            titles_only: true,
            ..Filters::default()
        })
    };
    assert_eq!(site.ids(&titles("invoice")), [2, -21]);
    // All of the words, because someone can delete everything that it finds.
    assert_eq!(site.ids(&titles("cafe menu")), [4]);
    assert!(site.ids(&titles("cafe zebra")).is_empty());
    // A label isn't a title.
    assert!(site.ids(&titles("vat")).is_empty());
}

#[test]
fn filters() {
    let site = Site::new();
    let ids = |fields| sorted(site.ids(&with(fields)));
    assert_eq!(ids(vec![any(KIND, &["page"])]), [1, 2, 3, 6]);
    assert_eq!(ids(vec![any(KIND, &["page", "live"])]), [1, 2, 3, 4, 6]);
    assert_eq!(ids(vec![any(KIND, &["live", "blogpost"])]), [4, 5]);
    assert_eq!(ids(vec![any(KIND, &["attachment"])]), [-21]);
    assert_eq!(
        ids(vec![none_of(KIND, &["page", "attachment"])]),
        [-7, 4, 5]
    );
    assert_eq!(
        ids(vec![none_of(KIND, &["live"])]),
        [-21, -7, 1, 2, 3, 5, 6]
    );
    assert_eq!(ids(vec![any(LABEL, &["vat", "q1"])]), [2, 3, 5]);
    // Several filters on labels are for content with all of them.
    assert_eq!(ids(Filters::labels(&["vat".into(), "q1".into()])), [2]);
    assert_eq!(ids(vec![any(UNDER, &["3"])]), [4]);
    assert_eq!(
        ids(vec![any(SPACE, &["HR"]), any(KIND, &["blogpost"])]),
        [5]
    );
    assert_eq!(ids(vec![any(PERSON, &[CURRENT_USER])]), [5]);
    let day = |from: Option<&str>, to: Option<&str>| FieldFilter {
        field: CHANGED.into(),
        test: Test::Dates {
            from: from.map(|it| it.parse().unwrap()),
            to: to.map(|it| it.parse().unwrap()),
        },
    };
    let pages = || any(KIND, &["page"]);
    assert_eq!(
        ids(vec![pages(), day(Some("2026-12-01"), Some("2026-12-01"))]),
        [1, 2, 3, 6]
    );
    assert!(ids(vec![pages(), day(Some("2026-12-02"), None)]).is_empty());
    let last = |amount| FieldFilter {
        field: CHANGED.into(),
        test: Test::Last { amount, unit: 'd' },
    };
    assert_eq!(ids(vec![pages(), last(21)]), [1, 2, 3, 6]);
    assert!(ids(vec![pages(), last(3)]).is_empty());
    // An archived space is only in it when someone asks.
    let mut old = Filters {
        words: "1999".into(),
        ..Filters::default()
    };
    assert!(site.ids(&Search::Filters(old.clone())).is_empty());
    old.archived = true;
    assert_eq!(site.ids(&Search::Filters(old)), [7]);
}

#[test]
fn what_only_confluence_knows() {
    let site = Site::new();
    let asks = |search: &Search| {
        let found = site.find(search);
        (found.asks, found.without_text)
    };
    let words = |fields, titles_only| {
        let words = "butter".into();
        Search::Filters(Filters {
            words,
            titles_only,
            fields,
            ..Filters::default()
        })
    };
    // Comments, files, and the page without a text.
    assert_eq!(asks(&words(vec![], false)), (true, 1));
    assert_eq!(
        asks(&words(vec![any(KIND, &["blogpost"])], false)),
        (false, 0)
    );
    assert_eq!(asks(&words(vec![any(KIND, &["page"])], false)), (true, 1));
    assert_eq!(asks(&words(vec![any(KIND, &["page"])], true)), (false, 0));
    assert_eq!(
        asks(&words(vec![any(KIND, &["attachment"])], false)),
        (true, 0)
    );
    // The copy knows only who made it and who was last.
    assert!(asks(&with(vec![any(KIND, &["page"]), any(PERSON, &[ME])])).0);
    assert!(!asks(&with(vec![any(KIND, &["page"]), any(LABEL, &["vat"])])).0);
}

#[test]
fn as_cql() {
    let mut filters = Filters {
        words: "say \"cheese\" \\".into(),
        fields: vec![
            any(SPACE, &["HR"]),
            any(PERSON, &[CURRENT_USER, "ann"]),
            any(KIND, &["page", "comment"]),
        ],
        sort: Sort::Changed,
        ..Filters::default()
    };
    assert_eq!(
        filters.cql(),
        "siteSearch ~ \"say \\\"cheese\\\" \\\\\" and space in (\"HR\") and contributor in \
         (currentUser(), \"ann\") and (type = page and subtype != live or type = comment) \
         order by lastmodified desc"
    );
    filters.titles_only = true;
    assert!(filters.cql().starts_with("title ~ "));
    assert!(
        Filters {
            sort: Sort::Created,
            ..Filters::default()
        }
        .cql()
        .is_empty()
    );
    // What someone sees as CQL gives the same when they run it.
    let site = Site::new();
    for (words, fields) in [
        ("invoice", vec![]),
        ("invoice NOT butter", vec![any(LABEL, &["vat"])]),
        ("", vec![none_of(KIND, &["page", "live"])]),
        ("butter", vec![none_of(PERSON, &["ann"])]),
    ] {
        let filters = Filters {
            words: words.into(),
            fields,
            ..Filters::default()
        };
        let cql = Search::Cql(filters.cql());
        assert_eq!(
            site.ids(&cql),
            site.ids(&Search::Filters(filters)),
            "{words}"
        );
    }
    assert_eq!(
        sorted(site.ids(&Search::Cql("type = page and title ~ rounding".into()))),
        [3]
    );
    let wrong = Search::Cql("type = ".into());
    let error = advanced(&site.store, &site.known(), &wrong, &now())
        .unwrap()
        .err();
    assert_eq!(error.unwrap().at, 7);
}

#[test]
fn order_that_someone_chose() {
    let site = Site::new();
    let words = "invoice".to_string();
    let changed = Filters {
        words,
        sort: Sort::Changed,
        fields: vec![none_of(KIND, &["attachment"])],
        ..Filters::default()
    };
    assert_eq!(site.ids(&Search::Filters(changed)), [5, 3, 2]);
}

#[test]
fn how_a_result_looks() {
    let site = Site::new();
    let address: SiteUrl = SiteUrl::parse("https://example.atlassian.net").unwrap();
    let show = |words: &str, id, what| {
        let search = Search::Filters(Filters {
            words: words.into(),
            ..Filters::default()
        });
        rows(
            &site.store,
            &site.known(),
            &search,
            &[Hit { what, id }],
            &address,
        )
        .unwrap()
        .remove(0)
    };
    let row = show("butter cafe", 4, What::Page);
    assert_eq!(&row.title.text[row.title.marks[0].clone()], "Café");
    let piece = row.piece.unwrap();
    assert_eq!(piece.text, "Soup, better butter");
    assert_eq!(&piece.text[piece.marks[0].clone()], "butter");
    // Without the overview of the space.
    assert_eq!(row.above, ["Rounding"]);
    assert_eq!(
        (row.space.as_deref(), row.by.as_deref()),
        (Some("People"), Some("Ann Café"))
    );
    let file = show("invoice", 21, What::File);
    assert_eq!(
        file.of,
        Of::File {
            id: "att21".into(),
            page: Some(3)
        }
    );
    assert_eq!(file.above, ["Rounding"]);
}

#[test]
fn piece_around_the_word() {
    let leaves = Typed::new("needle").unwrap().unwrap().leaves();
    let text = format!(
        "{}Needles here {}",
        "héy straw ".repeat(80),
        "tail ".repeat(200)
    );
    let found = piece(&leaves, &text).unwrap();
    assert!(found.text.starts_with('…') && found.text.ends_with('…'));
    assert!(found.text.len() < PIECE + 20);
    assert_eq!(&found.text[found.marks[0].clone()], "Needles");
    let long = piece(&leaves, &"é".repeat(5000)).unwrap();
    assert!(long.text.len() <= PIECE);
    // The words of a phrase only count together.
    let leaves = Typed::new("\"the admin\"").unwrap().unwrap().leaves();
    let found = piece(&leaves, "the page of the admin").unwrap();
    assert_eq!(&found.text[found.marks[0].clone()], "the admin");
    assert_eq!(found.marks.len(), 1);
}

#[test]
fn restricted_page() {
    let mut site = Site::new();
    site.store.visit(2, at(1)).unwrap();
    site.store.remove(&[2, 3]).unwrap();
    assert!(site.quick("").content.is_empty());
    assert_eq!(site.quick_ids("invoice"), [5]);
    // With its file.
    assert_eq!(site.typed("invoice"), [5]);
    assert_eq!(labels(&site.known(), None), [("q1".into(), 1)]);
}

#[test]
fn query_with_odd_words() {
    let site = Site::new();
    let cql = |text: &str| {
        let search = Search::Cql(text.into());
        advanced(&site.store, &site.known(), &search, &now()).unwrap()
    };
    // No words to look for isn't a query without conditions.
    let found = cql("siteSearch ~ currentUser()");
    assert!(found.is_err() || found.is_ok_and(|it| it.hits.is_empty()));
    let text = "type = page and siteSearch ~ \"*hum\"";
    let error = cql(text).err().unwrap();
    assert_eq!(&text[error.at..], "*hum\"");
    // Not the same words before it, and not the start for words with quotes in them.
    let text = "label = \"*hum\" and siteSearch ~ \"*hum\"";
    let error = cql(text).err().unwrap();
    assert_eq!(error.at, text.rfind("*hum").unwrap());
    let text = r#"siteSearch ~ "\"roof work\" *hum""#;
    assert!(cql(text).err().unwrap().at >= 13);
}

#[test]
fn forgets_at_once() {
    let mut site = Site::new();
    let mut known = site.known();
    known.forget(&[2, 3]);
    site.store.remove(&[2, 3]).unwrap();
    // The same as when all of it is read again, so what stayed still has its own title.
    let again = site.known();
    for typed in ["invoice", "cafe", "ijs", "without"] {
        let of = |known: &Known| quick(&site.store, known, typed, 10).unwrap();
        let (now, later) = (of(&known), of(&again));
        assert_eq!(now.content, later.content, "{typed}");
        assert!(now.files.is_empty(), "{typed}");
    }
    assert!(known.get(3).is_none());
    assert_eq!(known.get(5).unwrap().title, "IJsland trip");
}

#[test]
fn labels_with_counts() {
    let site = Site::new();
    let known = site.known();
    // Not those of an archived space, unless it is about that one.
    assert_eq!(labels(&known, None), [("q1".into(), 2), ("vat".into(), 2)]);
    assert_eq!(labels(&known, Some(8)), [("vat".into(), 1)]);
    assert_eq!(related(&known, None, &["vat".into()]), [("q1".into(), 1)]);
    // Each count is what a click shows.
    for (label, count) in labels(&known, None) {
        assert_eq!(site.ids(&with(Filters::labels(&[label]))).len(), count);
    }
}

#[test]
fn places_by_name() {
    let known = Site::new().known();
    let named = |words: &[&str], space: u64, max: usize| {
        let found = known.named(words, space, max, |_| true).into_iter();
        found.map(|it| it.id).collect::<Vec<_>>()
    };
    assert_eq!(named(&[], 8, 10), [7], "only of the space");
    assert_eq!(named(&["cafe", "the"], 7, 10), [4]);
    // The archived space only when someone is in it.
    assert_eq!(named(&["invoice"], 7, 10), [2]);
    assert_eq!(named(&["invoice"], 8, 10), [7, 2]);
    assert_eq!(named(&["invoice"], 8, 1), [7]);
    // What doesn't fit takes no room from what does.
    let first = named(&[], 7, 1)[0];
    let fits = known.named(&[], 7, 1, |it| it.id != first);
    assert!(fits.len() == 1 && fits[0].id != first);
}
