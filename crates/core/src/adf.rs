//! Rich text as Jira keeps it: the Atlassian Document Format.

pub(crate) mod markdown;
pub(crate) mod synced;

use chrono::{DateTime, NaiveDate};
use serde_json::{Value, json};

pub(crate) use self::markdown::from_pasted;
pub use self::markdown::{from_markdown, to_markdown};

// Debug only in tests, so Jira content can't end up in a log.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        text: Vec<Inline>,
    },
    List {
        /// The first number. `None` gives bullets.
        first: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Tasks(Vec<Task>),
    Decisions(Vec<Vec<Inline>>),
    Code {
        language: Option<String>,
        text: String,
    },
    Quote(Vec<Block>),
    Panel {
        kind: PanelKind,
        blocks: Vec<Block>,
    },
    Expand {
        title: String,
        blocks: Vec<Block>,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        /// Jira shows a column with row numbers in front.
        numbered: bool,
    },
    Media(Vec<Media>),
    Rule,
    /// A text that several work items share.
    Synced {
        id: String,
        /// `None` for a copy, whose content is elsewhere.
        blocks: Option<Vec<Block>>,
    },
    /// Something Jirst can't show. `kind` is Jira's name for it.
    Unknown {
        kind: String,
    },
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum PanelKind {
    Info,
    Note,
    Tip,
    Warning,
    Error,
    Success,
    Custom {
        icon: Option<String>,
        colour: Option<String>,
    },
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Task {
    pub done: bool,
    pub text: Vec<Inline>,
    pub depth: u8,
    /// Which task of the document it is, for [`tick`].
    pub at: usize,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Cell {
    pub header: bool,
    pub columns: u16,
    pub rows: u16,
    pub blocks: Vec<Block>,
}

/// A picture or file: `media_id` for one in Jira, `url` for one on another site.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Media {
    pub media_id: Option<String>,
    pub url: Option<String>,
    pub name: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Where a click on the picture goes.
    pub link: Option<String>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Inline {
    Text {
        text: String,
        marks: Marks,
    },
    Break,
    /// `name` as Jira gives it, with the `@`. Empty when Jira leaves it out.
    Mention {
        id: String,
        name: String,
    },
    Emoji(String),
    Date(NaiveDate),
    Status {
        text: String,
        colour: String,
    },
    /// A link that Jira shows as a card with the title of the page.
    Link {
        url: String,
    },
    Media(Media),
    Unknown {
        kind: String,
    },
}

#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub sub: bool,
    pub sup: bool,
    pub colour: Option<String>,
    pub background: Option<String>,
    pub link: Option<String>,
}

/// A document as blocks to draw. Whatever Jirst doesn't know becomes `Unknown`.
pub fn read(document: &Value) -> Vec<Block> {
    if !has_task(document) {
        return blocks(document);
    }
    // Counted before reading, because reading skips tasks inside what Jirst can't show.
    let mut numbered = document.clone();
    let mut next = 0;
    each_task(&mut numbered, &mut |task| {
        task["attrs"][NUMBER] = json!(next);
        next += 1;
    });
    blocks(&numbered)
}

/// Only while a document is being read, so Jira never gets it.
const NUMBER: &str = "jirst.number";

/// Whether this is one that can be ticked. Something else than attributes there is a mistake.
fn is_task(node: &Value) -> bool {
    let has_place = matches!(node["attrs"], Value::Object(_) | Value::Null);
    matches!(kind(node), "taskItem" | "blockTaskItem") && has_place
}

fn has_task(node: &Value) -> bool {
    is_task(node) || content(node).iter().any(has_task)
}

fn each_task(node: &mut Value, act: &mut impl FnMut(&mut Value)) {
    if is_task(node) {
        act(node);
    }
    if let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) {
        content.iter_mut().for_each(|node| each_task(node, act));
    }
}

/// The document with task [`Task::at`] ticked, or not ticked any more. `None` when it isn't there.
pub fn tick(document: &Value, at: usize) -> Option<Value> {
    let mut document = document.clone();
    let (mut next, mut found) = (0, false);
    each_task(&mut document, &mut |task| {
        if next == at {
            let done = task["attrs"]["state"] == "DONE";
            task["attrs"]["state"] = json!(if done { "TODO" } else { "DONE" });
            found = true;
        }
        next += 1;
    });
    found.then_some(document)
}

fn blocks(node: &Value) -> Vec<Block> {
    let mut out = Vec::new();
    for child in content(node) {
        block(child, &mut out);
    }
    out
}

fn block(node: &Value, out: &mut Vec<Block>) {
    let attrs = &node["attrs"];
    let block = match kind(node) {
        "paragraph" => Block::Paragraph(inlines(node)),
        "heading" => Block::Heading {
            level: attrs["level"].as_u64().unwrap_or(1).clamp(1, 6) as u8,
            text: inlines(node),
        },
        "bulletList" => Block::List {
            first: None,
            items: items(node),
        },
        "orderedList" => Block::List {
            first: Some(attrs["order"].as_u64().unwrap_or(1)),
            items: items(node),
        },
        "taskList" => {
            let mut all = Vec::new();
            tasks(node, 0, &mut all);
            Block::Tasks(all)
        }
        "decisionList" => Block::Decisions(content(node).iter().map(inlines).collect()),
        "codeBlock" => Block::Code {
            language: string(&attrs["language"]),
            text: content(node)
                .iter()
                .filter_map(|text| text["text"].as_str())
                .collect(),
        },
        "blockquote" => Block::Quote(blocks(node)),
        "panel" => Block::Panel {
            kind: panel_kind(attrs),
            blocks: blocks(node),
        },
        "expand" | "nestedExpand" => Block::Expand {
            title: string(&attrs["title"]).unwrap_or_default(),
            blocks: blocks(node),
        },
        "table" => Block::Table {
            rows: content(node)
                .iter()
                .map(|row| content(row).iter().map(cell).collect())
                .collect(),
            numbered: attrs["isNumberColumnEnabled"] == true,
        },
        "mediaSingle" => {
            let (captions, pictures): (Vec<_>, Vec<_>) = content(node)
                .iter()
                .partition(|child| kind(child) == "caption");
            let around = marks(node).link;
            let pictures = pictures.into_iter().map(|picture| {
                let picture = media(picture);
                Media {
                    link: picture.link.or_else(|| around.clone()),
                    ..picture
                }
            });
            out.push(Block::Media(pictures.collect()));
            out.extend(captions.into_iter().map(|it| Block::Paragraph(inlines(it))));
            return;
        }
        "mediaGroup" => Block::Media(content(node).iter().map(media).collect()),
        "rule" => Block::Rule,
        name @ ("syncBlock" | "bodiedSyncBlock") => Block::Synced {
            id: string(&attrs[synced::ID]).unwrap_or_default(),
            blocks: (name == synced::SOURCE).then(|| blocks(node)),
        },
        "layoutSection" => {
            for column in content(node) {
                out.extend(blocks(column));
            }
            return;
        }
        _ => match inline(node) {
            Inline::Unknown { kind } => Block::Unknown { kind },
            // Text that isn't in a paragraph, or a card with a line of its own.
            loose => Block::Paragraph(vec![loose]),
        },
    };
    out.push(block);
}

pub(crate) fn panel_kind(attrs: &Value) -> PanelKind {
    match attrs["panelType"].as_str() {
        Some("note") => PanelKind::Note,
        Some("tip") => PanelKind::Tip,
        Some("warning") => PanelKind::Warning,
        Some("error") => PanelKind::Error,
        Some("success") => PanelKind::Success,
        Some("custom") => PanelKind::Custom {
            icon: string(&attrs["panelIconText"]),
            colour: string(&attrs["panelColor"]),
        },
        _ => PanelKind::Info,
    }
}

fn items(list: &Value) -> Vec<Vec<Block>> {
    let item = |item| match kind(item) {
        "listItem" => blocks(item),
        _ => {
            let mut loose = Vec::new();
            block(item, &mut loose);
            loose
        }
    };
    content(list).iter().map(item).collect()
}

fn tasks(list: &Value, depth: u8, out: &mut Vec<Task>) {
    for child in content(list) {
        if kind(child) == "taskList" {
            tasks(child, depth.saturating_add(1), out);
            continue;
        }
        let mut text = Vec::new();
        if kind(child) == "blockTaskItem" {
            for part in content(child) {
                if !text.is_empty() {
                    text.push(Inline::Break);
                }
                match kind(part) {
                    "paragraph" => text.extend(inlines(part)),
                    _ => text.push(inline(part)),
                }
            }
        } else {
            text = inlines(child);
        }
        out.push(Task {
            done: child["attrs"]["state"] == "DONE",
            text,
            depth,
            at: child["attrs"][NUMBER].as_u64().unwrap_or(0) as usize,
        });
    }
}

fn cell(node: &Value) -> Cell {
    let span = |name: &str| {
        let span = node["attrs"][name].as_f64().unwrap_or(1.0);
        (span as u16).max(1)
    };
    Cell {
        header: kind(node) == "tableHeader",
        columns: span("colspan"),
        rows: span("rowspan"),
        blocks: blocks(node),
    }
}

fn media(node: &Value) -> Media {
    let attrs = &node["attrs"];
    let size = |name: &str| attrs[name].as_f64().map(|size| size as f32);
    Media {
        media_id: string(&attrs["id"]),
        url: string(&attrs["url"]),
        name: string(&attrs["alt"]),
        width: size("width"),
        height: size("height"),
        link: marks(node).link,
    }
}

fn inlines(node: &Value) -> Vec<Inline> {
    content(node).iter().map(inline).collect()
}

pub(crate) fn inline(node: &Value) -> Inline {
    let attrs = &node["attrs"];
    let known = match kind(node) {
        "text" => string(&node["text"]).map(|text| Inline::Text {
            text,
            marks: marks(node),
        }),
        "hardBreak" => Some(Inline::Break),
        "mention" => string(&attrs["id"]).map(|id| Inline::Mention {
            id,
            name: string(&attrs["text"]).unwrap_or_default(),
        }),
        "emoji" => string(&attrs["text"])
            .or_else(|| string(&attrs["shortName"]))
            .map(Inline::Emoji),
        "date" => date(attrs).map(Inline::Date),
        "status" => string(&attrs["text"]).map(|text| Inline::Status {
            text,
            colour: string(&attrs["color"]).unwrap_or_default(),
        }),
        "inlineCard" | "blockCard" | "embedCard" => string(&attrs["url"])
            .or_else(|| string(&attrs["data"]["url"]))
            .map(|url| Inline::Link { url }),
        "media" | "mediaInline" => Some(Inline::Media(media(node))),
        // What a template asks you to fill in.
        "placeholder" => string(&attrs["text"]).map(|text| Inline::Text {
            text,
            marks: Marks::default(),
        }),
        _ => None,
    };
    known.unwrap_or_else(|| Inline::Unknown {
        kind: kind(node).into(),
    })
}

fn marks(node: &Value) -> Marks {
    marks_of(node["marks"].as_array().map_or(&[], Vec::as_slice))
}

pub(crate) fn marks_of(list: &[Value]) -> Marks {
    let mut marks = Marks::default();
    for mark in list {
        let attrs = &mark["attrs"];
        match kind(mark) {
            "strong" => marks.bold = true,
            "em" => marks.italic = true,
            "underline" => marks.underline = true,
            "strike" => marks.strike = true,
            "code" => marks.code = true,
            "subsup" if attrs["type"] == "sub" => marks.sub = true,
            "subsup" => marks.sup = true,
            "textColor" => marks.colour = string(&attrs["color"]),
            "backgroundColor" => marks.background = string(&attrs["color"]),
            "link" => marks.link = string(&attrs["href"]),
            _ => {}
        }
    }
    marks
}

/// Midnight UTC in milliseconds, as text.
fn date(attrs: &Value) -> Option<NaiveDate> {
    let time = &attrs["timestamp"];
    let millis = time.as_i64().or_else(|| time.as_str()?.parse().ok())?;
    Some(DateTime::from_timestamp_millis(millis)?.date_naive())
}

pub(crate) fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or_default()
}

