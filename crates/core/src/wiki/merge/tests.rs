use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{marks::comments, *};
use crate::adf::{plain, same};

fn text(blocks: Value) -> Text {
    Text {
        title: "Plan".into(),
        doc: json!({"type": "doc", "version": 1, "content": blocks}),
        version: None,
    }
}

fn p(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

/// The same with an id, as the editor of Confluence gives.
fn with_id(mut node: Value, id: &str) -> Value {
    node["attrs"]["localId"] = id.into();
    node
}

fn comment(id: &str) -> Value {
    json!({"type": "annotation", "attrs": {"annotationType": "inlineComment", "id": id}})
}

/// A paragraph with a comment on the part between the bars.
fn commented(words: &str, id: &str) -> Value {
    let parts: Vec<_> = words.split('|').collect();
    let parts = parts.iter().enumerate().filter(|(_, it)| !it.is_empty());
    let nodes = parts.map(|(at, part)| match at {
        1 => json!({"type": "text", "text": part, "marks": [comment(id)]}),
        _ => json!({"type": "text", "text": part}),
    });
    json!({"type": "paragraph", "content": nodes.collect::<Vec<_>>()})
}

fn holder(kind: &str, content: Value) -> Value {
    json!({"type": kind, "content": content})
}

fn list(items: &[&str]) -> Value {
    let items = items.iter().map(|it| holder("listItem", json!([p(it)])));
    holder("bulletList", items.collect())
}

fn table(rows: &[&[&str]]) -> Value {
    let row = |cells: &&[&str]| {
        let cells = cells.iter().map(|it| holder("tableCell", json!([p(it)])));
        holder("tableRow", cells.collect())
    };
    holder("table", rows.iter().map(row).collect())
}

fn layout(columns: &[(f64, &[&str])]) -> Value {
    let column = |(width, words): &(f64, &[&str])| {
        let blocks: Vec<_> = words.iter().map(|it| p(it)).collect();
        json!({"type": "layoutColumn", "attrs": {"width": width}, "content": blocks})
    };
    holder("layoutSection", columns.iter().map(column).collect())
}

/// Merges three lists of blocks.
fn three(base: Value, mine: Value, theirs: Value) -> Merge {
    merge(&text(base), &text(mine), &text(theirs))
}

fn blocks(merged: &Merge) -> Vec<String> {
    crate::adf::content(&merged.doc).iter().map(plain).collect()
}

fn blocks_of(text: &Text) -> Vec<String> {
    crate::adf::content(&text.doc).iter().map(plain).collect()
}

fn assert_clear(merged: &Merge, expected: Value) {
    assert_eq!(merged.both, []);
    let expected = text(expected).doc;
    assert!(
        same(&merged.doc, &expected),
        "{:#}\nis not\n{expected:#}",
        merged.doc
    );
}

#[test]
fn different_paragraphs() {
    let merged = three(
        json!([p("one"), p("two"), p("three")]),
        json!([p("one is mine"), p("two"), p("three"), p("my end")]),
        json!([
            p("their start"),
            p("one"),
            p("two"),
            p("three is theirs"),
            p("their end")
        ]),
    );
    assert_eq!(merged.both, []);
    let expected = [
        "their start",
        "one is mine",
        "two",
        "three is theirs",
        "my end",
        "their end",
    ];
    assert_eq!(blocks(&merged), expected);
}

#[test]
fn same_paragraph() {
    let mut merged = three(
        json!([p("before"), p("it is red"), p("after")]),
        json!([p("before"), p("it is green"), p("after"), p("mine")]),
        json!([p("before"), p("it is blue"), p("after"), p("theirs")]),
    );
    let [both] = &merged.both[..] else {
        panic!("{:?}", merged.both)
    };
    assert_eq!(both.place, Place::Block(vec![1]));
    let texts = [&both.base, &both.mine, &both.theirs].map(|it| it.clone().unwrap());
    assert_eq!(texts, [p("it is red"), p("it is green"), p("it is blue")]);
    let all = [
        "before",
        "it is green",
        "it is blue",
        "after",
        "mine",
        "theirs",
    ];
    assert_eq!(blocks(&merged), all);
    assert!(!merged.is_answered());

    for (choice, shown) in [
        (Choice::Theirs, &["it is blue"][..]),
        (Choice::Each, &["it is green", "it is blue"]),
        (Choice::Mine, &["it is green"]),
    ] {
        merged.choose(0, choice);
        assert_eq!(blocks(&merged)[1..=shown.len()], *shown);
        assert_eq!(blocks(&merged).len(), shown.len() + 4);
    }
    assert!(merged.is_answered());
}

/// What someone writes themselves can be longer or shorter, and can change again.
#[test]
fn a_text_of_my_own() {
    let base = json!([p("a b c d"), p("between"), p("e f g h")]);
    let mine = json!([p("a b c d 1"), p("between"), p("e f g h 1")]);
    let theirs = json!([p("a b c d 2"), p("between"), p("e f g h 2")]);
    let mut merged = three(base.clone(), mine.clone(), theirs.clone());
    assert_eq!(merged.both.len(), 2);
    let value = |all: Value| all.as_array().unwrap().clone();
    merged.write(0, value(json!([p("x"), p("y"), p("z")])));
    merged.choose(1, Choice::Theirs);
    assert_eq!(blocks(&merged), ["x", "y", "z", "between", "e f g h 2"]);
    merged.write(0, Vec::new());
    merged.write(1, value(json!([p("own")])));
    assert_eq!(blocks(&merged), ["between", "own"]);
    // The same answers on a question that was asked again.
    let mut again = three(base, mine, theirs);
    again.answer_as(&merged);
    assert_eq!(blocks(&again), ["between", "own"]);
    merged.choose(0, Choice::Mine);
    assert_eq!(blocks(&merged), ["a b c d 1", "between", "own"]);

    let mut titles = merge(
        &titled("Old", json!([])),
        &titled("Mine", json!([])),
        &titled("Theirs", json!([])),
    );
    titles.write(0, vec![json!("Ours")]);
    assert_eq!(titles.title, "Ours");
}

/// An answer moves the places of the questions behind it, also when it leaves nothing.
#[test]
fn choosing_moves_the_next_question() {
    let base = json!([
        p("a b c d"),
        p("e f g h"),
        p("i j k l"),
        list(&["m n o p", "q r s t"])
    ]);
    let mine = json!([
        p("e f g h 1"),
        p("i j k l 1"),
        list(&["m n o p 1", "q r s t"])
    ]);
    let theirs = json!([
        p("a b c d 2"),
        p("i j k l 2"),
        list(&["m n o p 2", "q r s t"])
    ]);
    let merged = three(base, mine, theirs);
    assert_eq!(merged.both.len(), 4);
    use Choice::*;
    let orders = [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]];
    for order in orders {
        for choices in [
            [Mine, Theirs, Mine, Theirs],
            [Theirs, Theirs, Each, Each],
            [Mine, Mine, Theirs, Mine],
        ] {
            let mut merged = merged.clone();
            for n in order {
                // Changing one's mind too.
                merged.choose(n, Each);
                merged.choose(n, choices[n]);
                for both in &merged.both {
                    let Place::Block(place) = &both.place else {
                        panic!()
                    };
                    let (last, holder) = place.split_last().unwrap();
                    let node = holder
                        .iter()
                        .fold(&merged.doc, |node, at| &node["content"][*at]);
                    for (at, shown) in both.shown().enumerate() {
                        assert_eq!(&node["content"][last + at], shown);
                    }
                }
            }
            let mut expected: Vec<&str> = Vec::new();
            let texts = [
                [None, Some("a b c d 2")],
                [Some("e f g h 1"), None],
                [Some("i j k l 1"), Some("i j k l 2")],
                [Some("m n o p 1"), Some("m n o p 2")],
            ];
            for (n, [mine, theirs]) in texts.into_iter().enumerate() {
                expected.extend(mine.filter(|_| choices[n] != Theirs));
                expected.extend(theirs.filter(|_| choices[n] != Mine));
            }
            expected.push("q r s t");
            assert_eq!(plain(&merged.doc), expected.join(" "));
        }
    }
}

