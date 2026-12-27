use std::{collections::HashMap, time::Instant};

use chrono_tz::{Europe::Amsterdam, UTC};
use serde_json::{Value as Json, json};

use super::*;

/// Every type of the documentation with a value. Those of text, number, tag and checkbox are as the
/// test site gave them on 2026-12-27.
fn every_type() -> Vec<(&'static str, Json)> {
    let tag = |id: &str| json!({"id": id, "label": format!("Tag {id}")});
    vec![
        ("text", json!({"plain": "Één\nregel", "rich": null})),
        (
            "aiSummary",
            json!({"plain": "Short", "rich": null, "metadata": null}),
        ),
        ("number", json!({"value": "0.05"})),
        ("checkbox", json!({"value": true})),
        ("date", json!({"value": "2026-12-24"})),
        ("select", json!({"value": [tag("b"), tag("a")]})),
        (
            "hyperlink",
            json!({"value": [{"url": "https://x.nl/a?b&c", "label": "Site"}]}),
        ),
        ("user", json!({"value": [{"accountId": "kim"}]})),
        ("attachment", json!({"value": [{"mediaId": "m1"}]})),
        (
            "jiraIssue",
            json!({"value": [{"key": "AB-1", "cloudId": "c"}]}),
        ),
        ("pageLink", json!({"value": [{"contentId": "7"}]})),
        ("entryLink", json!({"value": [{"entryId": "e9"}]})),
        ("entryDetails", json!({"value": null})),
        ("backlink", json!({"value": null})),
        ("pageDetails", json!({"value": null})),
        ("pageLabels", json!({"value": null})),
        ("pageStatus", json!({"value": null})),
        ("jiraIssueDetails", json!({"value": null})),
        ("rating", json!({"value": "4 stars"})),
    ]
}

fn cell(kind: &str, value: Json) -> Json {
    let mut cell = value;
    cell["type"] = json!(kind);
    cell
}

/// A database with one field `f` of this type, with a cell per entry. Entries are called 0, 1...
fn column(kind: &str, settings: Json, cells: &[Json]) -> Database {
    let field = json!({"id": "f", "name": "Field", "type": kind, "settings": settings});
    let entries = cells
        .iter()
        .enumerate()
        .map(|(at, it)| json!({"id": at.to_string(), "values": {"f": cell(kind, it.clone())}}));
    let names = HashMap::from([
        (Ref::Person("kim".into()), "Kim Sample".into()),
        (Ref::Person("bo".into()), "Bo Sample".into()),
    ]);
    Database::read(Some(&[field]), &entries.collect::<Vec<_>>(), names)
}

fn values(kind: &str, values: &[Json]) -> Database {
    let cells: Vec<_> = values.iter().map(|it| json!({"value": it})).collect();
    column(kind, json!({}), &cells)
}

fn texts(texts: &[&str]) -> Database {
    let cells: Vec<_> = texts
        .iter()
        .map(|it| json!({"plain": it, "rich": null}))
        .collect();
    column("text", json!({}), &cells)
}

fn on(id: &str) -> On {
    On {
        id: id.into(),
        name: format!("Old {id}"),
    }
}

fn rule(id: &str, test: Test, wanted: Wanted) -> Filter {
    let on = on(id);
    Filter::Rule(Rule { on, test, wanted })
}

fn filtered(filters: Filter) -> View {
    View {
        filters,
        ..View::default()
    }
}

fn sorted(is_down: bool) -> View {
    View {
        sorts: vec![Sort {
            on: on("f"),
            is_down,
        }],
        ..View::default()
    }
}

/// The names of the entries, one after the other.
fn ids(shown: &Shown) -> String {
    let ids: Vec<_> = shown.entries.iter().map(|it| &*it.id).collect();
    ids.join(" ")
}

fn some(ids: &[&str]) -> Wanted {
    let tag = |id: &&str| Tag {
        id: id.to_string(),
        label: id.to_string(),
    };
    Wanted::Some(ids.iter().map(tag).collect())
}

fn text(text: &str) -> Wanted {
    Wanted::Text(text.into())
}

fn day(text: &str) -> Wanted {
    Wanted::Day(text.parse().unwrap())
}

#[test]
fn every_type_is_read() {
    let types = every_type();
    let fields = types.iter().map(|(kind, _)| {
        json!({"id": kind, "name": kind, "description": null, "type": kind, "settings": {}})
    });
    let fields: Vec<_> = fields.collect();
    let cells = types
        .iter()
        .map(|(kind, it)| (kind.to_string(), cell(kind, it.clone())));
    let entry = json!({"id": "1", "values": cells.collect::<serde_json::Map<_, _>>()});
    let database = Database::read(Some(&fields), &[entry], HashMap::new());
    assert_eq!((database.unread, database.has_fields), (0, true));
    let said = database.fields.iter().map(|field| {
        let value = database.entries[0].value(&field.id);
        database.text(field, value, UTC).into_owned()
    });
    let expected = [
        "Één\nregel",
        "Short",
        "0.05",
        "Yes",
        "2026-12-24",
        "Tag b, Tag a",
        "Site",
        "Unknown person",
        "Unknown file",
        "AB-1",
        "Unknown page",
        "Unknown entry",
        HIDDEN,
        HIDDEN,
        HIDDEN,
        HIDDEN,
        HIDDEN,
        HIDDEN,
        "4 stars",
    ];
    assert_eq!(said.collect::<Vec<_>>(), expected);
    let unknown = database
        .fields
        .iter()
        .filter(|it| matches!(it.kind, Kind::Unknown(_)));
    assert_eq!(unknown.count(), 1);
    // Each of them, when nobody filled it in.
    for (kind, _) in &types[..12] {
        let empty = cell(kind, json!({"value": null, "plain": null, "rich": null}));
        let database = column(kind, json!({}), &[empty]);
        let expected = match *kind {
            "checkbox" => Value::Checked(false),
            _ => Value::Empty,
        };
        assert_eq!(*database.entries[0].value("f"), expected, "{kind}");
    }
}

