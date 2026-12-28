//! Rich text as Jira and Confluence keep it: the Atlassian Document Format.

mod macros;
pub(crate) mod markdown;
pub(crate) mod same;
pub(crate) mod synced;

use std::{collections::HashMap, ops::Range};

use chrono::{DateTime, NaiveDate};
use serde_json::{Map, Value, json};

pub(crate) use self::markdown::{Parsed, from_file, from_pasted, only_text, to_file};
use self::same::{is_text, join};
pub use self::{
    macros::{Macro, Params},
    markdown::{from_markdown, to_markdown},
    same::{difference, same},
};

// Debug only in tests, so Jira content can't end up in a log.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Block {
    Paragraph {
        text: Vec<Inline>,
        look: Look,
    },
    Heading {
        level: u8,
        text: Vec<Inline>,
        look: Look,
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
        /// Long lines go on below, instead of sideways.
        wrap: bool,
        /// With a number in front of each line.
        numbered: bool,
        look: Look,
    },
    Quote(Vec<Block>),
    Panel {
        kind: PanelKind,
        blocks: Vec<Block>,
    },
    Expand {
        title: String,
        blocks: Vec<Block>,
        look: Look,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        /// Jira shows a column with row numbers in front.
        numbered: bool,
        /// Of each column in pixels, 0 for one without a width. Empty when none has one.
        widths: Vec<f32>,
        /// A chart says with this which table it draws.
        id: Option<String>,
        look: Look,
    },
    /// Columns next to each other.
    Layout {
        columns: Vec<Column>,
        look: Look,
    },
    Media(Vec<Media>),
    /// A link with a block of its own.
    Card {
        /// `None` when it only has a list.
        url: Option<String>,
        /// Shows the page itself instead of what it is about.
        embed: bool,
        /// Which work items it lists, for a card with a list of them.
        source: Option<Value>,
        look: Look,
    },
    Macro(Macro),
    /// A table drawn as a chart.
    Chart(Macro),
    Rule,
    /// A text that several work items and pages share.
    Synced {
        id: String,
        /// `None` for a copy, whose content is elsewhere.
        blocks: Option<Vec<Block>>,
    },
    /// Something Jirst can't show. `kind` is Jira's name for it, and `raw` all of it.
    Unknown {
        kind: String,
        raw: Value,
    },
}

/// Where a block stands and how wide it is.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Look {
    pub align: Align,
    /// How many steps from the edge.
    pub indent: u8,
    pub width: Width,
    /// The width that someone gave it: in pixels, and for a [`Block::Card`] in percent.
    pub size: Option<f32>,
    /// Small letters.
    pub small: bool,
    /// The columns of a table keep their widths when there is less room.
    pub is_fixed: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    /// At the start, with the text next to it.
    WrapStart,
    /// At the end, with the text next to it.
    WrapEnd,
}

/// How wide a block may be.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Width {
    /// As the text.
    #[default]
    Text,
    Wide,
    Full,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Column {
    /// In percent.
    pub width: f32,
    pub blocks: Vec<Block>,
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
    /// Behind the text.
    pub colour: Option<String>,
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
    pub border: Option<Border>,
    /// The ids of the comments on it.
    pub comments: Vec<String>,
    pub look: Look,
    /// What Confluence says about the file behind it. Jira says nothing.
    pub file: Option<MediaFile>,
}

#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct MediaFile {
    pub name: Option<String>,
    pub size: Option<u64>,
    /// Such as `image/png`.
    pub kind: Option<String>,
    /// The page that has the file, which can be another one than the text is on.
    pub page: Option<u64>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Border {
    pub size: f32,
    pub colour: String,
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
    Macro(Macro),
    /// What a template asks you to fill in.
    Placeholder(String),
    Unknown {
        kind: String,
        raw: Value,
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
    /// The ids of the comments on these words. In the page they are Confluence's
    /// `inlineMarkerRef`.
    pub comments: Vec<String>,
    /// In a comparison of two texts, see [`crate::wiki::compare::marked`]. No site has it.
    pub change: Option<Changed>,
}

/// What happened to some words between two texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    Added,
    Removed,
}

impl Changed {
    /// The mark that says it, only in a text that is shown.
    pub(crate) const MARK: &str = "jirst.change";

    pub(crate) fn mark(self) -> Value {
        json!({"type": Changed::MARK, "attrs": {"added": self == Changed::Added}})
    }
}

/// What Confluence makes of one percent of the width of a text.
const PIXELS_PER_PERCENT: f64 = 6.8;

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

/// What a list of action items knows of one in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskAt {
    /// Its `localId`. Without one, nobody but its text knows it.
    pub local: Option<String>,
    pub done: bool,
    pub words: String,
}

