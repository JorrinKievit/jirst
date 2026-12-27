//! Pages as HTML. Every text goes through [`escape`], every address through [`Set::goes`] and every
//! colour through [`safe_colour`], because people write these pages and others open the file.

use std::{
    collections::{HashMap, HashSet},
    io,
    ops::Range,
};

use super::{
    DEEPEST_RESULT, ExportPage, Goes, Pack, Paper, Put, Report, SYNCED, Saved, Saver, Set, address,
    card_name, emoji, in_one_line, macro_name,
};
use crate::{
    adf::{self, Align, Block, Cell, Inline, Look, Macro, Marks, Media, PanelKind, Part, Task},
    editor::html::escape,
};

const STYLES: &str = include_str!("styles.css");
/// Nothing in the file may run or be fetched, also when something slips through.
const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self' file: data:";

/// What reads the HTML.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum For {
    /// A browser, with a file per page.
    Screen,
    /// A browser that prints all of it.
    Paper,
    /// Word knows no columns, and sizes only as attributes.
    Word,
}

/// A file per page, with their pictures in a folder. Several pages also get an `index.html`.
pub fn html(pack: &Pack, put: &mut Put) -> io::Result<Report> {
    let set = Set::new(pack, "html");
    let mut saver = Saver::new(Some(put));
    if pack.pages.len() > 1 && pack.options.contents {
        let mut out = head("Contents", For::Screen, pack);
        out += "<h1>Contents</h1>";
        contents(&set, |at| address(&set.places[at].file), &mut out);
        saver.write("index.html", &(out + "</body></html>"))?;
    }
    for (at, page) in pack.pages.iter().enumerate() {
        let mut out = head(&page.title, For::Screen, pack);
        write_page(&set, at, For::Screen, &mut saver, &mut out);
        saver.write(&set.places[at].file, &(out + "</body></html>"))?;
    }
    Ok(set.report.into_inner())
}

/// All pages in one text.
pub(super) fn one_file(set: &Set, reader: For, saver: &mut Saver) -> io::Result<String> {
    let pages = &set.pack.pages;
    let options = &set.pack.options;
    let title = pages.first().map_or("", |it| &it.title);
    let mut out = head(title, reader, set.pack);
    let has_contents = pages.len() > 1 && options.contents;
    if has_contents {
        out += "<h1>Contents</h1>";
        contents(set, |at| format!("#p{at}"), &mut out);
    }
    for at in 0..pages.len() {
        if options.page_break && (at > 0 || has_contents) {
            // Word looks at this only on a paragraph of its own.
            out += match reader {
                For::Word => "<br clear=\"all\" style=\"page-break-before:always\">",
                _ => "<div class=\"break\"></div>",
            };
        }
        write_page(set, at, reader, saver, &mut out);
        saver.check()?;
    }
    if reader == For::Word {
        out += "</div>";
    }
    Ok(out + "</body></html>")
}

fn head(title: &str, reader: For, pack: &Pack) -> String {
    let (width, height) = sheet(pack);
    let (office, sheet, body) = match reader {
        For::Screen => ("", String::new(), "<body class=\"screen\">"),
        For::Paper => (
            "",
            format!("@page {{ size: {width}mm {height}mm; margin: {MARGIN}mm; }}"),
            "<body>",
        ),
        For::Word => {
            let turned = if pack.options.landscape {
                " mso-page-orientation: landscape;"
            } else {
                ""
            };
            (
                "<!--[if gte mso 9]><xml><w:WordDocument><w:View>Print</w:View><w:Zoom>100</w:Zoom>\
                 </w:WordDocument></xml><![endif]-->",
                format!(
                    "@page Pages {{ size: {width}mm {height}mm; margin: {MARGIN}mm;{turned} }} \
                     div.pages {{ page: Pages; }}"
                ),
                "<body><div class=\"pages\">",
            )
        }
    };
    let spaces = match reader {
        For::Word => {
            " xmlns:o=\"urn:schemas-microsoft-com:office:office\" \
             xmlns:w=\"urn:schemas-microsoft-com:office:word\" xmlns=\"http://www.w3.org/TR/REC-html40\""
        }
        _ => "",
    };
    format!(
        "<!DOCTYPE html><html{spaces}><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <title>{}</title>{office}<style>{STYLES}{sheet}</style></head>{body}",
        escape(title)
    )
}

