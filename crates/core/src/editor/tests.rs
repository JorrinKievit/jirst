//! Documents are written short here: `p(one <b:two>) ul(li(p(three|)))`. `|` is the caret, and
//! `^` where the selection started.

use std::time::Duration;

use super::*;
use crate::adf::same;

mod links;
mod pages;
mod random;
mod schema;
mod tables;
mod take;

/// Reads the short form.
struct Short<'a> {
    rest: &'a str,
    anchor: Option<Spot>,
    head: Option<Spot>,
}

impl Short<'_> {
    fn nodes(&mut self) -> Vec<Node> {
        let mut nodes = Vec::new();
        loop {
            self.rest = self.rest.trim_start();
            let Some((name, rest)) = self.rest.split_once('(') else {
                return nodes;
            };
            if name.contains(')') {
                return nodes;
            }
            self.rest = rest;
            nodes.push(self.node(name));
            self.rest = self.rest.strip_prefix(')').expect("a closing bracket");
        }
    }

    fn node(&mut self, name: &str) -> Node {
        let number = |start: &str| name.strip_prefix(start)?.parse().ok();
        let text = match name {
            "p" => Some(TextKind::Paragraph),
            "code" => Some(TextKind::Code { language: None }),
            "todo" => Some(TextKind::Task { done: false }),
            "done" => Some(TextKind::Task { done: true }),
            "decision" => Some(TextKind::Decision),
            _ => number("h").map(|level: u64| TextKind::Heading(level as u8)),
        };
        if let Some(kind) = text {
            return self.text(kind);
        }
        if let "rule" | "extension" | "syncBlock" = name {
            let raw = match name {
                "rule" => json!({"type": "rule"}),
                "extension" => json!({"type": "extension", "attrs": {
                    "extensionKey": "toc", "extensionType": "com.example"}}),
                _ => json!({"type": "syncBlock", "attrs": {"resourceId": "r", "localId": "l"}}),
            };
            let node = Node::whole(raw);
            // Selected as one, or the caret before it.
            if let Some(rest) = self.rest.strip_prefix("^|") {
                self.rest = rest;
                self.anchor = Some(Spot {
                    text: node.key(),
                    at: 0,
                });
                self.head = Some(Spot {
                    text: node.key(),
                    at: 1,
                });
            } else {
                self.mark(node.key(), 0);
            }
            return node;
        }
        let cell = |sizes: &str, header| {
            let (columns, rows) = sizes.split_once('x').unwrap_or(("1", "1"));
            Holder::Cell {
                header,
                columns: columns.parse().unwrap(),
                rows: rows.parse().unwrap(),
            }
        };
        let kind = match name {
            "ul" => Holder::Bullets,
            "ol" => Holder::Numbers { first: 1 },
            "li" => Holder::Item,
            "tasks" => Holder::Tasks,
            "decisions" => Holder::Decisions,
            "quote" => Holder::Quote,
            "info" => Holder::Panel(PanelKind::Info),
            "error" => Holder::Panel(PanelKind::Error),
            "expand" => Holder::Expand {
                title: "More".into(),
            },
            "table" => Holder::Table,
            "tr" => Holder::Row,
            "cols" => Holder::Layout,
            "col" => Holder::Column { width: 50. },
            "macro" => {
                let children = self.nodes();
                let attrs = json!({"extensionType": "com.example", "extensionKey": "excerpt",
                    "parameters": {"macroParams": {"name": {"value": "x"}}}});
                return Node::Holder(HolderNode::of_macro(attrs, children).into());
            }
            _ if name.starts_with("th") => cell(&name[2..], true),
            _ if name.starts_with("td") => cell(&name[2..], false),
            _ => match number("ol") {
                Some(first) => Holder::Numbers { first },
                None => panic!("unknown block {name}"),
            },
        };
        let children = self.nodes();
        Node::holder(kind, children)
    }

    fn mark(&mut self, key: u64, at: usize) {
        for (sign, spot) in [('^', &mut self.anchor), ('|', &mut self.head)] {
            if let Some(rest) = self.rest.strip_prefix(sign) {
                self.rest = rest;
                *spot = Some(Spot { text: key, at });
            }
        }
    }

    fn text(&mut self, kind: TextKind) -> Node {
        let Node::Text(node) = Node::text(kind, Line::default()) else {
            unreachable!()
        };
        let mut line = Line::default();
        let mut marks: Vec<Value> = Vec::new();
        loop {
            self.mark(node.key, line.text.len());
            let c = self.rest.chars().next().expect("a closing bracket");
            if c == ')' {
                break;
            }
            self.rest = &self.rest[c.len_utf8()..];
            match c {
                '<' | '>' if node.is_code() => line.push(Line::plain(c)),
                '<' if self.rest.starts_with("@") => {
                    let (name, rest) = self.rest.split_once('>').unwrap();
                    self.rest = rest;
                    let raw =
                        json!({"type": "mention", "attrs": {"id": "70121:abc", "text": name}});
                    line.push(Line::atom(raw));
                }
                '<' => {
                    let (name, rest) = self.rest.split_once(':').unwrap();
                    self.rest = rest;
                    let mark = match name {
                        "1" | "2" => {
                            marks.push(json!({"type": "annotation", "attrs": {
                                "id": name, "annotationType": "inlineComment"}}));
                            continue;
                        }
                        "b" => Mark::Bold,
                        "i" => Mark::Italic,
                        "s" => Mark::Strike,
                        "c" => Mark::Code,
                        "u" => Mark::Underline,
                        "a" => {
                            marks.push(act::link_mark("https://example.com"));
                            continue;
                        }
                        _ => panic!("unknown mark {name}"),
                    };
                    marks = act::with_mark(&marks, &mark, true);
                }
                '>' => {
                    marks.pop();
                }
                '/' if !node.is_code() && self.rest.starts_with('/') => {
                    self.rest = &self.rest[1..];
                    line.push(Line::plain("\n"));
                }
                c => line.push(Line::marked(&c.to_string(), &marks.clone().into())),
            }
        }
        let mut node = node;
        tree::change(&mut node).line = line;
        Node::Text(node)
    }
}

fn editor(short: &str) -> Editor {
    let mut reader = Short {
        rest: short,
        anchor: None,
        head: None,
    };
    // So an expand in a cell is one that can be there.
    let nodes = tree::fit(reader.nodes(), Place::Document, &mut Vec::new());
    assert_eq!(reader.rest, "", "{short}");
    let mut editor = Editor::new(None);
    editor.nodes = nodes.clone();
    editor.start = nodes;
    let head = reader.head.unwrap_or(editor.selection.head);
    editor.select(Selection {
        anchor: reader.anchor.unwrap_or(head),
        head,
    });
    editor
}

fn show(editor: &Editor) -> String {
    show_nodes(&editor.nodes, Some(editor.selection))
}

fn show_nodes(nodes: &[Node], selection: Option<Selection>) -> String {
    let nodes = nodes.iter().map(|node| show_node(node, selection));
    nodes.collect::<Vec<_>>().join(" ")
}

fn show_node(node: &Node, selection: Option<Selection>) -> String {
    let caret = |key: u64, at: usize| {
        let mut out = String::new();
        if let Some(Selection { anchor, head }) = selection {
            let spot = Spot { text: key, at };
            if anchor == spot && anchor != head {
                out.push('^');
            }
            if head == spot {
                out.push('|');
            }
        }
        out
    };
    match node {
        Node::Text(it) => {
            let name = match &it.kind {
                TextKind::Paragraph => "p".into(),
                TextKind::Heading(level) => format!("h{level}"),
                TextKind::Code { .. } => "code".into(),
                TextKind::Task { done: false } => "todo".into(),
                TextKind::Task { done: true } => "done".into(),
                TextKind::Decision => "decision".into(),
            };
            let mut out = String::new();
            let mut last = Marks::default();
            let names = |marks: &Marks| {
                [
                    (marks.link.is_some(), "<a:"),
                    (marks.bold, "<b:"),
                    (marks.italic, "<i:"),
                    (marks.strike, "<s:"),
                    (marks.underline, "<u:"),
                    (marks.code, "<c:"),
                    (marks.comments.iter().any(|id| id == "1"), "<1:"),
                    (marks.comments.iter().any(|id| id == "2"), "<2:"),
                ]
                .into_iter()
                .filter_map(|(on, name)| on.then_some(name))
                .collect::<Vec<_>>()
            };
            for (at, c) in it.line.text.char_indices() {
                let marks = adf::marks_of(&it.line.marks_of_letter(at));
                if marks != last {
                    out.push_str(&">".repeat(names(&last).len()));
                }
                out.push_str(&caret(it.key, at));
                if marks != last {
                    out.push_str(&names(&marks).concat());
                    last = marks;
                }
                match (c, it.line.atom_at(at).map(|atom| &atom.inline)) {
                    (_, Some(Inline::Mention { name, .. })) => out.push_str(&format!("<{name}>")),
                    (_, Some(Inline::Emoji(text))) => out.push_str(text),
                    (_, Some(_)) => out.push('?'),
                    ('\n', _) if !it.is_code() => out.push_str("//"),
                    (c, _) => out.push(c),
                }
            }
            out.push_str(&">".repeat(names(&last).len()));
            out.push_str(&caret(it.key, it.line.text.len()));
            format!("{name}({out})")
        }
        Node::Holder(it) => {
            let cell = |name: &str, columns: u16, rows: u16| match (columns, rows) {
                (1, 1) => name.into(),
                _ => format!("{name}{columns}x{rows}"),
            };
            let name = match &it.kind {
                Holder::Bullets => "ul".into(),
                Holder::Numbers { first: 1 } => "ol".into(),
                Holder::Numbers { first } => format!("ol{first}"),
                Holder::Item => "li".into(),
                Holder::Tasks => "tasks".into(),
                Holder::Decisions => "decisions".into(),
                Holder::Quote => "quote".into(),
                Holder::Panel(PanelKind::Info) => "info".into(),
                Holder::Panel(_) => "error".into(),
                Holder::Expand { .. } => "expand".into(),
                Holder::Table => "table".into(),
                Holder::Row => "tr".into(),
                Holder::Cell {
                    header,
                    columns,
                    rows,
                } => cell(if *header { "th" } else { "td" }, *columns, *rows),
                Holder::Layout => "cols".into(),
                Holder::Column { .. } => "col".into(),
                Holder::Macro(_) => "macro".into(),
            };
            format!("{name}({})", show_nodes(&it.children, selection))
        }
        Node::Whole(it) => {
            format!("{}({}{})", it.name, caret(it.key, 0), caret(it.key, 1))
        }
    }
}

