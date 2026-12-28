//! The pictures and files in the text of a page: which file each one is, getting it, and what a press
//! on it does.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle, SharedString, Subscription,
    WeakEntity, Window,
    component::{WindowExt, button::Button},
};
use jirst_core::{
    adf::Media,
    api::MAX_FILE,
    edits::mark_in,
    files::{self, Files},
    session::Session,
    wiki::{
        AboutFile, Asked, FileOf, Kind, Life, NewFile, Version, WikiAsk,
        calls::files::{FileVersion, labels_of, on_page, versions},
        files::{fetch, keep, name_of, names_of_page, tidy},
    },
};

use super::copy::{Away, WikiCopy};
use crate::{
    message::Notification,
    new_files::{has_ending, is_picture},
    panel::{
        attachments::{To, Transfer, Wish, size_text},
        rich_text::Picture,
        saving_all::Reading,
        viewer::{Shows, State, Viewer},
    },
    shell::{Reader, Shell},
};

/// How many are fetched at the same time.
const LANES: usize = 4;
/// Pictures that nobody looks at make room when they are more than this together, as files.
const MOST_BYTES: usize = 100 * 1024 * 1024;
/// What Confluence puts in a text for a file that someone deleted.
const DELETED: &str = "UNKNOWN_MEDIA_ID";
const TOO_LARGE: &str = "This file is too large for Jirst. The browser can get it";
/// After this long, someone who opens a file hears that it is on its way.
const SLOW: Duration = Duration::from_secs(1);

/// What a page asks Confluence about files, away from the screen. A trait, because the screen tests
/// answer it themselves.
pub trait AskFiles: Send + Sync {
    fn list(&self, kind: Kind, page: u64) -> Result<Vec<FileOf>, Asked>;
    fn bytes(&self, file: &FileOf, status: Life, is_preview: bool) -> Result<Vec<u8>, Asked>;
    /// All versions of a file, the newest first.
    fn versions(&self, _file: &str) -> Result<Vec<FileVersion>, Asked> {
        Err(Asked::Offline)
    }
    /// The labels of the files of a page, or of the space with this key.
    fn labels(&self, _of: Result<u64, &str>) -> Result<FileLabels, Asked> {
        Err(Asked::Offline)
    }
}

/// By the id of the file.
pub type FileLabels = Vec<(String, Vec<String>)>;

impl AskFiles for WikiAsk {
    fn list(&self, kind: Kind, page: u64) -> Result<Vec<FileOf>, Asked> {
        self.ask(|client| on_page(client, kind, page))
    }

    fn bytes(&self, file: &FileOf, status: Life, is_preview: bool) -> Result<Vec<u8>, Asked> {
        fetch(self, file, status, is_preview)
    }

    fn versions(&self, file: &str) -> Result<Vec<FileVersion>, Asked> {
        self.ask(|client| versions(client, file))
    }

    fn labels(&self, of: Result<u64, &str>) -> Result<FileLabels, Asked> {
        self.ask(|client| labels_of(client, of))
    }
}

#[derive(Clone)]
enum Found {
    File(FileOf),
    /// Confluence has to say which one it is.
    Asking,
    Missing {
        why: SharedString,
        can_pass: bool,
    },
}

struct Kept {
    picture: Picture,
    /// Trying again can help.
    can_pass: bool,
    /// When a text or the viewer looked at it last.
    used: u64,
}

/// What a file is called in the local copy, and whether it is about the picture of what is in it.
type Key = (String, bool);

/// What is known about the files in a text. The text looks here for every frame.
#[derive(Default)]
pub(super) struct Known {
    /// By the id that the text has.
    files: HashMap<String, (Media, Found)>,
    pictures: HashMap<Key, Kept>,
    transfers: HashMap<String, Transfer>,
    /// What was looked at and isn't here.
    wanted: HashMap<String, Media>,
    /// Goes up with every frame of the page.
    now: u64,
}

impl Known {
    pub(super) fn look(&mut self, media: &Media) -> Picture {
        let Some(id) = &media.media_id else {
            return Picture::Missing("Jirst can't find this picture".into());
        };
        let file = match self.files.get(id) {
            None => {
                self.wanted.insert(id.clone(), media.clone());
                return Picture::Loading;
            }
            Some((_, Found::Asking)) => return Picture::Loading,
            Some((_, Found::Missing { why, .. })) => return Picture::Missing(why.clone()),
            Some((_, Found::File(file))) => file,
        };
        let name = Picture::File(Some(file.name.clone().into()));
        let is_film = match Looks::of(file) {
            Looks::Picture => false,
            Looks::Film => true,
            Looks::Other => return name,
        };
        let key = (name_of(file), is_film);
        let Some(kept) = self.pictures.get_mut(&key) else {
            self.wanted.insert(id.clone(), media.clone());
            return Picture::Loading;
        };
        kept.used = self.now;
        match (is_film, &kept.picture) {
            (true, Picture::Ready(image)) => Picture::Film(image.clone()),
            (true, Picture::Loading) => Picture::Loading,
            // It plays without a frame of it too.
            (true, _) => name,
            // Not what it says it is.
            (false, Picture::File(_)) => name,
            (false, picture) => picture.clone(),
        }
    }

    pub(super) fn about(&self, media: &Media) -> Option<SharedString> {
        let found = self.files.get(media.media_id.as_ref()?).map(|it| &it.1);
        if let Some(Found::File(file)) = found
            && let Some(Transfer::Busy) = self.transfers.get(&name_of(file))
        {
            return Some("Getting this file…".into());
        }
        let size = media.file.as_ref()?.size?;
        Some(size_text(size).into())
    }

