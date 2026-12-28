//! The files of a page or of a whole space: finding, opening and saving them, their older versions,
//! and changing them. What isn't in Confluence yet is in the same list.

use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, DragMoveEvent, Entity, ExternalPaths,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Render, Role, ScrollStrategy, SharedString, Size, Subscription, Task, WeakEntity, Window,
    actions,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    edits::is_new,
    search::fold,
    store::StoreError,
    wiki::{
        Asked, Content, FileOf, FilesOf, Life, Store, WikiEvent,
        calls::files::FileVersion,
        edits::{FileRow, Why, WikiEdit, WikiState},
    },
};

use super::{
    copy::WikiCopy,
    file_forms::{FileForm, MoveForm, ask_delete},
    keys::Keys,
    links::{How, with_shell},
    media::PageMedia,
    page::Where,
    screens::WikiScreen,
    side::Side,
    usual_keys,
};
use crate::{
    editor::{RichTextEvent, clipboard},
    new_files,
    palette::Command,
    panel::{
        attachments::{KINDS, Kind, Wish, preview, size_text},
        saving_all::{Get, SavingAll},
        when,
    },
    releases::row_after,
    screens::Screen,
    shell::{Shell, Status, thousands},
    shortcuts::{Group, LIST, Place, Shortcut},
    theme::ActiveRoles,
    ui::{Hint, chosen, name, search_icon, stay_in_view},
};

const ROW: Pixels = px(56.);
const VERSION: Pixels = px(36.);
/// Confluence gives a picture only as a whole, so a larger one has no small picture in the list.
pub(super) const MOST_FOR_PREVIEW: u64 = 10 * 1024 * 1024;
pub(super) const NOT_ALLOWED: &str = "Confluence doesn't allow you to add files here";
const NO_PAGE: &str = "Open a page first to add this";
pub(super) const DROP: &str = "Drop to add to this page";

actions!(wiki_files, [PasteFilesHere]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Files of a page",
        shortcuts: &[Shortcut {
            name: "Add what you copied to the page",
            side: Some(Side::Confluence),
            place: Place::Main,
            keys: &["secondary-v"],
            action: || Box::new(PasteFilesHere),
        }],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &PasteFilesHere, window, cx| {
            shell.paste_wiki_files(window, cx);
        }))
    },
};

impl Shell {
    /// Adds the files or the picture on the clipboard to the page that someone reads, or whose
    /// files these are.
    fn paste_wiki_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = clipboard::files(cx) else {
            return;
        };
        let list = self
            .screens
            .view()
            .and_then(|it| it.downcast::<FilesPage>().ok());
        let list = list.filter(|_| !self.side_has_keyboard(window, cx));
        if let Some(list) = list {
            return list.update(cx, |list, cx| list.add(files, window, cx));
        }
        match self.read_page(window, cx) {
            Some(page) if page.read(cx).may_add_files() => {
                let id = page.read(cx).id;
                self.add_wiki_files(id, files, window, cx);
            }
            Some(page) if page.read(cx).editor.is_some() => {
                self.inform("Click in the text first to add this there".into(), cx);
            }
            Some(_) => self.inform(NOT_ALLOWED.into(), cx),
            None => self.inform(NO_PAGE.into(), cx),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Newest,
    Name,
    Largest,
    Person,
}

impl Sort {
    const ALL: [Sort; 4] = [Sort::Newest, Sort::Name, Sort::Largest, Sort::Person];

    fn name(self) -> &'static str {
        match self {
            Sort::Newest => "Last changed",
            Sort::Name => "Name",
            Sort::Largest => "Size",
            Sort::Person => "Changed by",
        }
    }
}

/// The older versions of a file that someone looks at.
enum Versions {
    Asking,
    Here(Vec<FileVersion>),
    Failed(SharedString),
}