/// Does acts on a document, and checks the result, that Jira takes it, and that undo and redo work.
#[track_caller]
fn check(before: &str, acts: impl IntoIterator<Item = Act>, after: &str) {
    let mut editor = editor(before);
    let start = show(&editor);
    let mut now = Instant::now();
    for act in acts {
        now += Duration::from_secs(1);
        editor.act(act, now);
    }
    assert_eq!(show(&editor), after, "from {before}");
    schema::check(&editor.as_document(&editor.nodes));
    let end = show_nodes(&editor.nodes, None);
    while editor.undo() {}
    assert_eq!(
        show_nodes(&editor.nodes, None),
        start.replace(['|', '^'], "")
    );
    while editor.redo() {}
    assert_eq!(show_nodes(&editor.nodes, None), end);
}

fn typed(text: &str) -> Act {
    Act::Type(text.into())
}

/// Types letter by letter.
fn letters(text: &str) -> Vec<Act> {
    text.chars().map(|c| typed(&c.to_string())).collect()
}

fn doc(content: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn everything() -> Value {
    serde_json::from_str(include_str!("../adf/everything.json")).unwrap()
}

/// Puts the caret after some words.
fn go_to(editor: &mut Editor, words: &str) {
    fn find(nodes: &[Node], words: &str) -> Option<Spot> {
        nodes.iter().find_map(|node| match node {
            Node::Text(it) => it.line.text.find(words).map(|at| Spot {
                text: it.key,
                at: at + words.len(),
            }),
            node => find(node.children(), words),
        })
    }
    let spot = find(&editor.nodes, words).expect("these words");
    editor.select(Selection {
        anchor: spot,
        head: spot,
    });
}

#[test]
fn comes_out_as_it_went_in() {
    let mut documents = vec![everything()];
    let mut random = random::Random::new(1);
    documents.extend((0..500).map(|_| random::document(&mut random, true)));
    for document in documents {
        let editor = Editor::new(Some(&document));
        let out = editor.document().unwrap_or_else(|| doc(json!([])));
        if editor.document().is_some() {
            assert_eq!(out, document);
        } else {
            let blank = |node: &Value| node["type"] == "paragraph" && adf::content(node).is_empty();
            assert!(adf::content(&document).iter().all(blank));
        }
        assert!(!editor.changed());
    }
    for empty in [
        None,
        Some(Value::Null),
        Some(doc(json!([]))),
        Some(json!("text")),
    ] {
        let editor = Editor::new(empty.as_ref());
        assert_eq!(editor.document(), None);
        assert_eq!(show(&editor), "p(|)");
        assert!(!editor.changed());
    }
}

#[test]
fn damaged_stays_as_it_was() {
    let damaged = doc(json!([
        {"type": "paragraph", "content": 5},
        {"type": "heading", "attrs": {"level": 9}, "content": [{"type": "text", "text": "deep"}]},
        {"type": "orderedList", "attrs": {"order": -4}, "content": [{"type": "text", "text": "x"}]},
        {"type": "taskItem", "attrs": {"localId": "a", "state": "TODO"}},
        {"type": "table", "content": [{"type": "tableRow", "content": [
            {"type": "tableCell", "attrs": {"colspan": 1e9}, "content": [{"type": "paragraph"}]}]}]},
        {"type": "table", "content": [{"type": "tableRow", "content": [
            {"type": "tableCell", "attrs": {"rowspan": 1e9}, "content": [{"type": "paragraph"}]}]}]},
        {"type": "panel"},
        {"type": "text", "text": "loose"},
        null,
        {"type": "paragraph", "content": [{"type": "text", "text": 5}, {"type": "text", "text": "a\u{fffc}b"}]},
    ]));
    let mut editor = Editor::new(Some(&damaged));
    assert_eq!(editor.document().as_ref(), Some(&damaged));
    editor.act(Act::Leave { below: false }, Instant::now());
    editor.act(typed("x"), Instant::now());
    let changed = editor.document().unwrap();
    assert_eq!(adf::content(&changed)[1..], *adf::content(&damaged));
}

#[test]
fn the_rest_stays() {
    let document = everything();
    let mut editor = Editor::new(Some(&document));
    go_to(&mut editor, "quote");
    editor.act(typed("s"), Instant::now());
    assert!(editor.changed());
    let after = editor.document().unwrap();
    let (before, after) = (adf::content(&document), adf::content(&after));
    assert_eq!(before.len(), after.len());
    for (before, after) in before.iter().zip(after) {
        if before["type"] == "blockquote" {
            assert_eq!(after["content"][0]["content"][0]["text"], "quotes");
        } else {
            assert_eq!(before.to_string(), after.to_string());
        }
    }
    // In a cell, and what we don't know on a changed block stays too.
    let document = doc(
        json!([{"type": "table", "attrs": {"layout": "wide", "odd": 1}, "content": [
            {"type": "tableRow", "content": [{
                "type": "tableCell",
                "attrs": {"background": "#fff", "colwidth": [120]},
                "content": [{
                    "type": "paragraph",
                    "attrs": {"localId": "a", "odd": true},
                    "marks": [{"type": "alignment", "attrs": {"align": "center"}}],
                    "content": [
                        {"type": "text", "text": "one", "marks": [{"type": "sparkle", "attrs": {"x": 1}}]},
                        {"type": "hologram", "attrs": {"y": 2}},
                        {"type": "text", "text": " two"},
                    ],
                }],
            }]},
        ]}]),
    );
    let mut editor = Editor::new(Some(&document));
    go_to(&mut editor, " two");
    editor.act(typed("s"), Instant::now());
    let mut expected = document;
    expected["content"][0]["content"][0]["content"][0]["content"][0]["content"][2]["text"] =
        " twos".into();
    assert_eq!(editor.document(), Some(expected));
    editor.act(Act::Back(By::Letter), Instant::now());
    assert!(!editor.changed());
}

/// Tabs look like text you can change. Only Backspace and Delete take them away.
#[test]
fn typing_keeps_whole_text() {
    let text = json!({"type": "paragraph", "content": [{"type": "text", "text": "a"}]});
    let tabs = json!({"type": "multiBodiedExtension", "attrs": {"extensionKey": "tabs"}, "content": [
        {"type": "extensionFrame", "content": [text]}]});
    let rule = json!({"type": "rule"});
    for (block, stays) in [(tabs, true), (rule, false)] {
        let document = doc(json!([block]));
        let mut editor = Editor::new(Some(&document));
        let key = editor.nodes()[0].key();
        let [anchor, head] = [0, 1].map(|at| Spot { text: key, at });
        editor.select(Selection { anchor, head });
        let compose = Act::Compose {
            text: "x".into(),
            replaces: None,
        };
        for act in [typed("x"), compose, Act::LineBreak] {
            editor.act(act, Instant::now());
        }
        assert_eq!(!editor.changed(), stays);
        if stays {
            let rule = Act::InsertBlock(NewBlock::Rule);
            for act in [Act::Enter, Act::PastePlain("p".into()), rule] {
                editor.select(Selection { anchor, head });
                editor.act(act, Instant::now());
                let now = editor.document().unwrap();
                assert_eq!(now["content"][0], document["content"][0]);
            }
            editor.select(Selection { anchor, head });
        }
        editor.act(Act::Back(By::Letter), Instant::now());
        let left = editor.document().unwrap_or_default().to_string();
        assert!(!left.contains("multiBodiedExtension"));
    }
}

#[test]
fn unknown_is_whole() {
    for kind in ["extension", "syncBlock", "bodiedSyncBlock", "hologram"] {
        let raw = json!({"type": kind, "attrs": {"deep": [1, {"x": null}]}, "marks": [], "odd": 1});
        let line =
            |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
        let document = doc(json!([line("before"), raw, line("after")]));
        let mut editor = Editor::new(Some(&document));
        let Node::Whole(whole) = &editor.nodes()[1] else {
            panic!("{kind} should be whole");
        };
        assert_eq!((&*whole.name, &whole.raw), (kind, &raw));
        let key = whole.key;
        let now = Instant::now();
        // Typing before and after it.
        for (at, text) in [(0, "x"), (1, "y")] {
            let spot = Spot { text: key, at };
            editor.select(Selection {
                anchor: spot,
                head: spot,
            });
            editor.act(typed(text), now);
        }
        let expected = doc(json!([
            line("before"),
            line("x"),
            raw,
            line("y"),
            line("after")
        ]));
        assert_eq!(editor.document(), Some(expected));
        while editor.undo() {}
        // Moving it to the end.
        let whole = |at| Spot { text: key, at };
        editor.select(Selection {
            anchor: whole(0),
            head: whole(1),
        });
        let copied = editor.copy();
        editor.act(Act::Back(By::Letter), now);
        go_to(&mut editor, "after");
        editor.act(Act::Paste(copied.nodes), now);
        let moved = editor.document().unwrap();
        let kinds: Vec<_> = adf::content(&moved).iter().map(adf::kind).collect();
        assert_eq!(kinds, ["paragraph", "paragraph", "paragraph", kind]);
        assert_eq!(moved["content"][3], raw);
        // Removing it.
        while editor.undo() {}
        editor.act(Act::Remove(key), now);
        assert_eq!(
            editor.document(),
            Some(doc(json!([line("before"), line("after")])))
        );
    }
    // The first press selects it, the second one removes it.
    let back = || Act::Back(By::Letter);
    check("p(a) rule() p(|b)", [back()], "p(a) rule(^|) p(b)");
    check("p(a) rule() p(|b)", [back(), back()], "p(a) p(|) p(b)");
    check(
        "p(a|) rule() p(b)",
        [Act::Forward(By::Letter)],
        "p(a) rule(^|) p(b)",
    );
    check("p(a) rule(^|) p(b)", [typed("x")], "p(a) p(x|) p(b)");
    check("rule(|)", [Act::Enter], "p(|) rule()");
}

#[test]
fn markdown_while_typing() {
    // What is typed, and what is there right after the last letter.
    for (text, after) in [
        ("**x**", "p(<b:x>|)"),
        ("__x__", "p(<b:x>|)"),
        ("*x*", "p(<i:x>|)"),
        ("_x y_", "p(<i:x y>|)"),
        ("~~x~~", "p(<s:x>|)"),
        ("`x*y*`", "p(<c:x*y*>|)"),
        ("say (**x**", "p(say (<b:x>|)"),
        ("# ", "h1(|)"),
        ("## ", "h2(|)"),
        ("### ", "h3(|)"),
        ("#### ", "h4(|)"),
        ("##### ", "h5(|)"),
        ("###### ", "h6(|)"),
        ("* ", "ul(li(p(|)))"),
        ("- ", "ul(li(p(|)))"),
        ("1. ", "ol(li(p(|)))"),
        ("2) ", "ol2(li(p(|)))"),
        ("[] ", "tasks(todo(|))"),
        ("[ ] ", "tasks(todo(|))"),
        ("[x] ", "tasks(done(|))"),
        ("<> ", "decisions(decision(|))"),
        ("> ", "quote(p(|))"),
        ("---", "rule() p(|)"),
        ("***", "rule() p(|)"),
        ("```", "code(|)"),
        (":smile:", "p(😄|)"),
        ("so :+1:", "p(so 👍|)"),
    ] {
        let mut editor = editor("p(|)");
        let now = Instant::now();
        let all = letters(text);
        let last = all.len() - 1;
        for (i, act) in all.into_iter().enumerate() {
            if i == last {
                assert_eq!(show(&editor), format!("p({}|)", &text[..text.len() - 1]));
            }
            editor.act(act, now);
        }
        assert_eq!(show(&editor), after, "{text}");
        schema::check(&editor.as_document(&editor.nodes));
        assert!(editor.undo());
        assert_eq!(show(&editor), format!("p({text}|)"));
    }
    check("p(|)", letters("**x** y"), "p(<b:x> y|)");
    check(
        "p(|)",
        letters("[Jira](www.atlassian.com)!"),
        "p(<a:Jira>!|)",
    );
    check("p(|)", letters("***x***"), "rule() p(x***|)");
    check("p(a |b)", letters("*x*"), "p(a <i:x>|b)");
    check("p(one//|)", letters("**x**"), "p(one//<b:x>|)");
    check("p(<b:a |>)", letters("*x*"), "p(<b:a ><b:<i:x>>|)");
    // On text that is there already.
    check("p(|title)", letters("## "), "h2(|title)");
    check("h1(|title)", letters("## "), "h2(|title)");
    check("p(|one)", letters("- "), "ul(li(p(|one)))");
    // Next to a list of the same kind.
    check("ul(li(p(a))) p(|)", letters("- "), "ul(li(p(a)) li(p(|)))");
    check("ol(li(p(a))) p(|)", letters("2. "), "ol(li(p(a)) li(p(|)))");
    check(
        "ol(li(p(a))) p(|)",
        letters("7. "),
        "ol(li(p(a))) ol7(li(p(|)))",
    );
    check(
        "p(|)",
        letters("[x](https://example.com/Rust_(film))."),
        "p(<a:x>.|)",
    );
    // An address.
    let mut typing = editor("p(|)");
    for act in letters("see https://example.com/a?b=c. ") {
        typing.act(act, Instant::now());
    }
    let Node::Text(text) = &typing.nodes()[0] else {
        panic!()
    };
    assert_eq!(text.line.spans.len(), 1);
    assert_eq!(
        &text.line.text[text.line.spans[0].range.clone()],
        "https://example.com/a?b=c"
    );
    let mut typing = editor("p(www.example.com|)");
    typing.act(Act::Enter, Instant::now());
    assert_eq!(show(&typing), "p(<a:www.example.com>) p(|)");
    // A picture from another site.
    let mut typing = editor("p(a|)");
    for act in letters(" ![alt text](http://example.com/image.png)") {
        typing.act(act, Instant::now());
    }
    assert_eq!(show(&typing), "p(a ) mediaSingle() p(|)");
    let document = typing.document().unwrap();
    schema::check(&document);
    let attrs = &document["content"][1]["content"][0]["attrs"];
    assert_eq!(
        attrs,
        &json!({"type": "external", "url": "http://example.com/image.png", "alt": "alt text"})
    );
}

#[test]
fn not_markdown() {
    for text in [
        "2 * 3 * 4",
        "snake_case_name",
        "at 10:30:45",
        "a ** b ** c",
        "**x*",
        "`` ",
        "#hash ",
        "a - b - ",
        "a # b",
        "[x](javascript:alert(1))",
        "[x](file:///etc/passwd)",
        ":nosuchemoji:",
        "a****",
        "a---",
    ] {
        check("p(|)", letters(text), &format!("p({text}|)"));
    }
    for text in ["# x", "**x**", "- x", "---", "```", ":smile:"] {
        check("code(|)", letters(text), &format!("code({text}|)"));
    }
    check("p(<c:a|b>)", letters("**x**"), "p(<c:a**x**|b>)");
    // Jira has no headings, quotes or rules in a list.
    check("ul(li(p(|)))", letters("# "), "ul(li(p(# |)))");
    check("ul(li(p(|)))", letters("> "), "ul(li(p(> |)))");
    check("ul(li(p(|)))", letters("---"), "ul(li(p(---|)))");
    check("ul(li(p(|)))", letters("* "), "ul(li(p(* |)))");
}

#[test]
fn enter_and_backspace() {
    let enter = || [Act::Enter];
    let back = || [Act::Back(By::Letter)];
    check("p(on|e)", enter(), "p(on) p(|e)");
    check("p(|)", enter(), "p() p(|)");
    check("p(<b:on|e>)", enter(), "p(<b:on>) p(|<b:e>)");
    check("h2(one|)", enter(), "h2(one) p(|)");
    check("h2(on|e)", enter(), "h2(on) h2(|e)");
    check("h2(|one)", enter(), "p() h2(|one)");
    check(
        "ul(li(p(on|e)) li(p(two)))",
        enter(),
        "ul(li(p(on)) li(p(|e)) li(p(two)))",
    );
    // The list below goes along with the second half.
    check(
        "ul(li(p(on|e) ul(li(p(a)))))",
        enter(),
        "ul(li(p(on)) li(p(|e) ul(li(p(a)))))",
    );
    check("ul(li(p(one)) li(p(|)))", enter(), "ul(li(p(one))) p(|)");
    check(
        "ol(li(p(one)) li(p(|)) li(p(two)))",
        enter(),
        "ol(li(p(one))) p(|) ol2(li(p(two)))",
    );
    check(
        "ul(li(p(one) ul(li(p(a)) li(p(|)))))",
        enter(),
        "ul(li(p(one) ul(li(p(a)))) li(p(|)))",
    );
    check("ul(li(p(one) p(|)))", enter(), "ul(li(p(one)) li(p(|)))");
    check("quote(p(one) p(|))", enter(), "quote(p(one)) p(|)");
    check(
        "quote(p(one) p(|) p(two))",
        enter(),
        "quote(p(one)) p(|) quote(p(two))",
    );
    check("info(p(one) p(|))", enter(), "info(p(one)) p(|)");
    check("info(p(|))", enter(), "info(p() p(|))");
    check("tasks(done(on|e))", enter(), "tasks(done(on) todo(|e))");
    check("tasks(todo(one) todo(|))", enter(), "tasks(todo(one)) p(|)");
    check(
        "decisions(decision(one|))",
        enter(),
        "decisions(decision(one) decision(|))",
    );
    check("code(a|b)", enter(), "code(a\n|b)");
    check("p(o^n|e)", enter(), "p(o) p(|e)");
    check("p(on|e)", [Act::LineBreak], "p(on//|e)");

    check("p(on|e)", back(), "p(o|e)");
    check("p(<@Kim>|)", back(), "p(|)");
    check("p(o^n|e)", back(), "p(o|e)");
    check("p(one two|)", [Act::Back(By::Word)], "p(one |)");
    check("p(one two|)", [Act::Back(By::Line)], "p(|)");
    check("p(one//two|)", [Act::Back(By::Line)], "p(one//|)");
    check("p(one//|two)", [Act::Back(By::Line)], "p(one|two)");
    check("p(one |two)", [Act::Forward(By::Word)], "p(one |)");
    check("p(a) h2(|b)", back(), "p(a) p(|b)");
    check("p(a) p(|b)", back(), "p(a|b)");
    check("h2(a) p(|b)", back(), "h2(a|b)");
    check("p(|b)", back(), "p(|b)");
    check("ul(li(p(a)) li(p(|b)))", back(), "ul(li(p(a))) p(|b)");
    check(
        "ul(li(p(a) ul(li(p(|b)))))",
        back(),
        "ul(li(p(a)) li(p(|b)))",
    );
    check("ul(li(p(a))) p(|b)", back(), "ul(li(p(a|b)))");
    check("quote(p(|a) p(b))", back(), "p(|a) quote(p(b))");
    check("tasks(todo(a) todo(|b))", back(), "tasks(todo(a)) p(|b)");
    check("code(a) p(|<b:b>//c)", back(), "code(a|b\nc)");
    check("code(|a\nb)", back(), "p(|a//b)");
    check("p(a|) p(b)", [Act::Forward(By::Letter)], "p(a|b)");
    check("p(|) h2(b)", [Act::Forward(By::Letter)], "h2(|b)");
    check(
        "p(a|) ul(li(p(b) ul(li(p(c)))) li(p(d)))",
        [Act::Forward(By::Letter)],
        "p(a|b) ul(li(p(c))) ul(li(p(d)))",
    );
    // A table stays whole.
    let table = "table(tr(td(p(a)) td(p(b))))";
    check(
        "p(x) table(tr(td(p(|a)) td(p(b))))",
        back(),
        "p(x) table(tr(td(p(|a)) td(p(b))))",
    );
    check(
        "table(tr(td(p(a)) td(p(|b))))",
        back(),
        "table(tr(td(p(a)) td(p(|b))))",
    );
    check(
        &format!("{table} p(|x)"),
        back(),
        "table(tr(td(p(a)) td(p(b|)))) p(x)",
    );
    check(
        &format!("{table} p(|)"),
        back(),
        "table(tr(td(p(a)) td(p(b|))))",
    );
    check(
        &format!("p(x|) {table}"),
        [Act::Forward(By::Letter)],
        &format!("p(x|) {table}"),
    );
    check(
        &format!("p(|) {table}"),
        [Act::Forward(By::Letter)],
        "table(tr(td(p(|a)) td(p(b))))",
    );
    // Out of the last or first block, when that is a table.
    check(
        "table(tr(td(p(a|))))",
        [Act::Leave { below: true }],
        "table(tr(td(p(a)))) p(|)",
    );
    check(
        "table(tr(td(p(a|))))",
        [Act::Leave { below: false }],
        "p(|) table(tr(td(p(a))))",
    );
    check(
        "code(a|) p(b)",
        [Act::Leave { below: true }],
        "code(a) p(|b)",
    );
}

#[test]
fn selection_over_blocks() {
    let before = "ul(li(p(one)) li(p(tw^o) ul(li(p(x))))) p(y) table(tr(th(p(a)) th(p(b))) tr(td(p(c|d)) td(p(e))))";
    check(
        before,
        [Act::Back(By::Letter)],
        "ul(li(p(one)) li(p(tw|))) table(tr(th(p()) th(p())) tr(td(p(d)) td(p(e))))",
    );
    check(
        before,
        [typed("Z")],
        "ul(li(p(one)) li(p(twZ|))) table(tr(th(p()) th(p())) tr(td(p(d)) td(p(e))))",
    );
    check(
        before,
        [Act::Mark(Mark::Bold)],
        "ul(li(p(one)) li(p(tw^<b:o>) ul(li(p(<b:x>))))) p(<b:y>) table(tr(th(p(<b:a>)) th(p(<b:b>))) tr(td(p(<b:c>|d)) td(p(e))))",
    );
    check("p(o^ne) h2(x) p(tw|o)", [Act::Back(By::Letter)], "p(o|o)");
    check("p(o|ne) h2(x) p(tw^o)", [Act::Back(By::Letter)], "p(o|o)");
    check(
        "p(a^) ul(li(p(b)) li(p(c|d) p(e)))",
        [Act::Back(By::Letter)],
        "p(a|d) p(e)",
    );
    check(
        "p(a^b) table(tr(td(p(x)))) p(c|d)",
        [Act::Back(By::Letter)],
        "p(a|d)",
    );
    check(
        "table(tr(td(p(a^b)) td(p(c|d))))",
        [Act::Back(By::Letter)],
        "table(tr(td(p(|)) td(p())))",
    );
    check("p(a) rule(^) p(b|c)", [typed("x")], "p(a) p(x|c)");
    check("p(a^b) rule(|)", [Act::Back(By::Letter)], "p(a|) rule()");
    check(
        "tasks(todo(a^b) tasks(todo(x) todo(y|z)))",
        [Act::Back(By::Letter)],
        "tasks(todo(a|z))",
    );
    check("p(^one) p(two|)", [Act::Back(By::Letter)], "p(|)");
    check(
        "info(p(a^)) p(b|c)",
        [Act::Back(By::Letter)],
        "info(p(a|c))",
    );
}

#[test]
fn marks() {
    let mark = |mark| [Act::Mark(mark)];
    check("p(a^b|c)", mark(Mark::Bold), "p(a^<b:b>|c)");
    check("p(a^<b:b>c|)", mark(Mark::Bold), "p(a^<b:bc>|)");
    check("p(^<b:ab>|)", mark(Mark::Bold), "p(^ab|)");
    check("p(^<b:a><i:b>|)", mark(Mark::Code), "p(^<c:ab>|)");
    check("p(^a<c:b>|)", mark(Mark::Bold), "p(^<b:a><c:b>|)");
    check(
        "p(a|)",
        [Act::Mark(Mark::Bold), typed("b"), typed("c")],
        "p(a<b:bc>|)",
    );
    check(
        "p(<b:a>|)",
        [Act::Mark(Mark::Bold), typed("b")],
        "p(<b:a>b|)",
    );
    check("h2(^<b:a><a:b>|)", [Act::ClearFormatting], "p(^a<a:b>|)");
    check("p(<a:ab>|)", [typed("c")], "p(<a:ab>c|)");
    check("p(<a:a|b>)", [typed("c")], "p(<a:ac|b>)");
    let link = |url: &str| [Act::Link(Some(url.into()))];
    check("p(a^b|c)", link("https://example.com"), "p(a^<a:b>|c)");
    check("p(a^b|c)", link("javascript:alert(1)"), "p(a^b|c)");
    check("p(<a:a|b>)", [Act::Link(None)], "p(a|b)");
    check("p(|)", link("www.example.com"), "p(<a:www.example.com>|)");

    let mut editor = editor("p(^<b:a>) p(<b:<i:b>>|) ");
    assert!(editor.marks().bold && !editor.marks().italic);
    go_to(&mut editor, "b");
    assert!(editor.marks().bold && editor.marks().italic);
    editor.act(
        Act::Mark(Mark::Colour(Some("#ff5630".into()))),
        Instant::now(),
    );
    assert_eq!(editor.marks().colour.as_deref(), Some("#ff5630"));
    assert!(editor.marks().bold);
}

#[test]
fn lists() {
    let indent = || [Act::Indent];
    let outdent = || [Act::Outdent];
    check(
        "ul(li(p(a)) li(p(|b) ul(li(p(c)))) li(p(d)))",
        indent(),
        "ul(li(p(a) ul(li(p(|b) ul(li(p(c)))))) li(p(d)))",
    );
    check(
        "ul(li(p(a) ul(li(p(b)))) li(p(^c)) li(p(d|)))",
        indent(),
        "ul(li(p(a) ul(li(p(b)) li(p(^c)) li(p(d|)))))",
    );
    check("ul(li(p(|a)))", indent(), "ul(li(p(|a)))");
    check(
        "ul(li(p(a) ul(li(p(b)) li(p(|c) ul(li(p(d)))) li(p(e)))))",
        outdent(),
        "ul(li(p(a) ul(li(p(b)))) li(p(|c) ul(li(p(d))) ul(li(p(e)))))",
    );
    check(
        "ol3(li(p(a)) li(p(|b)) li(p(c)))",
        outdent(),
        "ol3(li(p(a))) p(|b) ol4(li(p(c)))",
    );
    check(
        "tasks(todo(a) todo(|b) tasks(todo(c)))",
        indent(),
        "tasks(todo(a) tasks(todo(|b) tasks(todo(c))))",
    );
    check(
        "tasks(todo(a) tasks(todo(b) todo(|c) tasks(todo(d)) todo(e)))",
        outdent(),
        "tasks(todo(a) tasks(todo(b)) todo(|c) tasks(todo(d) todo(e)))",
    );
    check(
        "tasks(todo(|a) tasks(todo(b)))",
        outdent(),
        "p(|a) tasks(todo(b))",
    );
    // Only what is selected, and what is below that.
    let two_levels = "ul(li(p(a) ul(li(p(^b)) li(p(c)))) li(p(d|)))";
    check(
        two_levels,
        outdent(),
        "ul(li(p(a)) li(p(^b)) li(p(c))) p(d|)",
    );
    check(
        "tasks(todo(a) todo(^b) tasks(todo(c|)) todo(d))",
        indent(),
        "tasks(todo(a) tasks(todo(^b) tasks(todo(c|))) todo(d))",
    );
    check(
        "ul(li(p(x)) li(p(^a))) p(b) ul(li(p(y)) li(p(c|)))",
        outdent(),
        "ul(li(p(x))) p(^a) p(b) p(y) p(c|)",
    );
    // What is on for the next letter stays on.
    let bold = [Act::Mark(Mark::Bold), Act::Indent, typed("x"), Act::Outdent];
    check("ul(li(p(a)) li(p(|)))", bold, "ul(li(p(a)) li(p(<b:x>|)))");
    // At most six deep.
    let deep = "ul(li(p(1) ul(li(p(2) ul(li(p(3) ul(li(p(4) ul(li(p(5)) li(p(|x)))))))))))";
    let deeper = "ul(li(p(1) ul(li(p(2) ul(li(p(3) ul(li(p(4) ul(li(p(5) ul(li(p(|x)))))))))))))";
    check(deep, indent(), deeper);
    let six = deeper.replace("li(p(|x))", "li(p(6)) li(p(|x))");
    check(&six, indent(), &six);
    let with_child = deep.replace("p(|x)", "p(|x) ul(li(p(y)))");
    check(&with_child, indent(), &with_child);

    let wrap = |holder| [Act::Wrap(Some(holder))];
    let numbers = || Holder::Numbers { first: 1 };
    check(
        "p(^a) p(b|) p(c)",
        wrap(Holder::Bullets),
        "ul(li(p(^a)) li(p(b|))) p(c)",
    );
    check(
        "h1(^a) rule() p(b|)",
        wrap(Holder::Bullets),
        "ul(li(p(^a))) rule() ul(li(p(b|)))",
    );
    check(
        "ul(li(p(|a)) li(p(b)))",
        wrap(numbers()),
        "ol(li(p(|a)) li(p(b)))",
    );
    check("ol3(li(p(|a)))", wrap(Holder::Bullets), "ul(li(p(|a)))");
    check(
        "ul(li(p(|a) p(x) ul(li(p(b)))) li(p(c)))",
        wrap(Holder::Tasks),
        "tasks(todo(|a//x) tasks(todo(b)) todo(c))",
    );
    // The order of the text stays the same.
    check(
        "ul(li(p(|a) ul(li(p(b))) p(c)))",
        wrap(Holder::Tasks),
        "tasks(todo(|a) tasks(todo(b)) todo(c))",
    );
    check(
        "tasks(done(|a) tasks(todo(b)) todo(c))",
        wrap(numbers()),
        "ol(li(p(|a) ol(li(p(b)))) li(p(c)))",
    );
    check(
        "ul(li(p(|a) extension()))",
        wrap(Holder::Tasks),
        "ul(li(p(|a) extension()))",
    );
    check(
        "ul(li(p(^a)) li(p(b|)))",
        wrap(Holder::Bullets),
        "p(^a) p(b|)",
    );
    check(
        "ul(li(p(a) ul(li(p(|b)))))",
        wrap(Holder::Bullets),
        "ul(li(p(a))) p(|b)",
    );
    // Where a list starts stays.
    check(
        "ol3(li(p(a|)))",
        [Act::Enter, typed("b")],
        "ol3(li(p(a)) li(p(b|)))",
    );
    check(
        "tasks(todo(|a))",
        [Act::Kind(TextKind::Heading(2))],
        "h2(|a)",
    );
    check(
        "ul(li(p(|a)))",
        [Act::Kind(TextKind::Heading(2))],
        "ul(li(p(|a)))",
    );
}

#[test]
fn kinds_and_holders() {
    let kind = |kind| [Act::Kind(kind)];
    let code = || TextKind::Code { language: None };
    check(
        "p(^a) p(<b:b>|)",
        kind(TextKind::Heading(3)),
        "h3(^a) h3(<b:b>|)",
    );
    check(
        "p(^a//x) p(<b:b><@Kim>c|)",
        kind(code()),
        "code(^a\nx\nb@Kimc|)",
    );
    check("code(a\n|b)", kind(TextKind::Paragraph), "p(a//|b)");
    let wrap = |holder| [Act::Wrap(holder)];
    let info = || Some(Holder::Panel(PanelKind::Info));
    check(
        "p(^a) p(b|)",
        wrap(Some(Holder::Quote)),
        "quote(p(^a) p(b|))",
    );
    check(
        "quote(p(^a) p(b|))",
        wrap(Some(Holder::Quote)),
        "p(^a) p(b|)",
    );
    check("h1(|a)", wrap(Some(Holder::Quote)), "quote(p(|a))");
    check(
        "ul(li(p(|a)))",
        wrap(Some(Holder::Quote)),
        "quote(ul(li(p(|a))))",
    );
    check(
        "p(^a) table(tr(td(p(b|))))",
        wrap(info()),
        "p(^a) table(tr(td(p(b|))))",
    );
    check(
        "table(tr(td(p(|a))))",
        wrap(info()),
        "table(tr(td(info(p(|a)))))",
    );
    check("error(p(|a))", wrap(info()), "info(p(|a))");
    check("info(p(|a) h1(b))", wrap(None), "p(|a) h1(b)");
    check("expand(p(|a))", wrap(None), "p(More) p(|a)");
    check("tasks(todo(|a))", [Act::Outdent], "p(|a)");

    let block = |block| [Act::InsertBlock(block)];
    let table = NewBlock::Table {
        rows: 2,
        columns: 2,
    };
    check(
        "p(|)",
        block(table),
        "table(tr(th(p(|)) th(p())) tr(td(p()) td(p())))",
    );
    check("p(a|b)", block(NewBlock::Rule), "p(a) rule() p(|b)");
    check("p(a|)", block(NewBlock::Rule), "p(a) rule() p(|)");
    check(
        "ul(li(p(a|)) li(p(b)))",
        block(NewBlock::Rule),
        "ul(li(p(a))) rule() ul(li(p(|b)))",
    );
    check(
        "ol(li(p(a|b)))",
        block(NewBlock::Expand),
        "ol(li(p(a))) expand(p(|)) ol2(li(p(b)))",
    );
    check(
        "table(tr(td(p(|))))",
        block(NewBlock::Expand),
        "table(tr(td(expand(p(|)))))",
    );
    check("p(|)", block(NewBlock::Code), "code(|)");
    let mut editor = editor("expand(p(|a)) tasks(todo(b))");
    let expand = editor.nodes()[0].key();
    let task = editor.nodes()[1].children()[0].key();
    editor.act(Act::Title(expand, "Less".into()), Instant::now());
    editor.act(Act::Check(task), Instant::now());
    let document = editor.document().unwrap();
    assert_eq!(document["content"][0]["attrs"]["title"], "Less");
    assert_eq!(
        document["content"][1]["content"][0]["attrs"]["state"],
        "DONE"
    );
    schema::check(&document);
}

#[test]
fn inline_things() {
    let date = chrono::NaiveDate::from_ymd_opt(2025, 12, 24).unwrap();
    let inlines = [
        Inline::Mention {
            id: "70121:abc".into(),
            name: "@Kim".into(),
        },
        Inline::Emoji("😄".into()),
        Inline::Date(date),
        Inline::Status {
            text: "READY".into(),
            colour: "green".into(),
        },
        Inline::Link {
            url: "https://example.com".into(),
        },
        Inline::Break,
        Inline::Text {
            text: "x".into(),
            marks: Marks {
                bold: true,
                ..Marks::default()
            },
        },
    ];
    let mut editor = editor("p(a|b)");
    for inline in inlines.clone() {
        editor.act(Act::Insert(inline), Instant::now());
    }
    let document = editor.document().unwrap();
    schema::check(&document);
    // As in Jira, a space follows a mention.
    let mut expected = inlines.to_vec();
    let space = Inline::Text {
        text: " ".into(),
        marks: Marks::default(),
    };
    expected.insert(1, space);
    let adf::Block::Paragraph { text: line, .. } = &adf::read(&document)[0] else {
        panic!()
    };
    assert_eq!(line[1..line.len() - 1], expected);
    // In code they are words.
    check(
        "code(|)",
        inlines.map(Act::Insert),
        "code(@Kim 😄2025-12-24READYhttps://example.com\nx|)",
    );
}

#[test]
fn tables() {
    let table = |act| [Act::Table(act)];
    let small = "table(tr(th(p(a)) th(p(b))) tr(td(p(|c)) td(p(d))))";
    for (act, after) in [
        (
            TableAct::RowAbove,
            "table(tr(th(p(a)) th(p(b))) tr(td(p()) td(p())) tr(td(p(|c)) td(p(d))))",
        ),
        (
            TableAct::RowBelow,
            "table(tr(th(p(a)) th(p(b))) tr(td(p(|c)) td(p(d))) tr(td(p()) td(p())))",
        ),
        (
            TableAct::ColumnLeft,
            "table(tr(th(p()) th(p(a)) th(p(b))) tr(td(p()) td(p(|c)) td(p(d))))",
        ),
        (
            TableAct::ColumnRight,
            "table(tr(th(p(a)) th(p()) th(p(b))) tr(td(p(|c)) td(p()) td(p(d))))",
        ),
        (TableAct::DeleteRow, "table(tr(th(p(|a)) th(p(b))))"),
        (TableAct::DeleteColumn, "table(tr(th(p(b))) tr(td(p(|d))))"),
        (
            TableAct::HeaderRow,
            "table(tr(td(p(a)) td(p(b))) tr(td(p(|c)) td(p(d))))",
        ),
        (
            TableAct::HeaderColumn,
            "table(tr(th(p(a)) th(p(b))) tr(th(p(|c)) td(p(d))))",
        ),
        (TableAct::DeleteTable, "p(|)"),
    ] {
        check(small, table(act), after);
    }
    // With a cell over two rows, and one over two columns.
    let merged =
        "table(tr(td1x2(p(a)) td2x1(p(b))) tr(td(p(|c)) td(p(d))) tr(td(p(e)) td(p(f)) td(p(g))))";
    for (act, after) in [
        (
            TableAct::RowAbove,
            "table(tr(td1x3(p(a)) td2x1(p(b))) tr(td(p()) td(p())) tr(td(p(|c)) td(p(d))) tr(td(p(e)) td(p(f)) td(p(g))))",
        ),
        (
            TableAct::RowBelow,
            "table(tr(td1x2(p(a)) td2x1(p(b))) tr(td(p(|c)) td(p(d))) tr(td(p()) td(p()) td(p())) tr(td(p(e)) td(p(f)) td(p(g))))",
        ),
        (
            TableAct::ColumnLeft,
            "table(tr(td1x2(p(a)) td(p()) td2x1(p(b))) tr(td(p()) td(p(|c)) td(p(d))) tr(td(p(e)) td(p()) td(p(f)) td(p(g))))",
        ),
        (
            TableAct::ColumnRight,
            "table(tr(td1x2(p(a)) td3x1(p(b))) tr(td(p(|c)) td(p()) td(p(d))) tr(td(p(e)) td(p(f)) td(p()) td(p(g))))",
        ),
        (
            TableAct::DeleteRow,
            "table(tr(td(p(a)) td2x1(p(b))) tr(td(p(e)) td(p(|f)) td(p(g))))",
        ),
        (
            TableAct::DeleteColumn,
            "table(tr(td1x2(p(a)) td(p(b))) tr(td(p(|d))) tr(td(p(e)) td(p(g))))",
        ),
    ] {
        check(merged, table(act), after);
    }
    // What starts in a row that goes and is longer than it moves down.
    check(
        &merged.replace('|', "").replace("p(b)", "p(|b)"),
        table(TableAct::DeleteRow),
        "table(tr(td(p(a)) td(p(|c)) td(p(d))) tr(td(p(e)) td(p(f)) td(p(g))))",
    );
    check(
        "p(x) table(tr(td(p(|a)) td(p(b))))",
        table(TableAct::DeleteRow),
        "p(x) p(|)",
    );
    check(
        "table(tr(td(p(|a))) tr(td(p(b))))",
        table(TableAct::DeleteColumn),
        "p(|)",
    );
    check(
        "table(tr(td(p(^a)) td(p(b))) tr(td(p(c|)) td(p(d))) tr(td(p(e)) td(p(f))))",
        table(TableAct::DeleteRow),
        "table(tr(td(p(|e)) td(p(f))))",
    );
    // The first column stays a header when the row isn't one any more.
    check(
        "table(tr(th(p(|a)) th(p(b))) tr(th(p(c)) td(p(d))))",
        table(TableAct::HeaderRow),
        "table(tr(th(p(|a)) td(p(b))) tr(th(p(c)) td(p(d))))",
    );
}

#[test]
fn letters_as_people_see_them() {
    let family = "👨‍👩‍👧";
    let flags = "🇳🇱🇧🇪";
    let accent = "e\u{301}";
    let text = format!("{family}{flags}{accent}x");
    let mut editor = editor("p(|)");
    let now = Instant::now();
    editor.act(typed(&text), now);
    let ends = [
        0,
        family.len(),
        family.len() + 8,
        family.len() + 16,
        text.len() - 1,
        text.len(),
    ];
    let key = editor.selection().head.text;
    let spot = |at| Spot { text: key, at };
    for two in ends.windows(2) {
        assert_eq!(editor.step(spot(two[0]), By::Letter, true), spot(two[1]));
        assert_eq!(editor.step(spot(two[1]), By::Letter, false), spot(two[0]));
    }
    for end in ends[..5].iter().rev() {
        editor.act(Act::Back(By::Letter), now);
        assert_eq!(editor.text_with(key).unwrap().line.text, text[..*end]);
    }
    // A place inside a letter becomes the start of it.
    editor.act(typed(&text), now);
    editor.select(Selection {
        anchor: spot(5),
        head: spot(5),
    });
    assert_eq!(editor.selection().head, spot(0));
    // An accent after a mention isn't part of it.
    check("p(<@Kim>\u{301}|)", [Act::Back(By::Letter)], "p(<@Kim>|)");
}

#[test]
fn change_keeps_the_rest() {
    let status = json!({"type": "status", "attrs": {"text": "Ready", "color": "green",
        "localId": "s", "style": "bold"}, "marks": [{"type": "strong"}]});
    let document = json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "a"}, status]}]});
    let mut editor = Editor::new(Some(&document));
    let text = editor.nodes()[0].key();
    let at = |at| Spot { text, at };
    let late = Inline::Status {
        text: "Late".into(),
        colour: "red".into(),
    };
    let before = editor.document();
    // Nothing is there, or something else is.
    editor.act(Act::Change(at(0), late.clone()), Instant::now());
    let link = Inline::Link {
        url: "https://example.com".into(),
    };
    editor.act(Act::Change(at(1), link), Instant::now());
    assert_eq!(editor.document(), before);
    editor.act(Act::Change(at(1), late), Instant::now());
    let after = editor.document().unwrap();
    let status = &after["content"][0]["content"][1];
    assert_eq!(
        status["attrs"],
        json!({"text": "Late", "color": "red", "localId": "s", "style": "bold"})
    );
    assert_eq!(status["marks"][0]["type"], "strong");

    // A card with data instead of an address can't have both.
    let card = json!({"type": "inlineCard", "attrs": {"localId": "c",
        "data": {"url": "https://example.com/a"}}});
    let mut editor = Editor::new(Some(&doc(
        json!([{"type": "paragraph", "content": [card]}]),
    )));
    let at = Spot {
        text: editor.nodes()[0].key(),
        at: 0,
    };
    let link = Inline::Link {
        url: "https://example.com/b".into(),
    };
    editor.act(Act::Change(at, link), Instant::now());
    let after = editor.document().unwrap();
    schema::check(&after);
    assert_eq!(
        after["content"][0]["content"][0]["attrs"],
        json!({"url": "https://example.com/b", "localId": "c"})
    );
}