/// In millimetres.
const MARGIN: u32 = 20;

fn sheet(pack: &Pack) -> (u32, u32) {
    let (width, height) = match pack.options.paper {
        Paper::A4 => (210, 297),
        Paper::Letter => (216, 279),
    };
    match pack.options.landscape {
        true => (height, width),
        false => (width, height),
    }
}

fn contents(set: &Set, to: impl Fn(usize) -> String, out: &mut String) {
    let top = top(set);
    for (at, page) in set.pack.pages.iter().enumerate() {
        *out += &format!(
            "<p class=\"contents\" style=\"margin-left:{}px\"><a href=\"{}\">{}</a></p>",
            (page.level - top).min(20) * 24,
            escape(&to(at)),
            escape(&page.title)
        );
    }
}

/// The level that counts as the first, because someone can choose only pages from deep in a tree.
fn top(set: &Set) -> usize {
    set.pack.pages.iter().map(|it| it.level).min().unwrap_or(0)
}

fn write_page(set: &Set, at: usize, reader: For, saver: &mut Saver, out: &mut String) {
    let page = set.page(at);
    let one_file = reader != For::Screen && set.pack.pages.len() > 1;
    let level = page.level - top(set);
    let (title, deeper) = match one_file {
        true => ((level + 1).min(6), level + 1),
        false => (1, 0),
    };
    *out += &format!(
        "<h{title}><a id=\"p{at}\" name=\"p{at}\"></a>{}</h{title}>",
        escape(&page.title)
    );
    let mut writer = Writer {
        set,
        saver,
        at,
        page,
        reader,
        deeper,
        seen: HashMap::new(),
        placed: HashSet::new(),
        in_result: 0,
        in_link: false,
        room: (sheet(set.pack).0 - 2 * MARGIN) as f32 * 96. / 25.4,
        out,
    };
    writer.blocks(&adf::read(&page.doc));
    if set.pack.options.comments && !page.comments.is_empty() {
        writer.comments(page);
    }
}

struct Writer<'a, 's, 'p> {
    set: &'a Set<'a>,
    saver: &'a mut Saver<'s, 'p>,
    at: usize,
    page: &'a ExportPage,
    reader: For,
    /// How many levels a heading goes down.
    deeper: usize,
    /// How often a name of a heading was there, as [`adf::anchors`] counts.
    seen: HashMap<String, usize>,
    /// The numbers of the anchors that are written. A second one with that name has no address.
    placed: HashSet<usize>,
    /// Inside how many results of macros this is, or in a comment. No address goes there.
    in_result: usize,
    /// A link in a link breaks both.
    in_link: bool,
    /// The width of the paper here, in pixels.
    room: f32,
    out: &'a mut String,
}

