//! "Export…" and "Print": pages as PDF, Word, HTML or Markdown, with what is below them. Reading,
//! getting pictures and writing are away from the screen, and stop when the dialog goes.

#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use chrono::Utc;
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, Role, ScrollHandle,
    SharedString, Task, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block, Inline, Media},
    files::{downloads, safe_name, write_whole},
    permalink::{self, SiteLink},
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Comment, Kind, Life, Store,
        export::{
            self, ExportComment, ExportPage, LeftOut, Options, Pack, Paper, PdfError, Report,
        },
    },
};
use serde_json::{Value, json};

use super::{
    copy::Away, details::scroll_with, drafts::untitled, edit::NOT_NOW, macros::Plain,
    media::From as Files, pick, tree_menu::part,
};
use crate::{
    all_work::export::{LONGEST_NAME, exported, why_not_written, with_one_of},
    panel::time_text,
    shell::{Shell, thousands},
    theme::{ActiveRoles, ring},
    ui::{chosen, name, problem},
};

/// Between two times that the screen says how far it is.
const TICK: Duration = Duration::from_millis(100);
/// More lines about what isn't in a file than this aren't listed.
const MOST_LINES: usize = 200;
const NO_TEXT: &str = "Jirst didn't have the text of this page yet when it made this file.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Pdf,
    Word,
    Html,
    Markdown,
}

impl Format {
    const ALL: [Format; 4] = [Format::Pdf, Format::Word, Format::Html, Format::Markdown];

    fn name(self) -> &'static str {
        match self {
            Format::Pdf => "PDF",
            Format::Word => "Word",
            Format::Html => "HTML",
            Format::Markdown => "Markdown",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Format::Pdf => "export-pdf",
            Format::Word => "export-word",
            Format::Html => "export-html",
            Format::Markdown => "export-markdown",
        }
    }

    /// It has sheets of paper.
    fn has_sheets(self) -> bool {
        matches!(self, Format::Pdf | Format::Word)
    }
}

/// What someone chose.
#[derive(Clone, Copy)]
struct Choice {
    format: Format,
    with_below: bool,
    /// Otherwise in a folder. Only for HTML and Markdown.
    as_zip: bool,
    options: Options,
}

/// A page that goes in the file.
#[derive(Clone)]
struct Chosen {
    id: u64,
    title: String,
    level: usize,
    /// A folder has only its title.
    is_folder: bool,
}

/// What an export of some content has.
#[derive(Default)]
struct Found {
    pages: Vec<Chosen>,
    /// Databases, whiteboards and what else has no text.
    others: usize,
    drafts: usize,
    /// Pages without their text in the copy.
    without_text: usize,
}

impl Found {
    /// How many pages, and how many folders.
    fn count(&self) -> (usize, usize) {
        let folders = self.pages.iter().filter(|it| it.is_folder).count();
        (self.pages.len() - folders, folders)
    }
}

/// These in the order of the tree, with what is below them when that goes along.
fn find(store: &Store, ids: &[u64], with_below: bool) -> Result<Found, StoreError> {
    let mut spaces = Vec::new();
    for id in ids {
        if let Some(it) = store.content(*id)?
            && !spaces.contains(&it.space)
        {
            spaces.push(it.space);
        }
    }
    let mut found = Found::default();
    let chosen: HashSet<_> = ids.iter().collect();
    let mut seen = HashSet::new();
    let mut take = |id, kind, status, title: &str, level, found: &mut Found| {
        if !seen.insert(id) {
            return;
        }
        match kind {
            _ if status == Life::Draft => found.drafts += 1,
            Kind::Page | Kind::Blog | Kind::Folder => found.pages.push(Chosen {
                id,
                title: untitled(title).into(),
                level,
                is_folder: kind == Kind::Folder,
            }),
            _ => found.others += 1,
        }
    };
    for space in spaces {
        let tree = store.tree(space)?;
        // The level of the one that someone chose, and of the first of those above this one.
        let mut below: Option<usize> = None;
        for row in tree.rows.iter().chain(&tree.other) {
            below = below.filter(|level| row.level > *level);
            let is_chosen = chosen.contains(&row.id);
            if is_chosen && with_below && below.is_none() {
                below = Some(row.level);
            }
            if is_chosen || below.is_some() {
                let level = row.level - below.unwrap_or(row.level);
                take(row.id, row.kind, row.status, &row.title, level, &mut found);
            }
        }
    }
    // A blog post isn't in the tree, and neither is what is archived.
    for id in ids {
        if let Some(it) = store.content(*id)? {
            take(it.id, it.kind, it.status, &it.title, 0, &mut found);
        }
    }
    let texts = found.pages.iter().filter(|it| !it.is_folder);
    let texts: Vec<u64> = texts.map(|it| it.id).collect();
    found.without_text = store.without_text(&texts)?.len();
    Ok(found)
}