pub(crate) fn content(node: &Value) -> &[Value] {
    node["content"].as_array().map_or(&[], Vec::as_slice)
}

/// Text that isn't empty.
pub(crate) fn string(value: &Value) -> Option<String> {
    let text = value.as_str().filter(|text| !text.is_empty())?;
    Some(text.into())
}

/// The pictures and files of the site itself, in order. As often as they are in the text.
pub fn media_in(blocks: &[Block]) -> Vec<&Media> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(text) | Block::Heading { text, .. } => add_media(text, &mut out),
            Block::List { items, .. } => items.iter().for_each(|it| out.extend(media_in(it))),
            Block::Tasks(tasks) => tasks.iter().for_each(|it| add_media(&it.text, &mut out)),
            Block::Decisions(all) => all.iter().for_each(|it| add_media(it, &mut out)),
            Block::Quote(blocks) | Block::Panel { blocks, .. } | Block::Expand { blocks, .. } => {
                out.extend(media_in(blocks));
            }
            Block::Table { rows, .. } => {
                let cells = rows.iter().flatten();
                cells.for_each(|cell| out.extend(media_in(&cell.blocks)));
            }
            Block::Media(all) => out.extend(all.iter().filter(|it| it.media_id.is_some())),
            Block::Synced { blocks, .. } => out.extend(media_in(blocks.as_deref().unwrap_or(&[]))),
            Block::Code { .. } | Block::Rule | Block::Unknown { .. } => {}
        }
    }
    out
}

