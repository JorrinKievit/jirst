//! The pictures of the open work item: which attachment each one is, and getting them.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{AppContext, Context, SharedString};
use jirst_core::{
    adf::{Block, Media, media_in},
    api::ApiError,
    ask::Questions,
    edits::mark_in,
    files::Files,
    session::Session,
};

use super::{
    Panel, REST,
    activity::{self, Moment},
    attachments::Attachment,
    comments,
    rich_text::Picture,
};
use crate::{new_files::is_waiting, shell::Reader};

/// How many are fetched at the same time.
const LANES: usize = 4;
const NEEDS_CONNECTION: &str = "This picture needs a connection";
const UNKNOWN: &str = "Jirst can't find this picture";

/// The id of an attachment, and whether it is about the small picture of it.
pub(crate) type File = (String, bool);

/// What is known about the pictures of one work item. A text looks here for every frame.
#[derive(Default)]
pub(super) struct Pictures {
    /// The attachment of each picture in a text, by the id it has there. Or why it isn't known.
    attachments: HashMap<String, Result<String, SharedString>>,
    files: HashMap<File, Picture>,
    /// Those that failed for a reason that can pass.
    again: HashSet<File>,
}

impl Pictures {
    pub(super) fn of(&self, media: &Media) -> Picture {
        match media.media_id.as_ref().map(|id| self.attachments.get(id)) {
            None => Picture::Missing(UNKNOWN.into()),
            Some(None) => Picture::Loading,
            Some(Some(Err(why))) => Picture::Missing(why.clone()),
            Some(Some(Ok(attachment))) => self.file(attachment, false),
        }
    }

    pub(super) fn file(&self, attachment: &str, thumbnail: bool) -> Picture {
        let file = self.files.get(&(attachment.to_string(), thumbnail));
        file.cloned().unwrap_or(Picture::Loading)
    }

    pub(super) fn attachment_of(&self, media: &str) -> Option<String> {
        self.attachments.get(media)?.clone().ok()
    }

    /// Whether to get this file: not when it is here or on its way.
    fn has_to_get(&self, file: &File, also_failed: bool) -> bool {
        match self.files.get(file) {
            None => true,
            Some(Picture::Missing(_)) => also_failed || self.again.contains(file),
            Some(_) => false,
        }
    }
}

/// Everything needed to get a file away from the screen.
#[derive(Clone)]
pub(crate) struct Source {
    pub reader: Reader,
    pub session: Session,
    pub questions: Option<Arc<dyn Questions>>,
}

impl Source {
    /// The file, if it's on this computer.
    pub(crate) fn kept(&self, file: &File) -> Option<Vec<u8>> {
        let (attachment, thumbnail) = file;
        let read = || Files::open(&self.session)?.get(attachment, *thumbnail);
        self.reader.read(read)?.ok()?
    }

    pub(crate) fn fetch(&self, file: &File) -> Result<Vec<u8>, ApiError> {
        let (attachment, thumbnail) = file;
        let questions = self.questions.as_ref().ok_or(ApiError::Offline)?;
        let bytes = questions.file(attachment, *thumbnail)?;
        // Without it, it's fetched again next time.
        let _ = self
            .reader
            .read(|| Files::open(&self.session)?.put(attachment, *thumbnail, &bytes));
        Ok(bytes)
    }
}

/// The setting with the threads of a work item.
// ponytail: they stay when the work item goes. A table of their own if that ever takes much room.
fn threads_of(item: u64) -> String {
    format!("app.threads.{item}")
}

/// Whether the same question can go well later.
pub(crate) fn can_pass(error: &ApiError) -> bool {
    matches!(
        error,
        ApiError::Offline | ApiError::SignIn | ApiError::SlowDown { .. }
    )
}

pub(crate) fn why_not(error: &ApiError) -> SharedString {
    match error {
        ApiError::Offline => NEEDS_CONNECTION.into(),
        ApiError::SignIn => "Sign in again to see this picture".into(),
        error => error.to_string().into(),
    }
}

/// The attachment with the name of this picture, if there is one and no other with that name.
fn by_name<'a>(media: &Media, all: &'a [Attachment]) -> Option<&'a Attachment> {
    let name = media.name.as_ref()?;
    let in_jira = all.iter().filter(|it| !is_waiting(&it.id));
    let mut named = in_jira.filter(|it| *it.name == **name);
    named.next().filter(|_| named.next().is_none())
}

/// The ids of the pictures in a text, in order. Not of those that Jira doesn't have yet.
fn ids_in(blocks: &[Block]) -> Vec<String> {
    let ids = media_in(blocks).into_iter();
    let ids = ids.filter_map(|media| media.media_id.clone());
    ids.filter(|id| mark_in(id).is_none()).collect()
}

/// A text with pictures that no name tells anything about.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Unnamed {
    /// `None` for the description.
    comment: Option<String>,
    /// The ids of all its pictures, in order.
    media: Vec<String>,
}

impl Panel {
    /// Whether these are the pictures of the work item that is open and still there.
    pub(super) fn still_has(&self, pictures: &Rc<RefCell<Pictures>>) -> bool {
        let open = self.open.as_ref().filter(|open| open.content.is_some());
        open.is_some_and(|open| Rc::ptr_eq(&open.pictures, pictures))
    }