#[test]
fn steps() {
    let editor = editor("p(one, two//x|) rule() p(y)");
    let start = editor.selection().head.text;
    let mut spot = Spot { text: start, at: 0 };
    let mut words = Vec::new();
    for _ in 0..4 {
        spot = editor.step(spot, By::Word, true);
        words.push(spot.at);
    }
    if !cfg!(target_os = "macos") {
        assert_eq!(words, [3, 5, 9, 10]);
    }
    // For a double click: "one", the comma, "two", and "x" at its end.
    let word = |at| editor.word(Spot { text: start, at });
    assert_eq!([word(1), word(3), word(5)], [0..3, 3..4, 5..8]);
    assert_eq!(word(10), 9..10);
    let end = editor.selection().head;
    assert_eq!(editor.step(end, By::Line, false).at, 9);
    let rule = editor.step(end, By::Letter, true);
    assert_eq!(
        rule,
        Spot {
            text: editor.nodes()[1].key(),
            at: 0
        }
    );
    let last = editor.step(rule, By::Letter, true);
    assert_eq!(
        last,
        Spot {
            text: editor.nodes()[2].key(),
            at: 0
        }
    );
    assert_eq!(editor.step(last, By::Letter, false), Spot { at: 1, ..rule });
    let end = editor.step(last, By::Letter, true);
    assert_eq!(editor.step(end, By::Letter, true), end);
}