#[test]
fn i_delete_you_change() {
    let base = json!([p("one"), p("two of them"), p("three")]);
    let without = json!([p("one"), p("three")]);
    let changed = json!([p("one"), p("two of us"), p("three")]);
    let merged = three(base.clone(), without.clone(), changed.clone());
    let [both] = &merged.both[..] else { panic!() };
    assert_eq!((&both.mine, &both.theirs), (&None, &Some(p("two of us"))));
    assert_eq!(blocks(&merged), ["one", "two of us", "three"]);

    let merged = three(base.clone(), changed, without.clone());
    let [both] = &merged.both[..] else { panic!() };
    assert_eq!((&both.mine, &both.theirs), (&Some(p("two of us")), &None));
    assert_eq!(blocks(&merged), ["one", "two of us", "three"]);

    // Nobody changed it, so it goes.
    assert_clear(
        &three(base.clone(), without.clone(), base.clone()),
        without.clone(),
    );
    assert_clear(&three(base.clone(), base, without.clone()), without);
}

#[test]
fn both_the_same_way() {
    let base = json!([p("one"), p("two"), p("three")]);
    let new = json!([p("one more"), p("three"), p(""), p("new")]);
    assert_clear(&three(base, new.clone(), new.clone()), new);
}

/// They removed the block before one that we both have as new.
#[test]
fn added_by_both_next_to_one_that_goes() {
    let base = json!([p("one"), p("gone"), p("three")]);
    let mine = json!([p("one"), p("gone"), p("new"), p("three")]);
    let theirs = json!([p("one"), p("new"), p("three")]);
    assert_clear(
        &three(base.clone(), mine.clone(), theirs.clone()),
        theirs.clone(),
    );
    assert_clear(&three(base, theirs.clone(), mine), theirs);
    // Written anew by both is still a question.
    let merged = three(json!([p("5")]), json!([p("6")]), json!([p("7")]));
    assert_eq!(merged.both.len(), 1);
}

#[test]
fn mark_removed_by_them() {
    let base = json!([commented("one |two| three", "c1"), p("four")]);
    let mine = json!([commented("one |two| three and more", "c1"), p("four")]);
    let merged = three(base, mine, json!([p("one two three"), p("four")]));
    assert_clear(&merged, json!([p("one two three and more"), p("four")]));
    assert_eq!(merged.lost(), [""; 0]);
}

#[test]
fn comment_by_them() {
    let base = json!([p("one two three"), p("two")]);
    let theirs = json!([commented("one |two| three", "c1"), p("two")]);
    // On a text that I changed around it, and one that I made bold.
    let mine = json!([p("well, one two three"), p("two")]);
    let merged = three(base.clone(), mine, theirs.clone());
    assert_clear(
        &merged,
        json!([commented("well, one |two| three", "c1"), p("two")]),
    );

    let bold = json!([{"type": "text", "text": "one two three", "marks": [{"type": "strong"}]}]);
    let merged = three(
        base.clone(),
        json!([holder("paragraph", bold), p("two")]),
        theirs.clone(),
    );
    let nodes = &merged.doc["content"][0]["content"];
    assert_eq!(
        nodes[1],
        json!({"type": "text", "text": "two", "marks": [{"type": "strong"}, comment("c1")]})
    );
    assert_eq!(nodes[2]["marks"], json!([{"type": "strong"}]));

    // The words are gone, and the same word further on isn't that place.
    let merged = three(
        base.clone(),
        json!([p("one 2 three"), p("two")]),
        theirs.clone(),
    );
    assert_clear(&merged, json!([p("one 2 three"), p("two")]));
    assert_eq!(merged.lost(), ["c1"]);
    let merged = three(base.clone(), json!([p("two")]), theirs.clone());
    assert_clear(&merged, json!([p("two")]));
    assert_eq!(merged.lost(), ["c1"]);

    // The same word further on in the line is about something else.
    let base = json!([p("call Kim or Bob, Kim knows")]);
    let theirs = json!([commented("call |Kim| or Bob, Kim knows", "c1")]);
    let merged = three(base, json!([p("call Bob, Kim knows")]), theirs);
    assert_clear(&merged, json!([p("call Bob, Kim knows")]));
    assert_eq!(merged.lost(), ["c1"]);

    // I split it, so the words are in the new half.
    let base = json!([p("one two three, and four five six")]);
    let theirs = json!([commented("one two three, and |four five| six", "c1")]);
    let merged = three(
        base,
        json!([p("one two three,"), p("and four five six")]),
        theirs,
    );
    assert_clear(
        &merged,
        json!([p("one two three,"), commented("and |four five| six", "c1")]),
    );
    assert_eq!(merged.lost(), [""; 0]);
}

