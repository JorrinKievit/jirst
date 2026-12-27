//! Html from the clipboard, and for it. Tags we don't know count as their text.

use serde_json::{Value, json};

use super::{
    Mark,
    act::{web_address, with_mark},
    line::{ATOM, Line},
    tree::{Holder, Node, TextKind},
};
use crate::adf::{self, Inline, Marks};

/// Html that is nested deeper goes on at this level. Each level is two in JSON, and `serde_json`
/// reads at most 128 of those.
const DEEPEST: usize = 50;
/// Each can become a block of its own, which takes about a kilobyte of memory.
const MOST_TAGS: usize = 300_000;

enum Html {
    Text(String),
    Tag(Tag),
}

#[derive(Default)]
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Html>,
}

impl Tag {
    fn attr(&self, name: &str) -> &str {
        let attr = self.attrs.iter().find(|(it, _)| it == name);
        attr.map_or("", |(_, value)| value)
    }

    /// A property from the `style` attribute, in small letters.
    fn style(&self, name: &str) -> Option<String> {
        let mut styles = self.attr("style").split(';');
        styles.find_map(|style| {
            let (it, value) = style.split_once(':')?;
            let is = it.trim().eq_ignore_ascii_case(name);
            is.then(|| value.trim().to_ascii_lowercase())
        })
    }
}

/// Html as blocks in Jira's format. Not everything in it is allowed everywhere.
pub(super) fn read(html: &str) -> Vec<Value> {
    // Not only between the marks for what was copied: Excel puts the start of its table before.
    // Windows puts a few lines about those marks in front.
    let start = html.starts_with("Version:").then(|| html.find('<'));
    let tree = parse(&html[start.flatten().unwrap_or(0)..]);
    let mut out = Out::default();
    out.add_all(&tree, &Style::default());
    out.blocks()
}

/// What a html file has for a page.
#[derive(Default)]
pub(crate) struct File {
    pub title: Option<String>,
    pub blocks: Vec<Value>,
    /// Addresses of links to other files, in order.
    pub links: Vec<String>,
    /// The file of the page above it, in an export of Confluence.
    pub above: Option<String>,
    /// The list of all pages in that export.
    pub index: Option<String>,
    /// What has no place in a page, by the name of its tag.
    pub lost: Vec<String>,
}

/// Html from a file, with colours, and with pictures by the address they have there.
/// `None` when there is more in it than fits in a page.
pub(super) fn read_file(html: &str) -> Option<File> {
    if html.len() > super::paste::LARGEST || html.matches('<').count() > MOST_TAGS {
        return None;
    }
    let tree = parse(html);
    let mut file = File::default();
    let words = |tag: &Tag| {
        let mut words = String::new();
        add_words(&tag.children, &mut words);
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    file.title = find(&tree, &|tag| tag.name == "title").map(words);
    // An export of Confluence has a list of the pages above it, and the text in a part of its own.
    let main = find(&tree, &|tag| tag.attr("id") == "main-content");
    let crumbs = find(&tree, &|tag| tag.attr("id") == "breadcrumbs");
    // Many websites have these two as well, but not this one.
    let heading = find(&tree, &|tag| tag.attr("id") == "title-heading");
    let is_export = main.is_some() && heading.is_some();
    if let Some(crumbs) = crumbs.filter(|_| is_export) {
        let mut above = Vec::new();
        add_links(&crumbs.children, &mut above);
        file.index = above.first().cloned();
        file.above = above.pop();
        let space = find(&crumbs.children, &|tag| tag.name == "a").map(words);
        let title = file.title.as_deref().zip(space.as_deref());
        let title = title.and_then(|(title, space)| title.strip_prefix(space)?.strip_prefix(" : "));
        file.title = title.map(str::to_string).or(file.title);
    }
    let part = main
        .filter(|_| is_export)
        .map_or(&tree, |main| &main.children);
    add_links(part, &mut file.links);
    add_lost(part, false, &mut file.lost);
    let style = Style {
        file: true,
        ..Style::default()
    };
    let mut out = Out::default();
    out.add_all(part, &style);
    file.blocks = out.blocks();
    Some(file)
}

/// The first tag like this, from the top.
fn find<'a>(nodes: &'a [Html], is: &dyn Fn(&Tag) -> bool) -> Option<&'a Tag> {
    nodes.iter().find_map(|node| match node {
        Html::Tag(tag) if is(tag) => Some(tag),
        Html::Tag(tag) => find(&tag.children, is),
        Html::Text(_) => None,
    })
}

