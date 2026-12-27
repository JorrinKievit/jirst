//! Rich text to Markdown and back, for writing in a plain text field.

use std::{cell::RefCell, collections::HashMap, thread};

use markdown::{
    Constructs, ParseOptions,
    mdast::{List, ListItem, Node},
};
use serde_json::{Value, json};

use super::{content, is_safe_link, is_text, join, kind, same};

/// Lists nested deeper than this are put on this level. Jira's own editor stops at 6,
/// and JSON that is nested too deep can't be read back.
const DEEPEST_LIST: usize = 20;
/// Jira takes no longer text than this.
const LONGEST: usize = 32_767;
/// Bold in italic in bold and so on, as deep as fits in `LONGEST`. The system only
/// hands out the part that is used.
const STACK: usize = 256 << 20;

/// The document as Markdown, or `None` when something in it would get lost.
///
/// Blank paragraphs, spaces at the ends of lines and the difference between an emoji
/// and its character don't count as lost.
pub fn to_markdown(document: &Value) -> Option<String> {
    on_parser(|| {
        let document = tidy(document);
        // A `*` right next to a `**` can be read in two ways. Then `_` often works.
        ['*', '_'].into_iter().find_map(|italic| {
            let (file, one_line) = (false, false);
            let markdown = Writer {
                italic,
                file,
                one_line,
            }
            .blocks(content(&document));
            let back = doc(parse(&markdown, Origin::Typed)?);
            same(&back, &document).then_some(markdown)
        })
    })
}

/// The document for a file that other programs read. Always gives something: what Markdown has no
/// signs for is only its words. It also takes tables, tasks, and a `media` with `url` and `alt`.
pub(crate) fn to_file(document: &Value) -> Option<String> {
    on_parser(|| {
        let writer = Writer {
            italic: '*',
            file: true,
            one_line: false,
        };
        Some(writer.blocks(content(&tidy(document))))
    })
}

/// Every text gives a document that Jira accepts. What isn't Markdown stays text.
pub fn from_markdown(text: &str) -> Value {
    let source = text.replace("\r\n", "\n").replace('\r', "\n");
    doc(on_parser(|| parse(&source, Origin::Typed)).unwrap_or_else(|| only_text(&source)))
}

/// The blocks of a text that was pasted. Tables and task lists count here too: nobody types
/// those by hand without meaning them, and the editor can show them.
pub(crate) fn from_pasted(text: &str) -> Vec<Value> {
    let source = text.replace("\r\n", "\n").replace('\r', "\n");
    on_parser(|| parse(&source, Origin::Pasted)).unwrap_or_else(|| only_text(&source))
}

/// The blocks of a file with Markdown, where everything counts that a page can show. `None` when it
/// can't be read as Markdown. Pictures and links keep the address that they have in the file.
pub(crate) fn from_file(text: &str) -> Option<Parsed> {
    let source = text.replace("\r\n", "\n").replace('\r', "\n");
    on_parser(|| read(&source, Origin::File))
}

pub(crate) fn only_text(source: &str) -> Vec<Value> {
    let paragraphs = source.split("\n\n").map(|text| text.trim_matches('\n'));
    let paragraph = |text| {
        let mut content = Vec::new();
        add_text(text, &[], &mut content);
        json!({"type": "paragraph", "content": content})
    };
    let filled = paragraphs.filter(|text| !text.is_empty());
    filled.map(paragraph).collect()
}

fn doc(blocks: Vec<Value>) -> Value {
    json!({"type": "doc", "version": 1, "content": blocks})
}

/// Runs something that parses Markdown on a thread of its own. The parser calls itself for
/// every level, so a pasted text could overflow the stack. It also has a bug that makes it
/// panic, which then gives `None`.
fn on_parser<T: Send>(work: impl FnOnce() -> Option<T> + Send) -> Option<T> {
    thread::scope(|scope| {
        let parser = thread::Builder::new().stack_size(STACK);
        parser.spawn_scoped(scope, work).ok()?.join().ok()?
    })
}

/// Whether a line can start more than 100 quotes and lists in each other, which takes
/// the parser seconds.
fn is_very_deep(line: &str) -> bool {
    let (mut levels, mut spaces) = (0, 0);
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            ' ' => spaces += 1,
            '\t' => spaces += 4,
            '0'..='9' => {}
            '>' | '-' | '+' | '*' | '.' | ')'
                if c == '>' || rest.peek().is_none_or(|c| c.is_whitespace()) =>
            {
                // Every two spaces in front can belong to a list that started above.
                levels += 1 + spaces / 2;
                spaces = 0;
            }
            _ => break,
        }
    }
    levels > 100
}

/// What was Markdown written for?
#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Typed,
    Pasted,
    File,
}

/// Whether marks can be in each other too deep for the parser. A blank line ends them all.
fn is_too_deep(source: &str) -> bool {
    source.split("\n\n").any(|part| {
        let marks = part
            .bytes()
            .filter(|c| matches!(c, b'*' | b'_' | b'[' | b'~'));
        marks.count() > LONGEST
    })
}

/// The blocks, and what the html in between them has for whoever reads the file.
#[derive(Default)]
pub(crate) struct Parsed {
    pub blocks: Vec<Value>,
    /// The names of tags that have no place in a page.
    pub lost: Vec<String>,
    pub links: Vec<String>,
}

fn parse(source: &str, from: Origin) -> Option<Vec<Value>> {
    read(source, from).map(|it| it.blocks)
}

/// Only call this through `on_parser`.
fn read(source: &str, from: Origin) -> Option<Parsed> {
    let (file, tables) = (from == Origin::File, from != Origin::Typed);
    let is_too_much = match file {
        true => is_too_deep(source),
        false => source.chars().count() > LONGEST,
    };
    if is_too_much || source.lines().any(is_very_deep) {
        return None;
    }
    let options = ParseOptions {
        constructs: Constructs {
            gfm_autolink_literal: true,
            gfm_strikethrough: true,
            gfm_table: tables,
            gfm_task_list_item: tables,
            frontmatter: file,
            // Off, because these would hide or change something that was typed.
            character_reference: file,
            code_indented: file,
            definition: file,
            heading_setext: file,
            html_flow: file,
            html_text: file,
            label_start_image: file,
            ..Constructs::default()
        },
        gfm_strikethrough_single_tilde: false,
        ..ParseOptions::default()
    };
    let Ok(Node::Root(root)) = markdown::to_mdast(source, &options) else {
        return None;
    };
    let mut blocks = Vec::new();
    let mut addresses = HashMap::new();
    if file {
        add_addresses(&root.children, &mut addresses);
    }
    let reader = Reader {
        source,
        file,
        addresses,
        html: RefCell::default(),
    };
    reader.blocks(&root.children, Place::Document, 0, &mut blocks);
    let mut parsed = reader.html.into_inner();
    parsed.blocks = blocks;
    Some(parsed)
}

/// Puts the box back in front of an item that can't be a task.
fn put_box(item: &mut Value, done: bool) {
    let mark = json!({"type": "text", "text": if done { "[x] " } else { "[ ] " }});
    let Some(blocks) = item["content"].as_array_mut() else {
        return;
    };
    match blocks.first_mut() {
        Some(first) if kind(first) == "paragraph" => {
            let mut words = vec![mark];
            words.extend(content(first).iter().cloned());
            first["content"] = join(words).into();
        }
        _ => blocks.insert(0, json!({"type": "paragraph", "content": [mark]})),
    }
}