/// Task [`Task::at`] of a document. `None` when it isn't there.
pub fn task_at(document: &Value, at: usize) -> Option<TaskAt> {
    fn find(node: &Value, left: &mut usize) -> Option<TaskAt> {
        if is_task(node) {
            if *left == 0 {
                let attrs = &node["attrs"];
                let line = words(&inlines(node));
                return Some(TaskAt {
                    local: string(&attrs["localId"]),
                    done: attrs["state"] == "DONE",
                    // One with blocks in it has no line of its own.
                    words: match line.trim() {
                        "" => plain(node),
                        line => line.into(),
                    },
                });
            }
            *left -= 1;
        }
        content(node).iter().find_map(|it| find(it, left))
    }
    let mut left = at;
    find(document, &mut left)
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
        "paragraph" => Block::Paragraph {
            text: inlines(node),
            look: look(node),
        },
        "heading" => Block::Heading {
            level: attrs["level"].as_u64().unwrap_or(1).clamp(1, 6) as u8,
            text: inlines(node),
            look: look(node),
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
            wrap: attrs["wrap"] == true,
            numbered: attrs["hideLineNumbers"] != true,
            look: look(node),
        },
        "blockquote" => Block::Quote(blocks(node)),
        "panel" => Block::Panel {
            kind: panel_kind(attrs),
            blocks: blocks(node),
        },
        "expand" | "nestedExpand" => Block::Expand {
            title: string(&attrs["title"]).unwrap_or_default(),
            blocks: blocks(node),
            look: look(node),
        },
        "table" => Block::Table {
            rows: content(node)
                .iter()
                .map(|row| content(row).iter().map(cell).collect())
                .collect(),
            numbered: attrs["isNumberColumnEnabled"] == true,
            widths: widths(node),
            id: string(&attrs["localId"]),
            look: look(node),
        },
        "mediaSingle" => {
            let (captions, pictures): (Vec<_>, Vec<_>) = content(node)
                .iter()
                .partition(|child| kind(child) == "caption");
            let around = marks(node).link;
            let mut look = look(node);
            if attrs["widthType"] != "pixel" {
                let pixels = |percent| (f64::from(percent) * PIXELS_PER_PERCENT) as f32;
                look.size = look.size.map(pixels);
            }
            let pictures = pictures.into_iter().map(|picture| {
                let picture = media(picture);
                Media {
                    link: picture.link.or_else(|| around.clone()),
                    look: look.clone(),
                    ..picture
                }
            });
            out.push(Block::Media(pictures.collect()));
            // It stands below its picture.
            let look = Look {
                align: match look.align {
                    Align::WrapEnd => Align::End,
                    align => align,
                },
                ..Look::default()
            };
            out.extend(captions.into_iter().map(|it| Block::Paragraph {
                text: inlines(it),
                look: look.clone(),
            }));
            return;
        }
        "mediaGroup" => Block::Media(content(node).iter().map(media).collect()),
        "rule" => Block::Rule,
        name @ ("syncBlock" | "bodiedSyncBlock") => Block::Synced {
            id: string(&attrs[synced::ID]).unwrap_or_default(),
            blocks: (name == synced::SOURCE).then(|| blocks(node)),
        },
        "layoutSection" => {
            let even = 100. / content(node).len().max(1) as f32;
            let columns = content(node).iter().map(|column| Column {
                width: number(&column["attrs"]["width"]).unwrap_or(even),
                blocks: blocks(column),
            });
            Block::Layout {
                columns: columns.collect(),
                look: look(node),
            }
        }
        "extension" | "bodiedExtension" | "multiBodiedExtension" => Macro::read(node).block(),
        name @ ("blockCard" | "embedCard")
            if card(attrs).is_some() || attrs["datasource"].is_object() =>
        {
            Block::Card {
                url: card(attrs),
                embed: name == "embedCard",
                source: attrs.get("datasource").cloned(),
                look: look(node),
            }
        }
        _ => match inline(node) {
            Inline::Unknown { kind, raw } => Block::Unknown { kind, raw },
            // Text that isn't in a paragraph.
            loose => Block::paragraph(vec![loose]),
        },
    };
    out.push(block);
}

impl Block {
    pub fn paragraph(text: Vec<Inline>) -> Block {
        Block::Paragraph {
            text,
            look: Look::default(),
        }
    }
}

fn number(value: &Value) -> Option<f32> {
    value.as_f64().map(|number| number as f32)
}

fn look(node: &Value) -> Look {
    look_of(&node["attrs"], &node["marks"])
}

pub(crate) fn look_of(attrs: &Value, marks: &Value) -> Look {
    let mut look = Look {
        size: number(&attrs["width"]),
        is_fixed: attrs["displayMode"] == "fixed",
        ..Look::default()
    };
    let width = |mode: &Value| match mode.as_str() {
        Some("wide") => Width::Wide,
        Some("full-width") => Width::Full,
        _ => Width::Text,
    };
    look.width = width(&attrs["layout"]);
    look.align = match attrs["layout"].as_str() {
        Some("center") => Align::Center,
        Some("align-end") => Align::End,
        Some("wrap-left") => Align::WrapStart,
        Some("wrap-right") => Align::WrapEnd,
        _ => Align::Start,
    };
    for mark in marks.as_array().into_iter().flatten() {
        let attrs = &mark["attrs"];
        match kind(mark) {
            "alignment" if attrs["align"] == "center" => look.align = Align::Center,
            "alignment" if attrs["align"] == "end" => look.align = Align::End,
            "indentation" => look.indent = attrs["level"].as_f64().unwrap_or(0.) as u8,
            "fontSize" => look.small = attrs["fontSize"] == "small",
            "breakout" => {
                look.width = width(&attrs["mode"]);
                look.size = number(&attrs["width"]).or(look.size);
            }
            _ => {}
        }
    }
    look
}

/// A damaged table can say that it has millions of columns.
const MOST_COLUMNS: usize = 1000;

