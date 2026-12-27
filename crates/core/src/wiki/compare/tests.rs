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

fn shown(change: &Change, side: Side) -> String {
    let words = |node: &Value| {
        let mark = node["marks"].as_array().into_iter().flatten();
        let mut mark = mark.filter(|it| it["type"] == crate::adf::Changed::MARK);
        let text = node["text"].as_str().unwrap_or_default();
        match mark.next().map(|it| it["attrs"]["added"] == true) {
            None => text.to_string(),
            Some(true) => format!("+{text}+"),
            Some(false) => format!("-{text}-"),
        }
    };
    fn each(node: &Value, words: &dyn Fn(&Value) -> String) -> String {
        match node["type"] == "text" {
            true => words(node),
            false => content(node).iter().map(|it| each(it, words)).collect(),
        }
    }
    let all = marked(change, side);
    all.iter()
        .map(|it| each(it, &words))
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn marks_in_the_text() {
    let change = &compare(
        &doc(json!([p("the red house")])),
        &doc(json!([p("the blue house")])),
    )[0];
    assert_eq!(shown(change, Side::Both), "the -red-+blue+ house");
    assert_eq!(shown(change, Side::Old), "the -red- house");
    assert_eq!(shown(change, Side::New), "the +blue+ house");
    assert_eq!(spoken(change), "Removed: red. Added: blue");

    // An item that came in, one that went, and one that isn't text.
    let mention = json!({"type": "paragraph", "content": [
        {"type": "mention", "attrs": {"id": "kim", "text": "@Kim"}}]});
    let items = |all: &[Value]| {
        let items = all
            .iter()
            .map(|it| json!({"type": "listItem", "content": [it]}));
        doc(json!([{"type": "bulletList", "content": items.collect::<Vec<_>>()}]))
    };
    let old = items(&[p("stays"), p("goes away")]);
    let new = items(&[mention, p("stays")]);
    let change = &compare(&old, &new)[0];
    assert_eq!(shown(change, Side::Both), "+@Kim+stays-goes away-");
    assert_eq!(shown(change, Side::Old), "stays-goes away-");
    let Change::Changed { .. } = change else {
        panic!("{change:#?}")
    };
    // The mark comes through in what is drawn.
    let blocks = crate::adf::read(&doc(marked(change, Side::Both).into()));
    let mut found = Vec::new();
    crate::adf::each_part(&blocks, &mut |part| {
        if let crate::adf::Part::Text(_, text) = part {
            found.extend(text.iter().filter_map(|it| match it {
                crate::adf::Inline::Text { marks, .. } => Some(marks.change),
                _ => None,
            }));
        }
    });
    use crate::adf::Changed::{Added, Removed};
    assert_eq!(found, [Some(Added), None, Some(Removed)]);
}

#[test]
fn what_else_changed() {
    let level = |level: u32| {
        doc(json!([{"type": "heading", "attrs": {"level": level}, "content": [t("Rounding")]}]))
    };
    let change = &compare(&level(2), &level(3))[0];
    assert_eq!(settings(change), ["the level of the heading"]);
    assert_eq!(spoken(change), "Changed: the level of the heading");
    let rule = Change::Added(json!({"type": "rule"}));
    assert_eq!(spoken(&rule), "Added: a line across the page");
}

#[test]
fn who_made_it() {
    let texts = [
        doc(json!([
            p("one"),
            p("the red house is here"),
            p("same"),
            p("will go")
        ])),
        // 1 changes a line, and 2 the same line again. 3 takes one away and adds one.
        doc(json!([
            p("one"),
            p("the blue house is here"),
            p("same"),
            p("will go")
        ])),
        doc(json!([
            p("one"),
            p("the blue house is there"),
            p("same"),
            p("will go")
        ])),
        doc(json!([
            p("new"),
            p("one"),
            p("the blue house is there"),
            p("same")
        ])),
    ];
    let texts: Vec<_> = texts.iter().collect();
    let changes = compare(texts[0], texts[3]);
    let made = who(&texts, &changes);
    let of = |wanted: &str| {
        let at = changes.iter().position(|it| spoken(it).contains(wanted));
        made[at.unwrap()].clone()
    };
    assert_eq!(of("Added: new"), [3]);
    assert_eq!(of("blue"), [1, 2]);
    assert_eq!(of("Removed: will go"), [3]);
    let same = changes.iter().position(|it| matches!(it, Change::Same(_)));
    assert!(made[same.unwrap()].is_empty());
}

#[test]
fn titles() {
    assert!(matches!(compare_titles("Plan", "Plan"), Change::Same(_)));
    let change = compare_titles("Old plan", "New plan");
    assert_eq!(shown(&change, Side::Both), "-Old-+New+ plan");
    assert!(matches!(compare_titles("", "Plan"), Change::Changed { .. }));
}

/// Not a change for each word.
#[test]
fn several_words_are_one_change() {
    let said = |from: &str, to: &str| spoken(&compare_titles(from, to));
    let whole = "Removed: Long page. Added: Other title";
    assert_eq!(said("Long page of us", "Other title of us"), whole);
    // One word stays in between here.
    let apart = "Removed: Long, page. Added: Other, title";
    assert_eq!(said("Long red page", "Other red title"), apart);
    assert_eq!(said("a c", "a b c"), "Added: b");
}