/// Whether all of a list are tasks of one line, with only such lists below them.
fn is_tasks(list: &List) -> bool {
    list.children.iter().all(|item| {
        let Node::ListItem(item) = item else {
            return false;
        };
        let line = match item.children.first() {
            None => true,
            // A task has only words.
            Some(line) => matches!(line, Node::Paragraph(_)) && !has_picture(line),
        };
        let rest = item.children.iter().skip(1);
        let mut below = rest.map(|it| matches!(it, Node::List(list) if is_tasks(list)));
        item.checked.is_some() && line && below.all(|it| it)
    })
}

/// Where a block sits. Jira allows headings, quotes and rules only in the document itself.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Document,
    /// Here Jira has no tasks either.
    Quote,
    Inside,
}

struct Reader<'a> {
    source: &'a str,
    file: bool,
    /// Where `[words][name]` goes. The first with a name counts.
    addresses: HashMap<&'a str, &'a str>,
    /// What came out of the html, without its blocks.
    html: RefCell<Parsed>,
}

fn add_addresses<'a>(nodes: &'a [Node], out: &mut HashMap<&'a str, &'a str>) {
    for node in nodes {
        if let Node::Definition(it) = node {
            out.entry(&it.identifier).or_insert(&it.url);
        }
        add_addresses(node.children().map_or(&[][..], Vec::as_slice), out);
    }
}

fn has_picture(node: &Node) -> bool {
    matches!(node, Node::Image(_) | Node::ImageReference(_))
        || matches!(node, Node::Html(it) if is_tag(&it.value, "img"))
        || node.children().into_iter().flatten().any(has_picture)
}

/// A line, with the pictures in it as blocks of their own.
fn split(line: Value) -> Vec<Value> {
    if !content(&line).iter().any(|it| kind(it) == "mediaSingle") {
        return vec![line];
    }
    let is_blank = |node: &Value| {
        kind(node) == "hardBreak" || node["text"].as_str().is_some_and(|it| it.trim().is_empty())
    };
    let mut out = Vec::new();
    let parts = content(&line).chunk_by(|a, b| [a, b].iter().all(|it| kind(it) != "mediaSingle"));
    for mut part in parts {
        if let [picture] = part
            && kind(picture) == "mediaSingle"
        {
            out.push(picture.clone());
            continue;
        }
        while let [first, rest @ ..] = part
            && is_blank(first)
        {
            part = rest;
        }
        while let [rest @ .., last] = part
            && is_blank(last)
        {
            part = rest;
        }
        if !part.is_empty() {
            let mut line = line.clone();
            line["content"] = part.into();
            out.push(line);
        }
    }
    out
}