/// The words of a comment in the new half of a split paragraph, and also in one that nobody
/// touched.
#[test]
fn comment_on_words_that_are_elsewhere_too() {
    let base = json!([p("one two three, and four five six"), p("four five")]);
    let theirs = json!([
        commented("one two three, and |four five| six", "c1"),
        p("four five")
    ]);
    let mine = json!([p("one two three,"), p("and four five six"), p("four five")]);
    let expected = json!([
        p("one two three,"),
        commented("and |four five| six", "c1"),
        p("four five")
    ]);
    assert_clear(&three(base, mine, theirs), expected);
}

/// Of a conflict each side keeps the comments that it has, and one that is lost by an answer is
/// told.
#[test]
fn comment_in_a_conflict() {
    let mut merged = three(
        json!([p("one two three")]),
        json!([p("one two four")]),
        json!([commented("one two |three five|", "c1")]),
    );
    assert_eq!(merged.lost(), [""; 0]);
    merged.choose(0, Choice::Mine);
    assert_eq!(merged.lost(), ["c1"]);
    merged.choose(0, Choice::Theirs);
    assert_eq!(merged.lost(), [""; 0]);
}

/// A comment on a picture has its mark on the picture itself.
#[test]
fn comment_on_a_picture() {
    let picture = |width: u32, marks: Value| {
        let media = json!({"type": "media", "marks": marks,
            "attrs": {"id": "m1", "type": "file", "collection": "c", "width": 9, "height": 9}});
        json!({"type": "mediaSingle", "content": [media],
            "attrs": {"width": width, "widthType": "pixel", "layout": "center"}})
    };
    let merged = three(
        json!([picture(300, json!([]))]),
        json!([picture(200, json!([]))]),
        json!([picture(300, json!([comment("c1")]))]),
    );
    assert_clear(&merged, json!([picture(200, json!([comment("c1")]))]));
}

/// 50 is a percentage there, and 300 is pixels.
#[test]
fn width_with_its_unit() {
    let picture = |width: u32, unit: &str, caption: &str| {
        let media = json!({"type": "media", "attrs": {"id": "m1", "type": "file", "collection": "c",
            "width": 9, "height": 9}});
        let words = json!({"type": "caption", "content": [{"type": "text", "text": caption}]});
        json!([{"type": "mediaSingle", "content": [media, words],
            "attrs": {"width": width, "widthType": unit, "layout": "center"}}])
    };
    let base = picture(50, "percentage", "a b");
    let merged = three(
        base,
        picture(300, "pixel", "a b"),
        picture(50, "percentage", "a b c"),
    );
    assert_clear(&merged, picture(300, "pixel", "a b c"));
}

/// Written anew from start to end, while someone commented on it.
#[test]
fn a_very_long_block() {
    let code = |seed: u64| -> String {
        let mut random = Random(seed);
        (0..50_000)
            .map(|_| char::from(b'a' + random.below(26) as u8))
            .collect()
    };
    let block = |text: &str, marks: Value| json!([{"type": "codeBlock", "content": [{"type": "text", "text": text, "marks": marks}]}]);
    let (old, new) = (code(1), code(2));
    let theirs = block(&old, json!([comment("c1")]));
    let start = Instant::now();
    let merged = three(block(&old, json!([])), block(&new, json!([])), theirs);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_clear(&merged, block(&new, json!([])));
    assert_eq!(merged.lost(), ["c1"]);
}

#[test]
fn table_row() {
    let base = json!([table(&[&["a", "b"], &["c", "d"]])]);
    let mine = json!([table(&[&["a", "b"], &["new", "row"], &["c", "d"]])]);
    let theirs = json!([table(&[&["a", "b"], &["c", "d changed"]])]);
    let expected = json!([table(&[&["a", "b"], &["new", "row"], &["c", "d changed"]])]);
    assert_clear(&three(base.clone(), mine, theirs.clone()), expected);

    // Two cells of one row, and both the same cell.
    let mine = json!([table(&[&["a", "b"], &["c mine", "d"]])]);
    let expected = json!([table(&[&["a", "b"], &["c mine", "d changed"]])]);
    assert_clear(&three(base.clone(), mine, theirs.clone()), expected);
    let mine = json!([table(&[&["a", "b"], &["c", "d mine"]])]);
    let merged = three(base.clone(), mine, theirs.clone());
    assert_eq!(merged.both[0].place, Place::Block(vec![0, 1, 1, 0]));

    // With a new column, a row alone can't tell which cell is which.
    let mine = json!([table(&[&["a", "x", "b"], &["c", "y", "d"]])]);
    let merged = three(base, mine, theirs);
    assert_eq!(
        merged.both[0].place,
        Place::Block(vec![0]),
        "the whole table"
    );
}

