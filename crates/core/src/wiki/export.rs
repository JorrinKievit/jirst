//! Writes pages as files that other programs read: HTML, Word, Markdown and PDF. Word and the
//! browser that makes the PDF both read the HTML, so there is one writer for how a page looks.
//!
//! What a macro shows is worked out before, and handed over as blocks. What isn't there gets a note
//! in the file and a line in the [`Report`].

mod html;
mod markdown;
mod pdf;
#[cfg(test)]
mod tests;
mod word;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Seek, Write},
    path::Path,
    sync::Arc,
};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde_json::Value;
use url::Url;
use zip::{ZipWriter, write::SimpleFileOptions};

pub use self::{
    html::html,
    markdown::markdown,
    pdf::{PdfError, clean_up, find_browser, pdf},
    word::word,
};
use super::import::picture_kind;
use crate::{
    adf::{self, Block, Inline, Macro, Marks},
    files,
    permalink::{self, SiteLink},
    site::SiteUrl,
};

/// What goes in one export.
pub struct Pack<'a> {
    pub site: SiteUrl,
    /// In the order of the tree.
    pub pages: Vec<ExportPage>,
    pub options: Options,
    /// What to call the address of a link that shows as a card.
    pub links: HashMap<String, String>,
    /// The bytes of a file by its media id, and of a picture on another site by its address.
    /// `None` leaves it out. Asked when it is written, and a second time for Word, so that the
    /// pictures of all pages are never in memory together.
    pub bytes: &'a dyn Fn(&str) -> Option<Arc<Vec<u8>>>,
}

pub struct ExportPage {
    pub id: u64,
    /// The key of its space, for links that name a space and a title.
    pub space: String,
    pub title: String,
    /// How deep it is in the tree.
    pub level: usize,
    pub doc: Value,
    /// What each macro shows, also one inside the result of another. A picture in there, such as
    /// that of a chart, has a media id that `bytes` knows.
    pub macros: Vec<(Macro, Vec<Block>)>,
    /// The names of the files of the page by their media id.
    pub files: HashMap<String, String>,
    /// Only written with [`Options::comments`].
    pub comments: Vec<ExportComment>,
}

pub struct ExportComment {
    pub by: String,
    /// The day and time, as the screen shows them.
    pub at: String,
    /// The words that it is about, for an inline comment.
    pub about: Option<String>,
    pub resolved: bool,
    /// 0 for one that answers no other.
    pub level: usize,
    pub doc: Value,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// A list of the pages in front, when there are several.
    pub contents: bool,
    /// Each page starts on a new sheet, in Word and PDF.
    pub page_break: bool,
    pub paper: Paper,
    pub landscape: bool,
    pub comments: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paper {
    A4,
    Letter,
}

/// What the person should know about the file.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Report {
    /// The titles of pages with a table that is too wide for the paper, even with the smallest
    /// letters. In portrait, landscape can help.
    pub too_wide: Vec<String>,
    pub left_out: Vec<LeftOut>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct LeftOut {
    /// The title of the page.
    pub page: String,
    /// Such as "chart.png" or "Chart macro".
    pub what: String,
}

/// Takes each file of an export: its path, with `/` between folders, and what is in it. For a
/// folder see [`in_folder`]. An error stops the export, so that is also how to stop one.
pub type Put<'a> = dyn FnMut(&str, &[u8]) -> io::Result<()> + 'a;

/// Writes the files of an export in this folder. Never over a file that is there.
pub fn in_folder(folder: &Path) -> impl FnMut(&str, &[u8]) -> io::Result<()> + use<> {
    let folder = folder.to_path_buf();
    move |name, bytes| {
        let path = folder.join(name);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        File::create_new(&path)?.write_all(bytes)?;
        if name.starts_with(FILES) {
            // As when someone saves it from the page. Some disks can't keep the mark.
            let _ = files::mark_as_downloaded(&path);
        }
        Ok(())
    }
}

/// Has `write` put its files in one zip.
pub fn in_zip(
    out: impl Write + Seek,
    write: impl FnOnce(&mut Put) -> io::Result<Report>,
) -> io::Result<Report> {
    let mut zip = ZipWriter::new(out);
    let report = write(&mut |name, bytes| {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(bytes)
    })?;
    zip.finish()?;
    Ok(report)
}

/// Where pictures and files go, next to the pages.
const FILES: &str = "files/";
/// How often the result of a macro may have a macro in it, because one can show its own page.
const DEEPEST_RESULT: usize = 5;

/// The pack with what the links between its pages need.
struct Set<'a> {
    pack: &'a Pack<'a>,
    places: Vec<Place>,
    by_id: HashMap<u64, usize>,
    by_title: HashMap<(&'a str, &'a str), usize>,
    report: RefCell<Report>,
}

