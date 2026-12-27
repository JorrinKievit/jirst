//! Made-up documents, and made-up acts on them.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{super::*, schema};
use crate::adf::{Align, Width};

/// Always the same numbers for the same seed.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % end.max(1)
    }

    fn one_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }
}

const WORDS: [&str; 12] = [
    "one",
    " ",
    "two words",
    "**",
    "`x",
    "é",
    "👨‍👩‍👧",
    "e\u{301}",
    ":smile",
    "日本",
    "[x](www.a.nl",
    "-",
];

/// `odd`: with kinds and attributes that nobody knows. Otherwise Jira would take it.
pub fn document(random: &mut Random, odd: bool) -> Value {
    let content = blocks(random, Place::Document, 0, odd);
    let mut document = json!({"type": "doc", "version": 1, "content": content});
    if odd && random.one_in(5) {
        document["odd"] = 1.into();
    }
    document
}

fn blocks(random: &mut Random, place: Place, depth: usize, odd: bool) -> Vec<Value> {
    let count = random.below(if depth == 0 { 6 } else { 3 }) + 1;
    (0..count)
        .map(|_| block(random, place, depth, odd))
        .collect()
}

fn block(random: &mut Random, place: Place, depth: usize, odd: bool) -> Value {
    const SIMPLE: [&str; 9] = [
        "paragraph",
        "paragraph",
        "paragraph",
        "heading",
        "codeBlock",
        "rule",
        "mediaSingle",
        "extension",
        "blockCard",
    ];
    const HOLDERS: [&str; 8] = [
        "bulletList",
        "orderedList",
        "taskList",
        "decisionList",
        "blockquote",
        "panel",
        "expand",
        "table",
    ];
    if odd && random.one_in(12) {
        return json!({"type": "hologram", "attrs": {"a": [1, null]}, "content": [{"type": "x"}]});
    }
    let mut kind = if depth < 5 && random.one_in(2) {
        random.pick(&HOLDERS)
    } else {
        random.pick(&SIMPLE)
    };
    if matches!(place, Place::Document | Place::Column) && random.one_in(8) {
        kind = random.pick(&[
            "syncBlock",
            "layoutSection",
            "layoutSection",
            "bodiedExtension",
        ]);
    }
    if !place.takes(kind) {
        kind = "paragraph";
    }
    let inside = |kind: &Holder| kind.inside(place).unwrap();
    let id = format!("id-{}", random.below(1000));
    let mut node = match kind {
        "paragraph" => json!({"type": kind, "content": line(random, odd)}),
        "heading" => {
            json!({"type": kind, "attrs": {"level": random.below(6) + 1}, "content": line(random, odd)})
        }
        "codeBlock" => {
            let words = random.pick(&["x\n  y", "fn main() {}", "- a"]);
            json!({"type": kind, "attrs": {"language": "rust"}, "content": [{"type": "text", "text": words}]})
        }
        "mediaSingle" => json!({"type": kind, "attrs": {"layout": "center"}, "content": [
            {"type": "media", "attrs": {"type": "file", "id": id, "collection": ""}}]}),
        "blockCard" => json!({"type": kind, "attrs": {"url": "https://example.com"}}),
        "syncBlock" => json!({"type": kind, "attrs": {"resourceId": id, "localId": id}}),
        "extension" => {
            json!({"type": kind, "attrs": {"extensionKey": id, "extensionType": "com.example"}})
        }
        "bodiedExtension" => json!({"type": kind,
            "attrs": {"extensionKey": id, "extensionType": "com.example"},
            "content": blocks(random, Place::Macro, depth + 1, odd)}),
        "layoutSection" => {
            let columns: Vec<_> = (0..random.below(5) + 1)
                .map(|_| {
                    let content = blocks(random, Place::Column, depth + 2, odd);
                    json!({"type": "layoutColumn", "attrs": {"width": 20}, "content": content})
                })
                .collect();
            json!({"type": kind, "content": columns})
        }
        "bulletList" | "orderedList" => {
            let items: Vec<_> = (0..random.below(3) + 1)
                .map(|_| {
                    let content = blocks(random, Place::Item, depth + 1, odd);
                    json!({"type": "listItem", "content": content})
                })
                .collect();
            let mut list = json!({"type": kind, "content": items});
            if kind == "orderedList" && random.one_in(2) {
                list["attrs"] = json!({"order": random.below(9)});
            }
            list
        }
        "taskList" => tasks(random, 0, odd),
        "decisionList" => json!({"type": kind, "attrs": {"localId": id}, "content": [
            {"type": "decisionItem", "attrs": {"localId": id, "state": "DECIDED"}, "content": line(random, odd)}]}),
        "blockquote" => {
            json!({"type": kind, "content": blocks(random, Place::Quote, depth + 1, odd)})
        }
        "panel" => {
            json!({"type": kind, "attrs": {"panelType": random.pick(&["info", "note", "error"])},
            "content": blocks(random, Place::Panel, depth + 1, odd)})
        }
        "expand" => {
            let place = inside(&Holder::Expand {
                title: String::new(),
            });
            let kind = if place == Place::Expand {
                "expand"
            } else {
                "nestedExpand"
            };
            json!({"type": kind, "attrs": {"title": random.pick(&["", "More"])},
                "content": blocks(random, place, depth + 1, odd)})
        }
        "table" => table(random, depth, odd),
        kind => json!({"type": kind}),
    };
    if place == Place::Document && matches!(kind, "paragraph" | "heading") && random.one_in(6) {
        node["marks"] = json!([{"type": "alignment", "attrs": {"align": "center"}}]);
    }
    if odd && random.one_in(4) {
        if node["attrs"].is_null() {
            node["attrs"] = json!({});
        }
        node["attrs"]["localId"] = id.into();
        node["attrs"]["odd"] = json!({"x": [random.below(9)]});
    }
    node
}

