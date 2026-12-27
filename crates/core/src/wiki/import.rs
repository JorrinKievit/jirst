//! Pages from files: Word, html and Markdown, alone, in a folder or in a zip.

mod docx;
mod folder;
mod html;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

use encoding_rs::{Encoding, WINDOWS_1252};
use serde_json::{Value, json};
use zip::{ZipArchive, result::ZipError};

use crate::adf;

/// Confluence takes this many files at once too.
pub const MOST_AT_ONCE: usize = 30;
/// Also from the help of Confluence.
const LARGEST_FILE: u64 = 100 << 20;
const MOST_IN_ZIP: usize = 10_000;
const LARGEST_UNPACKED: u64 = 1 << 30;
/// A page takes at most 8 MB of html or Markdown, which can be twice that in UTF-16.
const LARGEST_TEXT: u64 = 16 << 20;
/// Texts and pictures that are in memory at the same time.
const MOST_HELD: usize = 150 << 20;
const LOST_LINK: &str = "link to another file";
const LOST_LINKS: &str = "links to other files";
const LONGEST_TITLE: usize = 255;

/// A page that was in a file. Nothing has been sent yet.
// No `Debug` outside tests, so what is in it can't end up in a log.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Imported {
    pub title: String,
    /// The `id` of each picture is its name in `files`.
    pub doc: Value,
    pub files: Vec<(String, Arc<Vec<u8>>)>,
    pub children: Vec<Imported>,
    /// What the page doesn't have, such as "2 shapes".
    pub left_out: Vec<String>,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum ImportError {
    #[error("{}", unreadable(.0))]
    Unreadable(io::ErrorKind),
    #[error("This file is larger than 100 MB.")]
    LargeFile,
    #[error("This file is damaged, or it's another kind of file than its name says.")]
    Broken,
    #[error(
        "This is a Word file of before 2007, or it has a password. Save it in Word as .docx without a password."
    )]
    OldWord,
    #[error("This zip has a password. Unpack it first, and choose the folder.")]
    Password,
    #[error(
        "This zip was packed in a way that Jirst can't read. Unpack it, and choose the folder."
    )]
    Packing,
    #[error("There are more than 10,000 files in this.")]
    ManyInside,
    #[error("There is too much in this for one import. Import it in parts.")]
    Together,
    #[error("This is larger than 1 GB when it's unpacked.")]
    LargeUnpacked,
    #[error("There is too much text in this. Import it in parts.")]
    LongText,
    #[error(
        "Jirst can import Word (.docx), HTML and Markdown files, and a zip or folder of HTML and Markdown."
    )]
    UnknownKind,
    #[error("There are no HTML or Markdown files in this.")]
    NoPages,
    #[error("Choose at most 30 files at once.")]
    ManyFiles,
}

fn unreadable(kind: &io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::NotFound => "This file isn't there any more.",
        io::ErrorKind::PermissionDenied => {
            "This file can't be opened. You may not have access, or another program is using it."
        }
        _ => "This file can't be opened.",
    }
}

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        ImportError::Unreadable(error.kind())
    }
}

/// Reads several files. One that can't be read doesn't stop the others.
pub fn read_many(
    paths: &[PathBuf],
) -> Result<Vec<Result<Vec<Imported>, ImportError>>, ImportError> {
    if paths.len() > MOST_AT_ONCE {
        return Err(ImportError::ManyFiles);
    }
    // Together they stay below the same limits as one.
    let room = &mut Room::default();
    let read = |path: &PathBuf| {
        let is_first = room.unpacked == LARGEST_UNPACKED;
        read_in(path, room).map_err(|error| match error {
            // This file alone may be small.
            ImportError::LargeUnpacked if !is_first => ImportError::Together,
            error => error,
        })
    };
    Ok(paths.iter().map(read).collect())
}

/// The pages in a file or folder. This takes a while: not on the thread of the screen.
pub fn read(path: &Path) -> Result<Vec<Imported>, ImportError> {
    read_in(path, &mut Room::default())
}