/// The first row says how wide the columns are.
fn widths(table: &Value) -> Vec<f32> {
    let mut all = Vec::new();
    for cell in content(table).first().map_or(&[][..], content) {
        let widths = cell["attrs"]["colwidth"].as_array();
        let widths = widths.map_or(&[][..], Vec::as_slice);
        for at in 0..span(cell, "colspan").into() {
            if all.len() == MOST_COLUMNS {
                break;
            }
            all.push(widths.get(at).and_then(number).unwrap_or(0.));
        }
    }
    if all.iter().all(|width| *width <= 0.) {
        all.clear();
    }
    all
}

/// The address of a card.
fn card(attrs: &Value) -> Option<String> {
    string(&attrs["url"]).or_else(|| string(&attrs["data"]["url"]))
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

/// How many columns or rows a cell takes.
fn span(cell: &Value, name: &str) -> u16 {
    let span = cell["attrs"][name].as_f64().unwrap_or(1.0);
    (span as u16).max(1)
}

fn cell(node: &Value) -> Cell {
    Cell {
        header: kind(node) == "tableHeader",
        columns: span(node, "colspan"),
        rows: span(node, "rowspan"),
        colour: string(&node["attrs"]["background"]),
        blocks: blocks(node),
    }
}

fn media(node: &Value) -> Media {
    let attrs = &node["attrs"];
    let own = marks(node);
    let mut marks = node["marks"].as_array().into_iter().flatten();
    let border = marks.find(|mark| kind(mark) == "border");
    Media {
        media_id: string(&attrs["id"]),
        url: string(&attrs["url"]),
        name: string(&attrs["alt"]),
        width: number(&attrs["width"]),
        height: number(&attrs["height"]),
        link: own.link,
        border: border.map(|mark| Border {
            size: number(&mark["attrs"]["size"]).unwrap_or(1.),
            colour: string(&mark["attrs"]["color"]).unwrap_or_default(),
        }),
        comments: own.comments,
        look: Look::default(),
        file: media_file(attrs),
    }
}

fn media_file(attrs: &Value) -> Option<MediaFile> {
    let page = attrs["collection"].as_str();
    let file = MediaFile {
        name: string(&attrs["__fileName"]),
        size: attrs["__fileSize"].as_f64().map(|size| size as u64),
        kind: string(&attrs["__fileMimeType"]),
        page: page.and_then(|it| it.strip_prefix("contentId-")?.parse().ok()),
    };
    (file != MediaFile::default()).then_some(file)
}

fn inlines(node: &Value) -> Vec<Inline> {
    content(node).iter().map(inline).collect()
}

pub(crate) fn inline(node: &Value) -> Inline {
    known(node).unwrap_or_else(|| Inline::Unknown {
        kind: kind(node).into(),
        raw: node.clone(),
    })
}

/// `None` for what Jirst doesn't know, and for what isn't in a line but has lines in it.
fn known(node: &Value) -> Option<Inline> {
    let attrs = &node["attrs"];
    match kind(node) {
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
        "date" => date(attrs.as_object()?).map(Inline::Date),
        "status" => string(&attrs["text"]).map(|text| Inline::Status {
            text,
            colour: string(&attrs["color"]).unwrap_or_default(),
        }),
        "inlineCard" | "blockCard" | "embedCard" => card(attrs).map(|url| Inline::Link { url }),
        "media" | "mediaInline" => Some(Inline::Media(media(node))),
        "inlineExtension" => Some(Inline::Macro(Macro::read(node))),
        "placeholder" => string(&attrs["text"]).map(Inline::Placeholder),
        _ => None,
    }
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
            "annotation" => marks.comments.extend(string(&attrs["id"])),
            Changed::MARK if attrs["added"] == true => marks.change = Some(Changed::Added),
            Changed::MARK => marks.change = Some(Changed::Removed),
            _ => {}
        }
    }
    marks
}

/// Midnight UTC in milliseconds, as text.
fn date(attrs: &Map<String, Value>) -> Option<NaiveDate> {
    let time = attrs.get("timestamp")?;
    let millis = time.as_i64().or_else(|| time.as_str()?.parse().ok())?;
    Some(DateTime::from_timestamp_millis(millis)?.date_naive())
}

pub fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or_default()
}

pub fn content(node: &Value) -> &[Value] {
    node["content"].as_array().map_or(&[], Vec::as_slice)
}

/// Every decision in it that has words, from top to bottom.
pub(crate) fn decisions(node: &Value) -> Vec<&Value> {
    match kind(node) {
        "decisionItem" if content(node).is_empty() => Vec::new(),
        "decisionItem" => vec![node],
        _ => content(node).iter().flat_map(decisions).collect(),
    }
}

/// Text that isn't empty.
pub(crate) fn string(value: &Value) -> Option<String> {
    let text = value.as_str().filter(|text| !text.is_empty())?;
    Some(text.into())
}

