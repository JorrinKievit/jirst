use serde_json::{Value, json};

use super::*;

fn doc(blocks: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": blocks})
}

fn p(words: &str) -> Value {
    json!({"type": "paragraph", "content": [t(words)]})
}

fn t(words: &str) -> Value {
    json!({"type": "text", "text": words})
}

#[test]
fn blocks_and_words() {
    let old = doc(json!([p("same"), p("the red house"), p("gone away")]));
    let new = doc(json!([
        p("same"),
        p("first a new one"),
        p("the blue house")
    ]));
    let changes = compare(&old, &new);
    let [
        Change::Same(_),
        Change::Added(added),
        Change::Changed { words, .. },
        Change::Removed(gone),
    ] = &changes[..]
    else {
        panic!("{changes:#?}");
    };
    assert_eq!((added, gone), (&p("first a new one"), &p("gone away")));
    let expected = [
        Words::Same(vec![t("the ")]),
        Words::Removed(vec![t("red")]),
        Words::Added(vec![t("blue")]),
        Words::Same(vec![t(" house")]),
    ];
    assert_eq!(words[..], expected);
}

#[test]
fn only_a_setting() {
    let picture = |width: u32| {
        let media = json!({"type": "media", "attrs": {"type": "file", "id": "m", "collection": "c",
            "width": 9, "height": 9}});
        json!({"type": "mediaSingle", "content": [media],
            "attrs": {"layout": "center", "widthType": "pixel", "width": width}})
    };
    let changes = compare(&doc(json!([picture(300)])), &doc(json!([picture(200)])));
    let [
        Change::Changed {
            settings, inside, ..
        },
    ] = &changes[..]
    else {
        panic!("{changes:#?}");
    };
    let expected = Setting {
        name: "width".into(),
        from: Some(json!(300)),
        to: Some(json!(200)),
    };
    assert_eq!(settings[..], [expected]);
    assert!(matches!(inside[..], [Change::Same(_)]));

    // A macro without a body has nothing in it, and still says which setting it is.
    let toc = |max: &str| {
        json!({"type": "extension", "attrs": {"extensionKey": "toc", "extensionType": "x",
            "parameters": {"macroParams": {"maxLevel": {"value": max}}}}})
    };
    let changes = compare(&doc(json!([toc("3")])), &doc(json!([toc("4")])));
    let [Change::Changed { settings, .. }] = &changes[..] else {
        panic!("{changes:#?}");
    };
    assert_eq!(settings[0].name, "parameters");
}

#[test]
fn inside_a_table() {
    let table = |rows: &[&str]| {
        let row = |it: &&str| {
            let cells = it
                .split(' ')
                .map(|it| json!({"type": "tableCell", "content": [p(it)]}));
            json!({"type": "tableRow", "content": cells.collect::<Vec<_>>()})
        };
        doc(json!([{"type": "table", "content": rows.iter().map(row).collect::<Vec<_>>()}]))
    };
    let changes = compare(&table(&["a b", "c d"]), &table(&["a b", "n n", "c e"]));
    let [Change::Changed { inside, .. }] = &changes[..] else {
        panic!("{changes:#?}")
    };
    let [
        Change::Same(_),
        Change::Added(_),
        Change::Changed { inside: cells, .. },
    ] = &inside[..]
    else {
        panic!("{inside:#?}");
    };
    assert!(matches!(
        cells[..],
        [Change::Same(_), Change::Changed { .. }]
    ));
}

/// Bold is a change. A comment isn't, and neither is what Confluence does on saving.
#[test]
fn looks_and_comments() {
    let marked = |mark: Value| {
        let node = json!({"type": "text", "text": "two", "marks": [mark]});
        doc(json!([{"type": "paragraph", "content": [t("one "), node]}]))
    };
    let old = doc(json!([p("one two")]));
    let changes = compare(&old, &marked(json!({"type": "strong"})));
    let [Change::Changed { words, .. }] = &changes[..] else {
        panic!("{changes:#?}")
    };
    assert!(matches!(
        words[..],
        [Words::Same(_), Words::Removed(_), Words::Added(_)]
    ));
    let comment = json!({"type": "annotation", "attrs": {"id": "c1"}});
    assert!(matches!(
        compare(&old, &marked(comment))[..],
        [Change::Same(_)]
    ));
}

/// Whether what I changed in a line came back in a live doc, next to the words of others.
#[test]
fn my_changes_in_a_line() {
    let line =
        |words: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": words}]});
    let bold = |words: &str, more: &str| {
        json!({"type": "paragraph", "content": [
            {"type": "text", "text": words, "marks": [{"type": "strong"}]},
            {"type": "text", "text": more}]})
    };
    let base = line("one two three");
    let has = |mine: &Value, made: &Value| has_changes(&base, mine, made);
    let added = line("one two three four");
    assert!(has(&added, &line("one, kim, two three four")));
    assert!(!has(&added, &line("one, kim, two three")));
    let removed = line("one three");
    assert!(has(&removed, &line("one three, kim")));
    assert!(!has(&removed, &line("one two three, kim")));
    // Only the look, and words of mine that others split.
    let look = bold("one", " two three");
    assert!(has(&look, &bold("one", " two three, kim")));
    assert!(!has(&look, &line("one two three, kim")));
    let long = line("one two three four five six");
    assert!(!has(&long, &line("one two three four kim five six")));
}
