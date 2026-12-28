//! Macros that show files of pages, and web pages of elsewhere.
//!
//! What Confluence does with them was measured on 2026-12-28 in the space C55 of the test site.

use regex::Regex;

use super::{
    About, Around, Cell, File, Group, Key, Out, Param, ParamKind as Is, Params, Table, TableRow,
    forms::site_of_widget,
    lists::{COPYING, On},
    out::{linked, paragraph, text},
    param,
};
use crate::{
    adf::{Block, Inline, Macro, Media, is_safe_link},
    edits::waiting_id,
    files::size_text,
    search::fold,
    site::SiteUrl,
    store::StoreError,
    wiki::{Content, FilesOf, edits::FileRow, find::Filters},
};

const fn about(
    key: &'static str,
    name: &'static str,
    can_insert: bool,
    params: &'static [Param],
) -> About {
    About {
        key,
        name,
        group: Group::Content,
        params,
        can_insert,
    }
}

const PAGE: Param = param("page", "Page", Is::Page);
const NAME: Param = param("name", "Name of the file", Is::Text).required();
const WIDTH: Param = param("width", "Width in pixels", Is::Text);
const HEIGHT: Param = param("height", "Height in pixels", Is::Text);

pub(super) const FILE: File = File {
    about: &[
        about(
            "attachments",
            "Attachments",
            true,
            &[
                param("patterns", "Names that fit a pattern", Is::Text),
                param("labels", "Labels", Is::Labels),
                param("old", "Older versions too", Is::Switch).or("false"),
                param(
                    "sortBy",
                    "Sort by",
                    Is::Choice(&[("date", "Changed"), ("size", "Size"), ("name", "Name")]),
                )
                .or("date"),
                param(
                    "sortOrder",
                    "Order",
                    Is::Choice(&[("ascending", "Up"), ("descending", "Down")]),
                )
                .or("ascending"),
                param("upload", "Files can be added to it", Is::Switch).or("true"),
                PAGE,
                param("preview", "Show previews", Is::Switch).or("true"),
            ],
        ),
        about(
            "gallery",
            "Gallery",
            false,
            &[
                param("title", "Title", Is::Text),
                param("columns", "Columns", Is::Number { most: None }).or("4"),
                param("include", "Only these pictures", Is::Text),
                param("exclude", "Not these pictures", Is::Text),
                param("includeLabel", "With one of these labels", Is::Labels),
                param("excludeLabel", "Without these labels", Is::Labels),
                param("page", "Pages", Is::Text),
                param(
                    "sort",
                    "Sort by",
                    Is::Choice(&[
                        ("name", "Name"),
                        ("comment", "Comment"),
                        ("date", "Changed"),
                        ("size", "Size"),
                    ]),
                )
                .or("name"),
                param("reverse", "Reverse order", Is::Switch).or("false"),
            ],
        ),
        about(
            "space-attachments",
            "Space attachments",
            false,
            &[
                param("space", "Space", Is::Space),
                param("showFilter", "Show filters", Is::Switch).or("true"),
            ],
        ),
        about("viewpdf", "PDF", false, &[NAME, PAGE]),
        about("viewdoc", "Office Word", false, &[NAME, PAGE]),
        about("viewxls", "Office Excel", false, &[NAME, PAGE]),
        about(
            "viewppt",
            "Office PowerPoint",
            false,
            &[NAME, PAGE, WIDTH, HEIGHT],
        ),
        about("view-file", "File", false, &[NAME, PAGE, WIDTH, HEIGHT]),
        about(
            "multimedia",
            "Multimedia",
            false,
            &[
                NAME,
                PAGE,
                WIDTH,
                HEIGHT,
                param("autostart", "Plays by itself", Is::Switch).or("false"),
            ],
        ),
        about(
            WIDGET,
            "Video or post",
            true,
            &[
                param("url", "Address", Is::Text).required(),
                WIDTH.or("400"),
                HEIGHT.or("300"),
            ],
        ),
        about(
            "iframe",
            "Web page",
            true,
            &[
                param("src", "Address", Is::Text).required(),
                WIDTH,
                HEIGHT,
                param(
                    "align",
                    "Place",
                    Is::Choice(&[("left", "Left"), ("right", "Right")]),
                )
                .or("left"),
                param(
                    "frameborder",
                    "Border",
                    Is::Choice(&[("show", "Show"), ("hide", "Hide")]),
                )
                .or("show"),
                param(
                    "scrolling",
                    "Scrolling",
                    Is::Choice(&[("auto", "When needed"), ("yes", "Always"), ("no", "Never")]),
                )
                .or("auto"),
            ],
        ),
    ],
    work_out,
};

pub(super) const WIDGET: &str = "widget";