fn add_links(nodes: &[Html], out: &mut Vec<String>) {
    for node in nodes {
        let Html::Tag(tag) = node else { continue };
        let to = tag.attr("href").trim();
        let is_lost = !to.is_empty() && !to.starts_with('#') && web_address(to).is_none();
        if tag.name == "a" && is_lost {
            out.push(to.into());
        }
        add_links(&tag.children, out);
    }
}

fn add_lost(nodes: &[Html], in_table: bool, out: &mut Vec<String>) {
    for node in nodes {
        let Html::Tag(tag) = node else { continue };
        let is_table = tag.name == "table";
        let is_field = matches!(&*tag.name, "select" | "textarea")
            || tag.name == "input" && !matches!(tag.attr("type"), "checkbox" | "hidden");
        let is_whole = matches!(
            &*tag.name,
            "svg" | "math" | "object" | "embed" | "iframe" | "video" | "audio" | "canvas"
        );
        if is_whole || is_field || is_table && in_table {
            out.push(tag.name.clone());
        }
        // What is in one of these isn't read either.
        if !is_whole {
            add_lost(&tag.children, in_table || is_table, out);
        }
    }
}

/// `#rrggbb` for a colour from a style.
fn colour(css: &str) -> Option<String> {
    if let Some(hex) = css.strip_prefix('#') {
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 => hex.to_string(),
            _ => return None,
        };
        let is_hex = hex.bytes().all(|c| c.is_ascii_hexdigit());
        return is_hex.then(|| format!("#{hex}"));
    }
    if let Some(parts) = css.strip_prefix("rgb") {
        let parts = parts.trim_start_matches('a').trim_matches(['(', ')']);
        let mut parts = parts.split([',', ' ', '/']).filter(|it| !it.is_empty());
        let mut part = || parts.next()?.trim().parse::<u8>().ok();
        let (red, green, blue) = (part()?, part()?, part()?);
        // Fully see-through.
        let is_clear = parts.next().is_some_and(|it| it.parse() == Ok(0.0));
        return (!is_clear).then(|| format!("#{red:02x}{green:02x}{blue:02x}"));
    }
    let names = [
        ("red", "#ff0000"),
        ("green", "#008000"),
        ("blue", "#0000ff"),
        ("yellow", "#ffff00"),
        ("orange", "#ffa500"),
        ("purple", "#800080"),
        ("gray", "#808080"),
        ("grey", "#808080"),
        ("silver", "#c0c0c0"),
        ("maroon", "#800000"),
        ("navy", "#000080"),
        ("teal", "#008080"),
        ("lime", "#00ff00"),
        ("aqua", "#00ffff"),
        ("cyan", "#00ffff"),
        ("fuchsia", "#ff00ff"),
        ("magenta", "#ff00ff"),
        ("olive", "#808000"),
        ("brown", "#a52a2a"),
        ("pink", "#ffc0cb"),
        ("white", "#ffffff"),
    ];
    let found = names.iter().find(|(name, _)| *name == css);
    found.map(|(_, hex)| (*hex).into())
}

/// Ids of the attachments that Jira put in html as a picture or a file, in order.
pub(crate) fn attachments(html: &str) -> Vec<String> {
    fn add(nodes: &[Html], out: &mut Vec<String>) {
        for node in nodes {
            let Html::Tag(tag) = node else { continue };
            let address = match &*tag.name {
                // A link that someone pasted to a file isn't the file.
                "a" if !tag.attr("class").contains("external-link") => tag.attr("href"),
                "img" => tag.attr("src"),
                _ => "",
            };
            if let Some((_, id)) = address.split_once("/attachment/content/") {
                let end = id.find(|c: char| !c.is_ascii_digit()).unwrap_or(id.len());
                out.extend((end > 0).then(|| id[..end].to_string()));
            }
            add(&tag.children, out);
        }
    }
    let mut out = Vec::new();
    add(&parse(html), &mut out);
    out
}