impl Reader<'_> {
    fn blocks(&self, nodes: &[Node], place: Place, lists: usize, out: &mut Vec<Value>) {
        for node in nodes {
            match node {
                Node::Paragraph(it) => {
                    let line = self.line("paragraph", &it.children, &[]);
                    // Only html that has no place in a page.
                    let is_blank = self.file && content(&line).is_empty();
                    out.extend((!is_blank).then(|| split(line)).into_iter().flatten());
                }
                Node::Heading(it) if place == Place::Document => {
                    let mut heading = self.line("heading", &it.children, &[]);
                    heading["attrs"] = json!({"level": it.depth});
                    out.extend(split(heading));
                }
                Node::Heading(it) => {
                    let bold = [json!({"type": "strong"})];
                    out.extend(split(self.line("paragraph", &it.children, &bold)));
                }
                Node::ThematicBreak(_) if place == Place::Document => {
                    out.push(json!({"type": "rule"}));
                }
                Node::Blockquote(it) if place == Place::Document => {
                    out.push(self.container("blockquote", &it.children, lists));
                }
                Node::Blockquote(it) => self.blocks(&it.children, place, lists, out),
                Node::List(it) if lists < DEEPEST_LIST && place != Place::Quote && is_tasks(it) => {
                    out.push(self.tasks(it));
                }
                Node::Table(it) if place == Place::Document => {
                    let row = |(i, row): (usize, &Node)| {
                        let kind = if i == 0 { "tableHeader" } else { "tableCell" };
                        let cell = |cell: &Node| {
                            let words = cell.children().map_or(&[][..], Vec::as_slice);
                            let line = self.line("paragraph", words, &[]);
                            json!({"type": kind, "attrs": {}, "content": split(line)})
                        };
                        let cells: Vec<_> =
                            row.children().into_iter().flatten().map(cell).collect();
                        json!({"type": "tableRow", "content": cells})
                    };
                    let rows: Vec<_> = it.children.iter().enumerate().map(row).collect();
                    out.push(json!({"type": "table", "content": rows}));
                }
                Node::List(it) if lists < DEEPEST_LIST => {
                    let item = |item: &Node| {
                        let children = item.children().map_or(&[][..], Vec::as_slice);
                        let mut out = self.container("listItem", children, lists + 1);
                        if let Node::ListItem(ListItem {
                            checked: Some(done),
                            ..
                        }) = item
                        {
                            put_box(&mut out, *done);
                        }
                        out
                    };
                    let items: Vec<_> = it.children.iter().map(item).collect();
                    out.push(match it.start {
                        Some(1) if it.ordered => json!({"type": "orderedList", "content": items}),
                        Some(first) if it.ordered => {
                            json!({"type": "orderedList", "attrs": {"order": first}, "content": items})
                        }
                        _ => json!({"type": "bulletList", "content": items}),
                    });
                }
                Node::List(it) => self.blocks(&it.children, place, lists, out),
                Node::ListItem(it) => self.blocks(&it.children, place, lists, out),
                Node::Code(it) => {
                    let mut code = json!({"type": "codeBlock"});
                    let mut text = it.value.clone();
                    if it.meta.is_some() {
                        // More than a language, so it was meant as code.
                        let first = self.typed(node).lines().next().unwrap_or_default();
                        let first = first.trim_start_matches(['`', '~']).trim();
                        let new_line = if text.is_empty() { "" } else { "\n" };
                        text = format!("{first}{new_line}{text}");
                    } else if let Some(language) = &it.lang {
                        code["attrs"] = json!({"language": language});
                    }
                    if !text.is_empty() {
                        code["content"] = json!([{"type": "text", "text": text}]);
                    }
                    out.push(code);
                }
                Node::Definition(_) => {}
                Node::Yaml(it) => {
                    let text = [json!({"type": "text", "text": it.value})];
                    let content = if it.value.is_empty() { &[][..] } else { &text };
                    let attrs = json!({"language": "yaml"});
                    out.push(json!({"type": "codeBlock", "attrs": attrs, "content": content}));
                }
                Node::Html(it) => self.add_html(&it.value, out),
                other => {
                    let mut content = Vec::new();
                    add_text(self.typed(other), &[], &mut content);
                    out.push(json!({"type": "paragraph", "content": content}));
                }
            }
        }
    }

    fn tasks(&self, list: &List) -> Value {
        let mut content = Vec::new();
        for item in &list.children {
            let Node::ListItem(item) = item else {
                continue;
            };
            let state = if item.checked == Some(true) {
                "DONE"
            } else {
                "TODO"
            };
            let mut task = json!({"type": "taskItem", "attrs": {"localId": "", "state": state}});
            let mut nested = Vec::new();
            for child in &item.children {
                match child {
                    Node::List(it) => nested.push(self.tasks(it)),
                    child => {
                        let words = child.children().map_or(&[][..], Vec::as_slice);
                        task["content"] = self.line("", words, &[])["content"].take();
                    }
                }
            }
            content.push(task);
            content.extend(nested);
        }
        json!({"type": "taskList", "attrs": {"localId": ""}, "content": content})
    }

    /// A quote or list item. Jira refuses an empty one.
    fn container(&self, kind: &str, nodes: &[Node], lists: usize) -> Value {
        let mut content = Vec::new();
        let place = if kind == "blockquote" {
            Place::Quote
        } else {
            Place::Inside
        };
        self.blocks(nodes, place, lists, &mut content);
        if content.is_empty() {
            content.push(json!({"type": "paragraph"}));
        }
        json!({"type": kind, "content": content})
    }

    fn line(&self, kind: &str, nodes: &[Node], marks: &[Value]) -> Value {
        let mut content = Vec::new();
        self.inlines(nodes, marks, &mut content);
        json!({"type": kind, "content": content})
    }

    fn inlines(&self, nodes: &[Node], marks: &[Value], out: &mut Vec<Value>) {
        // The html tags that are open here, with the mark of each.
        let mut tags: Vec<(String, Option<Value>)> = Vec::new();
        // Until here everything is inside a drawing or video, which has no place in a page.
        let mut after = 0;
        for (i, node) in nodes.iter().enumerate() {
            if i < after {
                continue;
            }
            let more: Vec<_> = tags.iter().filter_map(|(_, mark)| mark.clone()).collect();
            let marks = &with_all(marks, more)[..];
            let with = |mark: Value| with_all(marks, vec![mark]);
            match node {
                Node::Text(it) => {
                    let text = self.unfolded(&it.value);
                    let starts_line =
                        |last: &Value| matches!(kind(last), "hardBreak" | "mediaSingle");
                    let text = match out.last() {
                        Some(last) if self.file && starts_line(last) => text.trim_start(),
                        _ => &text,
                    };
                    add_text(text, marks, out);
                }
                Node::Break(_) => out.push(json!({"type": "hardBreak"})),
                Node::Strong(it) => {
                    self.inlines(&it.children, &with(json!({"type": "strong"})), out);
                }
                Node::Emphasis(it) => {
                    self.inlines(&it.children, &with(json!({"type": "em"})), out);
                }
                Node::Delete(it) => {
                    self.inlines(&it.children, &with(json!({"type": "strike"})), out);
                }
                Node::InlineCode(it) => {
                    // Jira allows only a link on code.
                    let mut marks = marks.to_vec();
                    marks.retain(|mark| mark["type"] == "link");
                    marks.push(json!({"type": "code"}));
                    add_text(&self.unfolded(&it.value), &marks, out);
                }
                Node::Image(it) => out.push(picture(&it.url, &it.alt, marks)),
                Node::ImageReference(it) if self.addresses.contains_key(&*it.identifier) => {
                    out.push(picture(self.addresses[&*it.identifier], &it.alt, marks));
                }
                Node::Html(it) if it.value.starts_with("<!--") => {}
                Node::Html(it) if is_tag(&it.value, "br") => out.push(json!({"type": "hardBreak"})),
                Node::Html(it) if is_tag(&it.value, "img") => {
                    let from = out.len();
                    self.add_html(&it.value, out);
                    out[from..]
                        .iter_mut()
                        .for_each(|it| link_picture(it, marks));
                }
                Node::Html(it) if it.value.starts_with("</") => {
                    let name = tag_name(&it.value[2..]);
                    match tags.iter().rposition(|(tag, _)| *tag == name) {
                        Some(at) => drop(tags.remove(at)),
                        None if tag_mark(&name, &it.value).is_some() => {}
                        None => add_text(&self.unfolded(&it.value), marks, out),
                    }
                }
                Node::Html(it) => {
                    let name = tag_name(it.value.get(1..).unwrap_or_default());
                    let is_whole = matches!(
                        &*name,
                        "video" | "audio" | "iframe" | "svg" | "math" | "object" | "embed"
                    );
                    if is_whole {
                        self.html.borrow_mut().lost.push(name.clone());
                        // One that isn't closed doesn't take the text behind it along.
                        let end = nodes[i + 1..].iter().position(|node| {
                            let Node::Html(it) = node else { return false };
                            it.value
                                .strip_prefix("</")
                                .is_some_and(|it| tag_name(it) == name)
                        });
                        after = end.map_or(after, |end| i + end + 2);
                    }
                    match tag_mark(&name, &it.value) {
                        Some(mark) if !is_whole && !it.value.ends_with("/>") => {
                            tags.push((name, mark))
                        }
                        Some(_) => {}
                        // Such as `Vec<String>`.
                        None => add_text(&self.unfolded(&it.value), marks, out),
                    }
                }
                // The address of a link in a file may be another file.
                Node::Link(it) if self.file && !is_safe_link(&it.url) => {
                    self.inlines(&it.children, &with_link(marks, &it.url), out);
                }
                Node::LinkReference(it) if self.addresses.contains_key(&*it.identifier) => {
                    let to = self.addresses[&*it.identifier];
                    self.inlines(&it.children, &with_link(marks, to), out);
                }
                Node::Link(it) if !it.children.is_empty() => {
                    let mention = it.url.strip_prefix("mention:").filter(|id| !id.is_empty());
                    if let Some(id) = mention {
                        let name = node.to_string();
                        out.push(json!({"type": "mention", "attrs": {"id": id, "text": name}}));
                    } else if marks.iter().any(|mark| kind(mark) == "link") {
                        // An address in the text of a link. Jira takes one link at a time.
                        self.inlines(&it.children, marks, out);
                    } else if !is_safe_link(&it.url) {
                        add_text(self.typed(node), marks, out);
                    } else if self.typed(node).starts_with('<') && !it.url.starts_with("mailto:") {
                        out.push(json!({"type": "inlineCard", "attrs": {"url": it.url}}));
                    } else {
                        let mut attrs = json!({"href": it.url});
                        if let Some(title) = &it.title {
                            attrs["title"] = json!(title);
                        }
                        let link = json!({"type": "link", "attrs": attrs});
                        self.inlines(&it.children, &with(link), out);
                    }
                }
                other => add_text(self.typed(other), marks, out),
            }
        }
    }

    /// In a file a new line in a text is only where it was folded.
    fn unfolded(&self, text: &str) -> String {
        if self.file {
            text.replace('\n', " ")
        } else {
            text.into()
        }
    }

    fn add_html(&self, html: &str, out: &mut Vec<Value>) {
        let Some(file) = crate::editor::from_html_file(html) else {
            // Too much for blocks, but its words are still there.
            return out.extend(only_text(html));
        };
        out.extend(file.blocks);
        let mut rest = self.html.borrow_mut();
        rest.lost.extend(file.lost);
        rest.links.extend(file.links);
    }

    /// What was typed for this node.
    fn typed(&self, node: &Node) -> &str {
        let position = node.position();
        position
            .and_then(|at| self.source.get(at.start.offset..at.end.offset))
            .unwrap_or_default()
    }
}

fn picture(address: &str, name: &str, marks: &[Value]) -> Value {
    let name = name.replace('\n', " ");
    let mut picture = crate::editor::html::picture(address, &name, None);
    link_picture(&mut picture, marks);
    picture
}

/// A link around a picture. The address may still be another file.
fn link_picture(picture: &mut Value, marks: &[Value]) {
    if let Some(link) = marks.iter().find(|mark| kind(mark) == "link") {
        picture["content"][0]["marks"] = json!([link]);
    }
}

fn with_all(marks: &[Value], more: Vec<Value>) -> Vec<Value> {
    let mut marks = marks.to_vec();
    for mark in more {
        if !marks.contains(&mark) {
            marks.push(mark);
        }
    }
    // Jira allows only a link on code.
    if marks.iter().any(|mark| kind(mark) == "code") {
        marks.retain(|mark| matches!(kind(mark), "code" | "link"));
    }
    marks
}

fn tag_name(html: &str) -> String {
    let end = html.find(|c: char| !c.is_ascii_alphanumeric());
    html[..end.unwrap_or(html.len())].to_ascii_lowercase()
}