fn read_in(path: &Path, room: &mut Room) -> Result<Vec<Imported>, ImportError> {
    let about = std::fs::metadata(path)?;
    if about.is_dir() {
        return folder::read(&mut Source::folder(path)?, room);
    }
    if about.len() > LARGEST_FILE {
        return Err(ImportError::LargeFile);
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let kind = extension(&name);
    match &*kind {
        "docx" => {
            let mut source = Source::zip(Box::new(File::open(path)?))?;
            Ok(vec![docx::read(&mut source, room, &name)?])
        }
        "doc" => Err(ImportError::OldWord),
        "zip" => {
            let mut source = Source::zip(Box::new(File::open(path)?))?;
            folder::read(&mut source, room)
        }
        _ if is_page(&name) => {
            let root = path.canonicalize()?;
            let mut source = Source::Folder {
                root: root.parent().unwrap_or(&root).into(),
                names: Vec::new(),
                closed: Vec::new(),
            };
            // The name behind a link can be another one.
            let real = root.file_name().unwrap_or_default().to_string_lossy();
            let bytes = source
                .read_text(&real, room, LARGEST_TEXT)?
                .ok_or(ImportError::Broken)?;
            let page = page(&name, &bytes, room)?;
            Ok(vec![page.finish(&mut source, room)?])
        }
        _ => Err(ImportError::UnknownKind),
    }
}

fn extension(name: &str) -> String {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    end.to_ascii_lowercase()
}

/// The last part of a path, without its extension.
fn stem(name: &str) -> &str {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn is_page(name: &str) -> bool {
    matches!(&*extension(name), "html" | "htm" | "md" | "markdown")
}

/// What may still be unpacked, and kept in memory.
struct Room {
    unpacked: u64,
    held: usize,
}

impl Default for Room {
    fn default() -> Self {
        Room {
            unpacked: LARGEST_UNPACKED,
            held: MOST_HELD,
        }
    }
}

impl Room {
    fn hold(&mut self, size: usize) -> bool {
        let left = self.held.checked_sub(size);
        self.held = left.unwrap_or(self.held);
        left.is_some()
    }

    fn hold_text(&mut self, size: usize) -> Result<(), ImportError> {
        self.hold(size).then_some(()).ok_or(ImportError::Together)
    }
}

trait Bytes: Read + Seek {}
impl<T: Read + Seek> Bytes for T {}

/// Where the files are. Names have `/` between their parts, and never lead outside.
enum Source {
    Zip {
        archive: Box<ZipArchive<Box<dyn Bytes>>>,
        /// With their place in the zip.
        names: HashMap<String, usize>,
        /// How many have a name that leads outside, or are a link to another file.
        refused: usize,
    },
    Folder {
        root: PathBuf,
        names: Vec<String>,
        /// Folders in it that can't be opened, or are too deep.
        closed: Vec<String>,
    },
}

impl Source {
    fn zip(mut file: Box<dyn Bytes>) -> Result<Source, ImportError> {
        let mut start = [0; 4];
        let has_start = file.read_exact(&mut start).is_ok();
        // How Word kept its files before 2007, and still keeps one with a password.
        if has_start && start == [0xd0, 0xcf, 0x11, 0xe0] {
            return Err(ImportError::OldWord);
        }
        // Before the list is read, because that takes memory for each.
        if count_in_zip(&mut file)? > MOST_IN_ZIP {
            return Err(ImportError::ManyInside);
        }
        file.rewind()?;
        let mut archive = Box::new(ZipArchive::new(file).map_err(zip_error)?);
        if archive.len() > MOST_IN_ZIP {
            return Err(ImportError::ManyInside);
        }
        let (mut names, mut refused, mut size) = (HashMap::new(), 0, 0_u64);
        for i in 0..archive.len() {
            // Raw, because this also works for a file with a password.
            let file = archive.by_index_raw(i).map_err(zip_error)?;
            size = size.saturating_add(file.size());
            if file.is_dir() {
                continue;
            }
            let name = file.name().ok().and_then(|name| inside("", &name));
            match name.filter(|_| !file.is_symlink()) {
                Some(name) => drop(names.insert(name, i)),
                None => refused += 1,
            }
        }
        // Only what the zip says itself. What is really unpacked is counted by `read`.
        if size > LARGEST_UNPACKED {
            return Err(ImportError::LargeUnpacked);
        }
        Ok(Source::Zip {
            archive,
            names,
            refused,
        })
    }

    fn folder(root: &Path) -> Result<Source, ImportError> {
        let root = root.canonicalize()?;
        let (mut names, mut open) = (Vec::new(), vec![(root.clone(), String::new(), 0)]);
        let mut seen = 0;
        let mut closed = Vec::new();
        while let Some((folder, start, depth)) = open.pop() {
            let entries = match std::fs::read_dir(folder) {
                Err(_) if depth > 0 => {
                    closed.push(start);
                    continue;
                }
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                seen += 1;
                if seen > MOST_IN_ZIP {
                    return Err(ImportError::ManyInside);
                }
                let kind = entry.file_type()?;
                let name = entry.file_name().to_string_lossy().into_owned();
                // Such as `.git`.
                if name.starts_with('.') {
                    continue;
                }
                let name = format!("{start}{name}");
                if kind.is_file() {
                    names.push(name);
                } else if kind.is_dir() && depth < folder::DEEPEST {
                    open.push((entry.path(), format!("{name}/"), depth + 1));
                } else if kind.is_dir() {
                    closed.push(format!("{name}/"));
                }
            }
        }
        Ok(Source::Folder {
            root,
            names,
            closed,
        })
    }

    fn names(&self) -> Vec<String> {
        match self {
            Source::Zip { names, .. } => names.keys().cloned().collect(),
            Source::Folder { names, .. } => names.clone(),
        }
    }

    /// A text is too long for a page before it is too large for a file.
    fn read_text(
        &mut self,
        name: &str,
        room: &mut Room,
        most: u64,
    ) -> Result<Option<Vec<u8>>, ImportError> {
        self.read(name, room, most).map_err(|error| match error {
            ImportError::LargeFile => ImportError::LongText,
            error => error,
        })
    }

    /// `None` when it isn't there, and `LargeFile` when it's larger than `most`.
    fn read(
        &mut self,
        name: &str,
        room: &mut Room,
        most: u64,
    ) -> Result<Option<Vec<u8>>, ImportError> {
        let limit = most.min(room.unpacked);
        let mut bytes = Vec::new();
        match self {
            Source::Zip { archive, names, .. } => {
                let Some(i) = names.get(name) else {
                    return Ok(None);
                };
                let file = archive.by_index(*i).map_err(zip_error)?;
                // The size is a promise. It saves copying when it's true.
                bytes.reserve(file.size().min(limit) as usize + 1);
                let read = file.take(limit + 1).read_to_end(&mut bytes);
                read.map_err(|_| ImportError::Broken)?;
            }
            Source::Folder { root, .. } => {
                // A link in the folder could go anywhere on the computer.
                let path = match root.join(name).canonicalize() {
                    Ok(path) if path.starts_with(&*root) && path.is_file() => path,
                    Ok(_) => return Ok(None),
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        return Err(error.into());
                    }
                    Err(_) => return Ok(None),
                };
                File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
            }
        }
        if bytes.len() as u64 > limit {
            return Err(if limit < most {
                ImportError::LargeUnpacked
            } else {
                ImportError::LargeFile
            });
        }
        room.unpacked -= bytes.len() as u64;
        Ok(Some(bytes))
    }
}

fn zip_error(error: ZipError) -> ImportError {
    match error {
        ZipError::Io(error) if error.kind() != io::ErrorKind::UnexpectedEof => error.into(),
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) | ZipError::InvalidPassword => {
            ImportError::Password
        }
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
            ImportError::Packing
        }
        _ => ImportError::Broken,
    }
}