/// `json!` would copy the content, again for every level it's in.
fn node(kind: &str, content: Vec<Value>) -> Value {
    let mut node = json!({"type": kind});
    node["content"] = Value::Array(content);
    node
}

fn parse(html: &str) -> Vec<Html> {
    let mut open = vec![Tag::default()];
    let mut rest = html;
    while !rest.is_empty() {
        let text = rest.find('<').unwrap_or(rest.len());
        if text > 0 {
            add_text(&mut open, &rest[..text]);
            rest = &rest[text..];
            continue;
        }
        let after = &rest[1..];
        let until = |end: &str| rest.find(end).map_or("", |i| &rest[i + end.len()..]);
        if after.starts_with("!--") {
            rest = until("-->");
        } else if after.starts_with(['!', '?']) {
            rest = until(">");
        } else if let Some(name) = after.strip_prefix('/') {
            let name = name
                .split(['>', ' ', '\n', '\t'])
                .next()
                .unwrap_or_default();
            close(&mut open, &name.to_ascii_lowercase());
            rest = until(">");
        } else if after.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let (tag, closed, next) = read_tag(after);
            rest = next;
            if tag.name == "title" && closed {
                continue;
            }
            if matches!(
                &*tag.name,
                "script" | "style" | "template" | "noscript" | "title"
            ) {
                let ends = |(i, _): &(usize, &str)| {
                    let name = rest.get(i + 2..i + 2 + tag.name.len());
                    name.is_some_and(|name| name.eq_ignore_ascii_case(&tag.name))
                };
                let end = rest.match_indices("</").find(ends);
                let (inside, after) = rest.split_at(end.map_or(rest.len(), |(i, _)| i));
                rest = after;
                if tag.name == "title"
                    && let Some(last) = open.last_mut()
                {
                    // Its words, whatever tags there seem to be in it.
                    let words = vec![Html::Text(unescape(inside))];
                    last.children.push(Html::Tag(Tag {
                        children: words,
                        ..tag
                    }));
                }
                continue;
            }
            open_tag(&mut open, tag, closed);
        } else {
            add_text(&mut open, "<");
            rest = after;
        }
    }
    while open.len() > 1 {
        close_last(&mut open);
    }
    open.pop().map(|root| root.children).unwrap_or_default()
}

fn add_text(open: &mut [Tag], text: &str) {
    if let Some(tag) = open.last_mut() {
        tag.children.push(Html::Text(unescape(text)));
    }
}

/// Reads what comes after a `<`. Gives the tag, whether it is closed already, and the rest.
fn read_tag(html: &str) -> (Tag, bool, &str) {
    let ends = |c: char| c.is_whitespace() || matches!(c, '>' | '/');
    let end = html.find(ends).unwrap_or(html.len());
    let mut tag = Tag {
        name: html[..end].to_ascii_lowercase(),
        ..Tag::default()
    };
    let mut rest = &html[end..];
    let mut closed = false;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
            break;
        }
        if let Some(after) = rest.strip_prefix('/') {
            closed = after.starts_with('>');
            rest = after;
            continue;
        }
        if rest.is_empty() {
            break;
        }
        let ends = |c: char| c.is_whitespace() || matches!(c, '>' | '/' | '=');
        // A name has at least one letter, so this always goes on.
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let end = rest[first..].find(ends).map_or(rest.len(), |i| i + first);
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
            (value, rest) = match quote {
                Some(quote) => after[1..].split_once(quote).unwrap_or((&after[1..], "")),
                None => {
                    let end = after.find(|c: char| c.is_whitespace() || c == '>');
                    after.split_at(end.unwrap_or(after.len()))
                }
            };
        }
        tag.attrs.push((name, unescape(value)));
    }
    let empty = [
        "br", "hr", "img", "input", "meta", "link", "col", "wbr", "base",
    ];
    closed |= empty.contains(&&*tag.name);
    (tag, closed, rest)
}

