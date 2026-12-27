//! A folder or zip of html and Markdown files, as a tree of pages.

use std::collections::{HashMap, HashSet};

use super::{
    Cursor, ImportError, Imported, Known, LARGEST_FILE, LARGEST_TEXT, Lost, Page, Room, Source,
    extension, is_page, page, stem, target,
};

/// Folders and pages below each other. What is deeper counts for this level.
pub(super) const DEEPEST: usize = 50;

pub(super) fn read(source: &mut Source, room: &mut Room) -> Result<Vec<Imported>, ImportError> {
    let names = source.names();
    if names.iter().any(|name| is_page(name)) {
        return read_pages(source, names, room);
    }
    // Notion puts its zip in another one, sometimes in parts.
    let mut inner = names;
    inner.retain(|name| extension(name) == "zip" && !is_hidden(name));
    inner.sort();
    let mut pages: Vec<Imported> = Vec::new();
    let mut refused = Vec::new();
    for name in &inner {
        match read_inner(source, name, room) {
            Ok(more) => pages.extend(more),

            Err(error @ ImportError::LargeUnpacked) => return Err(error),
            Err(error) => refused.push((name, error)),
        }
    }
    let Some(first) = pages.first_mut() else {
        let last = refused.pop();
        return Err(last.map_or(ImportError::NoPages, |(_, error)| error));
    };
    for (name, error) in refused {
        first.left_out.push(format!("{name}: {error}"));
    }
    Ok(pages)
}

/// The pages of a zip in a zip.
fn read_inner(
    source: &mut Source,
    name: &str,
    room: &mut Room,
) -> Result<Vec<Imported>, ImportError> {
    let most = LARGEST_FILE.min(room.held as u64);
    let bytes = source.read(name, room, most).map_err(|error| match error {
        ImportError::LargeFile if most < LARGEST_FILE => ImportError::Together,
        error => error,
    });
    let bytes = bytes?.unwrap_or_default();
    // It stays in memory while it's read.
    let size = bytes.len();
    room.held -= size;
    let zip = Source::zip(Box::new(Cursor::new(bytes)));
    let pages = zip.and_then(|mut zip| {
        let names = zip.names();
        read_pages(&mut zip, names, room)
    });
    room.held += size;
    pages
}

fn read_pages(
    source: &mut Source,
    names: Vec<String>,
    room: &mut Room,
) -> Result<Vec<Imported>, ImportError> {
    let (mut pages, mut refused) = (Vec::new(), Vec::new());
    let mut files: Vec<_> = names.iter().filter(|name| is_page(name)).collect();
    files.sort_by_key(|name| name.to_lowercase());
    files.retain(|name| !is_hidden(name));
    for name in files {
        let read = source.read_text(name, room, LARGEST_TEXT);
        match read.and_then(|bytes| page(name, &bytes.ok_or(ImportError::Broken)?, room)) {
            Ok(page) => pages.push(page),
            // These hold for the whole import. Anything else is about one file.
            Err(error @ (ImportError::LargeUnpacked | ImportError::Password)) => return Err(error),
            Err(error) => refused.push((name, error)),
        }
    }
    // In a chosen folder this is the page of that folder.
    let own = match source {
        Source::Folder { root, .. } => root.file_name().map(|name| name.to_string_lossy()),
        Source::Zip { .. } => None,
    };
    for page in &mut pages {
        if is_index(&page.name)
            && page.title == stem(&page.name)
            && !page.name.contains('/')
            && let Some(own) = &own
        {
            page.title = super::short(own);
        }
    }
    let count = pages.len();
    let order = take_indexes(&mut pages);
    let has_list = pages.len() < count;
    let above = above(&mut pages);
    // Those of a folder can have come in later than what is next to it.
    let place = |page: &Page| match order.get(&page.name) {
        Some(at) => (*at, String::new()),
        None => (usize::MAX, page.name.trim_end_matches('/').to_lowercase()),
    };
    let places: Vec<_> = pages.iter().map(place).collect();
    let mut known = Known::new();
    let mut done = Vec::new();
    for page in pages {
        done.push(Some(page.finish_with(source, room, &mut known)?));
    }
    let mut below = vec![Vec::new(); done.len()];
    let mut top = Vec::new();
    for (i, above) in without_circles(above).into_iter().enumerate() {
        match above {
            Some(above) => below[above].push(i),
            None => top.push(i),
        }
    }
    for list in below.iter_mut().chain([&mut top]) {
        list.sort_by_key(|i| &places[*i]);
    }
    let mut tree = take(&top, &below, &mut done);
    let (outside, closed) = match source {
        Source::Zip { refused, .. } => (*refused, &[][..]),
        Source::Folder { closed, .. } => (0, &closed[..]),
    };
    let words = names.iter().filter(|name| extension(name) == "docx");
    let mut lost = Lost::default();
    if has_list {
        lost.line("The list of all pages, index.html");
    }
    (0..outside).for_each(|_| lost.add("file from outside the zip", "files from outside the zip"));
    words.for_each(|_| {
        lost.add(
            "Word file: choose it by itself",
            "Word files: choose them by themselves",
        )
    });
    for name in closed {
        lost.line(&format!(
            "{name}: This folder can't be opened, or it is too deep."
        ));
    }
    for (name, error) in &refused {
        lost.line(&format!("{name}: {error}"));
    }
    match tree.first_mut() {
        Some(first) => first.left_out.extend(lost.lines()),
        None => {
            return Err(refused
                .pop()
                .map_or(ImportError::NoPages, |(_, error)| error));
        }
    }
    Ok(tree)
}