    fn file(&self, id: &str) -> Option<(&Media, &FileOf)> {
        match self.files.get(id)? {
            (media, Found::File(file)) => Some((media, file)),
            _ => None,
        }
    }

    /// Forgets the ones nobody looked at for longest, until the rest fits.
    pub(super) fn make_room(&mut self, most: usize) {
        let size = |kept: &Kept| match &kept.picture {
            Picture::Ready(image) => image.bytes().len(),
            _ => 0,
        };
        let mut total: usize = self.pictures.values().map(size).sum();
        while total > most {
            let old = self.pictures.iter();
            // What the last frame has was looked at just before `now` went up.
            let old = old.filter(|(_, it)| it.used + 1 < self.now && size(it) > 0);
            let Some(key) = old.min_by_key(|(_, it)| it.used).map(|it| it.0.clone()) else {
                return;
            };
            total -= self.pictures.remove(&key).map_or(0, |it| size(&it));
        }
    }
}

enum Looks {
    Picture,
    Film,
    Other,
}

impl Looks {
    fn of(file: &FileOf) -> Looks {
        const FILMS: [&str; 6] = ["mp4", "mov", "webm", "avi", "mkv", "m4v"];
        match &*file.kind {
            // As in Jira: Jirst doesn't draw these.
            kind if kind.contains("svg") => Looks::Other,
            kind if kind.starts_with("image/") => Looks::Picture,
            kind if kind.starts_with("video/") => Looks::Film,
            // Confluence doesn't always know.
            "" | "application/octet-stream" if is_picture(&file.name) => Looks::Picture,
            "" | "application/octet-stream" if has_ending(&file.name, &FILMS) => Looks::Film,
            _ => Looks::Other,
        }
    }
}

/// A picture that has to come.
struct Job {
    file: FileOf,
    is_preview: bool,
}

pub struct PageMedia {
    page: u64,
    copy: WikiCopy,
    session: Session,
    reader: Reader,
    shell: WeakEntity<Shell>,
    /// `None` without sync. Then only what is on this computer shows.
    pub(super) ask: Option<Arc<dyn AskFiles>>,
    pub(super) downloads: Option<PathBuf>,
    pub(super) known: Rc<RefCell<Known>>,
    queue: VecDeque<Job>,
    busy: usize,
    /// Confluence asked to wait, so nothing starts.
    is_held: bool,
    /// The files that Confluence said these pages have, for this version of the text.
    listed: HashMap<u64, Vec<FileOf>>,
    /// Which question about a page is the last one. The answer to an older one says nothing.
    asking: HashMap<u64, u64>,
    asked: u64,
    /// The messages about files that are on their way.
    said: HashSet<String>,
    /// Pressed before anyone knew which file it is, with the pictures around it.
    opening: Option<Opening>,
    is_gone: bool,
    /// Goes up when the page leaves. What comes in for the time before that is dropped.
    times_gone: u64,
    /// The same for other pages that have a file of this text.
    others_gone: HashMap<u64, u64>,
}

/// A press that waits for the list of a page.
struct Opening {
    media: Media,
    around: Vec<Media>,
    window: AnyWindowHandle,
    /// Where the keyboard was after the press, once that is known. Who went on in the meantime gets
    /// no window in front of that.
    focus: Option<Option<FocusHandle>>,
}

impl PageMedia {
    pub(super) fn new(
        page: u64,
        copy: &WikiCopy,
        session: &Session,
        reader: Reader,
        shell: WeakEntity<Shell>,
        ask: Option<WikiAsk>,
    ) -> PageMedia {
        PageMedia {
            page,
            copy: copy.clone(),
            session: session.clone(),
            reader,
            shell,
            ask: ask.map(|it| Arc::new(it) as Arc<dyn AskFiles>),
            downloads: files::downloads(),
            known: Rc::default(),
            queue: VecDeque::new(),
            busy: 0,
            is_held: false,
            listed: HashMap::new(),
            asking: HashMap::new(),
            asked: 0,
            said: HashSet::new(),
            opening: None,
            is_gone: false,
            times_gone: 0,
            others_gone: HashMap::new(),
        }
    }

    /// Has these, by names of their own, for a list that isn't a text.
    pub(super) fn show(&mut self, files: impl IntoIterator<Item = (String, FileOf)>) {
        let files = files.into_iter();
        let files = files.map(|(id, file)| (id.clone(), (media_of(id, &file), Found::File(file))));
        self.known.borrow_mut().files = files.collect();
    }

    /// A picture of one of those, which comes when it isn't here.
    pub(super) fn look(&self, id: &str) -> Picture {
        let mut known = self.known.borrow_mut();
        let media = known.files.get(id).map(|it| it.0.clone());
        media.map_or(Picture::File(None), |it| known.look(&it))
    }

    /// Opens one of those, with the other pictures around it.
    pub(super) fn open_shown(
        &mut self,
        id: &str,
        around: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (media, around) = {
            let known = self.known.borrow();
            let media = |id: &String| known.files.get(id).map(|it| it.0.clone());
            let around: Vec<Media> = around.iter().filter_map(media).collect();
            (media(&id.to_string()), around)
        };
        if let Some(media) = media {
            self.open(&media, around, window, cx);
        }
    }

    /// Gets the file that a text means, for another text. Not for the thread of the screen.
    pub(super) fn whole(
        &self,
        media: Media,
    ) -> impl FnOnce() -> Result<(String, Vec<u8>), SharedString> + Send + use<> {
        let (from, own) = (self.from(), self.page);
        move || from.whole(&media, own)
    }