/// Such as "3 pages and 1 folder".
fn count_text(pages: usize, folders: usize) -> String {
    let count = |count: usize, one: &str| match count {
        1 => format!("1 {one}"),
        count => format!("{} {one}s", thousands(count as u64)),
    };
    match (pages, folders) {
        (_, 0) => count(pages, "page"),
        (0, _) => count(folders, "folder"),
        _ => format!("{} and {}", count(pages, "page"), count(folders, "folder")),
    }
}

/// How far it is.
#[derive(Default)]
struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    /// All pages are read, and the file is being written.
    is_writing: AtomicBool,
    pictures: AtomicUsize,
    stop: AtomicBool,
}

impl Progress {
    fn is_stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }

    fn check(&self) -> io::Result<()> {
        match self.is_stopped() {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }

    fn text(&self) -> String {
        let count = |it: &AtomicUsize| thousands(it.load(Relaxed) as u64);
        match (self.is_stopped(), self.is_writing.load(Relaxed)) {
            (true, _) => "Stopping…".into(),
            (_, false) => format!("Reading {} of {}", count(&self.done), count(&self.total)),
            (_, true) => match self.pictures.load(Relaxed) {
                0 => "Writing the file".into(),
                1 => "Writing the file, 1 picture or other file so far".into(),
                _ => format!(
                    "Writing the file, {} pictures and other files so far",
                    count(&self.pictures)
                ),
            },
        }
    }
}

/// Everything that an export needs, away from the screen.
struct Job {
    pages: Vec<Chosen>,
    choice: Choice,
    site: SiteUrl,
    copy: Away,
    plain: Plain,
    files: Files,
    progress: Arc<Progress>,
}

enum End {
    /// With how many pages and folders are in it.
    Saved(Report, String),
    Stopped,
    Failed(String),
}

/// A page as the copy has it.
struct Read {
    space: String,
    doc: Option<Value>,
    files: HashMap<String, String>,
    /// `None` when Jirst never read them.
    comments: Option<Vec<ExportComment>>,
}