fn open_tag(open: &mut Vec<Tag>, tag: Tag, closed: bool) {
    // These end by themselves when another one starts.
    let (ends, within): (&[&str], &[&str]) = match &*tag.name {
        "li" => (&["li"], &["ul", "ol"]),
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "tr" => (&["tr"], &["table"]),
        "tbody" | "thead" | "tfoot" => (&["tbody", "thead", "tfoot"], &["table"]),
        name if is_block(name) => (&["p"], &["td", "th", "li", "table", "div", "blockquote"]),
        _ => (&[], &[]),
    };
    let found = open
        .iter()
        .rposition(|it| ends.contains(&&*it.name) || within.contains(&&*it.name));
    if let Some(i) = found.filter(|i| *i > 0 && ends.contains(&&*open[*i].name)) {
        while open.len() > i {
            close_last(open);
        }
    }
    if closed || open.len() > DEEPEST {
        if let Some(last) = open.last_mut() {
            last.children.push(Html::Tag(tag));
        }
    } else {
        open.push(tag);
    }
}

fn close(open: &mut Vec<Tag>, name: &str) {
    let is_table = |name: &str| matches!(name, "td" | "th" | "tr" | "table" | "tbody" | "thead");
    let found = open
        .iter()
        .rposition(|tag| tag.name == name || is_table(&tag.name) && !is_table(name));
    if let Some(i) = found.filter(|i| *i > 0 && open[*i].name == name) {
        while open.len() > i {
            close_last(open);
        }
    }
}

fn close_last(open: &mut Vec<Tag>) {
    if let Some(tag) = open.pop()
        && let Some(last) = open.last_mut()
    {
        last.children.push(Html::Tag(tag));
    }
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "center"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "html"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "ul"
            | "caption"
    )
}

/// The names of the characters from U+00A0.
const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg \
    macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 \
    iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave \
    Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc \
    Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc \
    euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave \
    uacute ucirc uuml yacute thorn yuml";

/// With the letters that `&amp;` and the like stand for.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.bytes().take(11).position(|c| c == b';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let number =
                name.strip_prefix('#')
                    .and_then(|number| match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => number.parse().ok(),
                    });
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                "bull" => '•',
                "middot" => '·',
                "euro" => '€',
                "copy" => '©',
                "reg" => '®',
                "trade" => '™',
                _ => match LATIN.split(' ').position(|it| it == name) {
                    Some(at) => char::from_u32(0xa0 + at as u32)?,
                    None => char::from_u32(number?)?,
                },
            };
            Some((c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Default)]
struct Style {
    marks: Marks,
    /// Spaces and new lines count.
    pre: bool,
    /// From a file: colours and pictures count.
    file: bool,
}

/// The blocks so far, and the line that is still being filled.
#[derive(Default)]
struct Out {
    done: Vec<Value>,
    line: Line,
}

impl Out {
    fn blocks(mut self) -> Vec<Value> {
        self.end_line();
        nest_word_lists(self.done)
    }

    fn end_line(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let end = line.text.trim_end().len();
        line = line.slice(0..end);
        if !line.is_empty() {
            self.done.push(node("paragraph", line.write()));
        }
    }

    fn inside(tag: &Tag, style: &Style) -> Vec<Value> {
        let mut out = Out::default();
        out.add_all(&tag.children, style);
        out.blocks()
    }

    fn add_all(&mut self, nodes: &[Html], style: &Style) {
        for node in nodes {
            match node {
                Html::Text(text) => self.add_text(text, style),
                Html::Tag(tag) => self.add_tag(tag, style),
            }
        }
    }

    fn add_text(&mut self, text: &str, style: &Style) {
        let mut words = String::new();
        for c in text.chars().filter(|c| *c != ATOM && *c != '\r') {
            let last = words
                .chars()
                .next_back()
                .or(self.line.text.chars().next_back());
            match c {
                '\n' | ' ' | '\t' if !style.pre => {
                    if last.is_some_and(|last| last != ' ' && last != '\n') {
                        words.push(' ');
                    }
                }
                '\u{a0}' => words.push(' '),
                c if c.is_control() && !matches!(c, '\n' | '\t') => {}
                c => words.push(c),
            }
        }
        let marks = super::act::mark_list(&style.marks);
        self.line.push(Line::marked(&words, &marks.into()));
    }