fn tasks(random: &mut Random, depth: usize, odd: bool) -> Value {
    let mut content = Vec::new();
    for i in 0..random.below(3) + 1 {
        let id = format!("t-{i}");
        let state = random.pick(&["TODO", "DONE"]);
        content.push(
            json!({"type": "taskItem", "attrs": {"localId": id, "state": state},
            "content": line(random, odd)}),
        );
        if depth < 3 && random.one_in(4) {
            content.push(tasks(random, depth + 1, odd));
        }
    }
    json!({"type": "taskList", "attrs": {"localId": "list"}, "content": content})
}

/// With cells over several rows and columns that fit together.
fn table(random: &mut Random, depth: usize, odd: bool) -> Value {
    let (rows, columns) = (random.below(4) + 1, random.below(4) + 1);
    let mut taken = vec![vec![false; columns]; rows];
    let mut content = Vec::new();
    for row in 0..rows {
        let mut cells = Vec::new();
        for column in 0..columns {
            if taken[row][column] {
                continue;
            }
            let mut wide = 1;
            while column + wide < columns && !taken[row][column + wide] && random.one_in(4) {
                wide += 1;
            }
            let mut high = 1;
            while row + high < rows && random.one_in(5) {
                high += 1;
            }
            for row in &mut taken[row..row + high] {
                row[column..column + wide].fill(true);
            }
            let mut attrs = json!({});
            if wide > 1 {
                attrs["colspan"] = wide.into();
                attrs["colwidth"] = vec![100; wide].into();
            }
            if high > 1 {
                attrs["rowspan"] = high.into();
            }
            let kind = if row == 0 { "tableHeader" } else { "tableCell" };
            let content = blocks(random, Place::Cell, depth + 2, odd);
            cells.push(json!({"type": kind, "attrs": attrs, "content": content}));
        }
        content.push(json!({"type": "tableRow", "content": cells}));
    }
    json!({"type": "table", "attrs": {"layout": "default"}, "content": content})
}

fn line(random: &mut Random, odd: bool) -> Vec<Value> {
    let count = random.below(5);
    (0..count).map(|_| inline(random, odd)).collect()
}

