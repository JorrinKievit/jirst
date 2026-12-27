//! A page from a Word file. It becomes html first, because that already becomes blocks, with lists,
//! merged cells and marks that a page takes.

use std::collections::{HashMap, HashSet};

use quick_xml::{Reader, events::Event};

use super::{
    ImportError, Imported, LOST_LINK, LOST_LINKS, Lost, Page, Room, Source, inside, title,
};
use crate::editor::{self, html::escape};

pub(super) const INNER_TABLE: &str = "table in a table, now as text";
pub(super) const INNER_TABLES: &str = "tables in a table, now as text";
/// The text of a page is at most 5 MB, and Word writes about ten times as much around it.
const LARGEST_PART: u64 = 50 << 20;
const LARGEST_HTML: usize = 8 << 20;
/// Parts of one paragraph, or of all styles. Each takes about 100 bytes.
const MOST_PARTS: usize = 300_000;
const DEEPEST: usize = 200;
/// Tables in tables.
const DEEPEST_TABLE: usize = 20;
/// Numbering in Word has this many levels.
const LEVELS: usize = 9;

pub(super) fn read(
    source: &mut Source,
    room: &mut Room,
    name: &str,
) -> Result<Imported, ImportError> {
    let whole = links(source, room, "", "_rels/.rels")?;
    let main = whole
        .into_values()
        .find(|link| link.kind == "officeDocument");
    let main = main.and_then(|link| link.part).ok_or(ImportError::Broken)?;
    let document = source
        .read_text(&main, room, LARGEST_PART)?
        .ok_or(ImportError::Broken)?;
    let folder = main.rsplit_once('/').map_or("", |(folder, _)| folder);
    let of_part = |part: &str| {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        format!("{folder}/_rels/{file}.rels")
            .trim_start_matches('/')
            .to_string()
    };
    let own = links(source, room, folder, &of_part(&main))?;
    // The styles, numbers and notes are in files of their own, and the document may do without.
    let mut part = |kind: &str| -> Result<(Vec<u8>, String), ImportError> {
        let link = own.values().find(|link| link.kind == kind);
        let Some(part) = link.and_then(|link| link.part.clone()) else {
            return Ok(Default::default());
        };
        Ok((
            source
                .read_text(&part, room, LARGEST_PART)?
                .unwrap_or_default(),
            part,
        ))
    };
    let styles = styles(&part("styles")?.0)?;
    let numbers = Numbers::read(&part("numbering")?.0)?;
    let footnotes = part("footnotes")?;
    let endnotes = part("endnotes")?;
    let mut writer = Writer {
        styles,
        numbers,
        links: own,
        folder: folder.into(),
        out: String::new(),
        lists: Vec::new(),
        fields: Vec::new(),
        notes: Vec::new(),
        title: None,
        cell: None,
        tables: 0,
        in_cells: 0,
        has_contents: false,
        lost: Lost::default(),
    };
    let mut xml = Xml::new(&document);
    if xml.open()?.name != "document" {
        return Err(ImportError::Broken);
    }
    // There can be a background before it.
    loop {
        let part = xml.open()?;
        if part.name == "body" {
            break;
        }
        xml.tree(part)?;
    }
    writer.blocks(&mut xml)?;
    drop(document);
    let mut html = std::mem::take(&mut writer.out);
    for (kind, (bytes, part)) in [("footnote", footnotes), ("endnote", endnotes)] {
        writer.links = links(source, room, folder, &of_part(&part))?;
        writer.read_notes(kind, &bytes)?;
    }
    if !writer.notes.is_empty() {
        html.push_str("<hr><ol>");
        for (_, note) in &writer.notes {
            html.push_str(&format!("<li>{note}</li>"));
        }
        html.push_str("</ol>");
    }
    let file = editor::from_html_file(&html).ok_or(ImportError::LongText)?;
    let mut blocks = file.blocks;
    let title = writer
        .title
        .unwrap_or_else(|| title(&mut blocks, super::file_title(name)));
    let page = Page {
        // Pictures have their place from here.
        name: main,
        title: super::short(&title),
        blocks,
        lost: writer.lost,
        links: Vec::new(),
        above: None,
        index: None,
    };
    page.finish(source, room)
}

#[derive(Default)]
struct Element {
    /// Without what is before the `:`.
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Child>,
}

enum Child {
    Element(Element),
    Text(String),
}

impl Element {
    fn attr(&self, name: &str) -> &str {
        let found = self.attrs.iter().find(|(it, _)| it == name);
        found.map_or("", |(_, value)| value)
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|child| match child {
            Child::Element(it) => Some(it),
            Child::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|it| it.name == name)
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.child(name).map(|it| it.attr("val"))
    }

    /// Whether something like bold is on. The element alone is enough.
    fn is_on(&self, name: &str) -> Option<bool> {
        self.value(name)
            .map(|it| !matches!(it, "0" | "false" | "off" | "none"))
    }

    fn text(&self) -> String {
        let texts = self.children.iter().filter_map(|child| match child {
            Child::Text(it) => Some(&**it),
            Child::Element(_) => None,
        });
        texts.collect()
    }