    fn add_tag(&mut self, tag: &Tag, style: &Style) {
        let mut style = style.clone();
        let marks = &mut style.marks;
        match &*tag.name {
            "b" | "strong" => marks.bold = true,
            "i" | "em" | "cite" => marks.italic = true,
            "u" | "ins" => marks.underline = true,
            "s" | "strike" | "del" => marks.strike = true,
            "code" | "kbd" | "samp" | "tt" => marks.code = true,
            "sub" => (marks.sub, marks.sup) = (true, false),
            "sup" => (marks.sub, marks.sup) = (false, true),
            "a" => marks.link = web_address(tag.attr("href")).or(marks.link.take()),
            _ => {}
        }
        // Google Docs puts everything in a bold tag that isn't bold.
        if let Some(weight) = tag.style("font-weight") {
            marks.bold = match weight.parse::<u32>() {
                Ok(weight) => weight >= 600,
                Err(_) => weight.starts_with("bold"),
            };
        }
        if style.file && marks.link.is_none() {
            // Black is what a text has already, and so is a white background.
            let old = (tag.name == "font").then(|| tag.attr("color").to_ascii_lowercase());
            if let Some(it) = tag.style("color").or(old).filter(|it| !it.is_empty()) {
                marks.colour = colour(&it).filter(|it| it != "#000000");
            }
            // That of a whole block is no marker on its words.
            let is_word = !is_block(&tag.name)
                && !matches!(&*tag.name, "td" | "th" | "tr" | "tbody" | "thead" | "tfoot");
            let back = tag.style("background-color").or(tag.style("background"));
            let back = back.filter(|_| is_word);
            if let Some(it) = back {
                marks.background = colour(&it).filter(|it| it != "#ffffff");
            }
        }
        if let Some(it) = tag.style("font-style") {
            marks.italic = it == "italic" || it == "oblique";
        }
        for name in ["text-decoration", "text-decoration-line"] {
            if let Some(it) = tag.style(name) {
                marks.underline |= it.contains("underline");
                marks.strike |= it.contains("line-through");
            }
        }
        match tag.style("vertical-align").as_deref() {
            Some("super") => (marks.sub, marks.sup) = (false, true),
            Some("sub") => (marks.sub, marks.sup) = (true, false),
            _ => {}
        }
        if marks.link.is_some() {
            // Every link is underlined already.
            marks.underline = false;
        }
        if let Some(space) = tag.style("white-space") {
            style.pre = space.starts_with("pre") || space == "break-spaces";
        }
        match &*tag.name {
            "br" => self.line.push(Line::plain("\n")),
            "img" if style.file => self.add_picture(tag, &style),
            "input" if style.file && tag.attr("type") == "checkbox" => {
                let is_done = tag.attrs.iter().any(|(name, _)| name == "checked");
                self.line
                    .push(Line::plain(if is_done { "☑ " } else { "☐ " }));
            }
            "title" => {}
            // Pictures would have to come from another site.
            "img" | "input" | "svg" | "xml" | "object" | "iframe" | "video" | "audio" => {}
            "hr" => {
                self.end_line();
                self.done.push(json!({"type": "rule"}));
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.end_line();
                let level = tag.name[1..].parse::<u64>().unwrap_or(1);
                for mut block in Out::inside(tag, &style) {
                    if block["type"] == "paragraph" {
                        // Headings are bold by themselves, and Word says so once more.
                        let mut line = Line::read(adf::content(&block));
                        let all = 0..line.text.len();
                        line.change_marks(all, |marks| with_mark(marks, &Mark::Bold, false));
                        block["content"] = line.write().into();
                        block["type"] = "heading".into();
                        block["attrs"] = json!({"level": level});
                    }
                    self.done.push(block);
                }
            }
            "ul" | "ol" => {
                self.end_line();
                self.done.extend(list(tag, &style));
            }
            "blockquote" => {
                self.end_line();
                let content = Out::inside(tag, &style);
                if !content.is_empty() {
                    self.done.push(node("blockquote", content));
                }
            }
            "pre" => {
                self.end_line();
                let mut text = String::new();
                add_words(&tag.children, &mut text);
                let text = super::act::clean(text.trim_matches('\n'));
                if !text.is_empty() {
                    let content = json!([{"type": "text", "text": text}]);
                    self.done
                        .push(json!({"type": "codeBlock", "content": content}));
                }
            }
            "table" => {
                self.end_line();
                let mut rows = Vec::new();
                add_rows(tag, &style, &mut rows, &mut self.done);
                if !rows.is_empty() {
                    self.done.push(node("table", rows));
                }
            }
            "p" if tag.style("mso-list").is_some_and(|it| it != "ignore") => {
                self.end_line();
                self.add_word_item(tag, &style);
            }
            _ if tag.style("mso-list").is_some_and(|it| it == "ignore") => {}
            name if is_block(name) => {
                self.end_line();
                self.add_all(&tag.children, &style);
                self.end_line();
            }
            _ => self.add_all(&tag.children, &style),
        }
    }

