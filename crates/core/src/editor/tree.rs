//! The blocks of a document, their JSON, and what may be inside what.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use serde_json::{Map, Value, json};

use super::line::Line;
use crate::adf::{self, Look, Macro, PanelKind};

/// A node as Jira wrote it. Its content is null, which keeps the order of the fields.
pub(super) type Shell = Map<String, Value>;

/// What a block is that is one piece, as far as that can be changed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Whole {
    /// Without a body, or with tabs.
    Macro,
    /// A macro that draws a table.
    Chart,
    /// A link with a block of its own.
    Card,
    Other,
}

/// Wider cells than this aren't real, and would take a lot of memory to count.
const WIDEST: u64 = 1000;

/// Copies share what is the same, so keeping an old version costs little. Two nodes that
/// share are equal for sure, which `is` tells.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Node {
    Text(Arc<TextNode>),
    Holder(Arc<HolderNode>),
    /// Something that is moved and removed as one: a rule, a picture, or what Jirst doesn't know.
    Whole(Arc<WholeNode>),
}

/// A block with text in it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct TextNode {
    /// Stays the same while this block exists.
    pub key: u64,
    pub kind: TextKind,
    pub line: Line,
    shell: Shell,
    /// The JSON it came from, until it changes.
    was: Option<Arc<Value>>,
}

/// A block with other blocks in it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct HolderNode {
    pub key: u64,
    pub kind: Holder,
    pub children: Vec<Node>,
    shell: Shell,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct WholeNode {
    pub key: u64,
    /// Jira's name for it, such as `rule` or `extension`.
    pub name: String,
    pub raw: Value,
}

impl WholeNode {
    pub(super) fn is_macro(&self) -> bool {
        matches!(self.kind(), Whole::Macro | Whole::Chart)
    }

    pub fn kind(&self) -> Whole {
        match &*self.name {
            "extension" | "bodiedExtension" | "multiBodiedExtension" => {
                match Macro::of(&self.raw["attrs"]).is_chart() {
                    true => Whole::Chart,
                    false => Whole::Macro,
                }
            }
            "blockCard" | "embedCard" => Whole::Card,
            _ => Whole::Other,
        }
    }

    /// It looks as if you can write in it, such as columns.
    pub fn has_text(&self) -> bool {
        fn has_text(node: &Value) -> bool {
            let inside = node["content"].as_array();
            node["type"] == "text" || inside.into_iter().flatten().any(has_text)
        }
        has_text(&self.raw)
    }
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum TextKind {
    Paragraph,
    /// 1 to 6.
    Heading(u8),
    Code {
        language: Option<String>,
    },
    Task {
        done: bool,
    },
    Decision,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Holder {
    Bullets,
    Numbers {
        first: u64,
    },
    Item,
    /// Its tasks, and for the ones a level deeper another `Tasks` after the task they belong to.
    Tasks,
    Decisions,
    Quote,
    Panel(PanelKind),
    Expand {
        title: String,
    },
    Table,
    Row,
    Cell {
        header: bool,
        columns: u16,
        rows: u16,
    },
    /// Columns next to each other.
    Layout,
    Column {
        /// In percent.
        width: f32,
    },
    /// A macro with a body. What it is, without the blocks in it.
    Macro(Arc<Macro>),
}

/// How many blocks can be in each other: 11 lists, each with an item. What is nested deeper stays in
/// one piece. Every level takes room on the stack, and Windows gives a program 1 MB of it.
pub(super) const DEEPEST: usize = 23;

/// Where blocks can be. Each takes other ones.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) enum Place {
    Document,
    Quote,
    Item,
    Panel,
    /// In the document itself. One in something else takes less: `Nested`.
    Expand,
    Nested,
    Cell,
    Column,
    Macro,
}

pub(super) fn new_key() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Jira asks for one on every task and decision.
pub(super) fn local_id() -> Value {
    let mut bytes = [0; 16];
    if getrandom::fill(&mut bytes).is_err() {
        bytes[..8].copy_from_slice(&new_key().to_be_bytes());
    }
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts = [0..8, 8..12, 12..16, 16..20, 20..32].map(|part| &hex[part]);
    parts.join("-").into()
}

impl Node {
    pub fn key(&self) -> u64 {
        match self {
            Node::Text(it) => it.key,
            Node::Holder(it) => it.key,
            Node::Whole(it) => it.key,
        }
    }