struct Place {
    /// The name of its file, when each page has its own.
    file: String,
    anchors: HashMap<String, Anchor>,
}

struct Anchor {
    number: usize,
    /// What most programs that show Markdown call a heading.
    slug: Option<String>,
}

/// Where a link goes in the export.
enum Goes {
    Inside { page: usize, anchor: Option<String> },
    Out(String),
}

impl<'a> Set<'a> {
    /// `ending` is that of a file per page.
    fn new(pack: &'a Pack<'a>, ending: &str) -> Set<'a> {
        let mut names = Names::default();
        // The list of contents has this one.
        names.take(&format!("index.{ending}"));
        let mut set = Set {
            pack,
            places: Vec::new(),
            by_id: HashMap::new(),
            by_title: HashMap::new(),
            report: RefCell::default(),
        };
        for (at, page) in pack.pages.iter().enumerate() {
            set.by_id.entry(page.id).or_insert(at);
            let title = (&*page.space, page.title.trim());
            set.by_title.entry(title).or_insert(at);
            // ponytail: doesn't count the headings in the results of macros. One of those with the
            // words of a heading below it takes its links. And it counts those in the cells of a
            // table, which are bold text in Markdown. Take the slugs from what is written if that
            // happens.
            let mut slugs: HashMap<String, usize> = HashMap::new();
            // The title is a heading there too.
            slugs.insert(slug(&page.title), 0);
            let anchors = adf::anchors(&adf::read(&page.doc)).into_iter().enumerate();
            let anchors = anchors.map(|(number, it)| {
                let slug = it.level.map(|_| {
                    let words = slug(&it.words);
                    let mut free = words.clone();
                    // As GitHub does it, so also not one that another heading has by itself.
                    while slugs.contains_key(&free) {
                        let count = slugs.entry(words.clone()).or_default();
                        *count += 1;
                        free = format!("{words}-{count}");
                    }
                    slugs.insert(free.clone(), 0);
                    free
                });
                (it.name, Anchor { number, slug })
            });
            let mut places = HashMap::new();
            for (name, anchor) in anchors {
                // A link goes to the first with its name.
                places.entry(name).or_insert(anchor);
            }
            let mut name = format!("{}.{ending}", page.title);
            // Nothing in the title can be in the name of a file.
            if !files::safe_name(&name).contains('.') {
                name = format!("Untitled.{ending}");
            }
            set.places.push(Place {
                file: names.take(&name),
                anchors: places,
            });
        }
        set
    }

    fn page(&self, at: usize) -> &'a ExportPage {
        &self.pack.pages[at]
    }

    /// `None` for an address that nobody should click on.
    fn goes(&self, address: &str, from: usize) -> Option<Goes> {
        if let Some(anchor) = address.strip_prefix('#') {
            let anchor = Some(anchor.to_string()).filter(|it| !it.is_empty());
            return Some(Goes::Inside { page: from, anchor });
        }
        let address = match address.starts_with('/') {
            true => {
                let site = Url::parse(&self.pack.site.to_string()).ok()?;
                site.join(address).ok()?.to_string()
            }
            false => address.to_string(),
        };
        if !adf::is_safe_link(&address) {
            return None;
        }
        let (page, anchor) = match permalink::read(&address, &self.pack.site) {
            SiteLink::Content {
                id,
                anchor,
                version: None,
                ..
            } => (self.by_id.get(&id).copied(), anchor),
            SiteLink::ByTitle {
                space,
                title,
                anchor,
                ..
            } => (self.by_title.get(&(&*space, &*title)).copied(), anchor),
            _ => (None, None),
        };
        Some(match page {
            Some(page) => Goes::Inside { page, anchor },
            None => Goes::Out(address),
        })
    }

    /// What a card with this address is called.
    fn name<'b>(&'b self, address: &'b str, goes: &Goes) -> &'b str {
        match (self.pack.links.get(address), goes) {
            (Some(name), _) => name,
            (None, Goes::Inside { page, .. }) => &self.pack.pages[*page].title,
            (None, Goes::Out(_)) => address,
        }
    }

    fn result(&self, it: &Macro, page: usize) -> Option<&'a [Block]> {
        let mut all = self.page(page).macros.iter();
        all.find(|(other, _)| other == it).map(|(_, all)| &**all)
    }

    fn left_out(&self, page: usize, what: &str) {
        self.report.borrow_mut().left_out.push(LeftOut {
            page: self.page(page).title.clone(),
            what: what.into(),
        });
    }

    fn too_wide(&self, page: usize) {
        let title = &self.page(page).title;
        let all = &mut self.report.borrow_mut().too_wide;
        if all.last() != Some(title) {
            all.push(title.clone());
        }
    }
}