impl Writer<'_, '_, '_> {
    fn blocks(&mut self, blocks: &[Block]) {
        blocks.iter().for_each(|it| self.block(it));
    }

    /// These blocks between an open and a close tag.
    fn within(&mut self, open: &str, blocks: &[Block], close: &str) {
        *self.out += open;
        self.blocks(blocks);
        *self.out += close;
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Paragraph { text, look } => {
                *self.out += &format!("<p{}>", style(look));
                match text.is_empty() {
                    true => *self.out += "<br>",
                    false => self.line(text),
                }
                *self.out += "</p>";
            }
            Block::Heading { level, text, look } => {
                let level = (usize::from(*level) + self.deeper).min(6);
                *self.out += &format!("<h{level}{}>", style(look));
                self.heading_place(text);
                self.line(text);
                *self.out += &format!("</h{level}>");
            }
            Block::List { first, items } => {
                let (open, close) = match first {
                    Some(1) => ("<ol>".into(), "</ol>"),
                    Some(first) => (format!("<ol start=\"{first}\">"), "</ol>"),
                    None => ("<ul>".into(), "</ul>"),
                };
                *self.out += &open;
                for item in items {
                    self.within("<li>", item, "</li>");
                }
                *self.out += close;
            }
            Block::Tasks(tasks) => {
                tasks.iter().for_each(|it| self.task(it));
            }
            Block::Decisions(all) => {
                for line in all {
                    *self.out += "<p>\u{2937} ";
                    self.line(line);
                    *self.out += "</p>";
                }
            }
            Block::Code { text, wrap, .. } => {
                // Paper doesn't scroll.
                let wrap = *wrap || self.reader != For::Screen;
                let class = if wrap { " class=\"wrap\"" } else { "" };
                *self.out += &format!("<pre{class}><code>{}</code></pre>", escape(text));
            }
            Block::Quote(blocks) => self.within("<blockquote>", blocks, "</blockquote>"),
            Block::Panel { kind, blocks } => {
                let (sign, colour) = panel(kind);
                let mut blocks = blocks.clone();
                if !sign.is_empty() {
                    let sign = Inline::Emoji(format!("{sign} "));
                    match blocks.first_mut() {
                        Some(Block::Paragraph { text, .. }) => text.insert(0, sign),
                        _ => blocks.insert(0, Block::paragraph(vec![sign])),
                    }
                }
                let open = format!("<div class=\"panel\" style=\"background-color:{colour}\">");
                self.within(&open, &blocks, "</div>");
            }
            Block::Expand { title, blocks, .. } => {
                // Open, because paper can't be clicked on.
                let title = match title.is_empty() {
                    true => String::new(),
                    false => format!("<p><strong>{}</strong></p>", escape(title)),
                };
                let open = format!("<div class=\"expand\">{title}");
                self.within(&open, blocks, "</div>");
            }
            Block::Table {
                rows,
                numbered,
                widths,
                look,
                ..
            } => self.table(rows, *numbered, widths, look),
            Block::Layout { columns, .. } => {
                let (open, close) = match self.reader {
                    For::Word => (
                        "<table class=\"columns-table\"><tr>",
                        "</tr></table><p style=\"margin:0;font-size:4pt\">&nbsp;</p>",
                    ),
                    _ => ("<div class=\"columns\">", "</div>"),
                };
                *self.out += open;
                let room = self.room;
                for column in columns {
                    let width = column.width.clamp(1., 100.);
                    self.room = room * width / 100.;
                    match self.reader {
                        For::Word => {
                            let open = format!("<td width=\"{width}%\" valign=\"top\">");
                            self.within(&open, &column.blocks, "</td>");
                        }
                        _ => {
                            let open = format!("<div style=\"flex:{width}\">");
                            self.within(&open, &column.blocks, "</div>");
                        }
                    }
                }
                self.room = room;
                *self.out += close;
            }
            Block::Media(all) => {
                for media in all {
                    let side = match media.look.align {
                        Align::Center => "text-align:center",
                        Align::End => "text-align:right",
                        Align::WrapStart => "float:left;margin-right:16px",
                        Align::WrapEnd => "float:right;margin-left:16px",
                        Align::Start => "text-align:left",
                    };
                    *self.out += &format!("<div class=\"picture\" style=\"{side}\">");
                    self.media(media);
                    *self.out += "</div>";
                }
            }
            Block::Card { url, source, .. } => match url {
                Some(url) => {
                    *self.out += "<p>";
                    self.card(url);
                    *self.out += "</p>";
                }
                None => self.missing(card_name(source.as_ref())),
            },
            Block::Macro(it) | Block::Chart(it) => self.macro_block(it),
            Block::Rule => *self.out += "<hr>",
            Block::Synced { blocks, .. } => match blocks {
                Some(blocks) => self.blocks(blocks),
                None => self.missing(SYNCED),
            },
            Block::Unknown { kind, raw } => match adf::plain(raw) {
                words if words.is_empty() => self.missing(kind),
                words => *self.out += &format!("<p>{}</p>", escape(&words)),
            },
        }
    }

    fn heading_place(&mut self, text: &[Inline]) {
        if self.in_result > 0 {
            return;
        }
        let Some(words) = adf::heading_words(text) else {
            return;
        };
        let name = words.replace(' ', "-");
        let count = self.seen.entry(name.clone()).or_default();
        let name = match *count {
            0 => name,
            count => format!("{name}.{count}"),
        };
        *count += 1;
        self.place(&name);
    }

    /// Where a link with this anchor goes.
    fn place(&mut self, name: &str) {
        // The page can have one with the same name of its own.
        if self.in_result > 0 {
            return;
        }
        if let Some(it) = self.set.places[self.at].anchors.get(name)
            && self.placed.insert(it.number)
        {
            let id = format!("p{}-{}", self.at, it.number);
            *self.out += &format!("<a id=\"{id}\" name=\"{id}\"></a>");
        }
    }

    /// Says in the file that something isn't there, and keeps it for the report.
    fn missing(&mut self, what: &str) {
        *self.out += "<p>";
        self.missing_in_line(what);
        *self.out += "</p>";
    }

    fn missing_in_line(&mut self, what: &str) {
        self.set.left_out(self.at, what);
        *self.out += &format!(
            "<span class=\"missing\">[{} isn't in this export]</span>",
            escape(what)
        );
    }

    fn task(&mut self, task: &Task) {
        let sign = if task.done { '☑' } else { '☐' };
        let left = u32::from(task.depth) * 24;
        // Not an item of a list, because Word puts a bullet in front of each.
        *self.out += &format!("<p class=\"task\" style=\"margin-left:{left}px\">{sign} ");
        self.line(&task.text);
        *self.out += "</p>";
    }

    fn macro_block(&mut self, it: &Macro) {
        if let Some(name) = it.anchor() {
            return self.place(name);
        }
        let result = self.set.result(it, self.at);
        if let Some(result) = result.filter(|_| self.in_result < DEEPEST_RESULT) {
            // The headings of the page stay places to go to when the macro is around them.
            let own = !it.bodies.is_empty() && self.in_result == 0;
            self.in_result += usize::from(!own);
            self.blocks(result);
            self.in_result -= usize::from(!own);
        } else if !it.bodies.is_empty() {
            it.bodies.iter().for_each(|body| self.blocks(body));
        } else if let Some(text) = &it.plain {
            *self.out += &format!("<pre class=\"wrap\">{}</pre>", escape(text));
        } else {
            self.missing(&macro_name(it));
        }
    }

    fn line(&mut self, line: &[Inline]) {
        line.iter().for_each(|it| self.inline(it));
    }

    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Text { text, marks } => self.text(text, marks),
            Inline::Break => *self.out += "<br>",
            Inline::Link { url } => self.card(url),
            Inline::Status { text, colour } => {
                let (front, back) = status(colour);
                *self.out += &format!(
                    "<span class=\"status\" style=\"color:{front};background-color:{back}\">{}</span>",
                    escape(text)
                );
            }
            Inline::Placeholder(text) => {
                *self.out += &format!("<span class=\"placeholder\">{}</span>", escape(text));
            }
            Inline::Mention { name, .. } if name.is_empty() => *self.out += "@Someone",
            Inline::Emoji(text) => *self.out += &escape(emoji(text)),
            Inline::Mention { .. } | Inline::Date(_) => {
                *self.out += &escape(&adf::words(std::slice::from_ref(inline)));
            }
            Inline::Media(media) => self.media(media),
            Inline::Macro(it) => self.macro_in_line(it),
            Inline::Unknown { kind, raw } => match adf::plain(raw) {
                words if words.is_empty() => self.missing_in_line(kind),
                words => *self.out += &escape(&words),
            },
        }
    }

    /// Only the lines of its result, because a line can't have blocks in it.
    fn macro_in_line(&mut self, it: &Macro) {
        if let Some(name) = it.anchor() {
            return self.place(name);
        }
        let result = self.set.result(it, self.at);
        if let Some(result) = result.filter(|_| self.in_result < DEEPEST_RESULT) {
            self.in_result += 1;
            self.line(&in_one_line(result));
            self.in_result -= 1;
        } else if !it.bodies.is_empty() {
            self.line(&in_one_line(&it.bodies.concat()));
        } else if let Some(text) = &it.plain {
            *self.out += &escape(text);
        } else {
            self.missing_in_line(&macro_name(it));
        }
    }

    fn text(&mut self, text: &str, marks: &Marks) {
        let link = marks.link.as_ref().and_then(|it| self.open_link(it));
        let mut close = Vec::new();
        for (on, name) in [
            (marks.bold, "strong"),
            (marks.italic, "em"),
            (marks.underline, "u"),
            (marks.strike, "s"),
            (marks.code, "code"),
            (marks.sub, "sub"),
            (marks.sup, "sup"),
        ] {
            if on {
                *self.out += &format!("<{name}>");
                close.push(name);
            }
        }
        for (name, colour) in [
            ("color", &marks.colour),
            ("background-color", &marks.background),
        ] {
            if let Some(colour) = colour.as_deref().and_then(safe_colour) {
                *self.out += &format!("<span style=\"{name}:{colour}\">");
                close.push("span");
            }
        }
        // More than one space counts in Confluence.
        let text = escape(text).replace('\t', "    ");
        *self.out += &text.replace("  ", "\u{a0} ").replace('\n', "<br>");
        for name in close.into_iter().rev() {
            *self.out += &format!("</{name}>");
        }
        self.close_link(link);
    }

    /// Says whether there is a link to close.
    fn open_link(&mut self, address: &str) -> Option<()> {
        if self.in_link {
            return None;
        }
        let to = self.href(&self.set.goes(address, self.at)?);
        *self.out += &format!("<a href=\"{}\">", escape(&to));
        self.in_link = true;
        Some(())
    }

    fn close_link(&mut self, open: Option<()>) {
        if open.is_some() {
            self.in_link = false;
            *self.out += "</a>";
        }
    }

    fn href(&self, goes: &Goes) -> String {
        let (page, anchor) = match goes {
            Goes::Out(address) => return address.clone(),
            Goes::Inside { page, anchor } => (*page, anchor.as_ref()),
        };
        let place = &self.set.places[page];
        // One that isn't there any more goes to the start of the page.
        let id = match anchor.and_then(|it| place.anchors.get(it)) {
            Some(it) => format!("p{page}-{}", it.number),
            None => format!("p{page}"),
        };
        match self.reader {
            For::Screen if page != self.at => format!("{}#{id}", address(&place.file)),
            _ => format!("#{id}"),
        }
    }

    fn card(&mut self, url: &str) {
        let goes = self.set.goes(url, self.at);
        let name = goes.map_or(url, |goes| self.set.name(url, &goes));
        let link = self.open_link(url);
        *self.out += &escape(name);
        self.close_link(link);
    }

    fn media(&mut self, media: &Media) {
        let Some(key) = media.media_id.as_deref().or(media.url.as_deref()) else {
            return self.missing_in_line("Picture");
        };
        let name = self.page.files.get(key).or(media.name.as_ref());
        let name = name.map_or("Picture", |it| it);
        let link = media.link.as_ref().and_then(|it| self.open_link(it));
        match (self.saver.save(key, name, self.at, self.set), &media.url) {
            (
                Some(Saved {
                    path,
                    picture: Some(size),
                }),
                _,
            ) => self.picture(&path, size, media),
            // The place of the others is a folder that is gone once the PDF is there.
            (Some(it), _) if self.reader == For::Screen => {
                let to = match self.in_link {
                    true => escape(name),
                    false => {
                        format!(
                            "<a href=\"{}\">{}</a>",
                            escape(&address(&it.path)),
                            escape(name)
                        )
                    }
                };
                *self.out += &to;
            }
            (Some(_), _) => {
                self.set.left_out(self.at, name);
                *self.out += &format!("\u{1f4ce} {}", escape(name));
            }
            (None, Some(url)) => {
                self.set.left_out(self.at, name);
                let link = self.open_link(url);
                *self.out += &escape(name);
                self.close_link(link);
            }
            (None, None) => self.missing_in_line(name),
        }
        self.close_link(link);
    }

    fn picture(&mut self, path: &str, (width, height): (f32, f32), media: &Media) {
        let alt = media.name.as_deref().unwrap_or_default();
        let wanted = media.look.size.or(media.width).filter(|it| *it >= 1.);
        // An svg doesn't have to say how large it is.
        let mut wide = wanted.unwrap_or(if width > 0. { width } else { 400. });
        let ratio = match (width > 0. && height > 0., media.width, media.height) {
            (true, ..) => Some(height / width),
            (_, Some(width), Some(height)) if width > 0. => Some(height / width),
            _ => None,
        };
        if self.reader != For::Screen {
            wide = wide.min(self.room);
        }
        let mut size = format!(" width=\"{}\"", wide.round());
        // Word goes by its own idea of the height otherwise.
        if let Some(ratio) = ratio {
            size += &format!(" height=\"{}\"", (wide * ratio).round().max(1.));
        }
        let border = media.border.as_ref().map(|it| {
            let colour = safe_colour(&it.colour).unwrap_or("#c1c7d0");
            format!(
                " style=\"border:{}px solid {colour}\"",
                it.size.clamp(1., 10.)
            )
        });
        *self.out += &format!(
            "<img src=\"{}\" alt=\"{}\"{size}{}>",
            escape(&address(path)),
            escape(alt),
            border.unwrap_or_default()
        );
    }

    fn table(&mut self, rows: &[Vec<Cell>], numbered: bool, widths: &[f32], look: &Look) {
        let room = self.room;
        let on_paper = self.reader != For::Screen;
        let numbers = if numbered { NUMBERS } else { 0. };
        let fit = Fit::of(rows, room - numbers);
        let mut class = "grid".to_string();
        let mut css = String::new();
        if on_paper {
            if let Some(size) = fit.letters {
                css += &format!("font-size:{size:.1}pt;");
            }
            // Word breaks a long word by itself, and knows no second class.
            if fit.tight && self.reader != For::Word {
                class += " tight";
            }
            if fit.too_wide {
                self.set.too_wide(self.at);
            }
        }
        let known: f32 = widths.iter().map(|it| it.max(0.)).sum();
        let has_all = known > 0. && widths.iter().all(|it| *it > 0.);
        let width = match look.size.filter(|_| !has_all) {
            Some(width) => width,
            None if has_all => known + numbers,
            // The browser works out those without a width.
            None => 0.,
        };
        let width = match on_paper {
            true => width.min(room),
            false => width,
        };
        if width >= 1. {
            css += &format!("width:{}px;", width.round());
        }
        if has_all {
            css += "table-layout:fixed;";
        }
        if look.align == Align::Center {
            css += "margin-left:auto;margin-right:auto;";
        }
        let (open, close) = match self.reader {
            For::Screen => ("<div class=\"wide\">", "</table></div>"),
            For::Paper => ("", "</table>"),
            // Word makes one of two tables with nothing between them.
            For::Word => ("", "</table><p style=\"margin:0;font-size:4pt\">&nbsp;</p>"),
        };
        *self.out += open;
        *self.out += &format!("<table class=\"{class}\" style=\"{css}\">");
        if has_all {
            *self.out += "<colgroup>";
            if numbered {
                *self.out += &format!("<col style=\"width:{NUMBERS}px\">");
            }
            for it in widths {
                let width = it / known * (width - numbers).max(1.);
                *self.out += &format!("<col style=\"width:{width:.1}px\">");
            }
            *self.out += "</colgroup>";
        }
        let is_head = |row: &&Vec<Cell>| !row.is_empty() && row.iter().all(|it| it.header);
        let head = rows.iter().take_while(is_head).count();
        // The head comes back on every sheet, which goes wrong with a cell that goes on below it.
        let reaches =
            |(at, row): (usize, &Vec<Cell>)| row.iter().any(|it| at + usize::from(it.rows) > head);
        let has_head = head > 0 && !rows[..head].iter().enumerate().any(reaches);
        let places = places(rows);
        let whole = if width >= 1. { width } else { room };
        let rooms = rooms(widths, &places, (whole - numbers).max(1.));
        let mut number = 0;
        for (at, row) in rows.iter().enumerate() {
            if at == 0 {
                *self.out += if has_head { "<thead>" } else { "<tbody>" };
            } else if has_head && at == head {
                *self.out += "</thead><tbody>";
            }
            *self.out += "<tr>";
            if numbered {
                match at < head {
                    true => *self.out += "<th></th>",
                    false => {
                        number += 1;
                        *self.out += &format!("<td class=\"number\">{number}</td>");
                    }
                }
            }
            for (cell, place) in row.iter().zip(&places[at]) {
                // Without the space around what is in it, and its border.
                let wide: f32 = rooms[place.clone()].iter().sum();
                self.room = (wide - AROUND).max(1.);
                self.cell(cell);
            }
            *self.out += "</tr>";
        }
        self.room = room;
        *self.out += match rows.len() {
            0 => "",
            all if has_head && all == head => "</thead>",
            _ => "</tbody>",
        };
        *self.out += close;
    }

    fn cell(&mut self, cell: &Cell) {
        let name = if cell.header { "th" } else { "td" };
        let mut open = format!("<{name}");
        if cell.columns > 1 {
            open += &format!(" colspan=\"{}\"", cell.columns);
        }
        if cell.rows > 1 {
            open += &format!(" rowspan=\"{}\"", cell.rows);
        }
        if let Some(colour) = cell.colour.as_deref().and_then(safe_colour) {
            open += &format!(" style=\"background-color:{colour}\"");
        }
        self.within(&(open + ">"), &cell.blocks, &format!("</{name}>"));
    }

    fn comments(&mut self, page: &ExportPage) {
        *self.out += "<hr><p><strong>Comments</strong></p>";
        self.in_result += 1;
        for it in &page.comments {
            let mut about = format!("{}, {}", it.by, it.at);
            if let Some(words) = &it.about {
                about += &format!(", about “{words}”");
            }
            if it.resolved {
                about += ", resolved";
            }
            let open = format!(
                "<div class=\"comment\" style=\"margin-left:{}px\"><p class=\"about\">{}</p>",
                it.level.min(10) * 24,
                escape(&about)
            );
            self.within(&open, &adf::read(&it.doc), "</div>");
        }
        self.in_result -= 1;
    }
}