#[test]
fn null_is_not_empty() {
    let database = values("pageStatus", &[Json::Null]);
    let field = &database.fields[0];
    let value = database.entries[0].value("f");
    assert_eq!(*value, Value::Hidden);
    assert_eq!(database.text(field, value, UTC), HIDDEN);
    for kind in [SumKind::Count, SumKind::Empty, SumKind::PercentEmpty] {
        assert_eq!(sum(kind, [value]), Total::Unknown);
    }
    // Nobody can filter, sort or count on it, and a view that does says so.
    let mut view = sorted(false);
    view.filters = rule("f", Test::Empty, Wanted::Nothing);
    view.sums.insert("f".into(), SumKind::Empty);
    let shown = view.apply(&database, UTC);
    assert_eq!(ids(&shown), "0");
    let left_out = |part| LeftOut {
        field: "Field".into(),
        part,
        why: Why::Kind,
    };
    let all = [Part::Filter, Part::Sort, Part::Sum].map(left_out);
    assert_eq!(shown.left_out, all);
}

#[test]
fn unreadable_values() {
    for (kind, value) in [
        ("number", json!("+1")),
        ("number", json!("inf")),
        ("number", json!("1e999")),
        ("number", json!(5)),
        ("date", json!("2026-02-30")),
        ("checkbox", json!("true")),
        // A part would look like everything.
        ("select", json!([{"id": "a", "label": "A"}, {"id": "b"}])),
        ("user", json!([{"name": "Kim"}])),
    ] {
        let database = values(kind, &[value.clone(), Json::Null]);
        let read = database.entries[0].value("f");
        assert!(
            matches!(read, Value::Unknown(_)),
            "{kind} {value}: {read:?}"
        );
        let filled = filtered(rule("f", Test::Empty, Wanted::Nothing)).apply(&database, UTC);
        if kind != "checkbox" {
            assert_eq!(ids(&filled), "1", "{kind} {value}");
        }
        // After what is known, before what is empty.
        let mut both = database.entries.clone();
        both.reverse();
        let database = Database {
            entries: both,
            ..database
        };
        let first = if kind == "checkbox" { "1 0" } else { "0 1" };
        assert_eq!(
            ids(&sorted(true).apply(&database, UTC)),
            first,
            "{kind} {value}"
        );
    }
    let odd = [json!({"name": "No id"}), json!({"id": "1", "values": {}})];
    let database = Database::read(Some(&odd[..1]), &odd, HashMap::new());
    assert_eq!(
        (
            database.unread,
            database.unread_fields,
            database.entries.len()
        ),
        (1, 1, 1)
    );
}

#[test]
fn text_without_words() {
    let doc = |content: Json| json!({"type": "doc", "version": 1, "content": content});
    let picture =
        doc(json!([{"type": "mediaSingle", "content": [{"type": "media", "attrs": {}}]}]));
    let cells = [
        json!({"plain": null, "rich": doc(json!([{"type": "paragraph"}]))}),
        json!({"plain": null, "rich": picture}),
        json!({"plain": "", "rich": null}),
    ];
    let database = column("text", json!({}), &cells);
    let shown = filtered(rule("f", Test::Empty, Wanted::Nothing)).apply(&database, UTC);
    assert_eq!(ids(&shown), "0 2");
    let value = database.entries[1].value("f");
    assert_eq!(database.text(&database.fields[0], value, UTC), HIDDEN);
}