    /// Gets all of a file, away from the screen.
    pub(super) fn reading(&self, file: FileOf) -> Reading {
        let from = self.from();
        Box::new(move || {
            if file.about.size.is_some_and(|size| size > MAX_FILE) {
                return Err(TOO_LARGE.into());
            }
            let bytes = from.bytes(&file, false);
            bytes.map_err(|error| why_not_file(&error, &file.name, "file").to_string())
        })
    }

    /// Confluence has the page now, by this id.
    pub(super) fn is_made(&mut self, id: u64) {
        self.page = id;
        self.forget_lists(None);
    }

    /// Nothing of a page that someone may not see stays.
    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.is_gone = true;
        self.times_gone += 1;
        *self.known.borrow_mut() = Known::default();
        self.queue.clear();
        self.busy = 0;
        self.listed.clear();
        self.asking.clear();
        self.opening = None;
        self.take_back_all(cx);
        cx.notify();
    }

    /// The page was read from the copy again. A file can have a new version, or be gone.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.is_gone = false;
        let known = {
            let known = self.known.borrow();
            known.files.values().map(|it| it.0.clone()).collect()
        };
        self.find(known, cx);
        self.try_again(cx);
    }

    /// What Confluence said about the files of these pages can be old now. `None` for all pages.
    pub(super) fn forget_lists(&mut self, pages: Option<&[u64]>) {
        let is_other = |page: &u64| pages.is_some_and(|pages| !pages.contains(page));
        self.listed.retain(|page, _| is_other(page));
        self.asking.retain(|page, _| is_other(page));
    }

    /// Something changed about other pages. This text can have files of those.
    pub(super) fn others_changed(&mut self, pages: &[u64], cx: &mut Context<Self>) {
        let has_any = {
            let known = self.known.borrow();
            let mut all = known.files.values();
            all.any(|(media, _)| pages.contains(&self.page_of(media)))
        };
        if has_any {
            self.forget_lists(Some(pages));
            self.refresh(cx);
        }
    }

    /// Other pages left the copy, so what this text shows of them goes too.
    pub(super) fn others_gone(&mut self, pages: &[u64], cx: &mut Context<Self>) {
        let is_gone = |file: &FileOf| pages.contains(&file.page);
        for page in pages {
            *self.others_gone.entry(*page).or_default() += 1;
        }
        self.forget_lists(Some(pages));
        self.queue.retain(|job| !is_gone(&job.file));
        let mut known = self.known.borrow_mut();
        let mut names = Vec::new();
        for (media, found) in known.files.values_mut() {
            if let Found::File(file) = found
                && is_gone(file)
            {
                names.push(name_of(file));
                *found = gone(media);
            }
        }
        known.pictures.retain(|(name, _), _| !names.contains(name));
        known.transfers.retain(|name, _| !names.contains(name));
        // The answer to these came from before that.
        let own = self.page;
        let asking = known.files.values().filter_map(|(media, found)| {
            let is_theirs = pages.contains(&page_of(media).unwrap_or(own));
            (matches!(found, Found::Asking) && is_theirs).then(|| media.clone())
        });
        let asking: Vec<_> = asking.collect();
        drop(known);
        if !asking.is_empty() {
            self.find(asking, cx);
        }
        if !names.is_empty() {
            cx.notify();
        }
    }

    /// Changes when a page leaves, this one or another one with a file of it.
    fn time_of(&self, page: u64) -> (u64, u64) {
        let other = self.others_gone.get(&page).copied();
        (self.times_gone, other.unwrap_or_default())
    }

    fn page_of(&self, media: &Media) -> u64 {
        page_of(media).unwrap_or(self.page)
    }

    /// Gets what failed for a reason that can have passed. Pictures once something looks at them.
    pub(super) fn try_again(&mut self, cx: &mut Context<Self>) {
        let failed = {
            let mut known = self.known.borrow_mut();
            known.pictures.retain(|_, it| !it.can_pass);
            let failed = known.files.values().filter_map(|(media, found)| {
                let can_pass = matches!(found, Found::Missing { can_pass: true, .. });
                can_pass.then(|| media.clone())
            });
            failed.collect()
        };
        self.find(failed, cx);
        cx.notify();
    }

    /// Finds out which files these are.
    fn find(&mut self, all: Vec<Media>, cx: &mut Context<Self>) {
        let mut stored: HashMap<u64, Option<Vec<FileOf>>> = HashMap::new();
        let mut to_ask = HashSet::new();
        for media in all {
            let Some(id) = media.media_id.clone() else {
                continue;
            };
            if let Some(mark) = mark_in(&id) {
                let file = self.copy.read(|store| store.new_file(mark));
                let (media, found) = match file {
                    Ok(Some(Some(it))) => {
                        let file = new_file(self.page, &id, &it);
                        let known = media_of(id.clone(), &file);
                        let media = Media {
                            file: known.file,
                            ..media
                        };
                        (media, Found::File(file))
                    }
                    Ok(_) => {
                        let found = gone(&media);
                        (media, found)
                    }
                    Err(_) => {
                        let why = "Jirst can't read its copy of Confluence".into();
                        (
                            media,
                            Found::Missing {
                                why,
                                can_pass: true,
                            },
                        )
                    }
                };
                self.known.borrow_mut().files.insert(id, (media, found));
                continue;
            }
            let page = self.page_of(&media);
            let files = stored.entry(page).or_insert_with(|| {
                let files = self.copy.read(|store| store.files(page));
                files.ok().map(Option::unwrap_or_default)
            });
            let listed = self.listed.get(&page);
            let found = match files {
                _ if id == DELETED => gone(&media),
                None => Found::Missing {
                    why: "Jirst can't read its copy of Confluence".into(),
                    can_pass: true,
                },
                Some(files) => {
                    match which(&media, files.iter().chain(listed.into_iter().flatten())) {
                        Some(file) => Found::File(file.clone()),
                        None if listed.is_some() => gone(&media),
                        None => {
                            to_ask.insert(page);
                            // What shows now stays until the answer comes.
                            let known = self.known.borrow();
                            known
                                .files
                                .get(&id)
                                .map_or(Found::Asking, |it| it.1.clone())
                        }
                    }
                }
            };
            self.known.borrow_mut().files.insert(id, (media, found));
        }
        for page in to_ask {
            self.ask_list(page, cx);
        }
    }

    /// A text can name a file before the copy has it. Only Confluence knows whether it is gone.
    fn ask_list(&mut self, page: u64, cx: &mut Context<Self>) {
        if self.asking.contains_key(&page) {
            return;
        }
        self.asked += 1;
        let number = self.asked;
        self.asking.insert(page, number);
        let kind = self.copy.read(|store| store.content(page)).ok().flatten();
        let kind = kind.flatten().map(|it| it.kind);
        let (ask, times_gone) = (self.ask.clone(), self.times_gone);
        cx.spawn(async move |this, cx| {
            let asking = cx.background_spawn(async move {
                let ask = ask.ok_or(Asked::Offline)?;
                match ask.list(kind.unwrap_or(Kind::Page), page) {
                    // To Confluence a blog post isn't there when it is asked for as a page.
                    Err(Asked::Gone) if kind.is_none() => ask.list(Kind::Blog, page),
                    answer => answer,
                }
            });
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let is_last = this.asking.get(&page) == Some(&number);
                if this.times_gone == times_gone && is_last {
                    this.take_list(page, answer, cx);
                }
            });
        })
        .detach();
    }

    /// Asks about every file, as when the text was just read.
    #[cfg(test)]
    pub(super) fn ask_again(&mut self, cx: &mut Context<Self>) {
        let known = std::mem::take(&mut self.known.borrow_mut().files);
        self.forget_lists(None);
        self.find(known.into_values().map(|it| it.0).collect(), cx);
    }

    fn take_list(&mut self, page: u64, answer: Result<Vec<FileOf>, Asked>, cx: &mut Context<Self>) {
        self.asking.remove(&page);
        let own = self.page;
        let is_of = |media: &Media| page_of(media).unwrap_or(own) == page;
        let mut waiting = Vec::new();
        for (media, found) in self.known.borrow_mut().files.values_mut() {
            if !is_of(media) {
                continue;
            }
            let is_open = matches!(found, Found::Asking | Found::Missing { can_pass: true, .. });
            if let Err(error) = &answer
                && is_open
            {
                *found = Found::Missing {
                    why: why_not(error, media),
                    can_pass: can_pass(error),
                };
            }
            waiting.push(media.clone());
        }
        match answer {
            Ok(files) => {
                self.listed.insert(page, files);
                self.find(waiting, cx);
            }
            Err(Asked::SlowDown { wait }) => self.try_after(wait, cx),
            Err(_) => {}
        }
        if let Some(opening) = self.opening.take_if(|it| is_of(&it.media)) {
            if let Some(id) = &opening.media.media_id {
                self.take_back(id, cx);
            }
            let this = cx.entity();
            cx.defer(move |cx| {
                let _ = opening.window.update(cx, |_, window, cx| {
                    let now = window.focused(cx);
                    if opening.focus.is_none_or(|it| it == now) {
                        this.update(cx, |this, cx| {
                            this.open(&opening.media, opening.around, window, cx);
                        });
                    }
                });
            });
        }
        cx.notify();
    }

    /// Everything that wants to go in the meantime would get the same answer.
    fn try_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_held, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this: &mut PageMedia, cx| {
                this.is_held = false;
                this.try_again(cx);
                this.start_next(cx);
            });
        })
        .detach();
    }

    /// Gets what the text looked at while it was drawn.
    pub(super) fn load_drawn(&mut self, cx: &mut Context<Self>) {
        self.known.borrow_mut().now += 1;
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let wanted = std::mem::take(&mut self.known.borrow_mut().wanted);
        if wanted.is_empty() {
            return;
        }
        let new = {
            let known = self.known.borrow();
            let is_new = |media: &&Media| {
                let id = media.media_id.as_ref();
                id.is_some_and(|id| !known.files.contains_key(id))
            };
            wanted.values().filter(is_new).cloned().collect()
        };
        self.find(new, cx);
        let known = self.known.borrow();
        let files = wanted.keys().filter_map(|id| with_size(known.file(id)?));
        let files: Vec<_> = files.collect();
        drop(known);
        self.get(files, cx);
        cx.notify();
    }

    /// Each with its size, as far as Confluence said it.
    fn get(&mut self, files: Vec<(FileOf, Option<u64>)>, cx: &mut Context<Self>) {
        for (file, size) in files {
            let is_preview = match Looks::of(&file) {
                Looks::Picture => false,
                Looks::Film => true,
                Looks::Other => continue,
            };
            let mut known = self.known.borrow_mut();
            let key = (name_of(&file), is_preview);
            if known.pictures.contains_key(&key) {
                continue;
            }
            let is_too_large = !is_preview && size.is_some_and(|size| size > MAX_FILE);
            let kept = Kept {
                picture: match is_too_large {
                    true => Picture::TooLarge,
                    false => Picture::Loading,
                },
                can_pass: false,
                used: known.now,
            };
            known.pictures.insert(key, kept);
            if !is_too_large {
                self.queue.push_back(Job { file, is_preview });
            }
        }
        self.start_next(cx);
    }

    fn start_next(&mut self, cx: &mut Context<Self>) {
        while !self.is_held
            && self.busy < LANES
            && let Some(job) = self.queue.pop_front()
        {
            self.start(job, cx);
        }
    }

    fn from(&self) -> From {
        From {
            copy: self.copy.away(),
            session: self.session.clone(),
            reader: self.reader.clone(),
            ask: self.ask.clone(),
        }
    }

    fn start(&mut self, job: Job, cx: &mut Context<Self>) {
        self.busy += 1;
        let (from, time) = (self.from(), self.time_of(job.file.page));
        let key = (name_of(&job.file), job.is_preview);
        cx.spawn(async move |this, cx| {
            let getting = cx.background_spawn(async move {
                let bytes = from.bytes(&job.file, job.is_preview);
                (bytes.map(Picture::read), job)
            });
            let (picture, job) = getting.await;
            let _ = this.update(cx, |this, cx| {
                let now = this.time_of(job.file.page);
                if now.0 != time.0 {
                    return;
                }
                this.busy -= 1;
                if now != time {
                    return this.start_next(cx);
                }
                if let Err(Asked::SlowDown { wait }) = &picture {
                    this.try_after(*wait, cx);
                }
                let mut known = this.known.borrow_mut();
                let now = known.now;
                if let Some(kept) = known.pictures.get_mut(&key) {
                    kept.can_pass = picture.as_ref().is_err_and(can_pass);
                    kept.used = now;
                    kept.picture = picture.unwrap_or_else(|error| {
                        Picture::Missing(why_not_file(&error, &job.file.name, "picture"))
                    });
                }
                known.make_room(MOST_BYTES);
                drop(known);
                this.start_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Someone pressed a picture or file. `around` is every one in the text, in order.
    pub(super) fn open(
        &mut self,
        media: &Media,
        around: Vec<Media>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = &media.media_id else { return };
        let new = {
            let known = self.known.borrow();
            let all = around.iter().chain([media]);
            let is_new = |it: &&Media| {
                let id = it.media_id.as_ref();
                id.is_some_and(|id| !known.files.contains_key(id))
            };
            all.filter(is_new).cloned().collect::<Vec<_>>()
        };
        self.find(new, cx);
        let found = self.known.borrow().files.get(id).map(|it| it.1.clone());
        let file = match found {
            Some(Found::File(file)) => file,
            Some(Found::Asking) => {
                let old = self.opening.replace(Opening {
                    media: media.clone(),
                    around,
                    window: window.window_handle(),
                    focus: None,
                });
                // The press itself moves it to the text.
                let this = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    let focus = window.focused(cx);
                    let _ = this.update(cx, |this, _| {
                        if let Some(opening) = &mut this.opening {
                            opening.focus = Some(focus);
                        }
                    });
                });
                if let Some(old) = old.and_then(|it| it.media.media_id)
                    && old != *id
                {
                    self.take_back(&old, cx);
                }
                let name = name_in(media).unwrap_or("this file").to_string();
                let is_busy = |this: &PageMedia, id: &str| {
                    let opening = this.opening.as_ref();
                    opening.is_some_and(|it| it.media.media_id.as_deref() == Some(id))
                };
                self.say_when_slow(id.clone(), name, is_busy, cx);
                return;
            }
            Some(Found::Missing { why, can_pass }) => {
                self.say(Notification::error(why), cx);
                if can_pass {
                    self.try_again(cx);
                }
                return;
            }
            None => return,
        };
        let name = name_of(&file);
        let is_too_large = {
            let known = self.known.borrow();
            let kept = known.pictures.get(&(name.clone(), false));
            kept.is_some_and(|it| matches!(it.picture, Picture::TooLarge))
        };
        if !matches!(Looks::of(&file), Looks::Picture) || is_too_large {
            return self.transfer(id, Wish::Open, true, cx);
        }
        // By their ids in the text, which stay when a file gets a new version.
        let mut all: Vec<(String, SharedString)> = Vec::new();
        let mut names = Vec::new();
        let known = self.known.borrow();
        for media in &around {
            if let Some(id) = &media.media_id
                && let Some((_, file)) = known.file(id)
                && matches!(Looks::of(file), Looks::Picture)
                && !names.contains(&name_of(file))
            {
                names.push(name_of(file));
                all.push((id.clone(), file.name.clone().into()));
            }
        }
        drop(known);
        // What a macro shows isn't in the text itself.
        let at = names.iter().position(|it| *it == name).unwrap_or_else(|| {
            all.insert(0, (id.clone(), file.name.into()));
            0
        });
        Viewer::open(Rc::new(OfPage(cx.entity())), all, at, window, cx);
    }

    fn say(&self, note: Notification, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // It can be what asked for this.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.notify(note, cx));
        });
    }

    /// Opens or saves a file, after getting it. `says` tells how it went in a message, for a place
    /// that doesn't show it.
    pub(super) fn transfer(&mut self, id: &str, wish: Wish, says: bool, cx: &mut Context<Self>) {
        let found = self.known.borrow().files.get(id).cloned();
        let (size, file) = match found {
            Some((media, Found::File(file))) => (media.file.and_then(|it| it.size), file),
            Some((_, Found::Missing { why, .. })) => {
                return self.say(Notification::error(why), cx);
            }
            _ => return,
        };
        let name = name_of(&file);
        if matches!(
            self.known.borrow().transfers.get(&name),
            Some(Transfer::Busy)
        ) {
            return;
        }
        let wish = wish.for_file(&file.name);
        let mut known = self.known.borrow_mut();
        known.transfers.insert(name.clone(), Transfer::Busy);
        drop(known);
        cx.notify();
        let (from, page, time) = (self.from(), file.page, self.time_of(file.page));
        let folder = self.session.db_path.parent().unwrap_or(".".as_ref());
        let to = To {
            downloads: self.downloads.clone(),
            opened: folder.into(),
            reader: self.reader.clone(),
        };
        let (id, title) = (id.to_string(), SharedString::from(file.name.clone()));
        let working = cx.background_spawn(async move {
            if size.is_some_and(|size| size > MAX_FILE) {
                return Err((TOO_LARGE.to_string(), false));
            }
            let was_here = !from.has_left(file.page);
            let has_left = || was_here && from.has_left(file.page);
            let left = || {
                let why = why_not_file(&Asked::Gone, &file.name, "file");
                (why.to_string(), false)
            };
            let bytes = from.bytes(&file, false);
            let bytes = bytes.map_err(|error| {
                let why = why_not_file(&error, &file.name, "file");
                (why.to_string(), can_pass(&error))
            })?;
            if has_left() {
                return Err(left());
            }
            let opened = to.opened.clone();
            let written = to.write(wish, &name_of(&file), &file.name, &bytes);
            // It can leave during that too, after its other files were taken away.
            if wish == Wish::Open && has_left() {
                files::remove_opened(&opened, &names_of_page(file.page));
                return Err(left());
            }
            written
        });
        if says {
            let name = name.clone();
            let is_busy = move |this: &PageMedia, _: &str| {
                let known = this.known.borrow();
                matches!(known.transfers.get(&name), Some(Transfer::Busy))
            };
            self.say_when_slow(id.clone(), title.to_string(), is_busy, cx);
        }
        cx.spawn(async move |this, cx| {
            let done = working.await;
            let _ = this.update(cx, |this: &mut PageMedia, cx| {
                // The page left while it was on its way.
                if says {
                    this.take_back(&id, cx);
                }
                if this.time_of(page) != time {
                    return;
                }
                let end = Transfer::end(done, wish, cx);
                if says && let Some(end) = &end {
                    this.tell(&id, &title, end, cx);
                }
                let mut known = this.known.borrow_mut();
                match end {
                    Some(end) => known.transfers.insert(name, end),
                    None => known.transfers.remove(&name),
                };
                drop(known);
                cx.notify();
            });
        })
        .detach();
    }

    /// Says that a file is on its way, when that takes a while. It stays until the file is there.
    pub(super) fn say_when_slow(
        &mut self,
        id: String,
        name: String,
        is_busy: impl Fn(&PageMedia, &str) -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |this: &mut PageMedia, cx| {
                if is_busy(this, &id) {
                    this.said.insert(id.clone());
                    let note = Notification::info(format!("Getting {name}…")).stays();
                    this.say(note.id1::<PageMedia>(SharedString::from(id)), cx);
                }
            });
        })
        .detach();
    }

    /// Also for a page whose view goes while a file is on its way.
    pub(super) fn take_back_all(&mut self, cx: &mut App) {
        for id in self.said.clone() {
            self.take_back(&id, cx);
        }
    }

    fn take_back(&mut self, id: &str, cx: &mut App) {
        if !self.said.remove(id) {
            return;
        }
        let (shell, id) = (self.shell.clone(), SharedString::from(id.to_string()));
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.in_window(
                    move |window, cx| window.remove_notification1::<PageMedia>(id, cx),
                    cx,
                );
            });
        });
    }

    fn tell(&self, key: &str, title: &SharedString, end: &Transfer, cx: &mut Context<Self>) {
        let said = format!("{title}: {}", end.text(title));
        let note = match end {
            Transfer::Failed { .. } => Notification::error(said),
            _ => Notification::info(said),
        };
        let note = note.id1::<PageMedia>(SharedString::from(key.to_string()));
        let page = {
            let known = self.known.borrow();
            known.files.get(key).and_then(|it| page_of(&it.0))
        };
        let (this, end, key, page) = (
            cx.weak_entity(),
            end.clone(),
            key.to_string(),
            self.address(page.unwrap_or(self.page)),
        );
        if let Transfer::Saved(_) = &end {
            // Its folder is open already.
            return self.say(note, cx);
        }
        let note = note.action(move |_, _, cx| {
            let (this, end, key, page) = (this.clone(), end.clone(), key.clone(), page.clone());
            let label = match &end {
                Transfer::Failed { can_pass: true, .. } => "Try again",
                _ => "Open in browser",
            };
            let button = Button::new("file-next").label(label);
            button.on_click(cx.listener(move |note, _, window, cx| {
                // It would still say that it failed after it worked.
                note.dismiss(window, cx);
                match &end {
                    Transfer::Failed {
                        wish,
                        can_pass: true,
                        ..
                    } => {
                        let _ = this.update(cx, |this, cx| this.transfer(&key, *wish, true, cx));
                    }
                    _ => cx.open_url(&page),
                }
            }))
        });
        self.say(note, cx);
    }

    /// The page in the browser.
    fn address(&self, page: u64) -> String {
        let site = &self.session.credentials.site;
        format!("{site}/wiki/pages/viewpage.action?pageId={page}")
    }
}

