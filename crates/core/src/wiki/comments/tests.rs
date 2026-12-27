use super::*;
use crate::fake_wiki::doc;

/// The nth place of these words, as someone selects it.
fn select(doc: &Value, words: &str, n: usize) -> Words {
    let words: Vec<char> = words.chars().collect();
    let start = places(&letters(doc), &words)[n];
    Words::select(doc, start..start + words.len()).unwrap()
}

/// Which one it is now, of how many.
fn now(words: &Words, paragraphs: &[&str]) -> Option<(usize, usize)> {
    words.find(&doc(paragraphs)).map(|it| (it.index, it.count))
}

#[test]
fn letters_as_confluence_counts() {
    let text = |text: &str| json!({"type": "text", "text": text});
    let page = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [text("hi "), {"type": "mention", "attrs": {"text": "@Kim"}},
            text(" you"), {"type": "hardBreak"}, text("there")]},
        {"type": "codeBlock", "content": [text("code")]},
        {"type": "panel", "content": [{"type": "paragraph", "content": [text("a\u{a0}b")]}]},
    ]});
    assert_eq!(
        letters(&page).into_iter().collect::<String>(),
        "hi  youtherea b"
    );
    // Over the code, and over the end of a block.
    let words = Words::select(&page, 8..14).unwrap();
    assert_eq!(words.words, "herea");
    let found = words.find(&page).unwrap();
    assert_eq!((found.index, found.count, found.letters), (0, 1, 8..13));
}

#[test]
fn nothing_selected() {
    let page = doc(&["a  b"]);
    assert!(Words::select(&page, 1..3).is_none());
    assert!(Words::select(&page, 2..2).is_none());
    assert!(Words::select(&page, 7..9).is_none());
    // Backwards isn't a range.
    #[allow(clippy::reversed_empty_ranges)]
    let backwards = 3..1;
    assert!(Words::select(&page, backwards).is_none());
    assert_eq!(Words::select(&page, 0..2).unwrap().words, "a");
}

#[test]
fn found_after_a_change() {
    let old = [
        "The first plan is about the garden.",
        "The second plan is about the house.",
    ];
    let words = select(&doc(&old), "plan", 1);
    assert_eq!(now(&words, &old), Some((1, 2)));
    let more = ["A plan before it.", old[0], old[1]];
    assert_eq!(now(&words, &more), Some((2, 3)));
    // Only what is before it is the same.
    let shorter = [old[0], "The second plan failed."];
    assert_eq!(now(&words, &shorter), Some((1, 2)));
    // Its line is gone, or has other words. The other one is about something else.
    assert_eq!(now(&words, &[old[0]]), None);
    assert_eq!(
        now(&words, &[old[0], "The second idea is about the house."]),
        None
    );
}

/// Rows of a table often say the same. When one of them goes, nobody knows which one stayed.
#[test]
fn alike_places() {
    let row = "Status of this part of the project: done.";
    let rows = [row, row, row, row, row];
    let words = select(&doc(&rows), "done", 2);
    assert_eq!(now(&words, &rows), Some((2, 5)));
    assert_eq!(now(&words, &rows[1..]), None);
    let named = ["Garden", row, "House", row, "Kitchen", row];
    let words = select(&doc(&named), "done", 1);
    // All that was kept around it is still there.
    let long = "x".repeat(300);
    let mut later = named.to_vec();
    later.push(&long);
    assert_eq!(now(&words, &later), Some((1, 3)));
    let mut longer = vec!["z", &long, "Garden"];
    longer.extend(&named[1..]);
    longer.push(&long);
    let words = select(&doc(&longer), "done", 1);
    longer.insert(0, "New.");
    assert_eq!(now(&words, &longer), Some((1, 3)));
    // The same words stay in the other rows when this one goes.
    longer.retain(|it| *it != "House");
    longer.remove(4);
    assert_eq!(now(&words, &longer), None);
}

#[test]
fn short_texts() {
    let words = select(&doc(&["see the fox"]), "fox", 0);
    assert_eq!(now(&words, &["now see the fox"]), Some((0, 1)));
    assert_eq!(now(&words, &["no fox"]), None);
    // One word says too little to find it anywhere else.
    let words = select(&doc(&["Yes"]), "Yes", 0);
    assert_eq!(now(&words, &["Yes"]), Some((0, 1)));
    assert_eq!(now(&words, &["Yes, but no"]), None);
}

#[test]
fn marks_on_letters() {
    let mut page = doc(&["one two", "three"]);
    mark_letters(&mut page, &(4..10), "a");
    mark_letters(&mut page, &(5..8), "b");
    assert_eq!(place(&page, "a"), Place::Here(4..10));
    assert_eq!(place(&page, "b"), Place::Here(5..8));
    assert_eq!(place(&page, "c"), Place::Lost);
    assert_eq!(letters(&page), letters(&doc(&["one two", "three"])));
    let line = page["content"][0]["content"].as_array().unwrap();
    let line = line
        .iter()
        .map(|it| (it["text"].as_str().unwrap(), marks(it).len()));
    let line: Vec<_> = line.collect();
    assert_eq!(line, [("one ", 0), ("t", 1), ("wo", 2)]);

    // A comment on a picture has a place and no letters.
    let picture = json!({"type": "media", "marks": [
        {"type": "annotation", "attrs": {"id": "p"}}]});
    page["content"].as_array_mut().unwrap().insert(1, picture);
    assert_eq!(place(&page, "p"), Place::Here(7..7));
}

#[test]
fn empty_comments() {
    assert!(is_empty(&doc(&[])));
    assert!(is_empty(&doc(&["", "  "])));
    assert!(!is_empty(&doc(&["", "a"])));
    let only =
        |node: Value| json!({"type": "doc", "content": [{"type": "paragraph", "content": [node]}]});
    assert!(is_empty(&only(json!({"type": "hardBreak"}))));
    assert!(!is_empty(&only(
        json!({"type": "emoji", "attrs": {"text": "👍"}})
    )));
}