#[test]
fn every_test() {
    let tag = |id: &str| json!({"id": id, "label": id.to_uppercase()});
    let links = json!([{"url": "https://x.nl/one", "label": "Één"}, {"url": "https://y.nl"}]);
    let numbers = values(
        "number",
        &[json!("-2"), json!("0"), Json::Null, json!("10")],
    );
    let texts = texts(&["Offerte Één", "offerte", "", "Invoice"]);
    let checks = values("checkbox", &[json!(true), json!(false), Json::Null]);
    let days = values(
        "date",
        &[
            json!("2026-12-23"),
            json!("2026-12-24"),
            Json::Null,
            // Already the 25th in Amsterdam.
            json!("2026-12-24T23:30Z"),
            json!("2026-12-24T10:00:00.123+01:00"),
        ],
    );
    let tags = values(
        "select",
        &[
            json!([tag("b"), tag("a")]),
            json!([tag("b")]),
            Json::Null,
            json!([tag("c")]),
        ],
    );
    let links = values(
        "hyperlink",
        &[links, json!([{"url": "https://z.nl"}]), Json::Null],
    );
    let person = |id: &str| json!([{"accountId": id}]);
    let people = values(
        "user",
        &[person("kim"), person("bo"), Json::Null, person("gone")],
    );
    let issue = |key: &str| json!([{"key": key}]);
    let issues = values("jiraIssue", &[issue("AB-1"), issue("AB-2"), Json::Null]);
    let page = |id: &str| json!([{"contentId": id}]);
    let mut pages = values("pageLink", &[page("7"), page("8"), Json::Null]);
    pages.names.insert(Ref::Page("7".into()), "Plan".into());
    pages.names.insert(Ref::Page("8".into()), "Notes".into());
    let entry = |id: &str| json!([{"entryId": id}]);
    let mut entries = values("entryLink", &[entry("7"), entry("8"), Json::Null]);
    for (id, name) in [("7", "Plan"), ("8", "Notes")] {
        let id = Ref::Entry {
            id: id.into(),
            database: None,
        };
        entries.names.insert(id, name.into());
    }
    let files = values("attachment", &[json!([{"mediaId": "1"}]), Json::Null]);
    use Test::*;
    let number = Wanted::Number;
    let nothing = Wanted::Nothing;
    let eve = || day("2026-12-24");
    for (database, test, wanted, expected) in [
        (&texts, Is, text(" OFFERTE "), "1"),
        (&texts, IsNot, text("offerte"), "0 2 3"),
        (&texts, Contains, text("een"), "0"),
        (&texts, Lacks, text("offerte"), "2 3"),
        (&texts, Empty, nothing.clone(), "2"),
        (&texts, Filled, nothing.clone(), "0 1 3"),
        (&numbers, Is, number(0.0), "1"),
        (&numbers, IsNot, number(0.0), "0 2 3"),
        (&numbers, Less, number(0.0), "0"),
        (&numbers, AtMost, number(0.0), "0 1"),
        (&numbers, More, number(0.0), "3"),
        (&numbers, AtLeast, number(0.0), "1 3"),
        (&numbers, Empty, nothing.clone(), "2"),
        (&numbers, Filled, nothing.clone(), "0 1 3"),
        (&checks, Is, Wanted::Checked(true), "0"),
        (&checks, Is, Wanted::Checked(false), "1 2"),
        (&checks, IsNot, Wanted::Checked(true), "1 2"),
        (&days, Is, eve(), "1 4"),
        (&days, IsNot, eve(), "0 2 3"),
        (&days, Less, eve(), "0"),
        (&days, AtMost, eve(), "0 1 4"),
        (&days, More, eve(), "3"),
        (&days, AtLeast, eve(), "1 3 4"),
        (&days, Empty, nothing.clone(), "2"),
        (&days, Filled, nothing.clone(), "0 1 3 4"),
        // Measured in Confluence: exactly these.
        (&tags, Is, some(&["b"]), "1"),
        (&tags, Is, some(&["a", "b"]), "0"),
        (&tags, IsNot, some(&["b"]), "0 2 3"),
        (&tags, Contains, some(&["b"]), "0 1"),
        (&tags, Contains, some(&["a", "c"]), "0 3"),
        (&tags, Contains, text("a"), "0"),
        (&tags, Lacks, some(&["b"]), "2 3"),
        (&tags, Lacks, text("b"), "2 3"),
        (&tags, Empty, nothing.clone(), "2"),
        (&tags, Filled, nothing.clone(), "0 1 3"),
        (&links, Is, text("een"), "0"),
        (&links, Is, text("https://y.nl"), "0"),
        (&links, IsNot, text("https://z.nl"), "0 2"),
        (&links, Contains, text("x.nl"), "0"),
        (&links, Lacks, text("x.nl"), "1 2"),
        (&links, Empty, nothing.clone(), "2"),
        (&links, Filled, nothing.clone(), "0 1"),
        (&people, Is, some(&["kim"]), "0"),
        (&people, IsNot, some(&["kim"]), "1 2 3"),
        (&people, Contains, some(&["kim", "gone"]), "0 3"),
        (&people, Lacks, some(&["kim"]), "1 2 3"),
        (&people, Empty, nothing.clone(), "2"),
        (&people, Filled, nothing.clone(), "0 1 3"),
        (&issues, Is, some(&["AB-1"]), "0"),
        (&issues, IsNot, some(&["AB-1"]), "1 2"),
        (&issues, Contains, text("ab-2"), "1"),
        (&issues, Lacks, text("ab-2"), "0 2"),
        (&issues, Empty, nothing.clone(), "2"),
        (&issues, Filled, nothing.clone(), "0 1"),
        (&pages, Is, some(&["7"]), "0"),
        (&pages, IsNot, some(&["7"]), "1 2"),
        (&pages, Contains, text("pla"), "0"),
        (&pages, Lacks, some(&["7"]), "1 2"),
        (&pages, Empty, nothing.clone(), "2"),
        (&pages, Filled, nothing.clone(), "0 1"),
        (&entries, Is, some(&["7"]), "0"),
        (&entries, IsNot, some(&["7"]), "1 2"),
        (&entries, Contains, text("note"), "1"),
        (&entries, Lacks, text("note"), "0 2"),
        (&entries, Empty, nothing.clone(), "2"),
        (&entries, Filled, nothing.clone(), "0 1"),
        (&files, Empty, nothing.clone(), "1"),
        (&files, Filled, nothing.clone(), "0"),
        // Someone is still typing.
        (&texts, Is, nothing.clone(), "0 1 2 3"),
        (&texts, Lacks, text(" "), "0 1 2 3"),
        (&tags, Is, some(&[]), "0 1 2 3"),
    ] {
        let what = format!("{:?} {test:?} {wanted:?}", database.fields[0].kind);
        let shown = filtered(rule("f", test, wanted)).apply(database, Amsterdam);
        assert_eq!(ids(&shown), expected, "{what}");
        assert_eq!((shown.left_out.len(), shown.unsure), (0, 0), "{what}");
    }
}