    /// Everything with this name that is in it, except what Word has for older versions.
    fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a Element>) {
        for child in self.elements().filter(|it| it.name != "Fallback") {
            if child.name == name {
                out.push(child);
            }
            child.all(name, out);
        }
    }

    fn has(&self, name: &str) -> bool {
        let mut found = Vec::new();
        self.all(name, &mut found);
        !found.is_empty()
    }

    /// The text in a shape. Word cuts it up inside words too, so only a paragraph gives a space.
    fn words(&self) -> String {
        let mut out = String::new();
        for child in self.elements().filter(|it| it.name != "Fallback") {
            match &*child.name {
                "t" => out.push_str(&child.text()),
                "p" => out.push_str(&format!("{} ", child.words())),
                "tab" | "br" => out.push(' '),
                _ => out.push_str(&child.words()),
            }
        }
        out
    }
}

enum Part {
    Open(Element),
    Close,
    Text(String),
    End,
}

/// The parts of an xml file. It never opens another file, and knows no entities but xml's own.
struct Xml<'a> {
    reader: Reader<&'a [u8]>,
}

impl<'a> Xml<'a> {
    fn new(bytes: &'a [u8]) -> Xml<'a> {
        let mut reader = Reader::from_reader(bytes);
        reader.config_mut().expand_empty_elements = true;
        Xml { reader }
    }

    /// The element that comes next. There can be blank lines before it.
    fn open(&mut self) -> Result<Element, ImportError> {
        loop {
            match self.next()? {
                Part::Open(it) => return Ok(it),
                Part::Text(_) => {}
                Part::Close | Part::End => return Err(ImportError::Broken),
            }
        }
    }

    fn next(&mut self) -> Result<Part, ImportError> {
        let own = |name: &[u8]| {
            let name = String::from_utf8_lossy(name);
            name.rsplit(':').next().unwrap_or_default().to_string()
        };
        let words = |bytes: &[u8]| {
            let raw = String::from_utf8_lossy(bytes);
            let words = quick_xml::escape::unescape(&raw).map(|it| it.into_owned());
            words.unwrap_or_else(|_| raw.into_owned())
        };
        loop {
            return Ok(
                match self.reader.read_event().map_err(|_| ImportError::Broken)? {
                    Event::Start(it) => {
                        let mut element = Element {
                            name: own(it.name().as_ref()),
                            ..Element::default()
                        };
                        for attr in it.attributes() {
                            let attr = attr.map_err(|_| ImportError::Broken)?;
                            let value = (own(attr.key.as_ref()), words(&attr.value));
                            element.attrs.push(value);
                        }
                        Part::Open(element)
                    }
                    Event::End(_) => Part::Close,
                    Event::Text(it) => Part::Text(String::from_utf8_lossy(&it).into_owned()),
                    Event::CData(it) => Part::Text(String::from_utf8_lossy(&it).into_owned()),
                    Event::GeneralRef(it) => Part::Text(words(
                        format!("&{};", String::from_utf8_lossy(&it)).as_bytes(),
                    )),
                    Event::Eof => Part::End,
                    _ => continue,
                },
            );
        }
    }

    /// The rest of an element that was just opened.
    fn tree(&mut self, element: Element) -> Result<Element, ImportError> {
        let mut open = vec![element];
        let mut parts = 0;
        loop {
            parts += 1;
            if parts > MOST_PARTS || open.len() > DEEPEST {
                return Err(ImportError::LongText);
            }
            match self.next()? {
                Part::Open(it) => open.push(it),
                Part::Text(it) => {
                    if let Some(last) = open.last_mut() {
                        last.children.push(Child::Text(it));
                    }
                }
                Part::Close => {
                    let done = open.pop().ok_or(ImportError::Broken)?;
                    match open.last_mut() {
                        Some(last) => last.children.push(Child::Element(done)),
                        None => return Ok(done),
                    }
                }
                Part::End => return Err(ImportError::Broken),
            }
        }
    }

    /// The whole file. Nothing for one that isn't there.
    fn root(bytes: &[u8]) -> Result<Element, ImportError> {
        if bytes.is_empty() {
            return Ok(Element::default());
        }
        let mut xml = Xml::new(bytes);
        let root = xml.open()?;
        xml.tree(root)
    }
}

struct Link {
    /// The last part of the address that says what it is.
    kind: String,
    address: String,
    /// The file in the zip, when it's in there.
    part: Option<String>,
}

/// What a part of the document points at, by id.
fn links(
    source: &mut Source,
    room: &mut Room,
    folder: &str,
    name: &str,
) -> Result<HashMap<String, Link>, ImportError> {
    let bytes = source
        .read_text(name, room, LARGEST_PART)?
        .unwrap_or_default();
    let root = Xml::root(&bytes)?;
    let links = root.elements().map(|it| {
        let address = it.attr("Target").to_string();
        let part = match address.strip_prefix('/') {
            _ if it.attr("TargetMode") == "External" => None,
            Some(whole) => inside("", whole),
            None => inside(folder, &address),
        };
        let kind = it.attr("Type").rsplit('/').next().unwrap_or_default();
        let link = Link {
            kind: kind.into(),
            address,
            part,
        };
        (it.attr("Id").to_string(), link)
    });
    Ok(links.collect())
}

/// How a piece of text looks. `None` is as it was.
#[derive(Clone, Default)]
struct Look {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    hidden: Option<bool>,
    colour: Option<String>,
    back: Option<String>,
    /// `sub`, `sup`, or something else for normal.
    height: Option<&'static str>,
}

impl Look {
    fn read(run: Option<&Element>) -> Look {
        let Some(run) = run else {
            return Look::default();
        };
        let hex = |value: &str| {
            let is_hex = value.len() == 6 && value.bytes().all(|c| c.is_ascii_hexdigit());
            // "auto" takes a colour away again.
            if is_hex {
                format!("#{value}")
            } else {
                String::new()
            }
        };
        let shade = run.child("shd").map(|it| hex(it.attr("fill")));
        let mark = run.value("highlight").map(|name| {
            let names = [
                ("yellow", "#ffff00"),
                ("green", "#00ff00"),
                ("cyan", "#00ffff"),
                ("magenta", "#ff00ff"),
                ("blue", "#0000ff"),
                ("red", "#ff0000"),
                ("darkBlue", "#000080"),
                ("darkCyan", "#008080"),
                ("darkGreen", "#008000"),
                ("darkMagenta", "#800080"),
                ("darkRed", "#800000"),
                ("darkYellow", "#808000"),
                ("darkGray", "#808080"),
                ("lightGray", "#c0c0c0"),
                ("black", "#000000"),
            ];
            let found = names.iter().find(|(it, _)| *it == name);
            found.map_or(String::new(), |(_, hex)| (*hex).into())
        });
        Look {
            bold: run.is_on("b"),
            italic: run.is_on("i"),
            underline: run.is_on("u"),
            strike: run.is_on("strike").or(run.is_on("dstrike")),
            hidden: run.is_on("vanish"),
            colour: run.value("color").map(hex),
            back: mark.or(shade),
            height: run.value("vertAlign").map(|it| match it {
                "superscript" => "sup",
                "subscript" => "sub",
                _ => "",
            }),
        }
    }