    /// The address stays, for whoever has the files. A small face in a text is its character.
    fn add_picture(&mut self, tag: &Tag, style: &Style) {
        let name = tag.attr("alt");
        if tag.attr("class").split(' ').any(|it| it == "emoticon") {
            let face = tag.attr("data-emoji-fallback");
            let face = if face.is_empty() { name } else { face };
            return self.add_text(face, style);
        }
        self.end_line();
        self.done
            .push(picture(tag.attr("src"), name, style.marks.link.as_deref()));
    }

    /// Word writes a list as paragraphs with their own bullets.
    fn add_word_item(&mut self, tag: &Tag, style: &Style) {
        let list = tag.style("mso-list").unwrap_or_default();
        let level = list.split_once("level").map_or("", |(_, level)| level);
        let digits = level.trim_start_matches(|c: char| !c.is_ascii_digit());
        let digits = digits.split(|c: char| !c.is_ascii_digit()).next();
        let level: u64 = digits.and_then(|it| it.parse().ok()).unwrap_or(1);
        let mut marker = String::new();
        add_marker(&tag.children, &mut marker);
        let ordered = marker.trim().ends_with(['.', ')']);
        self.done.extend(Out::inside(tag, style).into_iter().map(|block| {
            json!({"type": "wordItem", "level": level.clamp(1, 6), "ordered": ordered, "content": [block]})
        }));
    }
}

/// A picture that is still somewhere else, with where a click on it goes.
pub(crate) fn picture(address: &str, name: &str, link: Option<&str>) -> Value {
    let attrs = json!({"type": "external", "url": address, "alt": name});
    let mut media = json!({"type": "media", "attrs": attrs});
    if let Some(link) = link.and_then(web_address) {
        media["marks"] = json!([super::act::link_mark(&link)]);
    }
    json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [media]})
}

fn add_marker(nodes: &[Html], out: &mut String) {
    for node in nodes {
        if let Html::Tag(tag) = node {
            if tag.style("mso-list").is_some_and(|it| it == "ignore") {
                add_words(&tag.children, out);
            } else {
                add_marker(&tag.children, out);
            }
        }
    }
}

/// Puts the items that came from Word after each other in lists.
fn nest_word_lists(blocks: Vec<Value>) -> Vec<Value> {
    fn add(items: &mut Vec<Value>, level: u64, ordered: bool, content: Value) {
        let kind = if ordered { "orderedList" } else { "bulletList" };
        let starts = items
            .last()
            .is_none_or(|last| last["fromWord"] != true || level <= 1 && last["type"] != kind);
        if starts {
            items.push(json!({"type": kind, "fromWord": true, "content": []}));
        }
        let Some(list) = items.last_mut().and_then(|it| it["content"].as_array_mut()) else {
            return;
        };
        if level <= 1 {
            list.push(json!({"type": "listItem", "content": content}));
            return;
        }
        if list.is_empty() {
            list.push(json!({"type": "listItem", "content": [{"type": "paragraph"}]}));
        }
        if let Some(inside) = list.last_mut().and_then(|it| it["content"].as_array_mut()) {
            add(inside, level - 1, ordered, content);
        }
    }
    fn clean(node: &mut Value) {
        if let Some(node) = node.as_object_mut() {
            node.remove("fromWord");
        }
        let content = node.get_mut("content").and_then(Value::as_array_mut);
        content.into_iter().flatten().for_each(clean);
    }
    if !blocks.iter().any(|block| block["type"] == "wordItem") {
        return blocks;
    }
    let mut out = Vec::new();
    for mut block in blocks {
        if block["type"] == "wordItem" {
            let level = block["level"].as_u64().unwrap_or(1);
            let ordered = block["ordered"] == true;
            add(&mut out, level, ordered, block["content"].take());
        } else {
            out.push(block);
        }
    }
    out.iter_mut().for_each(clean);
    out
}