    /// Whether both are the same version of the same block.
    pub fn is(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Text(a), Node::Text(b)) => Arc::ptr_eq(a, b),
            (Node::Holder(a), Node::Holder(b)) => Arc::ptr_eq(a, b),
            (Node::Whole(a), Node::Whole(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub fn children(&self) -> &[Node] {
        match self {
            Node::Holder(it) => &it.children,
            _ => &[],
        }
    }

    pub(super) fn text(kind: TextKind, line: Line) -> Node {
        Node::Text(Arc::new(TextNode::new(kind, line)))
    }

    pub(super) fn blank() -> Node {
        Node::text(TextKind::Paragraph, Line::default())
    }

    pub(super) fn holder(kind: Holder, children: Vec<Node>) -> Node {
        Node::Holder(Arc::new(HolderNode::new(kind, children)))
    }

    pub(super) fn whole(raw: Value) -> Node {
        Node::Whole(Arc::new(WholeNode {
            key: new_key(),
            name: adf::kind(&raw).into(),
            raw,
        }))
    }

    /// Jira's name for what it is.
    pub(super) fn name(&self) -> &str {
        match self {
            Node::Text(it) => it.shell["type"].as_str().unwrap_or_default(),
            Node::Holder(it) => it.shell["type"].as_str().unwrap_or_default(),
            Node::Whole(it) => &it.name,
        }
    }

    pub fn kind(&self) -> Option<&Holder> {
        match self {
            Node::Holder(it) => Some(&it.kind),
            _ => None,
        }
    }

    pub(super) fn is_blank(&self) -> bool {
        matches!(self, Node::Text(it) if it.kind == TextKind::Paragraph && it.line.is_empty())
    }

    /// The blocks of a document, or of anything else that takes all kinds of them.
    pub(super) fn read_all(content: &[Value]) -> Vec<Node> {
        Node::read_inside(content, 0)
    }

    fn read_inside(content: &[Value], depth: usize) -> Vec<Node> {
        let read = |node| match adf::kind(node) {
            // Only part of a list or table, so it's damaged.
            "listItem" | "taskItem" | "decisionItem" | "tableRow" | "tableCell" | "tableHeader"
            | "layoutColumn" => Node::whole(node.clone()),
            _ => Node::read(node, depth),
        };
        content.iter().map(read).collect()
    }

    /// Whatever isn't as it should be stays in one piece, so it can't get damaged further.
    fn read(node: &Value, depth: usize) -> Node {
        let text = TextNode::read(node).map(|it| Node::Text(Arc::new(it)));
        text.or_else(|| Node::read_holder(node, depth))
            .unwrap_or_else(|| Node::whole(node.clone()))
    }

    fn read_holder(node: &Value, depth: usize) -> Option<Node> {
        if depth >= DEEPEST {
            return None;
        }
        let attrs = &node["attrs"];
        let kind = match adf::kind(node) {
            "bulletList" => Holder::Bullets,
            "orderedList" => Holder::Numbers {
                first: attrs["order"].as_u64().unwrap_or(1),
            },
            "listItem" => Holder::Item,
            "taskList" => Holder::Tasks,
            "decisionList" => Holder::Decisions,
            "table" => Holder::Table,
            "tableRow" => Holder::Row,
            name @ ("tableCell" | "tableHeader") => {
                let span = |name: &str| match &attrs[name] {
                    Value::Null => Some(1),
                    span => span.as_f64().map(|span| (span as u64).max(1)),
                };
                Holder::Cell {
                    header: name == "tableHeader",
                    columns: span("colspan").filter(|span| *span <= WIDEST)? as u16,
                    rows: span("rowspan")?.min(u16::MAX.into()) as u16,
                }
            }
            "blockquote" => Holder::Quote,
            "panel" => Holder::Panel(adf::panel_kind(attrs)),
            "expand" | "nestedExpand" => Holder::Expand {
                title: adf::string(&attrs["title"]).unwrap_or_default(),
            },
            "layoutSection" => Holder::Layout,
            "layoutColumn" => Holder::Column {
                width: attrs["width"].as_f64()? as f32,
            },
            "bodiedExtension" => Holder::Macro(Macro::of(attrs).into()),
            _ => return None,
        };
        let content = node["content"].as_array()?;
        let strict = |names: &[&str]| {
            let known = |child| names.contains(&adf::kind(child));
            let children = content.iter().map(|child| {
                let child = known(child).then(|| Node::read(child, depth + 1))?;
                // A child that turned out to be damaged.
                (!matches!(child, Node::Whole(_))).then_some(child)
            });
            children.collect::<Option<Vec<_>>>()
        };
        let children = match kind {
            Holder::Bullets | Holder::Numbers { .. } => strict(&["listItem"])?,
            Holder::Tasks => strict(&["taskItem", "taskList"])?,
            Holder::Decisions => strict(&["decisionItem"])?,
            Holder::Table => strict(&["tableRow"])?,
            Holder::Row => strict(&["tableCell", "tableHeader"])?,
            Holder::Layout => strict(&["layoutColumn"])?,
            _ => Node::read_inside(content, depth + 1),
        };
        let filled = !children.is_empty() || kind == Holder::Row;
        let node = HolderNode {
            key: new_key(),
            kind,
            children,
            shell: shell(node)?,
        };
        filled.then(|| Node::Holder(Arc::new(node)))
    }

    pub fn json(&self) -> Value {
        match self {
            Node::Text(it) => it.json(),
            Node::Holder(it) => {
                let mut node = it.shell.clone();
                let content = it.children.iter().map(Node::json).collect();
                node.insert("content".into(), Value::Array(content));
                node.into()
            }
            Node::Whole(it) => it.raw.clone(),
        }
    }

    /// A copy that can stand next to this one.
    pub(super) fn copy(&self) -> Node {
        match self {
            Node::Text(it) => {
                let mut copy = TextNode::clone(it);
                copy.key = new_key();
                if copy.forget_id() | copy.line.forget_ids() {
                    copy.was = None;
                }
                Node::Text(Arc::new(copy))
            }
            Node::Holder(it) => {
                let children = it.children.iter().map(Node::copy).collect();
                Node::Holder(Arc::new(it.like(children)))
            }
            Node::Whole(it) => {
                let mut raw = it.raw.clone();
                if it.is_macro()
                    && let Some(shell) = raw.as_object_mut()
                {
                    forget_id(shell);
                }
                Node::whole(raw)
            }
        }
    }

    /// A node can go anywhere again after this: what only fits in some places is left out. Marks
    /// that say nothing about the place stay, also unknown ones.
    fn fit_marks(self, place: Place) -> Node {
        let allowed: &[&str] = match &self {
            Node::Text(it) => place.marks(&it.kind),
            _ if place == Place::Document => &["breakout"],
            _ => &[],
        };
        let leaves =
            |mark: &Value| PLACED.contains(&adf::kind(mark)) && !allowed.contains(&adf::kind(mark));
        let has = |shell: &Shell| {
            let marks = shell.get("marks").and_then(Value::as_array);
            marks.into_iter().flatten().any(leaves)
        };
        let clean = |shell: &mut Shell| {
            if let Some(marks) = shell.get_mut("marks").and_then(Value::as_array_mut) {
                marks.retain(|mark| !leaves(mark));
            }
        };
        match self {
            Node::Text(mut it) if has(&it.shell) => {
                clean(&mut change(&mut it).shell);
                Node::Text(it)
            }
            Node::Holder(mut it) if has(&it.shell) => {
                clean(&mut Arc::make_mut(&mut it).shell);
                Node::Holder(it)
            }
            Node::Whole(it) if it.raw.as_object().is_some_and(has) => {
                let mut raw = it.raw.clone();
                raw.as_object_mut().map(clean);
                Node::Whole(Arc::new(WholeNode {
                    raw,
                    ..WholeNode::clone(&it)
                }))
            }
            it => it,
        }
    }
}

/// The marks that not every place takes.
const PLACED: [&str; 4] = ["fontSize", "alignment", "indentation", "breakout"];

/// A text to change. It no longer is what it was.
pub(super) fn change(node: &mut Arc<TextNode>) -> &mut TextNode {
    let node = Arc::make_mut(node);
    node.was = None;
    node
}

pub(super) fn shell(node: &Value) -> Option<Shell> {
    let field = |(name, value): (&String, &Value)| {
        let value = if name == "content" {
            &Value::Null
        } else {
            value
        };
        (name.clone(), value.clone())
    };
    let shell: Shell = node.as_object()?.iter().map(field).collect();
    let attrs = shell.get("attrs").is_none_or(Value::is_object);
    let marks = shell.get("marks").is_none_or(Value::is_array);
    (attrs && marks).then_some(shell)
}

fn set(shell: &mut Shell, name: &str, value: Value) {
    let attrs = shell.entry("attrs").or_insert_with(|| json!({}));
    if value.is_null() {
        attrs.as_object_mut().map(|attrs| attrs.remove(name));
    } else {
        attrs[name] = value;
    }
}

fn look(shell: &Shell) -> Look {
    adf::look_of(
        shell.get("attrs").unwrap_or(&Value::Null),
        shell.get("marks").unwrap_or(&Value::Null),
    )
}

/// A mark on a block. Without `attrs` it goes.
pub(super) fn set_mark(shell: &mut Shell, name: &str, attrs: Option<Value>) {
    let marks = shell.get("marks").and_then(Value::as_array);
    let mut marks = marks.cloned().unwrap_or_default();
    marks.retain(|mark| adf::kind(mark) != name);
    marks.extend(attrs.map(|attrs| json!({"type": name, "attrs": attrs})));
    if marks.is_empty() {
        shell.remove("marks");
    } else {
        shell.insert("marks".into(), marks.into());
    }
}

/// A size with at most two digits behind the point. A whole one is written as such.
pub(super) fn short(size: f32) -> Value {
    let size = (f64::from(size) * 100.).round() / 100.;
    match size.fract() == 0. {
        true => json!(size as i64),
        false => json!(size),
    }
}

/// Takes the id away, or gives a new one where Jira asks for it. Says whether that did anything.
fn forget_id(shell: &mut Shell) -> bool {
    let name = shell["type"].as_str().unwrap_or_default();
    if matches!(
        name,
        "taskList" | "taskItem" | "decisionList" | "decisionItem"
    ) {
        set(shell, "localId", local_id());
        return true;
    }
    let attrs = shell.get_mut("attrs").and_then(Value::as_object_mut);
    attrs.is_some_and(|attrs| attrs.remove("localId").is_some())
}

/// Another kind for a node. Only its id stays.
fn new_shell(name: &str, old: &Shell) -> Shell {
    let mut shell = Shell::new();
    shell.insert("type".into(), name.into());
    let id = old
        .get("attrs")
        .map_or(Value::Null, |attrs| attrs["localId"].clone());
    if !id.is_null() {
        set(&mut shell, "localId", id);
    } else {
        forget_id(&mut shell);
    }
    shell
}

impl TextNode {
    pub(super) fn new(kind: TextKind, line: Line) -> TextNode {
        let mut node = TextNode {
            key: new_key(),
            kind: TextKind::Paragraph,
            line,
            shell: new_shell("paragraph", &Shell::new()),
            was: None,
        };
        node.set_kind(kind);
        node
    }

    fn read(node: &Value) -> Option<TextNode> {
        let attrs = &node["attrs"];
        let kind = match adf::kind(node) {
            "paragraph" => TextKind::Paragraph,
            "heading" => {
                let level = attrs["level"].as_u64()?;
                TextKind::Heading((1..=6).contains(&level).then_some(level as u8)?)
            }
            "codeBlock" => TextKind::Code {
                language: adf::string(&attrs["language"]),
            },
            "taskItem" => TextKind::Task {
                done: attrs["state"] == "DONE",
            },
            "decisionItem" => TextKind::Decision,
            _ => return None,
        };
        let content = match node.get("content") {
            Some(content) => content.as_array()?,
            None => &Vec::new(),
        };
        let line = if matches!(kind, TextKind::Code { .. }) {
            let texts = content.iter().map(|text| text["text"].as_str());
            Line::plain(texts.collect::<Option<String>>()?)
        } else {
            Line::read(content)
        };
        Some(TextNode {
            key: new_key(),
            kind,
            line,
            shell: shell(node)?,
            was: Some(Arc::new(node.clone())),
        })
    }

    fn json(&self) -> Value {
        if let Some(was) = &self.was {
            return Value::clone(was);
        }
        let mut node = self.shell.clone();
        let content = match &self.kind {
            _ if self.line.is_empty() => Vec::new(),
            TextKind::Code { .. } => vec![json!({"type": "text", "text": self.line.text})],
            _ => self.line.write(),
        };
        if content.is_empty() {
            node.remove("content");
        } else {
            node.insert("content".into(), content.into());
        }
        node.into()
    }

    pub(super) fn is_same(&self, other: &TextNode) -> bool {
        self.key == other.key && self.line == other.line && self.shell == other.shell
    }

    /// Where it stands, and if its letters are small.
    pub fn look(&self) -> Look {
        look(&self.shell)
    }

    /// Gives it a mark of its own, such as an alignment, or takes that away.
    pub(super) fn set_mark(&mut self, name: &str, attrs: Option<Value>) {
        set_mark(&mut self.shell, name, attrs);
    }

    pub fn is_code(&self) -> bool {
        matches!(self.kind, TextKind::Code { .. })
    }

    fn forget_id(&mut self) -> bool {
        forget_id(&mut self.shell)
    }

    /// Another kind in the same place, without the marks that this kind can't have there.
    pub(super) fn turn(&mut self, kind: TextKind, place: Place) {
        self.set_kind(kind);
        let allowed = place.marks(&self.kind);
        for name in PLACED.into_iter().filter(|name| !allowed.contains(name)) {
            set_mark(&mut self.shell, name, None);
        }
    }

    /// Only the kind. The caller makes sure that the text can be in it.
    pub(super) fn set_kind(&mut self, kind: TextKind) {
        let name = match kind {
            TextKind::Paragraph => "paragraph",
            TextKind::Heading(_) => "heading",
            TextKind::Code { .. } => "codeBlock",
            TextKind::Task { .. } => "taskItem",
            TextKind::Decision => "decisionItem",
        };
        if self.shell["type"] != name {
            let marks = self.shell.remove("marks");
            let before = std::mem::replace(&mut self.kind, TextKind::Paragraph);
            self.shell = new_shell(name, &self.shell);
            let line = |kind: &TextKind| matches!(kind, TextKind::Paragraph | TextKind::Heading(_));
            if let Some(mut marks) = marks.filter(|_| line(&before) && line(&kind)) {
                if let Some(marks) = marks.as_array_mut() {
                    marks.retain(|mark| adf::kind(mark) != "fontSize");
                }
                self.shell.insert("marks".into(), marks);
            }
        }
        match &kind {
            TextKind::Paragraph => {}
            TextKind::Heading(level) => set(&mut self.shell, "level", json!(level)),
            TextKind::Code { language } => set(&mut self.shell, "language", json!(language)),
            TextKind::Task { done } => {
                let state = if *done { "DONE" } else { "TODO" };
                set(&mut self.shell, "state", state.into());
            }
            TextKind::Decision => set(&mut self.shell, "state", "DECIDED".into()),
        }
        self.kind = kind;
    }

    /// Takes off what comes after a place, as a block of the same kind.
    pub(super) fn split_off(&mut self, at: usize) -> TextNode {
        let mut after = self.clone();
        after.key = new_key();
        after.forget_id();
        after.line = self.line.slice(at..self.line.text.len());
        self.line = self.line.slice(0..at);
        after
    }
}

impl HolderNode {
    /// Whether Jira shows a column with row numbers in front of this table.
    pub fn is_numbered(&self) -> bool {
        let attrs = self.shell.get("attrs");
        attrs.is_some_and(|attrs| attrs["isNumberColumnEnabled"] == true)
    }

    /// Whether the columns of a table keep their widths on a narrow screen.
    pub fn has_fixed_widths(&self) -> bool {
        self.attrs()["displayMode"] == "fixed"
    }

    /// The colour that someone gave a cell.
    pub fn colour(&self) -> Option<&str> {
        self.attrs()["background"].as_str()
    }

    /// Where it stands and how wide it is.
    pub fn look(&self) -> Look {
        look(&self.shell)
    }

    pub(super) fn marks(&self) -> &[Value] {
        let marks = self.shell.get("marks").and_then(Value::as_array);
        marks.map_or(&[], Vec::as_slice)
    }

    /// Its attributes as in the document, or null.
    pub fn attrs(&self) -> &Value {
        self.shell.get("attrs").unwrap_or(&Value::Null)
    }

    pub(super) fn attr(&self, name: &str) -> &Value {
        &self.attrs()[name]
    }

    /// Null takes it away.
    pub(super) fn set_attr(&mut self, name: &str, value: Value) {
        set(&mut self.shell, name, value);
        if let Holder::Macro(_) = self.kind {
            self.kind = Holder::Macro(Macro::of(&self.shell["attrs"]).into());
        }
    }

    pub(super) fn set_mark(&mut self, name: &str, attrs: Option<Value>) {
        set_mark(&mut self.shell, name, attrs);
    }

    /// A macro around blocks, from its attributes.
    pub(super) fn of_macro(attrs: Value, children: Vec<Node>) -> HolderNode {
        let mut shell = Shell::new();
        shell.insert("type".into(), "bodiedExtension".into());
        let kind = Holder::Macro(Macro::of(&attrs).into());
        shell.insert("attrs".into(), attrs);
        HolderNode {
            key: new_key(),
            kind,
            children,
            shell,
        }
    }

    pub(super) fn new(kind: Holder, children: Vec<Node>) -> HolderNode {
        let mut node = HolderNode {
            key: new_key(),
            kind: Holder::Item,
            children,
            shell: new_shell("listItem", &Shell::new()),
        };
        node.set_kind(kind);
        node
    }

    /// Without looking at its children.
    pub(super) fn is_same(&self, other: &HolderNode) -> bool {
        self.key == other.key && self.shell == other.shell
    }

    /// Another one of the same kind, with other content.
    pub(super) fn like(&self, children: Vec<Node>) -> HolderNode {
        let mut shell = self.shell.clone();
        forget_id(&mut shell);
        HolderNode {
            key: new_key(),
            kind: self.kind.clone(),
            children,
            shell,
        }
    }

    /// A numbered list that was split goes on where the first part stopped.
    pub(super) fn count_on(&mut self, first: &Holder, items: usize) {
        if let Holder::Numbers { first } = first {
            let first = first.saturating_add(items as u64);
            self.set_kind(Holder::Numbers { first });
        }
    }

    pub(super) fn set_kind(&mut self, kind: Holder) {
        let name = match &kind {
            Holder::Bullets => "bulletList",
            Holder::Numbers { .. } => "orderedList",
            Holder::Item => "listItem",
            Holder::Tasks => "taskList",
            Holder::Decisions => "decisionList",
            Holder::Quote => "blockquote",
            Holder::Panel(_) => "panel",
            Holder::Expand { .. } if self.shell["type"] == "nestedExpand" => "nestedExpand",
            Holder::Expand { .. } => "expand",
            Holder::Table => "table",
            Holder::Row => "tableRow",
            Holder::Cell { header: true, .. } => "tableHeader",
            Holder::Cell { header: false, .. } => "tableCell",
            Holder::Layout => "layoutSection",
            Holder::Column { .. } => "layoutColumn",
            // Made with `of_macro`, and never something else.
            Holder::Macro(_) => "bodiedExtension",
        };
        let cell = |kind: &Holder| matches!(kind, Holder::Cell { .. });
        if cell(&kind) && cell(&self.kind) {
            self.shell["type"] = name.into();
        } else if self.shell["type"] != name {
            self.shell = new_shell(name, &self.shell);
        }
        let shell = &mut self.shell;
        match &kind {
            Holder::Numbers { first } if self.kind != kind => {
                let order = if *first == 1 {
                    Value::Null
                } else {
                    json!(first)
                };
                set(shell, "order", order);
            }
            Holder::Panel(panel) if self.kind != kind => {
                let name = match panel {
                    PanelKind::Info => "info",
                    PanelKind::Note => "note",
                    PanelKind::Tip => "tip",
                    PanelKind::Warning => "warning",
                    PanelKind::Error => "error",
                    PanelKind::Success => "success",
                    PanelKind::Custom { .. } => "custom",
                };
                set(shell, "panelType", name.into());
                let (icon, colour) = match panel {
                    PanelKind::Custom { icon, colour } => (json!(icon), json!(colour)),
                    _ => (Value::Null, Value::Null),
                };
                for other in ["panelIcon", "panelIconId"] {
                    set(shell, other, Value::Null);
                }
                set(shell, "panelIconText", icon);
                set(shell, "panelColor", colour);
            }
            Holder::Column { width } if self.kind != kind => {
                set(shell, "width", short(*width));
            }
            Holder::Expand { title } if self.kind != kind => {
                set(shell, "title", json!(title));
            }
            Holder::Table if self.kind != kind => {
                set(shell, "isNumberColumnEnabled", json!(false));
                set(shell, "layout", "default".into());
            }
            Holder::Cell { columns, rows, .. } => {
                let (had_columns, had_rows) = match &self.kind {
                    Holder::Cell { columns, rows, .. } => (*columns, *rows),
                    _ => (1, 1),
                };
                if *columns != had_columns {
                    set(shell, "colspan", json!(columns));
                }
                if *rows != had_rows {
                    set(shell, "rowspan", json!(rows));
                }
            }
            _ => {}
        }
        self.kind = kind;
    }

    /// Makes room for a column in a cell over several ones, or takes one away.
    pub(super) fn change_columns(&mut self, at: usize, more: bool) {
        let Holder::Cell {
            header,
            columns,
            rows,
        } = self.kind
        else {
            return;
        };
        let widths = self.shell.get_mut("attrs");
        let widths = widths.and_then(|attrs| attrs.get_mut("colwidth"));
        if let Some(widths) = widths.and_then(Value::as_array_mut) {
            if more {
                widths.insert(at.min(widths.len()), json!(0));
            } else if at < widths.len() {
                widths.remove(at);
            }
        }
        let columns = if more {
            columns.saturating_add(1)
        } else {
            columns - 1
        };
        self.set_kind(Holder::Cell {
            header,
            columns,
            rows,
        });
    }
}

impl Holder {
    pub(super) fn is_list(&self) -> bool {
        matches!(
            self,
            Holder::Bullets | Holder::Numbers { .. } | Holder::Tasks | Holder::Decisions
        )
    }

    /// The place inside it, if any block can be there. `outer` is where it is itself.
    pub(super) fn inside(&self, outer: Place) -> Option<Place> {
        Some(match self {
            Holder::Item => Place::Item,
            Holder::Quote => Place::Quote,
            Holder::Panel(_) => Place::Panel,
            Holder::Expand { .. } if outer.takes_outer_expand() => Place::Expand,
            Holder::Expand { .. } => Place::Nested,
            Holder::Cell { .. } => Place::Cell,
            Holder::Column { .. } => Place::Column,
            Holder::Macro(_) => Place::Macro,
            _ => return None,
        })
    }
}

impl Place {
    /// Whether an expand here is one that can have tables and other expands in it.
    fn takes_outer_expand(self) -> bool {
        matches!(self, Place::Document | Place::Column)
    }

    /// Whether new blocks stay in here, also when this doesn't take them. Half a cell, column or
    /// macro would be something else.
    pub(super) fn is_closed(self) -> bool {
        matches!(self, Place::Cell | Place::Column | Place::Macro)
    }

    /// Which of the marks in `PLACED` a text here can have.
    pub(super) fn marks(self, kind: &TextKind) -> &'static [&'static str] {
        match (kind, self) {
            (TextKind::Paragraph, Place::Document | Place::Column) => {
                &["fontSize", "alignment", "indentation"]
            }
            (TextKind::Paragraph, Place::Cell) => &["fontSize", "alignment"],
            (TextKind::Paragraph, Place::Quote) => &[],
            (TextKind::Paragraph, _) => &["fontSize"],
            (TextKind::Heading(_), Place::Document | Place::Column | Place::Cell) => {
                &["alignment", "indentation"]
            }
            (TextKind::Code { .. }, Place::Document) => &["breakout"],
            _ => &[],
        }
    }

    /// What Jira and Confluence take here, from Atlassian's published schema. The only table of
    /// this: a test compares it with that schema.
    pub(super) fn takes(self, name: &str) -> bool {
        match name {
            "paragraph" | "bulletList" | "orderedList" | "codeBlock" | "mediaSingle"
            | "extension" => true,
            "mediaGroup" => self != Place::Item,
            "taskList" => self != Place::Quote,
            "heading" | "rule" | "decisionList" => !matches!(self, Place::Quote | Place::Item),
            "blockCard" => !matches!(self, Place::Quote | Place::Item | Place::Nested),
            "embedCard" => !matches!(
                self,
                Place::Quote | Place::Item | Place::Panel | Place::Nested
            ),
            "panel" | "blockquote" => !matches!(self, Place::Quote | Place::Item | Place::Panel),
            "expand" | "nestedExpand" => {
                matches!(
                    self,
                    Place::Document | Place::Expand | Place::Cell | Place::Column
                )
            }
            "table" => matches!(
                self,
                Place::Document | Place::Expand | Place::Column | Place::Macro
            ),
            "bodiedExtension" => matches!(self, Place::Document | Place::Column),
            // Parts of something else.
            "listItem" | "taskItem" | "decisionItem" | "tableRow" | "tableCell" | "tableHeader"
            | "layoutColumn" => false,
            _ => self == Place::Document,
        }
    }
}

/// Whether nobody but Jira knows where this can be.
fn is_unknown(node: &Node) -> bool {
    const KNOWN: [&str; 7] = [
        "rule",
        "mediaGroup",
        "blockCard",
        "embedCard",
        "syncBlock",
        "bodiedExtension",
        "layoutSection",
    ];
    matches!(node, Node::Whole(it) if !KNOWN.contains(&&*it.name))
}

/// Whether all that is in a block can be there too when the block itself is in this place.
/// Otherwise `fit` takes it apart.
pub(super) fn keeps_all(node: &Node, place: Place) -> bool {
    let inside = node.kind().and_then(|kind| kind.inside(place));
    node.children().iter().all(|child| {
        let stays = inside.is_none_or(|inside| inside.takes(child.name()) || is_placed(child));
        stays && keeps_all(child, inside.unwrap_or(place))
    })
}

/// Whether there is a macro with text in it, however deep. That can't be in another one.
pub(super) fn has_macro(node: &Node) -> bool {
    matches!(node.name(), "bodiedExtension" | "multiBodiedExtension")
        || node.children().iter().any(has_macro)
}

/// What moves along with the block it is in, also when the schema doesn't have it there.
/// Confluence can have a macro where the schema has none, such as in a cell.
fn is_placed(node: &Node) -> bool {
    matches!(node.kind(), Some(Holder::Macro(_))) || is_unknown(node)
}

/// Makes blocks into ones that a place takes. What can't be there at all goes to `left`.
pub(super) fn fit(nodes: Vec<Node>, place: Place, left: &mut Vec<Node>) -> Vec<Node> {
    fit_all(nodes, place, left, false)
}

/// The same for what was in a cell already: a macro with text in it stays, as Confluence lets it.
pub(super) fn fit_from_cell(nodes: Vec<Node>, left: &mut Vec<Node>) -> Vec<Node> {
    fit_all(nodes, Place::Cell, left, true)
}

/// `inside`: the blocks were in a place like this already, and only move along with it.
fn fit_all(nodes: Vec<Node>, place: Place, left: &mut Vec<Node>, inside: bool) -> Vec<Node> {
    let mut out = Vec::new();
    for node in nodes {
        if !place.takes(node.name()) && !(inside && is_placed(&node)) {
            match &node {
                // Its settings would be gone.
                Node::Holder(it) if matches!(it.kind, Holder::Macro(_)) => left.push(node),
                Node::Text(it) => {
                    let mut it = it.clone();
                    change(&mut it).set_kind(TextKind::Paragraph);
                    out.push(Node::Text(it).fit_marks(place));
                }
                Node::Holder(it) => {
                    if let Holder::Expand { title } = &it.kind
                        && !title.is_empty()
                    {
                        out.push(Node::text(TextKind::Paragraph, Line::plain(title)));
                    }
                    out.extend(fit(it.children.clone(), place, left));
                }
                Node::Whole(it) if matches!(&*it.name, "blockCard" | "embedCard") => {
                    let card = json!({"type": "inlineCard", "attrs": it.raw["attrs"]});
                    match adf::inline(&card) {
                        adf::Inline::Link { url } => {
                            let card = json!({"type": "inlineCard", "attrs": {"url": url}});
                            out.push(Node::text(TextKind::Paragraph, Line::atom(card)));
                        }
                        _ => left.push(node),
                    }
                }
                // Nobody misses a line between two parts of a list.
                Node::Whole(it) if it.name == "rule" => {}
                Node::Whole(_) => left.push(node),
            }
            continue;
        }
        let node = match node {
            Node::Holder(it) => Node::Holder(fit_children(it, place, left)),
            node => node,
        };
        if !matches!(&node, Node::Holder(it) if it.children.is_empty()) {
            out.push(node.fit_marks(place));
        }
    }
    out
}

fn fit_children(
    mut holder: Arc<HolderNode>,
    outer: Place,
    left: &mut Vec<Node>,
) -> Arc<HolderNode> {
    if let Holder::Expand { .. } = holder.kind {
        let name = if outer.takes_outer_expand() {
            "expand"
        } else {
            "nestedExpand"
        };
        if holder.shell["type"] != name {
            let shell = &mut Arc::make_mut(&mut holder).shell;
            shell["type"] = name.into();
            shell.entry("attrs").or_insert_with(|| json!({}));
        }
    }
    let Some(place) = holder.kind.inside(outer) else {
        let children = holder.children.iter().cloned().map(|child| match child {
            Node::Holder(it) => Node::Holder(fit_children(it, outer, left)),
            child => child,
        });
        let children: Vec<_> = children
            .filter(|child| !matches!(child, Node::Holder(it) if it.children.is_empty() && it.kind != Holder::Row))
            .collect();
        put(&mut holder, children);
        return holder;
    };
    let mut children = fit_all(holder.children.clone(), place, left, true);
    if children.is_empty() {
        children.push(Node::blank());
    }
    put(&mut holder, children);
    holder
}

/// Changes the children only when they are other ones.
pub(super) fn put(holder: &mut Arc<HolderNode>, children: Vec<Node>) {
    let same = children.len() == holder.children.len()
        && children.iter().zip(&holder.children).all(|(a, b)| a.is(b));
    if !same {
        Arc::make_mut(holder).children = children;
    }
}

/// Where a node is: which child of the document, which child of that, and so on.
pub(super) type Path = Vec<usize>;

pub(super) fn find(nodes: &[Node], key: u64) -> Option<Path> {
    nodes.iter().enumerate().find_map(|(i, node)| {
        if node.key() == key {
            return Some(vec![i]);
        }
        let mut path = find(node.children(), key)?;
        path.insert(0, i);
        Some(path)
    })
}

pub(super) fn node_at<'a>(nodes: &'a [Node], path: &[usize]) -> Option<&'a Node> {
    let (first, rest) = path.split_first()?;
    let node = nodes.get(*first)?;
    if rest.is_empty() {
        return Some(node);
    }
    node_at(node.children(), rest)
}