    /// With another one on top.
    fn with(self, top: Look) -> Look {
        Look {
            bold: top.bold.or(self.bold),
            italic: top.italic.or(self.italic),
            underline: top.underline.or(self.underline),
            strike: top.strike.or(self.strike),
            hidden: top.hidden.or(self.hidden),
            colour: top.colour.or(self.colour),
            back: top.back.or(self.back),
            height: top.height.or(self.height),
        }
    }

    fn wrap(&self, html: &str) -> String {
        let mut out = html.to_string();
        let mut around = |on: bool, tag: &str| {
            if on {
                out = format!("<{tag}>{out}</{tag}>");
            }
        };
        around(self.bold == Some(true), "b");
        around(self.italic == Some(true), "i");
        around(self.underline == Some(true), "u");
        around(self.strike == Some(true), "s");
        let height = self.height.unwrap_or_default();
        around(!height.is_empty(), height);
        for (name, colour) in [("color", &self.colour), ("background-color", &self.back)] {
            if let Some(colour) = colour.as_deref().filter(|it| !it.is_empty()) {
                out = format!("<span style=\"{name}:{colour}\">{out}</span>");
            }
        }
        out
    }
}

/// A style, with what it has from the ones below it.
#[derive(Clone, Default)]
struct Style {
    /// The same in every language, in small letters.
    name: String,
    look: Look,
    /// The level of a heading, from 0.
    outline: Option<usize>,
    list: Place,
}

/// Which numbering, and the level in it.
#[derive(Clone, Default)]
struct Place {
    number: Option<String>,
    level: Option<usize>,
}

impl Place {
    fn read(about: Option<&Element>) -> Place {
        let place = about.and_then(|it| it.child("numPr"));
        let value = |name: &str| place.and_then(|it| it.value(name));
        Place {
            number: value("numId").map(str::to_string),
            level: value("ilvl").and_then(|it| it.parse().ok()),
        }
    }