    pub(super) fn source(&self) -> Source {
        Source {
            reader: self.copy.reader(),
            session: self.session.clone(),
            questions: self.questions.clone(),
        }
    }

    /// Gets what the open work item shows and what isn't here yet.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let choice = self.looking();
        let Some(open) = &mut self.open else { return };
        open.is_incomplete = false;
        let Some(content) = &open.content else { return };
        let threads = self.threads.get(&open.view.id);
        let rows = activity::rows(choice, threads, open, content).rows;
        let shown = rows.iter().filter_map(|(moment, _)| match moment {
            Moment::Comment(at) => Some(&content.comments[*at]),
            _ => None,
        });
        let entries = rows.iter().filter_map(|(moment, _)| match moment {
            Moment::Entry(at) => Some(content.entries[*at].note()),
            _ => None,
        });
        // Jira tells about the pictures in these. In a field, only their name can.
        let description = [(None, &content.description)].into_iter();
        let texts = description.chain(shown.map(|it| (Some(it.id.clone()), it.body())));
        let mut unnamed = Vec::new();
        let mut files: Vec<File> = Vec::new();
        let mut pictures = open.pictures.borrow_mut();
        let mut find = |pictures: &mut Pictures, blocks: &[Block]| {
            let media = media_in(blocks);
            for media in &media {
                let id = media.media_id.as_ref();
                let Some(id) = id.filter(|id| mark_in(id).is_none()) else {
                    continue;
                };
                if let Some(found) = by_name(media, &content.attachments) {
                    // Unless Jira itself said which one it is.
                    if !matches!(pictures.attachments.get(id), Some(Ok(_))) {
                        let found = Ok(found.id.clone());
                        pictures.attachments.insert(id.clone(), found);
                    }
                }
                if let Some(Ok(attachment)) = pictures.attachments.get(id) {
                    files.push((attachment.clone(), false));
                }
            }
            let ids = ids_in(blocks);
            let known = |id: &String| matches!(pictures.attachments.get(id), Some(Ok(_)));
            (!ids.iter().all(known)).then_some(ids)
        };
        for (comment, blocks) in texts {
            // A comment that Jira doesn't have yet has no pictures there.
            if let Some(media) = find(&mut pictures, blocks) {
                unnamed.push(Unnamed { comment, media });
            }
        }
        let fields = content.fields.iter().filter_map(|field| field.blocks());
        for blocks in fields.chain(entries) {
            for id in find(&mut pictures, blocks).into_iter().flatten() {
                let unknown = Err(UNKNOWN.into());
                pictures.attachments.entry(id).or_insert(unknown);
            }
        }
        let attachments = content.attachments.iter().take(open.view.attachments);
        let previews = attachments.filter(|it| it.has_preview && !is_waiting(&it.id));
        files.extend(previews.map(|it| (it.id.clone(), true)));
        let has_replies = {
            let ids = content.comments.iter().map(|it| &it.id);
            let mut ids = ids.filter(|id| !comments::is_pending(id));
            let known = |id: &String| threads.is_some_and(|threads| threads.contains_key(id));
            content.comments.len() > 1 && !ids.all(known)
        };
        drop(pictures);
        // Jira gives the same answer to the same question.
        if !has_replies {
            open.no_replies = None;
        }
        unnamed.retain(|text| open.asked.insert(text.clone()));
        let has_replies = has_replies && !open.has_asked_threads;
        self.get(files, false, cx);
        for text in unnamed {
            self.ask_pictures(text, cx);
        }
        if has_replies {
            self.ask_threads(cx);
        }
    }

    /// Gets these files, unless they are here. What can't be had is only asked for again when
    /// someone wants that.
    pub(super) fn get(&mut self, files: Vec<File>, also_failed: bool, cx: &mut Context<Self>) {
        let source = self.source();
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let mut queue = VecDeque::new();
        let mut seen = HashSet::new();
        for file in files.into_iter().filter(|it| !is_waiting(&it.0)) {
            let mut pictures = open.pictures.borrow_mut();
            if !pictures.has_to_get(&file, also_failed) || !seen.insert(file.clone()) {
                continue;
            }
            let attachment = content.attachments.iter().find(|it| it.id == file.0);
            // Not for its picture alone, because a film of 100 MB can be in a text too.
            let other = attachment.filter(|it| !file.1 && !it.is_picture);
            let picture = other.map(|it| Picture::File(Some(it.name.clone())));
            if picture.is_none() {
                queue.push_back(file.clone());
            }
            let picture = picture.unwrap_or(Picture::Loading);
            pictures.again.remove(&file);
            pictures.files.insert(file, picture);
        }
        let queue = Rc::new(RefCell::new(queue));
        let lanes = queue.borrow().len().min(LANES);
        for _ in 0..lanes {
            let (queue, source) = (queue.clone(), source.clone());
            open.loading.push(cx.spawn(async move |this, cx| {
                let mut has_rested = false;
                loop {
                    let Some(file) = queue.borrow_mut().pop_front() else {
                        return;
                    };
                    let (from, wanted) = (source.clone(), file.clone());
                    let kept =
                        cx.background_spawn(async move { from.kept(&wanted).map(Picture::read) });
                    let picture = match kept.await {
                        Some(picture) => Ok(picture),
                        None => {
                            if !std::mem::replace(&mut has_rested, true) {
                                cx.background_executor().timer(REST).await;
                            }
                            let (from, wanted) = (source.clone(), file.clone());
                            let fetched = cx.background_spawn(async move {
                                from.fetch(&wanted).map(Picture::read)
                            });
                            fetched.await
                        }
                    };
                    let there = this.update(cx, |this, cx| {
                        let Some(open) = &mut this.open else { return };
                        let picture = picture.unwrap_or_else(|error| {
                            if can_pass(&error) {
                                open.is_incomplete = true;
                                open.pictures.borrow_mut().again.insert(file.clone());
                            }
                            Picture::Missing(why_not(&error))
                        });
                        open.pictures.borrow_mut().files.insert(file, picture);
                        cx.notify();
                    });
                    if there.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// Asks Jira which attachments are in a text. It gives them in order.
    fn ask_pictures(&mut self, text: Unnamed, cx: &mut Context<Self>) {
        let Some(id) = self.item() else { return };
        let questions = self.questions.clone();
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let comment = text.comment.clone();
            let asking = cx.background_spawn(async move {
                let questions = questions.ok_or(ApiError::Offline)?;
                questions.pictures(id, comment.as_deref())
            });
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                // They go by their place, and someone can have changed the text since.
                let is_same = open.content.as_ref().is_some_and(|content| {
                    let blocks = match &text.comment {
                        None => Some(&content.description),
                        Some(id) => {
                            let mut all = content.comments.iter();
                            all.find(|it| it.id == *id).map(|it| it.body())
                        }
                    };
                    blocks.is_some_and(|blocks| ids_in(blocks) == text.media)
                });
                if !is_same {
                    open.asked.remove(&text);
                    return;
                }
                let mut files = Vec::new();
                let mut pictures = open.pictures.borrow_mut();
                let found: Vec<Result<String, SharedString>> = match answer {
                    // With another number, nobody knows which one is missing.
                    Ok(all) if all.len() == text.media.len() => all.into_iter().map(Ok).collect(),
                    Ok(_) => vec![Err(UNKNOWN.into()); text.media.len()],
                    Err(error) => {
                        if can_pass(&error) {
                            open.is_incomplete = true;
                            open.asked.remove(&text);
                        }
                        vec![Err(why_not(&error)); text.media.len()]
                    }
                };
                for (media, found) in text.media.into_iter().zip(found) {
                    if matches!(pictures.attachments.get(&media), Some(Ok(_))) {
                        continue;
                    }
                    files.extend(found.iter().map(|id| (id.clone(), false)));
                    pictures.attachments.insert(media, found);
                }
                drop(pictures);
                this.get(files, false, cx);
                cx.notify();
            });
        });
        if let Some(open) = &mut self.open {
            open.loading.push(asking);
        }
    }

    /// What Jira said last time, so replies are in their place at once and without a connection.
    pub(super) fn read_threads(&mut self) {
        let Some(id) = self.item().filter(|id| !self.threads.contains_key(id)) else {
            return;
        };
        let copy = self.copy.store.borrow();
        let kept = copy
            .as_ref()
            .and_then(|it| it.setting(&threads_of(id)).ok()?);
        if let Some(threads) = kept.and_then(|json| serde_json::from_str(&json).ok()) {
            self.threads.insert(id, threads);
        }
    }

    /// Asks Jira which comments are replies.
    fn ask_threads(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.has_asked_threads = true;
        let id = open.view.id;
        // The answer can be from before a comment that comes in the meantime.
        let all = open.content.iter().flat_map(|it| &it.comments);
        let all = all.filter(|it| !comments::is_pending(&it.id));
        let all: Vec<String> = all.map(|it| it.id.clone()).collect();
        let questions = self.questions.clone();
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking = cx.background_spawn(async move {
                let questions = questions.ok_or(ApiError::Offline)?;
                questions.threads(id)
            });
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                open.has_asked_threads = matches!(&answer, Err(error) if !can_pass(error));
                match answer {
                    Ok(mut threads) => {
                        // One that Jira doesn't have any more isn't asked for again.
                        for comment in all {
                            threads.entry(comment).or_insert(None);
                        }
                        open.no_replies = None;
                        if let Ok(json) = serde_json::to_string(&threads) {
                            this.remember(&threads_of(id), &json);
                        }
                        this.threads.insert(id, threads);
                        // Others can be the first ones now.
                        this.load(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        open.is_incomplete |= can_pass(&error);
                        open.no_replies = Some(match error {
                            ApiError::Offline => {
                                "Without a connection, replies are not in their place"
                            }
                            _ => "Jirst can't tell which comments are replies",
                        });
                        cx.notify();
                    }
                }
            });
        });
        if let Some(open) = &mut self.open {
            open.loading.push(asking);
        }
    }
}