/// The mark of a tag in a line. `None` when it isn't html that people write in Markdown.
fn tag_mark(name: &str, html: &str) -> Option<Option<Value>> {
    let height = |to: &str| json!({"type": "subsup", "attrs": {"type": to}});
    Some(Some(match name {
        "sub" => height("sub"),
        "sup" => height("sup"),
        "u" | "ins" => json!({"type": "underline"}),
        "b" | "strong" => json!({"type": "strong"}),
        "i" | "em" | "cite" => json!({"type": "em"}),
        "s" | "del" | "strike" => json!({"type": "strike"}),
        "code" | "kbd" | "samp" | "tt" => json!({"type": "code"}),
        "a" => {
            let to = crate::editor::from_html_file(&format!("{html}x</a>"))?;
            let safe = to.blocks.first().and_then(|block| {
                let marks = content(block).first()?["marks"].as_array()?;
                marks.iter().find(|mark| kind(mark) == "link").cloned()
            });
            let local = to.links.first();
            return Some(safe.or(local.map(|to| json!({"type": "link", "attrs": {"href": to}}))));
        }
        "span" | "font" | "small" | "big" | "mark" | "abbr" | "center" | "div" | "p" | "wbr"
        | "picture" | "source" | "video" | "audio" | "iframe" | "svg" | "math" | "object"
        | "embed" => return Some(None),
        _ => return None,
    }))
}

fn with_link(marks: &[Value], to: &str) -> Vec<Value> {
    let mut marks = marks.to_vec();
    if !marks.iter().any(|mark| kind(mark) == "link") {
        marks.push(json!({"type": "link", "attrs": {"href": to}}));
    }
    marks
}

fn is_tag(html: &str, name: &str) -> bool {
    let start = html.get(1..1 + name.len());
    let after = html[..].as_bytes().get(1 + name.len());
    start.is_some_and(|it| it.eq_ignore_ascii_case(name))
        && after.is_some_and(|c| !c.is_ascii_alphanumeric())
}

/// Adds text to a line. A new line in the text field is a new line in Jira.
fn add_text(text: &str, marks: &[Value], out: &mut Vec<Value>) {
    for (i, text) in text.split('\n').enumerate() {
        if i > 0 {
            out.push(json!({"type": "hardBreak"}));
        }
        if text.is_empty() {
            continue;
        }
        let node = marked(text, marks);
        let last = out.pop();
        out.extend(join(last.into_iter().chain([node])));
    }
}

fn marked(text: &str, marks: &[Value]) -> Value {
    match marks {
        [] => json!({"type": "text", "text": text}),
        _ => json!({"type": "text", "text": text, "marks": marks}),
    }
}

/// The document without what Markdown can't hold and nobody would miss.
fn tidy(node: &Value) -> Value {
    let mut node = node.clone();
    let children = content(&node);
    if children.is_empty() {
        return node;
    }
    node["content"] = match kind(&node) {
        "paragraph" | "heading" => tidy_line(children),
        "codeBlock" => return node,
        _ => {
            let is_blank = |child: &Value| kind(child) == "paragraph" && content(child).is_empty();
            let mut children: Vec<_> = children.iter().map(tidy).collect();
            children.retain(|child| !is_blank(child));
            if children.is_empty() && kind(&node) != "doc" {
                children.push(json!({"type": "paragraph"}));
            }
            children
        }
    }
    .into();
    node
}

fn tidy_line(nodes: &[Value]) -> Vec<Value> {
    // Words and the spaces between them each on their own.
    let mut parts: Vec<Value> = Vec::new();
    for node in nodes {
        let character = node["attrs"]["text"].as_str().unwrap_or_default();
        let is_name = |c: char| c == ':' || c.is_ascii_alphabetic();
        if kind(node) == "emoji" && !character.is_empty() && !character.contains(is_name) {
            parts.push(marked(character, &[]));
        } else if is_text(node) && !has_mark(node, "code") {
            let mut rest = node["text"].as_str().unwrap_or_default();
            while let Some(first) = rest.chars().next() {
                let space = first.is_whitespace();
                let end = rest.find(|c: char| c.is_whitespace() != space);
                let (part, after) = rest.split_at(end.unwrap_or(rest.len()));
                let mut node = node.clone();
                node["text"] = part.into();
                parts.push(node);
                rest = after;
            }
        } else {
            parts.push(node.clone());
        }
    }
    let is_break = |node: &Value| kind(node) == "hardBreak";
    let mut line: Vec<Value> = Vec::new();
    for i in 0..parts.len() {
        let mut part = parts[i].clone();
        if is_space(&part) {
            let before = line.iter().rfind(|node| !is_space(node));
            let after = parts[i..].iter().find(|node| !is_space(node));
            let Some(after) = after.filter(|after| !is_break(after)) else {
                continue;
            };
            let Some(before) = before.filter(|_| !line.last().is_some_and(is_break)) else {
                // Markdown has no indentation, so more than a stray space stays and gets noticed.
                let more =
                    i > 0 && is_space(&parts[i - 1]) || parts.get(i + 1).is_some_and(is_space);
                if part["text"] != " " || more {
                    line.push(part);
                }
                continue;
            };
            // Bold that ends with a space isn't bold in Markdown.
            if let Some(marks) = part["marks"].as_array_mut() {
                marks.retain(|mark| {
                    let name = kind(mark);
                    !["strong", "em", "strike"].contains(&name)
                        || has_mark(before, name) && has_mark(after, name)
                });
            }
        }
        line.push(part);
    }
    while line.last().is_some_and(is_break) {
        line.pop();
    }
    join(line)
}

fn has_mark(node: &Value, name: &str) -> bool {
    marks(node).iter().any(|mark| kind(mark) == name)
}

fn marks(node: &Value) -> &[Value] {
    node["marks"].as_array().map_or(&[], Vec::as_slice)
}

fn is_space(node: &Value) -> bool {
    is_text(node)
        && !has_mark(node, "code")
        && node["text"]
            .as_str()
            .is_some_and(|text| text.chars().all(char::is_whitespace))
}

/// Writes only what it knows. `to_markdown` finds out whether that was everything.
struct Writer {
    italic: char,
    /// For another program, which also knows html, and makes one line of two.
    file: bool,
    /// In a heading or a cell, where a new line would end it.
    one_line: bool,
}

impl Writer {
    fn blocks(&self, nodes: &[Value]) -> String {
        let mut out = String::new();
        let mut before = "";
        // Two lists after each other are one list, unless their markers differ.
        let mut other_marker = false;
        for node in nodes {
            let kind = kind(node);
            other_marker = kind == before && !other_marker;
            let text = match kind {
                "paragraph" => self.line(content(node)),
                "table" => self.table(node),
                "taskList" => self.tasks(node),
                "mediaSingle" => pictures(node),
                "heading" => {
                    let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
                    let one_line = self.file || self.one_line;
                    let mut line = Writer { one_line, ..*self }.line(content(node));
                    let without = line.trim_end_matches('#').len();
                    if without < line.len() && line[..without].ends_with(' ') {
                        line.insert(without, '\\');
                    }
                    format!("{} {line}", "#".repeat(level as usize))
                }
                "bulletList" | "orderedList" => self.list(node, other_marker),
                "codeBlock" => code_block(node),
                "blockquote" => prefix(&self.blocks(content(node)), "> ", "> ", ">"),
                "rule" => "---".into(),
                _ => String::new(),
            };
            if !out.is_empty() {
                let first = node["attrs"]["order"].as_u64().unwrap_or(1);
                let start = content(node).first().and_then(|item| content(item).first());
                let words =
                    start.is_some_and(|start| !content(start).is_empty() && !is_list(start));
                let close = before == "paragraph" && is_list(node) && first == 1 && words;
                out.push_str(if close { "\n" } else { "\n\n" });
            }
            out.push_str(&text);
            before = kind;
        }
        out
    }