    fn with(self, top: Place) -> Place {
        Place {
            number: top.number.or(self.number),
            level: top.level.or(self.level),
        }
    }
}

fn outline(about: Option<&Element>) -> Option<usize> {
    about?.value("outlineLvl")?.parse().ok()
}

fn styles(bytes: &[u8]) -> Result<HashMap<String, Style>, ImportError> {
    let root = Xml::root(bytes)?;
    let all: HashMap<&str, &Element> = root
        .elements()
        .filter(|it| it.name == "style")
        .map(|it| (it.attr("styleId"), it))
        .collect();
    let whole = |id: &str| {
        let (mut chain, mut next) = (Vec::new(), all.get(id));
        // A style can be based on itself in a damaged file.
        while let Some(it) = next.filter(|_| chain.len() < 20) {
            chain.push(*it);
            next = it.value("basedOn").and_then(|id| all.get(id));
        }
        let mut style = Style::default();
        for it in chain.iter().rev() {
            let about = it.child("pPr");
            let name = it.value("name").unwrap_or_default().to_lowercase();
            let named = name
                .strip_prefix("heading ")
                .and_then(|it| it.parse::<usize>().ok());
            style = Style {
                look: style.look.with(Look::read(it.child("rPr"))),
                outline: outline(about)
                    .or(named.map(|level| level.saturating_sub(1)))
                    .or(style.outline),
                list: style.list.with(Place::read(about)),
                name,
            };
        }
        style
    };
    Ok(all.keys().map(|id| (id.to_string(), whole(id))).collect())
}

struct Level {
    /// Bullets, numbers, or nothing in front.
    is_ordered: Option<bool>,
    first: i64,
}

/// A level that is different from that of its kind.
struct Change {
    first: Option<i64>,
    level: Option<Level>,
}

/// What Word knows about its lists, and how far each has counted.
#[derive(Default)]
struct Numbers {
    /// Which kind a numbering is, and the levels that are different in it.
    all: HashMap<String, (String, HashMap<usize, Change>)>,
    kinds: HashMap<String, HashMap<usize, Level>>,
    counts: HashMap<String, [Option<i64>; LEVELS]>,
    started: HashSet<(String, usize)>,
}

impl Numbers {
    fn read(bytes: &[u8]) -> Result<Numbers, ImportError> {
        let root = Xml::root(bytes)?;
        let mut numbers = Numbers::default();
        let level = |it: &Element| {
            let is_ordered = match it.value("numFmt").unwrap_or("decimal") {
                "bullet" => Some(false),
                "none" => None,
                _ => Some(true),
            };
            let first = it.value("start").and_then(|it| it.parse().ok());
            Level {
                is_ordered,
                // Without a start Word counts from 0, but then it always writes one.
                first: first.unwrap_or(1),
            }
        };
        let at = |it: &Element| it.attr("ilvl").parse::<usize>().unwrap_or(0);
        // A list with a style of its own has its levels under another one.
        let mut styled = HashMap::new();
        for kind in root.elements().filter(|it| it.name == "abstractNum") {
            if let Some(style) = kind.value("styleLink") {
                styled.insert(style.to_string(), kind.attr("abstractNumId").to_string());
            }
        }
        let mut same = HashMap::new();
        for it in root.elements() {
            if it.name == "abstractNum" {
                let id = it.attr("abstractNumId").to_string();
                if let Some(real) = it.value("numStyleLink").and_then(|style| styled.get(style)) {
                    same.insert(id.clone(), real.clone());
                }
                let levels = it.elements().filter(|it| it.name == "lvl");
                let levels = levels.map(|it| (at(it), level(it))).collect();
                numbers.kinds.insert(id, levels);
            } else if it.name == "num" {
                let kind = it.value("abstractNumId").unwrap_or_default().to_string();
                let kind = same.get(&kind).cloned().unwrap_or(kind);
                let starts = it.elements().filter(|it| it.name == "lvlOverride");
                let starts = starts.map(|it| {
                    let own = it.child("lvl").map(level);
                    let first = it.value("startOverride").and_then(|it| it.parse().ok());
                    let change = Change {
                        first: first.or(own.as_ref().map(|it| it.first)),
                        level: own,
                    };
                    (at(it), change)
                });
                let starts = starts.collect();
                numbers.all.insert(it.attr("numId").into(), (kind, starts));
            }
        }
        Ok(numbers)
    }

    /// The kind of list and the number of its next item. `None` when it has nothing in front.
    fn next(&mut self, number: &str, level: usize) -> Option<(String, bool, i64)> {
        let (kind, changes) = self.all.get(number)?;
        let change = changes.get(&level);
        let own = change.and_then(|it| it.level.as_ref());
        let about = own.or(self.kinds.get(kind)?.get(&level))?;
        let is_ordered = about.is_ordered?;
        let counts = self.counts.entry(kind.clone()).or_default();
        let is_first = self.started.insert((number.into(), level));
        let start = change.filter(|_| is_first).and_then(|it| it.first);
        let count = start
            .or(counts[level].map(|it| it.saturating_add(1)))
            .unwrap_or(about.first);
        counts[level] = Some(count);
        counts[level + 1..].fill(None);
        Some((kind.clone(), is_ordered, count))
    }
}

/// A list whose last item is still open.
struct Open {
    level: usize,
    kind: String,
    is_ordered: bool,
    count: i64,
}

/// A field, such as a link or a page number. Word writes it as pieces of text.
struct Field {
    code: String,
    link: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Merge {
    None,
    First,
    More,
}

struct Cell {
    column: usize,
    columns: usize,
    merge: Merge,
    html: String,
}

struct Writer {
    styles: HashMap<String, Style>,
    numbers: Numbers,
    links: HashMap<String, Link>,
    folder: String,
    out: String,
    lists: Vec<Open>,
    fields: Vec<Field>,
    /// The key of each note in the order of the text, and then its text.
    notes: Vec<(String, String)>,
    title: Option<String>,
    /// About the cell that is being read.
    cell: Option<Element>,
    tables: usize,
    /// How much text there was in cells.
    in_cells: usize,
    has_contents: bool,
    lost: Lost,
}

impl Writer {
    /// Until the end of the element that was opened last.
    fn blocks(&mut self, xml: &mut Xml) -> Result<(), ImportError> {
        // Of the elements that only hold others.
        let mut depth = 0;
        loop {
            if self.out.len() > LARGEST_HTML {
                return Err(ImportError::LongText);
            }
            match xml.next()? {
                Part::Open(it) => match &*it.name {
                    "p" => {
                        let paragraph = xml.tree(it)?;
                        self.paragraph(&paragraph);
                    }
                    "tbl" => {
                        self.end_lists(0);
                        self.table(xml)?;
                    }
                    "sdt" | "sdtContent" | "ins" | "moveTo" | "customXml" | "smartTag"
                    | "AlternateContent" | "Choice" => depth += 1,
                    "tcPr" => self.cell = Some(xml.tree(it)?),
                    "sectPr" => {
                        let section = xml.tree(it)?;
                        self.section(&section);
                    }
                    "oMathPara" | "oMath" => {
                        let equation = xml.tree(it)?;
                        let note = self.equation(&equation);
                        self.end_lists(0);
                        self.out.push_str(&format!("<p>{note}</p>"));
                    }
                    "altChunk" => {
                        self.lost
                            .add("document in the document", "documents in the document");
                        xml.tree(it)?;
                    }
                    _ => drop(xml.tree(it)?),
                },
                Part::Close if depth > 0 => depth -= 1,
                Part::Close => break,
                Part::Text(_) => {}
                Part::End => return Err(ImportError::Broken),
            }
        }
        self.end_lists(0);
        Ok(())
    }