#[test]
fn composing() {
    let compose = |text: &str| Act::Compose {
        text: text.into(),
        replaces: None,
    };
    let mut editor = editor("p(a |b)");
    let now = Instant::now();
    for text in ["n", "に", "にh", "にほ"] {
        editor.act(compose(text), now);
        assert_eq!(show(&editor), format!("p(a {text}|b)"));
        let (_, range) = editor.composing().unwrap();
        assert_eq!(range, 2..2 + text.len());
    }
    editor.act(typed("日本"), now);
    assert_eq!(show(&editor), "p(a 日本|b)");
    assert_eq!(editor.composing(), None);
    assert!(editor.undo());
    assert_eq!(show(&editor), "p(a |b)");
    assert!(!editor.undo());
    assert!(editor.redo());
    assert_eq!(show(&editor), "p(a 日本|b)");
    // Given up, which leaves nothing to undo.
    editor.act(compose("x"), now);
    editor.act(compose(""), now);
    assert_eq!(show(&editor), "p(a 日本|b)");
    assert!(editor.undo());
    assert_eq!(show(&editor), "p(a |b)");
    // It doesn't trigger Markdown before it is done.
    editor.act(compose("**x**"), now);
    assert_eq!(show(&editor), "p(a **x**|b)");
    editor.stop_composing();
    editor.act(
        Act::Compose {
            text: "é".into(),
            replaces: Some(0..1),
        },
        now,
    );
    editor.act(typed("é"), now);
    assert_eq!(show(&editor), "p(é| **x**b)");
    // Over a selection.
    let mut editor = self::editor("p(a^bc|)");
    editor.act(compose("´"), now);
    editor.act(typed("é"), now);
    assert_eq!(show(&editor), "p(aé|)");
    assert!(editor.undo());
    assert_eq!(show(&editor), "p(a^bc|)");
}