    fn list(&self, node: &Value, other_marker: bool) -> String {
        let first = node["attrs"]["order"].as_u64().unwrap_or(1);
        let item = |(i, item): (u64, &Value)| {
            let marker = match (kind(node), other_marker) {
                ("bulletList", false) => "- ".into(),
                ("bulletList", true) => "* ".into(),
                (_, false) => format!("{}. ", first.saturating_add(i)),
                (_, true) => format!("{}) ", first.saturating_add(i)),
            };
            let indent = " ".repeat(marker.len());
            let text = prefix(&self.blocks(content(item)), &marker, &indent, "");
            // Without its text, only the marker is left.
            if text.is_empty() {
                marker.trim_end().into()
            } else {
                text
            }
        };
        let items: Vec<String> = (0..).zip(content(node)).map(item).collect();
        items.join("\n")
    }

    fn tasks(&self, list: &Value) -> String {
        let tasks = content(list).iter().map(|node| match kind(node) {
            "taskList" => prefix(&self.tasks(node), "  ", "  ", ""),
            _ => {
                let done = if node["attrs"]["state"] == "DONE" {
                    "x"
                } else {
                    " "
                };
                prefix(&self.line(content(node)), &format!("- [{done}] "), "  ", "")
            }
        });
        tasks.collect::<Vec<_>>().join("\n")
    }

    /// The first row is the head. All rows have the same number of cells.
    fn table(&self, table: &Value) -> String {
        let row = |row: &Value| {
            let cells = content(row).iter().map(|cell| {
                let one_line = true;
                let text = Writer { one_line, ..*self }.blocks(content(cell));
                let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
                let text = lines.collect::<Vec<_>>().join("<br>");
                format!(" {} |", text.replace('|', r"\|"))
            });
            format!("|{}", cells.collect::<String>())
        };
        let mut rows: Vec<_> = content(table).iter().map(row).collect();
        let columns = content(table).first().map_or(0, |row| content(row).len());
        rows.insert(rows.len().min(1), format!("|{}", " --- |".repeat(columns)));
        rows.join("\n")
    }

    /// The text of a paragraph or heading.
    fn line(&self, nodes: &[Value]) -> String {
        if self.file {
            // A `*` right next to a `**` can be read in two ways, and a `_` in a word in none.
            let written = |italic| Writer { italic, ..*self }.marked_line(nodes);
            let line = doc(vec![json!({"type": "paragraph", "content": nodes})]);
            let is_right = |text: &String| {
                parse(text, Origin::File).is_some_and(|back| same(&doc(back), &line))
            };
            let first = written('*');
            return match is_right(&first) {
                true => first,
                false => Some(written('_')).filter(is_right).unwrap_or(first),
            };
        }
        self.marked_line(nodes)
    }

    fn marked_line(&self, nodes: &[Value]) -> String {
        let mut out = String::new();
        let mut open: Vec<&Value> = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            let next = nodes.get(i + 1).filter(|next| kind(next) != "hardBreak");
            let wanted: Vec<_> = marks(node)
                .iter()
                .filter(|mark| self.delimiter(mark).is_some())
                .collect();
            while open.iter().any(|mark| !wanted.contains(mark)) {
                self.close(&mut open, &mut out);
            }
            if is_bare_link(node) && open.is_empty() {
                let after = next.map(|next| next["text"].as_str().unwrap_or("x"));
                if (out.is_empty() || out.ends_with(char::is_whitespace))
                    && after.is_none_or(|after| after.starts_with(char::is_whitespace))
                {
                    out.push_str(node["text"].as_str().unwrap_or_default());
                    continue;
                }
            }
            let mut opening: Vec<_> = wanted.iter().filter(|mark| !open.contains(mark)).collect();
            // What stays open longest goes on the outside.
            opening.sort_by_key(|mark| {
                let rest = nodes[i..].iter();
                let reach = rest.take_while(|node| marks(node).contains(mark)).count();
                std::cmp::Reverse(reach)
            });
            for mark in opening {
                out.push_str(self.delimiter(mark).unwrap_or_default());
                open.push(mark);
            }
            let attrs = &node["attrs"];
            let text = node["text"].as_str().unwrap_or_default();
            match kind(node) {
                "text" if has_mark(node, "code") => out.push_str(&code(text)),
                "text" => {
                    let in_link = has_mark(node, "link");
                    let at_end = open.is_empty() && next.is_none();
                    match self.file {
                        true => escape_in_file(text, in_link, at_end, &mut out),
                        false => escape(text, in_link, at_end, &mut out),
                    }
                }
                "mediaSingle" => out.push_str(&pictures(node)),
                "hardBreak" if self.file && self.one_line => out.push_str("<br>"),
                "hardBreak" if self.file => out.push_str("\\\n"),
                "hardBreak" if out.is_empty() || out.ends_with('\n') => out.push_str("\\\n"),
                "hardBreak" => out.push('\n'),
                "mention" => {
                    out.push('[');
                    escape(attrs["text"].as_str().unwrap_or("@"), true, false, &mut out);
                    out.push_str("](");
                    let id = attrs["id"].as_str().unwrap_or_default();
                    out.push_str(&destination(&format!("mention:{id}")));
                    out.push(')');
                }
                "inlineCard" => {
                    out.push('<');
                    out.push_str(attrs["url"].as_str().unwrap_or_default());
                    out.push('>');
                }
                _ => {}
            }
        }
        while !open.is_empty() {
            self.close(&mut open, &mut out);
        }
        let start = |line: &str| match self.file && is_under_line(line) {
            true => format!("\\{line}"),
            false => escape_start(line),
        };
        let lines: Vec<_> = out.split('\n').map(start).collect();
        lines.join("\n")
    }

    /// What starts a mark in Markdown, if it has one.
    fn delimiter(&self, mark: &Value) -> Option<&'static str> {
        match kind(mark) {
            "strong" => Some("**"),
            "em" if self.italic == '_' => Some("_"),
            "em" => Some("*"),
            "strike" => Some("~~"),
            "link" => Some("["),
            "underline" if self.file => Some("<u>"),
            "subsup" if self.file && mark["attrs"]["type"] == "sub" => Some("<sub>"),
            "subsup" if self.file => Some("<sup>"),
            _ => None,
        }
    }

    fn close(&self, open: &mut Vec<&Value>, out: &mut String) {
        let Some(mark) = open.pop() else { return };
        if kind(mark) != "link" {
            let sign = self.delimiter(mark).unwrap_or_default();
            out.push_str(&sign.replace('<', "</"));
            return;
        }
        let attrs = &mark["attrs"];
        out.push_str("](");
        out.push_str(&destination(attrs["href"].as_str().unwrap_or_default()));
        if let Some(title) = attrs["title"].as_str() {
            let title = title.replace('\\', r"\\").replace('"', "\\\"");
            out.push_str(&format!(" \"{title}\""));
        }
        out.push(')');
    }
}

fn is_list(node: &Value) -> bool {
    matches!(kind(node), "bulletList" | "orderedList")
}

/// Whether this is a link that only has to be written as its address.
fn is_bare_link(node: &Value) -> bool {
    let text = node["text"].as_str().unwrap_or_default();
    match marks(node) {
        [mark] if mark["attrs"]["href"] == text => {
            let link = json!({"type": "paragraph", "content": [node]});
            parse(text, Origin::Typed).is_some_and(|blocks| same(&doc(blocks), &doc(vec![link])))
        }
        _ => false,
    }
}