impl Versions {
    /// Those before the one that the file has now, with where they are in the list.
    fn before(&self, now: u64) -> impl Iterator<Item = (usize, &FileVersion)> {
        let all = match self {
            Versions::Here(all) => &all[..],
            _ => &[],
        };
        let all = all.iter().enumerate();
        all.filter(move |(_, it)| it.version.number < now)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    /// Where it is in the rows.
    File(usize),
    /// An older version of that one.
    Version(usize, usize),
    /// What there is to say in the place of those.
    Said(usize),
}

/// What the copy says.
struct Here {
    /// Of the page or space.
    title: SharedString,
    space: Option<(u64, String)>,
    page: Option<Content>,
    rows: Vec<FileRow>,
    /// Of all of them, in order.
    labels: Vec<String>,
    /// By account id.
    names: HashMap<String, SharedString>,
    /// The titles of the pages in a list of a space.
    titles: HashMap<u64, SharedString>,
    is_whole: bool,
}

impl Here {
    /// `None` when the page or space isn't in the copy.
    fn read(store: &Store, of: FilesOf) -> Result<Option<Here>, StoreError> {
        let (mut titles, mut page) = (HashMap::new(), None);
        let (title, space) = match of {
            FilesOf::Page(id) => {
                let Some(content) = store.content(id)? else {
                    return Ok(None);
                };
                let title = match content.title.is_empty() {
                    true => "Page without a title".into(),
                    false => content.title.clone(),
                };
                let space = content.space;
                page = Some(content);
                (title, store.space(space)?)
            }
            FilesOf::Space(id) => {
                let Some(space) = store.space(id)? else {
                    return Ok(None);
                };
                (space.name.clone(), Some(space))
            }
        };
        let rows = store.file_rows(of)?;
        if let FilesOf::Space(_) = of {
            for row in &rows {
                if !titles.contains_key(&row.file.page)
                    && let Some(content) = store.content(row.file.page)?
                {
                    titles.insert(row.file.page, content.title.into());
                }
            }
        }
        let labels: BTreeSet<&String> = rows.iter().flat_map(|it| &it.labels).collect();
        let labels = labels.into_iter().cloned().collect();
        let names = store.people()?.into_iter();
        Ok(Some(Here {
            title: title.into(),
            space: space.map(|it| (it.id, it.key)),
            page,
            rows,
            labels,
            names: names.map(|(id, name)| (id, name.into())).collect(),
            titles,
            is_whole: store.files_complete()?,
        }))
    }
}

/// Whether this person may add files there. Also when Jirst doesn't know yet, and then Confluence
/// can refuse it.
pub(super) fn may_add(page: &Content) -> bool {
    let all = page.operations.as_ref();
    matches!(page.status, Life::Current | Life::Draft)
        && all.is_none_or(|it| it.iter().any(|it| it == "create attachment"))
}

pub struct FilesPage {
    of: FilesOf,
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    media: Entity<PageMedia>,
    /// `None` until the copy was read.
    here: Option<Result<Option<Here>, SharedString>>,
    lines: Vec<Line>,
    heights: Rc<Vec<Size<Pixels>>>,
    search: Entity<InputState>,
    kind: Option<Kind>,
    label: Option<String>,
    sort: Sort,
    /// By the id of the file.
    versions: HashMap<String, Versions>,
    cursor: usize,
    /// What that is about, so the keyboard stays with it when others come and go.
    at: Option<String>,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    /// Where the row with the cursor is, for its menu.
    below: Rc<Cell<Point<Pixels>>>,
    /// How far the file is that goes out now, by its edit.
    uploading: Option<(i64, u8)>,
    saving: Option<Entity<SavingAll>>,
    files_over: bool,
    /// The labels came, or couldn't.
    asked_labels: bool,
    /// They didn't come, so files can have labels that nobody sees.
    no_labels: bool,
    reading: Option<Task<()>>,
    reads_again: bool,
    _following: [Subscription; 2],
}

impl Focusable for FilesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesPage {
    pub fn new(
        of: FilesOf,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<FilesPage> {
        let (weak, copy) = (cx.weak_entity(), shell.wiki.copy.clone());
        let ask = shell.sync.as_ref().and_then(|it| it.wiki());
        let ask = ask.map(|it| it.ask());
        let page = match of {
            FilesOf::Page(page) => page,
            FilesOf::Space(_) => 0,
        };
        let media = PageMedia::new(page, &copy, shell.session(), shell.copy.reader(), weak, ask);
        let shell = cx.weak_entity();
        cx.new(|cx| {
            let media = cx.new(|cx: &mut Context<PageMedia>| {
                let gone = |media: &mut PageMedia, cx: &mut App| media.take_back_all(cx);
                cx.on_release(gone).detach();
                media
            });
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search files"));
            let following = [
                cx.subscribe(&search, |this: &mut FilesPage, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.arrange(cx);
                    }
                }),
                cx.observe(&media, |_, _, cx| cx.notify()),
            ];
            let mut page = FilesPage {
                of,
                shell,
                copy,
                media,
                here: None,
                lines: Vec::new(),
                heights: Rc::default(),
                search,
                kind: None,
                label: None,
                sort: Sort::Newest,
                versions: HashMap::new(),
                cursor: 0,
                at: None,
                focus: cx.focus_handle().tab_stop(true),
                scroll: VirtualListScrollHandle::new(),
                below: Rc::default(),
                uploading: None,
                saving: None,
                files_over: false,
                asked_labels: false,
                no_labels: false,
                reading: None,
                reads_again: false,
                _following: following,
            };
            page.read(cx);
            page
        })
    }

    #[cfg(test)]
    pub(super) fn media(&self) -> Entity<PageMedia> {
        self.media.clone()
    }

