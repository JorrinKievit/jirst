//! What pages of Confluence have: layouts, macros, comments on words, and all that changes blocks.

use super::*;
use crate::adf::{Align, Width};

type Change = fn(&mut Editor) -> Result<(), Refused>;

/// Does one change, and checks the result, that Confluence takes it, and that it is one step.
#[track_caller]
fn change(before: &str, change: Change, after: &str) -> Editor {
    let mut editor = editor(before);
    let start = show_nodes(&editor.nodes, None);
    let result = change(&mut editor);
    assert_eq!(result, Ok(()), "from {before}");
    assert_eq!(show(&editor), after, "from {before}");
    schema::check(&editor.as_document(&editor.nodes));
    let end = show_nodes(&editor.nodes, None);
    assert!(editor.undo());
    assert_eq!(show_nodes(&editor.nodes, None), start);
    assert!(!editor.undo() && editor.redo());
    assert_eq!(show_nodes(&editor.nodes, None), end);
    editor
}

#[track_caller]
fn refused(before: &str, change: Change, why: Refused) {
    let mut editor = editor(before);
    let start = show(&editor);
    assert_eq!(change(&mut editor), Err(why), "from {before}");
    assert_eq!(show(&editor), start);
    assert!(!editor.undo());
}

/// The key of the first block with this name.
fn key(editor: &Editor, name: &str) -> u64 {
    fn find(nodes: &[Node], name: &str) -> Option<u64> {
        nodes.iter().find_map(|node| {
            let is_it = show_node(node, None).split('(').next() == Some(name);
            is_it
                .then(|| node.key())
                .or_else(|| find(node.children(), name))
        })
    }
    find(&editor.nodes, name).expect(name)
}

/// The keys of the outermost blocks.
fn keys(editor: &Editor, range: Range<usize>) -> Vec<u64> {
    editor.nodes[range].iter().map(Node::key).collect()
}

fn page() -> Value {
    serde_json::from_str(include_str!("../../adf/confluence.json")).unwrap()
}

fn select(editor: &mut Editor, words: &str) {
    go_to(editor, words);
    editor.selection.anchor.at -= words.len();
}

fn back() -> Act {
    Act::Back(By::Letter)
}

#[test]
fn open_and_save() {
    let page = page();
    let editor = Editor::new(Some(&page));
    assert_eq!(editor.document().as_ref(), Some(&page));
    assert!(!editor.changed());
    let kinds = |name: &str| {
        let nodes = editor.nodes.iter().filter(|node| node.name() == name);
        nodes.map(|node| node.kind().is_some()).collect::<Vec<_>>()
    };
    assert_eq!(kinds("layoutSection"), [true; 5]);
    assert_eq!(kinds("bodiedExtension"), [true; 2]);
    // No published schema says what can be in tabs.
    assert_eq!(kinds("multiBodiedExtension"), [false]);
    let whole = editor.nodes.iter().filter_map(|node| match node {
        Node::Whole(it) => Some((&*it.name, it.kind())),
        _ => None,
    });
    let whole: Vec<_> = whole.collect();
    for expected in [
        ("extension", Whole::Macro),
        ("extension", Whole::Chart),
        ("embedCard", Whole::Card),
        ("rule", Whole::Other),
    ] {
        assert!(whole.contains(&expected), "{expected:?}");
    }
}

#[test]
fn one_word() {
    let page = page();
    // In a column, a macro, a table, and next to two comments on one word.
    for words in ["column 1", "excerpt body", "h2", "one "] {
        let mut editor = Editor::new(Some(&page));
        go_to(&mut editor, words);
        editor.act(typed("x"), Instant::now());
        let after = editor.document().unwrap();
        let place = adf::difference(&page, &after).unwrap();
        assert!(place.ends_with("/text"), "{words}: {place}");
        let blocks = adf::content(&page).iter().zip(adf::content(&after));
        assert_eq!(blocks.filter(|(a, b)| a != b).count(), 1);
        // With the letter away again, nothing at all differs.
        editor.act(back(), Instant::now());
        assert_eq!(adf::difference(&page, &editor.document().unwrap()), None);
    }
}

/// `takes` and `marks` against the schema, for every place and block.
#[test]
fn what_may_be_where() {
    let p = || json!({"type": "paragraph"});
    let card = json!({"url": "https://example.com", "layout": "center"});
    let of = |kind: &str, child: Value| json!({"type": kind, "content": [child]});
    let expand =
        |kind: &str, child| json!({"type": kind, "attrs": {"title": ""}, "content": [child]});
    let table = |child| of("table", of("tableRow", of("tableCell", child)));
    let excerpt = json!({"extensionType": "a", "extensionKey": "b"});
    let bodied = |child| json!({"type": "bodiedExtension", "attrs": excerpt, "content": [child]});
    let layout = |child| {
        json!({"type": "layoutSection", "content": [
            {"type": "layoutColumn", "attrs": {"width": 50}, "content": [child]}]})
    };
    let panel =
        |child| json!({"type": "panel", "attrs": {"panelType": "info"}, "content": [child]});
    let media = json!({"type": "media", "attrs": {"type": "file", "id": "a", "collection": ""}});
    let tasks = json!({"type": "taskList", "attrs": {"localId": "a"}, "content": [
        {"type": "taskItem", "attrs": {"localId": "b", "state": "TODO"}}]});
    let decisions = json!({"type": "decisionList", "attrs": {"localId": "a"}, "content": [
        {"type": "decisionItem", "attrs": {"localId": "b", "state": "DECIDED"}}]});
    let synced = json!({"type": "syncBlock", "attrs": {"resourceId": "a", "localId": "b"}});
    let blocks = [
        p(),
        json!({"type": "heading", "attrs": {"level": 1}}),
        json!({"type": "codeBlock"}),
        json!({"type": "rule"}),
        json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [media]}),
        of("mediaGroup", media.clone()),
        json!({"type": "blockCard", "attrs": {"url": "https://example.com"}}),
        json!({"type": "embedCard", "attrs": card}),
        json!({"type": "extension", "attrs": excerpt}),
        of("bulletList", of("listItem", p())),
        of("orderedList", of("listItem", p())),
        tasks,
        decisions,
        of("blockquote", p()),
        panel(p()),
        expand("expand", p()),
        table(p()),
        bodied(p()),
        layout(p()),
        synced,
    ];
    let inside = |place: Place, child: Value| match place {
        Place::Document => child,
        Place::Quote => of("blockquote", child),
        Place::Item => of("bulletList", of("listItem", child)),
        Place::Panel => panel(child),
        Place::Expand => expand("expand", child),
        Place::Nested => expand("expand", expand("nestedExpand", child)),
        Place::Cell => table(child),
        Place::Column => layout(child),
        Place::Macro => bodied(child),
    };
    for place in [
        Place::Document,
        Place::Quote,
        Place::Item,
        Place::Panel,
        Place::Expand,
        Place::Nested,
        Place::Cell,
        Place::Column,
        Place::Macro,
    ] {
        for block in &blocks {
            let name = adf::kind(block);
            let mut block = block.clone();
            if name == "expand" && !matches!(place, Place::Document | Place::Column) {
                block["type"] = "nestedExpand".into();
            }
            let fine = schema::is_fine(&doc(json!([inside(place, block.clone())])));
            assert_eq!(place.takes(name), fine, "{name} in {place:?}");
            let kind = match name {
                "paragraph" => TextKind::Paragraph,
                "heading" => TextKind::Heading(1),
                "codeBlock" => TextKind::Code { language: None },
                _ => continue,
            };
            for mark in [
                json!({"type": "alignment", "attrs": {"align": "end"}}),
                json!({"type": "indentation", "attrs": {"level": 1}}),
                json!({"type": "fontSize", "attrs": {"fontSize": "small"}}),
                json!({"type": "breakout", "attrs": {"mode": "wide"}}),
            ] {
                block["marks"] = json!([mark]);
                let fine = schema::is_fine(&doc(json!([inside(place, block.clone())])));
                let can = place.marks(&kind).contains(&adf::kind(&mark));
                assert_eq!(
                    can,
                    fine && place.takes(name),
                    "{mark} on {name} in {place:?}"
                );
            }
        }
    }
}