/// So many files show at once.
const ROWS: usize = 20;
const NO_LABELS: &str = "Jirst doesn't know the labels of all these files yet.";
const OLDER: &str = "Older versions are in the list of files.";
const NO_FILES: &str = "There are no files here.";

/// Pictures next to each other.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Gallery {
    pub title: Option<String>,
    pub columns: usize,
    pub pictures: Vec<Picture>,
    pub gaps: Option<&'static str>,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Picture {
    pub file: Media,
    /// What stands below it. Often empty.
    pub comment: String,
}

/// Something of another site. Jirst never loads it, or that site would know who reads this.
#[derive(Clone, Debug, PartialEq)]
pub struct Web {
    /// Such as "YouTube".
    pub name: String,
    pub url: String,
}

/// Whether what it shows can change with the files of a page. Text of another page can have such a
/// macro in it.
pub fn is_about_files(it: &Macro) -> bool {
    let all = FILE.about.iter().map(|it| it.key);
    let mut all = all.filter(|key| ![WIDGET, "iframe"].contains(key)).chain([
        "include",
        "excerpt-include",
        "detailssummary",
    ]);
    super::links::is_embed(it) || (it.app == super::CORE && all.any(|key| key == it.key))
}

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    match &*it.key {
        WIDGET => Ok(web(params.chosen("url"), around.site)),
        "iframe" => Ok(web(params.chosen("src"), around.site)),
        "attachments" => attachments(params, around),
        "space-attachments" => of_space(params, around),
        "gallery" => gallery(params, around),
        _ => one(params, around),
    }
}

/// The macros of the app Google Drive. Their name says it, whatever the app is called.
pub(super) fn of_drive(it: &Macro, around: &Around) -> Option<Out> {
    if !it.key.starts_with("google-drive") {
        return None;
    }
    let url = it.params.text.values().find(|it| it.starts_with("http"))?;
    Some(web(Some(url), around.site))
}

/// A box for this address, which is as a browser reads it on a page of this site.
pub(super) fn web(url: Option<&str>, site: &SiteUrl) -> Out {
    let Some(url) = url else {
        return Out::Problem("Choose an address for this macro.".into());
    };
    // The colon in `example.com:8080` or `example.com/a:b` isn't about that.
    let scheme = url.split_once(':').map(|it| it.0);
    let url = match scheme.is_some_and(|it| !it.contains(['.', '/', '?', '#'])) {
        true => url.to_string(),
        false if url.starts_with("//") => format!("https:{url}"),
        false if url.starts_with('/') => format!("{site}{url}"),
        false => format!("https://{url}"),
    };
    let parsed = url::Url::parse(&url).ok();
    let host = parsed.as_ref().and_then(|it| it.host_str());
    let is_web = is_safe_link(&url) && !url.to_ascii_lowercase().starts_with("mailto:");
    let Some(host) = host.filter(|_| is_web) else {
        return Out::Problem("Jirst can't open the address of this macro.".into());
    };
    let name = match host.strip_prefix("www.").unwrap_or(host) {
        "docs.google.com" | "drive.google.com" => "Google Drive",
        host => site_of_widget(&url).unwrap_or(host),
    };
    Out::Web(Web {
        name: name.into(),
        url,
    })
}

/// The files of a page or space that Confluence has or will have. `about_labels` when their labels
/// show, or say what shows.
fn rows(of: FilesOf, about_labels: bool, around: &Around) -> Result<Vec<FileRow>, StoreError> {
    let mut all = around.store.file_rows(of)?;
    all.retain(|it| !it.is_gone);
    if about_labels && all.iter().any(|it| !it.is_new()) {
        *around.labels.borrow_mut().entry(of).or_default() |= lacks_labels(&all);
    }
    Ok(all)
}

fn lacks_labels(all: &[FileRow]) -> bool {
    all.iter().any(|it| !it.knows_labels && !it.is_new())
}

/// What can be missing.
fn gaps(all: &[FileRow], about_labels: bool, around: &Around) -> Result<Gaps, StoreError> {
    Ok(if !around.store.files_complete()? {
        Some(COPYING)
    } else {
        (about_labels && lacks_labels(all)).then_some(NO_LABELS)
    })
}

type Gaps = Option<&'static str>;

/// The page that a macro is about, or why there is none.
fn page(params: &Params, on: &On) -> Result<Result<u64, Out>, StoreError> {
    let Some(name) = params.chosen("page") else {
        return Ok(Ok(on.around.page));
    };
    let content = on.page(name)?;
    Ok(content.map(|it| it.id).ok_or_else(|| on.no_page(name)))
}

fn by_order(all: &mut [FileRow], by: &str) {
    match by {
        "size" => all.sort_by_key(|it| it.file.about.size),
        "date" => all.sort_by_key(changed),
        "comment" => all.sort_by_cached_key(|it| fold(&it.file.about.comment)),
        _ => all.sort_by_cached_key(|it| fold(&it.file.name)),
    }
}

