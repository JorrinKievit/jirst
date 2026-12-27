//! A change as blocks to show: what was added and removed is in the text itself, with a mark on it.

use serde_json::{Value, json};

use super::{Change, Words};
use crate::adf::{Changed, content, kind, plain};

/// Which of the two texts to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
    /// What was removed stands before what came in its place.
    Both,
}

impl Side {
    fn has(self, what: Changed) -> bool {
        !matches!(
            (self, what),
            (Side::Old, Changed::Added) | (Side::New, Changed::Removed)
        )
    }
}

/// The blocks of a change. A whole block that came or went has no marks, because all of it is new
/// or gone: the screen says that beside it.
pub fn marked(change: &Change, side: Side) -> Vec<Value> {
    match change {
        Change::Same(it) => vec![it.clone()],
        Change::Added(it) if side.has(Changed::Added) => vec![it.clone()],
        Change::Removed(it) if side.has(Changed::Removed) => vec![it.clone()],
        Change::Added(_) | Change::Removed(_) => Vec::new(),
        Change::Changed { .. } => inside(change, side),
    }
}

fn inside(change: &Change, side: Side) -> Vec<Value> {
    let Change::Changed {
        from,
        to,
        words,
        inside: blocks,
        ..
    } = change
    else {
        return match change {
            Change::Added(it) if side.has(Changed::Added) => all_of(it, Changed::Added),
            Change::Removed(it) if side.has(Changed::Removed) => all_of(it, Changed::Removed),
            Change::Same(it) => vec![it.clone()],
            _ => Vec::new(),
        };
    };
    let mut node = if side == Side::Old { from } else { to }.clone();
    if !words.is_empty() {
        let words = joined(words);
        let parts = words.iter().flat_map(|it| match it {
            Words::Same(all) => all.clone(),
            Words::Added(all) => with_mark(all, Changed::Added, side),
            Words::Removed(all) => with_mark(all, Changed::Removed, side),
        });
        node["content"] = parts.collect();
        return vec![as_line(node)];
    }
    if !blocks.is_empty() {
        let all: Vec<_> = blocks.iter().flat_map(|it| inside(it, side)).collect();
        if all.is_empty() {
            return Vec::new();
        }
        node["content"] = all.into();
    }
    vec![node]
}

/// Several words in a row that became others read as one change, and not as one for each word.
fn joined(words: &[Words]) -> Vec<Words> {
    let mut out: Vec<Words> = Vec::new();
    let mut rest = words;
    while let Some((first, after)) = rest.split_first() {
        let is_space = |all: &[Value]| {
            let mut all = all.iter();
            all.all(|it| it["text"].as_str().is_some_and(|it| it.trim().is_empty()))
        };
        if let Words::Same(space) = first
            && is_space(space)
            && let [.., Words::Removed(_), Words::Added(_)] = &out[..]
            && let [Words::Removed(gone), Words::Added(new), left @ ..] = after
        {
            for (more, it) in [new, gone].into_iter().zip(out.iter_mut().rev()) {
                if let Words::Added(all) | Words::Removed(all) = it {
                    all.extend(space.iter().chain(more).cloned());
                }
            }
            rest = left;
            continue;
        }
        out.push(first.clone());
        rest = after;
    }
    out
}

/// Code has no marks, so it shows as a line with the look of code.
fn as_line(mut node: Value) -> Value {
    if kind(&node) != "codeBlock" {
        return node;
    }
    for text in node["content"].as_array_mut().into_iter().flatten() {
        add_mark(text, json!({"type": "code"}));
    }
    json!({"type": "paragraph", "content": node["content"]})
}

fn with_mark(all: &[Value], what: Changed, side: Side) -> Vec<Value> {
    if !side.has(what) {
        return Vec::new();
    }
    all.iter().map(|it| mark(it, what)).collect()
}

fn mark(node: &Value, what: Changed) -> Value {
    let mut out = match kind(node) {
        "text" => node.clone(),
        "hardBreak" => return node.clone(),
        // Only text has marks.
        _ => match said(node) {
            Some(text) => json!({"type": "text", "text": text}),
            None => return node.clone(),
        },
    };
    add_mark(&mut out, what.mark());
    out
}

fn add_mark(text: &mut Value, mark: Value) {
    match text["marks"].as_array_mut() {
        Some(marks) => marks.push(mark),
        None => text["marks"] = json!([mark]),
    }
}