fn inline(random: &mut Random, odd: bool) -> Value {
    if odd && random.one_in(10) {
        return json!({"type": "sparkle", "attrs": {"x": 1}});
    }
    match random.below(12) {
        0 => json!({"type": "hardBreak"}),
        1 => json!({"type": "mention", "attrs": {"id": "70121:abc", "text": "@Kim"}}),
        2 => json!({"type": "date", "attrs": {"timestamp": "1766534400000"}}),
        3 => json!({"type": "status", "attrs": {"text": "READY", "color": "green"}}),
        4 => {
            json!({"type": "inlineExtension", "attrs": {"extensionKey": "k", "extensionType": "t"}})
        }
        5 => json!({"type": "inlineCard", "attrs": {"url": "https://example.com"}}),
        _ => {
            let text = random.pick(&WORDS);
            let marks = match random.below(8) {
                0 => json!([{"type": "strong"}, {"type": "em"}]),
                1 => json!([{"type": "code"}]),
                2 => json!([{"type": "link", "attrs": {"href": "https://example.com"}}]),
                3 => json!([{"type": "textColor", "attrs": {"color": "#ff5630"}}]),
                4 if odd => json!([{"type": "sparkle"}]),
                4 | 5 => {
                    let id = random.below(4).to_string();
                    json!([{"type": "annotation",
                        "attrs": {"id": id, "annotationType": "inlineComment"}}])
                }
                _ => return json!({"type": "text", "text": text}),
            };
            json!({"type": "text", "text": text, "marks": marks})
        }
    }
}

fn act(random: &mut Random, editor: &Editor) -> Act {
    let by = random.pick(&[By::Letter, By::Letter, By::Word, By::Line]);
    let panel = random.pick(&[PanelKind::Info, PanelKind::Error]);
    let key = {
        let mut nodes = editor.nodes();
        loop {
            let node = &nodes[random.below(nodes.len())];
            if node.children().is_empty() || random.one_in(3) {
                break node.key();
            }
            nodes = node.children();
        }
    };
    let kinds = [
        TextKind::Paragraph,
        TextKind::Heading(2),
        TextKind::Code { language: None },
        TextKind::Task { done: false },
        TextKind::Decision,
    ];
    let holders = [
        Holder::Bullets,
        Holder::Numbers { first: 3 },
        Holder::Tasks,
        Holder::Decisions,
        Holder::Quote,
        Holder::Panel(panel.clone()),
        Holder::Expand { title: "T".into() },
        Holder::Table,
    ];
    let marks = [
        Mark::Bold,
        Mark::Code,
        Mark::Sub,
        Mark::Sup,
        Mark::Colour(Some("#ff5630".into())),
        Mark::Colour(None),
    ];
    let tables = [
        TableAct::RowAbove,
        TableAct::RowBelow,
        TableAct::ColumnLeft,
        TableAct::ColumnRight,
        TableAct::DeleteRow,
        TableAct::DeleteColumn,
        TableAct::HeaderRow,
        TableAct::HeaderColumn,
        TableAct::DeleteTable,
    ];
    let signs = [
        "*", "`", "-", " ", ")", ":", "#", "x", "\n", "1. ", "👍", "\u{301}",
    ];
    match random.below(34) {
        0..=5 => Act::Type(random.pick(&signs).into()),
        6 => Act::Type(random.pick(&WORDS).into()),
        7 => Act::Compose {
            text: random
                .pick(&["", "x", "に", "\u{301}", "\u{200d}💻", "🇳"])
                .into(),
            replaces: random.one_in(3).then(|| {
                let start = random.below(9);
                start..start + random.below(4)
            }),
        },
        8 | 9 => Act::Enter,
        10 => Act::LineBreak,
        11 | 12 => Act::Back(by),
        13 | 14 => Act::Forward(by),
        15 => Act::Mark(random.pick(&marks)),
        16 => Act::Link(random.one_in(2).then(|| "https://example.com".into())),
        17 => Act::Kind(random.pick(&kinds)),
        18 | 19 => Act::Wrap(random.pick(&holders).into()),
        20 => Act::Wrap(None),
        21 => Act::Indent,
        22 => Act::Outdent,
        23 => Act::ClearFormatting,
        24 => Act::Insert(random.pick(&[
            Inline::Emoji("😄".into()),
            Inline::Break,
            Inline::Link {
                url: "https://example.com".into(),
            },
        ])),
        25 => Act::InsertBlock(match random.below(8) {
            0 => NewBlock::Table {
                rows: 2,
                columns: 2,
            },
            1 => NewBlock::Panel(panel),
            2 => NewBlock::Expand,
            3 => NewBlock::Rule,
            4 => NewBlock::Picture {
                media: "id".into(),
                name: "a.png".into(),
                width: 40,
                height: 30,
            },
            5 => NewBlock::Layout(vec![100. / 3.; random.below(5) + 1]),
            6 => NewBlock::Macro {
                attrs: json!({"extensionType": "com.example", "extensionKey": "new"}),
                body: random.one_in(2),
            },
            _ => NewBlock::Code,
        }),
        26 | 27 => {
            let document = document(random, false);
            Act::Paste(Editor::new(Some(&document)).nodes().to_vec())
        }
        28 => Act::Check(key),
        29 => Act::Table(random.pick(&tables)),
        30 => Act::Remove(key),
        31 => Act::PastePlain(random.pick(&["a\n\n**b**", "\n", "c\nd"]).into()),
        32 => Act::Title(key, random.pick(&["", "Other"]).into()),
        _ => Act::Leave {
            below: random.one_in(2),
        },
    }
}