/// One that Confluence doesn't have yet is the newest.
fn changed(it: &FileRow) -> (bool, chrono::DateTime<chrono::Utc>) {
    (it.is_new(), it.file.version.at)
}

fn has_label(it: &FileRow, label: &str) -> bool {
    it.labels.iter().any(|own| own.eq_ignore_ascii_case(label))
}

fn commas(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|it| !it.is_empty())
}

fn attachments(params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    let page = match page(params, &on)? {
        Ok(page) => page,
        Err(why) => return Ok(why),
    };
    let mut patterns = Vec::new();
    for pattern in commas(params.get("patterns")) {
        match Regex::new(&format!("^(?:{pattern})$")) {
            Ok(pattern) => patterns.push(pattern),
            Err(_) => {
                let why = format!("Jirst can't read the pattern “{pattern}”.");
                return Ok(Out::Problem(why));
            }
        }
    }
    let of = FilesOf::Page(page);
    let mut all = rows(of, true, around)?;
    let labels: Vec<&str> = commas(params.get("labels")).collect();
    let gaps = gaps(&all, true, around)?;
    all.retain(|it| {
        let fits = patterns.is_empty() || patterns.iter().any(|one| one.is_match(&it.file.name));
        fits && labels.iter().all(|label| has_label(it, label))
    });
    // It says "createddate" for the same order as "date".
    let by = match params.get("sortBy") {
        "createddate" => "date",
        by => by,
    };
    by_order(&mut all, by);
    if params.get("sortOrder") == "descending" {
        all.reverse();
    }
    let name = match params.chosen("page") {
        None => "Files on this page".into(),
        Some(_) => match around.store.content(page)? {
            Some(it) => format!("Files on {}", it.title),
            None => "Files".into(),
        },
    };
    let older = params.is_on("old").then_some(OLDER);
    table(name, all, of, gaps.or(older), &on)
}

fn of_space(params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    let space = match params.chosen("space") {
        None | Some("@self") => on.here.and_then(|id| on.site.space(id)),
        Some(key) => {
            let mut all = on.site.spaces.iter();
            all.find(|it| it.key.eq_ignore_ascii_case(key))
        }
    };
    let Some(space) = space else {
        let why = "There is no space with this key, or you can't see it.";
        return Ok(Out::Problem(why.into()));
    };
    let of = FilesOf::Space(space.id);
    let mut all = rows(of, true, around)?;
    let gaps = gaps(&all, true, around)?;
    // The newest first.
    by_order(&mut all, "date");
    all.reverse();
    table(format!("Files in {}", space.name), all, of, gaps, &on)
}

fn table(
    name: String,
    all: Vec<FileRow>,
    of: FilesOf,
    gaps: Gaps,
    on: &On,
) -> Result<Out, StoreError> {
    let has_pages = matches!(of, FilesOf::Space(_));
    let mut columns = vec!["File", "Size", "Changed", "By", "Labels"];
    if has_pages {
        columns.push("Page");
    }
    let mut rows = Vec::new();
    for row in all {
        let file = &row.file;
        let words = |it: &str| Block::paragraph(vec![text(it)]);
        let size = Cell::Value {
            blocks: file
                .about
                .size
                .map(|it| words(&size_text(it)))
                .into_iter()
                .collect(),
            key: match file.about.size {
                Some(size) => Key::Number(size as f64),
                None => Key::Nothing,
            },
        };
        let mut cells = vec![
            Cell::Value {
                blocks: vec![Block::paragraph(vec![Inline::Media(media(&row))])],
                key: Key::Words(fold(&file.name)),
            },
            size,
            Cell::When((!row.is_new()).then_some(file.version.at)),
            Cell::Person(on.person(file.about.by.as_deref())?),
            Cell::Text(vec![words(&row.labels.join(", "))]),
        ];
        let mut address = String::new();
        if has_pages {
            let content: Option<&Content> = on.site.get(file.page);
            address = content.map(|it| on.address(it)).unwrap_or_default();
            let title = content.map_or("", |it| &it.title);
            cells.push(Cell::Value {
                blocks: vec![Block::paragraph(vec![linked(title, &address)])],
                key: Key::Words(fold(title)),
            });
        }
        rows.push(TableRow {
            id: file.page,
            address,
            cells,
        });
    }
    Ok(Out::Table(Table {
        name,
        columns: columns.into_iter().map(String::from).collect(),
        rows,
        page: ROWS,
        more: false,
        search: Filters::default(),
        files: Some(of),
        gaps,
        empty: NO_FILES,
    }))
}