/// The width of a column with the numbers of the rows, in pixels.
const NUMBERS: f32 = 42.;

/// The space around what is in a cell and its border, in pixels.
const AROUND: f32 = 13.;
/// A damaged table can say that it has millions of columns.
const MOST_COLUMNS: usize = 1000;

/// Which columns each cell takes, also below one that goes on from the row above.
fn places(rows: &[Vec<Cell>]) -> Vec<Vec<Range<usize>>> {
    // How many rows each column is still taken from above.
    let mut taken: Vec<u16> = Vec::new();
    let row = |row: &Vec<Cell>| {
        let mut at = 0;
        let mut out = Vec::new();
        let mut next = taken.clone();
        next.iter_mut().for_each(|it| *it = it.saturating_sub(1));
        for cell in row {
            while taken.get(at).is_some_and(|it| *it > 0) {
                at += 1;
            }
            let end = (at + usize::from(cell.columns)).min(MOST_COLUMNS.max(at));
            if next.len() < end {
                next.resize(end, 0);
            }
            next[at..end].fill(cell.rows - 1);
            out.push(at..end);
            at = end;
        }
        taken = next;
        out
    };
    rows.iter().map(row).collect()
}

/// How wide each column is on the paper. One without a width gets its part of what is left.
fn rooms(widths: &[f32], places: &[Vec<Range<usize>>], whole: f32) -> Vec<f32> {
    let ends = places.iter().flatten().map(|it| it.end);
    let columns = ends.max().unwrap_or(0).max(widths.len());
    let mut all = widths.to_vec();
    all.resize(columns, 0.);
    let known: f32 = all.iter().map(|it| it.max(0.)).sum();
    let without = all.iter().filter(|it| **it <= 0.).count();
    let even = whole / columns.max(1) as f32;
    let rest = match without {
        0 => 0.,
        count => ((whole - known) / count as f32).max(even / 2.),
    };
    let scale = whole / (known + rest * without as f32).max(1.);
    let wide = |it: &f32| if *it > 0. { it * scale } else { rest * scale };
    all.iter().map(wide).collect()
}