#[test]
fn layouts() {
    let three: Change = |it| it.set_layout(&[25., 50., 25.]);
    change(
        "p(a) p(^b) p(c|) p(d)",
        three,
        "p(a) cols(col(p(^b) p(c|)) col(p()) col(p())) p(d)",
    );
    // All of a list goes along, not one item without the others.
    change(
        "ul(li(p(a|)) li(p(b)))",
        three,
        "cols(col(ul(li(p(a|)) li(p(b)))) col(p()) col(p()))",
    );
    let wide = change(
        "cols(col(p(a|)) col(p(b)))",
        three,
        "cols(col(p(a|)) col(p(b)) col(p()))",
    );
    let widths = |editor: &Editor| {
        let columns = &editor.as_document(&editor.nodes)["content"][0]["content"];
        let columns = columns.as_array().unwrap().iter();
        columns
            .map(|it| it["attrs"]["width"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&wide), [25, 50, 25]);
    let two: Change = |it| it.set_layout(&[33.33, 66.66]);
    let less = change(
        "cols(col(p(a)) col(p(b)) col(p()) col(p(c|)))",
        two,
        "cols(col(p(a)) col(p(b) p(c|)))",
    );
    assert_eq!(widths(&less), [json!(33.33), json!(66.66)]);
    // The caret was in an empty column that went.
    change(
        "cols(col(p(a)) col(p(b)) col(p(|)))",
        two,
        "cols(col(p(a)) col(p(b|)))",
    );
    for widths in [&[100.][..], &[16.; 6], &[0., 50.], &[f32::NAN, 50.]] {
        let mut editor = editor("p(a)");
        assert_eq!(editor.set_layout(widths), Err(Refused::Columns));
    }
    // Not a layout in a layout.
    refused(
        "p(^a) cols(col(p(b|)) col(p()))",
        three,
        Refused::NotAllowed,
    );
    refused("syncBlock(^|)", three, Refused::NotAllowed);
    let layout = || Act::InsertBlock(NewBlock::Layout(vec![50., 50.]));
    let same = "cols(col(p(a|)) col(p(b)))";
    check(same, [layout()], same);
    check("p(a|b)", [layout()], "p(a) cols(col(p(|)) col(p())) p(b)");
}

#[test]
fn columns() {
    let right: Change = |it| it.add_column(true);
    let left: Change = |it| it.add_column(false);
    change(
        "cols(col(p(a|)) col(p(b)))",
        right,
        "cols(col(p(a)) col(p(|)) col(p(b)))",
    );
    change(
        "cols(col(p(a|)) col(p(b)))",
        left,
        "cols(col(p(|)) col(p(a)) col(p(b)))",
    );
    refused("p(a|)", right, Refused::Nothing);
    refused(
        "cols(col(p(a|)) col(p()) col(p()) col(p()) col(p()))",
        right,
        Refused::Columns,
    );
    let gone: Change = Editor::remove_column;
    change(
        "cols(col(p(a)) col(p(b|)) col(p(c)))",
        gone,
        "cols(col(p(a) p(b|)) col(p(c)))",
    );
    change(
        "cols(col(p(a|)) col(p(b)) col(p(c)))",
        gone,
        "cols(col(p(a|) p(b)) col(p(c)))",
    );
    change(
        "cols(col(p(a)) col(p(|)) col(p(c)))",
        gone,
        "cols(col(p(a|)) col(p(c)))",
    );
    change("cols(col(p(a)) col(p(b|))) p(c)", gone, "p(a) p(b|) p(c)");
    change("cols(col(p(a|))) p(c)", gone, "p(a|) p(c)");
    change("cols(col(p()) col(p(|)))", gone, "p(|)");
}

#[test]
fn editing_columns_and_macros() {
    let forward = || Act::Forward(By::Letter);
    // An empty layout or macro goes, one with words stays.
    check("p(a) cols(col(p(|)) col(p()))", [back()], "p(a) p(|)");
    check("p(a) cols(col(p()) col(p(|)))", [back()], "p(a) p(|)");
    let filled = "p(a) cols(col(p(|)) col(p(b)))";
    check(filled, [back()], filled);
    check("p(a) macro(p(|))", [back()], "p(a) p(|)");
    let filled = "p(a) macro(p(|b))";
    check(filled, [back()], filled);
    // No text crosses the edge of a column or macro.
    for same in [
        "cols(col(p(a)) col(p(|b)))",
        "macro(p(|a)) p(b)",
        "p(b) macro(p(|a))",
    ] {
        check(same, [back()], same);
    }
    for same in [
        "cols(col(p(a|)) col(p(b)))",
        "macro(p(a|)) p(b)",
        "p(a|) macro(p(b))",
    ] {
        check(same, [forward()], same);
    }
    check("macro(p(a)) p(|b)", [back()], "macro(p(a|)) p(b)");
    check(
        "cols(col(p(a)) col(p(b))) p(|)",
        [back()],
        "cols(col(p(a)) col(p(b|)))",
    );
    // A selection over columns empties them, and one around the whole layout takes it away.
    check(
        "cols(col(p(a^b)) col(p(c)) col(p(d|e)))",
        [back()],
        "cols(col(p(a|)) col(p()) col(p(e)))",
    );
    check(
        "p(a^b) cols(col(p(c)) col(p(d))) p(e|f)",
        [back()],
        "p(a|f)",
    );
    check("p(a^b) macro(p(c) p(d|))", [back()], "p(a|)");
    check("macro(p(^a|))", [back()], "macro(p(|))");
    check("macro(p(a|b))", [Act::Enter], "macro(p(a) p(|b))");
    // What a macro doesn't take isn't made, and doesn't split it.
    let same = "macro(p(a|b))";
    check(same, [Act::InsertBlock(NewBlock::Expand)], same);
    let excerpt = || {
        let attrs = json!({"extensionType": "a", "extensionKey": "b"});
        Act::InsertBlock(NewBlock::Macro { attrs, body: true })
    };
    check(same, [excerpt()], same);
    check("p(a|)", [excerpt()], "p(a) macro(p(|))");
    // What is pasted there is still somewhere.
    let nodes = editor("macro(p(x))").nodes;
    check(
        "p(1) macro(p(a|)) p(2)",
        [Act::Paste(nodes)],
        "p(1) macro(p(a|)) macro(p(x|)) p(2)"
            .replacen('|', "", 1)
            .as_str(),
    );
    let nodes = editor("cols(col(p(x)) col(p(y)))").nodes;
    check(
        "cols(col(p(|)) col(p(b)))",
        [Act::Paste(nodes)],
        "cols(col(p(x) p(y|)) col(p(b)))",
    );
    // An expand in a column is one of the page.
    let made = change(
        "cols(col(p(a|)) col(p()))",
        |it| {
            it.act(
                Act::Wrap(Some(Holder::Expand { title: "T".into() })),
                Instant::now(),
            );
            Ok(())
        },
        "cols(col(expand(p(a|))) col(p()))",
    );
    let text = made.document().unwrap().to_string();
    assert!(text.contains(r#""type":"expand""#));
}

/// A macro in a cell isn't in the schema, but in old pages it is there.
#[test]
fn macro_in_a_cell() {
    let excerpt = json!({"type": "bodiedExtension",
        "attrs": {"extensionType": "a", "extensionKey": "b"}, "content": [{"type": "paragraph",
        "content": [{"type": "text", "text": "in"}]}]});
    let table = json!({"type": "table", "content": [{"type": "tableRow", "content": [
        {"type": "tableCell", "attrs": {}, "content": [excerpt]}]}]});
    let start =
        doc(json!([table, {"type": "paragraph", "content": [{"type": "text", "text": "z"}]}]));
    let mut editor = Editor::new(Some(&start));
    let moved = keys(&editor, 0..1);
    assert_eq!(editor.move_block(&moved, To::Down), Ok(()));
    let after = editor.document().unwrap();
    assert_eq!(after["content"][1], start["content"][0]);
}

/// An expand in another one can't have a table, card or expand in it. Nothing takes it apart.
#[test]
fn nothing_falls_apart() {
    let text = |words: &str| {
        json!({"type": "paragraph",
        "content": [{"type": "text", "text": words}]})
    };
    let cell = |content: Value| {
        json!({"type": "table", "content": [{"type": "tableRow",
        "content": [{"type": "tableCell", "attrs": {}, "content": [content]}]}]})
    };
    let card = json!({"type": "blockCard", "attrs": {"url": "https://example.com"}});
    let nested = json!({"type": "nestedExpand", "attrs": {"title": "In"},
        "content": [text("b")]});
    for inside in [cell(text("b")), card, nested] {
        let expand = json!({"type": "expand", "attrs": {"title": "Out"},
            "content": [text("a"), inside]});
        let start = doc(json!([text("first"), expand]));
        let mut editor = Editor::new(Some(&start));
        go_to(&mut editor, "first");
        let anchor = editor.selection.head;
        go_to(&mut editor, "a");
        editor.selection.anchor = anchor;
        let title = String::new();
        editor.act(Act::Wrap(Some(Holder::Expand { title })), Instant::now());
        assert_eq!(editor.document().as_ref(), Some(&start));
    }
    // An old macro in a cell with a table in it stays around it.
    let excerpt = json!({"type": "bodiedExtension",
        "attrs": {"extensionType": "a", "extensionKey": "b"},
        "content": [cell(text("deep"))]});
    let start = doc(json!([cell(excerpt)]));
    let mut editor = Editor::new(Some(&start));
    let key = editor.nodes[0].children()[0].children()[0].children()[0].key();
    assert_eq!(editor.unwrap(key), Err(Refused::NotAllowed));
    assert_eq!(editor.document().as_ref(), Some(&start));
}

/// A table that has a macro in a cell from before doesn't bring it into another macro.
#[test]
fn no_macro_in_a_macro() {
    let text = |words: &str| {
        json!({"type": "paragraph",
        "content": [{"type": "text", "text": words}]})
    };
    let attrs = json!({"extensionType": "a", "extensionKey": "b"});
    let excerpt = |words: &str| {
        json!({"type": "bodiedExtension", "attrs": attrs,
        "content": [text(words)]})
    };
    let table = json!({"type": "table", "content": [{"type": "tableRow", "content": [
        {"type": "tableCell", "attrs": {}, "content": [excerpt("in")]},
        {"type": "tableCell", "attrs": {}, "content": [text("next")]}]}]});
    let start = doc(json!([excerpt("other"), table]));
    let mut editor = Editor::new(Some(&start));
    let (table_key, near) = (editor.nodes[1].key(), editor.nodes[0].children()[0].key());
    let no = Err(Refused::NotAllowed);
    assert_eq!(editor.move_block(&[table_key], To::After(near)), no);
    go_to(&mut editor, "in");
    assert_eq!(editor.wrap_in_macro(attrs.clone()), no);
    // Around the whole table.
    let anchor = editor.selection.head;
    go_to(&mut editor, "next");
    editor.selection.anchor = anchor;
    assert_eq!(editor.wrap_in_macro(attrs.clone()), no);
    assert_eq!(editor.document().as_ref(), Some(&start));
    // What is pasted comes below.
    let table = editor.nodes[1..].to_vec();
    go_to(&mut editor, "other");
    editor.act(Act::Paste(table), Instant::now());
    let after = editor.document().unwrap();
    let kinds: Vec<_> = adf::content(&after).iter().map(adf::kind).collect();
    assert_eq!(kinds, ["bodiedExtension", "table", "table"]);
    assert!(!after["content"][0].to_string().contains("tableCell"));
    // An expand from a cell is another kind on the page.
    let nested = json!({"type": "nestedExpand", "attrs": {"title": "In"},
        "content": [excerpt("in")]});
    let pasted = Node::read_all(&[nested]);
    let mut editor = Editor::new(Some(&doc(json!([excerpt("other")]))));
    editor.act(Act::Paste(pasted), Instant::now());
    let after = editor.document().unwrap();
    assert_eq!(after["content"][1]["type"], "expand");
    assert_eq!(after["content"][1]["content"][0], excerpt("in"));
}

#[test]
fn macros() {
    let wrap: Change = |it| {
        it.wrap_in_macro(json!({"extensionType": "a", "extensionKey": "excerpt",
            "parameters": {"macroParams": {}}}))
    };
    change("p(^a) p(b|) p(c)", wrap, "macro(p(^a) p(b|)) p(c)");
    change("ul(li(p(a|)))", wrap, "macro(ul(li(p(a|))))");
    change(
        "cols(col(p(a|)) col(p()))",
        wrap,
        "cols(col(macro(p(a|))) col(p()))",
    );
    refused("macro(p(a|))", wrap, Refused::NotAllowed);
    refused("p(^a) macro(p(b|))", wrap, Refused::NotAllowed);
    refused("p(^a) expand(p(b|))", wrap, Refused::NotAllowed);
    refused("table(tr(td(p(a|))))", wrap, Refused::NotAllowed);
    let open = |name: &'static str| {
        move |it: &mut Editor| {
            let key = key(it, name);
            it.unwrap(key)
        }
    };
    let mut editor = editor("p(a) macro(p(b|) rule()) p(c)");
    assert_eq!(open("macro")(&mut editor), Ok(()));
    assert_eq!(show(&editor), "p(a) p(b|) rule() p(c)");
    let mut editor = super::editor("cols(col(p(a)) col(p()) col(p(b|)))");
    assert_eq!(open("cols")(&mut editor), Ok(()));
    assert_eq!(show(&editor), "p(a) p(b|)");
    let mut editor = super::editor("p(a)");
    assert_eq!(open("p")(&mut editor), Err(Refused::Nothing));

    // Each kind keeps its settings until `set_macro`, which changes nothing else.
    let page = page();
    let find = |document: &Value, key: &str| {
        let place = |node: &Value| node["attrs"]["extensionKey"] == key;
        adf::content(document).iter().position(place).unwrap()
    };
    let new = json!({"macroParams": {"name": {"value": "new"}}, "macroMetadata": {"title": "T"}});
    for name in ["excerpt", "toc", "tabs", "chart:default"] {
        let at = find(&page, name);
        let mut editor = Editor::new(Some(&page));
        let spot = Spot {
            text: editor.nodes[at].key(),
            at: 0,
        };
        assert_eq!(editor.set_macro(spot, new.clone(), false), Ok(()));
        let mut expected = page.clone();
        expected["content"][at]["attrs"]["parameters"] = new.clone();
        assert_eq!(editor.document(), Some(expected));
        if let Node::Holder(it) = &editor.nodes[at] {
            let Holder::Macro(it) = &it.kind else {
                panic!()
            };
            assert_eq!(
                (it.params.get("name"), it.title.as_deref()),
                (Some("new"), Some("T"))
            );
        }
        assert!(editor.undo() && !editor.changed());
    }
    // One in a line.
    let inline = json!({"type": "inlineExtension", "attrs": {"extensionType": "a",
        "extensionKey": "k", "parameters": {"macroParams": {"x": {"value": "1"}}}}});
    let text = json!({"type": "text", "text": "a"});
    let line = doc(json!([{"type": "paragraph", "content": [text, inline]}]));
    let mut editor = Editor::new(Some(&line));
    let spot = |at| Spot {
        text: editor.nodes[0].key(),
        at,
    };
    let (on, before) = (spot(1), spot(0));
    assert_eq!(
        editor.set_macro(before, new.clone(), false),
        Err(Refused::Nothing)
    );
    assert_eq!(editor.set_macro(on, new.clone(), false), Ok(()));
    let mut expected = line;
    expected["content"][0]["content"][1]["attrs"]["parameters"] = new;
    assert_eq!(editor.document(), Some(expected));
}

#[test]
fn comment_survives() {
    let now = Instant::now();
    let same = "p(a <1:b|c> d)";
    check(same, [Act::Enter, back()], same);
    check("p(a <1:b|c> d)", [typed("x")], "p(a <1:bx|c> d)");
    check("p(a <1:bc|> d)", [typed("x")], "p(a <1:bc>x| d)");
    let all = "p(a ^<1:bc>| d)";
    check(all, [Act::ClearFormatting], all);
    let with = |marks: &str| format!("p(z) p(a {marks} d)");
    for (selected, cut) in [
        ("bc", with("|")),
        ("c", with("<1:b>|")),
        ("a bc", "p(z) p(| d)".into()),
    ] {
        let mut editor = editor(&with("<1:bc>"));
        select(&mut editor, selected);
        let copied = editor.copy().nodes;
        editor.act(back(), now);
        assert_eq!(show(&editor), cut);
        let lost = (selected != "c").then(|| Lost(vec!["1".into()]));
        assert_eq!(editor.lost.clone(), lost.map_or(Vec::new(), |it| it.0));
        go_to(&mut editor, "z");
        editor.act(Act::Paste(copied.clone()), now);
        let there = show(&editor);
        assert_eq!(
            there.matches("<1:").count(),
            if selected == "c" { 2 } else { 1 },
            "{there}"
        );
        assert_eq!(editor.take_lost(), None);
        // A second time it is a copy.
        editor.act(Act::Paste(copied), now);
        assert_eq!(
            show(&editor).matches("<1:").count(),
            there.matches("<1:").count()
        );
    }
    // Copied over itself, it stays.
    let mut editor = editor("p(a <1:^bc|> d)");
    let copied = editor.copy();
    editor.act(Act::Paste(copied.nodes.clone()), now);
    assert_eq!(show(&editor), "p(a <1:bc>| d)");
    // Copied without cutting, into another page, and as a text of its own.
    go_to(&mut editor, "a");
    editor.act(Act::Paste(copied.nodes.clone()), now);
    assert_eq!(show(&editor), "p(abc| <1:bc> d)");
    let mut other = super::editor("p(|)");
    other.act(Act::Paste(copied.nodes.clone()), now);
    assert_eq!(show(&other), "p(bc|)");
    assert!(!copied.document().to_string().contains("annotation"));
    // Two on one word, of which one goes.
    let mut editor = super::editor("p(<1:a<2:bc>>)");
    select(&mut editor, "bc");
    editor.act(back(), now);
    assert_eq!(editor.take_lost(), Some(Lost(vec!["2".into()])));
}

#[test]
fn comment_lost() {
    let now = Instant::now();
    let start = "p(a <1:^bc|> d) p(<2:e>)";
    let lost = |id: &str| Some(Lost(vec![id.into()]));
    let mut one = editor(start);
    one.act(back(), now);
    assert_eq!(one.take_lost(), lost("1"));
    // It is told once.
    one.act(typed("x"), now);
    assert_eq!(one.take_lost(), None);
    while one.undo() {}
    assert_eq!(show_nodes(&one.nodes, None), "p(a <1:bc> d) p(<2:e>)");
    assert_eq!(one.take_lost(), None);
    assert!(one.redo());
    assert_eq!(one.take_lost(), lost("1"));
    // Undone before anybody asked.
    let mut one = editor(start);
    one.act(back(), now);
    one.undo();
    assert_eq!(one.take_lost(), None);
    // Letter by letter, and with the whole block.
    let mut one = editor("p(<1:bc|>)");
    one.act(back(), now);
    assert_eq!(one.take_lost(), None);
    one.act(back(), now);
    assert_eq!(one.take_lost(), lost("1"));
    let mut one = editor("macro(p(<1:bc|>)) p(<2:e>)");
    let key = key(&one, "macro");
    one.act(Act::Remove(key), now);
    assert_eq!(one.take_lost(), lost("1"));
    // Code can't have any.
    let mut one = editor("p(<1:bc|>)");
    one.act(Act::Kind(TextKind::Code { language: None }), now);
    assert_eq!(one.take_lost(), lost("1"));
    // A picture can.
    let picture = json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "file", "id": "a", "collection": ""}, "marks": [
            {"type": "annotation", "attrs": {"id": "1", "annotationType": "inlineComment"}}]}]});
    let mut one = Editor::new(Some(&doc(json!([picture, {"type": "paragraph"}]))));
    let picture = keys(&one, 0..1);
    assert_eq!(one.copy_block(&picture), Ok(()));
    let text = one.document().unwrap().to_string();
    assert_eq!(
        (
            text.matches("mediaSingle").count(),
            text.matches("annotation\"").count()
        ),
        (2, 1)
    );
    one.act(Act::Remove(picture[0]), now);
    assert_eq!(one.take_lost(), lost("1"));
}