#[test]
fn composing_next_to_a_letter() {
    // What is composed can join the letter before it, which stays.
    for (before, parts) in [
        ("e", vec!["\u{301}", ""]),
        ("ก", vec!["้", "้า"]),
        ("👩", vec!["\u{200d}💻", "x"]),
        ("🇳", vec!["🇱", "🇱x"]),
    ] {
        let mut editor = editor(&format!("p({before}|)"));
        for part in &parts {
            editor.act(
                Act::Compose {
                    text: (*part).into(),
                    replaces: None,
                },
                Instant::now(),
            );
            assert_eq!(show(&editor), format!("p({before}{part}|)"));
        }
    }
    // Also when the input method says itself what to replace.
    let mut editor = editor("p(e|)");
    for text in ["\u{301}", "x"] {
        let replaces = editor.composing().map(|(_, range)| range);
        let text = text.into();
        editor.act(Act::Compose { text, replaces }, Instant::now());
    }
    assert_eq!(show(&editor), "p(ex|)");
    // Bold stays on when the input method puts its caret at the start.
    let mut editor = self::editor("p(|)");
    editor.act(Act::Mark(Mark::Bold), Instant::now());
    for text in ["ni", "nih"] {
        editor.act(
            Act::Compose {
                text: text.into(),
                replaces: None,
            },
            Instant::now(),
        );
        let start = Spot {
            at: 0,
            ..editor.selection().head
        };
        editor.select(Selection {
            anchor: start,
            head: start,
        });
        assert_eq!(show(&editor), format!("p(|<b:{text}>)"));
    }
}