/// Equal cells don't say which column went, so a value would move to another one.
#[test]
fn columns_with_equal_cells() {
    let base = json!([table(&[
        &["h1", "h2", "h3"],
        &["", "", ""],
        &["yes", "yes", "no"]
    ])]);
    let less = json!([table(&[&["h2", "h3"], &["", ""], &["yes", "no"]])]);
    let moved = json!([table(&[
        &["h2", "h3", "h1"],
        &["", "", ""],
        &["yes", "no", "yes"]
    ])]);
    let filled = json!([table(&[
        &["h1", "h2", "h3"],
        &["", "y", ""],
        &["yes", "yes", "no"]
    ])]);
    let gone = json!([table(&[
        &["h1", "h2", "h3"],
        &["y", "", ""],
        &["yes", "yes", "no"]
    ])]);
    for (one, other) in [
        (&less, &filled),
        (&less, &gone),
        (&moved, &filled),
        (&moved, &gone),
    ] {
        for (mine, theirs) in [(one, other), (other, one)] {
            let merged = three(base.clone(), mine.clone(), theirs.clone());
            assert_eq!(merged.both.len(), 1);
            assert_eq!(merged.both[0].place, Place::Block(vec![0]));
        }
    }
    // Another column in the place of the last one, or only another header.
    let base = json!([table(&[&["h1", "h2"], &["a", "yes"]])]);
    let theirs = json!([table(&[&["h1", "h2"], &["a", "y"]])]);
    let replaced = json!([table(&[&["h1", "new"], &["a", ""]])]);
    let merged = three(base.clone(), replaced, theirs.clone());
    assert_eq!(merged.both[0].place, Place::Block(vec![0]));
    let renamed = json!([table(&[&["h1", "new"], &["a", "yes"]])]);
    let expected = json!([table(&[&["h1", "new"], &["a", "y"]])]);
    assert_clear(&three(base, renamed, theirs), expected);

    let weeks = |header: &str, one: &str, other: &str| {
        json!([table(&[&["Week 1", header], &["a", one], &["b", other]])])
    };
    let base = weeks("Week 2", "", "x");
    for (one, other) in [("Week 3", "Week 2"), ("Week 2", "Week 3")] {
        let side = |header| match header {
            "Week 3" => weeks("Week 3", "", ""),
            _ => weeks("Week 2", "v", "x"),
        };
        let merged = three(base.clone(), side(one), side(other));
        assert_eq!(merged.both[0].place, Place::Block(vec![0]));
    }

    // The same below a title over all columns, also with a row that looks the same after it.
    let titled = |rows: &[&[&str]]| {
        let mut table = table(rows);
        let mut title = holder("tableCell", json!([p("title")]));
        title["attrs"] = json!({"colspan": 3});
        let row = holder("tableRow", json!([title]));
        table["content"].as_array_mut().unwrap().insert(0, row);
        json!([table])
    };
    let base = titled(&[&["h1", "h2", "h3"], &["kim", "no", "no"], &["bob", "", "x"]]);
    let theirs = titled(&[&["h1", "h2", "h3"], &["kim", "v", "no"], &["bob", "", "x"]]);
    let swapped = titled(&[&["h1", "h3", "h2"], &["kim", "no", "no"], &["bob", "x", ""]]);
    let replaced = titled(&[&["h1", "h2", "new"], &["kim", "no", "no"], &["bob", "", ""]]);
    let third = titled(&[&["h1", "h2", "h3"], &["kim", "no", "v"], &["bob", "", "x"]]);
    for (mine, theirs) in [
        (&swapped, &theirs),
        (&theirs, &swapped),
        (&replaced, &third),
    ] {
        let merged = three(base.clone(), mine.clone(), theirs.clone());
        assert_eq!(merged.both.len(), 1);
        assert_eq!(merged.both[0].place, Place::Block(vec![0]));
    }

    // A value that goes to another cell of one row isn't a column that moved.
    let base = json!([table(&[&["h1", "h2"], &["x", ""], &["c", "d"]])]);
    let mine = json!([table(&[&["h1", "h2"], &["", "x"], &["c", "d"]])]);
    let theirs = json!([table(&[&["h1", "h2"], &["x", ""], &["c", "d e"]])]);
    let expected = json!([table(&[&["h1", "h2"], &["", "x"], &["c", "d e"]])]);
    assert_clear(&three(base, mine, theirs), expected);
}

/// They only comment in a table that I change as a whole.
#[test]
fn comment_next_to_a_new_column() {
    let with_comment = |mut table: Value, row: usize, cell: usize| {
        let words = plain(&table["content"][row]["content"][cell]);
        table["content"][row]["content"][cell]["content"][0] =
            commented(&format!("|{words}|"), "c1");
        json!([table])
    };
    let base = table(&[&["Name", "Status"], &["a", "b"]]);
    let mine = table(&[&["Name", "Start", "Status"], &["a", "", "b"]]);
    let theirs = with_comment(base.clone(), 0, 1);
    let merged = three(json!([base]), json!([mine.clone()]), theirs);
    assert_clear(&merged, with_comment(mine, 0, 2));
    assert_eq!(merged.lost(), [""; 0]);

    // One of three equal cells went, and nobody knows which one it was about.
    let base = table(&[&["x", "yes", "yes"]]);
    let mine = table(&[&["x", "yes"]]);
    let merged = three(
        json!([base.clone()]),
        json!([mine.clone()]),
        with_comment(base, 0, 1),
    );
    assert_clear(&merged, json!([mine]));
    assert_eq!(merged.lost(), ["c1"]);
}