fn take(at: &[usize], below: &[Vec<usize>], pages: &mut [Option<Imported>]) -> Vec<Imported> {
    let mut out = Vec::new();
    for i in at {
        if let Some(mut page) = pages[*i].take() {
            page.children = take(&below[*i], below, pages);
            out.push(page);
        }
    }
    out
}

fn folder_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The `index.html` of an export of Confluence is only a list of its pages, in the order of the tree.
/// This takes it out, and gives that order.
fn take_indexes(pages: &mut Vec<Page>) -> HashMap<String, usize> {
    let indexes: HashSet<String> = pages
        .iter()
        .filter_map(|page| target(folder_of(&page.name), page.index.as_deref()?))
        .collect();
    let is_list =
        |page: &Page| page.index.is_none() && is_index(&page.name) && indexes.contains(&page.name);
    let mut order = HashMap::new();
    for page in pages.iter().filter(|page| is_list(page)) {
        for link in &page.links {
            let next = order.len();
            let name = target(folder_of(&page.name), link).unwrap_or_default();
            order.entry(name).or_insert(next);
        }
    }
    pages.retain(|page| !is_list(page));
    order
}

fn names(pages: &[Page]) -> HashMap<&str, usize> {
    let names = pages.iter().enumerate();
    names.map(|(i, page)| (&*page.name, i)).collect()
}

/// A folder is the page with its name next to it, or the `index` or `readme` in it, or else an
/// empty page.
fn above(pages: &mut Vec<Page>) -> Vec<Option<usize>> {
    // One folder around everything says nothing.
    let mut root = pages
        .first()
        .map_or("", |page| folder_of(&page.name))
        .to_string();
    while !root.is_empty() {
        let start = format!("{root}/");
        if pages.iter().all(|page| page.name.starts_with(&start)) {
            break;
        }
        root = folder_of(&root).into();
    }
    // Which page a folder is.
    let mut folders: HashMap<String, usize> = HashMap::new();
    let path = |page: &Page| {
        let end = page.name.rfind('.').unwrap_or(page.name.len());
        page.name[..end].to_string()
    };
    for (i, page) in pages.iter().enumerate() {
        folders.entry(path(page)).or_insert(i);
    }
    for (i, page) in pages.iter().enumerate() {
        // Notion has an id behind the name of the page, and not always behind that of the folder.
        folders.entry(without_id(&path(page)).into()).or_insert(i);
    }
    for (i, page) in pages.iter().enumerate() {
        let folder = folder_of(&page.name);
        if is_index(&page.name) && folder != root {
            folders.entry(folder.into()).or_insert(i);
        }
    }
    let mut above = Vec::new();
    let mut i = 0;
    // Pages for folders come in at the end, and get a place in turn.
    while i < pages.len() {
        let is_folder = pages[i].name.ends_with('/');
        let own = pages[i].name.trim_end_matches('/').to_string();
        let mut folder = folder_of(&own).to_string();
        if !is_folder && folders.get(&folder) == Some(&i) {
            folder = folder_of(&folder).into();
        }
        above.push(if folder.len() <= root.len() {
            None
        } else if let Some(at) = folders.get(&folder) {
            Some(*at)
        } else {
            let at = pages.len();
            pages.push(Page {
                name: format!("{folder}/"),
                title: super::short(without_id(folder.rsplit('/').next().unwrap_or_default())),
                blocks: Vec::new(),
                lost: Lost::default(),
                links: Vec::new(),
                above: None,
                index: None,
            });
            folders.insert(folder, at);
            Some(at)
        });
        i += 1;
    }
    // An export of Confluence has all pages next to each other. Each names the one above it.
    let places: HashMap<&str, usize> = names(pages);
    for (above, page) in above.iter_mut().zip(pages.iter()) {
        let named = page.above.as_deref();
        let named = named.and_then(|to| target(folder_of(&page.name), to));
        let named = named.and_then(|name| places.get(&*name));
        *above = named.copied().or(*above);
    }
    above
}

/// A page that belongs to its folder.
pub(super) fn is_index(name: &str) -> bool {
    matches!(&*stem(name).to_lowercase(), "index" | "readme")
}

/// Such as `.git`, and in the archive of a Mac what belongs to the files next to it.
fn is_hidden(name: &str) -> bool {
    name.starts_with("__MACOSX/") || name.split('/').any(|part| part.starts_with('.'))
}

/// `Plan 0123456789abcdef0123456789abcdef` is the page "Plan" from Notion.
pub(super) fn without_id(name: &str) -> &str {
    let Some((start, id)) = name.rsplit_once(' ') else {
        return name;
    };
    let is_id = id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit());
    if is_id { start } else { name }
}

/// A page that is below itself, or too deep, goes to the top.
fn without_circles(mut above: Vec<Option<usize>>) -> Vec<Option<usize>> {
    for i in 0..above.len() {
        let mut seen = HashSet::from([i]);
        let mut next = above[i];
        while let Some(at) = next {
            if !seen.insert(at) || seen.len() > DEEPEST {
                above[i] = None;
                break;
            }
            next = above[at];
        }
    }
    above
}