#[test]
fn looks() {
    let marks = |editor: &Editor, at: usize| {
        let node = editor.nodes[at].json();
        let marks = node["marks"].as_array().cloned().unwrap_or_default();
        let marks = marks.iter().map(|mark| {
            let value = mark["attrs"].as_object().unwrap().values().next().unwrap();
            format!("{} {value}", adf::kind(mark))
        });
        marks.collect::<Vec<_>>().join(", ")
    };
    let mut two = editor("p(^a) h2(b) rule() p(c|)");
    assert_eq!(two.set_align(Align::Center), Ok(()));
    for at in [0, 1, 3] {
        assert_eq!(marks(&two, at), r#"alignment "center""#);
    }
    // Confluence answers 500 for a text with both.
    assert_eq!(two.indent(true), Ok(()));
    assert_eq!(marks(&two, 0), "indentation 1");
    assert_eq!(two.indent(true), Ok(()));
    assert_eq!(marks(&two, 1), "indentation 2");
    assert_eq!(two.set_align(Align::End), Ok(()));
    assert_eq!(marks(&two, 0), r#"alignment "end""#);
    assert_eq!(two.set_align(Align::Start), Ok(()));
    assert_eq!(marks(&two, 0), "");
    assert_eq!(two.indent(false), Err(Refused::NotAllowed));
    assert_eq!(two.set_small(true), Ok(()));
    assert_eq!(
        (marks(&two, 0), marks(&two, 1)),
        (r#"fontSize "small""#.into(), String::new())
    );
    let Node::Text(first) = &two.nodes[0] else {
        panic!()
    };
    assert!(first.look().small);
    schema::check(&two.document().unwrap());
    // A paragraph in a cell can't have the indent that a heading there has.
    for act in [Act::Enter, back(), Act::Kind(TextKind::Paragraph)] {
        let mut cell = editor("table(tr(td(h2(|a))))");
        assert_eq!(cell.indent(true), Ok(()));
        cell.act(act, Instant::now());
        schema::check(&cell.document().unwrap());
    }
    let mut deep = editor("p(a|)");
    for _ in 0..6 {
        assert_eq!(deep.indent(true), Ok(()));
    }
    assert_eq!(deep.indent(true), Err(Refused::NotAllowed));
    let mut list = editor("ul(li(p(a)) li(p(b|)))");
    assert_eq!(list.indent(true), Ok(()));
    assert_eq!(show(&list), "ul(li(p(a) ul(li(p(b|)))))");
    refused(
        "info(p(a|))",
        |it| it.set_align(Align::End),
        Refused::NotAllowed,
    );
    refused(
        "rule(^|)",
        |it| it.set_align(Align::End),
        Refused::NotAllowed,
    );
}

#[test]
fn widths() {
    let page = page();
    let mut editor = Editor::new(Some(&page));
    let at = |name: &str| {
        let is_it = |node: &Value| node["type"] == name;
        adf::content(&page).iter().position(is_it).unwrap()
    };
    for (name, to, size, attrs, marks) in [
        (
            "layoutSection",
            Width::Wide,
            None,
            json!(null),
            json!([{"type": "breakout", "attrs": {"mode": "wide"}}]),
        ),
        (
            "expand",
            Width::Full,
            Some(1800.),
            json!({"title": "More"}),
            json!([{"type": "breakout", "attrs": {"mode": "full-width", "width": 1800}}]),
        ),
        (
            "codeBlock",
            Width::Text,
            None,
            json!({"language": "rust"}),
            json!(null),
        ),
        (
            "embedCard",
            Width::Text,
            Some(50.),
            json!({"layout": "center", "width": 50,
            "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ"}),
            json!(null),
        ),
        (
            "mediaSingle",
            Width::Text,
            Some(120.),
            json!({"layout": "center", "width": 120, "widthType": "pixel"}),
            json!(null),
        ),
    ] {
        let at = at(name);
        let key = editor.nodes[at].key();
        assert_eq!(editor.set_width(key, to, size), Ok(()), "{name}");
        let node = editor.nodes[at].json();
        assert_eq!((&node["attrs"], &node["marks"]), (&attrs, &marks), "{name}");
    }
    let table = editor.nodes[at("table")].key();
    assert_eq!(editor.set_width(table, Width::Text, Some(300.)), Ok(()));
    let attrs = &editor.nodes[at("table")].json()["attrs"];
    assert_eq!(
        (&attrs["layout"], &attrs["width"]),
        (&json!("default"), &json!(300))
    );
    let rule = editor.nodes[at("rule")].key();
    assert_eq!(
        editor.set_width(rule, Width::Wide, None),
        Err(Refused::NotAllowed)
    );
    assert_eq!(
        editor.set_width(table, Width::Wide, Some(f32::NAN)),
        Err(Refused::NotAllowed)
    );
    // Only of the page itself.
    let mut inside = super::editor("cols(col(expand(p(a))) col(p()))");
    let key = key(&inside, "expand");
    assert_eq!(
        inside.set_width(key, Width::Wide, None),
        Err(Refused::NotAllowed)
    );
}

#[test]
fn moving() {
    let up: Change = |it| {
        let blocks = keys(it, 1..3);
        it.move_block(&blocks, To::Up)
    };
    change("p(a) p(b|) rule() p(d)", up, "p(b|) rule() p(a) p(d)");
    let down: Change = |it| {
        let blocks = keys(it, 1..3);
        it.move_block(&blocks, To::Down)
    };
    change("p(a) p(b|) rule() p(d)", down, "p(a) p(d) p(b|) rule()");
    refused("p(a) p(b) p(|c)", down, Refused::Edge);
    let first_in: Change = |it| {
        let (block, to) = (key(it, "h1"), key(it, "p"));
        it.move_block(&[block], To::After(to))
    };
    change("info(p(a|)) h1(b)", first_in, "info(p(a|) h1(b))");
    // A quote has no headings, and a layout goes nowhere.
    refused("quote(p(a|)) h1(b)", first_in, Refused::NotAllowed);
    let layout_in: Change = |it| {
        let (block, to) = (key(it, "cols"), key(it, "p"));
        it.move_block(&[block], To::Before(to))
    };
    refused(
        "info(p(a|)) cols(col(p(b)) col(p(c)))",
        layout_in,
        Refused::NotAllowed,
    );
    // Into itself.
    refused("cols(col(p(b|)) col(p(c)))", layout_in, Refused::NotAllowed);
    // What is in it has to fit too: no tables in cells, and none in an expand in an expand.
    let expand_in: Change = |it| {
        let (block, to) = (key(it, "expand"), key(it, "p"));
        it.move_block(&[block], To::After(to))
    };
    for inside in [
        "table(tr(td(p(b)) td(p(c))))",
        "p(a) quote(p(b)) table(tr(td(p(c))))",
    ] {
        let expand = format!("expand({inside})");
        for near in ["table(tr(td(p(x|))))", "table(tr(td(p(x|)))) p(z)"] {
            refused(&format!("{near} {expand}"), expand_in, Refused::NotAllowed);
        }
        let other = |it: &mut Editor| {
            let (block, to) = (it.nodes[1].key(), key(it, "p"));
            it.move_block(&[block], To::After(to))
        };
        refused(
            &format!("expand(p(x|)) {expand}"),
            other,
            Refused::NotAllowed,
        );
    }
    change(
        "table(tr(td(p(x|)))) expand(info(p(a)))",
        expand_in,
        "table(tr(td(p(x|) expand(info(p(a))))))",
    );
    // The last one leaves an empty line.
    let out: Change = |it| {
        let (block, to) = (key(it, "p"), key(it, "rule"));
        it.move_block(&[block], To::After(to))
    };
    change("info(p(a|)) rule()", out, "info(p()) rule() p(a|)");
    change(
        "cols(col(p(a|)) col(p(b))) rule()",
        out,
        "cols(col(p()) col(p(b))) rule() p(a|)",
    );
    refused(
        "ul(li(p(a|))) rule()",
        |it| {
            let block = key(it, "li");
            it.move_block(&[block], To::Down)
        },
        Refused::NotAllowed,
    );
    // Next to each other.
    let beside: Change = |it| {
        let (block, to) = (key(it, "p"), key(it, "h1"));
        it.move_block(&[block], To::RightOf(to))
    };
    change("p(a|) h1(b)", beside, "cols(col(h1(b)) col(p(a|)))");
    change(
        "p(a|) cols(col(h1(b)) col(info(p(c))))",
        beside,
        "cols(col(h1(b)) col(p(a|)) col(info(p(c))))",
    );
    let full = "p(a|) cols(col(h1(b)) col(p()) col(p()) col(p()) col(p()))";
    refused(full, beside, Refused::Columns);
}

/// Which blocks a selection is in, and selecting them as a whole.
#[test]
fn selected_blocks() {
    let names = |short: &str| {
        let mut editor = editor(short);
        let blocks = editor.selected_blocks();
        let shown = blocks.iter().map(|key| {
            let path = editor.path(*key).unwrap();
            show_node(editor.node(&path).unwrap(), None)
        });
        let shown = shown.collect::<Vec<_>>().join(" ");
        editor.select_blocks(&blocks);
        (shown, show(&editor))
    };
    let two = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(names("p(a) p(b|c) p(d)"), two("p(bc)", "p(a) p(^bc|) p(d)"));
    // All of a list is one block, also with a part of it selected.
    assert_eq!(
        names("p(a^b) ul(li(p(c|)) li(p(d))) p(e)"),
        two(
            "p(ab) ul(li(p(c)) li(p(d)))",
            "p(^ab) ul(li(p(c)) li(p(d|))) p(e)"
        ),
    );
    // In one column they are the blocks of that column. With two it is the layout.
    assert_eq!(
        names("cols(col(p(a) p(^b) h1(c|)) col(p(d)))"),
        two("p(b) h1(c)", "cols(col(p(a) p(^b) h1(c|)) col(p(d)))"),
    );
    assert_eq!(
        names("p(x) cols(col(p(a) p(^b)) col(p(c|)))").0,
        "cols(col(p(a) p(b)) col(p(c)))",
    );
    assert_eq!(
        names("p(^x) cols(col(p(a|)) col(p(c)))").0,
        "p(x) cols(col(p(a)) col(p(c)))"
    );
    let editor = editor("cols(col(ul(li(p(a|)))) col(p(b)))");
    assert_eq!(editor.block_of(key(&editor, "p")), Some(key(&editor, "ul")));
    assert_eq!(
        editor.block_of(key(&editor, "cols")),
        Some(key(&editor, "cols"))
    );
}

#[test]
fn deleting_blocks() {
    let delete: Change = |it| {
        let blocks = it.selected_blocks();
        it.delete_blocks(&blocks, &[])
    };
    change("p(a) p(^b) rule() p(c|) p(d)", delete, "p(a) p(|d)");
    change("p(a) h1(b|)", delete, "p(a|)");
    change("ul(li(p(^a)) li(p(b|)))", delete, "p(|)");
    change(
        "cols(col(p(a|)) col(p(b)))",
        delete,
        "cols(col(p(|)) col(p(b)))",
    );
}

#[test]
fn line_below() {
    let below: Change = |it| {
        let last = *it.selected_blocks().last().unwrap();
        it.add_line_below(last)
    };
    change("p(a|) p(b)", below, "p(a) p(|) p(b)");
    change("ul(li(p(a|)))", below, "ul(li(p(a))) p(|)");
    change(
        "cols(col(p(a|)) col(p(b)))",
        below,
        "cols(col(p(a) p(|)) col(p(b)))",
    );
    let mut blank = editor("p(a) p(|)");
    let last = blank.selected_blocks()[0];
    assert_eq!(blank.add_line_below(last), Ok(()));
    assert_eq!(show(&blank), "p(a) p(|)");
}

/// What holds the text together goes along.
#[test]
fn copying_whole_blocks() {
    let copied = |short: &str| {
        let editor = editor(short);
        editor.copy_blocks(&editor.selected_blocks())
    };
    for block in [
        "info(p(a|))",
        "quote(p(a|) p(b))",
        "ul(li(p(a|)))",
        "cols(col(p(a)) col(p(b)))",
        "h2(a|)",
    ] {
        let whole = editor(&format!("p(x) {block} p(y)"));
        let nodes = whole.copy_blocks(&keys(&whole, 1..2)).nodes;
        assert_eq!(show_nodes(&nodes, None), block.replace('|', ""));
    }
    let both = copied("p(^a) info(p(b|)) p(c)");
    assert_eq!(show_nodes(&both.nodes, None), "p(a) info(p(b))");
    assert_eq!(both.plain, "a\nb");
    assert!(both.html.contains('a'));
    // An empty line is a block too.
    assert_eq!(show_nodes(&copied("p(a) p(|)").nodes, None), "p()");
}

/// Headings in blocks that can't be edited here have an address as well.
#[test]
fn addresses_of_headings() {
    let heading = |words: &str| {
        json!({"type": "heading", "attrs": {"level": 2},
            "content": [{"type": "text", "text": words}]})
    };
    let synced = json!({"type": "bodiedSyncBlock", "attrs": {"localId": "a", "resourceId": "b"},
        "content": [heading("Inside"), heading("Plan")]});
    let document = doc(json!([
        heading("First"),
        synced,
        heading(" "),
        heading("Plan"),
    ]));
    let editor = Editor::new(Some(&document));
    let anchors = crate::adf::anchors(&crate::adf::read(&document)).into_iter();
    let anchors: Vec<_> = anchors.filter(|it| it.level.is_some()).collect();
    let found = editor.headings();
    assert_eq!(found.len(), 2);
    for heading in &found {
        assert_eq!(anchors[heading.nth].words, heading.words);
    }
    assert_eq!(anchors[found[1].nth].name, "Plan.1");
}

/// Asking whether something works changes nothing, and is no step to undo.
#[test]
fn trying() {
    let mut it = editor("p(a|) h1(b) cols(col(p(c)) col(p(d)))");
    let start = show(&it);
    let all = keys(&it, 0..3);
    let (a, b, layout) = (all[0], all[1], all[2]);
    assert!(it.can_move(&[a], To::Down));
    assert!(!it.can_move(&[a], To::Up), "at the top");
    assert!(!it.can_move(&[a], To::Before(b)), "it is there already");
    assert!(it.can_move(&[a], To::RightOf(b)));
    assert!(
        !it.can_move(&[layout], To::LeftOf(a)),
        "no layout in a layout"
    );
    assert!(it.can_turn(&[a, b], &Turn::Into(Holder::Bullets)));
    assert!(
        !it.can_turn(&[a], &Turn::Text(TextKind::Paragraph)),
        "it is one"
    );
    assert!(!it.can_turn(&[layout], &Turn::Into(Holder::Quote)));
    assert!(it.can_have_layout(&[50., 50.]));
    assert_eq!(
        (show(&it), it.columns_here(), it.layout_here()),
        (start, None, None)
    );
    assert!(!it.can_undo() && !it.can_redo() && !it.undo());
    go_to(&mut it, "c");
    assert_eq!(it.layout_here(), Some(layout));
    assert_eq!(it.columns_here().map(|it| it.len()), Some(2));
    let c = it.selected_blocks();
    assert_eq!(it.move_block(&c, To::Before(a)), Ok(()));
    assert!(it.can_undo() && it.undo() && it.can_redo());
}

/// `//` for a date.
#[test]
fn two_signs() {
    let after = |short: &str| editor(short).typed_after("//").map(|it| (it.0.at, it.1));
    // The notation has `//` for a new line, so it is typed.
    let typed_in = |before: &str| {
        let mut editor = editor(before);
        editor.act(typed("/"), Instant::now());
        editor.act(typed("/"), Instant::now());
        editor.act(typed("to"), Instant::now());
        (
            editor.typed_after("//").map(|it| (it.0.at, it.1)),
            editor.typed_before('/'),
        )
    };
    assert_eq!(typed_in("p(at |)").0, Some((3, "to".into())));
    assert_eq!(typed_in("p(at |)").1, None);
    assert_eq!(typed_in("p(http:|)").0, None);
    assert_eq!(after("p(/to|)"), None);
}

#[test]
fn copying() {
    let copy: Change = |it| {
        let blocks = keys(it, 0..2);
        it.copy_block(&blocks)
    };
    change(
        "p(<1:a|>) info(p(b)) p(c)",
        copy,
        "p(<1:a>) info(p(b)) p(|a) info(p(b)) p(c)",
    );
    // An id is for one block. Confluence gives the second macro another `macroId` by itself.
    let toc = json!({"type": "extension", "attrs": {"extensionType": "a", "extensionKey": "toc",
        "localId": "x", "parameters": {"macroMetadata": {"macroId": {"value": "m"}}}}});
    let mut editor = Editor::new(Some(&doc(json!([toc]))));
    let block = keys(&editor, 0..1);
    assert_eq!(editor.copy_block(&block), Ok(()));
    let after = editor.document().unwrap();
    let mut second = toc.clone();
    second["attrs"].as_object_mut().unwrap().remove("localId");
    assert_eq!(after["content"], json!([toc, second]));
    // Also one in a line.
    let line = |macro_: &Value| {
        let mut inline = macro_.clone();
        inline["type"] = "inlineExtension".into();
        json!({"type": "paragraph", "content": [{"type": "text", "text": "a"}, inline]})
    };
    let mut editor = Editor::new(Some(&doc(json!([line(&toc)]))));
    let block = keys(&editor, 0..1);
    assert_eq!(editor.copy_block(&block), Ok(()));
    let after = editor.document().unwrap();
    assert_eq!(after["content"], json!([line(&toc), line(&second)]));
}

#[test]
fn turning() {
    fn turn(before: &str, to: Turn, after: &str) {
        let mut editor = editor(before);
        let all = keys(&editor, 0..editor.nodes.len());
        let start = show_nodes(&editor.nodes, None);
        let result = editor.turn_into(&all, to);
        assert_eq!(result, Ok(()), "from {before}");
        assert_eq!(show(&editor), after, "from {before}");
        schema::check(&editor.as_document(&editor.nodes));
        if after != before {
            assert!(editor.undo());
        }
        assert_eq!(show_nodes(&editor.nodes, None), start);
        assert!(!editor.undo());
    }
    let bullets = || Turn::Into(Holder::Bullets);
    let info = || Turn::Into(Holder::Panel(PanelKind::Info));
    let code = || Turn::Text(TextKind::Code { language: None });
    let h2 = || Turn::Text(TextKind::Heading(2));
    let many = "p(a|) h1(b) info(p(c)) quote(p(d)) code(e)";
    turn(
        many,
        bullets(),
        "ul(li(p(a|)) li(p(b)) li(p(c)) li(p(d)) li(code(e)))",
    );
    turn(many, h2(), "h2(a|) h2(b) h2(c) h2(d) h2(e)");
    turn(many, info(), "info(p(a|) h1(b) p(c) p(d) code(e))");
    turn("ul(li(p(a|) ul(li(p(b)))))", h2(), "h2(a|) h2(b)");
    turn(
        "ul(li(p(a|)) li(p(b)))",
        bullets(),
        "ul(li(p(a|)) li(p(b)))",
    );
    turn(
        "ul(li(p(a|)) li(p(b)))",
        Turn::Into(Holder::Tasks),
        "tasks(todo(a|) todo(b))",
    );
    turn(
        "tasks(todo(a|) done(b))",
        Turn::Text(TextKind::Paragraph),
        "p(a|) p(b)",
    );
    turn(
        "p(a|) p(b)",
        code(),
        "code(a|//b)".replace("//", "\n").as_str(),
    );
    turn("error(p(a|))", info(), "info(p(a|))");
    turn("expand(p(a|))", info(), "info(p(More) p(a|))");
    turn(
        "p(a|) table(tr(td(p(b)))) p(c)",
        h2(),
        "h2(a|) table(tr(td(p(b)))) h2(c)",
    );
    let no = |before: &str, to: Turn, why: Refused| {
        let mut editor = editor(before);
        let all = keys(&editor, 0..editor.nodes.len());
        assert_eq!(editor.turn_into(&all, to), Err(why), "from {before}");
        assert_eq!(show(&editor), show(&super::editor(before)));
    };
    no("rule(|)", h2(), Refused::NotAllowed);
    no("p(a|) table(tr(td(p(b))))", info(), Refused::NotAllowed);
    no("cols(col(p(a|)) col(p(b)))", info(), Refused::NotAllowed);
    // Two blocks of code stay two in another language, also next to text.
    let two = json!([
        {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [{"type": "text", "text": "a"}]},
        {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [{"type": "text", "text": "b"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "c"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "d"}]},
        {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [{"type": "text", "text": "e"}]},
    ]);
    let mut two = Editor::new(Some(&doc(two)));
    let all = keys(&two, 0..5);
    assert_eq!(two.turn_into(&all, code()), Ok(()));
    let shown = show_nodes(&two.nodes, None);
    assert_eq!(shown, "code(a) code(b) code(c\nd) code(e)");
    // The act does the same.
    let mut two = editor("code(^a) code(b) p(c) p(d) code(e|)");
    let kind = TextKind::Code { language: None };
    two.act(Act::Kind(kind), Instant::now());
    assert_eq!(
        show_nodes(&two.nodes, None),
        "code(a) code(b) code(c\nd) code(e)"
    );
    // In an item there are no headings, and what is around it isn't what was chosen.
    let mut item = editor("ul(li(p(a|)))");
    let text = key(&item, "p");
    assert_eq!(item.turn_into(&[text], h2()), Err(Refused::NotAllowed));
    assert_eq!(item.turn_into(&[text], info()), Err(Refused::NotAllowed));
}

#[test]
fn merging_and_splitting() {
    let merge: Change = Editor::merge_cells;
    let split: Change = Editor::split_cell;
    change(
        "table(tr(td(p(^a)) td(p(b)) td(p(c))) tr(td(p()) td(p(e|)) td(p(f))))",
        merge,
        "table(tr(td2x2(p(^a) p(b) p(e|)) td(p(c))) tr(td(p(f))))",
    );
    // From the bottom right to the top left, and the caret was in an empty cell.
    change(
        "table(tr(td(p(|)) td(p(b))) tr(td(p(c)) td(p(^))) tr(td(p(x)) td(p(y))))",
        merge,
        "table(tr(td2x1(p(|b) p(c))) tr(td(p(x)) td(p(y))))",
    );
    refused("table(tr(td(p(^a|)) td(p(b))))", merge, Refused::Nothing);
    refused("p(a|)", merge, Refused::Nothing);
    // A row that has no cell of its own any more goes.
    change(
        "table(tr(td(p(^a)) td1x2(p(b|))) tr(td(p(c))) tr(td(p(d)) td(p(e))))",
        merge,
        "table(tr(td2x1(p(^a) p(b|) p(c))) tr(td(p(d)) td(p(e))))",
    );
    refused(
        "table(tr(td(p(^a)) td1x2(p(b)) td(p(c|))) tr(td(p(d)) td(p(e))))",
        merge,
        Refused::MergedCells,
    );
    change(
        "table(tr(td(p(a)) td2x2(p(b|) p(c))) tr(td(p(d))))",
        split,
        "table(tr(td(p(a)) td(p(b|) p(c)) td(p())) tr(td(p(d)) td(p()) td(p())))",
    );
    refused("table(tr(td(p(a|)) td(p(b))))", split, Refused::Nothing);
}

/// The first row says how wide the columns are. So a new one or a merged one has to say it too.
#[test]
fn widths_of_columns() {
    let first = |editor: &Editor| {
        let row = &editor.document().unwrap()["content"][0]["content"][0]["content"];
        let cells = row.as_array().unwrap().iter();
        cells
            .map(|cell| cell["attrs"]["colwidth"].to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let start = "table(tr(td(p(a|)) td(p(b))) tr(td(p(c)) td(p(d))))";
    let sized = |start: &str| {
        let mut editor = editor(start);
        let table = key(&editor, "table");
        assert_eq!(editor.set_widths(table, &[100., 50.5]), Ok(()));
        assert_eq!(first(&editor), "[100] [50.5]");
        editor
    };
    for (act, after) in [
        (TableAct::RowAbove, "[100] [50.5]"),
        (TableAct::ColumnRight, "[100] [0] [50.5]"),
        (TableAct::DeleteRow, "[100] [50.5]"),
        (TableAct::DeleteColumn, "[50.5]"),
    ] {
        let mut editor = sized(start);
        editor.act(Act::Table(act), Instant::now());
        assert_eq!(first(&editor), after, "{act:?}");
    }
    let mut editor = sized(&start.replace("a|", "^a").replace("(b)", "(b|)"));
    assert_eq!(editor.merge_cells(), Ok(()));
    assert_eq!(first(&editor), "[100,50.5]");
    assert_eq!(editor.split_cell(), Ok(()));
    assert_eq!(first(&editor), "[100] [50.5]");
    let table = key(&editor, "table");
    assert_eq!(editor.set_widths(table, &[1.]), Err(Refused::Nothing));
    assert_eq!(editor.set_widths(table, &[0., 0.]), Ok(()));
    assert_eq!(first(&editor), "null null");
    assert_eq!(editor.set_cell_colour(Some("#deebff")), Ok(()));
    schema::check(&editor.document().unwrap());
    let text = editor.document().unwrap().to_string();
    assert_eq!(text.matches("#deebff").count(), 1);
    let mut two = super::editor("table(tr(td(p(^a)) td(p(b|)) td(p(c))))");
    assert_eq!(two.set_cell_colour(Some("#deebff")), Ok(()));
    let text = two.document().unwrap().to_string();
    assert_eq!(text.matches("#deebff").count(), 2);
}

#[test]
fn sorting() {
    fn sorted(cells: &[&str], descending: bool) -> String {
        let rows = cells.iter().enumerate();
        let rows = rows.map(|(at, cell)| format!("tr(td(p({cell})) td(p({at})))"));
        let rows = rows.collect::<Vec<_>>().join(" ");
        let mut editor = editor(&format!("table(tr(th(p(Z|)) th(p(H))) {rows})"));
        assert_eq!(editor.sort_rows(descending), Ok(()));
        let shown = plain(&editor);
        assert!(shown.starts_with("Z\tH\n"));
        let rows = shown.lines().skip(1);
        rows.map(|row| row.split('\t').next().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn plain(editor: &Editor) -> String {
        super::paste::plain(&editor.nodes)
    }
    assert_eq!(
        sorted(&["10", "", "9", "b", "A", "-1"], false),
        "-1 9 10 A b "
    );
    assert_eq!(
        sorted(&["10", "", "9", "b", "A", "-1"], true),
        "b A 10 9 -1 "
    );
    assert_eq!(
        sorted(&["€1,234.50", "€1.234,00", "1,5", "1,500", "40%"], false),
        "1,5 40% €1.234,00 €1,234.50 1,500"
    );
    // One sign with three digits behind it is one of thousands, unless nothing comes before it.
    assert_eq!(
        sorted(
            &["1.500", "€1.499", "900", "0,125", "0.5", "-0,250", "1,501"],
            false
        ),
        "-0,250 0,125 0.5 900 €1.499 1.500 1,501"
    );
    assert_eq!(
        sorted(
            &["1234,567", "1.234,567", "1.234.567", "1235", ",500"],
            false
        ),
        ",500 1234,567 1.234,567 1235 1.234.567"
    );
    // The same words stay in their order.
    let mut one = editor("table(tr(td(p(a|)) td(p(2))) tr(td(p(a)) td(p(1))))");
    assert_eq!(one.sort_rows(true), Ok(()));
    assert_eq!(plain(&one), "a\t2\na\t1");
}

#[test]
fn sort_with_merged_cells() {
    let sort: Change = |it| it.sort_rows(false);
    refused(
        "table(tr(td(p(b|)) td1x2(p(x))) tr(td(p(a))))",
        sort,
        Refused::MergedCells,
    );
    refused("p(a|)", sort, Refused::Nothing);
}

#[test]
fn finding() {
    let page = editor("p(One one <b:o>ne) macro(ul(li(p(gone)))) cols(col(code(ONE)) col(p(a)))");
    let find = |words: &str, case, whole| {
        let words = words.into();
        page.find(&Find { words, case, whole })
    };
    assert_eq!(find("one", false, false).len(), 5);
    assert_eq!(find("one", true, false).len(), 3);
    assert_eq!(find("one", false, true).len(), 4);
    assert!(find("", false, false).is_empty() && find("\u{fffc}", false, false).is_empty());
    let hits = |text: &str, words: &str| {
        let editor = Editor::plain(text);
        let words = words.into();
        let find = Find {
            words,
            ..Find::default()
        };
        let hits = editor.find(&find).into_iter();
        hits.map(|hit| text[hit.range].to_string())
            .collect::<Vec<_>>()
    };
    // Letters that get longer or shorter in lower case, and one that is written as two.
    assert_eq!(hits("İx ÉÉ é", "x é"), ["x É"]);
    assert_eq!(hits("İİ ÉA é", "éa"), ["ÉA"]);
    assert_eq!(hits("e\u{301} e", "e"), ["e"]);
    assert_eq!(hits("aaaa", "aa"), ["aa", "aa"]);
}

#[test]
fn replacing() {
    let find = Find {
        words: "one".into(),
        ..Find::default()
    };
    let mut page = editor("p(<b:one> a<1:one> on<2:e> z|)");
    let hits = page.find(&find);
    assert_eq!(page.replace(&hits[2], &find, "four"), Ok(()));
    assert_eq!(show(&page), "p(<b:one> a<1:one> <2:four>| z)");
    // The place has other words now.
    assert_eq!(page.replace(&hits[2], &find, "x"), Err(Refused::Nothing));
    page.undo();
    assert_eq!(page.replace_all(&find, "it's"), 3);
    assert_eq!(show(&page), "p(<b:it's> a<1:it's> <2:it's> z|)");
    assert!(page.undo() && !page.undo());
    assert_eq!(page.replace_all(&find, ""), 3);
    assert_eq!(page.take_lost(), Some(Lost(vec!["1".into(), "2".into()])));
    assert_eq!(page.replace_all(&find, ""), 0);
}

#[test]
fn replace_all() {
    let line = |at| json!({"type": "paragraph", "content": [{"type": "text", "text": format!("the word {at}")}]});
    let many: Vec<Value> = (0..1000).map(line).collect();
    let one = json!([{"type": "paragraph", "content": [
        {"type": "text", "text": "a word ".repeat(1000)}]}]);
    for document in [doc(many.into()), doc(one)] {
        let mut editor = Editor::new(Some(&document));
        let find = Find {
            words: "WORD".into(),
            ..Find::default()
        };
        let start = Instant::now();
        assert_eq!(editor.replace_all(&find, "letter"), 1000);
        let took = start.elapsed();
        assert!(
            cfg!(debug_assertions) || took < Duration::from_millis(100),
            "{took:?}"
        );
        assert!(editor.find(&find).is_empty());
        assert!(editor.undo() && !editor.undo());
        assert_eq!(editor.document(), Some(document));
    }
}

#[test]
fn headings() {
    let page = editor("h1(One) p(x) cols(col(h2(Two)) col(p())) table(tr(td(h3(Three)))) h2()");
    let headings = page.headings().into_iter();
    let headings: Vec<_> = headings.map(|it| (it.level, it.words)).collect();
    let expected = [(1, "One"), (2, "Two"), (3, "Three")];
    assert_eq!(
        headings,
        expected.map(|(level, words)| (level, words.to_string()))
    );
}

#[test]
fn never_deeper_than_can_be_read() {
    let mut editor = editor("p(a|)");
    for _ in 0..40 {
        let all = keys(&editor, 0..1);
        // Each turns the list into an item of nothing deeper, or is refused.
        let _ = editor.turn_into(&all, Turn::Into(Holder::Bullets));
        let _ = editor.set_layout(&[50., 50.]);
        let _ = editor.wrap_in_macro(json!({"extensionType": "a", "extensionKey": "b"}));
    }
    let document = editor.document().unwrap();
    let again = Editor::new(Some(&document));
    assert_eq!(
        show_nodes(&again.nodes, None),
        show_nodes(&editor.nodes, None)
    );
    // Lists that can still be read, but not in a layout.
    let mut deep = json!({"type": "paragraph", "content": [{"type": "text", "text": "a"}]});
    for _ in 0..11 {
        deep = json!({"type": "bulletList", "content": [{"type": "listItem", "content": [deep]}]});
    }
    let mut editor = Editor::new(Some(&doc(json!([deep]))));
    assert_eq!(editor.set_layout(&[50., 50.]), Err(Refused::TooDeep));
}