impl Job {
    /// Blocking, so call it on a background thread.
    fn run(self, path: &Path) -> End {
        let (mut left_out, mut links) = (Vec::new(), HashMap::new());
        let mut pages = Vec::new();
        let mut count = [0; 2];
        // Each file with the page that it is on.
        let mut media = HashMap::new();
        self.progress.total.store(self.pages.len(), Relaxed);
        for (at, page) in self.pages.iter().enumerate() {
            if self.progress.is_stopped() {
                return End::Stopped;
            }
            self.progress.done.store(at + 1, Relaxed);
            let read = self.copy.read(|store| self.read(store, page.id));
            let read = match read {
                Ok(Some(Some(read))) => read,
                // Someone lost it, or deleted it, since they chose it.
                Ok(Some(None)) => {
                    left_out.push(missing(page, "This page, which isn't in Jirst any more"));
                    continue;
                }
                Ok(None) => return End::Stopped,
                Err(_) => return End::Failed(NOT_NOW.into()),
            };
            count[usize::from(page.is_folder)] += 1;
            pages.push(self.page(page, read, &mut left_out, &mut links, &mut media));
        }
        if self.progress.is_stopped() {
            return End::Stopped;
        }
        if pages.is_empty() {
            return End::Failed("None of these pages is in Jirst any more.".into());
        }
        self.progress.is_writing.store(true, Relaxed);
        // The first time that each was asked for.
        let asked = std::cell::RefCell::new(HashSet::new());
        let bytes = |id: &str| -> Option<Arc<Vec<u8>>> {
            if self.progress.is_stopped() {
                return None;
            }
            // Not a picture on another site: opening a page there says who looks at what.
            let (media, page): &(Media, u64) = media.get(id)?;
            // ponytail: one after the other. Four at once, as on a page, when pictures of many
            // pages take too long.
            let (_, bytes) = self.files.whole(media, *page).ok()?;
            if asked.borrow_mut().insert(id.to_string()) {
                self.progress.pictures.fetch_add(1, Relaxed);
            }
            Some(Arc::new(bytes))
        };
        let pack = Pack {
            site: self.site.clone(),
            pages,
            options: self.choice.options,
            links,
            bytes: &bytes,
        };
        match write(self.choice, &pack, path, &self.progress) {
            // Also when someone stopped it a moment too late: the file is whole, and it's there.
            Ok(mut report) => {
                left_out.append(&mut report.left_out);
                let what = count_text(count[0], count[1]);
                End::Saved(Report { left_out, ..report }, what)
            }
            Err(_) if self.progress.is_stopped() => End::Stopped,
            Err(PdfError::Stopped) => End::Stopped,
            Err(PdfError::Io(error)) => End::Failed(why_not_written(&error)),
            Err(error) => End::Failed(error.to_string()),
        }
    }

    fn read(&self, store: &Store, id: u64) -> Result<Option<Read>, StoreError> {
        let Some(content) = store.content(id)? else {
            return Ok(None);
        };
        let files = store.files(id)?.into_iter();
        let comments = match self.choice.options.comments {
            true if !store.knows_comments(id)? => None,
            true => Some(comments_of(store, store.comments(id)?)?),
            false => Some(Vec::new()),
        };
        Ok(Some(Read {
            space: store
                .space(content.space)?
                .map_or(String::new(), |it| it.key),
            doc: store.shown(id)?.map(|it| it.doc),
            files: files.map(|it| (it.media, it.name)).collect(),
            comments,
        }))
    }

    fn page(
        &self,
        page: &Chosen,
        read: Read,
        left_out: &mut Vec<LeftOut>,
        links: &mut HashMap<String, String>,
        media: &mut HashMap<String, (Media, u64)>,
    ) -> ExportPage {
        let doc = match (read.doc, page.is_folder) {
            (Some(doc), _) => doc,
            (None, true) => json!({"type": "doc", "version": 1, "content": []}),
            (None, false) => {
                left_out.push(missing(page, "Its text"));
                json!({"type": "doc", "version": 1, "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": NO_TEXT}]}]})
            }
        };
        if read.comments.is_none() && !page.is_folder {
            left_out.push(missing(page, "Its comments, which Jirst didn't get yet"));
        }
        let comments = read.comments.unwrap_or_default();
        let stop = &self.progress;
        let macros = self.plain.results(page.id, &doc, &|| stop.is_stopped());
        let own = adf::read(&doc);
        let theirs: Vec<_> = comments.iter().map(|it| adf::read(&it.doc)).collect();
        let results = macros.iter().map(|it| &it.1);
        for blocks in [&own].into_iter().chain(&theirs).chain(results) {
            self.look_at(blocks, page.id, links, media);
        }
        ExportPage {
            id: page.id,
            space: read.space,
            title: page.title.clone(),
            level: page.level,
            doc,
            macros,
            files: read.files,
            comments,
        }
    }

    /// Finds the files in these blocks, and what to call the pages that they link to.
    fn look_at(
        &self,
        blocks: &[Block],
        page: u64,
        links: &mut HashMap<String, String>,
        media: &mut HashMap<String, (Media, u64)>,
    ) {
        let mut urls = Vec::new();
        let mut keep = |it: &Media| {
            if let Some(id) = &it.media_id {
                media.entry(id.clone()).or_insert((it.clone(), page));
            }
        };
        adf::each_part(blocks, &mut |part| match part {
            adf::Part::Media(it) => keep(it),
            adf::Part::Text(_, text) => text.iter().for_each(|it| match it {
                Inline::Media(it) => keep(it),
                Inline::Link { url } if !links.contains_key(url) => urls.push(url.clone()),
                _ => {}
            }),
            adf::Part::Macro(_) => {}
        });
        let mut ids = Vec::new();
        for url in urls {
            let title = match permalink::read(&url, &self.site) {
                SiteLink::Item(key) => key,
                SiteLink::Content { id, .. } => {
                    ids.push((url, id));
                    continue;
                }
                SiteLink::ByTitle { title, .. } => title,
                _ => continue,
            };
            links.insert(url, title);
        }
        if ids.is_empty() {
            return;
        }
        // In one go, because the copy is opened for each read.
        let titles = self.copy.read(|store| {
            let titled = |(url, id)| Ok(store.content(id)?.map(|it| (url, it.title)));
            ids.into_iter()
                .map(titled)
                .collect::<Result<Vec<_>, StoreError>>()
        });
        links.extend(titles.ok().flatten().into_iter().flatten().flatten());
    }
}

