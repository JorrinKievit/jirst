//! Edits the description of a work item on the test site and compares what Jira gives back.
//! First one letter in what is there, then a text with one of everything the editor makes, and each template.
//!
//! cargo run -p jirst-core --example try_editor -- BTHR-8

use std::{env, error::Error, process::Command, time::Instant};

use chrono::NaiveDate;
use jirst_core::{
    adf::{self, Inline, PanelKind},
    editor::{
        Act, By, Editor, Holder, Mark, NewBlock, Node, Selection, Spot, TableAct, TextKind,
        read_paste,
    },
    templates::{Template, built_in},
};
use serde_json::{Value, json};

type Failure = Box<dyn Error>;

fn main() -> Result<(), Failure> {
    let key = env::args().nth(1).ok_or("Which work item?")?;
    let before = description(&key)?;
    let mut editor = Editor::new(Some(&before));
    let spot = first_text(editor.nodes()).ok_or("It needs a description with some text")?;
    editor.select(Selection {
        anchor: spot,
        head: spot,
    });
    editor.act(Act::Type("x".into()), Instant::now());
    send(&key, "one letter", &editor)?;
    send(&key, "one of everything", &everything())?;
    for Template { name, document } in built_in() {
        send(&key, &name, &Editor::new(Some(&document)))?;
    }
    Ok(())
}

fn send(key: &str, what: &str, editor: &Editor) -> Result<(), Failure> {
    let ours = editor.document().ok_or("The document is empty")?;
    let body = json!({"fields": {"description": ours}}).to_string();
    jira("PUT", &format!("/rest/api/3/issue/{key}"), Some(&body))?;
    let theirs = description(key)?;
    if adf::same(&ours, &theirs) {
        println!("{what}: equal");
        return Ok(());
    }
    let (ours, theirs) = (adf_blocks(&ours), adf_blocks(&theirs));
    for (ours, theirs) in ours.iter().zip(&theirs).filter(|(a, b)| a != b) {
        println!("we sent {ours}\nand got {theirs}\n");
    }
    Err(format!("{what}: Jira changed it").into())
}

fn adf_blocks(document: &Value) -> Vec<String> {
    let content = document["content"].as_array().into_iter().flatten();
    content.map(Value::to_string).collect()
}

fn description(key: &str) -> Result<Value, Failure> {
    let answer = jira(
        "GET",
        &format!("/rest/api/3/issue/{key}?fields=description"),
        None,
    )?;
    let mut answer: Value = serde_json::from_str(&answer)?;
    Ok(answer["fields"]["description"].take())
}

fn jira(method: &str, path: &str, body: Option<&str>) -> Result<String, Failure> {
    let mut command = Command::new("scripts/test-jira.sh");
    let output = command.args([method, path]).args(body).output()?;
    let text = String::from_utf8(output.stdout)?;
    if !output.status.success() {
        return Err(format!("{method} {path} failed: {text}").into());
    }
    Ok(text)
}

fn first_text(nodes: &[Node]) -> Option<Spot> {
    nodes.iter().find_map(|node| match node {
        Node::Text(it) if !it.line.is_empty() => Some(Spot {
            text: it.key,
            at: 0,
        }),
        node => first_text(node.children()),
    })
}

fn everything() -> Editor {
    let mut editor = Editor::new(None);
    let mut act = |act| editor.act(act, Instant::now());
    let mut letters = |text: &str| {
        for c in text.chars() {
            act(match c {
                '\n' => Act::Enter,
                c => Act::Type(c.into()),
            });
        }
    };
    letters("## Title\n**bold** *italic* ~~strike~~ `code` [link](www.atlassian.com) :smile: \n");
    letters("see https://example.com now\n> quote\n\n3. three\nfour\n\n- bullet\nnext");
    act(Act::Indent);
    for inline in [
        Inline::Break,
        Inline::Emoji("👨‍👩‍👧".into()),
        Inline::Date(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap_or_default()),
        Inline::Status {
            text: "Ready".into(),
            colour: "green".into(),
        },
        Inline::Link {
            url: "https://example.atlassian.net/browse/BTHR-1".into(),
        },
    ] {
        act(Act::Insert(inline));
    }
    act(Act::Leave { below: true });
    for mark in [
        Mark::Underline,
        Mark::Sub,
        Mark::Colour(Some("#ff5630".into())),
        Mark::Background(Some("#fedec8".into())),
    ] {
        act(Act::Mark(mark));
    }
    act(Act::Type("marks".into()));
    act(Act::Enter);
    act(Act::ClearFormatting);
    act(Act::Wrap(Some(Holder::Tasks)));
    act(Act::Type("task".into()));
    act(Act::Enter);
    act(Act::Type("below".into()));
    act(Act::Indent);
    act(Act::Leave { below: true });
    act(Act::Kind(TextKind::Decision));
    act(Act::Type("decided".into()));
    act(Act::Leave { below: true });
    act(Act::InsertBlock(NewBlock::Code));
    act(Act::Kind(TextKind::Code {
        language: Some("rust".into()),
    }));
    act(Act::Type("fn main() {}\n// two".into()));
    act(Act::Leave { below: true });
    act(Act::InsertBlock(NewBlock::Rule));
    act(Act::InsertBlock(NewBlock::Panel(PanelKind::Warning)));
    act(Act::Type("panel".into()));
    act(Act::Leave { below: true });
    act(Act::InsertBlock(NewBlock::Panel(PanelKind::Custom {
        icon: Some("🚀".into()),
        colour: Some("#deebff".into()),
    })));
    act(Act::Type("custom".into()));
    act(Act::Leave { below: true });
    act(Act::InsertBlock(NewBlock::Expand));
    act(Act::Type("hidden".into()));
    act(Act::Leave { below: true });
    act(Act::InsertBlock(NewBlock::Table {
        rows: 3,
        columns: 3,
    }));
    act(Act::Table(TableAct::HeaderColumn));
    act(Act::Table(TableAct::RowBelow));
    act(Act::Table(TableAct::DeleteColumn));
    // An expand and a list in a cell.
    act(Act::InsertBlock(NewBlock::Expand));
    act(Act::Wrap(Some(Holder::Bullets)));
    act(Act::Type("in a cell".into()));
    act(Act::Leave { below: true });
    act(Act::Paste(read_paste(
        "x",
        Some("<table><tr><td rowspan=2>a<td colspan=2>b<tr><td>c<td>d</table>"),
    )));
    act(Act::Leave { below: true });
    for c in "![a picture](https://example.com/x.png)".chars() {
        act(Act::Type(c.into()));
    }
    act(Act::Type("the end".into()));
    act(Act::Back(By::Word));
    editor
}