    /// Closes the lists until this many are left.
    fn end_lists(&mut self, left: usize) {
        while self.lists.len() > left {
            let is_ordered = self.lists.pop().is_some_and(|it| it.is_ordered);
            self.out.push_str(if is_ordered {
                "</li></ol>"
            } else {
                "</li></ul>"
            });
        }
    }

    fn section(&mut self, section: &Element) {
        let is_edge = |it: &Element| matches!(&*it.name, "headerReference" | "footerReference");
        if section.elements().any(is_edge) {
            self.lost.line("The top and bottom of each sheet of paper");
        }
    }

    fn paragraph(&mut self, paragraph: &Element) {
        let about = paragraph.child("pPr");
        let id = about.and_then(|it| it.value("pStyle")).unwrap_or_default();
        let style = self.styles.get(id).cloned().unwrap_or_default();
        if style.name.starts_with("toc ") {
            // Its links go to numbers of pages. The fields in it still have to be closed.
            self.inline(paragraph, &Look::default(), None);
            if !std::mem::replace(&mut self.has_contents, true) {
                self.lost.line("The table of contents");
            }
            return;
        }
        if let Some(section) = about.and_then(|it| it.child("sectPr")) {
            self.section(section);
        }
        // 9 is normal text.
        let level = outline(about).or(style.outline).filter(|level| *level < 9);
        let is_quote = matches!(&*style.name, "quote" | "intense quote");
        let is_title = style.name == "title";
        // The page has its own look for these.
        let look = if level.is_some() || is_quote || is_title {
            Look::default()
        } else {
            style.look
        };
        let html = self.inline(paragraph, &look, None);
        if about.and_then(|it| it.is_on("pageBreakBefore")) == Some(true) && !self.out.is_empty() {
            self.end_lists(0);
            self.out.push_str("<hr>");
        }
        let place = style.list.with(Place::read(about));
        let mut level = level;
        if is_title && self.title.is_none() && self.tables == 0 {
            let words = plain(&html);
            if words.chars().count() > super::LONGEST_TITLE {
                // It stays whole in the text, and the page has the start of it.
                level = Some(0);
            } else if !words.is_empty() {
                self.title = Some(words);
                if !html.contains("<img") {
                    return;
                }
            }
        }
        if let Some(level) = level {
            self.end_lists(0);
            let has_number = place.number.is_some_and(|number| {
                self.numbers
                    .next(&number, place.level.unwrap_or(level).min(LEVELS - 1))
                    .is_some()
            });
            if has_number {
                self.lost.line("The numbers in front of headings");
            }
            let level = (level + 1).min(6);
            self.out.push_str(&format!(
                "<h{level} style=\"white-space:pre-wrap\">{html}</h{level}>"
            ));
            return;
        }
        let html = format!("<p style=\"white-space:pre-wrap\">{html}</p>");
        let level = place.level.unwrap_or(0).min(LEVELS - 1);
        let item = place
            .number
            .and_then(|number| self.numbers.next(&number, level));
        if let Some((kind, is_ordered, count)) = item {
            self.item(level, kind, is_ordered, count, &html);
            return;
        }
        self.end_lists(0);
        if is_quote {
            const END: &str = "</blockquote>";
            if self.out.ends_with(END) {
                self.out.truncate(self.out.len() - END.len());
            } else {
                self.out.push_str("<blockquote>");
            }
            self.out.push_str(&html);
            self.out.push_str(END);
        } else {
            self.out.push_str(&html);
        }
    }

    fn item(&mut self, level: usize, kind: String, is_ordered: bool, count: i64, html: &str) {
        let left = self.lists.iter().take_while(|it| it.level <= level).count();
        self.end_lists(left);
        let goes_on = self.lists.last().is_some_and(|it| {
            let is_next = !is_ordered || it.count.checked_add(1) == Some(count);
            it.level == level && it.is_ordered == is_ordered && it.kind == kind && is_next
        });
        if goes_on {
            self.out.push_str("</li><li>");
            if let Some(last) = self.lists.last_mut() {
                last.count = count;
            }
        } else {
            if self.lists.last().is_some_and(|it| it.level == level) {
                self.end_lists(self.lists.len() - 1);
            }
            let first = count.max(0);
            self.out.push_str(&match is_ordered {
                true => format!("<ol start=\"{first}\"><li>"),
                false => "<ul><li>".into(),
            });
            self.lists.push(Open {
                level,
                kind,
                is_ordered,
                count,
            });
        }
        self.out.push_str(html);
    }