/// Whatever two people do with a table, a value stays below its own header, or it's a question.
#[test]
fn values_stay_in_their_column() {
    let as_table = |rows: &[Vec<String>]| {
        let rows: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        json!([table(&rows)])
    };
    let mut clear = 0;
    for seed in 0..3_000 {
        let mut random = Random(seed);
        let mut next = 0;
        // A new column is empty and an old one isn't, so another column shows.
        let mut base = vec![vec!["week 1".to_string(), "week 2".into(), "week 3".into()]];
        for _ in 0..3 {
            let row = (0..3).map(|_| ["yes", "no"][random.below(2)].to_string());
            base.push(row.collect());
        }
        let mut header: HashMap<String, String> = HashMap::new();
        let mut change = |random: &mut Random| {
            let mut rows = base.clone();
            for _ in 0..1 + random.below(3) {
                next += 1;
                let (row, column) = (1 + random.below(3), random.below(rows[0].len()));
                match random.below(6) {
                    0 if rows[0].len() > 1 => {
                        rows.iter_mut().for_each(|it| drop(it.remove(column)))
                    }
                    1 => {
                        let name = format!("week {}", 10 + next);
                        rows.iter_mut()
                            .for_each(|it| it.insert(column, String::new()));
                        rows[0][column] = name;
                    }
                    2 => {
                        let to = random.below(rows[0].len());
                        rows.iter_mut().for_each(|it| {
                            let cell = it.remove(column);
                            it.insert(to, cell);
                        });
                    }
                    _ => rows[row][column] = format!("v{next}"),
                }
            }
            for row in &rows[1..] {
                for (at, cell) in row.iter().enumerate().filter(|it| it.1.starts_with('v')) {
                    header.insert(cell.clone(), rows[0][at].clone());
                }
            }
            as_table(&rows)
        };
        let (mine, theirs) = (change(&mut random), change(&mut random));
        let merged = three(as_table(&base), mine, theirs);
        if !merged.both.is_empty() {
            continue;
        }
        clear += 1;
        let rows = crate::adf::content(&merged.doc["content"][0]);
        let rows: Vec<Vec<_>> = rows
            .iter()
            .map(|it| crate::adf::content(it).iter().map(plain).collect())
            .collect();
        for row in &rows[1..] {
            for (at, cell) in row.iter().enumerate().filter(|it| it.1.starts_with('v')) {
                assert_eq!(rows[0][at], header[cell], "{cell}, seed {seed}");
            }
        }
    }
    assert!(clear > 300, "{clear}");
}

/// A row that a merged cell reaches into can't come or go alone.
#[test]
fn merged_cells() {
    let tall = |last: &[&str]| {
        let mut table = table(&[&["tall", "b"], &["c"], last]);
        table["content"][0]["content"][0]["attrs"] = json!({"rowspan": 2});
        table
    };
    let base = tall(&["d", "e"]);
    let mut mine = base.clone();
    let row = json!([holder(
        "tableRow",
        json!([holder("tableCell", json!([p("new")]))])
    )]);
    mine["content"]
        .as_array_mut()
        .unwrap()
        .insert(1, row[0].clone());
    mine["content"][0]["content"][0]["attrs"] = json!({"rowspan": 3});
    let theirs = tall(&["d", "e changed"]);
    let merged = three(json!([base]), json!([mine]), json!([theirs]));
    assert_eq!(merged.both, []);
    assert_eq!(blocks(&merged), ["tall b new c d e changed"]);

    // They took the second row away, and with it the reach of the cell.
    let theirs = table(&[&["tall", "b"], &["d", "e"]]);
    let merged = three(json!([tall(&["d", "e"])]), json!([mine]), json!([theirs]));
    assert_eq!(merged.both[0].place, Place::Block(vec![0]));
}

#[test]
fn layouts_by_column() {
    let base = json!([layout(&[(50., &["left"]), (50., &["right"])])]);
    let mine = json!([layout(&[(50., &["left is mine"]), (50., &["right"])])]);
    let theirs = json!([layout(&[(30., &["left"]), (70., &["right", "theirs"])])]);
    let expected = json!([layout(&[
        (30., &["left is mine"]),
        (70., &["right", "theirs"])
    ])]);
    assert_clear(&three(base.clone(), mine, theirs.clone()), expected);

    // Two different numbers of columns, or widths: one of the two layouts.
    let mine = json!([layout(&[
        (33., &["left"]),
        (33., &["right"]),
        (34., &["new"])
    ])]);
    let merged = three(base.clone(), mine, theirs.clone());
    assert_eq!(merged.both[0].place, Place::Block(vec![0]));
    // I take a column away that they wrote in.
    let merged = three(base, json!([layout(&[(100., &["left"])])]), theirs);
    assert_eq!(merged.both[0].place, Place::Block(vec![0]));
}

#[test]
fn settings_and_words() {
    let task = |state: &str, words: &str| {
        let item = json!({"type": "taskItem", "attrs": {"localId": "t1", "state": state},
            "content": [{"type": "text", "text": words}]});
        json!([{"type": "taskList", "attrs": {"localId": "l"}, "content": [item]}])
    };
    let merged = three(
        task("TODO", "call"),
        task("TODO", "call Kim"),
        task("DONE", "call"),
    );
    assert_clear(&merged, task("DONE", "call Kim"));

    let macro_ = |max: &str, body: &str| {
        json!([{"type": "bodiedExtension", "attrs": {"extensionKey": "excerpt", "extensionType": "x",
            "parameters": {"macroParams": {"max": {"value": max}}}, "unknown": 7}, "content": [p(body)]}])
    };
    let merged = three(macro_("1", "a b"), macro_("2", "a b"), macro_("1", "a b c"));
    assert_clear(&merged, macro_("2", "a b c"));
    let merged = three(macro_("1", "a b"), macro_("2", "a b"), macro_("3", "a b"));
    assert_eq!(merged.both.len(), 1);
}