/// The keys of a block and maybe the ones after it.
fn some_blocks(random: &mut Random, editor: &Editor) -> Vec<u64> {
    let mut nodes = editor.nodes();
    loop {
        let at = random.below(nodes.len());
        let node = &nodes[at];
        if node.children().is_empty() || random.one_in(3) {
            let end = (at + 1 + random.below(3)).min(nodes.len());
            return nodes[at..end].iter().map(Node::key).collect();
        }
        nodes = node.children();
    }
}

fn tables(nodes: &[Node]) -> usize {
    let one = |node: &Node| usize::from(node.name() == "table") + tables(node.children());
    nodes.iter().map(one).sum()
}

fn macros(nodes: &[Node]) -> Vec<u64> {
    let of_node = |node: &Node| {
        let is_macro = matches!(node.name(), "extension" | "bodiedExtension");
        let mut out = macros(node.children());
        out.extend(is_macro.then(|| node.key()));
        out
    };
    nodes.iter().flat_map(of_node).collect()
}

/// What isn't an act. Gives its name, and whether every letter has to be there after it.
fn change(random: &mut Random, editor: &mut Editor) -> (String, bool, Result<(), Refused>) {
    let blocks = some_blocks(random, editor);
    let near = some_blocks(random, editor)[0];
    let widths = vec![100. / 3.; random.below(5) + 1];
    let on = random.one_in(2);
    let find = Find {
        words: random.pick(&["o", "TWO", "-", "\u{301}"]).into(),
        ..Find::default()
    };
    let to = [
        To::Up,
        To::Down,
        To::Before(near),
        To::After(near),
        To::LeftOf(near),
        To::RightOf(near),
    ];
    let turns = [
        Turn::Text(TextKind::Paragraph),
        Turn::Text(TextKind::Heading(3)),
        Turn::Text(TextKind::Code { language: None }),
        Turn::Into(Holder::Bullets),
        Turn::Into(Holder::Numbers { first: 1 }),
        Turn::Into(Holder::Tasks),
        Turn::Into(Holder::Decisions),
        Turn::Into(Holder::Quote),
        Turn::Into(Holder::Panel(PanelKind::Note)),
        Turn::Into(Holder::Expand {
            title: String::new(),
        }),
    ];
    let excerpt = json!({"extensionType": "com.example", "extensionKey": "excerpt"});
    let columns = editor.nodes().iter().find_map(|node| match node {
        Node::Holder(it) if it.kind == Holder::Table => Some((it.key, Grid::of(it).columns)),
        _ => None,
    });
    let (name, keeps, result) = match random.below(26) {
        0 | 1 => ("set_layout", true, editor.set_layout(&widths)),
        2 => ("add_column", true, editor.add_column(on)),
        3 => ("remove_column", true, editor.remove_column()),
        4 => {
            let align = random.pick(&[Align::Start, Align::Center, Align::End]);
            ("set_align", true, editor.set_align(align))
        }
        5 | 6 => ("indent", true, editor.indent(on)),
        7 => ("set_small", true, editor.set_small(on)),
        8 => {
            let width = random.pick(&[Width::Text, Width::Wide, Width::Full]);
            ("set_width", true, editor.set_width(near, width, None))
        }
        9 => ("wrap_in_macro", true, editor.wrap_in_macro(excerpt)),
        10 => ("unwrap", true, editor.unwrap(near)),
        11 | 12 => {
            let to = random.pick(&to);
            ("move_block", true, editor.move_block(&blocks, to))
        }
        13 => ("copy_block", false, editor.copy_block(&blocks)),
        14 | 15 => {
            let turn = random.pick(&turns);
            // A title goes when an expand gets another one.
            let keeps = !matches!(turn, Turn::Into(Holder::Expand { .. }));
            ("turn_into", keeps, editor.turn_into(&blocks, turn))
        }
        16 => {
            editor.replace_all(&find, random.pick(&["", "x", "日本"]));
            ("replace_all", false, Ok(()))
        }
        17 => match random.below(3) {
            0 => ("merge_cells", true, editor.merge_cells()),
            1 => ("split_cell", true, editor.split_cell()),
            _ => ("sort_rows", true, editor.sort_rows(on)),
        },
        18 => {
            let hit = editor.find(&find).into_iter().next();
            let result =
                hit.map(|hit| editor.replace(&hit, &find, random.pick(&["", "x", "日本"])));
            ("replace", false, result.unwrap_or(Ok(())))
        }
        19 => {
            let macros = macros(editor.nodes());
            let at = Spot {
                text: if macros.is_empty() {
                    near
                } else {
                    random.pick(&macros)
                },
                at: 0,
            };
            let result =
                editor.set_macro(at, json!({"depth": random.below(9)}), random.below(2) == 0);
            ("set_macro", true, result)
        }
        20 => (
            "set_cell_colour",
            true,
            editor.set_cell_colour(on.then_some("#deebff")),
        ),
        21 | 22 => {
            let acts = [
                TableAct::CopyRow,
                TableAct::CopyColumn,
                TableAct::RowUp,
                TableAct::RowDown,
                TableAct::ColumnBack,
                TableAct::ColumnOn,
                TableAct::Numbered,
                TableAct::Fixed,
            ];
            let act = random.pick(&acts);
            let is_copy = matches!(act, TableAct::CopyRow | TableAct::CopyColumn);
            ("table_act", !is_copy, editor.table_act(act))
        }
        23 => {
            let (key, columns) = columns.unwrap_or((near, 1));
            let from = random.below(columns.max(1));
            let to = random.below(columns + 1);
            let lines = Lines::Columns(from..from + 1);
            ("move_lines", true, editor.move_lines(key, lines, to))
        }
        24 => {
            // Over whatever is selected, also half a table.
            let source = document(random, false);
            let content = adf::content(&source);
            let table = content.iter().find(|it| it["type"] == "table").cloned();
            let nodes = Node::read_all(table.as_slice());
            editor.act(Act::Paste(nodes), Instant::now());
            ("copy_block", false, Ok(()))
        }
        _ => {
            let (key, columns) = columns.unwrap_or((near, 1));
            let widths: Vec<f32> = (0..columns).map(|at| at as f32 * 40.).collect();
            ("set_widths", true, editor.set_widths(key, &widths))
        }
    };
    (name.into(), keeps, result)
}