/// The pictures and files of the site itself, in order. As often as they are in the text. Not
/// those in a macro: Jira leaves them out when it tells which pictures a text has.
pub fn media_in(blocks: &[Block]) -> Vec<&Media> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph { text, .. } | Block::Heading { text, .. } => {
                add_media(text, &mut out)
            }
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
            Block::Layout { columns, .. } => {
                let columns = columns.iter();
                columns.for_each(|column| out.extend(media_in(&column.blocks)));
            }
            Block::Card { .. }
            | Block::Macro(_)
            | Block::Chart(_)
            | Block::Code { .. }
            | Block::Rule
            | Block::Unknown { .. } => {}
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
        Inline::Text { text, .. }
        | Inline::Emoji(text)
        | Inline::Status { text, .. }
        | Inline::Placeholder(text) => text.clone(),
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
    match known(node) {
        Some(
            Inline::Text { text, .. }
            | Inline::Emoji(text)
            | Inline::Status { text, .. }
            | Inline::Placeholder(text),
        ) => out.push_str(&text),
        Some(Inline::Mention { name, .. }) => out.push_str(&name),
        Some(Inline::Date(date)) => out.push_str(&date.to_string()),
        Some(Inline::Link { url }) => out.push_str(&url),
        Some(Inline::Media(_)) => {}
        Some(Inline::Break | Inline::Macro(_) | Inline::Unknown { .. }) | None => {
            out.push(' ');
            out.push_str(node["attrs"]["title"].as_str().unwrap_or_default());
            out.push_str(macros::plain(node).unwrap_or_default());
            out.push(' ');
            for child in content(node) {
                add_words(child, out);
            }
            out.push(' ');
        }
    }
}

/// A place in a document that an address can go to with `#`.
#[derive(Clone, PartialEq, Debug)]
pub struct Anchor {
    /// What stands behind the `#`.
    pub name: String,
    /// Of a heading. `None` for an anchor that someone put there.
    pub level: Option<u8>,
    /// What the heading says.
    pub words: String,
    /// In which block of the document it is.
    pub block: usize,
}

/// The headings and anchors in a document, in order. Also those in columns, macros and so on.
pub fn anchors(blocks: &[Block]) -> Vec<Anchor> {
    let mut all = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let put_there = |name: &str| Anchor {
            name: name.into(),
            level: None,
            words: String::new(),
            block: at,
        };
        each_part(std::slice::from_ref(block), &mut |part| match part {
            Part::Text(level, text) => {
                let heading = level.zip(heading_words(text));
                all.extend(heading.map(|(level, words)| Anchor {
                    name: words.replace(' ', "-"),
                    level: Some(level),
                    words,
                    block: at,
                }));
                let macros = text.iter().filter_map(|it| match it {
                    Inline::Macro(it) => it.anchor(),
                    _ => None,
                });
                all.extend(macros.map(put_there));
            }
            Part::Macro(it) => all.extend(it.anchor().map(put_there)),
            Part::Media(_) => {}
        });
    }
    number_again(&mut all);
    all
}

/// The same from the document itself. Tells of every part of it which of the anchors are in it.
pub(crate) fn anchors_with<'a>(
    document: &'a Value,
    inside: &mut impl FnMut(&'a Value, Range<usize>),
) -> Vec<Anchor> {
    let mut all = Vec::new();
    let mut block = 0;
    for node in content(document) {
        add_anchors(node, block, &mut all, inside);
        // As `read` makes them: a caption is a block of its own.
        let captions = content(node).iter().filter(|it| kind(it) == "caption");
        block += 1 + captions.count();
    }
    number_again(&mut all);
    all
}

/// A name that was there before gets a number, as in Confluence.
fn number_again(all: &mut [Anchor]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for anchor in all.iter_mut().filter(|it| it.level.is_some()) {
        let count = seen.entry(anchor.name.clone()).or_default();
        if *count > 0 {
            anchor.name += &format!(".{count}");
        }
        *count += 1;
    }
}

fn add_anchors<'a>(
    node: &'a Value,
    block: usize,
    out: &mut Vec<Anchor>,
    inside: &mut impl FnMut(&'a Value, Range<usize>),
) {
    let start = out.len();
    match kind(node) {
        "heading" => {
            let words = plain(node);
            if !words.is_empty() {
                out.push(Anchor {
                    name: words.replace(' ', "-"),
                    level: Some(node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6) as u8),
                    words,
                    block,
                });
            }
        }
        "extension" | "inlineExtension" if node["attrs"]["extensionKey"] == "anchor" => {
            let params = &node["attrs"]["parameters"]["macroParams"];
            out.extend(string(&params[""]["value"]).map(|name| Anchor {
                name,
                level: None,
                words: String::new(),
                block,
            }));
        }
        _ => {}
    }
    for child in content(node) {
        add_anchors(child, block, out, inside);
    }
    inside(node, start..out.len());
}

/// What a heading says. `None` when it says nothing, so no address goes to it.
pub fn heading_words(text: &[Inline]) -> Option<String> {
    let words = words(text);
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    (!words.is_empty()).then_some(words)
}