fn add_media<'a>(text: &'a [Inline], out: &mut Vec<&'a Media>) {
    out.extend(text.iter().filter_map(|inline| match inline {
        Inline::Media(media) if media.media_id.is_some() => Some(media),
        _ => None,
    }));
}

/// The words of one line, for a screen reader.
pub fn words(line: &[Inline]) -> String {
    let words = line.iter().map(|inline| match inline {
        Inline::Text { text, .. } | Inline::Emoji(text) | Inline::Status { text, .. } => {
            text.clone()
        }
        Inline::Mention { name, .. } => name.clone(),
        Inline::Link { url } => url.clone(),
        Inline::Date(date) => date.format("%-d %b %Y").to_string(),
        Inline::Break => " ".into(),
        _ => String::new(),
    });
    words.collect()
}

/// All words on one line, for search and previews. Also those inside what Jirst can't show.
pub fn plain(document: &Value) -> String {
    let mut words = String::new();
    add_words(document, &mut words);
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn add_words(node: &Value, out: &mut String) {
    match inline(node) {
        Inline::Text { text, .. } | Inline::Emoji(text) | Inline::Status { text, .. } => {
            out.push_str(&text);
        }
        Inline::Mention { name, .. } => out.push_str(&name),
        Inline::Date(date) => out.push_str(&date.to_string()),
        Inline::Link { url } => out.push_str(&url),
        Inline::Media(_) => {}
        Inline::Break | Inline::Unknown { .. } => {
            out.push(' ');
            out.push_str(node["attrs"]["title"].as_str().unwrap_or_default());
            out.push(' ');
            for child in content(node) {
                add_words(child, out);
            }
            out.push(' ');
        }
    }
}

/// Whether two documents are equal, apart from what Jira changes by itself.
pub fn same(a: &Value, b: &Value) -> bool {
    normal(a) == normal(b)
}

/// A node without what Jira adds or changes when it saves.
fn normal(node: &Value) -> Value {
    let Some(fields) = node.as_object() else {
        return node.clone();
    };
    let mut fields = fields.clone();
    if let Some(attrs) = fields.get_mut("attrs").and_then(Value::as_object_mut) {
        attrs.remove("localId");
        attrs.remove("accessLevel");
        match node["type"].as_str() {
            // Jira fills in the person's real name. A line break can only have one text.
            Some("mention" | "hardBreak") => drop(attrs.remove("text")),
            Some("orderedList") if attrs.get("order") == Some(&json!(1)) => {
                attrs.remove("order");
            }
            _ => {}
        }
        // Jira writes this one in capitals.
        if let Some(Value::String(colour)) = attrs.get_mut("panelColor") {
            colour.make_ascii_uppercase();
        }
        attrs.retain(|_, value| !is_empty(value));
    }
    if let Some(marks) = fields.get_mut("marks").and_then(Value::as_array_mut) {
        *marks = marks.iter().map(normal).collect();
        marks.sort_by_cached_key(Value::to_string);
    }
    if let Some(content) = fields.get_mut("content").and_then(Value::as_array_mut) {
        let children: Vec<_> = content.iter().map(normal).collect();
        *content = join(children);
    }
    fields.retain(|_, value| !is_empty(value));
    fields.into()
}

/// Puts texts with the same marks that follow each other together.
fn join(nodes: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut joined: Vec<Value> = Vec::new();
    for node in nodes {
        match joined.last_mut() {
            Some(last) if is_text(last) && is_text(&node) && last["marks"] == node["marks"] => {
                let both = [&*last, &node].map(|it| it["text"].as_str().unwrap_or_default());
                last["text"] = both.concat().into();
            }
            _ => joined.push(node),
        }
    }
    joined
}

fn is_text(node: &Value) -> bool {
    kind(node) == "text" && node["text"].is_string()
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// Whether a link may be opened: web pages and mail only.
pub fn is_safe_link(url: &str) -> bool {
    let starts = ["https://", "http://", "mailto:"];
    let safe = |start: &str| {
        url.len() > start.len()
            && url.as_bytes()[..start.len()].eq_ignore_ascii_case(start.as_bytes())
    };
    starts.into_iter().any(safe) && !url.contains(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(content: Value) -> Value {
        json!({"type": "doc", "version": 1, "content": content})
    }

    fn text(text: &str) -> Inline {
        Inline::Text {
            text: text.into(),
            marks: Marks::default(),
        }
    }

    fn marked(text: &str, set: impl FnOnce(&mut Marks)) -> Inline {
        let mut marks = Marks::default();
        set(&mut marks);
        Inline::Text {
            text: text.into(),
            marks,
        }
    }

    fn line(words: &str) -> Block {
        Block::Paragraph(vec![text(words)])
    }

    /// The description of BTHR-4 on the test site, with a few things added that it lacks.
    fn everything() -> Value {
        serde_json::from_str(include_str!("adf/everything.json")).unwrap()
    }

    #[test]
    fn reads_everything() {
        let picture = Media {
            media_id: Some("f8694096-d839-4ae2-a675-4a66598ac679".into()),
            name: Some("b03-picture.png".into()),
            width: Some(1200.0),
            height: Some(800.0),
            ..Media::default()
        };
        let file = Media {
            media_id: picture.media_id.clone(),
            ..Media::default()
        };
        let cell = |header, columns, words| Cell {
            header,
            columns,
            rows: 1,
            blocks: vec![line(words)],
        };
        let task = |done, words, depth, at| Task {
            done,
            text: vec![text(words)],
            depth,
            at,
        };
        let expected = [
            Block::Heading {
                level: 2,
                text: vec![text("Everything")],
            },
            Block::Media(vec![picture]),
            line("Caption"),
            Block::Media(vec![file]),
            Block::Paragraph(vec![
                marked("bold", |m| m.bold = true),
                text(" "),
                marked("link", |m| m.link = Some("https://example.com".into())),
                Inline::Emoji("😄".into()),
                Inline::Date(NaiveDate::from_ymd_opt(2025, 12, 24).unwrap()),
                Inline::Status {
                    text: "READY".into(),
                    colour: "green".into(),
                },
                Inline::Link {
                    url: "https://example.atlassian.net/browse/BTHR-1".into(),
                },
                Inline::Break,
                marked("code", |m| m.code = true),
                Inline::Mention {
                    id: "70121:abc".into(),
                    name: "@Kim".into(),
                },
                marked("rest", |m| {
                    m.italic = true;
                    m.underline = true;
                    m.strike = true;
                    m.sub = true;
                    m.colour = Some("#ff5630".into());
                    m.background = Some("#fedec8".into());
                }),
                marked("2", |m| m.sup = true),
            ]),
            Block::Panel {
                kind: PanelKind::Info,
                blocks: vec![line("panel")],
            },
            Block::Expand {
                title: "More".into(),
                blocks: vec![line("hidden")],
            },
            Block::Table {
                rows: vec![
                    vec![cell(true, 1, "A"), cell(true, 1, "B")],
                    vec![cell(false, 2, "wide")],
                ],
                numbered: false,
            },
            Block::Tasks(vec![
                task(true, "done", 0, 0),
                task(false, "to do", 0, 1),
                task(false, "below", 1, 2),
            ]),
            Block::Decisions(vec![vec![text("decided")]]),
            Block::Code {
                language: Some("rust".into()),
                text: "fn main() {}".into(),
            },
            Block::Quote(vec![line("quote")]),
            Block::Rule,
            Block::List {
                first: Some(3),
                items: vec![vec![
                    line("three"),
                    Block::List {
                        first: None,
                        items: vec![vec![line("nested")]],
                    },
                ]],
            },
            // A layout has no block of its own: its columns come one after the other.
            line("left"),
            line("right"),
            Block::Paragraph(vec![Inline::Link {
                url: "https://example.com/card".into(),
            }]),
        ];
        let blocks = read(&everything());
        for (block, expected) in blocks.iter().zip(&expected) {
            assert_eq!(block, expected);
        }
        assert_eq!(blocks.len(), expected.len());
    }

    #[test]
    fn media_in_order() {
        let media = |id: &str| json!({"type": "media", "attrs": {"id": id, "type": "file"}});
        let single = |id: &str| json!({"type": "mediaSingle", "content": [media(id)]});
        let elsewhere = json!({"type": "mediaSingle", "content": [
            {"type": "media", "attrs": {"type": "external", "url": "https://example.com/a.png"}},
        ]});
        let inline = json!({"type": "mediaInline", "attrs": {"id": "b"}});
        let cell = json!({"type": "tableCell", "content": [single("c")]});
        let blocks = read(&doc(json!([
            single("a"),
            elsewhere,
            {"type": "paragraph", "content": [inline]},
            {"type": "table", "content": [{"type": "tableRow", "content": [cell]}]},
            {"type": "expand", "attrs": {"title": "x"}, "content": [single("a")]},
        ])));
        let ids: Vec<_> = media_in(&blocks)
            .iter()
            .map(|it| it.media_id.clone().unwrap())
            .collect();
        assert_eq!(ids, ["a", "b", "c", "a"]);
    }

    #[test]
    fn unknown_is_visible() {
        for kind in ["extension", "bodiedExtension", "hologram"] {
            let blocks = read(&doc(json!([
                {"type": "paragraph", "content": [{"type": "text", "text": "before"}]},
                {"type": kind, "attrs": {"extensionKey": "toc"}},
                {"type": "paragraph", "content": [
                    {"type": "text", "text": "after"},
                    {"type": "sparkle"},
                ]},
            ])));
            let sparkle = Inline::Unknown {
                kind: "sparkle".into(),
            };
            assert_eq!(
                blocks,
                [
                    line("before"),
                    Block::Unknown { kind: kind.into() },
                    Block::Paragraph(vec![text("after"), sparkle]),
                ]
            );
        }
    }

    #[test]
    fn damaged_documents() {
        for document in [Value::Null, json!("text"), json!({}), doc(json!([]))] {
            assert_eq!(read(&document), []);
            assert_eq!(plain(&document), "");
            assert!(same(&document, &document));
        }
        let damaged = doc(json!([
            {"type": "paragraph"},
            {"type": "paragraph", "content": [{"type": "text", "text": 5}]},
            {"type": "heading", "attrs": {"level": 9}, "content": [{"type": "text", "text": "deep"}]},
            {"type": "heading"},
            {"type": "orderedList", "attrs": {"order": -4}, "content": [{"type": "text", "text": "loose"}]},
            {"type": "table", "content": [{"type": "tableRow", "content": [
                {"type": "tableCell", "attrs": {"colspan": 0, "rowspan": 1e9}}]}, null]},
            {"type": "text", "text": "loose"},
            {"type": "paragraph", "content": [{"type": "date", "attrs": {"timestamp": "soon"}}]},
            {"type": "panel"},
            null,
        ]));
        let blocks = read(&damaged);
        assert!(matches!(&blocks[2], Block::Heading { level: 6, .. }));
        assert!(matches!(&blocks[3], Block::Heading { level: 1, .. }));
        let expected = Block::List {
            first: Some(1),
            items: vec![vec![line("loose")]],
        };
        assert_eq!(blocks[4], expected);
        assert!(
            matches!(&blocks[5], Block::Table { rows, .. } if rows[0][0].columns == 1 && rows[0][0].rows == u16::MAX)
        );
        assert_eq!(blocks[6], line("loose"));
        assert!(matches!(&blocks[7], Block::Paragraph(date)
            if matches!(&date[..], [Inline::Unknown { kind }] if kind == "date")));
        assert_eq!(plain(&damaged), "deep loose loose");
        to_markdown(&damaged);
    }

    #[test]
    fn plain_text() {
        assert_eq!(
            plain(&everything()),
            "Everything Caption bold link😄2025-12-24READYhttps://example.atlassian.net/browse/BTHR-1 \
             code@Kimrest2 panel More hidden A B wide done to do below decided fn main() {} quote \
             three nested left right https://example.com/card"
        );
        let macro_text = doc(json!([{"type": "bodiedExtension", "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "inside"}]}]}]));
        assert_eq!(plain(&macro_text), "inside");
    }

    #[test]
    fn same_after_jira() {
        let comment = |words: &str, marks: Value, id: &str, name: &str| {
            doc(json!([{"type": "paragraph", "content": [
                {"type": "text", "text": words, "marks": marks},
                {"type": "mention", "attrs": {"id": id, "text": name}},
            ]}]))
        };
        let both = json!([{"type": "strong"}, {"type": "em"}]);
        let ours = comment("Hello", both.clone(), "70121:abc", "@Kim");
        let theirs = doc(
            json!([{"type": "paragraph", "attrs": {"localId": "a1"}, "content": [
                {"type": "text", "text": "Hel", "marks": [{"type": "em"}, {"type": "strong", "attrs": {}}]},
                {"type": "text", "text": "lo", "marks": both},
                {"type": "mention", "attrs": {
                    "id": "70121:abc", "text": "@Kim de Vries", "accessLevel": "", "localId": "b2"}},
            ]}]),
        );
        assert!(same(&ours, &theirs));
        for other in [
            comment("Hallo", both.clone(), "70121:abc", "@Kim"),
            comment("Hello", json!([{"type": "strong"}]), "70121:abc", "@Kim"),
            comment("Hello", both.clone(), "70121:abd", "@Kim"),
        ] {
            assert!(!same(&ours, &other));
        }
        // Jira says where a numbered list starts, also when that is 1.
        let list = |attrs: Value| doc(json!([{"type": "orderedList", "attrs": attrs}]));
        assert!(same(&list(json!({})), &list(json!({"order": 1}))));
        assert!(!same(&list(json!({})), &list(json!({"order": 2}))));
        let line_break = |attrs: Value| doc(json!([{"type": "hardBreak", "attrs": attrs}]));
        assert!(same(
            &line_break(json!({})),
            &line_break(json!({"text": "\n"}))
        ));
        let panel = |colour: &str| {
            doc(json!([{"type": "panel", "attrs": {"panelType": "custom", "panelColor": colour}}]))
        };
        assert!(same(&panel("#deebff"), &panel("#DEEBFF")));
        // Other text in an attribute counts.
        let status =
            |text: &str| doc(json!([{"type": "status", "attrs": {"text": text, "color": "red"}}]));
        assert!(!same(&status("Yes"), &status("No")));
    }

    #[test]
    fn ticking() {
        let task = |id: &str, state: &str| {
            json!({"type": "taskItem", "attrs": {"localId": id, "state": state},
                "content": [{"type": "text", "text": id}]})
        };
        let list = |content: Value| json!({"type": "taskList", "attrs": {}, "content": content});
        // The first one is in something Jirst can't show, and two have the same id.
        let document = |second: &str, last: &str| {
            json!({"type": "doc", "version": 1, "content": [
                {"type": "strange", "content": [list(json!([task("a", "TODO")]))]},
                list(json!([task("b", second), list(json!([task("b", last)]))])),
                {"type": "taskItem", "attrs": "damaged"},
            ]})
        };
        let before = document("TODO", "DONE");
        let blocks = read(&before);
        let tasks = blocks.iter().find_map(|block| match block {
            Block::Tasks(tasks) => Some(tasks),
            _ => None,
        });
        let places: Vec<_> = tasks.unwrap().iter().map(|it| (it.at, it.done)).collect();
        assert_eq!(places, [(1, false), (2, true)]);
        assert_eq!(tick(&before, 1), Some(document("DONE", "DONE")));
        assert_eq!(tick(&before, 2), Some(document("TODO", "TODO")));
        assert_eq!(tick(&before, 3), None);
    }

    #[test]
    fn links() {
        for url in [
            "https://example.com/a?b=c#d",
            "HTTP://example.com",
            "mailto:kim@example.com",
        ] {
            assert!(is_safe_link(url), "{url}");
        }
        for url in [
            "",
            "javascript:alert(1)",
            "file:///C:/Windows/system32/calc.exe",
            "data:text/html,x",
            "//example.com",
            "/browse/ABC-1",
            "https:",
            "https://",
            "mailto:",
            " https://example.com",
            "https://example.com/\nx",
            "é",
        ] {
            assert!(!is_safe_link(url), "{url}");
        }
    }
}