fn spot(random: &mut Random, editor: &Editor) -> Spot {
    let mut nodes = editor.nodes();
    loop {
        let node = &nodes[random.below(nodes.len())];
        if node.children().is_empty() {
            return Spot {
                text: node.key(),
                at: random.below(12),
            };
        }
        nodes = node.children();
    }
}

fn json(nodes: &[Node]) -> Vec<Value> {
    nodes.iter().map(Node::json).collect()
}

/// All text in a document, without spaces.
fn words(node: &Value) -> String {
    let title = node["attrs"]["title"].as_str().unwrap_or_default();
    let mut out: String = match node["type"].as_str() {
        Some("expand" | "nestedExpand") => title.into(),
        Some("text") => node["text"].as_str().unwrap_or_default().into(),
        Some("mention" | "status" | "date" | "emoji" | "inlineCard" | "blockCard") => {
            adf::plain(&json!({"content": [node]}))
        }
        _ => String::new(),
    };
    out.extend(adf::content(node).iter().map(words));
    out.retain(|c| !c.is_whitespace());
    out
}

/// For when one of them goes wrong.
fn act_name(act: &Act) -> String {
    match act {
        Act::Wrap(holder) => format!("Wrap {holder:?}"),
        Act::Kind(kind) => format!("Kind {kind:?}"),
        Act::Table(act) => format!("{act:?}"),
        Act::Indent => "Indent".into(),
        Act::Outdent => "Outdent".into(),
        Act::Enter => "Enter".into(),
        Act::Mark(_) | Act::ClearFormatting => "Marks".into(),
        Act::InsertBlock(_) => "InsertBlock".into(),
        Act::Leave { below } => format!("Leave {below}"),
        _ => "another act".into(),
    }
}

fn is_whole(line: &str, at: usize) -> bool {
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at, line.len(), true);
    cursor.is_boundary(line, 0).unwrap()
        || line[..at].ends_with(ATOM)
        || line[at..].starts_with(ATOM)
}