/// Never leaves half a file, also when someone stops it.
fn write(
    choice: Choice,
    pack: &Pack,
    path: &Path,
    progress: &Progress,
) -> Result<Report, PdfError> {
    let pages = match choice.format {
        Format::Pdf => {
            let browser = export::find_browser();
            return export::pdf(pack, path, browser.as_deref(), &progress.stop);
        }
        Format::Word => {
            let mut report = Report::default();
            write_whole(path, |out| {
                report = export::word(pack, &mut Stops { out, progress })?;
                progress.check()
            })?;
            return Ok(report);
        }
        Format::Html => export::html,
        Format::Markdown => export::markdown,
    };
    if !choice.as_zip {
        return Ok(in_new_folder(path, |folder| {
            let mut put = export::in_folder(folder);
            let report = pages(pack, &mut |name, bytes| {
                progress.check()?;
                put(name, bytes)
            })?;
            // A picture isn't there once someone stops it.
            progress.check().map(|()| report)
        })?);
    }
    let mut report = Report::default();
    write_whole(path, |out| {
        report = export::in_zip(out, |put| {
            let report = pages(pack, &mut |name, bytes| {
                progress.check()?;
                put(name, bytes)
            })?;
            progress.check().map(|()| report)
        })?;
        Ok(())
    })?;
    Ok(report)
}

/// Fails once someone stops the export.
struct Stops<'a, W> {
    out: &'a mut W,
    progress: &'a Progress,
}

impl<W: Write> Write for Stops<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // Not `Interrupted`, which `write_all` tries again.
        self.progress
            .check()
            .map_err(|_| io::Error::other("stopped"))?;
        self.out.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The folder only gets its name when everything is in it.
fn in_new_folder(
    path: &Path,
    write: impl FnOnce(&Path) -> io::Result<Report>,
) -> io::Result<Report> {
    if path.exists() {
        return Err(io::Error::other(
            "There is something with this name already. Choose another name.",
        ));
    }
    let now = Utc::now().timestamp_micros();
    let half = path.with_file_name(format!("jirst-{}-{now}.part", std::process::id()));
    fs::create_dir(&half)?;
    let written = write(&half).and_then(|report| fs::rename(&half, path).map(|()| report));
    if written.is_err() {
        let _ = fs::remove_dir_all(&half);
    }
    written
}

fn missing(page: &Chosen, what: &str) -> LeftOut {
    LeftOut {
        page: page.title.clone(),
        what: what.into(),
    }
}