#[test]
fn someone_without_a_name() {
    let person = |ids: &[&str]| {
        json!(
            ids.iter()
                .map(|id| json!({"accountId": id}))
                .collect::<Vec<_>>()
        )
    };
    let all = [
        person(&["gone"]),
        person(&["gone", "kim"]),
        person(&["bo"]),
        Json::Null,
    ];
    let database = values("user", &all);
    // It can be a Kim, so it is in neither, and the view says that one is missing.
    for (test, expected) in [(Test::Contains, "1"), (Test::Lacks, "2 3")] {
        let shown = filtered(rule("f", test, text("kim"))).apply(&database, UTC);
        assert_eq!((&*ids(&shown), shown.unsure), (expected, 1));
    }
    // Another rule can decide it.
    let sure = rule("f", Test::Contains, some(&["gone"]));
    let either = Filter::Any(vec![rule("f", Test::Contains, text("kim")), sure]);
    let shown = filtered(either).apply(&database, UTC);
    assert_eq!((&*ids(&shown), shown.unsure), ("0 1", 0));
    for (is_down, expected) in [(false, "2 1 0 3"), (true, "1 2 0 3")] {
        assert_eq!(ids(&sorted(is_down).apply(&database, UTC)), expected);
    }
}

#[test]
fn groups_in_groups() {
    let database = values("number", &["1", "2", "3", "4", "5"].map(|it| json!(it)));
    let is = |number| rule("f", Test::Is, Wanted::Number(number));
    let more = rule("f", Test::More, Wanted::Number(1.0));
    let any = Filter::Any(vec![
        is(1.0),
        is(2.0),
        Filter::All(vec![more.clone(), is(4.0)]),
    ]);
    let shown = |filter| ids(&filtered(filter).apply(&database, UTC));
    assert_eq!(shown(any.clone()), "0 1 3");
    assert_eq!(shown(Filter::All(vec![any, more])), "1 3");
    // An empty group asks nothing.
    let empty = || Filter::Any(Vec::new());
    assert_eq!(shown(empty()), "0 1 2 3 4");
    assert_eq!(shown(Filter::Any(vec![empty(), is(2.0)])), "1");
}

#[test]
fn field_is_gone() {
    let database = values("number", &[json!("2"), json!("1")]);
    let gone = || rule("x", Test::Is, text("a"));
    let view = View {
        filters: Filter::Any(vec![
            gone(),
            rule("f", Test::Is, Wanted::Number(1.0)),
            gone(),
        ]),
        sorts: vec![Sort {
            on: on("y"),
            is_down: false,
        }],
        sums: BTreeMap::from([("x".into(), SumKind::Count)]),
        ..View::default()
    };
    let shown = view.apply(&database, UTC);
    assert_eq!(ids(&shown), "1");
    let left_out = |field: &str, part| LeftOut {
        field: field.into(),
        part,
        why: Why::Gone,
    };
    let all = [
        left_out("Old x", Part::Filter),
        left_out("Old y", Part::Sort),
    ];
    assert_eq!(shown.left_out, all);
    // It became another kind of field.
    let other = filtered(rule("f", Test::Is, text("a"))).apply(&database, UTC);
    assert_eq!(ids(&other), "0 1");
    assert_eq!(
        (&*other.left_out[0].field, other.left_out[0].why),
        ("Field", Why::Kind)
    );
    // Alone in its group it asks nothing, instead of hiding everything.
    let alone = filtered(Filter::Any(vec![gone()])).apply(&database, UTC);
    assert_eq!(ids(&alone), "0 1");
}

#[test]
fn fields_come_later() {
    let tag = json!({"id": "a", "label": "A"});
    let values = json!({"f": {"type": "select", "value": [tag]}, "g": {"type": "text", "plain": null, "rich": null}});
    let entries = [json!({"id": "0", "values": values})];
    for fields in [None, Some(&[][..])] {
        let database = Database::read(fields, &entries, HashMap::new());
        assert!(!database.has_fields);
        let names: Vec<_> = database.fields.iter().map(|it| &*it.name).collect();
        assert_eq!(names, ["Field 1", "Field 2"]);
        assert_eq!(database.fields[0].options[0].label, "A");
        // The filters work already.
        let shown = filtered(rule("f", Test::Is, some(&["b"]))).apply(&database, UTC);
        assert_eq!(ids(&shown), "");
    }
    // Nobody may hear that a field is gone when nobody knows.
    let database = Database::read(None, &[], HashMap::new());
    let shown = filtered(rule("f", Test::Is, some(&["b"]))).apply(&database, UTC);
    assert!(shown.left_out.is_empty());
    let database = Database::read(Some(&[]), &[], HashMap::new());
    assert!(database.has_fields);
}