/// A piece of a document, for [`each_part`].
pub enum Part<'a> {
    /// A line of text, with the level of a heading.
    Text(Option<u8>, &'a [Inline]),
    /// Not one in a line. What is in it comes after it.
    Macro(&'a Macro),
    Media(&'a Media),
}

/// Goes through these blocks in the order of reading, also through what is closed or in a macro.
pub fn each_part<'a>(blocks: &'a [Block], act: &mut impl FnMut(Part<'a>)) {
    for block in blocks {
        match block {
            Block::Paragraph { text, .. } => act(Part::Text(None, text)),
            Block::Heading { level, text, .. } => act(Part::Text(Some(*level), text)),
            Block::List { items, .. } => items.iter().for_each(|it| each_part(it, act)),
            Block::Tasks(all) => all.iter().for_each(|it| act(Part::Text(None, &it.text))),
            Block::Decisions(all) => all.iter().for_each(|it| act(Part::Text(None, it))),
            Block::Quote(blocks) | Block::Panel { blocks, .. } | Block::Expand { blocks, .. } => {
                each_part(blocks, act);
            }
            Block::Table { rows, .. } => {
                let cells = rows.iter().flatten();
                cells.for_each(|cell| each_part(&cell.blocks, act));
            }
            Block::Layout { columns, .. } => {
                let columns = columns.iter();
                columns.for_each(|column| each_part(&column.blocks, act));
            }
            Block::Macro(it) | Block::Chart(it) => {
                act(Part::Macro(it));
                it.bodies.iter().for_each(|body| each_part(body, act));
            }
            Block::Media(all) => all.iter().for_each(|it| act(Part::Media(it))),
            Block::Synced { blocks, .. } => each_part(blocks.as_deref().unwrap_or(&[]), act),
            Block::Card { .. } | Block::Code { .. } | Block::Rule | Block::Unknown { .. } => {}
        }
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
        Block::paragraph(vec![text(words)])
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
            look: Look {
                align: Align::Center,
                size: Some(340.0),
                ..Look::default()
            },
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
            colour: None,
            blocks: vec![line(words)],
        };
        let column = |words| Column {
            width: 50.,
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
                look: Look::default(),
            },
            Block::Media(vec![picture]),
            Block::Paragraph {
                text: vec![text("Caption")],
                look: Look {
                    align: Align::Center,
                    ..Look::default()
                },
            },
            Block::Media(vec![file]),
            Block::paragraph(vec![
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
                look: Look::default(),
            },
            Block::Table {
                rows: vec![
                    vec![cell(true, 1, "A"), cell(true, 1, "B")],
                    vec![cell(false, 2, "wide")],
                ],
                numbered: false,
                widths: vec![],
                id: None,
                look: Look::default(),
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
                wrap: false,
                numbered: true,
                look: Look::default(),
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
            Block::Layout {
                columns: vec![column("left"), column("right")],
                look: Look::default(),
            },
            Block::Card {
                url: Some("https://example.com/card".into()),
                embed: false,
                source: None,
                look: Look::default(),
            },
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
            {"type": "bodiedExtension", "content": [single("macro")]},
            {"type": "layoutSection", "content": [
                {"type": "layoutColumn", "content": [single("a")]}]},
        ])));
        let ids: Vec<_> = media_in(&blocks)
            .iter()
            .map(|it| it.media_id.clone().unwrap())
            .collect();
        assert_eq!(ids, ["a", "b", "c", "a"]);
    }

    #[test]
    fn unknown_is_visible() {
        for kind in ["extensionFrame", "hologram"] {
            let raw = json!({"type": kind, "attrs": {"extensionKey": "toc"}});
            let blocks = read(&doc(json!([
                {"type": "paragraph", "content": [{"type": "text", "text": "before"}]},
                raw,
                {"type": "paragraph", "content": [
                    {"type": "text", "text": "after"},
                    {"type": "sparkle"},
                ]},
            ])));
            let sparkle = Inline::Unknown {
                kind: "sparkle".into(),
                raw: json!({"type": "sparkle"}),
            };
            assert_eq!(
                blocks,
                [
                    line("before"),
                    Block::Unknown {
                        kind: kind.into(),
                        raw,
                    },
                    Block::paragraph(vec![text("after"), sparkle]),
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
            {"type": "mediaSingle"},
            {"type": "mediaSingle", "attrs": {"layout": "wide"}},
            {"type": "mediaSingle", "attrs": 5, "content": 5},
            {"type": "table", "content": 5},
            {"type": "table", "content": [{"type": "tableRow", "content": [
                {"type": "tableCell", "attrs": {"colwidth": [9]}}]}, 5, {"content": [5]}]},
            {"type": "extension", "attrs": {"parameters": {"macroParams": 5}}},
            {"type": "layoutSection"},
        ]));
        assert!(same(&damaged, &damaged));
        assert_eq!(difference(&damaged, &damaged), None);
        let cell = json!({"type": "tableCell", "attrs": {"colspan": 65535, "colwidth": [9]}});
        let row = json!({"type": "tableRow", "content": vec![cell; 50]});
        let wide = read(&doc(json!([{"type": "table", "content": [row]}])));
        assert!(matches!(&wide[0], Block::Table { widths, .. } if widths.len() == MOST_COLUMNS));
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
        assert!(matches!(&blocks[7], Block::Paragraph { text: date, .. }
            if matches!(&date[..], [Inline::Unknown { kind, .. }] if kind == "date")));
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
        let at = |at| task_at(&before, at);
        let one = |words: &str, done: bool| TaskAt {
            local: Some(words.into()),
            done,
            words: words.into(),
        };
        assert_eq!(
            [0, 1, 2].map(at),
            [one("a", false), one("b", false), one("b", true)].map(Some)
        );
        assert_eq!(at(3), None);
    }

    /// A page with everything from the test site, as it came back after saving. `confluence_sent`
    /// is what went out.
    fn confluence() -> Value {
        serde_json::from_str(include_str!("adf/confluence.json")).unwrap()
    }

    fn confluence_sent() -> Value {
        serde_json::from_str(include_str!("adf/confluence_sent.json")).unwrap()
    }

    /// Goes through a node and everything in it.
    fn each(node: &mut Value, act: &mut impl FnMut(&mut Value)) {
        act(node);
        match node {
            Value::Array(all) => all.iter_mut().for_each(|it| each(it, act)),
            Value::Object(all) => all.values_mut().for_each(|it| each(it, act)),
            _ => {}
        }
    }

    #[test]
    fn everything_from_confluence() {
        let document = confluence();
        let blocks = read(&document);
        // Every block is one of ours. Unknown shows up in the names of its variants.
        let shown = format!("{blocks:?}");
        assert!(!shown.contains("Unknown {"), "{shown}");
        assert_eq!(blocks.len(), content(&document).len() + 1, "one caption");

        let Block::Heading { look: centred, .. } = &blocks[1] else {
            panic!("{:?}", blocks[1]);
        };
        assert_eq!(centred.align, Align::Center);
        let looks: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph { look, .. } if *look != Look::default() => Some(look),
                _ => None,
            })
            .map(|look| (look.align, look.indent, look.small))
            .collect();
        let expected = [
            (Align::Center, 0, false),
            (Align::End, 0, false),
            (Align::Start, 2, false),
            (Align::Start, 0, true),
            // The caption of a picture in the middle.
            (Align::Center, 0, false),
        ];
        assert_eq!(looks, expected);

        let layouts: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Layout { columns, look } => Some((
                    columns.iter().map(|it| it.width).collect::<Vec<_>>(),
                    look.width,
                    look.size,
                )),
                _ => None,
            })
            .collect();
        let expected = [
            (vec![100.], Width::Text, None),
            (vec![50., 50.], Width::Text, None),
            (vec![33.33, 66.66], Width::Text, None),
            (vec![25., 50., 25.], Width::Wide, None),
            (vec![20.; 5], Width::Full, Some(1800.)),
        ];
        assert_eq!(layouts, expected);

        let table = blocks.iter().find_map(|block| match block {
            Block::Table {
                rows,
                numbered: true,
                widths,
                id,
                look,
            } => Some((rows, widths, id, look)),
            _ => None,
        });
        let (rows, widths, id, look) = table.unwrap();
        assert_eq!(*widths, [200., 0.]);
        assert_eq!(id.as_deref(), Some("t1"));
        assert_eq!((look.width, look.size), (Width::Wide, Some(900.)));
        assert_eq!(rows[0][0].colour.as_deref(), Some("#deebff"));
        assert_eq!((rows[1][0].columns, rows[2][0].rows), (2, 2));

        let pictures = media_in(&blocks);
        let border = pictures[0].border.as_ref().unwrap();
        assert_eq!((border.size, &*border.colour), (2., "#091e4224"));
        assert_eq!(pictures[0].look.align, Align::Center);
        assert_eq!(pictures[1].look.align, Align::WrapStart);
        assert_eq!(pictures[1].look.size, Some(340.));
        assert_eq!(pictures[2].link.as_deref(), Some("https://example.com/p"));

        let cards: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Card {
                    embed,
                    source,
                    look,
                    ..
                } => Some((*embed, source.is_some(), look.size)),
                _ => None,
            })
            .collect();
        let is_wide = |block: &&Block| match block {
            Block::Code { look, .. } | Block::Expand { look, .. } => look.width == Width::Wide,
            _ => false,
        };
        assert_eq!(blocks.iter().filter(is_wide).count(), 2, "code and expand");
        // Only a list, without an address.
        let list = json!({"type": "blockCard", "attrs": {"datasource": {"id": "d"}}});
        assert!(matches!(
            &read(&doc(json!([list])))[..],
            [Block::Card {
                url: None,
                source: Some(_),
                ..
            }]
        ));
        assert_eq!(cards[..2], [(false, false, None), (true, false, Some(80.))]);
        assert!(cards.contains(&(false, true, None)));
    }

    #[test]
    fn macros() {
        let blocks = read(&confluence());
        let all: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Macro(it) => Some(it),
                _ => None,
            })
            .collect();
        let find = |key: &str| *all.iter().find(|it| it.key == key).unwrap();
        let toc = find("toc");
        assert_eq!(toc.app, "com.atlassian.confluence.macro.core");
        assert_eq!(toc.params.get("maxLevel"), Some("3"));
        assert_eq!(toc.params.raw["macroParams"]["maxLevel"]["value"], "3");
        assert!(toc.id.is_some() && toc.title.is_some() && toc.bodies.is_empty());
        let excerpt = find("excerpt");
        assert_eq!(excerpt.bodies, [vec![line("excerpt body")]]);
        assert_eq!(excerpt.look.width, Width::Wide);
        let tabs = [vec![line("first tab")], vec![line("second tab")]];
        assert_eq!(find("tabs").bodies, tabs);
        let html = find("html");
        assert_eq!(html.plain.as_deref(), Some("<b>x</b>"));
        assert!(html.params.text.is_empty());
        let charts = blocks.iter().filter(|it| matches!(it, Block::Chart(_)));
        assert_eq!(charts.count(), 1);

        let in_line = blocks.iter().find_map(|block| match block {
            Block::Paragraph { text, .. } => text.iter().find_map(|inline| match inline {
                Inline::Macro(it) => Some((text, it)),
                _ => None,
            }),
            _ => None,
        });
        let (text, anchor) = in_line.unwrap();
        assert_eq!(
            (&*anchor.key, anchor.params.get("")),
            ("anchor", Some("here"))
        );
        let asks = Inline::Placeholder("Say what it is about".into());
        assert!(text.contains(&asks));

        // Not as Confluence writes them, but still a macro.
        let odd = json!([
            {"type": "extension"},
            {"type": "extension", "attrs": {"extensionKey": "x", "parameters": {"macroParams":
                {"on": {"value": true}, "most": {"value": 5}, "none": {}, "odd": 3}}}},
            {"type": "bodiedExtension", "attrs": {"parameters": ""}},
        ]);
        let odd = read(&doc(odd));
        let Block::Macro(it) = &odd[1] else {
            panic!("{odd:?}");
        };
        let params = [("most", "5"), ("on", "true")].map(|(a, b)| (a.into(), b.into()));
        assert_eq!(it.params.text, params.into());
        assert!(matches!(&odd[2], Block::Macro(it) if it.bodies == [vec![]]));
    }

    #[test]
    fn same_after_saving() {
        let (sent, came) = (confluence_sent(), confluence());
        let all = content(&sent).iter().zip(content(&came));
        for (sent, came) in all {
            assert_eq!(difference(sent, came), None, "{sent}\n{came}");
        }
        assert!(same(&sent, &came) && same(&came, &sent));
        // Saving what came back changes nothing any more.
        assert!(sent != came);
    }

    #[test]
    fn not_the_same() {
        let whole = confluence();
        let is = |node: &Value, name: &str| node["type"] == name;
        /// Changes the first node for which `act` gives true.
        fn first(document: &Value, mut act: impl FnMut(&mut Value) -> bool) -> Value {
            let (mut out, mut done) = (document.clone(), false);
            each(&mut out, &mut |node| {
                done = done || node.is_object() && act(node);
            });
            assert!(done);
            out
        }
        let set = |name: &str, path: &str, to: Value| {
            first(&whole, |node| {
                let found = is(node, name).then(|| node.pointer_mut(path)).flatten();
                found.map(|it| *it = to.clone()).is_some()
            })
        };
        let macro_core = "/attrs/parameters/macroParams";
        let changed = [
            ("a letter", set("text", "/text", json!("Head."))),
            (
                "a comment",
                first(&whole, |node| {
                    let marks = node.get_mut("marks").and_then(Value::as_array_mut);
                    marks.is_some_and(|marks| {
                        let before = marks.len();
                        marks.retain(|mark| kind(mark) != "annotation");
                        marks.len() < before
                    })
                }),
            ),
            (
                "the width of a column",
                set("tableHeader", "/attrs/colwidth/0", json!(0.0)),
            ),
            (
                "colour of a cell",
                set("tableHeader", "/attrs/background", json!("#fff")),
            ),
            (
                "cells together",
                set("tableCell", "/attrs/colspan", json!(1)),
            ),
            (
                "column of a layout",
                set("layoutColumn", "/attrs/width", json!(90)),
            ),
            (
                "a parameter",
                set(
                    "extension",
                    &format!("{macro_core}/maxLevel/value"),
                    json!("4"),
                ),
            ),
            ("no parameters", set("extension", macro_core, json!({}))),
            (
                "one without a name",
                set("inlineExtension", macro_core, json!({})),
            ),
            (
                "which macro",
                set("extension", "/attrs/extensionKey", json!("children")),
            ),
            (
                "the look of a status",
                set("status", "/attrs/style", json!("subtle")),
            ),
            (
                "a date",
                set("date", "/attrs/timestamp", json!("1766793600000")),
            ),
            ("a person", set("mention", "/attrs/id", json!("70121:abd"))),
            (
                "size of a picture",
                set("mediaSingle", "/attrs/width", json!(17)),
            ),
            (
                "place of a picture",
                set("mediaSingle", "/attrs/layout", json!("wide")),
            ),
            ("another file", set("media", "/attrs/id", json!("x"))),
            (
                "a link",
                set(
                    "text",
                    "/marks/0/attrs/href",
                    json!("https://example.com/b"),
                ),
            ),
            (
                "a card",
                set("inlineCard", "/attrs/url", json!("https://example.com/b")),
            ),
            ("done", set("taskItem", "/attrs/state", json!("DONE"))),
            (
                "wide",
                set("layoutSection", "/marks/0/attrs/mode", json!("full-width")),
            ),
            ("a panel", set("panel", "/attrs/panelType", json!("error"))),
        ];
        for (what, other) in &changed {
            assert!(!same(&whole, other), "{what}");
            assert!(difference(other, &whole).is_some(), "{what}");
        }
        let page = |id: u64, behind: &str| {
            let url = format!("https://example.atlassian.net/wiki/spaces/A/pages/{id}{behind}");
            doc(json!([{"type": "blockCard", "attrs": {"url": url}}]))
        };
        assert!(same(&page(1, "/Old+title#Head"), &page(1, "#Head")));
        assert!(!same(&page(1, "/Title"), &page(2, "/Title")));
        assert!(!same(&page(1, "/Title#Head"), &page(1, "/Title")));
        assert!(!same(
            &page(1, "/Title?focusedCommentId=5"),
            &page(1, "/Title")
        ));
        // Only the first row counts. Without widths there, Confluence drops the others.
        let table = |first: Value, second: Value| {
            let cell = |width: Value| {
                json!({"type": "tableRow", "content": [
                    {"type": "tableCell", "attrs": {"colwidth": width}, "content": []}]})
            };
            doc(json!([{"type": "table", "content": [cell(first), cell(second)]}]))
        };
        let (some, none) = (json!([100]), json!([0]));
        assert!(same(
            &table(some.clone(), none.clone()),
            &table(some.clone(), json!([99]))
        ));
        assert!(!same(
            &table(none.clone(), some),
            &table(none.clone(), none)
        ));
    }

    #[test]
    fn where_it_differs() {
        let list = |last: Value| {
            doc(json!([
                {"type": "paragraph", "attrs": {"localId": "1"}},
                {"type": "bulletList", "content": [{"type": "listItem", "content": [last]}]},
            ]))
        };
        let paragraph =
            |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
        let was = list(paragraph("a"));
        assert_eq!(difference(&was, &was), None);
        let place = |now: &Value| difference(&was, now).unwrap();
        assert_eq!(
            place(&list(paragraph("b"))),
            "/content/1/content/0/content/0/content/0/text"
        );
        assert_eq!(
            place(&list(json!({"type": "rule"}))),
            "/content/1/content/0/content/0/type"
        );
        let heading = json!({"type": "heading", "attrs": {"level": 2}});
        assert_eq!(place(&list(heading)), "/content/1/content/0/content/0/type");
        let mut shorter = was.clone();
        shorter["content"].as_array_mut().unwrap().pop();
        assert_eq!(place(&shorter), "/content/1");
    }

    #[test]
    fn two_comments_on_one_word() {
        let blocks = read(&confluence());
        let texts = blocks.iter().filter_map(|block| match block {
            Block::Paragraph { text, .. } => Some(text),
            _ => None,
        });
        let comments = texts.flatten().filter_map(|inline| match inline {
            Inline::Text { text, marks } if !marks.comments.is_empty() => {
                let mut ids: Vec<_> = marks.comments.iter().map(|id| &id[..1]).collect();
                ids.sort();
                Some((&**text, ids))
            }
            _ => None,
        });
        let expected = [
            ("two ", vec!["1"]),
            ("three", vec!["1", "2"]),
            (" four", vec!["2"]),
            ("ab", vec!["3"]),
        ];
        assert_eq!(comments.collect::<Vec<_>>(), expected);
        let picture = json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {"id": "m"},
            "marks": [{"type": "annotation", "attrs": {"id": "c"}}]}]});
        assert_eq!(media_in(&read(&doc(json!([picture]))))[0].comments, ["c"]);
    }

    #[test]
    fn deep() {
        let mut text = json!({"type": "paragraph", "content": [{"type": "text", "text": "low"}]});
        for _ in 0..30 {
            text = json!({"type": "bulletList", "content": [
                {"type": "listItem", "content": [text]}]});
        }
        // As it comes from the site.
        let document: Value = serde_json::from_str(&doc(json!([text])).to_string()).unwrap();
        assert_eq!(plain(&document), "low");
        let mut blocks = read(&document);
        for _ in 0..30 {
            let Some(Block::List { mut items, .. }) = blocks.pop() else {
                panic!("a list");
            };
            blocks = items.remove(0);
        }
        assert_eq!(blocks, [line("low")]);
        assert!(same(&document, &document));
    }

    #[test]
    fn words_of_a_page() {
        let words = plain(&confluence());
        for text in [
            "excerpt body",
            "first tab second tab",
            "in a cell",
            "Caption",
            "column 4",
            "More hidden",
            "<b>x</b>",
            "in list",
        ] {
            assert!(words.contains(text), "{text}: {words}");
        }
        for not in ["maxLevel", "macroId", "app-of-nobody", "blue", "true"] {
            assert!(!words.contains(not), "{not}: {words}");
        }
    }

    #[test]
    fn anchors_of_a_page() {
        let heading = |words: &str| {
            json!({"type": "heading", "attrs": {"level": 2},
                "content": [{"type": "text", "text": words}]})
        };
        let anchor = json!({"type": "inlineExtension", "attrs": {"extensionKey": "anchor",
            "parameters": {"macroParams": {"": {"value": "here"}}}}});
        let column = json!({"type": "layoutColumn", "content": [heading("My plan")]});
        let document = doc(json!([
            heading("My plan"),
            heading(""),
            {"type": "paragraph", "content": [anchor]},
            {"type": "layoutSection", "content": [column]},
        ]));
        // A list of contents reads the document itself, and has to give the same addresses.
        for document in [&document, &confluence()] {
            let same = anchors_with(document, &mut |_, _| {});
            assert_eq!(anchors(&read(document)), same);
        }
        let found = anchors(&read(&document));
        let found = found.iter();
        let found: Vec<_> = found
            .map(|it| (&*it.name, it.level, &*it.words, it.block))
            .collect();
        let expected = [
            ("My-plan", Some(2), "My plan", 0),
            ("here", None, "", 2),
            ("My-plan.1", Some(2), "My plan", 3),
        ];
        assert_eq!(found, expected);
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