/// In talks: each comment with its replies below it, the oldest first.
fn comments_of(store: &Store, all: Vec<Comment>) -> Result<Vec<ExportComment>, StoreError> {
    fn add(
        parent: Option<u64>,
        (level, resolved): (usize, bool),
        store: &Store,
        all: &[Comment],
        out: &mut Vec<ExportComment>,
    ) -> Result<(), StoreError> {
        // Deeper than this is a loop.
        if level > 20 {
            return Ok(());
        }
        let is_here = |id: &u64| all.iter().any(|it| it.id == *id);
        for it in all {
            // One whose parent is gone stands on its own.
            if it.parent.filter(is_here) != parent {
                continue;
            }
            let by = it.by.as_deref().map(|id| store.person(id)).transpose()?;
            let resolved = it.about.as_ref().map_or(resolved, |it| it.resolved);
            out.push(ExportComment {
                by: by.flatten().unwrap_or("Someone".into()),
                at: time_text(it.at),
                about: it.about.as_ref().map(|it| it.words.clone()),
                resolved,
                level,
                doc: it.doc.clone(),
            });
            add(Some(it.id), (level + 1, resolved), store, all, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    add(None, (0, false), store, &all, &mut out)?;
    Ok(out)
}

enum Stage {
    Choosing,
    /// It stops when this goes away.
    Busy(Arc<Progress>, #[allow(dead_code)] [Task<()>; 2]),
    /// Something isn't in it.
    Saved(PathBuf, Vec<SharedString>),
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Stage::Busy(progress, _) = self {
            progress.stop.store(true, Relaxed);
        }
    }
}

pub struct ExportForm {
    shell: WeakEntity<Shell>,
    /// What to call the file.
    title: String,
    /// Without and with what is below them.
    found: [Found; 2],
    choice: Choice,
    /// The PDF is opened, and nobody chooses anything.
    prints: bool,
    has_browser: bool,
    stage: Stage,
    problem: Option<SharedString>,
    main: FocusHandle,
    /// The list of what is missing, which scrolls with the keyboard.
    lines: (FocusHandle, ScrollHandle),
}

impl Shell {
    pub(super) fn open_export(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_export_form(ids, false, window, cx);
    }

    pub(super) fn print_page(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.open_export_form(vec![id], true, window, cx);
    }

    fn open_export_form(
        &mut self,
        ids: Vec<u64>,
        prints: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ExportForm>> {
        let read = self.wiki.copy.read(|store| {
            let first = ids.first().map(|id| store.content(*id)).transpose()?;
            let title = first.flatten().map_or(String::new(), |it| it.title);
            let found = [find(store, &ids, false)?, find(store, &ids, true)?];
            Ok((title, found))
        });
        let Ok(Some((title, found))) = read else {
            self.say(NOT_NOW.into(), cx);
            return None;
        };
        let title: String = untitled(&title).into();
        let heading = match (prints, ids.len()) {
            (true, _) => format!("Print {title}"),
            (false, 1) => format!("Export {title}"),
            (false, count) => format!("Export {count} items"),
        };
        let shell = cx.weak_entity();
        let form = cx.new(|cx| ExportForm {
            shell,
            title,
            // Nobody chose a database to have nothing.
            choice: Choice {
                format: Format::Pdf,
                with_below: found[0].pages.iter().all(|it| it.is_folder),
                as_zip: true,
                options: Options {
                    contents: true,
                    page_break: true,
                    paper: Paper::A4,
                    landscape: false,
                    comments: false,
                },
            },
            found,
            prints,
            has_browser: export::find_browser().is_some(),
            stage: Stage::Choosing,
            problem: None,
            main: cx.focus_handle(),
            lines: (cx.focus_handle().tab_stop(true), ScrollHandle::new()),
        });
        pick::dialog(heading.into(), 480., form.clone(), window, cx);
        let opened = form.clone();
        window.defer(cx, move |window, cx| {
            form.update(cx, |form, cx| {
                form.main.focus(window, cx);
                if prints {
                    form.print(window, cx);
                }
            });
        });
        Some(opened)
    }
}

impl ExportForm {
    fn found(&self) -> &Found {
        &self.found[usize::from(self.choice.with_below)]
    }

    /// Why there can't be a file now.
    fn why_not(&self) -> Option<SharedString> {
        if self.choice.format == Format::Pdf && !self.has_browser {
            return Some(format!("{}.", PdfError::NoBrowser).into());
        }
        let has_any = !self.found().pages.is_empty();
        (!has_any).then(|| "There is no published page here to export.".into())
    }

    fn job(&self, progress: &Arc<Progress>, cx: &App) -> Option<Job> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let store = shell.copy.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok().flatten());
        Some(Job {
            pages: self.found().pages.clone(),
            choice: self.choice,
            site: shell.session().credentials.site.clone(),
            copy: shell.wiki.copy.away(),
            plain: Plain::new(shell, zone.unwrap_or(Tz::UTC), cx),
            files: Files::new(shell),
            progress: progress.clone(),
        })
    }

    /// Asks where, and writes it there.
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.why_not().is_some() || !matches!(self.stage, Stage::Choosing) {
            return;
        }
        let endings: &'static [&'static str] = match (self.choice.format, self.choice.as_zip) {
            (Format::Pdf, _) => &["pdf"],
            (Format::Word, _) => &["doc"],
            (_, true) => &["zip"],
            (_, false) => &[],
        };
        let title = self.title[..self.title.floor_char_boundary(LONGEST_NAME)].trim_end();
        let name = match endings.first() {
            Some(ending) => safe_name(&format!("{title}.{ending}")),
            None => safe_name(title),
        };
        let folder = downloads().or_else(env::home_dir);
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = match asking.await {
                Ok(Ok(Some(path))) if endings.is_empty() => Ok(path),
                Ok(Ok(Some(path))) => with_one_of(path, endings),
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => Err(error.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| match path {
                Ok(path) => this.write(path, window, cx),
                Err(why) => {
                    this.problem = Some(why.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// As a PDF among the files that are only opened, which the next start deletes.
    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.why_not().is_some() {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let session = shell.read(cx).session();
        let folder = session.db_path.parent().unwrap_or(".".as_ref());
        let now = Utc::now().timestamp_micros();
        let folder = folder.join("opened").join(format!("print-{now}"));
        if let Err(error) = fs::create_dir_all(&folder) {
            self.problem = Some(why_not_written(&error).into());
            return cx.notify();
        }
        let path = folder.join(safe_name(&format!("{}.pdf", self.title)));
        self.write(path, window, cx);
    }

    fn write(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let progress = Arc::<Progress>::default();
        let Some(job) = self.job(&progress, cx) else {
            return;
        };
        progress.total.store(job.pages.len(), Relaxed);
        self.problem = None;
        let writing = cx.spawn_in(window, async move |this, cx| {
            let to = path.clone();
            let end = cx.background_spawn(async move { job.run(&to) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ended(end, path, window, cx);
            });
        });
        let ticking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        self.stage = Stage::Busy(progress, [writing, ticking]);
        cx.notify();
    }

    fn ended(&mut self, end: End, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // The button in the same place keeps the keyboard.
        self.main.focus(window, cx);
        cx.notify();
        let (report, what) = match end {
            End::Stopped => {
                self.stage = Stage::Choosing;
                return;
            }
            End::Failed(why) => {
                self.stage = Stage::Choosing;
                self.problem = Some(format!("The file isn't saved. {why}").into());
                return;
            }
            End::Saved(report, what) => (report, what),
        };
        if self.prints && !cfg!(test) {
            cx.open_with_system(&path);
        }
        let lines = lines_of(&report, self.choice.options.landscape);
        if !lines.is_empty() {
            self.stage = Stage::Saved(path, lines);
            return;
        }
        self.stage = Stage::Choosing;
        window.close_dialog(cx);
        if self.prints {
            return;
        }
        let name = path.file_name().unwrap_or_default().display().to_string();
        let said = exported(what, name, Some(path));
        let _ = self.shell.update(cx, |shell, cx| shell.notify(said, cx));
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Stage::Busy(progress, _) = &self.stage {
            progress.stop.store(true, Relaxed);
            cx.notify();
        }
    }

    fn about(&self) -> String {
        let found = self.found();
        let (pages, folders) = found.count();
        let mut text = count_text(pages, folders) + ".";
        let without = found.without_text;
        text += &match without {
            0 => String::new(),
            1 if (pages, folders) == (1, 0) => " Jirst doesn't have its text yet.".into(),
            1 => " Jirst doesn't have the text of 1 of them yet, and the file says so.".into(),
            _ => format!(
                " Jirst doesn't have the text of {without} of them yet, and the file says so."
            ),
        };
        text += &match found.others {
            0 => String::new(),
            1 => " 1 database, whiteboard or other item stays out.".into(),
            count => format!(" {count} databases, whiteboards and other items stay out."),
        };
        text += &match found.drafts {
            0 => String::new(),
            1 => " 1 draft stays out.".into(),
            count => format!(" {count} drafts stay out."),
        };
        text
    }

    fn check(
        &self,
        id: &'static str,
        text: impl Into<SharedString>,
        on: bool,
        turn: fn(&mut Choice, bool),
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let turn = move |this: &mut Self, on: &bool, _: &mut Window, cx: &mut Context<Self>| {
            turn(&mut this.choice, *on);
            this.problem = None;
            cx.notify();
        };
        let check = Checkbox::new(id).label(text.into()).checked(on);
        check.on_click(cx.listener(turn))
    }

    fn choices(&self, cx: &mut Context<Self>) -> AnyElement {
        let Choice {
            format,
            with_below,
            as_zip,
            options,
        } = self.choice;
        let formats = Format::ALL.map(|it| {
            let button = Button::new(it.id()).small().label(it.name());
            let button = chosen(button, it == format, cx).toggled(it == format);
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.choice.format = it;
                this.problem = None;
                cx.notify();
            }))
        });
        let more = self.found[1].pages.len() - self.found[0].pages.len();
        let below = (more > 0).then(|| {
            let [(own, own_folders), (all, folders)] = self.found.each_ref().map(Found::count);
            let text = format!(
                "With {} below",
                count_text(all - own, folders - own_folders)
            );
            self.check(
                "export-below",
                text,
                with_below,
                |it, on| it.with_below = on,
                cx,
            )
        });
        let has_many = self.found().pages.len() > 1;
        let contents = has_many.then(|| {
            let turn = |it: &mut Choice, on| it.options.contents = on;
            self.check(
                "export-contents",
                "List of the pages in front",
                options.contents,
                turn,
                cx,
            )
        });
        let sheets = format.has_sheets();
        let breaks = (has_many && sheets).then(|| {
            let turn = |it: &mut Choice, on| it.options.page_break = on;
            let text = "Each page on a new sheet";
            self.check("export-breaks", text, options.page_break, turn, cx)
        });
        let wide = sheets.then(|| {
            let turn = |it: &mut Choice, on| it.options.landscape = on;
            let text = "Landscape, for wide tables";
            self.check("export-landscape", text, options.landscape, turn, cx)
        });
        let letter = sheets.then(|| {
            let turn = |it: &mut Choice, on: bool| {
                it.options.paper = if on { Paper::Letter } else { Paper::A4 };
            };
            let is_letter = options.paper == Paper::Letter;
            self.check(
                "export-letter",
                "US Letter in place of A4",
                is_letter,
                turn,
                cx,
            )
        });
        let zip = (!sheets).then(|| {
            let turn = |it: &mut Choice, on| it.as_zip = on;
            self.check("export-zip", "In one zip file", as_zip, turn, cx)
        });
        let comments = {
            let turn = |it: &mut Choice, on| it.options.comments = on;
            self.check(
                "export-comments",
                "With comments",
                options.comments,
                turn,
                cx,
            )
        };
        v_flex()
            .gap_4()
            .child(part("As", h_flex().flex_wrap().gap_1().children(formats)))
            .child(part(
                "Options",
                v_flex()
                    .gap_2()
                    .py_1()
                    .children(below)
                    .child(comments)
                    .children(contents)
                    .children(breaks)
                    .children(wide)
                    .children(letter)
                    .children(zip),
            ))
            .into_any_element()
    }

    /// What isn't in the file.
    fn result(&self, path: &Path, lines: &[SharedString], cx: &mut Context<Self>) -> AnyElement {
        let file = path.file_name().unwrap_or_default().display().to_string();
        let said = match self.prints {
            true => "The PDF is open. This isn't in it as it is on the page:".to_string(),
            false => format!("Saved as {file}. This isn't in it as it is on the page:"),
        };
        let (muted, accent) = (cx.roles().text_muted, cx.roles().accent_text);
        let more = lines.len().saturating_sub(MOST_LINES);
        let more = (more > 0).then(|| format!("And {more} more"));
        let rows = lines.iter().take(MOST_LINES).enumerate();
        v_flex()
            .gap_2()
            .text_sm()
            .child(LiveRegion::new("export-saved", said))
            .child(
                v_flex()
                    .id("export-left-out")
                    .role(Role::List)
                    .aria_label("What isn't in the file")
                    .test_support()
                    .track_focus(&self.lines.0)
                    .track_scroll(&self.lines.1)
                    .focus_visible(|it| it.shadow(vec![ring(accent, 2.)]))
                    .on_key_down(cx.listener(|this, event, _, cx| {
                        if scroll_with(&this.lines.1, event) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .gap_1()
                    .text_color(muted)
                    .children(rows.map(|(at, line)| {
                        div()
                            .id(("left-out", at))
                            .role(Role::ListItem)
                            .aria_label(line.clone())
                            .child(name("left-out-line", line.clone()))
                    }))
                    .children(more),
            )
            .into_any_element()
    }
}

/// What someone should know about the file, a line for each.
fn lines_of(report: &Report, is_landscape: bool) -> Vec<SharedString> {
    let wide = report.too_wide.iter().map(|page| match is_landscape {
        true => format!("{page}: a table is too wide, and may be cut off"),
        false => format!("{page}: a table is too wide, and may be cut off. Try landscape"),
    });
    let mut seen: Vec<(String, usize)> = Vec::new();
    for it in &report.left_out {
        let line = format!("{}: {}", it.page, it.what);
        match seen.iter_mut().find(|it| it.0 == line) {
            Some((_, count)) => *count += 1,
            None => seen.push((line, 1)),
        }
    }
    let left_out = seen.into_iter().map(|(line, count)| match count {
        1 => line,
        count => format!("{line}, {count} times"),
    });
    wide.chain(left_out).map(SharedString::from).collect()
}

impl Render for ExportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let note = |text: String| {
            let text = SharedString::from(text);
            div()
                .id("export-note")
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .text_color(muted)
                .child(text)
        };
        let why_not = self.why_not();
        let main = Button::new("export-main").track_focus(&self.main);
        let (body, main, more) = match &self.stage {
            Stage::Busy(progress, _) => {
                let main = main
                    .label("Stop")
                    .accessibility_label("Stop exporting")
                    .disabled(progress.is_stopped())
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx)));
                (note(progress.text()).into_any_element(), main, None)
            }
            Stage::Saved(path, lines) => {
                let close = main
                    .primary()
                    .label("Close")
                    .on_click(|_, window, cx| window.close_dialog(cx));
                let path_to_show = path.clone();
                let show = Button::new("show-export-folder").label("Show in folder");
                let show = show.on_click(move |_, _, cx| {
                    if !cfg!(test) {
                        cx.reveal_path(&path_to_show);
                    }
                });
                let show = (!self.prints).then_some(show);
                (self.result(path, lines, cx), close, show)
            }
            Stage::Choosing if self.prints => {
                let main = main
                    .primary()
                    .label("Try again")
                    .disabled(why_not.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.print(window, cx)));
                (div().into_any_element(), main, None)
            }
            Stage::Choosing => {
                let body = v_flex()
                    .gap_4()
                    .child(self.choices(cx))
                    .child(note(self.about()));
                let main = main
                    .primary()
                    .label("Export")
                    .disabled(why_not.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)));
                (body.into_any_element(), main, None)
            }
        };
        let why = why_not.or_else(|| self.problem.clone());
        v_flex()
            .gap_4()
            .child(body)
            .children(why.map(|it| problem(it, cx)))
            .child(h_flex().justify_end().gap_2().children(more).child(main))
    }
}
