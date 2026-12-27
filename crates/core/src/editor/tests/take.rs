//! Another version of the document comes in while someone writes.

use super::*;

fn paragraph(id: &str, text: &str) -> Value {
    json!({"type": "paragraph", "attrs": {"localId": id}, "content": [{"type": "text", "text": text}]})
}

fn doc(content: Vec<Value>) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

/// The words before the caret in its block, and those after it.
fn around(editor: &Editor) -> (String, String) {
    let head = editor.selection().head;
    let mut leaves: Vec<&Node> = Vec::new();
    fn add<'a>(nodes: &'a [Node], out: &mut Vec<&'a Node>) {
        for node in nodes {
            match node {
                Node::Holder(it) => add(&it.children, out),
                node => out.push(node),
            }
        }
    }
    add(editor.nodes(), &mut leaves);
    match leaves.into_iter().find(|it| it.key() == head.text) {
        Some(Node::Text(it)) => {
            let (before, after) = it.line.text.split_at(head.at);
            (before.into(), after.into())
        }
        _ => Default::default(),
    }
}

fn caret(editor: &mut Editor, block: usize, at: usize) {
    let text = editor.nodes()[block].key();
    let spot = Spot { text, at };
    editor.select(Selection {
        anchor: spot,
        head: spot,
    });
}

#[test]
fn caret_stays_in_its_word() {
    let old = doc(vec![
        paragraph("a", "one"),
        paragraph("b", "the second line"),
    ]);
    let mut editor = Editor::new(Some(&old));
    caret(&mut editor, 1, 7);
    let first = editor.nodes()[0].clone();
    // A block above it, words before it in the same line, and words behind it.
    let new = doc(vec![
        paragraph("n", "new"),
        paragraph("a", "one"),
        paragraph("b", "Kim says: the second long line"),
    ]);
    editor.go_on_with(&new);
    assert_eq!(
        around(&editor),
        ("Kim says: the sec".into(), "ond long line".into())
    );
    // The other one is still the very same block.
    assert!(editor.nodes()[1].is(&first));
    assert_eq!(editor.snapshot().document(), new);
}

#[test]
fn caret_when_its_block_goes() {
    let all = ["one", "two", "three"].map(|it| paragraph(it, it));
    let mut editor = Editor::new(Some(&doc(all.to_vec())));
    caret(&mut editor, 1, 2);
    editor.go_on_with(&doc(vec![all[0].clone(), all[2].clone()]));
    assert_eq!(around(&editor), (String::new(), "three".into()));
    caret(&mut editor, 1, 2);
    editor.go_on_with(&doc(vec![all[0].clone()]));
    assert_eq!(around(&editor), ("one".into(), String::new()));
}

#[test]
fn caret_in_a_table() {
    let cell =
        |text: &str| json!({"type": "tableCell", "attrs": {}, "content": [paragraph(text, text)]});
    let row = |cells: [&str; 2]| json!({"type": "tableRow", "content": cells.map(cell)});
    let table = |rows: Vec<Value>| {
        doc(vec![
            json!({"type": "table", "attrs": {"localId": "t"}, "content": rows}),
        ])
    };
    let mut editor = Editor::new(Some(&table(vec![row(["a", "b"]), row(["c", "delta"])])));
    let Node::Holder(it) = &editor.nodes()[0] else {
        panic!("no table")
    };
    let text = it.children[1].children()[1].children()[0].key();
    let spot = Spot { text, at: 3 };
    editor.select(Selection {
        anchor: spot,
        head: spot,
    });
    editor.go_on_with(&table(vec![
        row(["new", "row"]),
        row(["a", "other"]),
        row(["c", "delta"]),
    ]));
    assert_eq!(around(&editor), ("del".into(), "ta".into()));
}

#[test]
fn undo_starts_again() {
    let mut editor = Editor::new(Some(&doc(vec![paragraph("a", "one")])));
    caret(&mut editor, 0, 3);
    editor.act(Act::Type(" more".into()), Instant::now());
    editor.go_on_with(&doc(vec![
        paragraph("a", "one more"),
        paragraph("k", "from Kim"),
    ]));
    assert_eq!((editor.steps(), editor.undo()), (0, false));
    editor.act(Act::Type("!".into()), Instant::now());
    assert!(editor.undo());
    assert_eq!(
        adf::plain(&editor.snapshot().document())
            .matches("Kim")
            .count(),
        1
    );
}

#[test]
fn comment_is_found_again() {
    let marked = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "word", "marks": [{"type": "annotation",
            "attrs": {"id": "c1", "annotationType": "inlineComment"}}]},
        {"type": "text", "text": " rest"}]}]});
    let mut editor = Editor::new(Some(&marked));
    assert!(editor.has_comment("c1"));
    let text = editor.nodes()[0].key();
    editor.select(Selection {
        anchor: Spot { text, at: 0 },
        head: Spot { text, at: 5 },
    });
    let steps = editor.steps();
    editor.act(Act::Back(By::Letter), Instant::now());
    assert_eq!(editor.take_lost(), Some(Lost(vec!["c1".into()])));
    assert_eq!(
        (editor.has_comment("c1"), editor.steps()),
        (false, steps + 1)
    );
    editor.undo();
    assert!(editor.has_comment("c1"));
}