/// Everything needed to get a file away from the screen.
pub(super) struct From {
    copy: Away,
    session: Session,
    reader: Reader,
    ask: Option<Arc<dyn AskFiles>>,
}

impl From {
    /// For the files of any page.
    pub(super) fn new(shell: &Shell) -> From {
        let ask = shell.sync.as_ref().and_then(|it| it.wiki());
        From {
            copy: shell.wiki.copy.away(),
            session: shell.session().clone(),
            reader: shell.copy.reader(),
            ask: ask.map(|it| Arc::new(it.ask()) as Arc<dyn AskFiles>),
        }
    }

    /// Of a file that Confluence doesn't have yet.
    fn new_bytes(&self, mark: &str) -> Result<Vec<u8>, Asked> {
        let read = self
            .copy
            .read(|store| Ok((store.file_bytes(mark)?, store.new_file(mark)?)));
        let Ok(Some((bytes, file))) = read else {
            return Err(Asked::Gone);
        };
        if let Some(bytes) = bytes {
            return Ok(bytes);
        }
        // Too large for the copy, so it is where someone took it from.
        let path = file.and_then(|it| it.on_disk()).ok_or(Asked::Gone)?;
        std::fs::read(path).map_err(|_| Asked::Gone)
    }

    /// The file that a text means, with all of it.
    pub(super) fn whole(&self, media: &Media, own: u64) -> Result<(String, Vec<u8>), SharedString> {
        let id = media.media_id.as_deref().unwrap_or_default();
        let said = |error: Asked| why_not(&error, media);
        if let Some(mark) = mark_in(id) {
            let file = self.copy.read(|store| store.new_file(mark));
            let file = file.ok().flatten().flatten().ok_or(said(Asked::Gone))?;
            return Ok((file.name, self.new_bytes(mark).map_err(said)?));
        }
        let page = page_of(media).unwrap_or(own);
        let stored = self.copy.read(|store| store.files(page));
        let stored = stored.ok().flatten().unwrap_or_default();
        let file = match which(media, stored.iter()) {
            Some(file) => file.clone(),
            None => {
                let ask = self.ask.as_ref().ok_or(said(Asked::Offline))?;
                let kind = self.copy.read(|store| store.content(page));
                let kind = kind
                    .ok()
                    .flatten()
                    .flatten()
                    .map_or(Kind::Page, |it| it.kind);
                let listed = ask.list(kind, page).map_err(said)?;
                which(media, listed.iter())
                    .cloned()
                    .ok_or(said(Asked::Gone))?
            }
        };
        if file.about.size.is_some_and(|size| size > MAX_FILE) {
            return Err(TOO_LARGE.into());
        }
        let bytes = self.bytes(&file, false).map_err(said)?;
        Ok((file.name, bytes))
    }