#[test]
fn nothing_gets_lost() {
    let forward = || [Act::Forward(By::Letter)];
    check("expand(p(|)) p(x)", forward(), "expand(p()) p(|x)");
    check("p(a^b) expand(p(c|d))", forward(), "p(a|d) expand(p())");
    // But an expand that is selected as a whole goes.
    check("p(^a) expand(p(b|))", forward(), "p(|)");
    check(
        "p(a^b) expand(p(c) rule() p(d|)) p(e)",
        forward(),
        "p(a|) p(e)",
    );
    check("rule(^) expand(p(b|))", forward(), "p(|)");
    check(
        "p(^a) table(tr(td(p(b)) td(expand(p(c|)))))",
        forward(),
        "p(|) table(tr(td(p()) td(p())))",
    );
    let block = |block| [Act::InsertBlock(block)];
    let table = || NewBlock::Table {
        rows: 1,
        columns: 1,
    };
    check(
        "table(tr(td(expand(p(|)))))",
        block(NewBlock::Expand),
        "table(tr(td(expand(p()) expand(p(|)))))",
    );
    check(
        "info(p(|))",
        block(table()),
        "info(p()) table(tr(th(p(|))))",
    );
    // Jira has no tables in tables.
    check(
        "table(tr(td(p(a|))))",
        block(table()),
        "table(tr(td(p(a|))))",
    );
    check(
        "table(tr(td(p(a^b)))) p(c|d)",
        block(table()),
        "table(tr(td(p(a^b)))) p(c|d)",
    );
    check(
        "p(a^b) table(tr(td(p(c|d))))",
        block(table()),
        "p(a) table(tr(th(p(|)))) table(tr(td(p(d))))",
    );
    check(
        "p(x|) tasks(todo(a) tasks(todo(b)) tasks(todo(c)))",
        forward(),
        "p(x|a) tasks(todo(b) tasks(todo(c)))",
    );
    // Lists of tasks that were next to each other already, and a line break with an id.
    let task = |id: &str| {
        json!({"type": "taskItem", "attrs": {"localId": id, "state": "TODO"},
            "content": [{"type": "text", "text": id}]})
    };
    let tasks = |id: &str, content: Value| json!({"type": "taskList", "attrs": {"localId": id, "odd": 1}, "content": content});
    let below = [
        tasks("x", json!([task("b")])),
        tasks("y", json!([task("c")])),
    ];
    let mut document = doc(json!([
        tasks("list", json!([task("a"), below[0], below[1]])),
        {"type": "paragraph", "content": [
            {"type": "text", "text": "one"},
            {"type": "hardBreak", "attrs": {"localId": "z"}},
            {"type": "text", "text": "two"},
        ]},
    ]));
    let mut editor = Editor::new(Some(&document));
    for word in ["a", "two"] {
        go_to(&mut editor, word);
        editor.act(typed("!"), Instant::now());
    }
    document["content"][0]["content"][0]["content"][0]["text"] = "a!".into();
    document["content"][1]["content"][2]["text"] = "two!".into();
    assert_eq!(editor.document(), Some(document));
}

#[test]
fn one_line_without_formatting() {
    let mut editor = Editor::plain("Fix\nthis");
    assert_eq!(show(&editor), "p(|Fix this)");
    let now = Instant::now();
    editor.act(Act::Back(By::Letter), now);
    for act in letters("- **x** ") {
        editor.act(act, now);
    }
    for act in [
        Act::Enter,
        Act::LineBreak,
        Act::Mark(Mark::Bold),
        Act::Kind(TextKind::Heading(1)),
        Act::InsertBlock(NewBlock::Rule),
        Act::Leave { below: true },
    ] {
        editor.act(act, now);
    }
    let copied = self::editor("h1(<b:a>) ul(li(p(b)))");
    editor.act(Act::Paste(copied.nodes().to_vec()), now);
    editor.act(Act::PastePlain("\nc".into()), now);
    assert_eq!(show(&editor), "p(- **x** a b c|Fix this)");
    assert!(editor.changed());
    // A paste is a step of its own, and leaves what is composed alone.
    let mut editor = Editor::plain("");
    let compose = Act::Compose {
        text: "ni".into(),
        replaces: None,
    };
    for act in [compose, Act::PastePlain("LONG".into()), typed("b")] {
        editor.act(act, now);
    }
    for text in ["p(niLONGb|)", "p(niLONG|)", "p(ni|)", "p(|)"] {
        assert_eq!(show(&editor), text);
        editor.undo();
    }
}

#[test]
fn from_a_menu() {
    for (act, after) in [
        (Act::Kind(TextKind::Heading(1)), "h1(|)"),
        (Act::Wrap(Some(Holder::Bullets)), "ul(li(p(|)))"),
        (Act::InsertBlock(NewBlock::Rule), "rule() p(|)"),
        (Act::Insert(Inline::Emoji("😄".into())), "p(😄|)"),
    ] {
        let mut editor = editor("p(/hea|)");
        let (from, _) = editor.typed_before('/').unwrap();
        editor.act_over(from, act);
        assert_eq!(show(&editor), after);
        assert!(editor.undo());
        assert_eq!(show(&editor), "p(/hea|)");
        assert!(!editor.undo());
    }
}

#[test]
fn undo_steps() {
    let mut now = Instant::now();
    let mut editor = editor("p(|)");
    for act in letters("one two") {
        now += Duration::from_millis(100);
        editor.act(act, now);
    }
    now += Duration::from_millis(501);
    for act in letters("ab") {
        editor.act(act, now);
    }
    editor.act(Act::Mark(Mark::Bold), now);
    editor.act(Act::Enter, now);
    for expected in ["p(one twoab|)", "p(one two|)", "p(one |)", "p(|)"] {
        assert!(editor.undo());
        assert_eq!(show(&editor), expected);
    }
    assert!(!editor.undo());
    assert!(!editor.changed());
    for expected in [
        "p(one |)",
        "p(one two|)",
        "p(one twoab|)",
        "p(one twoab) p(|)",
    ] {
        assert!(editor.redo());
        assert_eq!(show(&editor), expected);
    }
    assert!(!editor.redo());
    // Something new after undo takes away what could be done again.
    editor.undo();
    editor.act(typed("c"), now);
    assert!(!editor.redo());
    // Moving the caret starts a new step.
    let mut editor = self::editor("p(|)");
    editor.act(typed("a"), now);
    editor.act(typed("b"), now);
    let spot = editor.selection().head;
    let start = Spot { at: 0, ..spot };
    editor.select(Selection {
        anchor: start,
        head: start,
    });
    editor.act(typed("c"), now);
    editor.undo();
    assert_eq!(show(&editor), "p(|ab)");

    let mut editor = self::editor("p(|)");
    for _ in 0..1100 {
        editor.act(Act::Enter, now);
    }
    let mut steps = 0;
    while editor.undo() {
        steps += 1;
    }
    assert_eq!((steps, editor.nodes().len()), (1000, 101));
}