/// How many files the end of a zip says there are. More than 65,534 counts as that many.
fn count_in_zip(file: &mut dyn Bytes) -> Result<usize, ImportError> {
    // The end is 22 bytes, with a note of at most 64 KB behind it.
    let size = file.seek(SeekFrom::End(0))?;
    let from = size.saturating_sub(22 + 0xffff);
    file.seek(SeekFrom::Start(from))?;
    let mut end = Vec::new();
    file.take(22 + 0xffff).read_to_end(&mut end)?;
    let at = end.windows(4).rposition(|it| it == b"PK\x05\x06");
    let count = at.and_then(|at| end.get(at + 10..at + 12));
    let count = count.ok_or(ImportError::Broken)?;
    Ok(u16::from_le_bytes([count[0], count[1]]).into())
}

/// A path from a folder, as a name in the source. `None` when it leads outside.
fn inside(folder: &str, path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    // `C:/x`. Elsewhere in a name Mac and Linux allow a `:`.
    let has_drive =
        path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    if path.starts_with('/') || path.contains('\0') || has_drive {
        return None;
    }
    let mut parts: Vec<&str> = folder.split('/').filter(|it| !it.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// An address in a html or Markdown file, as a name in the source.
fn target(folder: &str, address: &str) -> Option<String> {
    let path = address.split(['#', '?']).next().unwrap_or_default();
    inside(folder, &decoded(path))
}

/// Without `%20` and the like.
fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = after.get(..2).filter(|_| *first == b'%');
        let hex = hex.and_then(|it| std::str::from_utf8(it).ok());
        let byte = hex.and_then(|it| u8::from_str_radix(it, 16).ok());
        out.push(byte.unwrap_or(*first));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Text from a file, also from a program that doesn't write UTF-8.
fn text(bytes: &[u8]) -> String {
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let named = start.split_once("charset=").map(|(_, after)| {
        let name = after.trim_start_matches(['"', '\'']);
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'));
        &name[..end.unwrap_or(name.len())]
    });
    let named = named.and_then(|name| Encoding::for_label(name.as_bytes()));
    let (text, _) = named
        .unwrap_or(WINDOWS_1252)
        .decode_without_bom_handling(bytes);
    text.into_owned()
}

/// What isn't in the page. Things of a kind are counted.
#[derive(Default)]
struct Lost {
    counts: BTreeMap<(&'static str, &'static str), usize>,
    lines: Vec<String>,
}

impl Lost {
    fn add(&mut self, one: &'static str, more: &'static str) {
        *self.counts.entry((one, more)).or_default() += 1;
    }

    fn line(&mut self, line: &str) {
        if !self.lines.iter().any(|it| it == line) {
            self.lines.push(line.into());
        }
    }

    fn lines(self) -> Vec<String> {
        let counts = self
            .counts
            .into_iter()
            .map(|((one, more), count)| format!("{count} {}", if count == 1 { one } else { more }));
        counts.chain(self.lines).collect()
    }
}

/// A page whose pictures aren't looked up yet.
struct Page {
    /// The file it's from.
    name: String,
    title: String,
    blocks: Vec<Value>,
    lost: Lost,
    /// Addresses of links to other files.
    links: Vec<String>,
    /// In an export of Confluence: the file of the page above it.
    above: Option<String>,
    /// And that of the list of all its pages.
    index: Option<String>,
}

/// The page in a html or Markdown file.
fn page(name: &str, bytes: &[u8], room: &mut Room) -> Result<Page, ImportError> {
    let text = text(bytes);
    let mut page = if extension(name).starts_with("htm") {
        html::page(name, &text)?
    } else {
        markdown(name, &text)?
    };
    let size = page.blocks.iter().map(|it| adf::plain(it).len()).sum();
    room.hold_text(size)?;
    let links = page.links.len();
    for _ in 0..links {
        page.lost.add(LOST_LINK, LOST_LINKS);
    }
    Ok(page)
}

fn markdown(name: &str, text: &str) -> Result<Page, ImportError> {
    // The parser takes much more memory than the text.
    const LONGEST: usize = 8 << 20;
    if text.len() > LONGEST {
        return Err(ImportError::LongText);
    }
    let mut lost = Lost::default();
    let parsed = adf::from_file(text).unwrap_or_else(|| {
        lost.line("The formatting. The page has the file as plain text");
        adf::Parsed {
            blocks: adf::only_text(text),
            ..adf::Parsed::default()
        }
    });
    html::add_tags(&parsed.lost, &mut lost);
    let mut blocks = crate::editor::fit_page(parsed.blocks);
    let mut links = parsed.links;
    take_links(&mut blocks, &mut links);
    let title = title(&mut blocks, file_title(name));
    Ok(Page {
        name: name.into(),
        title,
        blocks,
        lost,
        links,
        above: None,
        index: None,
    })
}

/// The title of a page that has none itself.
fn file_title(name: &str) -> &str {
    let own = folder::without_id(stem(name));
    match name.rsplit_once('/') {
        // The page of its folder.
        Some((folder, _)) if folder::is_index(name) => {
            folder::without_id(folder.rsplit('/').next().unwrap_or(folder))
        }
        _ => own,
    }
}

/// Takes away the links that only work next to the file. Their words stay.
fn take_links(nodes: &mut [Value], links: &mut Vec<String>) {
    for node in nodes {
        if let Some(marks) = node["marks"].as_array_mut() {
            marks.retain(|mark| {
                let to = mark["attrs"]["href"].as_str().unwrap_or_default();
                let stays = adf::kind(mark) != "link" || adf::is_safe_link(to);
                if !stays && !to.is_empty() && !to.starts_with('#') {
                    links.push(to.into());
                }
                stays
            });
            if marks.is_empty()
                && let Some(node) = node.as_object_mut()
            {
                node.remove("marks");
            }
        }
        if let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) {
            take_links(content, links);
        }
    }
}

/// The heading that the text starts with, which then leaves the text. Otherwise the first large
/// heading, or else the name of the file.
fn title(blocks: &mut Vec<Value>, name: &str) -> String {
    let words = |block: &Value| {
        let words = adf::plain(block);
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let is_heading = |block: &Value| adf::kind(block) == "heading" && !words(block).is_empty();
    // What some programs put before the text about it.
    let has_front =
        |block: &Value| adf::kind(block) == "codeBlock" && block["attrs"]["language"] == "yaml";
    let first = usize::from(blocks.first().is_some_and(has_front));
    if blocks.get(first).is_some_and(is_heading) {
        let title = words(&blocks[first]);
        if title.chars().count() <= LONGEST_TITLE {
            blocks.remove(first);
        }
        return short(&title);
    }
    let large = |block: &&Value| is_heading(block) && block["attrs"]["level"] == 1;
    let large = blocks.iter().find(large).map(words);
    short(&large.unwrap_or_else(|| name.trim().into()))
}

fn short(title: &str) -> String {
    match title.char_indices().nth(LONGEST_TITLE) {
        Some((end, _)) => title[..end].into(),
        None => title.into(),
    }
}

/// A picture, or why there is none.
type Picture = Result<Arc<Vec<u8>>, &'static str>;
/// The pictures that were read, so one on many pages is read once.
type Known = HashMap<String, Picture>;

impl Page {
    /// With its pictures.
    fn finish(self, source: &mut Source, room: &mut Room) -> Result<Imported, ImportError> {
        self.finish_with(source, room, &mut Known::new())
    }

    fn finish_with(
        mut self,
        source: &mut Source,
        room: &mut Room,
        known: &mut Known,
    ) -> Result<Imported, ImportError> {
        let folder = self.name.rsplit_once('/').map_or("", |(folder, _)| folder);
        let mut pictures = Pictures {
            source,
            room,
            known,
            folder,
            files: Vec::new(),
            names: HashSet::new(),
            ids: HashMap::new(),
            lost: &mut self.lost,
        };
        pictures.place(&mut self.blocks)?;
        let files = pictures.files;
        Ok(Imported {
            title: self.title,
            doc: json!({"type": "doc", "version": 1, "content": self.blocks}),
            files,
            children: Vec::new(),
            left_out: self.lost.lines(),
        })
    }
}

struct Pictures<'a> {
    source: &'a mut Source,
    room: &'a mut Room,
    known: &'a mut Known,
    folder: &'a str,
    files: Vec<(String, Arc<Vec<u8>>)>,
    /// The names in `files`, in small letters.
    names: HashSet<String>,
    /// Which of `files` an address became.
    ids: HashMap<String, String>,
    lost: &'a mut Lost,
}

impl Pictures<'_> {
    /// Gives each picture in a text its file. Its name takes the place of one that isn't there.
    fn place(&mut self, nodes: &mut [Value]) -> Result<(), ImportError> {
        for node in nodes {
            if adf::kind(node) != "mediaSingle" {
                if let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) {
                    self.place(content)?;
                }
                continue;
            }
            let attrs = &mut node["content"][0]["attrs"];
            let address = attrs["url"].as_str().unwrap_or_default().to_string();
            let alt = attrs["alt"].as_str().unwrap_or_default().to_string();
            // One on the web stays there.
            if adf::is_safe_link(&address) {
                continue;
            }
            match self.file(&address)? {
                Ok(id) => {
                    let bytes = self.files.iter().find(|(name, _)| *name == id);
                    let size = bytes.and_then(|(_, bytes)| imagesize::blob_size(bytes).ok());
                    let name = if alt.is_empty() { &id } else { &alt };
                    *attrs = json!({"type": "file", "id": id, "collection": "", "alt": name});
                    if let Some(size) = size.filter(|it| it.width > 0 && it.height > 0) {
                        attrs["width"] = size.width.into();
                        attrs["height"] = size.height.into();
                    }
                }
                Err(why) => {
                    let file = match address.starts_with("data:") {
                        true => "",
                        false => address.rsplit(['/', '\\']).next().unwrap_or_default(),
                    };
                    let file = decoded(file);
                    let name = [&alt, &file].into_iter().find(|it| !it.is_empty());
                    let name = name.map_or("without a name", |it| it);
                    self.lost.line(&format!("Picture {name}: {why}"));
                    let words = json!({"type": "text", "text": format!("[Picture: {name}]")});
                    *node = json!({"type": "paragraph", "content": [words]});
                }
            }
        }
        Ok(())
    }

    /// The name in `files` of a picture, or why there is none.
    fn file(&mut self, address: &str) -> Result<Result<String, &'static str>, ImportError> {
        if let Some(id) = self.ids.get(address) {
            return Ok(Ok(id.clone()));
        }
        let data = address.strip_prefix("data:");
        let (name, picture) = match data {
            Some(data) => (String::new(), from_data(data).ok_or("it can't be read")),
            None => match self.find(address)? {
                Some(found) => found,
                None => return Ok(Err("it isn't next to the file")),
            },
        };
        let bytes = match picture {
            Ok(bytes) => bytes,
            Err(why) => return Ok(Err(why)),
        };
        let Some(end) = picture_kind(&bytes) else {
            return Ok(Err(UNKNOWN));
        };
        if data.is_some() && !self.room.hold(bytes.len()) {
            return Ok(Err(TOO_MANY));
        }
        let start = if name.is_empty() {
            "picture"
        } else {
            stem(&name)
        };
        let own = extension(&name);
        // A server can have pictures as `image.php`.
        let known = [
            "bmp", "cur", "dds", "gif", "ico", "jpg", "jpeg", "png", "psd", "svg", "webp",
        ];
        let own = if known.contains(&&*own) { &own } else { end };
        // Two folders can have a picture with the same name.
        let ids = (1..).map(|i| match i {
            1 => format!("{start}.{own}"),
            i => format!("{start} ({i}).{own}"),
        });
        let mut ids = ids.filter(|id| !self.names.contains(&id.to_lowercase()));
        let id = ids.next().unwrap_or_default();
        self.names.insert(id.to_lowercase());
        self.files.push((id.clone(), bytes));
        // The data itself is too large for a key.
        if data.is_none() {
            self.ids.insert(address.into(), id.clone());
        }
        Ok(Ok(id))
    }

    /// Where a picture is in the source.
    fn find(&mut self, address: &str) -> Result<Option<(String, Picture)>, ImportError> {
        // A name can have a `%` or a `#` in it too.
        let names = [target(self.folder, address), inside(self.folder, address)];
        for name in names.into_iter().flatten() {
            if let Some(picture) = self.known.get(&name) {
                return Ok(Some((name, picture.clone())));
            }
            // One that can't stay isn't unpacked either.
            let most = LARGEST_FILE.min(self.room.held as u64);
            let picture = match self.source.read(&name, self.room, most) {
                Ok(None) => continue,
                Ok(Some(bytes)) if picture_kind(&bytes).is_none() => Err(UNKNOWN),
                Ok(Some(bytes)) if !self.room.hold(bytes.len()) => Err(TOO_MANY),
                Ok(Some(bytes)) => Ok(Arc::new(bytes)),
                Err(ImportError::LargeFile) if most < LARGEST_FILE => Err(TOO_MANY),
                Err(ImportError::LargeFile) => Err("it's larger than 100 MB"),
                // One bad picture doesn't stop the page.
                Err(ImportError::Broken | ImportError::Unreadable(_)) => Err("it can't be read"),
                Err(error) => return Err(error),
            };
            self.known.insert(name.clone(), picture.clone());
            return Ok(Some((name, picture)));
        }
        Ok(None)
    }
}