fn destination(url: &str) -> String {
    let odd = |c: char| c.is_whitespace() || "()<>\\".contains(c);
    if !url.contains(odd) {
        return url.into();
    }
    let url = url.replace('\\', r"\\").replace('<', r"\<");
    format!("<{}>", url.replace('>', r"\>"))
}

/// A row of backticks that is longer than any in the text.
fn fence(text: &str, shortest: usize) -> String {
    let rows = text.split(|c| c != '`').map(str::len);
    "`".repeat(rows.max().map_or(shortest, |row| shortest.max(row + 1)))
}

fn code(text: &str) -> String {
    let fence = fence(text, 1);
    let backtick = text.starts_with('`') || text.ends_with('`');
    // Markdown takes one space off each side.
    let spaces = text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty();
    let space = if backtick || spaces { " " } else { "" };
    format!("{fence}{space}{text}{space}{fence}")
}

fn code_block(node: &Value) -> String {
    let text: String = content(node)
        .iter()
        .filter_map(|text| text["text"].as_str())
        .collect();
    let fence = fence(&text, 3);
    let language = node["attrs"]["language"].as_str().unwrap_or_default();
    let new_line = if text.is_empty() { "" } else { "\n" };
    format!("{fence}{language}\n{text}{new_line}{fence}")
}

fn prefix(text: &str, first: &str, rest: &str, blank: &str) -> String {
    let lines = text
        .split('\n')
        .enumerate()
        .map(|(i, line)| match (i, line) {
            (0, "") if first != rest => String::new(),
            (_, "") => blank.into(),
            (0, _) => format!("{first}{line}"),
            _ => format!("{rest}{line}"),
        });
    lines.collect::<Vec<_>>().join("\n")
}