#[test]
fn paste() {
    let read = |plain: &str, html: Option<&str>| show_nodes(&read_paste(plain, html), None);
    assert_eq!(
        read(
            "# Title\n\n- a\n  1. b\n\n**bold** [x](https://example.com)\n\n| A | B |\n|---|---|\n| 1 | *2* |\n\n- [ ] one\n- [x] two\n  - [ ] three\n",
            None
        ),
        "h1(Title) ul(li(p(a) ol(li(p(b))))) p(<b:bold> <a:x>) \
         table(tr(th(p(A)) th(p(B))) tr(td(p(1)) td(p(<i:2>)))) \
         tasks(todo(one) done(two) tasks(todo(three)))"
    );
    let web = r#"<html><head><style>p { color: red }</style><title>no</title></head><body>
<!--StartFragment--><h2 class="x">Title &amp; <b>more</b></h2>
<p>one <strong>two</strong>
   <a href="https://example.com">link</a><a href="javascript:alert(1)">bad</a><br>next</p>
<script>alert("<p>no</p>")</script><img src="https://example.com/x.png">
<ul><li>a<ul><li>b</ul><li><p>c</p></ul>
<ol start=4><li>four</ol>
<pre><code>if x &lt; y {
  z
}</code></pre><blockquote>quote</blockquote><hr>
<custom-tag>loose</custom-tag><!--EndFragment--></body></html>"#;
    assert_eq!(
        read("x", Some(web)),
        "h2(Title & more) p(one <b:two> <a:link>bad//next) ul(li(p(a) ul(li(p(b)))) li(p(c))) \
         ol4(li(p(four))) code(if x < y {\n  z\n}) quote(p(quote)) rule() p(loose)"
    );
    let word = r#"<table class=MsoTableGrid border=1 style='border-collapse:collapse'>
 <tr style='mso-yfti-irow:0'><td width=100 colspan=2 valign=top><p class=MsoNormal><b><span lang=NL>Head<o:p></o:p></span></b></p></td></tr>
 <tr><td width=50><p class=MsoNormal>a</p></td><td><p class=MsoNormal><o:p>&nbsp;</o:p></p></td></tr></table>
<p class=MsoListParagraphCxSpFirst style='text-indent:-18.0pt;mso-list:l0 level1 lfo1'><![if !supportLists]><span style='font-family:Symbol'><span style='mso-list:Ignore'>·<span style='font:7.0pt "Times New Roman"'>&nbsp;&nbsp;</span></span></span><![endif]>one</p>
<p class=MsoListParagraphCxSpLast style='mso-list:l0 level2 lfo1'><span style='mso-list:Ignore'>1.<span>&nbsp;</span></span>two</p>"#;
    assert_eq!(
        read("x", Some(word)),
        "table(tr(td2x1(p(<b:Head>))) tr(td(p(a)) td(p()))) ul(li(p(one) ol(li(p(two)))))"
    );
    let docs = r#"<meta charset='utf-8'><b style="font-weight:normal;" id="docs-internal-guid-1"><ul style="margin-top:0"><li dir="ltr" style="list-style-type:disc"><p dir="ltr"><span style="font-weight:700;white-space:pre-wrap;">one</span><span style="font-style:italic;font-weight:400"> two</span></p></li><ul><li><p><span style="font-weight:400;text-decoration:line-through">three</span></p></li></ul></ul></b>"#;
    assert_eq!(
        read("x", Some(docs)),
        "ul(li(p(<b:one><i: two>) ul(li(p(<s:three>)))))"
    );
    // A code editor only gives colours, so the text counts.
    let code = r#"<div style="font-family: Consolas;white-space: pre;"><div><span style="color: #f00;">## Title</span></div></div>"#;
    assert_eq!(read("## Title", Some(code)), "h2(Title)");
    assert_eq!(read("", None), "");
    // Excel puts the start of the table before the part that was copied.
    let excel = r#"<html xmlns:x="urn:schemas-microsoft-com:office:excel"><head><meta name=Generator content="Microsoft Excel 15"><style><!--table {} .xl65 {color:black;}--></style></head>
<body link=blue><table border=0 cellpadding=0 style='border-collapse:collapse'>
<!--StartFragment--> <col width=64 span=2 style='width:48pt'>
 <tr height=20><td height=20 class=xl65 width=64>Name</td><td>Age</td></tr>
 <tr height=20><td><b>Kim</b></td><td align=right>42</td></tr>
<!--EndFragment--></table></body></html>"#;
    assert_eq!(
        read("Name\tAge\nKim\t42", Some(excel)),
        "table(tr(td(p(Name)) td(p(Age))) tr(td(p(<b:Kim>)) td(p(42))))"
    );
    assert_eq!(
        read(
            "",
            Some("<ul>foo<li>a</li></ul><table>bar<tr><td>b</table>")
        ),
        "ul(li(p(foo)) li(p(a))) p(bar) table(tr(td(p(b))))"
    );
    assert_eq!(
        read("", Some("<table><tr>foo<td>b</td><i>c</i></tr></table>")),
        "p(foo) p(<i:c>) table(tr(td(p(b))))"
    );
    let windows = "Version:0.9\r\nStartHTML:0000000105\r\nStartFragment:0000000141\r\n<html><head>\
        <xml>junk</xml></head><body><!--StartFragment--><b>hi</b><!--EndFragment--></body></html>";
    assert_eq!(read("hi", Some(windows)), "p(<b:hi>)");
    // Boxes that can't be tasks stay in the text.
    assert_eq!(
        read("- [x] ship\n  - notes\n- [ ] test\n- c", None),
        "ul(li(p([x] ship) ul(li(p(notes)))) li(p([ ] test)) li(p(c)))"
    );
    assert_eq!(read("> - [x] **a**", None), "quote(ul(li(p([x] <b:a>))))");
    // What Jira doesn't take in a list.
    assert_eq!(
        read(
            "",
            Some("<ul><li><h1>a</h1><table><tr><td>b</table><hr></ul>")
        ),
        "ul(li(p(a) p(b)))"
    );

    let from = |short: &str| [Act::Paste(editor(short).nodes)];
    check("p(a|b)", from("p(<b:x>)"), "p(a<b:x>|b)");
    check("p(a|b)", from("p(x) p(y)"), "p(ax) p(y|b)");
    check(
        "p(a|b)",
        from("p(x) ul(li(p(y))) p(z)"),
        "p(ax) ul(li(p(y))) p(z|b)",
    );
    check("p(|)", from("h2(x)"), "h2(x|)");
    check("p(a^b|c)", from("h2(x)"), "p(ax|c)");
    check(
        "p(a|b)",
        from("table(tr(td(p(x))))"),
        "p(a) table(tr(td(p(x|)))) p(b)",
    );
    check(
        "ul(li(p(a|)) li(p(b)))",
        from("ul(li(p(x)) li(p(y)))"),
        "ul(li(p(a)) li(p(x)) li(p(y|)) li(p(b)))",
    );
    check("ul(li(p(|)))", from("ul(li(p(x)))"), "ul(li(p(x|)))");
    check(
        "ul(li(p(a|b)))",
        from("ol(li(p(x)) li(p(y)))"),
        "ul(li(p(a)) li(p(x)) li(p(y|b)))",
    );
    check(
        "ul(li(p(a|)) li(p(b)))",
        from("h1(x) p(y)"),
        "ul(li(p(a))) h1(x) p(y|) ul(li(p(b)))",
    );
    check(
        "table(tr(td(p(a|))))",
        from("table(tr(td(p(x)) td(p(y))))"),
        "table(tr(td(p(x)) td(p(y|))))",
    );
    check(
        "table(tr(td(p(a|)))) p(b)",
        from("syncBlock()"),
        "table(tr(td(p(a)))) syncBlock(|) p(b)",
    );
    check("code(a|)", from("h1(<b:x>) ul(li(p(y)))"), "code(ax\ny|)");
    check(
        "p(a^b|c)",
        [Act::Paste(read_paste("https://example.com", None))],
        "p(a^<a:b>|c)",
    );
    check(
        "p(a|)",
        [Act::PastePlain("**x**\ny\n\n# z".into())],
        "p(a**x**//y) p(# z|)",
    );
}

#[test]
fn never_too_deep() {
    let deep = format!("{}{}", "<ul><li>a".repeat(200), "</li></ul>".repeat(200));
    let mut editor = editor("p(|)");
    editor.act(Act::Paste(read_paste("", Some(&deep))), Instant::now());
    fn depth(nodes: &[Node]) -> usize {
        let inside = nodes.iter().map(|node| depth(node.children()));
        inside.max().map_or(0, |inside| inside + 1)
    }
    assert!(depth(&editor.nodes) <= 24);
    let six = "- a\n  - b\n    - c\n      - d\n        - e\n          - f";
    for _ in 0..20 {
        editor.act(Act::Paste(read_paste(six, None)), Instant::now());
    }
    let document = editor.document().unwrap();
    schema::check(&document);
    assert!(serde_json::from_str::<Value>(&document.to_string()).is_ok());
    assert!(depth(&editor.nodes) <= 24);

    // What Jira has stays, and the text around it can be changed.
    let mut deep = json!({"type": "paragraph", "content": [{"type": "text", "text": "x"}]});
    for _ in 0..40 {
        deep = json!({"type": "bulletList", "content": [{"type": "listItem", "content": [deep]}]});
    }
    let deep = doc(json!([{"type": "paragraph"}, deep]));
    let mut editor = Editor::new(Some(&deep));
    assert_eq!(depth(&editor.nodes), 23);
    editor.act(typed("x"), Instant::now());
    let changed = editor.document().unwrap();
    assert_eq!(adf::content(&changed)[1..], adf::content(&deep)[1..]);
}