#[test]
fn sorting() {
    let numbers = values(
        "number",
        &[json!("10"), Json::Null, json!("9"), json!("-1.5")],
    );
    let words = texts(&["Item 10", "item 2", "", "Één", "Item 2b", "Zed", "007", "8"]);
    let days = values(
        "date",
        &[
            json!("2026-12-24T09:00Z"),
            json!("2026-12-24"),
            Json::Null,
            json!("2026-01-05"),
            json!("2026-12-24T10:30+02:00"),
        ],
    );
    let checks = values("checkbox", &[json!(true), json!(false), json!(true)]);
    let option = |id: &str| json!({"id": id, "label": id});
    let cells = [
        json!([option("a")]),
        Json::Null,
        json!([option("z")]),
        json!([option("a"), option("z")]),
    ];
    let cells: Vec<_> = cells.iter().map(|it| json!({"value": it})).collect();
    // The order of the options isn't the one of the alphabet.
    let tags = column(
        "select",
        json!({"options": [option("z"), option("a")]}),
        &cells,
    );
    let issue = |key: &str| json!([{"key": key}]);
    let issues = values("jiraIssue", &[issue("AB-10"), issue("AB-9")]);
    let links = values(
        "hyperlink",
        &[json!([{"url": "b"}]), json!([{"url": "c", "label": "a"}])],
    );
    for (database, up, down) in [
        (&numbers, "3 2 0 1", "0 2 3 1"),
        (&words, "6 7 3 1 4 0 5 2", "5 0 4 1 3 7 6 2"),
        (&days, "3 1 4 0 2", "0 4 1 3 2"),
        (&checks, "1 0 2", "0 2 1"),
        (&tags, "2 3 0 1", "0 3 2 1"),
        (&issues, "1 0", "0 1"),
        (&links, "1 0", "0 1"),
    ] {
        let kind = &database.fields[0].kind;
        assert_eq!(ids(&sorted(false).apply(database, UTC)), up, "{kind:?}");
        assert_eq!(ids(&sorted(true).apply(database, UTC)), down, "{kind:?}");
    }
}

/// Two fields, where the first has the same value twice.
fn two_fields() -> Database {
    let field = |id: &str, kind: &str| json!({"id": id, "name": id, "type": kind, "settings": {}});
    let entries = [("1", "b"), ("2", "a"), ("1", "a")].iter().enumerate();
    let entries = entries.map(|(at, (number, text))| {
        json!({"id": at.to_string(), "values": {
            "n": {"type": "number", "value": number},
            "t": {"type": "text", "plain": text, "rich": null},
        }})
    });
    let fields = [field("n", "number"), field("t", "text")];
    Database::read(Some(&fields), &entries.collect::<Vec<_>>(), HashMap::new())
}

#[test]
fn several_sorts_and_columns() {
    let database = two_fields();
    let sort = |id: &str, is_down| Sort {
        on: on(id),
        is_down,
    };
    let mut view = View {
        sorts: vec![sort("n", true), sort("t", false)],
        order: vec!["gone".into(), "t".into()],
        ..View::default()
    };
    view.sums.insert("n".into(), SumKind::Sum);
    let shown = view.apply(&database, UTC);
    assert_eq!(ids(&shown), "1 2 0");
    let names: Vec<_> = shown.fields.iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["t", "n"]);
    assert_eq!(shown.sums["n"], Total::Number(4.0));
    // The sum is of what is shown.
    view.filters = rule("t", Test::Is, text("a"));
    assert_eq!(view.apply(&database, UTC).sums["n"], Total::Number(3.0));
    view.hidden.insert("n".into());
    let shown = view.apply(&database, UTC);
    assert_eq!((shown.fields.len(), shown.sums.len()), (1, 0));
    assert_eq!(ids(&shown), "1 2");
    // It comes back from a file, also one from before there was more in it.
    let json = serde_json::to_string(&view).unwrap();
    assert_eq!(serde_json::from_str::<View>(&json).unwrap(), view);
    let old: View = serde_json::from_str(r#"{"name": "Mine"}"#).unwrap();
    assert_eq!(old.apply(&database, UTC).entries.len(), 3);
}