fn said(node: &Value) -> Option<String> {
    let line = json!({"type": "doc", "content": [{"type": "paragraph", "content": [node]}]});
    let text = plain(&line).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// A block in another one that is all new or gone. What has no words gets a line that says so.
fn all_of(node: &Value, what: Changed) -> Vec<Value> {
    let has_words = crate::wiki::merge::tree::is_line(node);
    if has_words {
        let mut node = node.clone();
        let all = content(&node).iter().map(|it| mark(it, what)).collect();
        node["content"] = all;
        return vec![as_line(node)];
    }
    let holds = [
        "bulletList",
        "orderedList",
        "listItem",
        "taskList",
        "decisionList",
        "table",
        "tableRow",
        "tableCell",
        "tableHeader",
        "panel",
        "blockquote",
        "expand",
        "nestedExpand",
        "layoutSection",
        "layoutColumn",
        "bodiedExtension",
    ];
    if holds.contains(&kind(node)) && !content(node).is_empty() {
        let mut node = node.clone();
        let all = content(&node).iter().flat_map(|it| all_of(it, what));
        node["content"] = all.collect();
        return vec![node];
    }
    let word = match what {
        Changed::Added => "Added:",
        Changed::Removed => "Removed:",
    };
    let word = json!({"type": "text", "text": word, "marks": [what.mark()]});
    vec![
        json!({"type": "paragraph", "content": [word]}),
        node.clone(),
    ]
}

/// What a screen reader says about it: first what went, then what came.
pub fn spoken(change: &Change) -> String {
    let (mut gone, mut new, mut other) = (Vec::new(), Vec::new(), Vec::new());
    gather(change, &mut gone, &mut new, &mut other);
    let part = |name: &str, all: Vec<String>| {
        let all = all.join(", ");
        (!all.is_empty()).then(|| format!("{name}: {all}"))
    };
    let parts = [
        part("Removed", gone),
        part("Added", new),
        part("Changed", other),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(". ")
}

fn gather(change: &Change, gone: &mut Vec<String>, new: &mut Vec<String>, other: &mut Vec<String>) {
    match change {
        Change::Same(_) => {}
        Change::Added(it) => new.push(block_said(it)),
        Change::Removed(it) => gone.push(block_said(it)),
        Change::Changed {
            to,
            settings,
            words,
            inside,
            ..
        } => {
            let line = |all: &[Value]| {
                let doc =
                    json!({"type": "doc", "content": [{"type": "paragraph", "content": all}]});
                plain(&doc).trim().to_string()
            };
            for it in &joined(words) {
                match it {
                    Words::Same(_) => {}
                    Words::Added(all) => new.push(line(all)),
                    Words::Removed(all) => gone.push(line(all)),
                }
            }
            other.extend(settings.iter().map(|it| setting(kind(to), &it.name).into()));
            inside.iter().for_each(|it| gather(it, gone, new, other));
        }
    }
    [gone, new]
        .into_iter()
        .for_each(|it| it.retain(|it| !it.is_empty()));
}

/// The words of a block, or what it is.
fn block_said(node: &Value) -> String {
    let words = plain(&json!({"type": "doc", "content": [node]}));
    match words.trim() {
        "" => name(kind(node)).into(),
        words => words.into(),
    }
}

fn name(kind: &str) -> &'static str {
    match kind {
        "mediaSingle" | "mediaGroup" | "media" => "a picture or file",
        "extension" | "bodiedExtension" | "multiBodiedExtension" => "a macro",
        "rule" => "a line across the page",
        "blockCard" | "embedCard" => "a link",
        "table" => "an empty table",
        "paragraph" => "an empty line",
        _ => "a block without words",
    }
}

/// What else than words changed in it, in words and each once.
pub fn settings(change: &Change) -> Vec<&'static str> {
    let mut all = Vec::new();
    fn add(change: &Change, all: &mut Vec<&'static str>) {
        if let Change::Changed {
            to,
            settings,
            inside,
            ..
        } = change
        {
            for it in settings {
                let name = setting(kind(to), &it.name);
                if !all.contains(&name) {
                    all.push(name);
                }
            }
            inside.iter().for_each(|it| add(it, all));
        }
    }
    add(change, &mut all);
    all
}

fn setting(of: &str, name: &str) -> &'static str {
    match (of, name) {
        (_, "width" | "widthType" | "colwidth" | "height") => "the size",
        (_, "layout" | "marks") => "how it is placed",
        ("heading", "level") => "the level of the heading",
        ("panel", _) => "the kind of panel",
        ("codeBlock", "language") => "the language of the code",
        ("taskItem" | "blockTaskItem", "state") => "whether it is done",
        ("orderedList", "order") => "the first number",
        ("tableCell" | "tableHeader", "background") => "the colour of a cell",
        ("tableCell" | "tableHeader", _) => "which cells are one",
        ("table", _) => "how the table looks",
        ("media", "alt") => "the description of a picture",
        ("media", _) => "the file",
        ("extension" | "bodiedExtension" | "multiBodiedExtension", _) => {
            "the settings of the macro"
        }
        ("blockCard" | "embedCard", _) => "the address",
        ("expand" | "nestedExpand", "title") => "the title that opens it",
        _ => "a setting",
    }
}