pub(super) fn node_at_mut<'a>(nodes: &'a mut [Node], path: &[usize]) -> Option<&'a mut Node> {
    let (first, rest) = path.split_first()?;
    let node = nodes.get_mut(*first)?;
    if rest.is_empty() {
        return Some(node);
    }
    match node {
        Node::Holder(it) => node_at_mut(&mut Arc::make_mut(it).children, rest),
        _ => None,
    }
}

/// The first or last leaf in some nodes.
pub(super) fn end_leaf(nodes: &[Node], last: bool) -> Option<Path> {
    let inside = |i: usize| match &nodes[i] {
        Node::Holder(it) => {
            let mut path = end_leaf(&it.children, last)?;
            path.insert(0, i);
            Some(path)
        }
        _ => Some(vec![i]),
    };
    if last {
        (0..nodes.len()).rev().find_map(inside)
    } else {
        (0..nodes.len()).find_map(inside)
    }
}

/// The leaf after or before a node.
pub(super) fn next_leaf(nodes: &[Node], path: &[usize], forward: bool) -> Option<Path> {
    let (first, rest) = path.split_first()?;
    if !rest.is_empty()
        && let Some(mut inside) = next_leaf(nodes.get(*first)?.children(), rest, forward)
    {
        inside.insert(0, *first);
        return Some(inside);
    }
    let (from, others) = if forward {
        (first + 1, nodes.get(first + 1..)?)
    } else {
        (0, nodes.get(..*first)?)
    };
    let mut path = end_leaf(others, !forward)?;
    path[0] += from;
    Some(path)
}