#[test]
fn sums() {
    use SumKind::*;
    let numbers = values(
        "number",
        &[json!("0.1"), json!("0.2"), Json::Null, json!("0.10")],
    );
    let of = |database: &Database, kind| {
        let values = database.entries.iter().map(|it| it.value("f"));
        sum(kind, values).text(kind, &database.fields[0])
    };
    for (kind, expected) in [
        (Count, "3"),
        (Unique, "2"),
        (Empty, "1"),
        (PercentEmpty, "25%"),
        (Sum, "0.4"),
        (Average, "0.1333"),
        (Smallest, "0.1"),
        (Largest, "0.2"),
    ] {
        assert_eq!(of(&numbers, kind).as_deref(), Some(expected), "{kind:?}");
    }
    let tag = |id: &str| json!({"id": id, "label": id});
    let tags = values(
        "select",
        &[
            json!([tag("a"), tag("b")]),
            json!([tag("b"), tag("a")]),
            Json::Null,
        ],
    );
    assert_eq!(of(&tags, Unique).as_deref(), Some("1"));
    assert_eq!(of(&tags, PercentEmpty).as_deref(), Some("33.3%"));
    let none = values("number", &[Json::Null]);
    assert_eq!(of(&none, Sum).as_deref(), Some("0"));
    for kind in [Average, Smallest, Largest] {
        assert_eq!(of(&none, kind), None);
    }
    assert_eq!(sum(PercentEmpty, []), Total::Nothing);
    // One that can't be read makes the sum wrong, but it is there.
    let odd = values("number", &[json!("1"), json!("one")]);
    assert_eq!(of(&odd, Sum).as_deref(), Some("Unknown"));
    assert_eq!(of(&odd, Count).as_deref(), Some("2"));
    let many = values("number", &vec![json!("0.1"); 10_000]);
    assert_eq!(of(&many, Sum).as_deref(), Some("1000"));
    let nearly = sum(
        PercentEmpty,
        std::iter::repeat_n(&Value::Empty, 9_999).chain([&Value::Checked(true)]),
    );
    assert_eq!(
        nearly.text(PercentEmpty, &none.fields[0]).as_deref(),
        Some("99.99%")
    );
}

#[test]
fn numbers_as_people_see_them() {
    for (format, number, expected) in [
        (json!({"type": "percent"}), 0.05, "5%"),
        (json!({"type": "percent"}), 0.07, "7%"),
        (
            json!({"type": "percent", "decimalPlaces": 1}),
            0.12345,
            "12.3%",
        ),
        (
            json!({"type": "currency", "prefix": "€ ", "decimalPlaces": 2}),
            -5.0,
            "-€ 5.00",
        ),
        (json!({"type": "custom", "suffix": " km"}), 1.5, "1.5 km"),
        (json!({"type": "number", "decimalPlaces": 0}), -0.2, "0"),
        (
            json!({"type": "number", "decimalPlaces": 4_000_000_000u64}),
            1.0,
            "1.000000000000000",
        ),
    ] {
        let value = json!({"value": number.to_string()});
        let database = column("number", json!({"format": format}), &[value]);
        let field = &database.fields[0];
        assert_eq!(
            database.text(field, database.entries[0].value("f"), UTC),
            expected
        );
    }
}

#[test]
fn formula_in_csv() {
    let formula = "=HYPERLINK(1)";
    let mut types = every_type();
    types[0].1 = json!({"plain": formula, "rich": null});
    types[5].1 = json!({"value": [{"id": "a", "label": "+a"}]});
    types[6].1 = json!({"value": [{"url": "https://x.nl", "label": "@b, c"}]});
    types[18].1 = json!({"value": "-1+1"});
    let fields = types.iter().map(
        |(kind, _)| json!({"id": kind, "name": format!("={kind}"), "type": kind, "settings": {}}),
    );
    let fields: Vec<_> = fields.collect();
    let cells = types
        .iter()
        .map(|(kind, it)| (kind.to_string(), cell(kind, it.clone())));
    let entry = json!({"id": "1", "values": cells.collect::<serde_json::Map<_, _>>()});
    let names = HashMap::from([(Ref::Person("kim".into()), "=Kim".into())]);
    let database = Database::read(Some(&fields), &[entry], names);
    let mut out = Vec::new();
    csv(
        &mut out,
        &database,
        &View::default().apply(&database, UTC),
        UTC,
    )
    .unwrap();
    let file = String::from_utf8(out).unwrap();
    let mut lines = file.lines();
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with("\u{feff}'=text,'=aiSummary,")
    );
    let hidden = [HIDDEN; 6].join(",");
    let expected = format!(
        "'=HYPERLINK(1),Short,0.05,Yes,2026-12-24,'+a,\"'@b, c https://x.nl\",'=Kim,Unknown file,\
         AB-1,Unknown page,Unknown entry,{hidden},'-1+1"
    );
    assert_eq!(lines.next().unwrap(), expected);
    // A negative number is a number.
    let numbers = values("number", &[json!("-5")]);
    let mut out = Vec::new();
    csv(
        &mut out,
        &numbers,
        &View::default().apply(&numbers, UTC),
        UTC,
    )
    .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "\u{feff}Field\r\n-5\r\n");
}

#[test]
fn html_table() {
    let words = texts(&["<b>&\"\nüber"]);
    let shown = View::default().apply(&words, UTC);
    let around = |cell: &str| {
        format!(
            "<meta charset=\"utf-8\"><table><thead><tr><th>Field</th></tr></thead><tbody><tr>\
             <td>{cell}</td></tr></tbody></table>"
        )
    };
    let expected = around("&lt;b&gt;&amp;&quot;<br>über");
    assert_eq!(html(&words, &shown, UTC), expected);
    let links =
        json!([{"url": "https://x.nl/?a&b", "label": "<x>"}, {"url": "javascript:alert(1)"}]);
    let links = values("hyperlink", &[links]);
    let shown = View::default().apply(&links, UTC);
    let expected = around("<a href=\"https://x.nl/?a&amp;b\">&lt;x&gt;</a>, javascript:alert(1)");
    assert_eq!(html(&links, &shown, UTC), expected);
}