#[test]
fn reordered() {
    let base = json!([p("one"), p("two"), p("three"), p("four")]);
    let moved = json!([p("one"), p("three"), p("four"), p("two")]);
    let theirs = json!([p("one"), p("two"), p("three"), p("four is theirs")]);
    let expected = json!([p("one"), p("three"), p("four is theirs"), p("two")]);
    assert_clear(
        &three(base.clone(), moved.clone(), theirs.clone()),
        expected.clone(),
    );
    assert_clear(&three(base.clone(), theirs, moved.clone()), expected);

    // Moved and changed: with an id it's the same block.
    let base = json!([
        with_id(p("one"), "1"),
        with_id(p("two"), "2"),
        with_id(p("three"), "3")
    ]);
    let mine = json!([
        with_id(p("two"), "2"),
        with_id(p("three"), "3"),
        with_id(p("one"), "1")
    ]);
    let theirs = json!([
        with_id(p("one is new"), "1"),
        with_id(p("two"), "2"),
        with_id(p("three"), "3")
    ]);
    let merged = three(base, mine, theirs);
    assert_eq!(merged.both, []);
    assert_eq!(blocks(&merged), ["two", "three", "one is new"]);

    // Both moved it: it's there once.
    let base = json!([p("one"), p("two"), p("three"), p("four")]);
    let theirs = json!([p("two"), p("one"), p("three"), p("four")]);
    let merged = three(base, moved, theirs);
    let mut all = blocks(&merged);
    all.sort();
    assert_eq!(all, ["four", "one", "three", "two"]);
}

#[test]
fn titles() {
    let title = |title: &str| Text {
        title: title.into(),
        ..text(json!([p("a")]))
    };
    let merged = |mine: &str, theirs: &str| merge(&title("Plan"), &title(mine), &title(theirs));
    assert_eq!(merged("Plan", "Theirs").title, "Theirs");
    assert_eq!(merged("Mine", "Plan").title, "Mine");
    assert_eq!(merged("Both", "Both").both, []);
    let mut both = merged("Mine", "Theirs");
    assert_eq!(
        (both.both[0].place.clone(), &*both.title),
        (Place::Title, "Mine")
    );
    both.choose(0, Choice::Theirs);
    assert_eq!(both.title, "Theirs");
    both.choose(0, Choice::Each);
    assert_eq!(both.title, "Mine");
}

/// What Confluence changes on saving isn't a change, and what Jirst doesn't know stays.
#[test]
fn after_saving() {
    let sent: Value = serde_json::from_str(include_str!("../../adf/confluence_sent.json")).unwrap();
    let saved: Value = serde_json::from_str(include_str!("../../adf/confluence.json")).unwrap();
    let as_text = |doc: &Value| Text {
        doc: doc.clone(),
        ..text(json!([]))
    };
    let mut mine = sent.clone();
    mine["content"][0] = p("mine");
    let merged = merge(&as_text(&sent), &as_text(&mine), &as_text(&saved));
    assert_eq!(merged.both, []);
    assert_eq!(merged.doc, mine);
    // With nothing of mine it's exactly what they have.
    assert_eq!(
        merge(&as_text(&sent), &as_text(&sent), &as_text(&saved)).doc,
        saved
    );
    assert_eq!(
        merge(&as_text(&saved), &as_text(&mine), &as_text(&saved)).doc,
        mine
    );
}

/// Both take the other paragraph out of an item. An item without anything in it is refused.
#[test]
fn never_empty() {
    let item = |words: &[&str]| {
        let words: Vec<_> = words.iter().map(|it| p(it)).collect();
        json!([holder(
            "bulletList",
            json!([holder("listItem", words.into())])
        )])
    };
    let merged = three(item(&["one", "two"]), item(&["one"]), item(&["two"]));
    assert_eq!(merged.both.len(), 1);
    let choices = [Choice::Mine, Choice::Theirs, Choice::Each];
    for choice in choices {
        let mut merged = merged.clone();
        merged.choose(0, choice);
        assert!(!plain(&merged.doc).is_empty());
    }
    // Damaged texts give a text and no crash.
    for odd in [
        json!(null),
        json!(7),
        json!([null, {"type": "table"}, {"type": "panel", "content": 3}]),
    ] {
        three(odd.clone(), json!([p("one")]), odd.clone());
        three(json!([p("one")]), odd.clone(), json!([p("two")]));
    }
}

/// Always the same numbers for the same seed.
pub(crate) struct Random(pub u64);

impl Random {
    pub fn below(&mut self, end: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % end.max(1)
    }
}

/// Changes a text at random. Every new word is one that isn't there yet.
fn change(node: &mut Value, random: &mut Random, next: &mut usize, new: &mut Vec<String>) {
    let mut word = |new: &mut Vec<String>| {
        *next += 1;
        new.push(format!("w{next}"));
        format!("w{next}")
    };
    let kind = crate::adf::kind(node).to_string();
    let Some(content) = node["content"].as_array_mut() else {
        return;
    };
    if kind == "paragraph" {
        let old = content[0]["text"].as_str().unwrap_or_default();
        content[0]["text"] = match random.below(3) {
            0 => word(new),
            1 => format!("{} {old}", word(new)),
            _ => format!("{old} {}", word(new)),
        }
        .into();
        return;
    }
    let at = random.below(content.len());
    let is_fixed = ["tableRow", "layoutSection"].contains(&&*kind);
    match random.below(8) {
        0 if !is_fixed && content.len() > 1 => drop(content.remove(at)),
        1 if !is_fixed && content.len() > 1 => {
            let block = content.remove(at);
            content.insert(random.below(content.len() + 1), block);
        }
        2 | 3 if !is_fixed => {
            let one = p(&word(new));
            let block = match &*kind {
                "bulletList" => holder("listItem", json!([one])),
                "table" => {
                    let other = p(&word(new));
                    let cells = [one, other].map(|it| holder("tableCell", json!([it])));
                    holder("tableRow", cells.to_vec().into())
                }
                _ => one,
            };
            content.insert(random.below(content.len() + 1), block);
        }
        _ => change(&mut content[at], random, next, new),
    }
}