    /// A copy that can't be read says nothing.
    fn has_left(&self, page: u64) -> bool {
        let found = self.copy.read(|store| store.content(page));
        matches!(found, Ok(Some(None)))
    }

    fn bytes(&self, file: &FileOf, is_preview: bool) -> Result<Vec<u8>, Asked> {
        if let Some(mark) = mark_in(&file.id) {
            return self.new_bytes(mark);
        }
        let name = name_of(file);
        let read = || Files::open(&self.session)?.get(&name, is_preview);
        if let Some(Ok(Some(bytes))) = self.reader.read(read) {
            return Ok(bytes);
        }
        let page = self.copy.read(|store| store.content(file.page));
        let page = page.ok().flatten().flatten();
        let status = page.as_ref().map_or(Life::Current, |it| it.status);
        let ask = self.ask.as_ref().ok_or(Asked::Offline)?;
        let bytes = ask.bytes(file, status, is_preview)?;
        // When it can't be kept, it is fetched again next time.
        let is_kept = self.copy.read(|store| {
            let mut files = Files::open(&self.session)?;
            keep(&mut files, store, file, is_preview, &bytes)
        });
        // Only a page that was there can have left. Confluence gave the file just now, so one that
        // isn't in the copy yet doesn't mean that it isn't for this person.
        match is_kept {
            Ok(Some(false)) if page.is_some() => Err(Asked::Gone),
            _ => Ok(bytes),
        }
    }
}