#[test]
fn copy_and_paste_is_the_same() {
    let mut random = random::Random::new(2);
    let mut documents = vec![everything()];
    documents.extend((0..200).map(|_| random::document(&mut random, true)));
    for document in documents {
        let mut editor = Editor::new(Some(&document));
        let Some(document) = editor.document() else {
            continue;
        };
        let last = tree::end_leaf(&editor.nodes, true).unwrap();
        let last = editor.node(&last).unwrap();
        editor.select(Selection {
            anchor: editor.selection().head,
            head: Spot {
                text: last.key(),
                at: len(last),
            },
        });
        if editor.selection.anchor == editor.selection.head {
            // One block without words, so nothing is selected.
            continue;
        }
        let copied = editor.copy();
        let mut other = Editor::new(None);
        other.act(Act::Paste(copied.nodes), Instant::now());
        // Comments stay on their own page.
        let mut document = document;
        comments::clean(&mut document, &|_| true);
        let pasted = other.document().unwrap_or(Value::Null);
        assert!(
            same(&pasted, &doc(document["content"].clone())),
            "{}\n\n{}",
            show_nodes(&editor.nodes, None),
            show(&other)
        );
    }
    let copied = editor("ul(li(p(on^e)) li(p(tw|o) p(x)))").copy();
    assert_eq!(show_nodes(&copied.nodes, None), "ul(li(p(e)) li(p(tw)))");
    assert_eq!(copied.plain, "e\ntw");
    assert_eq!(copied.html, "<ul><li><p>e</p></li><li><p>tw</p></li></ul>");
    // Out of a table, whole cells come along, and only those.
    let copied = editor("table(tr(td(p(a^b)) td(p(c))) tr(td(p(d|)) td(p(e))))").copy();
    assert_eq!(
        show_nodes(&copied.nodes, None),
        "table(tr(td(p(ab))) tr(td(p(d))))"
    );
    assert_eq!(copied.plain, "ab\nd");
    let nodes = |short: &str| show_nodes(&editor(short).copy().nodes, None);
    assert_eq!(nodes("h2(o^n|e)"), "p(n)");
    assert_eq!(nodes("h2(^one|)"), "h2(one)");
    assert_eq!(nodes("info(p(o^ne) p(t|wo))"), "p(ne) p(t)");
    assert_eq!(nodes("p(one|)"), "");
    // Html for another program can be read back.
    let short = "h2(T) p(<b:b><i:i> <a:x>//y<s:s>) ol3(li(p(a) ul(li(p(b))))) \
                 table(tr(th(p(A)) td1x2(p(B)))) code(x < y) quote(p(q)) rule()";
    let mut all = editor(&format!("p(^) {short} p(|)"));
    let html = all.copy().html;
    assert_eq!(show_nodes(&read_paste("", Some(&html)), None), short);
    all.act(Act::Back(By::Letter), Instant::now());
    assert_eq!(show(&all), "p(|)");
}

#[test]
fn menus() {
    let before = |short: &str, sign| {
        let editor = editor(short);
        let (spot, word) = editor.typed_before(sign)?;
        assert_eq!(spot.text, editor.selection().head.text);
        Some((spot.at, word))
    };
    let some = |at, word: &str| Some((at, word.to_owned()));
    assert_eq!(before("p(/ta|)", '/'), some(0, "ta"));
    assert_eq!(before("p(hi @ki|m)", '@'), some(3, "ki"));
    assert_eq!(before("p(hi @Kim de V|)", '@'), some(3, "Kim de V"));
    assert_eq!(before("p(:smi|)", ':'), some(0, "smi"));
    assert_eq!(before("p(@|)", '@'), some(0, ""));
    for (short, sign) in [
        ("p(and/or|)", '/'),
        ("p(at 10:30|)", ':'),
        ("p(kim@example|)", '@'),
        ("p(a / b|)", '/'),
        ("p(<c:/ta>|)", '/'),
        ("code(/ta|)", '/'),
        ("p(^/ta|)", '/'),
    ] {
        assert_eq!(before(short, sign), None, "{short}");
    }
}

#[test]
fn never_a_broken_document() {
    // A tenth without optimisation, because then all of it takes a minute.
    let acts = if cfg!(debug_assertions) {
        1_250
    } else {
        12_500
    };
    std::thread::scope(|scope| {
        for seed in 0..8 {
            scope.spawn(move || random::many_acts(seed, acts));
        }
    });
}

#[test]
#[ignore = "only means something in release, and on its own"]
fn huge_html() {
    for part in [
        "<ul><li>a",
        "&",
        "<style>",
        "<p>x</p>",
        "<b>",
        "<a href=\"",
        "<table><tr><td>",
    ] {
        let html = part.repeat((1 << 20) / part.len());
        let start = Instant::now();
        let nodes = read_paste("", Some(&html));
        println!("{:?} for {part}, {} blocks", start.elapsed(), nodes.len());
        assert!(start.elapsed() < Duration::from_secs(2), "{part}");
    }
}

#[test]
#[ignore = "only means something in release"]
fn thirty_thousand_letters() {
    let line = "The quick brown fox jumps over the lazy dog and types on. ";
    let paragraph =
        json!({"type": "paragraph", "content": [{"type": "text", "text": line.repeat(5)}]});
    let many = doc(vec![paragraph; 30_000 / (line.len() * 5) + 1].into());
    let one = doc(json!([{"type": "paragraph", "content": [
        {"type": "text", "text": line.repeat(30_000 / line.len() + 1)}]}]));
    for document in [many, one] {
        let mut editor = Editor::new(Some(&document));
        go_to(&mut editor, "lazy");
        let start = Instant::now();
        for _ in 0..1000 {
            editor.act(typed("x"), Instant::now());
        }
        let each = start.elapsed() / 1000;
        println!("{each:?} per letter");
        assert!(each < Duration::from_millis(2));
        let start = Instant::now();
        assert!(editor.changed());
        println!("{:?} to compare", start.elapsed());
    }
}

#[test]
fn pictures_stay_behind() {
    let picture = json!({"type": "mediaSingle", "content": [
        {"type": "media", "attrs": {"type": "file", "id": "m", "collection": "", "alt": "boat.png"}}]});
    let words = json!({"type": "paragraph", "content": [{"type": "text", "text": "Look"}]});
    let mut editor = Editor::new(Some(&doc(json!([words, picture]))));
    let nodes = with_new_pictures(editor.nodes().to_vec(), &mut |id, name| {
        assert_eq!((id, name), ("m", "boat.png"));
        None
    });
    let brought = with_new_pictures(editor.nodes().to_vec(), &mut |_, _| Some("new".into()));
    editor = Editor::new(None);
    editor.act(Act::Paste(nodes), Instant::now());
    let name = json!({"type": "paragraph", "content": [{"type": "text", "text": "boat.png"}]});
    let expected = doc(json!([words, name]));
    assert!(
        same(&editor.document().unwrap(), &expected),
        "{:?}",
        editor.document()
    );
    let mut editor = Editor::new(None);
    editor.act(Act::Paste(brought), Instant::now());
    let there = editor.document().unwrap().to_string();
    assert!(there.contains(r#""id":"new""#), "{there}");
}

#[test]
fn nothing_written() {
    let text = |text: &str| {
        let mut editor = Editor::new(None);
        editor.act(typed(text), Instant::now());
        editor.is_empty()
    };
    assert!(text("") && text("  ") && !text(" x"));
    assert!(text("- ") && text("# ") && !text("- x"));
    let rule = Editor::new(Some(&doc(json!([{"type": "rule"}]))));
    assert!(!rule.is_empty());
}

#[test]
fn still_whole_in_the_editor() {
    let line =
        |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s", "localId": "l"},
        "content": [line("Shared")]});
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "s", "localId": "m"}});
    let mut editor = Editor::new(Some(&doc(json!([line("a"), source, copy]))));
    let keys: Vec<_> = editor.nodes()[1..].iter().map(Node::key).collect();
    for key in &keys {
        let [anchor, head] = [0, 1].map(|at| Spot { text: *key, at });
        editor.select(Selection { anchor, head });
        editor.act(typed("x"), Instant::now());
    }
    // Nothing got in the source, and the copy made way like every block that is one piece.
    let shown = editor.document().unwrap();
    assert_eq!(shown["content"][1], source);
    editor.act(Act::Remove(keys[0]), Instant::now());
    assert!(
        !editor
            .document()
            .unwrap()
            .to_string()
            .contains("bodiedSyncBlock")
    );
}

#[test]
fn unsync() {
    let line =
        |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "s", "localId": "m"}});
    let start = doc(json!([line("a"), copy, line("z")]));
    let list = json!({"type": "bulletList", "content": [
        {"type": "listItem", "content": [line("one")]}]});
    let source = Editor::new(Some(&doc(json!([line("Bring:"), list]))));
    let mut editor = Editor::new(Some(&start));
    let unsync = |node| Act::Unsync {
        node,
        content: source.nodes().to_vec(),
    };
    // Only a copy can.
    let first = editor.nodes()[0].key();
    editor.act(unsync(first), Instant::now());
    assert!(!editor.changed());
    let key = editor.nodes()[1].key();
    editor.act(unsync(key), Instant::now());
    let expected = doc(json!([line("a"), line("Bring:"), list, line("z")]));
    assert!(same(&editor.document().unwrap(), &expected));
    assert_eq!(editor.selection().head.text, editor.nodes()[1].key());
    assert!(editor.undo());
    assert_eq!(editor.document().unwrap(), start);
    // The source can be empty.
    let key = editor.nodes()[1].key();
    let content = Vec::new();
    editor.act(Act::Unsync { node: key, content }, Instant::now());
    let empty = json!({"type": "paragraph"});
    assert!(same(
        &editor.document().unwrap(),
        &doc(json!([line("a"), empty, line("z")]))
    ));
}

#[test]
fn source_stays_the_only_one() {
    let line =
        |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s", "localId": "l"},
        "content": [line("Shared"), line("too")]});
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "s", "localId": "m"}});
    let columns = json!({"type": "layoutSection", "content": [
        {"type": "layoutColumn", "attrs": {"width": 100}, "content": [source]}]});
    let editor = Editor::new(Some(&doc(json!([source, columns, copy]))));
    let copied = Copied {
        nodes: editor.nodes().to_vec(),
        ..Copied::default()
    };
    let columns = json!({"type": "layoutSection", "content": [
        {"type": "layoutColumn", "attrs": {"width": 100}, "content": [line("Shared"), line("too")]}]});
    let expected = doc(json!([line("Shared"), line("too"), columns, copy]));
    assert!(same(&copied.document(), &expected));
    let elsewhere = with_new_pictures(copied.nodes, &mut |_, _| None);
    assert_eq!(elsewhere.len(), 4);

    // In the same text a copy becomes normal text, and one that was cut goes back once.
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s", "localId": "l"},
        "content": [line("Shared")]});
    let now = Instant::now();
    let count = |editor: &Editor| {
        let text = editor.document().unwrap_or_default().to_string();
        let sources = text.matches("bodiedSyncBlock").count();
        (sources, text.matches("Shared").count())
    };
    let mut editor = Editor::new(Some(&doc(json!([source, line("")]))));
    let [block, below] = [0, 1].map(|at| editor.nodes()[at].key());
    let spot = |text, at| Spot { text, at };
    let all = Selection {
        anchor: spot(block, 0),
        head: spot(block, 1),
    };
    let end = Selection {
        anchor: spot(below, 0),
        head: spot(below, 0),
    };
    editor.select(all);
    let nodes = editor.copy().nodes;
    assert_eq!(nodes.len(), 1);
    editor.select(end);
    editor.act(Act::Paste(nodes.clone()), now);
    assert_eq!(count(&editor), (1, 2));
    assert!(editor.undo());
    assert_eq!(count(&editor), (1, 1));
    editor.select(all);
    editor.act(Act::Back(By::Letter), now);
    assert_eq!(count(&editor), (0, 0));
    editor.act(Act::Paste(nodes.clone()), now);
    assert_eq!(count(&editor), (1, 1));
    editor.act(Act::Paste(nodes), now);
    assert_eq!(count(&editor), (1, 2));
}