/// Confluence can leave out the character, and then there is only `:smile:`.
fn emoji(text: &str) -> &str {
    let name = text.strip_prefix(':').and_then(|it| it.strip_suffix(':'));
    let found = name.and_then(emojis::get_by_shortcode);
    found.map_or(text, |it| it.as_str())
}

/// Blocks as one line, for the result of a macro in a line. What can't be in one keeps its words,
/// and what has no words is an [`Inline::Unknown`] with its name.
fn in_one_line(blocks: &[Block]) -> Vec<Inline> {
    let mut parts: Vec<Vec<Inline>> = Vec::new();
    add_lines(blocks, &mut parts);
    parts.retain(|it| !it.is_empty());
    let space = Inline::Text {
        text: " ".into(),
        marks: Marks::default(),
    };
    parts.join(&space)
}

fn add_lines(blocks: &[Block], out: &mut Vec<Vec<Inline>>) {
    let words = |text: &str, marks: Marks| Inline::Text {
        text: text.into(),
        marks,
    };
    let missing = |what: &str| Inline::Unknown {
        kind: what.into(),
        raw: Value::Null,
    };
    for block in blocks {
        match block {
            Block::Paragraph { text, .. } | Block::Heading { text, .. } => out.push(text.clone()),
            Block::List { items, .. } => items.iter().for_each(|it| add_lines(it, out)),
            Block::Tasks(all) => out.extend(all.iter().map(|it| {
                let sign = if it.done { "☑ " } else { "☐ " };
                let mut line = vec![words(sign, Marks::default())];
                line.extend(it.text.iter().cloned());
                line
            })),
            Block::Decisions(all) => out.extend(all.iter().cloned()),
            Block::Code { text, .. } => {
                let code = Marks {
                    code: true,
                    ..Marks::default()
                };
                out.push(vec![words(text, code)]);
            }
            Block::Quote(blocks) | Block::Panel { blocks, .. } => add_lines(blocks, out),
            Block::Expand { title, blocks, .. } => {
                if !title.is_empty() {
                    out.push(vec![words(title, Marks::default())]);
                }
                add_lines(blocks, out);
            }
            Block::Table { rows, .. } => {
                let cells = rows.iter().flatten();
                cells.for_each(|it| add_lines(&it.blocks, out));
            }
            Block::Layout { columns, .. } => {
                columns.iter().for_each(|it| add_lines(&it.blocks, out));
            }
            Block::Media(all) => out.extend(all.iter().map(|it| vec![Inline::Media(it.clone())])),
            Block::Card { url: Some(url), .. } => out.push(vec![Inline::Link { url: url.clone() }]),
            Block::Card { source, .. } => out.push(vec![missing(card_name(source.as_ref()))]),
            Block::Macro(it) | Block::Chart(it) => out.push(vec![Inline::Macro(it.clone())]),
            Block::Synced { blocks, .. } => match blocks {
                Some(blocks) => add_lines(blocks, out),
                None => out.push(vec![missing(SYNCED)]),
            },
            Block::Unknown { kind, raw } => out.push(vec![Inline::Unknown {
                kind: kind.clone(),
                raw: raw.clone(),
            }]),
            Block::Rule => {}
        }
    }
}

const SYNCED: &str = "Synced text";