/// The file that a text means. After a new version the text can still have the id of the old one,
/// because Confluence changes that without a new version of the page.
fn which<'a>(media: &Media, files: impl Iterator<Item = &'a FileOf> + Clone) -> Option<&'a FileOf> {
    let id = media.media_id.as_deref()?;
    let mut same = files.clone();
    same.find(|it| it.media == id).or_else(|| {
        let name = media.file.as_ref()?.name.as_ref()?;
        let mut named = files;
        named.find(|it| it.name == *name)
    })
}

/// A file that Confluence doesn't have yet, as if it was on this page.
fn new_file(page: u64, id: &str, file: &NewFile) -> FileOf {
    FileOf {
        id: id.into(),
        page,
        name: file.name.clone(),
        // Its name says what it is.
        kind: String::new(),
        media: id.into(),
        version: Version {
            number: 0,
            at: Default::default(),
        },
        about: AboutFile {
            size: Some(file.size),
            ..AboutFile::default()
        },
    }
}

/// As if a text had it, under this id.
pub(super) fn media_of(id: String, file: &FileOf) -> Media {
    Media {
        media_id: Some(id),
        ..file.as_media()
    }
}

/// The page that has the file, when the text says so.
fn page_of(media: &Media) -> Option<u64> {
    media.file.as_ref()?.page
}