/// How a table fits on the paper.
struct Fit {
    /// In points, when they have to be smaller than usual.
    letters: Option<f32>,
    /// Some words don't fit in their column, so they break anywhere.
    tight: bool,
    too_wide: bool,
}

/// Of the letters in `styles.css`, in points.
const LETTERS: f32 = 11.;
/// Smaller than this nobody can read.
const SMALLEST: f32 = 6.;
/// A longer word breaks, instead of making all others smaller.
const LONGEST_WORD: usize = 24;

impl Fit {
    /// ponytail: guesses from the longest word of each column, because only the browser knows how
    /// wide the letters are. Measure with the font if tables come out too small.
    fn of(rows: &[Vec<Cell>], room: f32) -> Fit {
        let mut longest: Vec<usize> = Vec::new();
        let mut tight = false;
        for row in rows {
            let mut at = 0;
            for cell in row {
                let columns = usize::from(cell.columns).min(1000);
                let columns = columns.min(1000 - at.min(1000));
                if longest.len() < at + columns {
                    longest.resize(at + columns, 2);
                }
                let mut word = 0;
                adf::each_part(&cell.blocks, &mut |part| {
                    if let Part::Text(_, line) = part {
                        let words = adf::words(line);
                        let words = words.split_whitespace().map(|it| it.chars().count());
                        word = word.max(words.max().unwrap_or(0));
                    }
                });
                tight |= word > LONGEST_WORD;
                let each = word.min(LONGEST_WORD).div_ceil(columns.max(1));
                for longest in &mut longest[at..at + columns] {
                    *longest = each.max(*longest);
                }
                at += columns;
            }
        }
        let letters: usize = longest.iter().sum();
        // The space around the text of a cell and its border.
        let left = room - AROUND * longest.len() as f32;
        // A letter is about 0.6 of its height wide, and a point is 4/3 of a pixel.
        let size = left / (letters.max(1) as f32 * 0.6) * 0.75;
        let too_wide = size < SMALLEST;
        Fit {
            letters: (size < LETTERS).then(|| size.max(SMALLEST)),
            tight: tight || too_wide,
            too_wide,
        }
    }
}