/// Text where only items or rows belong.
fn loose(text: &Html, style: &Style) -> Vec<Value> {
    let mut out = Out::default();
    out.add_all(std::slice::from_ref(text), style);
    out.blocks()
}

fn list(tag: &Tag, style: &Style) -> Option<Value> {
    let mut items: Vec<Value> = Vec::new();
    for child in &tag.children {
        let child = match child {
            Html::Tag(child) => child,
            text => {
                let blocks = loose(text, style);
                if !blocks.is_empty() {
                    items.push(node("listItem", blocks));
                }
                continue;
            }
        };
        if matches!(&*child.name, "ul" | "ol") {
            // Google Docs puts a nested list next to its item.
            let nested = list(child, style);
            match items
                .last_mut()
                .and_then(|item| item["content"].as_array_mut())
            {
                Some(last) => last.extend(nested),
                None => items.extend(nested.map(|it| node("listItem", vec![it]))),
            }
            continue;
        }
        let mut out = Out::default();
        if child.name == "li" {
            let mut style = style.clone();
            style.pre = false;
            if style.file
                && tag
                    .attr("class")
                    .split(' ')
                    .any(|it| it == "inline-task-list")
            {
                let is_done = child.attr("class").split(' ').any(|it| it == "checked");
                out.line
                    .push(Line::plain(if is_done { "☑ " } else { "☐ " }));
            }
            out.add_all(&child.children, &style);
        } else {
            out.add_tag(child, style);
        }
        let mut content = out.blocks();
        if content.is_empty() {
            if child.name != "li" {
                continue;
            }
            content.push(json!({"type": "paragraph"}));
        }
        items.push(node("listItem", content));
    }
    if items.is_empty() {
        return None;
    }
    Some(if tag.name == "ol" {
        let first = tag.attr("start").parse::<u64>().unwrap_or(1);
        let mut list = node("orderedList", items);
        list["attrs"] = json!({"order": first});
        list
    } else {
        node("bulletList", items)
    })
}

/// The rows of a table. What isn't in a cell goes to `before`.
fn add_rows(tag: &Tag, style: &Style, rows: &mut Vec<Value>, before: &mut Vec<Value>) {
    for child in &tag.children {
        let child = match child {
            Html::Tag(child) => child,
            text => {
                before.extend(loose(text, style));
                continue;
            }
        };
        match &*child.name {
            "thead" | "tbody" | "tfoot" => add_rows(child, style, rows, before),
            "tr" => {
                let mut cells = Vec::new();
                for cell in &child.children {
                    match cell {
                        Html::Tag(cell) if matches!(&*cell.name, "td" | "th") => {
                            cells.push(read_cell(cell, style));
                        }
                        other => before.extend(loose(other, style)),
                    }
                }
                if !cells.is_empty() {
                    rows.push(node("tableRow", cells));
                }
            }
            "colgroup" | "col" => {}
            _ => before.extend(Out::inside(child, style)),
        }
    }
}

fn read_cell(cell: &Tag, style: &Style) -> Value {
    let mut attrs = json!({});
    for name in ["colspan", "rowspan"] {
        let span = cell.attr(name).trim().parse::<u64>().unwrap_or(1);
        if span > 1 {
            attrs[name] = span.min(100).into();
        }
    }
    let kind = if cell.name == "th" {
        "tableHeader"
    } else {
        "tableCell"
    };
    let mut content = Out::inside(cell, style);
    if content.is_empty() {
        content.push(json!({"type": "paragraph"}));
    }
    let mut cell = node(kind, content);
    cell["attrs"] = attrs;
    cell
}

fn add_words(nodes: &[Html], out: &mut String) {
    for node in nodes {
        match node {
            Html::Text(text) => out.push_str(text),
            Html::Tag(tag) if tag.name == "br" => out.push('\n'),
            Html::Tag(tag) => {
                let own_line = is_block(&tag.name);
                if own_line && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                add_words(&tag.children, out);
            }
        }
    }
}