/// Does random acts on random documents, and checks everything after each of them.
pub fn many_acts(seed: u64, acts: usize) {
    let mut random = Random::new(seed + 100);
    let mut now = Instant::now();
    let mut done = 0;
    while done < acts {
        let document = document(&mut random, false);
        schema::check(&document);
        let mut editor = Editor::new(Some(&document));
        for _ in 0..40 {
            if random.one_in(3) {
                let head = spot(&mut random, &editor);
                let anchor = if random.one_in(2) {
                    head
                } else {
                    spot(&mut random, &editor)
                };
                editor.select(Selection { anchor, head });
            }
            now += Duration::from_millis(random.below(900) as u64);
            let before = (editor.nodes.clone(), editor.selection);
            let act = act(&mut random, &editor);
            let steps = editor.history_len();
            let name = act_name(&act);
            let shown = super::show(&editor);
            let tables_before = tables(&editor.nodes);
            let mut keeps_tables = matches!(act, Act::Wrap(_) | Act::Kind(_));
            let words_before = words(&json!({"content": json(&editor.nodes)}));
            let is_caret = editor.selection.anchor == editor.selection.head;
            let keeps = match &act {
                // This one brings its own title.
                Act::Wrap(Some(Holder::Expand { .. })) => false,
                Act::Mark(_) | Act::Kind(_) | Act::Wrap(_) | Act::Indent | Act::Outdent => true,
                Act::ClearFormatting | Act::Check(_) | Act::Leave { .. } => true,
                Act::Table(act) => !matches!(
                    act,
                    TableAct::DeleteRow | TableAct::DeleteColumn | TableAct::DeleteTable
                ),
                // A picture has a name.
                Act::InsertBlock(NewBlock::Picture { .. }) => false,
                Act::Enter | Act::LineBreak | Act::InsertBlock(_) => is_caret,
                _ => false,
            };
            let mut is_typing = matches!(act, Act::Type(_) | Act::Compose { .. });
            let (mut name, mut keeps) = (name, keeps);
            // Some of these put blocks in another order.
            let mut in_order = true;
            if random.one_in(3) {
                let result;
                (name, keeps, result) = change(&mut random, &mut editor);
                (is_typing, in_order) = (false, false);
                keeps_tables = name != "copy_block";
                if result.is_err() {
                    assert_eq!(json(&editor.nodes), json(&before.0), "{name}");
                    assert_eq!((editor.selection, editor.history_len()), (before.1, steps));
                }
            } else {
                editor.act(act, now);
            }
            done += 1;
            let after = editor.as_document(&editor.nodes);
            assert!(
                schema::is_fine(&after),
                "{name}\n{shown}\n{}",
                super::show(&editor)
            );
            let is_known = |block: &adf::Block| !matches!(block, adf::Block::Unknown { .. });
            assert!(adf::read(&after).iter().all(is_known), "{after:#}");
            for spot in [editor.selection.anchor, editor.selection.head] {
                let path = editor.path(spot.text).expect("the caret is somewhere");
                match editor.node(&path) {
                    Some(Node::Text(it)) => assert!(is_whole(&it.line.text, spot.at)),
                    Some(Node::Whole(_)) => assert!(spot.at <= 1),
                    _ => panic!("the caret isn't in a text"),
                }
            }
            // Undo gives back exactly what was there.
            if !is_typing && editor.history_len() == steps + 1 && random.one_in(4) {
                editor.undo();
                assert_eq!(json(&editor.nodes), json(&before.0));
                editor.redo();
                assert_eq!(editor.as_document(&editor.nodes), after);
            }
            assert!(
                !keeps_tables || tables(&editor.nodes) == tables_before,
                "{name}: a table fell apart\n{shown}\n{}",
                super::show(&editor)
            );
            let letters = |words: String| {
                let mut all: Vec<char> = words.chars().collect();
                if !in_order {
                    all.sort();
                }
                all.into_iter().collect::<String>()
            };
            let (words_before, words) = (letters(words_before), letters(words(&after)));
            assert!(
                !keeps || words == words_before,
                "{name}\n{words_before}\n{words}\n{shown}\n{}",
                super::show(&editor)
            );
        }
        while editor.undo() {}
        assert!(!editor.changed());
        assert_eq!(editor.take_lost(), None);
        assert_eq!(editor.as_document(&editor.nodes), document);
    }
}