#[test]
fn entry_twice() {
    let entry = |id: &str, value: &str| json!({"id": id, "values": {"f": {"type": "number", "value": value}}});
    let field = json!({"id": "f", "name": "Field", "type": "number", "settings": {}});
    let entries = [
        entry("1", "1"),
        entry("2", "2"),
        entry("1", "5"),
        json!({"values": {}}),
    ];
    let database = Database::read(Some(&[field.clone(), field]), &entries, HashMap::new());
    assert_eq!((database.fields.len(), database.unread), (1, 1));
    let mut view = View::default();
    view.sums.insert("f".into(), SumKind::Sum);
    let shown = view.apply(&database, UTC);
    assert_eq!(
        (&*ids(&shown), shown.sums["f"]),
        ("1 2", Total::Number(7.0))
    );
    // The screen can say that one is missing.
    assert_eq!(shown.unread, 1);
    // A copy that can't be read isn't missing, and two of them are one entry.
    let odd = |id: &str| json!({"id": id});
    let entries = [entry("1", "1"), odd("1"), odd("2"), odd("2")];
    let database = Database::read(None, &entries, HashMap::new());
    assert_eq!((database.entries.len(), database.unread), (1, 1));
}

#[test]
fn unknown_in_a_filter() {
    // The second has no such field yet, and the third can't be read.
    let mut database = values(
        "number",
        &[Json::Null, json!("1"), json!("one"), json!("2")],
    );
    let new = Entry {
        id: "1".into(),
        values: BTreeMap::new(),
    };
    database.entries[1] = Arc::new(new);
    let one = Wanted::Number(1.0);
    for (test, expected, unsure) in [
        (Test::Empty, "0", 1),
        (Test::Filled, "2 3", 1),
        (Test::Is, "", 2),
        (Test::IsNot, "0 3", 2),
        (Test::Less, "", 2),
        (Test::AtLeast, "3", 2),
    ] {
        let shown = filtered(rule("f", test, one.clone())).apply(&database, UTC);
        assert_eq!(
            (&*ids(&shown), shown.unsure),
            (expected, unsure),
            "{test:?}"
        );
    }
    assert_eq!(ids(&sorted(false).apply(&database, UTC)), "3 1 2 0");
    let odd = values("select", &[json!("x"), Json::Null]);
    let shown = filtered(rule("f", Test::Lacks, some(&["a"]))).apply(&odd, UTC);
    assert_eq!((&*ids(&shown), shown.unsure), ("1", 1));
}

#[test]
fn unreadable_field_is_not_gone() {
    let field = |json: Json| Database::read(Some(&[json]), &[], HashMap::new());
    let filter = filtered(rule("f", Test::Empty, Wanted::Nothing));
    let nameless = field(json!({"id": "f", "type": "text"}));
    assert_eq!(filter.apply(&nameless, UTC).left_out, []);
    let without_id = field(json!({"name": "Field", "type": "text"}));
    assert_eq!(filter.apply(&without_id, UTC).left_out[0].why, Why::Unknown);
}

#[test]
fn layout_without_its_field() {
    let database = values("select", &[Json::Null]);
    let why = |layout, id: &str| {
        let view = View {
            layout,
            cover: Some(on(id)),
            group: Some(on(id)),
            ..View::default()
        };
        let left_out = view.apply(&database, UTC).left_out;
        left_out.first().map(|it| (it.part, it.why))
    };
    assert_eq!(why(Layout::Table, "x"), None);
    assert_eq!(why(Layout::Cards, "x"), Some((Part::Cover, Why::Gone)));
    assert_eq!(why(Layout::Board, "x"), Some((Part::Group, Why::Gone)));
    assert_eq!(why(Layout::Board, "f"), None);
    assert_eq!(why(Layout::Cards, "f"), Some((Part::Cover, Why::Kind)));
    assert_eq!(why(Layout::Timeline, "f"), Some((Part::Group, Why::Kind)));
}

#[test]
fn several_in_one_cell() {
    let links = |labels: [&str; 2]| json!(labels.map(|it| json!({"url": "u", "label": it})));
    let links = values("hyperlink", &[links(["c", "b"]), links(["d", "a"])]);
    assert_eq!(ids(&sorted(false).apply(&links, UTC)), "1 0");
    let people = |all: [&str; 2]| json!(all.map(|it| json!({"accountId": it})));
    let people = values(
        "user",
        &[json!([{"accountId": "kim"}]), people(["kim", "bo"])],
    );
    assert_eq!(ids(&sorted(false).apply(&people, UTC)), "1 0");
}