const UNKNOWN: &str = "Confluence can't show this kind";
const TOO_MANY: &str = "there are too many pictures for one import";

/// A picture that is in the text itself, as `image/png;base64,…`.
fn from_data(data: &str) -> Option<Arc<Vec<u8>>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (about, data) = data.split_once(',')?;
    let data = decoded(data);
    if !about.ends_with(";base64") {
        return Some(Arc::new(data.into_bytes()));
    }
    let data: String = data.split_whitespace().collect();
    Some(Arc::new(STANDARD.decode(data).ok()?))
}

/// The usual extension of a picture that Confluence can show, from what is in it.
pub(super) fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    use imagesize::ImageType;
    Some(match imagesize::image_type(bytes) {
        Ok(ImageType::Bmp) => "bmp",
        Ok(ImageType::Dds(_)) => "dds",
        Ok(ImageType::Gif) => "gif",
        // Also a cursor.
        Ok(ImageType::Ico) => "ico",
        Ok(ImageType::Jpeg) => "jpg",
        Ok(ImageType::Png) => "png",
        Ok(ImageType::Psd) => "psd",
        Ok(ImageType::Webp) => "webp",
        _ => {
            let start = &bytes[..bytes.len().min(4096)];
            let is_svg = start.windows(4).any(|it| it == b"<svg");
            return is_svg.then_some("svg");
        }
    })
}