    /// The page, when it isn't about a space.
    pub(super) fn page(&self) -> Option<u64> {
        match self.of {
            FilesOf::Page(page) => Some(page),
            FilesOf::Space(_) => None,
        }
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Uploading { edit, percent } => {
                self.uploading = Some((*edit, *percent));
                return cx.notify();
            }
            WikiEvent::Made { was, id } if self.of == FilesOf::Page(*was) => {
                self.of = FilesOf::Page(*id);
            }
            WikiEvent::Gone(gone) => {
                self.media
                    .update(cx, |media, cx| media.others_gone(gone, cx));
            }
            WikiEvent::Changed(_)
            | WikiEvent::Edits
            | WikiEvent::Made { .. }
            | WikiEvent::Spaces
            | WikiEvent::People => {}
            _ => return,
        }
        self.read(cx);
    }

    /// Someone comes back to it.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.asked_labels = false;
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        let of = self.of;
        let reading = self.copy.read_soon(move |store| Here::read(store, of), cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let here = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match here {
                    Ok(here) => this.here = Some(Ok(here.flatten())),
                    // What shows stays when it can't be read now.
                    Err(error) if !matches!(this.here, Some(Ok(_))) => {
                        this.here = Some(Err(error.to_string().into()));
                    }
                    Err(_) => {}
                }
                this.arrange(cx);
                // Pictures that didn't come can come now.
                this.media.update(cx, |media, cx| media.try_again(cx));
                this.ask_labels(cx);
                this.ask_newer_versions(cx);
                if std::mem::take(&mut this.reads_again) {
                    this.read(cx);
                }
            });
        }));
    }

    /// Labels don't come with the files, so whoever opens these gets them.
    fn ask_labels(&mut self, cx: &mut Context<Self>) {
        let Some(here) = self.known() else { return };
        let of = match (self.of, &here.space) {
            (FilesOf::Page(page), _) if is_new(page) => return,
            (FilesOf::Page(page), _) => Ok(page),
            (FilesOf::Space(_), Some((_, key))) => Err(key.clone()),
            (FilesOf::Space(_), None) => return,
        };
        if std::mem::replace(&mut self.asked_labels, true) {
            return;
        }
        let Some(ask) = self.media.read(cx).ask.clone() else {
            self.no_labels = true;
            return;
        };
        let asking = cx.background_spawn(async move {
            let of = of.as_ref().map(|it| *it).map_err(|it| &**it);
            ask.labels(of)
        });
        cx.spawn(async move |this, cx| {
            let labels = asking.await;
            let _ = this.update(cx, |this, cx| {
                this.no_labels = labels.is_err();
                cx.notify();
            });
            let Ok(labels) = labels else { return };
            let writing = this.update(cx, |this, cx| {
                let act = move |store: &mut Store| store.put_file_labels(&labels, Utc::now());
                this.copy.write(act, cx)
            });
            if let Ok(writing) = writing {
                writing.await;
                let _ = this.update(cx, |this, cx| this.read(cx));
            }
        })
        .detach();
    }

    fn known(&self) -> Option<&Here> {
        self.here.as_ref()?.as_ref().ok()?.as_ref()
    }

    fn row(&self, at: usize) -> Option<&FileRow> {
        self.known()?.rows.get(at)
    }

    /// The row that a line is about.
    fn row_of(&self, line: Line) -> Option<&FileRow> {
        let (Line::File(at) | Line::Version(at, _) | Line::Said(at)) = line;
        self.row(at)
    }

    fn older(&self, line: Line) -> Option<&FileVersion> {
        let Line::Version(_, at) = line else {
            return None;
        };
        match self.versions.get(&self.row_of(line)?.file.id)? {
            Versions::Here(all) => all.get(at),
            _ => None,
        }
    }

    /// The same for the same thing, and what the file of a line is called for its picture.
    fn key(&self, line: Line) -> Option<String> {
        let id = &self.row_of(line)?.file.id;
        Some(match line {
            Line::File(_) => id.clone(),
            Line::Version(..) => format!("{id} {}", self.older(line)?.version.number),
            Line::Said(_) => format!("{id} said"),
        })
    }

    fn person(&self, by: &Option<String>) -> SharedString {
        let names = self.known().map(|it| &it.names);
        let by = by.as_ref().and_then(|it| names?.get(it));
        by.cloned().unwrap_or("Someone".into())
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let typed = fold(self.search.read(cx).value().trim());
        let words: Vec<&str> = typed.split_whitespace().collect();
        let Some(here) = self.known() else {
            self.lines.clear();
            return cx.notify();
        };
        let fits = |it: &FileRow| {
            let name = fold(&it.file.name);
            words.iter().all(|word| name.contains(word))
                && self.kind.is_none_or(|kind| kind == kind_of(&it.file))
                && self
                    .label
                    .as_ref()
                    .is_none_or(|it_is| it.labels.contains(it_is))
        };
        let all = here.rows.iter().enumerate();
        let mut shown: Vec<(usize, &FileRow)> = all.filter(|(_, it)| fits(it)).collect();
        shown.sort_by_cached_key(|(_, it)| (fold(&it.file.name), it.file.id.clone()));
        match self.sort {
            Sort::Name => {}
            Sort::Newest => shown.sort_by_key(|(_, it)| std::cmp::Reverse(it.file.version.at)),
            Sort::Largest => shown.sort_by_key(|(_, it)| std::cmp::Reverse(it.file.about.size)),
            Sort::Person => {
                shown.sort_by_cached_key(|(_, it)| self.person(&it.file.about.by).to_lowercase());
            }
        }
        let mut lines = Vec::new();
        for (at, it) in shown {
            lines.push(Line::File(at));
            match self.versions.get(&it.file.id) {
                None => {}
                Some(versions) => {
                    let older = versions.before(it.file.version.number);
                    let older: Vec<_> =
                        older.map(|(number, _)| Line::Version(at, number)).collect();
                    match older.is_empty() {
                        true => lines.push(Line::Said(at)),
                        false => lines.extend(older),
                    }
                }
            }
        }
        let files = here.rows.iter().filter(|it| !it.is_new()).map(|it| {
            // While it moves, Confluence still has it on the old page.
            let file = FileOf {
                page: it.on,
                ..it.file.clone()
            };
            (it.file.id.clone(), file)
        });
        let mut files: Vec<(String, FileOf)> = files.collect();
        let mut older = Vec::new();
        for (id, file) in &files {
            if let Some(versions) = self.versions.get(id) {
                older.extend(versions.before(file.version.number).map(|(_, it)| {
                    let mut file = file.clone();
                    (file.version, file.about.size) = (it.version, None);
                    (format!("{id} {}", it.version.number), file)
                }));
            }
        }
        files.extend(older);
        let heights = lines.iter().map(|it| match it {
            Line::File(_) => size(px(0.), ROW),
            _ => size(px(0.), VERSION),
        });
        self.heights = Rc::new(heights.collect());
        self.lines = lines;
        self.media.update(cx, |media, _| media.show(files));
        let same = self.at.as_ref().and_then(|at| {
            let mut all = self.lines.iter();
            all.position(|it| self.key(*it).as_ref() == Some(at))
        });
        let last = self.lines.len().saturating_sub(1);
        self.cursor = same.unwrap_or(self.cursor).min(last);
        self.at = self.lines.get(self.cursor).and_then(|it| self.key(*it));
        cx.notify();
    }

    fn go_to(&mut self, to: usize, cx: &mut Context<Self>) {
        self.cursor = to;
        self.at = self.lines.get(to).and_then(|it| self.key(*it));
        cx.notify();
    }

    // What someone does.

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.lines.get(self.cursor).copied() else {
            return;
        };
        if let Some(to) = row_after(self.cursor, self.lines.len(), event) {
            cx.stop_propagation();
            self.go_to(to, cx);
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            return self.focus.focus(window, cx);
        }
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        if !self.focus.is_focused(window) {
            return;
        }
        if key == "menu" || key == "f10" && held.shift {
            cx.stop_propagation();
            return self.open_menu(line, self.below.get(), window, cx);
        }
        if held.modified() {
            return;
        }
        match (key, line) {
            ("right", Line::File(at)) => self.set_versions(at, true, cx),
            ("left", Line::File(at) | Line::Version(at, _) | Line::Said(at)) => {
                self.set_versions(at, false, cx);
            }
            ("delete", Line::File(_)) => self.delete(line, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Why nobody can add files here.
    fn why_not(&self) -> Option<&'static str> {
        if self.page().is_none() {
            return Some(NO_PAGE);
        }
        match self.known().and_then(|it| it.page.as_ref()) {
            Some(page) => (!may_add(page)).then_some(NOT_ALLOWED),
            None => Some("Jirst can't add files to this page now"),
        }
    }

    fn add(&mut self, files: RichTextEvent, window: &mut Window, cx: &mut Context<Self>) {
        let why = self.why_not();
        let page = self.page().unwrap_or_default();
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| match why {
            Some(why) => shell.inform(why.into(), cx),
            None => shell.add_wiki_files(page, files, window, cx),
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page() else { return };
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.choose_wiki_files(page, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn open(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(key), Some(row)) = (self.key(line), self.row_of(line)) else {
            return;
        };
        if let Line::Said(at) = line {
            return self.ask_versions(at, cx);
        }
        if row.is_new() {
            let act = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                shell.inform("This file isn't in Confluence yet".into(), cx);
            };
            return with_shell(&self.shell, act, window, cx);
        }
        let all = self.lines.iter().filter(|it| matches!(it, Line::File(_)));
        let around: Vec<String> = match line {
            Line::File(_) => all.filter_map(|it| self.key(*it)).collect(),
            _ => Vec::new(),
        };
        self.media.update(cx, |media, cx| {
            media.open_shown(&key, &around, window, cx);
        });
    }

    fn save(&mut self, line: Line, cx: &mut Context<Self>) {
        if let Some(key) = self.key(line) {
            self.media
                .update(cx, |media, cx| media.transfer(&key, Wish::Save, true, cx));
        }
    }

    /// Saves what the list shows in a new folder in Downloads.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        let is_busy = self.saving.as_ref().is_some_and(|it| it.read(cx).is_busy());
        let Some(here) = self.known().filter(|_| !is_busy) else {
            return;
        };
        let media = self.media.read(cx);
        let lines = self.lines.iter().filter(|it| matches!(it, Line::File(_)));
        let rows = lines.filter_map(|it| self.row_of(*it));
        let all = rows.filter(|it| !it.is_new()).map(|it| {
            let file = FileOf {
                page: it.on,
                ..it.file.clone()
            };
            let reading = media.reading(file);
            let get: Get = Box::new(move |_| reading);
            (it.file.name.clone().into(), get)
        });
        let (title, all) = (here.title.clone(), all.collect());
        let downloads = media.downloads.clone();
        let saving = SavingAll::start(&title, downloads, all, cx);
        cx.observe(&saving, |_, _, cx| cx.notify()).detach();
        self.saving = Some(saving);
        cx.notify();
    }

    fn set_versions(&mut self, at: usize, on: bool, cx: &mut Context<Self>) {
        let Some(row) = self.row(at) else { return };
        let id = row.file.id.clone();
        if on && !row.is_new() && !self.versions.contains_key(&id) {
            return self.ask_versions(at, cx);
        }
        if !on && self.versions.remove(&id).is_some() {
            self.at = Some(id);
            self.arrange(cx);
            // Its file can be above what is in view.
            self.scroll
                .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        }
    }

    /// A file got a new version while its older ones are open.
    fn ask_newer_versions(&mut self, cx: &mut Context<Self>) {
        let Some(here) = self.known() else { return };
        let rows = here.rows.iter().enumerate();
        let old = rows.filter(|(_, it)| match self.versions.get(&it.file.id) {
            Some(Versions::Here(all)) => {
                let newest = all.iter().map(|it| it.version.number).max();
                newest < Some(it.file.version.number)
            }
            _ => false,
        });
        let old: Vec<usize> = old.map(|it| it.0).collect();
        for at in old {
            self.ask_versions(at, cx);
        }
    }

    fn ask_versions(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(row) = self.row(at) else { return };
        let id = row.file.id.clone();
        // What shows stays until there is something newer.
        if !matches!(self.versions.get(&id), Some(Versions::Here(_))) {
            self.versions.insert(id.clone(), Versions::Asking);
            self.arrange(cx);
        }
        let ask = self.media.read(cx).ask.clone();
        let of = id.clone();
        let asking = cx.background_spawn(async move { ask.ok_or(Asked::Offline)?.versions(&of) });
        cx.spawn(async move |this, cx| {
            let answer: Result<Vec<FileVersion>, Asked> = asking.await;
            let _ = this.update(cx, |this, cx| {
                // Closed by now.
                if let Some(now) = this.versions.get_mut(&id) {
                    if answer.is_err() && matches!(now, Versions::Here(_)) {
                        return;
                    }
                    *now = match answer {
                        Ok(all) => Versions::Here(all),
                        Err(Asked::Offline) => {
                            Versions::Failed("The older versions need a connection".into())
                        }
                        Err(why) => Versions::Failed(why.to_string().into()),
                    };
                    this.arrange(cx);
                }
            });
        })
        .detach();
    }

    fn delete(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row_of(line) else { return };
        match row.is_new() {
            true => {
                let all = row.edits.iter().map(|it| it.id).collect();
                self.answer(all, false, window, cx);
            }
            false => ask_delete(row, &self.copy, &self.shell, window, cx),
        }
    }

    /// "Try again" for an edit, or taking it back.
    fn answer(&mut self, all: Vec<i64>, again: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The button goes away.
        self.focus.focus(window, cx);
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            let act = move |store: &mut Store| {
                for id in all {
                    match again {
                        true => store.retry(id)?,
                        false => {
                            if let Err(why) = store.drop_edit(id)? {
                                return Ok(Err(why));
                            }
                        }
                    }
                }
                Ok(Ok(()))
            };
            shell.change_wiki_files(
                act,
                |shell, done, cx| {
                    if let Err(why) = done {
                        shell.inform(why.to_string(), cx);
                    }
                },
                cx,
            );
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn open_menu(
        &mut self,
        line: Line,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.row_of(line).cloned() else {
            return;
        };
        if let Some(place) = self.lines.iter().position(|it| *it == line) {
            self.go_to(place, cx);
        }
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        let label = match self.older(line) {
            Some(it) => format!(
                "Actions for version {} of {}",
                it.version.number, row.file.name
            ),
            None => format!("Actions for {}", row.file.name),
        };
        let has_versions = self.versions.contains_key(&row.file.id);
        let in_space = self.page().is_none();
        type Act = fn(&mut FilesPage, Line, &mut Window, &mut Context<FilesPage>);
        let open: (&str, IconName, Act) = ("Open", IconName::Eye, FilesPage::open);
        let save: (&str, IconName, Act) = ("Download", IconName::Download, |it, line, _, cx| {
            it.save(line, cx);
        });
        let mut all: Vec<(&str, IconName, Act)> = Vec::new();
        let mut last: Option<(&str, IconName, Act)> = None;
        match line {
            Line::Said(_) => return,
            Line::Version(..) => all.extend([open, save]),
            Line::File(_) if row.is_new() => {
                let is_here = row.edits[0].state != WikiState::Sending;
                if is_here {
                    let name = match row.is_gone {
                        true => "Discard",
                        false => "Don't add this file",
                    };
                    all.push((name, IconName::X, FilesPage::delete));
                }
            }
            Line::File(_) => {
                all.extend([open, save]);
                all.push(match has_versions {
                    true => ("Hide older versions", IconName::Clock, |it, line, _, cx| {
                        if let Line::File(at) = line {
                            it.set_versions(at, false, cx);
                        }
                    }),
                    false => ("Show older versions", IconName::Clock, |it, line, _, cx| {
                        if let Line::File(at) = line {
                            it.set_versions(at, true, cx);
                        }
                    }),
                });
                all.push((
                    "Add a new version",
                    IconName::Upload,
                    |it, line, window, cx| {
                        let Some(file) = it.row_of(line).map(|it| it.file.clone()) else {
                            return;
                        };
                        let act = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
                            shell.choose_wiki_version(file, cx);
                        };
                        with_shell(&it.shell, act, window, cx);
                    },
                ));
                all.push(("Properties", IconName::Pencil, |it, line, window, cx| {
                    if let Some(row) = it.row_of(line).cloned() {
                        let (copy, shell) = (it.copy.clone(), it.shell.clone());
                        FileForm::open(row, copy, shell, window, cx);
                    }
                }));
                all.push((
                    "Move to another page",
                    IconName::ArrowRight,
                    |it, line, window, cx| {
                        if let Some(row) = it.row_of(line).cloned() {
                            let (copy, shell) = (it.copy.clone(), it.shell.clone());
                            MoveForm::open(row, copy, shell, window, cx);
                        }
                    },
                ));
                if in_space {
                    all.push((
                        "Open its page",
                        IconName::FileText,
                        |it, line, window, cx| {
                            if let Some(page) = it.row_of(line).map(|it| it.file.page) {
                                it.open_page(page, window, cx);
                            }
                        },
                    ));
                }
                last = Some(("Delete", IconName::Trash, FilesPage::delete));
            }
        }
        if all.is_empty() {
            return;
        }
        let this = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label(label).min_w(px(180.));
            let item = |(name, icon, act): (&'static str, IconName, Act)| {
                let this = this.clone();
                let item = PopupMenuItem::new(name).icon(icon);
                item.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| act(this, line, window, cx));
                })
            };
            let menu = all.into_iter().fold(menu, |menu, it| menu.item(item(it)));
            match last {
                Some(last) => menu.separator().item(item(last)),
                None => menu,
            }
        });
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_menu_at(at, menu, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    fn open_page(&self, page: u64, window: &mut Window, cx: &mut Context<Self>) {
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.open_content(page, None, How::Here, Where::Main, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }

    // How it looks.

    /// What Confluence doesn't have yet, in words, and whether something is wrong.
    fn state(&self, row: &FileRow, cx: &App) -> Option<(SharedString, bool)> {
        let edit = row.edits.iter().find(|it| is_stopped(it));
        let edit = edit.or_else(|| row.edits.iter().find(|it| it.state == WikiState::Sending));
        let edit = edit.or(row.edits.first())?;
        let shell = self.shell.upgrade();
        let is_offline = shell.is_some_and(|it| matches!(it.read(cx).status, Status::Offline));
        let is_file = edit.step == "page file";
        let is_draft = is_new(edit.content);
        Some(match &edit.state {
            WikiState::Refused(why) => {
                let name = edit.data["name"].as_str();
                let text = match (why, name) {
                    // The row has the name that it has now.
                    (Why::FileTaken, Some(name)) => {
                        format!("The page has another file called {name}")
                    }
                    _ => why.to_string(),
                };
                (text.into(), true)
            }
            WikiState::Unsure | WikiState::Conflict | WikiState::Asks => (
                "Jirst can't see whether this arrived in Confluence".into(),
                true,
            ),
            _ if row.is_held => (
                "Waits for another change of its page, which needs a look".into(),
                true,
            ),
            _ if is_draft => ("Goes along when you publish this page".into(), false),
            _ if is_offline => ("Waiting for a connection".into(), false),
            WikiState::Sending if is_file => match self.uploading {
                Some((id, percent)) if id == edit.id => {
                    (format!("Uploading {percent}%").into(), false)
                }
                _ => ("Uploading…".into(), false),
            },
            _ if is_file => ("Waiting to upload".into(), false),
            _ => ("Saving…".into(), false),
        })
    }

    fn about(&self, row: &FileRow, now: DateTime<Utc>) -> String {
        let file = &row.file;
        let title = self.known().and_then(|it| it.titles.get(&file.page));
        let mut all: Vec<String> = title.map(|it| it.to_string()).into_iter().collect();
        all.extend(file.about.size.map(size_text));
        if !row.is_new() {
            all.push(format!(
                "{}, {}",
                self.person(&file.about.by),
                when(file.version.at, now)
            ));
            if file.version.number > 1 {
                all.push(format!("version {}", file.version.number));
            }
        }
        all.extend((!row.labels.is_empty()).then(|| row.labels.join(", ")));
        let comment = file.about.comment.trim();
        all.extend((!comment.is_empty()).then(|| comment.to_string()));
        all.join(" · ")
    }

    fn line(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = *self.lines.get(at)?;
        let row = self.row_of(line)?;
        let roles = cx.roles();
        let has_cursor = at == self.cursor;
        let (now, title) = (Utc::now(), SharedString::from(row.file.name.clone()));
        let (mut texts, mut said, mut look) = (v_flex(), title.to_string(), None);
        let mut buttons = Vec::new();
        let small = |text: SharedString, is_wrong: bool| {
            div()
                .max_w_full()
                .text_xs()
                // Otherwise it cuts the tails of letters.
                .line_height(px(16.))
                .text_color(match is_wrong {
                    true => roles.danger,
                    false => roles.text_muted,
                })
                .child(name("about", text))
        };
        match line {
            Line::File(_) => {
                let state = self.state(row, cx);
                let (about, is_wrong) = state.unwrap_or((self.about(row, now).into(), false));
                said = format!("{said}, {about}");
                texts = texts
                    .child(div().text_sm().child(name("name", title.clone())))
                    .child(small(about, is_wrong));
                let is_picture = kind_of(&row.file) == Kind::Image;
                let is_small = row.file.about.size.is_none_or(|it| it <= MOST_FOR_PREVIEW);
                let picture = match is_picture && is_small && !row.is_new() {
                    true => self.media.read(cx).look(&row.file.id),
                    false => crate::panel::rich_text::Picture::File(None),
                };
                look = Some(preview(&picture, is_picture, cx).size_10());
                if let Some(edit) = row.edits.iter().find(|it| is_stopped(it)) {
                    buttons = self.answers(edit, &title, has_cursor, cx);
                }
            }
            Line::Version(..) => {
                let it = self.older(line)?;
                let (by, ago) = (self.person(&it.by), when(it.version.at, now));
                let mut text = format!("Version {} by {by}, {ago}", it.version.number);
                if !it.comment.trim().is_empty() {
                    text = format!("{text} · {}", it.comment.trim());
                }
                said = format!("{title}, {text}");
                texts = texts.child(small(text.into(), false));
            }
            Line::Said(_) => {
                let (text, is_wrong) = match self.versions.get(&row.file.id)? {
                    Versions::Asking => ("Getting the older versions…".into(), false),
                    Versions::Failed(why) => (format!("{why}. Try again").into(), true),
                    Versions::Here(_) => ("There are no older versions".into(), false),
                };
                said = format!("{title}, {text}");
                texts = texts.child(small(text, is_wrong));
            }
        }
        let is_old = !matches!(line, Line::File(_));
        let open = Button::new(("file-row", at))
            .ghost()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_2()
            .justify_start()
            .tab_stop(has_cursor)
            .when(has_cursor, |it| it.track_focus(&self.focus))
            .accessibility_label(said)
            .child(
                h_flex()
                    .size_full()
                    .gap_2p5()
                    // Below the name of its file.
                    .when(is_old, |it| it.pl(px(50.)))
                    .children(look)
                    .child(texts.flex_1().min_w_0().items_start()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go_to(at, cx);
                this.open(line, window, cx);
            }));
        let is_open = self.versions.contains_key(&row.file.id);
        let has_versions = !is_old && !row.is_new() && (is_open || row.file.version.number > 1);
        let open = open.when(has_versions, |it| it.aria_expanded(is_open));
        let fold = has_versions.then(|| {
            let (label, icon) = match is_open {
                true => ("Hide older versions", IconName::ChevronDown),
                false => ("Show older versions", IconName::ChevronRight),
            };
            Button::new(("file-versions", at))
                .ghost()
                .small()
                // The arrows do it for the keyboard.
                .tab_stop(false)
                .icon(Icon::new(icon).text_color(roles.text_muted))
                .accessibility_label(format!("{label} of {title}"))
                .tooltip(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to(at, cx);
                    if let Line::File(row) = line {
                        this.set_versions(row, !is_open, cx);
                    }
                }))
        });
        let what = match line {
            Line::Version(..) => match self.older(line) {
                Some(it) => format!("version {} of {title}", it.version.number),
                None => title.to_string(),
            },
            _ => title.to_string(),
        };
        let has_menu = !matches!(line, Line::Said(_));
        let more = has_menu.then(|| {
            Button::new(("file-more", at))
                .ghost()
                .small()
                .tab_stop(has_cursor)
                .icon(Icon::new(IconName::Ellipsis).text_color(roles.text_muted))
                .accessibility_label(format!("More actions for {what}"))
                .tooltip("More actions")
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let at = match event.position() {
                        // From a key it has no place.
                        it if it == Point::default() => this.below.get(),
                        it => it,
                    };
                    this.open_menu(line, at, window, cx);
                }))
        });
        let below = has_cursor.then(|| self.below.clone());
        let id = SharedString::from(self.key(line)?);
        let line_of = h_flex()
            .id(id)
            .role(Role::ListItem)
            .aria_position_in_set(at)
            .w_full()
            .h(match is_old {
                true => VERSION,
                false => ROW,
            })
            .py_0p5()
            .gap_1()
            .when_some(below, |it, below| {
                it.on_prepaint(move |bounds: Bounds<Pixels>, _, _| {
                    let place = bounds.bottom_left();
                    below.set(Point::new(place.x + px(60.), place.y - px(8.)));
                })
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(line, event.position, window, cx);
                }),
            )
            .child(open)
            .children(buttons)
            .children(fold)
            .children(more);
        Some(line_of.into_any_element())
    }

    /// For a change that someone has to look at.
    fn answers(
        &self,
        edit: &WikiEdit,
        title: &SharedString,
        has_cursor: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = edit.id;
        let is_version = edit.step == "page file" && !edit.data["version_of"].is_null();
        let again = match edit.state {
            WikiState::Refused(Why::FileGone) if is_version => Some("Add as a new file"),
            // It would only fail again.
            WikiState::Refused(Why::Unreadable | Why::FileGone | Why::FileChanged) => None,
            _ => Some("Try again"),
        };
        let button =
            |key: &'static str, label: &'static str, again: bool, cx: &mut Context<Self>| {
                Button::new((key, id as usize))
                    .small()
                    .flex_shrink_0()
                    .tab_stop(has_cursor)
                    .label(label)
                    .accessibility_label(format!("{label}: {title}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.answer(vec![id], again, window, cx);
                    }))
                    .into_any_element()
            };
        let again = again.map(|label| button("file-again", label, true, cx));
        let mut all: Vec<AnyElement> = again.into_iter().collect();
        all.push(button("file-discard", "Discard", false, cx));
        all
    }

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let here = self.known();
        let title = here.map(|it| it.title.clone()).unwrap_or_default();
        let space = here.and_then(|it| it.space.as_ref()).map(|it| it.0);
        let back = here.map(|_| {
            let page = self.page();
            Button::new("files-of")
                .ghost()
                .small()
                .min_w_0()
                .max_w(px(360.))
                .icon(match page {
                    Some(_) => IconName::ArrowLeft,
                    None => IconName::Folder,
                })
                .accessibility_label(format!("Open {title}"))
                .child(div().min_w_0().child(name("files-of-name", title.clone())))
                .on_click(cx.listener(move |this, _, window, cx| match (page, space) {
                    (Some(page), _) => this.open_page(page, window, cx),
                    (None, Some(space)) => {
                        let screen = WikiScreen::Space {
                            space: space.to_string(),
                        };
                        let act = move |shell: &mut Shell,
                                        window: &mut Window,
                                        cx: &mut Context<Shell>| {
                            shell.go(Screen::Wiki(screen), window, cx);
                        };
                        with_shell(&this.shell, act, window, cx);
                    }
                    _ => {}
                }))
        });
        let shown = self.lines.iter().filter(|it| matches!(it, Line::File(_)));
        let shown = shown.count();
        let count = here.map(|it| {
            let all = thousands(it.rows.len() as u64);
            let text = match it.rows.len() {
                1 => "1 file".to_string(),
                count if count == shown => format!("{all} files"),
                _ => format!("{} of {all} files", thousands(shown as u64)),
            };
            match it.is_whole {
                true => text,
                false => format!("{text} so far"),
            }
        });
        let count = count.map(|it| LiveRegion::new("files-count", it));
        let why = self.why_not();
        let add = self.page().map(|_| {
            Button::new("add-files")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label("Add files")
                .disabled(why.is_some())
                .tooltip(why.unwrap_or("Choose files. You can also drag or paste them here"))
                .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)))
        });
        let mut shown = self.lines.iter().filter_map(|it| self.row_of(*it));
        let can_save = shown.any(|it| !it.is_new());
        let is_busy = self.saving.as_ref().is_some_and(|it| it.read(cx).is_busy());
        let save = Button::new("save-files")
            .small()
            .icon(IconName::Download)
            .label("Save all")
            .disabled(!can_save || is_busy)
            .tooltip(match (is_busy, can_save) {
                (true, _) => "It is saving already",
                (_, false) => "There is nothing to save in the list",
                _ => "Save what the list shows in a new folder in Downloads",
            })
            .on_click(cx.listener(|this, _, _, cx| this.save_all(cx)));
        h_flex()
            .flex_shrink_0()
            .px_4()
            .pt_1()
            .gap_2()
            .children(back)
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .children(count),
            )
            .child(div().flex_1())
            .child(save)
            .children(add)
            .into_any_element()
    }

    fn tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let search = Input::new(&self.search)
            .cleanable(true)
            .prefix(search_icon(cx))
            .aria_label("Search files");
        let kinds = KINDS.map(|(label, kind)| {
            let is_on = self.kind == kind;
            let button = Button::new(SharedString::from(format!("files-{label}")))
                .ghost()
                .small()
                .label(label);
            chosen(button.toggled(is_on), is_on, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.kind = kind;
                this.arrange(cx);
            }))
        });
        let mut labels = self.known().map(|it| it.labels.clone()).unwrap_or_default();
        // The chosen one stays, also when no file has it any more.
        labels.extend(self.label.clone().filter(|it| !labels.contains(it)));
        let no_labels = (labels.is_empty() && self.no_labels).then(|| {
            Button::new("no-labels")
                .small()
                .icon(IconName::Tag)
                .label("Labels")
                .disabled(true)
                .tooltip("Jirst can't get the labels now. Open this list again to try it")
        });
        let by_label = (!labels.is_empty()).then(|| {
            let (this, on) = (cx.weak_entity(), self.label.clone());
            let text = on.clone().unwrap_or("All labels".into());
            Button::new("files-label")
                .small()
                .max_w(px(220.))
                .icon(IconName::Tag)
                .dropdown_caret(true)
                .accessibility_label(format!("Label: {text}"))
                .child(div().min_w_0().truncate().child(text))
                .dropdown_menu(move |menu, _, _| {
                    let all = labels.iter().cloned().map(Some);
                    let all = std::iter::once(None).chain(all);
                    all.fold(menu.scrollable(true), |menu, label| {
                        let this = this.clone();
                        let text = label.clone().unwrap_or("All labels".into());
                        let item = PopupMenuItem::new(text).checked(label == on);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.label = label.clone();
                                this.arrange(cx);
                            });
                        }))
                    })
                })
        });
        let (this, sort) = (cx.weak_entity(), self.sort);
        let sorts = Button::new("files-sort")
            .small()
            .icon(IconName::ArrowDownWideNarrow)
            .label(sort.name())
            .dropdown_caret(true)
            .accessibility_label(format!("Sorted by: {}", sort.name()))
            .hint("Sort")
            .dropdown_menu(move |menu, _, _| {
                Sort::ALL.into_iter().fold(menu, |menu, it| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(it.name()).checked(it == sort);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.sort = it;
                            this.arrange(cx);
                        });
                    }))
                })
            });
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_2()
            .gap_2()
            .child(div().w(px(160.)).child(search.small()))
            .child(
                h_flex()
                    .id("files-kinds")
                    .role(Role::Group)
                    .aria_label("Kind of file")
                    .gap_0p5()
                    .children(kinds),
            )
            .children(by_label)
            .children(no_labels)
            .child(sorts)
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.lines.is_empty() {
            return self.nothing();
        }
        let rows = v_virtual_list(
            cx.entity(),
            "file-rows",
            self.heights.clone(),
            |this, range: Range<usize>, _, cx| {
                let was = this.cursor;
                stay_in_view(&mut this.cursor, &range, this.lines.len());
                if this.cursor != was {
                    this.at = this.lines.get(this.cursor).and_then(|it| this.key(*it));
                }
                range.filter_map(|at| this.line(at, cx)).collect::<Vec<_>>()
            },
        );
        let rows = rows.size_full().px_2().pb_4().track_scroll(&self.scroll);
        div()
            .id("file-list")
            .role(Role::List)
            .aria_label("Files")
            .aria_size_of_set(self.lines.len())
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_key))
            .test_support()
            .size_full()
            .child(rows)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    fn nothing(&self) -> AnyElement {
        let (title, text): (_, SharedString) = match &self.here {
            None => return div().into_any_element(),
            Some(Err(why)) => ("Jirst can't read its copy of Confluence", why.clone()),
            Some(Ok(None)) => (
                "This isn't here",
                "It is gone, or you can't see it any more.".into(),
            ),
            Some(Ok(Some(here))) if !here.rows.is_empty() => (
                "No files like that",
                "Try fewer letters, another kind or another label.".into(),
            ),
            Some(Ok(Some(here))) if !here.is_whole => (
                "Still getting the files",
                "Jirst is still copying Confluence. They show up here by themselves.".into(),
            ),
            Some(Ok(Some(_))) if self.page().is_none() => (
                "No files",
                "Files that someone adds to a page of this space show up here.".into(),
            ),
            Some(Ok(Some(_))) if self.why_not().is_some() => {
                ("No files", "This page has no files.".into())
            }
            Some(Ok(Some(_))) => (
                "No files yet",
                "Drag files here, paste them, or choose them with Add files.".into(),
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .size_full()
            .child(Empty::new().header(header))
            .test_support()
            .into_any_element()
    }
}

/// Someone has to look at it.
pub(super) fn is_stopped(edit: &WikiEdit) -> bool {
    !matches!(edit.state, WikiState::Waiting | WikiState::Sending)
}

/// Confluence doesn't always know, and nobody knows it of a new one.
fn kind_of(file: &FileOf) -> Kind {
    let known = !matches!(&*file.kind, "" | "application/octet-stream");
    Kind::of(known.then_some(&*file.kind), &file.name)
}

impl Render for FilesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drawing the rows says which pictures they need, and that is after this.
        let media = self.media.downgrade();
        cx.defer(move |cx| {
            let _ = media.update(cx, |media, cx| media.load_drawn(cx));
        });
        let can_add = self.page().is_some() && self.why_not().is_none();
        let is_over = self.files_over && cx.has_active_drag();
        let hint = is_over.then(|| {
            let text = match can_add {
                true => DROP,
                false => NOT_ALLOWED,
            };
            new_files::drop_hint("drop-on-files", text, cx)
        });
        let body = self.list(cx);
        let is_here = self.known().is_some();
        let saving = self
            .saving
            .clone()
            .map(|it| div().flex_shrink_0().px_4().py_2().child(it));
        v_flex()
            .id("wiki-files")
            .role(Role::Region)
            .aria_label("Files")
            .test_support()
            .relative()
            .size_full()
            .when(self.page().is_some(), |it| {
                it.on_drag_move(cx.listener(
                    |this, drag: &DragMoveEvent<ExternalPaths>, window, cx| {
                        let is_over = new_files::follow(drag, window, cx);
                        if this.files_over != is_over {
                            this.files_over = is_over;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(
                    |this, files: &ExternalPaths, window, cx| {
                        this.files_over = false;
                        let files = RichTextEvent::Files(files.paths().to_vec());
                        this.add(files, window, cx);
                    },
                ))
            })
            .when(is_here, |it| it.child(self.head(cx)).child(self.tools(cx)))
            .child(div().flex_1().min_h_0().child(body))
            // Below the list, so that no row moves.
            .children(saving)
            .children(hint)
    }
}

/// The files of the page that someone reads.
pub fn open_files(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let page = shell.read_page(window, cx);
    if let Some(page) = page.filter(|it| it.read(cx).can_have_files()) {
        let id = page.read(cx).id.to_string();
        shell.go(Screen::Wiki(WikiScreen::PageFiles { id }), window, cx);
    }
}

/// For the page or the space that someone looks at.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    if shell.screens.side() != Side::Confluence {
        return Vec::new();
    }
    let mut all = Vec::new();
    let pages = shell.shown_pages().into_iter().flatten();
    let mut pages = pages.filter(|it| it.read(cx).can_have_files()).peekable();
    if pages.peek().is_some() {
        all.push(Command {
            name: "Files of this page".into(),
            icon: IconName::Paperclip,
            keys: Some(usual_keys::FILES),
            run: open_files,
        });
    }
    if pages.any(|it| it.read(cx).may_add_files()) {
        all.push(Command {
            name: "Add files to this page".into(),
            icon: IconName::Plus,
            keys: None,
            run: |shell, window, cx| {
                if let Some(page) = shell.read_page(window, cx) {
                    let id = page.read(cx).id;
                    shell.choose_wiki_files(id, window, cx);
                }
            },
        });
    }
    let tree = shell.wiki.tree.as_ref();
    if tree.is_some_and(|it| it.read(cx).space().is_some()) {
        all.push(Command {
            name: "Files of this space".into(),
            icon: IconName::Paperclip,
            keys: None,
            run: |shell, window, cx| {
                let tree = shell.wiki.tree.as_ref();
                if let Some(space) = tree.and_then(|it| it.read(cx).space()) {
                    let space = space.to_string();
                    shell.go(Screen::Wiki(WikiScreen::SpaceFiles { space }), window, cx);
                }
            },
        });
    }
    all
}