pub(super) fn write(nodes: &[Node]) -> String {
    let mut out = String::new();
    nodes.iter().for_each(|node| write_node(node, &mut out));
    out
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Text(it) => {
            let (open, close) = match &it.kind {
                TextKind::Paragraph => ("<p>".into(), "</p>".into()),
                TextKind::Heading(level) => (format!("<h{level}>"), format!("</h{level}>")),
                TextKind::Code { .. } => ("<pre><code>".into(), "</code></pre>".to_owned()),
                TextKind::Task { done: true } => ("<li>☑ ".into(), "</li>".into()),
                TextKind::Task { done: false } => ("<li>☐ ".into(), "</li>".into()),
                TextKind::Decision => ("<li>".into(), "</li>".into()),
            };
            out.push_str(&open);
            if it.is_code() {
                out.push_str(&escape(&it.line.text));
            } else {
                write_line(&it.line, out);
            }
            out.push_str(&close);
        }
        Node::Holder(it) => {
            let (open, close): (String, &str) = match &it.kind {
                Holder::Bullets | Holder::Tasks | Holder::Decisions => ("<ul>".into(), "</ul>"),
                Holder::Numbers { first } => (format!("<ol start=\"{first}\">"), "</ol>"),
                Holder::Item => ("<li>".into(), "</li>"),
                Holder::Quote => ("<blockquote>".into(), "</blockquote>"),
                Holder::Panel(_) | Holder::Layout | Holder::Column { .. } | Holder::Macro(_) => {
                    ("<div>".into(), "</div>")
                }
                Holder::Expand { title } => {
                    let title = escape(title);
                    (
                        format!("<details open><summary>{title}</summary>"),
                        "</details>",
                    )
                }
                Holder::Table => ("<table>".into(), "</table>"),
                Holder::Row => ("<tr>".into(), "</tr>"),
                Holder::Cell {
                    header,
                    columns,
                    rows,
                } => {
                    let (name, end) = if *header {
                        ("th", "</th>")
                    } else {
                        ("td", "</td>")
                    };
                    let mut open = format!("<{name}");
                    if *columns > 1 {
                        open.push_str(&format!(" colspan=\"{columns}\""));
                    }
                    if *rows > 1 {
                        open.push_str(&format!(" rowspan=\"{rows}\""));
                    }
                    (open + ">", end)
                }
            };
            out.push_str(&open);
            it.children.iter().for_each(|child| write_node(child, out));
            out.push_str(close);
        }
        Node::Whole(it) if it.name == "rule" => out.push_str("<hr>"),
        Node::Whole(it) => {
            let words = adf::plain(&it.raw);
            if !words.is_empty() {
                out.push_str(&format!("<p>{}</p>", escape(&words)));
            }
        }
    }
}

fn write_line(line: &Line, out: &mut String) {
    for (range, marks) in line.segments(0..line.text.len()) {
        if let Some(atom) = line.atom_at(range.start) {
            match &atom.inline {
                Inline::Break => out.push_str("<br>"),
                Inline::Link { url } if adf::is_safe_link(url) => {
                    let url = escape(url);
                    out.push_str(&format!("<a href=\"{url}\">{url}</a>"));
                }
                _ => out.push_str(&escape(&line.slice(range).words())),
            }
            continue;
        }
        let marks = adf::marks_of(&marks);
        let mut tags: Vec<(String, &str)> = Vec::new();
        if let Some(url) = marks.link.filter(|url| adf::is_safe_link(url)) {
            tags.push((format!("<a href=\"{}\">", escape(&url)), "</a>"));
        }
        for (on, name, end) in [
            (marks.bold, "<strong>", "</strong>"),
            (marks.italic, "<em>", "</em>"),
            (marks.underline, "<u>", "</u>"),
            (marks.strike, "<s>", "</s>"),
            (marks.code, "<code>", "</code>"),
            (marks.sub, "<sub>", "</sub>"),
            (marks.sup, "<sup>", "</sup>"),
        ] {
            if on {
                tags.push((name.into(), end));
            }
        }
        for (name, colour) in [
            ("color", marks.colour),
            ("background-color", marks.background),
        ] {
            if let Some(colour) = colour {
                tags.push((
                    format!("<span style=\"{name}: {}\">", escape(&colour)),
                    "</span>",
                ));
            }
        }
        tags.iter().for_each(|(open, _)| out.push_str(open));
        out.push_str(&escape(&line.text[range]).replace('\n', "<br>"));
        tags.iter().rev().for_each(|(_, close)| out.push_str(close));
    }
}

pub(crate) fn escape(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}