/// A card without an address.
fn card_name(source: Option<&Value>) -> &'static str {
    match source {
        Some(_) => "List of work items",
        None => "Card",
    }
}

fn macro_name(it: &Macro) -> String {
    let name = it.title.as_deref().unwrap_or(&it.key);
    format!("{} macro", if name.is_empty() { "Unknown" } else { name })
}

/// Equal for names that some computer takes for the same file: `A` and `a`, or an accent that is a
/// character of its own.
fn same_on_disk(name: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&name.to_lowercase())
        .into_owned()
}

/// Names of files that differ.
#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn take(&mut self, name: &str) -> String {
        let name = files::safe_name(name);
        let (stem, ending) = match name.rsplit_once('.') {
            Some((stem, ending)) => (stem, format!(".{ending}")),
            None => (&*name, String::new()),
        };
        let mut free = name.clone();
        let mut number = 0;
        while !self.0.insert(same_on_disk(&free)) {
            number += 1;
            free = format!("{stem} ({number}){ending}");
        }
        free
    }
}

/// The pictures and files of an export. Each is written once.
struct Saver<'a, 'p> {
    /// `None` when they aren't files, as in Word.
    put: Option<&'a mut Put<'p>>,
    names: Names,
    all: HashMap<String, Option<Saved>>,
    /// Each time that something is in a text: the key, the page and the name.
    uses: Vec<(String, usize, String)>,
    /// The first error. Nothing is written after it.
    error: Option<io::Error>,
}

#[derive(Clone)]
struct Saved {
    /// Its path in the export.
    path: String,
    /// The size of a picture in pixels, 0 when it doesn't say it. `None` for another file.
    picture: Option<(f32, f32)>,
}

impl<'a, 'p> Saver<'a, 'p> {
    fn new(put: Option<&'a mut Put<'p>>) -> Saver<'a, 'p> {
        Saver {
            put,
            names: Names::default(),
            all: HashMap::new(),
            uses: Vec::new(),
            error: None,
        }
    }

    /// `None` when its bytes aren't there.
    fn save(&mut self, key: &str, name: &str, page: usize, set: &Set) -> Option<Saved> {
        self.uses.push((key.into(), page, name.into()));
        if let Some(saved) = self.all.get(key) {
            return saved.clone();
        }
        // Asking can take long, and nothing is written any more.
        if self.error.is_some() {
            return None;
        }
        let saved = (set.pack.bytes)(key).map(|bytes| {
            // Browsers show no others.
            let kind = picture_kind(&bytes).filter(|it| !["dds", "psd"].contains(it));
            let picture = kind.map(|_| {
                let size = imagesize::blob_size(&bytes);
                size.map_or((0., 0.), |it| (it.width as f32, it.height as f32))
            });
            let ending = name.rsplit_once('.').map(|it| it.1.to_lowercase());
            let name = match kind {
                Some("jpg") if ending.as_deref() == Some("jpeg") => name.into(),
                Some(kind) if ending.as_deref() != Some(kind) => format!("{name}.{kind}"),
                _ => name.to_string(),
            };
            let path = format!("{FILES}{}", self.names.take(&name));
            if self.error.is_none()
                && let Some(put) = &mut self.put
            {
                self.error = put(&path, &bytes).err();
            }
            Saved { path, picture }
        });
        self.all.insert(key.into(), saved.clone());
        saved
    }

    /// A page, after its pictures.
    fn write(&mut self, path: &str, text: &str) -> io::Result<()> {
        self.check()?;
        match &mut self.put {
            Some(put) => put(path, text.as_bytes()),
            None => Ok(()),
        }
    }

    fn check(&mut self) -> io::Result<()> {
        self.error.take().map_or(Ok(()), Err)
    }
}

/// The path of a file in the export as an address.
fn address(path: &str) -> String {
    let mut url = Url::parse("file:///").expect("this is an address");
    if let Ok(mut parts) = url.path_segments_mut() {
        parts.clear().extend(path.split('/'));
    }
    url.path().trim_start_matches('/').into()
}

fn slug(words: &str) -> String {
    let words = words.to_lowercase();
    let words = words.chars().map(|c| if c == ' ' { '-' } else { c });
    let is_part = |c: &char| c.is_alphanumeric() || "-_".contains(*c);
    words.filter(is_part).collect()
}