    /// The text in an element, with its marks.
    fn inline(&mut self, holder: &Element, look: &Look, link: Option<&str>) -> String {
        let mut out = String::new();
        for child in holder.elements() {
            match &*child.name {
                "r" => out.push_str(&self.run(child, look, link)),
                "hyperlink" => {
                    let to = self.links.get(child.attr("id"));
                    let to = to.map(|it| with_anchor(&it.address, child.attr("anchor")));
                    let to = self.checked(to);
                    out.push_str(&self.inline(child, look, to.as_deref().or(link)));
                }
                "fldSimple" => {
                    let to = self.checked(link_of(child.attr("instr")));
                    out.push_str(&self.inline(child, look, to.as_deref().or(link)));
                }
                "oMath" | "oMathPara" => out.push_str(&self.equation(child)),
                "AlternateContent" => {
                    let choice = child.child("Choice").or(child.child("Fallback"));
                    out.push_str(&choice.map_or(String::new(), |it| self.inline(it, look, link)));
                }
                // Text that was taken out is still in the file.
                "del" | "moveFrom" | "pPr" | "sdtPr" => {}
                _ => out.push_str(&self.inline(child, look, link)),
            }
        }
        out
    }

    fn run(&mut self, run: &Element, look: &Look, link: Option<&str>) -> String {
        let about = run.child("rPr");
        let style = about.and_then(|it| it.value("rStyle"));
        let style = style.and_then(|id| self.styles.get(id));
        let look = look
            .clone()
            .with(style.map(|it| it.look.clone()).unwrap_or_default());
        let look = look.with(Look::read(about));
        let field = self.fields.iter().rev().find_map(|it| it.link.clone());
        let link = field.as_deref().or(link);
        let mut out = String::new();
        self.pieces(run, &mut out);
        if look.hidden == Some(true) && !out.is_empty() {
            self.lost.line("Hidden text");
            return String::new();
        }
        if out.is_empty() {
            return out;
        }
        match link {
            // A link has its own look.
            Some(link) => {
                let look = Look {
                    colour: None,
                    underline: None,
                    ..look
                };
                format!("<a href=\"{}\">{}</a>", escape(link), look.wrap(&out))
            }
            None => look.wrap(&out),
        }
    }

    /// Counts a link that only works next to the file.
    fn checked(&mut self, to: Option<String>) -> Option<String> {
        // To a place in the document itself.
        let to = to.filter(|to| !to.starts_with('#'));
        if to
            .as_deref()
            .is_some_and(|to| editor::web_address(to).is_none())
        {
            self.lost.add(LOST_LINK, LOST_LINKS);
        }
        to
    }