fn style(look: &Look) -> String {
    let mut css = String::new();
    match look.align {
        Align::Center => css += "text-align:center;",
        Align::End => css += "text-align:right;",
        _ => {}
    }
    if look.indent > 0 {
        css += &format!("margin-left:{}px;", u32::from(look.indent) * 30);
    }
    let class = if look.small { " class=\"small\"" } else { "" };
    match css.is_empty() {
        true => class.into(),
        false => format!("{class} style=\"{css}\""),
    }
}

/// Only `#abc` and names such as `red`. Anything else could end the style, or fetch something.
fn safe_colour(colour: &str) -> Option<&str> {
    let is_name = |it: &str| it.bytes().all(|c| c.is_ascii_alphabetic());
    let is_safe = match colour.strip_prefix('#') {
        Some(hex) => (3..=8).contains(&hex.len()) && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        None => !colour.is_empty() && is_name(colour),
    };
    is_safe.then_some(colour)
}

/// A sign, because not everyone sees the colour, and the colour.
fn panel(kind: &PanelKind) -> (String, &str) {
    let (sign, colour) = match kind {
        PanelKind::Info => ("ℹ️", "#deebff"),
        PanelKind::Note => ("📝", "#eae6ff"),
        PanelKind::Tip => ("💡", "#e3fcef"),
        PanelKind::Success => ("✅", "#e3fcef"),
        PanelKind::Warning => ("⚠️", "#fffae6"),
        PanelKind::Error => ("⛔", "#ffebe6"),
        PanelKind::Custom { icon, colour } => {
            let colour = colour.as_deref().and_then(safe_colour);
            return (
                icon.clone().unwrap_or_default(),
                colour.unwrap_or("#f1f2f4"),
            );
        }
    };
    (sign.into(), colour)
}

/// The colours of the letters and of what is behind them.
fn status(colour: &str) -> (&'static str, &'static str) {
    match colour {
        "purple" => ("#403294", "#eae6ff"),
        "blue" => ("#0747a6", "#deebff"),
        "red" => ("#bf2600", "#ffebe6"),
        "yellow" => ("#7a4d00", "#fff0b3"),
        "green" => ("#006644", "#e3fcef"),
        _ => ("#42526e", "#dfe1e6"),
    }
}