#[test]
fn one_key_on_two_sites() {
    let issue = |site: &str| json!([{"key": "AB-1", "cloudId": site}]);
    let database = values("jiraIssue", &[issue("a"), issue("b")]);
    let Value::Refs(refs) = database.entries[1].value("f") else {
        panic!("no work item");
    };
    let wanted = some(&[&refs[0].id()]);
    for test in [Test::Is, Test::Contains] {
        let shown = filtered(rule("f", test, wanted.clone())).apply(&database, UTC);
        assert_eq!(ids(&shown), "1");
    }
}

#[test]
fn renamed_tag_in_guessed_fields() {
    let entry = |id: &str, label: &str| json!({"id": id, "values": {"f": {"type": "select", "value": [{"id": "a", "label": label}]}}});
    let database = Database::read(
        None,
        &[entry("1", "Old"), entry("2", "New")],
        HashMap::new(),
    );
    assert_eq!(database.fields[0].options.len(), 1);
}

#[test]
fn formula_in_html() {
    let table = |database: &Database| html(database, &View::default().apply(database, UTC), UTC);
    let field = json!({"id": "f", "name": "=x", "type": "text", "settings": {}});
    let entry =
        json!({"id": "1", "values": {"f": {"type": "text", "plain": "a\n=1+1", "rich": null}}});
    let file = table(&Database::read(Some(&[field]), &[entry], HashMap::new()));
    assert!(
        file.contains("<th>'=x</th>") && file.contains("<td>a<br>'=1+1</td>"),
        "{file}"
    );
    let link = values(
        "hyperlink",
        &[json!([{"url": "https://x.nl", "label": "=1+1"}])],
    );
    assert!(table(&link).contains(">'=1+1</a>"));
    let cells = [json!({"value": "-5"})];
    assert!(table(&column("number", json!({}), &cells)).contains("<td>-5</td>"));
    for (suffix, expected) in [(" km", "<td>-5 km</td>"), ("+A1", "<td>'-5+A1</td>")] {
        let format = json!({"format": {"type": "custom", "suffix": suffix}});
        assert!(
            table(&column("number", format, &cells)).contains(expected),
            "{suffix}"
        );
    }
    // Someone chose these words too.
    let odd = json!({"format": {"type": "custom", "prefix": "=A1+"}});
    assert!(table(&column("number", odd, &cells)).contains("<td>'-=A1+5</td>"));
}

/// Run with `--release -- --ignored`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn ten_thousand_entries() {
    let field =
        |id: String, kind: &str| json!({"id": id, "name": id, "type": kind, "settings": {}});
    let mut fields = vec![field("n".into(), "number"), field("t".into(), "text")];
    fields.extend((0..20).map(|at| field(format!("x{at}"), "text")));
    let entries = (0..10_000u32).map(|id| {
        let mix = id * 7919 % 10_007;
        let words = format!("Één voorbeeld met wat woorden {mix}");
        let mut values = json!({
            "n": {"type": "number", "value": (mix % 100).to_string()},
            "t": {"type": "text", "plain": words, "rich": null},
        });
        for at in 0..20 {
            values[format!("x{at}")] = json!({"type": "text", "plain": words, "rich": null});
        }
        json!({"id": id.to_string(), "values": values})
    });
    let database = Database::read(Some(&fields), &entries.collect::<Vec<_>>(), HashMap::new());
    let sort = |id: &str| Sort {
        on: on(id),
        is_down: true,
    };
    let mut view = View {
        filters: Filter::All(vec![
            rule("t", Test::Contains, text("woorden")),
            rule("n", Test::More, Wanted::Number(4.0)),
        ]),
        sorts: vec![sort("n"), sort("t")],
        ..View::default()
    };
    view.sums.insert("n".into(), SumKind::Average);
    view.sums.insert("t".into(), SumKind::Unique);
    // The fastest, because other work on this computer only makes it slower.
    let times = (0..20).map(|_| {
        let start = Instant::now();
        let shown = view.apply(&database, Amsterdam);
        let time = start.elapsed();
        assert!(shown.entries.len() > 9_000);
        time
    });
    let fastest = times.min().unwrap();
    println!("a database of 10,000: {fastest:?}");
    assert!(fastest.as_millis() < 100, "{fastest:?}");
}

#[test]
fn typed_numbers() {
    let percent = json!({"format": {"type": "percent"}});
    let database = column("number", percent, &[json!({"value": "0.07"})]);
    let field = &database.fields[0];
    assert_eq!(field.shown_number(0.07), 7.0);
    let typed = |number| match field.typed_number(number) {
        Value::Number { value, text } => (value, text),
        _ => panic!("not a number"),
    };
    // Dividing alone gives 0.07 with a tail for some numbers.
    assert_eq!(typed(7.0), (0.07, "0.07".into()));
    assert_eq!(typed(0.7), (0.007, "0.007".into()));
    let plain = values("number", &[json!("7")]);
    assert_eq!(plain.fields[0].shown_number(7.0), 7.0);
}

#[test]
fn links_in_a_database() {
    let url = "https://example.atlassian.net/wiki/spaces/HR/database/9";
    let link = link_in(&url.parse().unwrap(), Some("e 1"), None);
    assert_eq!(entry_in(link.as_str()).as_deref(), Some("e 1"));
    assert_eq!(view_in(link.as_str()), None);
    assert_eq!(entry_in(url), None);
    assert_eq!(entry_in("https://x.nl/?entryId="), None);
}