    fn pieces(&mut self, run: &Element, out: &mut String) {
        for it in run.elements() {
            match &*it.name {
                "t" => out.push_str(&escape(&it.text())),
                "tab" | "ptab" => out.push('\t'),
                "br" if it.attr("type") == "page" => out.push_str("<hr>"),
                "br" if it.attr("type") == "column" => {}
                "br" | "cr" => out.push_str("<br>"),
                "noBreakHyphen" => out.push('\u{2011}'),
                "sym" => out.push_str(self.symbol(it)),
                "drawing" | "pict" | "object" => {
                    let drawing = self.drawing(it);
                    out.push_str(&drawing);
                }
                "AlternateContent" => {
                    if let Some(choice) = it.child("Choice").or(it.child("Fallback")) {
                        self.pieces(choice, out);
                    }
                }
                "ruby" => {
                    if let Some(base) = it.child("rubyBase") {
                        out.push_str(&self.inline(base, &Look::default(), None));
                    }
                }
                "footnoteReference" | "endnoteReference" => {
                    let kind = it.name.trim_end_matches("Reference");
                    let key = format!("{kind} {}", it.attr("id"));
                    let at = self.notes.iter().position(|(it, _)| *it == key);
                    let at = at.unwrap_or_else(|| {
                        self.notes.push((key, String::new()));
                        self.notes.len() - 1
                    });
                    out.push_str(&format!("<sup>[{}]</sup>", at + 1));
                }
                "commentReference" => self.lost.add("comment", "comments"),
                "instrText" => {
                    if let Some(field) = self.fields.last_mut() {
                        field.code.push_str(&it.text());
                    }
                }
                "fldChar" => match it.attr("fldCharType") {
                    "begin" => self.fields.push(Field {
                        code: String::new(),
                        link: None,
                    }),
                    "separate" => {
                        let link = self.fields.last().and_then(|it| link_of(&it.code));
                        let link = self.checked(link);
                        if let Some(field) = self.fields.last_mut() {
                            field.link = link;
                        }
                    }
                    "end" => drop(self.fields.pop()),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// A character of a font with only signs in it, as one that every font has.
    fn symbol(&mut self, symbol: &Element) -> &'static str {
        let code = u32::from_str_radix(symbol.attr("char"), 16).unwrap_or(0) & 0xff;
        let is_wingdings = symbol.attr("font").eq_ignore_ascii_case("Wingdings");
        match code {
            0xfc if is_wingdings => "✓",
            0xfb if is_wingdings => "✗",
            0xfe if is_wingdings => "☑",
            0xa8 | 0x6f if is_wingdings => "☐",
            0xe0 if is_wingdings => "→",
            0xdf if is_wingdings => "←",
            0x4a if is_wingdings => "🙂",
            0xb7 if !is_wingdings => "•",
            _ => {
                self.lost
                    .add("sign of a special font", "signs of a special font");
                "\u{fffd}"
            }
        }
    }

    /// The pictures in a drawing. A shape becomes a note with its words.
    fn drawing(&mut self, drawing: &Element) -> String {
        let mut out = String::new();
        let mut names = Vec::new();
        drawing.all("docPr", &mut names);
        let name = names.first().map_or("", |it| it.attr("descr"));
        let (mut pictures, mut old) = (Vec::new(), Vec::new());
        drawing.all("blip", &mut pictures);
        drawing.all("imagedata", &mut old);
        let ids = pictures.iter().map(|it| {
            let own = it.attr("embed");
            if own.is_empty() { it.attr("link") } else { own }
        });
        let ids: Vec<_> = ids.chain(old.iter().map(|it| it.attr("id"))).collect();
        for id in &ids {
            let link = self.links.get(*id);
            let address = link.map_or(String::new(), |link| match &link.part {
                // From the folder of the document, where the pictures are looked up.
                Some(part) => format!("{}{}", "../".repeat(depth(&self.folder)), encoded(part)),
                None => link.address.clone(),
            });
            let (address, name) = (escape(&address), escape(name));
            out.push_str(&format!("<img src=\"{address}\" alt=\"{name}\">"));
        }
        let words = drawing.words();
        if ids.is_empty() || !words.trim().is_empty() {
            let is_line = drawing.elements().any(|it| it.attr("hr") == "t");
            if is_line {
                return "<hr>".into();
            }
            let (kind, one, more) = if drawing.has("chart") {
                ("Chart", "chart", "charts")
            } else if drawing.has("relIds") {
                ("Diagram", "diagram", "diagrams")
            } else {
                ("Shape", "shape", "shapes")
            };
            self.lost.add(one, more);
            out.push_str(&note(kind, &words));
        }
        out
    }

    fn equation(&mut self, equation: &Element) -> String {
        self.lost.add("equation", "equations");
        // Without the lines and heights of an equation, 1/2 would become 12.
        let mut parts = Vec::new();
        equation.all("t", &mut parts);
        let parts: Vec<_> = parts.iter().map(|it| it.text()).collect();
        note("Equation", &parts.join(" "))
    }

    fn table(&mut self, xml: &mut Xml) -> Result<(), ImportError> {
        if self.tables >= DEEPEST_TABLE {
            return Err(ImportError::Broken);
        }
        if self.tables > 0 {
            self.lost.add(INNER_TABLE, INNER_TABLES);
        }
        self.tables += 1;
        let mut rows: Vec<(bool, Vec<Cell>)> = Vec::new();
        let mut depth = 0;
        loop {
            match xml.next()? {
                Part::Open(it) => match &*it.name {
                    "tr" => rows.extend(self.row(xml)?),
                    "sdt" | "sdtContent" | "customXml" | "ins" => depth += 1,
                    _ => drop(xml.tree(it)?),
                },
                Part::Close if depth > 0 => depth -= 1,
                Part::Close => break,
                Part::Text(_) => {}
                Part::End => return Err(ImportError::Broken),
            }
        }
        self.tables -= 1;
        self.write_table(rows);
        Ok(())
    }

    /// `None` for a row that was taken out.
    fn row(&mut self, xml: &mut Xml) -> Result<Option<(bool, Vec<Cell>)>, ImportError> {
        let (mut cells, mut column, mut depth) = (Vec::new(), 0, 0);
        let (mut is_header, mut is_gone, mut after) = (false, false, 0);
        let empty = |column: usize, columns: usize| Cell {
            column,
            columns,
            merge: Merge::None,
            html: String::new(),
        };
        loop {
            match xml.next()? {
                Part::Open(it) => match &*it.name {
                    "trPr" => {
                        let about = xml.tree(it)?;
                        is_header = about.is_on("tblHeader") == Some(true);
                        is_gone = about.child("del").is_some();
                        let count = |name: &str| {
                            let count = about.value(name).and_then(|it| it.parse().ok());
                            count.unwrap_or(0_usize).min(100)
                        };
                        // A row can start further to the right, and end earlier.
                        let before = count("gridBefore");
                        after = count("gridAfter");
                        if before > 0 {
                            cells.push(empty(0, before));
                            column = before;
                        }
                    }
                    "tc" => {
                        let outer = self.cell.take();
                        let text = std::mem::take(&mut self.out);
                        let lists = std::mem::take(&mut self.lists);
                        self.blocks(xml)?;
                        self.lists = lists;
                        let html = std::mem::replace(&mut self.out, text);
                        let about = std::mem::replace(&mut self.cell, outer).unwrap_or_default();
                        let columns = about.value("gridSpan").and_then(|it| it.parse().ok());
                        let columns = columns.unwrap_or(1_usize).clamp(1, 100);
                        let merge = match about.value("vMerge") {
                            None => Merge::None,
                            Some("restart") => Merge::First,
                            Some(_) => Merge::More,
                        };
                        column += columns;
                        // These aren't in `out` until the whole table is read.
                        self.in_cells += html.len() + 100;
                        if self.in_cells > 4 * LARGEST_HTML {
                            return Err(ImportError::LongText);
                        }
                        cells.push(Cell {
                            column: column - columns,
                            columns,
                            merge,
                            html,
                        });
                    }
                    "sdt" | "sdtContent" | "customXml" | "ins" => depth += 1,
                    _ => drop(xml.tree(it)?),
                },
                Part::Close if depth > 0 => depth -= 1,
                Part::Close => break,
                Part::Text(_) => {}
                Part::End => return Err(ImportError::Broken),
            }
        }
        if after > 0 {
            cells.push(empty(column, after));
        }
        Ok((!is_gone).then_some((is_header, cells)))
    }

    fn write_table(&mut self, mut rows: Vec<(bool, Vec<Cell>)>) {
        // Word has a cell in each row of a merged one. Only the first says what is in it.
        let mut going: HashSet<usize> = HashSet::new();
        for (_, cells) in &mut rows {
            let mut now = HashSet::new();
            for cell in cells {
                if cell.merge == Merge::More && !going.contains(&cell.column) {
                    cell.merge = Merge::First;
                }
                if cell.merge != Merge::None {
                    now.insert(cell.column);
                }
            }
            going = now;
        }
        // A row that is wholly part of the one above has no cells of its own.
        rows.retain(|(_, cells)| cells.iter().any(|cell| cell.merge != Merge::More));
        self.out.push_str("<table>");
        for (i, (is_header, cells)) in rows.iter().enumerate() {
            self.out.push_str("<tr>");
            for cell in cells.iter().filter(|cell| cell.merge != Merge::More) {
                let is_same = |(_, cells): &&(bool, Vec<Cell>)| {
                    let below = cells.iter().find(|it| it.column == cell.column);
                    below.is_some_and(|it| it.merge == Merge::More)
                };
                let more = match cell.merge {
                    Merge::First => rows[i + 1..].iter().take_while(is_same).count(),
                    _ => 0,
                };
                let tag = if *is_header { "th" } else { "td" };
                self.out.push_str(&format!(
                    "<{tag} colspan=\"{}\" rowspan=\"{}\">{}</{tag}>",
                    cell.columns,
                    more + 1,
                    cell.html
                ));
            }
            self.out.push_str("</tr>");
        }
        self.out.push_str("</table>");
    }

    /// The text of the notes that were found, from their own file.
    fn read_notes(&mut self, kind: &str, bytes: &[u8]) -> Result<(), ImportError> {
        let start = format!("{kind} ");
        if !self.notes.iter().any(|(key, _)| key.starts_with(&start)) {
            return Ok(());
        }
        let mut xml = Xml::new(bytes);
        // The element around all of them.
        xml.open()?;
        loop {
            match xml.next()? {
                Part::Open(it) if it.name == kind => {
                    let key = format!("{kind} {}", it.attr("id"));
                    self.blocks(&mut xml)?;
                    // Word puts a space between the number of a note and its text.
                    let html = std::mem::take(&mut self.out);
                    let html = html.replacen("pre-wrap\"> ", "pre-wrap\">", 1);
                    if let Some((_, note)) = self.notes.iter_mut().find(|(it, _)| *it == key) {
                        *note = html;
                    }
                }
                Part::Open(it) => drop(xml.tree(it)?),
                Part::Text(_) => {}
                Part::Close => return Ok(()),
                Part::End => return Err(ImportError::Broken),
            }
        }
    }
}

/// What can't be in a page, with its words.
fn note(kind: &str, words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return format!("[{kind}]");
    }
    format!("[{kind}: {}]", escape(&words))
}

/// The address in the code of a field, such as `HYPERLINK "https://example.com" \o "Tip"`.
fn link_of(code: &str) -> Option<String> {
    let after = code.trim().strip_prefix("HYPERLINK")?.trim_start();
    let (address, rest) = after.strip_prefix('"')?.split_once('"')?;
    let anchor = rest
        .split_once("\\l")
        .and_then(|(_, it)| it.trim_start().strip_prefix('"'));
    let anchor = anchor.and_then(|it| it.split('"').next());
    Some(with_anchor(address, anchor.unwrap_or_default()))
}

/// Word keeps what is behind the `#` of an address apart from it.
fn with_anchor(address: &str, anchor: &str) -> String {
    if anchor.is_empty() || address.contains('#') {
        return address.into();
    }
    format!("{address}#{anchor}")
}

/// Without marks.
fn plain(html: &str) -> String {
    let file = editor::from_html_file(html).unwrap_or_default();
    let words: Vec<_> = file.blocks.iter().map(crate::adf::plain).collect();
    let words = words.join(" ");
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn depth(folder: &str) -> usize {
    folder.split('/').filter(|it| !it.is_empty()).count()
}

/// So a name with a `%` or `#` in it stays the same as an address.
fn encoded(name: &str) -> String {
    let name = name.replace('%', "%25").replace('#', "%23");
    name.replace('?', "%3F")
}