fn with_size((media, file): (&Media, &FileOf)) -> Option<(FileOf, Option<u64>)> {
    let size = media.file.as_ref().and_then(|it| it.size);
    Some((file.clone(), size))
}

fn name_in(media: &Media) -> Option<&str> {
    let file = media.file.as_ref().and_then(|it| it.name.as_deref());
    file.or(media.name.as_deref())
}

fn gone(media: &Media) -> Found {
    Found::Missing {
        why: why_not(&Asked::Gone, media),
        can_pass: false,
    }
}

fn why_not(error: &Asked, media: &Media) -> SharedString {
    why_not_file(error, name_in(media).unwrap_or_default(), "file")
}

fn why_not_file(error: &Asked, name: &str, what: &str) -> SharedString {
    match error {
        Asked::Gone if name.is_empty() => "This file is gone".into(),
        Asked::Gone => format!("This file is gone: {name}").into(),
        Asked::Offline => format!("This {what} needs a connection").into(),
        Asked::SignIn => format!("Sign in again to get this {what}").into(),
        error => error.to_string().into(),
    }
}

fn can_pass(error: &Asked) -> bool {
    matches!(
        error,
        Asked::Offline | Asked::SignIn | Asked::SlowDown { .. }
    )
}

/// The pictures of a page in the viewer, by their ids in the text.
struct OfPage(Entity<PageMedia>);