/// Adds text so that Markdown leaves it as it is, with as few backslashes as possible.
/// `at_end`: nothing comes after it on this line.
pub(crate) fn escape(text: &str, in_link: bool, at_end: bool, out: &mut String) {
    let mut before = out.chars().next_back();
    for (i, c) in text.char_indices() {
        let after = text[i + c.len_utf8()..].chars().next();
        let open_end = after.is_none() && !at_end;
        let is = |side: Option<char>, test: fn(char) -> bool| side.is_some_and(test);
        let space = |side: Option<char>| side.is_none_or(char::is_whitespace);
        let alone = space(before) && space(after) && !open_end;
        let ends_with = |word: &str| {
            let start = i.checked_sub(word.len());
            start
                .and_then(|start| text.get(start..i))
                .is_some_and(|end| end.eq_ignore_ascii_case(word))
        };
        let special = match c {
            '\\' => after.is_none_or(|after| after.is_ascii_punctuation()),
            '`' => true,
            '*' => !alone,
            '_' => {
                !alone && !(is(before, char::is_alphanumeric) && is(after, char::is_alphanumeric))
            }
            '~' => before == Some('~') || after == Some('~') || open_end,
            '[' => in_link,
            ']' => in_link || after == Some('(') || open_end,
            '<' => is(after, char::is_alphanumeric),
            // These would turn into links.
            '@' => is(before, can_be_mail) && is(after, char::is_alphanumeric),
            ':' => after == Some('/') && (ends_with("http") || ends_with("https")),
            '.' => ends_with("www"),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
        before = Some(c);
    }
}

/// The same for a file, where html, `&amp;` and `[name]: address` count too.
fn escape_in_file(text: &str, in_link: bool, at_end: bool, out: &mut String) {
    let before = out.pop();
    let mut escaped: String = before.iter().collect();
    let start = escaped.len();
    escape(text, in_link, at_end, &mut escaped);
    out.extend(before);
    let mut rest = escaped[start..].chars().peekable();
    while let Some(c) = rest.next() {
        if c == '\\' {
            out.push(c);
            out.extend(rest.next_if(char::is_ascii_punctuation));
            continue;
        }
        // Before a link this one makes a picture of it.
        if "&<[".contains(c) || c == '!' && rest.peek().is_none() && !at_end {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Whether this makes a heading or a table of the line above it.
fn is_under_line(line: &str) -> bool {
    let is_table = line.contains('|') && line.contains('-');
    !line.is_empty() && line.chars().all(|c| c == '=')
        || is_table && line.chars().all(|c| "|-: ".contains(c))
}

fn pictures(node: &Value) -> String {
    let pictures = content(node).iter().map(|it| {
        let mut name = String::new();
        let alt = it["attrs"]["alt"].as_str().unwrap_or_default();
        escape_in_file(&alt.replace('\n', " "), true, false, &mut name);
        let address = destination(it["attrs"]["url"].as_str().unwrap_or_default());
        match marks(it).first() {
            Some(link) => {
                let to = destination(link["attrs"]["href"].as_str().unwrap_or_default());
                format!("[![{name}]({address})]({to})")
            }
            None => format!("![{name}]({address})"),
        }
    });
    pictures.collect::<Vec<_>>().join("\n\n")
}

fn can_be_mail(c: char) -> bool {
    c.is_alphanumeric() || "+-._".contains(c)
}

/// Keeps a line from starting a heading, list, quote or rule.
fn escape_start(line: &str) -> String {
    let blank = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    let first = line.chars().next().unwrap_or_default();
    let rest = line.trim_start_matches(first);
    let is_rule = || {
        let mut others = line.chars().filter(|c| !matches!(c, ' ' | '\t'));
        others.all(|c| c == first)
    };
    let special = match first {
        '>' => true,
        '#' => line.len() - rest.len() <= 6 && blank(rest),
        '-' | '+' | '*' | '_' => blank(&line[1..]) || is_rule(),
        _ => false,
    };
    if special {
        return format!("\\{line}");
    }
    let number = line.bytes().take_while(u8::is_ascii_digit).count();
    let (digits, rest) = line.split_at(number);
    if (1..=9).contains(&number) && rest.starts_with(['.', ')']) && blank(&rest[1..]) {
        return format!("{digits}\\{rest}");
    }
    line.into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::same, *};

    fn doc(content: Value) -> Value {
        json!({"type": "doc", "version": 1, "content": content})
    }

    fn text(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    fn marked(text: &str, marks: &[&str]) -> Value {
        let marks: Vec<_> = marks.iter().map(|mark| json!({"type": mark})).collect();
        json!({"type": "text", "text": text, "marks": marks})
    }

    fn link(text: &str, url: &str) -> Value {
        json!({"type": "text", "text": text, "marks": [{"type": "link", "attrs": {"href": url}}]})
    }

    fn mention(id: &str, name: &str) -> Value {
        json!({"type": "mention", "attrs": {"id": id, "text": name}})
    }

    fn paragraph(content: Value) -> Value {
        json!({"type": "paragraph", "content": content})
    }

    fn line(words: &str) -> Value {
        paragraph(json!([text(words)]))
    }

    fn item(content: Value) -> Value {
        json!({"type": "listItem", "content": content})
    }

    fn bullets(items: Value) -> Value {
        json!({"type": "bulletList", "content": items})
    }

    #[track_caller]
    fn both_ways(content: Value, markdown: &str) {
        let document = doc(content);
        assert_eq!(to_markdown(&document).as_deref(), Some(markdown));
        assert!(same(&from_markdown(markdown), &document), "{markdown}");
    }

    /// Reads back as the same document, whatever the Markdown looks like.
    #[track_caller]
    fn survives(content: Value) {
        let document = doc(content);
        let markdown = to_markdown(&document).expect("nothing gets lost");
        let back = from_markdown(&markdown);
        assert!(same(&back, &document), "{markdown}\n{back:#}");
    }

    #[test]
    fn markdown_both_ways() {
        both_ways(
            json!([
                {"type": "heading", "attrs": {"level": 2}, "content": [text("Title")]},
                paragraph(json!([
                    marked("bold", &["strong"]),
                    text(" "),
                    marked("italic", &["em"]),
                    text(" "),
                    marked("both", &["strong", "em"]),
                    text(" "),
                    marked("gone", &["strike"]),
                    text(" "),
                    marked("a`b", &["code"]),
                    text(" "),
                    link("a link", "https://example.com/a_(b)"),
                    text(" "),
                    mention("70121:abc", "@Kim"),
                ])),
                paragraph(json!([text("one"), {"type": "hardBreak"}, text("two"),
                    {"type": "hardBreak"}, {"type": "hardBreak"}, text("four")])),
                {"type": "rule"},
                {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [text("fn main() {\n\n\t```\n}")]},
                {"type": "blockquote", "content": [line("quote"), line("more")]},
            ]),
            "## Title\n\n\
             **bold** *italic* ***both*** ~~gone~~ ``a`b`` [a link](<https://example.com/a_(b)>) [@Kim](mention:70121:abc)\n\n\
             one\ntwo\n\\\nfour\n\n\
             ---\n\n\
             ````rust\nfn main() {\n\n\t```\n}\n````\n\n\
             > quote\n>\n> more",
        );
    }

    #[test]
    fn lists_both_ways() {
        both_ways(
            json!([
                bullets(json!([
                    item(json!([line("a"), bullets(json!([item(json!([line("nested")]))]))])),
                    item(json!([line("b"), line("second"), {"type": "codeBlock", "content": [text("x\n\n\ty")]}])),
                ])),
                {"type": "orderedList", "attrs": {"order": 9}, "content": [
                    item(json!([line("nine")])), item(json!([line("ten"), line("more")]))]},
            ]),
            "- a\n  - nested\n- b\n\n  second\n\n  ```\n  x\n\n  \ty\n  ```\n\n\
             9. nine\n10. ten\n\n    more",
        );
        // Two lists after each other stay two.
        let one = || bullets(json!([item(json!([line("x")]))]));
        survives(json!([one(), one(), one()]));
        // An item can start with something else than a paragraph.
        let code = json!({"type": "codeBlock", "content": [text("x")]});
        survives(json!([bullets(json!([
            item(json!([code])),
            item(json!([one()])),
            item(json!([paragraph(json!([]))])),
            item(json!([line("last")])),
        ]))]));
        // An empty item right below a paragraph would be text.
        let empty = bullets(json!([item(json!([{"type": "paragraph"}]))]));
        survives(json!([line("x"), empty]));
    }

    #[test]
    fn marks_that_touch() {
        // Jira often keeps a space inside the bold part.
        let space_inside = doc(json!([paragraph(json!([
            marked("bold ", &["strong"]),
            text("text")
        ]))]));
        assert_eq!(to_markdown(&space_inside).as_deref(), Some("**bold** text"));
        survives(json!([paragraph(json!([
            marked("bo", &["strong"]),
            text("ld")
        ]))]));
        survives(json!([paragraph(json!([
            marked("bold ", &["strong"]),
            marked("and", &["strong", "em"]),
            marked(" more", &["strong"]),
        ]))]));
        survives(json!([paragraph(json!([
            marked("see ", &["strong"]),
            {"type": "text", "text": "this", "marks": [
                {"type": "link", "attrs": {"href": "https://example.com"}}, {"type": "strong"}]},
            marked(" now", &["strong"]),
        ]))]));
        survives(json!([paragraph(json!([
            {"type": "text", "text": "f()", "marks": [
                {"type": "code"}, {"type": "link", "attrs": {"href": "https://example.com"}}]},
        ]))]));
    }

    #[test]
    fn what_doesnt_count_as_lost() {
        let document = doc(json!([
            line("Hi "),
            paragraph(json!([])),
            paragraph(
                json!([{"type": "emoji", "attrs": {"shortName": ":smile:", "text": "😄"}}, {"type": "hardBreak"}])
            ),
            paragraph(json!([text("\u{a0}")])),
        ]));
        assert_eq!(to_markdown(&document).as_deref(), Some("Hi\n\n😄"));
        assert_eq!(to_markdown(&doc(json!([]))).as_deref(), Some(""));
    }

    #[test]
    fn markdown_that_would_lose_something() {
        let cell = json!({"type": "tableCell", "content": [line("x")]});
        let coloured = json!({"type": "text", "text": "x", "marks": [{"type": "textColor", "attrs": {"color": "#ff5630"}}]});
        for block in [
            json!({"type": "table", "content": [{"type": "tableRow", "content": [cell]}]}),
            json!({"type": "panel", "attrs": {"panelType": "info"}, "content": [line("x")]}),
            json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {"type": "file", "id": "a", "collection": ""}}]}),
            json!({"type": "taskList", "content": [{"type": "taskItem", "attrs": {"state": "TODO"}, "content": [text("x")]}]}),
            json!({"type": "hologram"}),
            json!({"type": "paragraph", "marks": [{"type": "alignment", "attrs": {"align": "center"}}], "content": [text("x")]}),
            paragraph(json!([coloured])),
            paragraph(json!([marked("x", &["underline"])])),
            paragraph(json!([{"type": "status", "attrs": {"text": "READY", "color": "green"}}])),
            paragraph(
                json!([{"type": "emoji", "attrs": {"shortName": ":our-logo:", "text": ":our-logo:"}}]),
            ),
            paragraph(
                json!([{"type": "emoji", "attrs": {"shortName": ":parrot:", "text": "parrot"}}]),
            ),
            paragraph(json!([link("page", "/browse/ABC-1")])),
            paragraph(json!([text("if x:"), {"type": "hardBreak"}, text("    return 1")])),
            paragraph(
                json!([text("a"), {"type": "hardBreak"}, marked(" ", &["strong"]), text(" "), text("b")]),
            ),
        ] {
            let document = doc(json!([line("before"), block, line("after")]));
            assert_eq!(to_markdown(&document), None, "{document}");
            // Also inside something that Markdown does have.
            let quoted = doc(json!([{"type": "blockquote", "content": document["content"]}]));
            assert_eq!(to_markdown(&quoted), None, "{quoted}");
        }
    }

    #[test]
    fn text_that_looks_like_markdown() {
        // These need no escape, so they look the same while editing.
        for words in [
            "2 * 3 * 4",
            "snake_case_name",
            "a < b & c > d",
            r"C:\temp\new",
            "[x] done",
            "~5 km",
            "#1 and C#",
            "&amp;",
            "a: b",
        ] {
            both_ways(json!([line(words)]), words);
        }
        for words in [
            "# not a heading",
            "#",
            "- no list",
            "-",
            "+ no list",
            "* no list",
            "1. no list",
            "1) no list",
            "2024.",
            "---",
            "- - -",
            "***",
            "* * *",
            "___",
            "===",
            "> no quote",
            ">",
            "```",
            "~~~",
            "~~x~~",
            "**x**",
            "*x*",
            "_x_",
            "__init__",
            "`x`",
            "[x](y)",
            "[x](https://example.com)",
            "![x](https://example.com)",
            "[x][y]",
            "[x]: https://example.com",
            "[@Kim](mention:abc)",
            "https://example.com",
            "www.example.com",
            "kim@example.com",
            "<https://example.com>",
            "<b>x</b>",
            "<!-- x -->",
            r"\",
            r"\*x\*",
            r"a\\b",
            r"\\server\share",
            "| a | b |",
        ] {
            survives(json!([line(words)]));
            survives(json!([line("before"), line(words)]));
            survives(json!([paragraph(
                json!([text("x"), {"type": "hardBreak"}, text(words)])
            )]));
            survives(json!([paragraph(json!([marked(words, &["strong"])]))]));
            survives(json!([paragraph(json!([link(
                words,
                "https://example.com/x"
            )]))]));
            survives(json!([bullets(json!([item(json!([line(words)]))]))]));
            survives(json!([{"type": "heading", "attrs": {"level": 1}, "content": [text(words)]}]));
        }
    }

    #[test]
    fn mentions_in_markdown() {
        assert_eq!(
            from_markdown("Hi [@Kim](mention:70121:abc)!"),
            doc(json!([paragraph(json!([
                text("Hi "),
                mention("70121:abc", "@Kim"),
                text("!")
            ]))]))
        );
        both_ways(
            json!([paragraph(json!([mention("70121:abc", "@Kim [ops] *x*")]))]),
            r"[@Kim \[ops\] \*x\*](mention:70121:abc)",
        );
        // Bold can't hold a mention, so it goes around it.
        assert_eq!(
            from_markdown("**a [@Kim](mention:b)**"),
            doc(json!([paragraph(json!([
                marked("a ", &["strong"]),
                mention("b", "@Kim")
            ]))]))
        );
    }

    #[test]
    fn raw_html_is_text() {
        for words in ["<b>x</b>", "<!-- x -->", "<script>\nx\n</script>"] {
            let lines = words.split('\n').map(text);
            let mut content = Vec::new();
            for line in lines {
                if !content.is_empty() {
                    content.push(json!({"type": "hardBreak"}));
                }
                content.push(line);
            }
            assert_eq!(
                from_markdown(words),
                doc(json!([paragraph(json!(content))]))
            );
        }
    }

    #[test]
    fn links_in_markdown() {
        for words in [
            "[x](javascript:alert(1))",
            "[x](file:///C:/x.exe)",
            "[*x*](data:text/html,x)",
            "<javascript:x>",
            "[x](/browse/ABC-1)",
            "[x](mention:)",
        ] {
            assert_eq!(from_markdown(words), doc(json!([line(words)])), "{words}");
        }
        // An address by itself is a link, and one between < and > is a card, as when you paste it in Jira.
        both_ways(
            json!([paragraph(json!([
                text("see "),
                link("https://example.com/a_b?c=d", "https://example.com/a_b?c=d"),
                text(" now")
            ]))]),
            "see https://example.com/a_b?c=d now",
        );
        both_ways(
            json!([paragraph(
                json!([{"type": "inlineCard", "attrs": {"url": "https://example.com"}}])
            )]),
            "<https://example.com>",
        );
        // An address with other text around it needs the long form.
        survives(json!([paragraph(json!([
            text("("),
            link("https://example.com", "https://example.com"),
            text(")/x")
        ]))]));
        survives(json!([paragraph(json!([link(
            "https://example.com",
            "https://example.com/other"
        )]))]));
        survives(json!([paragraph(json!([link(
            "x",
            "https://example.com/a b<c>\\d)"
        )]))]));
    }

    /// Jira refuses a whole comment when something sits where it can't.
    #[test]
    fn only_what_jira_accepts() {
        let bold = |words: &str| paragraph(json!([marked(words, &["strong"])]));
        for (markdown, content) in [
            (
                "> # Title",
                json!([{"type": "blockquote", "content": [bold("Title")]}]),
            ),
            (
                "> a\n> > b",
                json!([{"type": "blockquote", "content": [line("a"), line("b")]}]),
            ),
            (
                "> ---",
                json!([{"type": "blockquote", "content": [line("---")]}]),
            ),
            (
                ">",
                json!([{"type": "blockquote", "content": [{"type": "paragraph"}]}]),
            ),
            (
                "- # Title",
                json!([bullets(json!([item(json!([bold("Title")]))]))]),
            ),
            ("- > a", json!([bullets(json!([item(json!([line("a")]))]))])),
            (
                "- a\n\n  ***",
                json!([bullets(json!([item(json!([line("a"), line("***")]))]))]),
            ),
            (
                "-",
                json!([bullets(json!([item(json!([{"type": "paragraph"}]))]))]),
            ),
            (
                "**`x`**",
                json!([paragraph(json!([marked("x", &["code"])]))]),
            ),
            ("```\n```", json!([{"type": "codeBlock"}])),
            (
                "![x](https://example.com)",
                json!([paragraph(json!([
                    text("!"),
                    link("x", "https://example.com")
                ]))]),
            ),
            (
                "| a |\n|---|",
                json!([paragraph(
                    json!([text("| a |"), {"type": "hardBreak"}, text("|---|")])
                )]),
            ),
            // Only the first word after a fence can be the language, so the rest is code.
            (
                "```rust\nx\n```",
                json!([{"type": "codeBlock", "attrs": {"language": "rust"}, "content": [text("x")]}]),
            ),
            (
                "```SELECT *  FROM a\nb\n```",
                json!([{"type": "codeBlock", "content": [text("SELECT *  FROM a\nb")]}]),
            ),
            (
                "~~~ note ~~~",
                json!([{"type": "codeBlock", "content": [text("note ~~~")]}]),
            ),
            ("    x", json!([line("x")])),
            (
                "a\r\nb",
                json!([paragraph(
                    json!([text("a"), {"type": "hardBreak"}, text("b")])
                )]),
            ),
            ("", json!([])),
        ] {
            assert_eq!(from_markdown(markdown), doc(content), "{markdown}");
        }
    }

    /// Too deep would overflow the stack, or give JSON that can't be read back.
    #[test]
    fn very_deep_or_long() {
        let nested = |open: &str, close: &str| {
            let times = 1_500;
            format!("{}end{}", open.repeat(times), close.repeat(times))
        };
        let texts = [
            "> ".repeat(100) + "end",
            "- ".repeat(100) + "end",
            "1. ".repeat(100) + "end",
            (0..100).map(|i| "  ".repeat(i) + "- end\n").collect(),
            nested("*a ", " b*"),
            nested("**a *b ", " c* d**"),
            nested("~~a ", " b~~"),
            nested("[", "](https://a.b)"),
            nested("`", ""),
            nested("<a@", ""),
            // These stay text.
            nested("> ", ""),
            nested("- ", ""),
            "**end** ".repeat(LONGEST),
        ];
        std::thread::scope(|scope| {
            for text in texts {
                scope.spawn(move || {
                    let document = from_markdown(&text);
                    let json = document.to_string();
                    assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), document);
                    assert!(json.contains("end"));
                    super::super::read(&document);
                    to_markdown(&document);
                });
            }
        });
    }

    #[test]
    fn what_cant_be_parsed_is_text() {
        let deep = "> ".repeat(101) + "x";
        let two = format!("**a**\nb\n\n\n{deep}");
        let expected = json!([
            paragraph(json!([text("**a**"), {"type": "hardBreak"}, text("b")])),
            line(&deep),
        ]);
        assert_eq!(from_markdown(&two), doc(expected));
        // Only quotes and lists count, not a wide line of code.
        let wide = " ".repeat(300) + "x";
        let code = json!([{"type": "codeBlock", "content": [text(&wide)]}]);
        assert_eq!(from_markdown(&format!("```\n{wide}\n```")), doc(code));
        // markdown 1.0.0 panics on this one.
        let lines = [text("- ```"), json!({"type": "hardBreak"}), text("1. x")];
        let expected = json!([paragraph(json!(lines))]);
        assert_eq!(from_markdown("- ```\n1. x"), doc(expected));
    }
}