fn give_ids(node: &mut Value, last: &mut usize) {
    if node["type"] != "text" {
        *last += 1;
        node["attrs"]["localId"] = format!("id{last}").into();
        node["content"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .for_each(|it| give_ids(it, last));
    }
}

#[test]
fn nothing_disappears() {
    for seed in 0..1_000 {
        let mut random = Random(seed);
        let mut next = 0;
        let mut words = |count: usize| -> Vec<String> {
            (0..count)
                .map(|_| {
                    next += 1;
                    format!("w{next}")
                })
                .collect()
        };
        let mut base = vec![
            p(&words(4).join(" ")),
            p(&words(4).join(" ")),
            p(""),
            p(&words(1).join(" ")),
            list(&words(3).iter().map(String::as_str).collect::<Vec<_>>()),
            table(&[&["w100", "w101"], &["w102", "w103"], &["w104", "w105"]]),
            layout(&[(50., &["w106", "w107"]), (50., &["w108"])]),
        ];
        let has_ids = seed.is_multiple_of(2);
        if has_ids {
            let mut last = 0;
            base.iter_mut().for_each(|it| give_ids(it, &mut last));
        }
        let base = text(base.into());
        let mut next = 200;
        let mut changed = || {
            let (mut text, mut new) = (base.clone(), Vec::new());
            for _ in 0..1 + random.below(5) {
                change(&mut text.doc, &mut random, &mut next, &mut new);
            }
            (text, new)
        };
        let ((mine, my_new), (theirs, their_new)) = (changed(), changed());
        let merged = merge(&base, &mine, &theirs);
        let has = |doc: &Value, word: &str| plain(doc).split(' ').any(|it| it == word);
        for (side, new) in [(&mine, my_new), (&theirs, their_new)] {
            for word in new.iter().filter(|it| has(&side.doc, it)) {
                assert!(has(&merged.doc, word), "{word}, seed {seed}");
            }
        }
        // What nobody touched is there once, and what one removed isn't there without a question.
        // Without ids a block that someone moved and changed is a new one, and both stay.
        let here = plain(&merged.doc);
        let old = plain(&base.doc);
        for word in old.split(' ').filter(|_| has_ids) {
            let count = here.split(' ').filter(|it| *it == word).count();
            let is_asked = merged.both.iter().any(|both| {
                [&both.base, &both.mine, &both.theirs]
                    .into_iter()
                    .flatten()
                    .any(|it| has(it, word))
            });
            let expected = has(&mine.doc, word) && has(&theirs.doc, word);
            assert!(
                is_asked || count == usize::from(expected),
                "{word} {count} times, seed {seed}\n{:?}\n{:?}\n{:?}\n{:?}",
                blocks_of(&base),
                blocks_of(&mine),
                blocks_of(&theirs),
                blocks(&merged)
            );
        }
        // A table keeps its columns with every answer.
        for choice in [Choice::Mine, Choice::Theirs, Choice::Each] {
            let mut merged = merged.clone();
            (0..merged.both.len()).for_each(|n| merged.choose(n, choice));
            for block in crate::adf::content(&merged.doc)
                .iter()
                .filter(|it| it["type"] == "table")
            {
                assert!(is_even(crate::adf::content(block)), "seed {seed}");
            }
        }
    }
}

#[test]
fn large() {
    let words = |at: usize| {
        format!(
            "paragraph {at} about {} and {}",
            at * 7 % 1000,
            at * 13 % 900
        )
    };
    let base: Vec<_> = (0..2_000).map(|at| p(&words(at))).collect();
    let (mut mine, mut theirs) = (base.clone(), base.clone());
    for at in (0..2_000).step_by(20) {
        mine[at] = p(&format!("{} mine", words(at)));
        theirs[at + 10] = p(&format!("{} theirs", words(at + 10)));
    }
    mine.insert(500, p("a new one"));
    theirs.remove(1_505);
    let texts = [base, mine, theirs].map(|it| text(it.into()));
    let start = Instant::now();
    let merged = merge(&texts[0], &texts[1], &texts[2]);
    let took = start.elapsed();
    assert_eq!((merged.both.len(), blocks(&merged).len()), (0, 2_000));
    println!("2,000 blocks: {took:?}");
    // The target of 200 ms is for a release build on a quiet computer.
    assert!(
        took < Duration::from_secs(if cfg!(debug_assertions) { 5 } else { 1 }),
        "{took:?}"
    );
}

#[test]
fn comments_of_a_text() {
    let doc = text(json!([
        commented("a |b| c", "x"),
        commented("|d|", "y"),
        commented("|e|", "x")
    ]));
    assert_eq!(comments(&doc.doc), ["x", "y"]);
}

fn titled(title: &str, blocks: Value) -> Text {
    Text {
        title: title.into(),
        ..text(blocks)
    }
}

#[test]
fn old_blocks_of_the_browser() {
    let browser = titled("New", json!([p("a"), p("typed"), p("was")]));
    let earlier = [text(json!([p("a")])), text(json!([p("was"), p("b")]))];
    assert_eq!(old_blocks(&browser, &earlier), (vec![0, 2], false));
    let browser = text(json!([p("typed")]));
    assert_eq!(old_blocks(&browser, &earlier), (vec![], true));
}

#[test]
fn take_along_asks() {
    let published = text(json!([p("one"), p("two words"), p("three")]));
    // I removed the second one, and they changed it, with another title.
    let mine = text(json!([p("one"), p("three")]));
    let browser = titled("Theirs", json!([p("one"), p("two words more"), p("three")]));
    let asked = take_along(&published, &mine, &browser, (&[], false));
    assert_eq!(asked.both.len(), 2);
    let of = |choice: Choice| {
        let mut asked = asked.clone();
        (0..2).for_each(|n| asked.choose(n, choice));
        let text = asked.text();
        let words = crate::adf::content(&text.doc).iter();
        let words = words.map(|it| plain(&holder("doc", json!([it]))).trim().to_string());
        (text.title, words.collect::<Vec<_>>())
    };
    assert_eq!(of(Choice::Mine).0, "Plan");
    assert_eq!(of(Choice::Mine).1, ["one", "three"]);
    assert_eq!(of(Choice::Theirs).0, "Theirs");
    assert_eq!(of(Choice::Theirs).1, ["one", "two words more", "three"]);

    // An old title is no question.
    let asked = take_along(&published, &mine, &browser, (&[], true));
    assert_eq!((asked.both.len(), &*asked.title), (1, "Plan"));

    // Both changed it: "Each" has the two of them.
    let mine = text(json!([p("one"), p("two mine"), p("three")]));
    let mut asked = take_along(&published, &mine, &browser, (&[], true));
    asked.choose(0, Choice::Each);
    let expected = json!([p("one"), p("two mine"), p("two words more"), p("three")]);
    assert!(same(&asked.text().doc, &text(expected).doc));
}

/// The browser has another text in the place of a block, and something new beside it.
#[test]
fn written_anew_is_one_question() {
    let published = text(json!([p("one"), p("We ship in May"), p("three")]));
    let mine = text(json!([p("one"), p("My words. We ship in May"), p("three")]));
    let theirs = json!([
        p("one"),
        p("Browser words here, again"),
        p("And more of those"),
        p("three")
    ]);
    let words = |merge: &Merge, choice: Choice| {
        let mut merge = merge.clone();
        assert_eq!(merge.both.len(), 1);
        merge.choose(0, choice);
        plain(&merge.doc)
    };
    let of_browser = take_along(&published, &mine, &text(theirs.clone()), (&[], false));
    let solve = merge(&published, &mine, &text(theirs.clone()));
    let swapped = merge(&published, &text(theirs), &mine);
    for (all, own, other) in [
        (&of_browser, Choice::Mine, Choice::Theirs),
        (&solve, Choice::Mine, Choice::Theirs),
        (&swapped, Choice::Theirs, Choice::Mine),
    ] {
        assert!(all.both[0].mine.is_some() && all.both[0].theirs.is_some());
        let kept = words(all, own);
        assert!(kept.contains("My words") && !kept.contains("Browser words"));
        let kept = words(all, other);
        assert!(!kept.contains("My words") && kept.contains("Browser words"));
        let kept = words(all, Choice::Each);
        assert!(kept.contains("My words") && kept.contains("Browser words"));
        // What has no place of mine is never part of the question.
        assert!(kept.contains("And more of those"));
    }
}

/// Another list in the place of mine isn't mine with other lines.
#[test]
fn another_list_is_one_question() {
    let list = |lines: &[&str]| {
        let lines = lines.iter();
        let items: Vec<_> = lines
            .map(|it| json!({"type": "listItem", "content": [p(it)]}))
            .collect();
        json!({"type": "bulletList", "content": items})
    };
    let base = text(json!([p("one"), list(&["a", "b"]), p("three")]));
    let mine = list(&["a", "b", "c"]);
    let theirs = list(&["x", "y"]);
    let with_mine = text(json!([p("one"), mine, p("three")]));
    let with_theirs = text(json!([p("one"), theirs, p("new"), p("three")]));
    let asked = merge(&base, &with_mine, &with_theirs);
    assert_eq!(asked.both.len(), 1);
    let sides = |it: &Both| (it.mine.clone().unwrap(), it.theirs.clone().unwrap());
    assert_eq!(sides(&asked.both[0]), (mine.clone(), theirs.clone()));
    let asked = merge(&base, &with_theirs, &with_mine);
    assert_eq!(asked.both.len(), 1);
    assert_eq!(sides(&asked.both[0]), (theirs, mine));
}

#[test]
fn still_what_was_shown() {
    let is = |now: Value, shown: Value, published: Value| {
        let on = json!([p("both"), p("x")]);
        is_still(&text(now), &text(shown), &text(published), &text(on))
    };
    let shown = || json!([p("both more"), p("x")]);
    assert!(is(shown(), shown(), json!([p("both"), p("other")])));
    // Measured: publishing what the draft has gives its new words twice.
    assert!(is(json!([p("both more more"), p("x")]), shown(), shown()));
    let new = || json!([p("both"), p("new"), p("x")]);
    assert!(is(
        json!([p("both"), p("new"), p("new"), p("x")]),
        new(),
        new()
    ));
    let mine = || json!([p("both mine"), p("x")]);
    let theirs = || json!([p("both theirs"), p("x")]);
    assert!(is(json!([p("both mine theirs"), p("x")]), theirs(), mine()));
    assert!(is(mine(), theirs(), mine()));

    // The copy isn't my new block.
    let copied = json!([p("both more"), p("x"), p("both more")]);
    let published = json!([p("both more"), p("x"), p("mine")]);
    assert!(!is(copied, shown(), published));

    let marked = json!([{"type": "strong"}]);
    for now in [
        json!([p("both more x"), p("x")]),
        json!([p("both more more more"), p("x")]),
        json!([p("both both more"), p("x")]),
        json!([p("more both"), p("x")]),
        json!([p("both"), p("x")]),
        json!([p("both more")]),
        json!([p("both more"), p("x"), p("x x")]),
        json!([p("both more"), p("x"), p("x")]),
        json!([p("x"), p("both more")]),
        json!([p("both more"), p("both more"), p("x")]),
        json!([{"type": "heading", "attrs": {"level": 1},
            "content": [{"type": "text", "text": "both more"}]}, p("x")]),
        json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "both more more", "marks": marked}]}, p("x")]),
    ] {
        assert!(!is(now.clone(), shown(), shown()), "{now}");
    }
    let code = |words: &str| {
        let code = json!([{"type": "codeBlock", "content": [{"type": "text", "text": words}]}]);
        text(code)
    };
    let was = code("if a:\n b");
    assert!(!is_still(&code("if a:\n  b"), &was, &was, &was));
    let other = titled("Other", shown());
    assert!(!is_still(
        &other,
        &text(shown()),
        &text(shown()),
        &text(shown())
    ));
}