impl Shows for OfPage {
    fn follow(&self, cx: &mut Context<Viewer>) -> Subscription {
        cx.observe(&self.0, |_, _, cx| cx.notify())
    }

    fn get(&self, ids: Vec<String>, cx: &mut App) {
        self.0.update(cx, |media, cx| {
            let missing = {
                let known = media.known.borrow();
                let missing = ids.iter().filter_map(|id| match known.files.get(id)? {
                    (media, Found::Missing { .. }) => Some(media.clone()),
                    _ => None,
                });
                missing.collect()
            };
            media.find(missing, cx);
            let mut known = media.known.borrow_mut();
            let files = ids.iter().filter_map(|id| with_size(known.file(id)?));
            let files: Vec<_> = files.collect();
            for (file, _) in &files {
                let key = (name_of(file), false);
                let kept = known.pictures.get(&key);
                if kept.is_some_and(|it| matches!(it.picture, Picture::Missing(_))) {
                    known.pictures.remove(&key);
                }
            }
            drop(known);
            media.get(files, cx);
            cx.notify();
        });
    }

    fn picture(&self, id: &str, cx: &mut App) -> Picture {
        let mut known = self.0.read(cx).known.borrow_mut();
        let (media, file) = match known.files.get(id) {
            Some((media, Found::File(file))) => (media.clone(), file),
            Some((_, Found::Asking)) => return Picture::Loading,
            Some((_, Found::Missing { why, .. })) => return Picture::Missing(why.clone()),
            None => return Picture::Missing("This file is gone".into()),
        };
        // It became something else under the same name.
        if !matches!(Looks::of(file), Looks::Picture) {
            return Picture::File(Some(file.name.clone().into()));
        }
        let (key, now) = ((name_of(file), false), known.now + 1);
        if let Some(kept) = known.pictures.get_mut(&key) {
            // It stays while it is in the viewer, whatever the text behind it does.
            kept.used = now;
            return kept.picture.clone();
        }
        // A new version, or it failed and can go well now. The text behind this may not have it in
        // view, so nobody else asks for it.
        known.wanted.insert(id.into(), media);
        drop(known);
        let media = self.0.clone();
        cx.defer(move |cx| media.update(cx, |media, cx| media.load(cx)));
        Picture::Loading
    }

    fn says(&self, id: &str, cx: &App) -> Option<SharedString> {
        let known = self.0.read(cx).known.borrow();
        let (media, file) = known.file(id)?;
        let says = media.name.clone().filter(|it| *it != file.name);
        says.map(SharedString::from)
    }

    fn gone(&self, cx: &App) -> Option<&'static str> {
        self.0.read(cx).is_gone.then_some("This page is gone")
    }

    fn transfer(&self, id: &str, wish: Wish, cx: &mut App) {
        self.0
            .update(cx, |media, cx| media.transfer(id, wish, false, cx));
    }

    fn state(&self, id: &str, name: &SharedString, cx: &mut App) -> State {
        let media = self.0.read(cx);
        let transfer = {
            let known = media.known.borrow();
            let file = known.file(id).map(|it| name_of(it.1));
            file.and_then(|name| known.transfers.get(&name).cloned())
        };
        let Some(transfer) = transfer else {
            let is_known = media.known.borrow().file(id).is_some();
            // Nobody knows which file it is, so there is nothing to download.
            return State {
                is_busy: !is_known,
                ..State::default()
            };
        };
        let page = {
            let known = media.known.borrow();
            known.file(id).map_or(media.page, |it| it.1.page)
        };
        let (this, key) = (self.0.downgrade(), id.to_string());
        let again = move |wish, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.transfer(&key, wish, false, cx));
        };
        State {
            is_busy: matches!(transfer, Transfer::Busy),
            next: transfer.next_step(id, name, again, media.address(page)),
            line: Some(transfer.line("large-state", name, false, cx)),
        }
    }
}

/// Takes the files of pages that left the copy off this computer.
pub(super) fn tidy_files(copy: &WikiCopy, session: &Session, gone: &[u64], cx: &App) {
    let (session, gone) = (session.clone(), gone.to_vec());
    // What stays behind goes at the next start, such as a file that another program has open.
    copy.read_soon(
        move |store| {
            let folder = session.db_path.parent().unwrap_or(".".as_ref());
            for page in gone.iter().filter(|_| folder.exists()) {
                files::remove_opened(folder, &names_of_page(*page));
            }
            tidy(&mut Files::open(&session)?, store, &gone)
        },
        cx,
    )
    .detach();
}