/// As a text has it, so it shows and opens in the same way.
fn media(row: &FileRow) -> Media {
    let mut media = row.file.as_media();
    if row.is_new() {
        media.media_id = Some(waiting_id(&row.file.id));
    }
    if let Some(file) = &mut media.file {
        // While it moves, Confluence still has it there.
        file.page = Some(row.on);
    }
    media
}

/// Names with commas between them, where one with a comma in it has quotes around it.
fn names(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let quote = rest.chars().next().filter(|it| matches!(it, '"' | '\''));
        let quoted = quote.and_then(|quote| {
            let (name, after) = rest[1..].split_once(quote)?;
            let after = after.trim_start();
            // Otherwise it is a part of the name, as in `'t is.png`.
            (after.is_empty() || after.starts_with(',')).then_some((name, after))
        });
        let (name, after) = quoted.unwrap_or_else(|| {
            let end = rest.find(',').unwrap_or(rest.len());
            (rest[..end].trim(), &rest[end..])
        });
        if !name.is_empty() {
            all.push(name.to_string());
        }
        rest = after.strip_prefix(',').unwrap_or(after).trim_start();
    }
    all
}

fn gallery(params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    let mut pages = Vec::new();
    match params.chosen("page") {
        None => pages.push(around.page),
        Some(chosen) => {
            for name in names(chosen) {
                // Confluence says nothing about one that isn't there.
                pages.extend(on.page(&name)?.map(|it| it.id));
            }
        }
    }
    let list = |name: &str| names(params.get(name));
    let (only, not) = (list("include"), list("exclude"));
    let (with, without) = (list("includeLabel"), list("excludeLabel"));
    let about_labels = !(with.is_empty() && without.is_empty());
    let mut all = Vec::new();
    for (at, page) in pages.iter().enumerate() {
        if !pages[..at].contains(page) {
            all.extend(rows(FilesOf::Page(*page), about_labels, around)?);
        }
    }
    all.retain(|it| it.file.is_picture());
    let gaps = gaps(&all, about_labels, around)?;
    all.retain(|it| {
        let has = |labels: &[String]| labels.iter().any(|label| has_label(it, label));
        (only.is_empty() || only.contains(&it.file.name))
            && !not.contains(&it.file.name)
            && (with.is_empty() || has(&with))
            && !has(&without)
    });
    by_order(&mut all, params.get("sort"));
    if params.is_on("reverse") {
        all.reverse();
    }
    let pictures = all.iter().map(|it| Picture {
        file: media(it),
        comment: it.file.about.comment.clone(),
    });
    Ok(Out::Gallery(Gallery {
        title: params.chosen("title").map(String::from),
        columns: params.number("columns").unwrap_or(4),
        pictures: pictures.collect(),
        gaps,
    }))
}

/// One file, by its name.
fn one(params: &Params, around: &Around) -> Result<Out, StoreError> {
    let Some(name) = params.chosen("name") else {
        return Ok(Out::Problem("Choose a file for this macro.".into()));
    };
    let on = On::new(params, around)?;
    let page = match page(params, &on)? {
        Ok(page) => page,
        Err(why) => return Ok(why),
    };
    let mut all = around.store.file_rows(FilesOf::Page(page))?;
    all.retain(|it| !it.is_gone && fold(&it.file.name) == fold(name));
    // Another one can only differ in capitals.
    all.sort_by_key(|it| it.file.name != name);
    let Some(row) = all.first() else {
        return Ok(Out::Problem(match around.store.files_complete()? {
            true => format!("There is no file called “{name}” on that page."),
            false => format!("Jirst doesn't have the file “{name}” yet."),
        }));
    };
    let size = |name: &str| {
        let chosen = params.chosen(name)?;
        let pixels: f32 = chosen.trim_end_matches("px").trim().parse().ok()?;
        (pixels.is_finite() && (1. ..=4000.).contains(&pixels)).then_some(pixels)
    };
    let mut media = media(row);
    // One alone doesn't say how it looks.
    if let (Some(width), Some(height)) = (size("width"), size("height")) {
        (media.width, media.height) = (Some(width), Some(height));
    }
    Ok(Out::Doc(vec![Block::Media(vec![media])]))
}

impl Gallery {
    pub(super) fn name(&self) -> String {
        self.title.clone().unwrap_or_else(|| "Pictures".into())
    }

    pub(super) fn plain(&self) -> Vec<Block> {
        let mut out: Vec<Block> = self.title.iter().map(|it| paragraph(it)).collect();
        for it in &self.pictures {
            out.push(Block::Media(vec![it.file.clone()]));
            if !it.comment.is_empty() {
                out.push(paragraph(&it.comment));
            }
        }
        if self.pictures.is_empty() {
            out.push(paragraph(Gallery::EMPTY));
        }
        out.extend(self.gaps.map(paragraph));
        out
    }

    pub const EMPTY: &str = "There are no pictures here.";
}
