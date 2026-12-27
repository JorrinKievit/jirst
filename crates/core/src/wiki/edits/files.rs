//! New files, and the pictures in texts that wait for them.
//!
//! A text has a file by an id that only exists when the file is there. Until then a picture has a
//! mark, as in Jira, and its file goes before the text.

use std::{
    collections::HashSet,
    io,
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Arrived, CHANGE_FILE, COMMENT_FILE, COVER, FILE, Next, NotNow, PAGE_FILE, Place, Step, Undo,
    Why, WikiEdit,
    around::Set,
    comments::marks_of,
    page_files::{CALLED, is_waiting},
    send::write_once,
};
use crate::{
    api::Client,
    edits::{
        FileFrom, Outgoing, Real, change_pictures, mark_in, mark_of, name_in_jira, name_of,
        new_mark, waiting_id,
    },
    store::StoreError,
    wiki::{
        Asked, Cover, FileOf, LayerKind, Life, Store,
        calls::{files, id_in},
        store::{
            change_texts, copy_file, drop_file,
            edits::{self as rows, progress},
            file_is_there, fill_in, goes_to, layers, new_file, real_id,
        },
        sync::{AFTER_JIRA, Halt, WikiCommand, WikiEvent, WikiSyncer},
    },
};

/// How often someone else can take its name before it waits for a while.
const AGAIN: usize = 5;

/// Where a new file comes from.
pub enum FileBytes<'a> {
    Here(&'a [u8]),
    /// On the disk. It is copied, unless it is too large for that. Then it has to stay there.
    Path(&'a Path),
}

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Jirst can't read this file")]
    Read(#[from] io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// What Confluence takes for one file, unless an administrator changed it. It never says so: a
/// larger one gets an error that says nothing, after all of it went out.
pub const LARGEST: u64 = 100 * 1024 * 1024;

/// What went out, to find it back without an answer.
#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// The files that the page had before that.
    there: Vec<String>,
    /// The one that was free.
    name: String,
    /// For a new version: the number of the one before it.
    #[serde(default)]
    version: Option<u64>,
    /// And the name that it has, when that can't go along with a version.
    #[serde(default)]
    title: Option<String>,
}

/// A file on its way. It goes on a thread of its own, so that sync goes on.
pub(in crate::wiki) struct Upload {
    edit: WikiEdit,
    left: usize,
    sent: Receiver<Sent>,
}

/// What came of a request with a file.
struct Sent {
    answer: Result<Value, Asked>,
    may_have_arrived: bool,
    /// The file on this computer isn't the one that was added.
    has_changed: bool,
}

pub(super) struct File;

impl Step for File {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.send_file(edit, AGAIN)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(file) = to.store.new_file(&edit.about)? else {
            return Ok(Arrived::No);
        };
        let ours = match version_of(edit) {
            Some(id) => match to.file_on_site(id)? {
                Some(now) => to.find_file(edit, file.size, &[now])?,
                // It says why.
                None => return Ok(Arrived::No),
            },
            None => {
                let Some((page, _)) = to.look_anywhere(edit.content)? else {
                    // The same.
                    return Ok(Arrived::No);
                };
                let there = to.ask(|client| files::of_page(client, page.kind, page.id))?;
                to.find_file(edit, file.size, &there)?
            }
        };
        let Some(ours) = ours else {
            return Ok(Arrived::NotYet);
        };
        to.take_file(edit, ours)?;
        Ok(Arrived::Yes)
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

/// The file that this is a new version of.
pub(super) fn version_of(edit: &WikiEdit) -> Option<&str> {
    edit.data["version_of"].as_str()
}

impl WikiSyncer {
    /// The files that have to wait, because one is on its way.
    pub(super) fn files_in_line(&self) -> Result<Vec<i64>, StoreError> {
        if self.upload.is_none() {
            return Ok(Vec::new());
        }
        let files = rows::edits_of_steps(&self.store.db, &[FILE, COMMENT_FILE, PAGE_FILE])?;
        Ok(files.iter().map(|it| it.id).collect())
    }

    /// Looks where a file goes, and starts sending it. `left` is how often it can still find that
    /// someone else just took its name.
    fn send_file(&mut self, edit: &WikiEdit, left: usize) -> Result<Next, Halt> {
        let Some(file) = self.store.new_file(&edit.about)? else {
            return Ok(super::refuse(Why::FileChanged));
        };
        let (path, progress) = if let Some(id) = version_of(edit) {
            let Some(now) = self.file_on_site(id)? else {
                return Ok(super::refuse(Why::FileGone));
            };
            if edit.may_have_arrived
                && let Some(ours) = self.find_file(edit, file.size, std::slice::from_ref(&now))?
            {
                return self.take_file(edit, ours);
            }
            let path = files::place_of_version(now.page, id).map_err(|_| Asked::Gone)?;
            // The file gets the name that comes with a version, so it is the one it has.
            let progress = Progress {
                there: Vec::new(),
                name: name_in_jira(&now.name),
                version: Some(now.version.number),
                title: (name_in_jira(&now.name) != now.name).then_some(now.name),
            };
            (path, progress)
        } else {
            let page = match self.look_at(edit.content)? {
                Place::Here(page, _) => page,
                Place::Not(Why::Trashed) if edit.data["restore"] == true => {
                    return match self.bring_back(edit.content)? {
                        true => self.send_file(edit, left),
                        false => Ok(super::refuse(Why::Trashed)),
                    };
                }
                Place::Not(why) => return Ok(super::refuse(why)),
            };
            if edit.data["restore"] == true {
                // It is back, and that was asked for once.
                self.store.is_restored(edit.id)?;
            }
            // Confluence only finds a draft when it is asked for one, and nothing else then.
            let of = match page.status {
                Life::Draft => "?status=draft",
                _ => "",
            };
            let there = self.ask(|client| files::of_page(client, page.kind, page.id))?;
            if edit.may_have_arrived
                && let Some(ours) = self.find_file(edit, file.size, &there)?
            {
                return self.take_file(edit, ours);
            }
            let names: Vec<&str> = there.iter().map(|it| &*it.name).collect();
            let progress = Progress {
                name: free_name(&file.name, &names),
                there: there.iter().map(|it| it.id.clone()).collect(),
                ..Progress::default()
            };
            (files::place(page.id, of), progress)
        };
        self.store.set_file_progress(edit.id, &progress)?;
        let bytes = self.store.file_bytes(&edit.about)?;
        let from = file.place.map(serde_json::from_value::<FileFrom>);
        self.way.check_stop()?;
        if !self.store.trying_edit(edit.id, self.now())? {
            return Ok(Next::Dropped);
        }
        let (site, stop) = (self.way.site.clone(), self.way.stop_sign());
        let (name, size, tell) = (progress.name, file.size, self.way.tell_upload(edit.id));
        let work = move || {
            let outgoing = match (bytes, from) {
                (Some(bytes), _) => Some(Outgoing::of(bytes, stop)),
                (None, Some(Ok(FileFrom::Disk { path, modified }))) => {
                    Outgoing::from_disk(path, size, modified, stop)
                }
                _ => None,
            };
            let Some(outgoing) = outgoing else {
                return Sent {
                    answer: Err(Asked::Unexpected("a file that isn't there".into())),
                    may_have_arrived: false,
                    has_changed: true,
                };
            };
            let mut outgoing = outgoing.telling(tell);
            let size = outgoing.size;
            let send = |client: &Client| client.upload(&path, &name, size, &mut outgoing);
            let (answer, may_have_arrived) = write_once(&site, send);
            let has_changed = outgoing.has_changed;
            Sent {
                answer,
                // Confluence never got all of one that changed.
                may_have_arrived: may_have_arrived && !has_changed,
                has_changed,
            }
        };
        if self.way.wake.upgrade().is_none() {
            // Nobody could wake this thread after it.
            return self.after_upload(edit, left, work());
        }
        let (sender, sent) = mpsc::channel();
        let wake = self.way.wake.clone();
        std::thread::spawn(move || {
            let _ = sender.send(work());
            if let Some(commands) = wake.upgrade() {
                let _ = commands.send(WikiCommand::Send);
            }
        });
        self.upload = Some(Upload {
            edit: edit.clone(),
            left,
            sent,
        });
        Ok(Next::OnItsWay)
    }

    /// Goes on with a file when its upload is over, however that went.
    pub(super) fn finish_upload(&mut self) -> Result<(), Halt> {
        let Some(upload) = &self.upload else {
            return Ok(());
        };
        let sent = match upload.sent.try_recv() {
            Ok(sent) => sent,
            Err(TryRecvError::Empty) => return Ok(()),
            // Its thread is gone, so nobody knows how far it came.
            Err(TryRecvError::Disconnected) => Sent {
                answer: Err(Asked::Offline),
                may_have_arrived: true,
                has_changed: false,
            },
        };
        let (edit, left) = (upload.edit.clone(), upload.left);
        self.upload = None;
        let next = self.after_upload(&edit, left, sent);
        let done = self.came_of(&edit, next);
        self.way.tell(WikiEvent::Edits);
        self.way.tell(WikiEvent::Changed(vec![edit.content]));
        done
    }

    fn after_upload(&mut self, edit: &WikiEdit, left: usize, sent: Sent) -> Result<Next, Halt> {
        self.way.check_stop()?;
        let is_same = |it: WikiEdit| it.about == edit.about;
        // The copy was emptied in the meantime.
        if !self.store.edit(edit.id)?.is_some_and(is_same) {
            return Ok(Next::Dropped);
        }
        // An earlier try can still arrive, whatever happened to this one.
        if !sent.may_have_arrived && !edit.may_have_arrived {
            self.store.never_arrived(edit.id)?;
        }
        if sent.has_changed {
            return Ok(super::refuse(Why::FileChanged));
        }
        let size = self.store.new_file(&edit.about)?.map(|it| it.size);
        let is_large = size.is_some_and(|it| it > LARGEST);
        match sent.answer {
            Ok(answer) => {
                let me = self.way.site.account_id();
                // Of a new version it is the page that has the file by now.
                let page = id_in(&answer["container"]["id"]).unwrap_or(edit.content);
                let new = files::read_new(page, me, &answer);
                let unreadable = || Asked::Unexpected("a new file without its ids".into());
                let new = new.ok_or_else(unreadable)?;
                let before: Option<Progress> = progress(&self.store.db, edit.id)?;
                if before.and_then(|it| it.version) >= Some(new.version.number) {
                    // For one that went to the trash just now it says that all is well.
                    self.store.never_arrived(edit.id)?;
                    return Ok(super::refuse(Why::FileGone));
                }
                self.take_file(edit, new)
            }
            Err(Asked::Refused { status: 413, .. }) => Ok(super::refuse(Why::TooLarge)),
            Err(Asked::SlowDown { wait }) if !sent.may_have_arrived => {
                Ok(Next::Later(wait + AFTER_JIRA))
            }
            Err(Asked::Gone) if version_of(edit).is_some() => Ok(super::refuse(Why::FileGone)),
            Err(Asked::Offline | Asked::Unexpected(_)) if is_large => {
                // Without a connection it says nothing about the file.
                self.check_sign_in()?;
                Ok(match File.arrived(self, edit)? {
                    Arrived::Yes => Next::Done,
                    _ => super::refuse(Why::TooLarge),
                })
            }
            Err(why @ Asked::Refused { status: 400, .. }) if version_of(edit).is_none() => {
                let Some((page, _)) = self.look_anywhere(edit.content)? else {
                    return Ok(super::refuse(Why::Gone));
                };
                let there = self.ask(|client| files::of_page(client, page.kind, page.id))?;
                if let Some(ours) = self.find_file(edit, size.unwrap_or_default(), &there)? {
                    return self.take_file(edit, ours);
                }
                let before: Progress = progress(&self.store.db, edit.id)?.unwrap_or_default();
                match there.iter().any(|it| is_same_name(&it.name, &before.name)) {
                    false => Err(why.into()),
                    true if left > 1 => self.send_file(edit, left - 1),
                    true => Ok(Next::Later(Duration::from_secs(30))),
                }
            }
            Err(why) => Err(why.into()),
        }
    }

    /// The one that a request without an answer made: it wasn't there before, or it is a version
    /// that wasn't.
    fn find_file(
        &self,
        edit: &WikiEdit,
        size: u64,
        there: &[FileOf],
    ) -> Result<Option<FileOf>, Halt> {
        let before: Progress = progress(&self.store.db, edit.id)?.unwrap_or_default();
        let me = self.way.site.account_id();
        let ours = there.iter().find(|it| {
            let is_new = match version_of(edit) {
                Some(_) => before.version.is_some_and(|was| it.version.number > was),
                None => !before.there.contains(&it.id) && it.name == before.name,
            };
            is_new && it.about.size == Some(size) && it.about.by.as_deref() == Some(me)
        });
        Ok(ours.cloned())
    }

    fn take_file(&mut self, edit: &WikiEdit, file: FileOf) -> Result<Next, Halt> {
        self.store.put_files(std::slice::from_ref(&file))?;
        if version_of(edit).is_none() {
            // A new one has none, and search doesn't know it yet.
            let now = self.now();
            self.store.labels_of_now(&file.id, &[], now)?;
        }
        self.store.file_arrived(edit, &file)?;
        Ok(Next::Done)
    }
}

/// Confluence doesn't look at capitals, and doesn't refuse the same name with other ones: the new
/// file takes the place of the old one then, without a word.
pub(super) fn is_same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// "image 2.png" when the page has "image.png".
fn free_name(name: &str, there: &[&str]) -> String {
    let is_free = |name: &str| !there.iter().any(|it| is_same_name(it, name));
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    let numbered = (2..).map(|n| format!("{stem} {n}{ending}"));
    let mut all = std::iter::once(name.to_string()).chain(numbered);
    all.find(|it| is_free(it)).unwrap_or_else(|| name.into())
}

/// Has the files of the pictures in a text go before its publish, which comes behind them, and those
/// in a comment before that. Those whose picture is in no text that waits don't go any more.
pub(in crate::wiki) fn send_pictures(
    change: &Transaction,
    content: u64,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let id = real_id(change, content)?;
    // An editor that was open for a while still has the marks.
    change_texts(change, id, |doc| fill_in(change, id, doc))?;
    let mut wanted = Vec::new();
    for layer in layers(change, id)? {
        if layer.kind == LayerKind::Publish {
            wanted.extend(marks_of(&layer.text.doc));
        }
    }
    let of_page: HashSet<String> = wanted.iter().cloned().collect();
    let beside = rows::beside(change, id)?;
    for edit in &beside {
        wanted.extend(marks_of(&edit.data["doc"]));
    }
    let mut seen = HashSet::new();
    wanted.retain(|it| seen.insert(it.clone()));
    let mut going = HashSet::new();
    for edit in rows::edits_of(change, id)?.into_iter().chain(beside) {
        if ![FILE, COMMENT_FILE].contains(&&*edit.step) {
            continue;
        }
        if edit.step == COMMENT_FILE && of_page.contains(&edit.about) {
            // Now a publish waits for it too.
            rows::set_step(change, edit.id, FILE)?;
        }
        let is_wanted = edit.data["picture"] != true || wanted.contains(&edit.about);
        if !is_wanted && edit.is_here() {
            rows::remove(change, edit.id)?;
        } else {
            going.insert(edit.about);
        }
    }
    for mark in wanted.into_iter().filter(|it| !going.contains(it)) {
        let Some(file) = new_file(change, &mark)? else {
            put_name(change, id, &mark, None)?;
            continue;
        };
        let step = match of_page.contains(&mark) {
            true => FILE,
            false => COMMENT_FILE,
        };
        let mut own = mark.clone();
        if file.page.is_some_and(|it| it != id) {
            // Copied from another page. Confluence shows a file only on its own page.
            own = new_mark();
            copy_file(change, &mark, &own)?;
            change_texts(change, id, |doc| {
                Ok(change_pictures(doc, &mut |attrs| {
                    let is_it = mark_of(attrs) == Some(&mark);
                    is_it.then(|| Real::Media(crate::edits::waiting_id(&own)))
                }))
            })?;
        }
        goes_to(change, &own, id)?;
        let data = json!({"name": file.name, "picture": true});
        rows::insert(change, id, (step, &own), &data, now)?;
    }
    Ok(())
}

/// Puts the name of a file in the place of its picture.
fn put_name(
    change: &Transaction,
    page: u64,
    mark: &str,
    name: Option<&str>,
) -> Result<(), StoreError> {
    change_texts(change, page, |doc| {
        Ok(change_pictures(doc, &mut |attrs| {
            let name = || name.map_or_else(|| name_of(attrs), String::from);
            (mark_of(attrs) == Some(mark)).then(|| Real::Name(name()))
        }))
    })
}

/// Before the edit of a file goes, because the person took it back.
pub(super) fn take_back(change: &Transaction, edit: &WikiEdit) -> Result<(), StoreError> {
    if edit.data["cover"] == true {
        // Without its file there is no header picture either.
        for it in covers_with(change, edit.content, &edit.about)? {
            rows::remove(change, it.id)?;
        }
        return drop_file(change, &edit.about);
    }
    // Of one that can't be read nobody knows it, and a picture can't stay without its file.
    match edit.data["picture"] == true || edit.is_unreadable() {
        true => put_name(
            change,
            edit.content,
            &edit.about,
            edit.data["name"].as_str(),
        ),
        false => drop_file(change, &edit.about),
    }
}

/// The changes that make this file the header picture.
fn covers_with(
    change: &Transaction,
    content: u64,
    mark: &str,
) -> Result<Vec<WikiEdit>, StoreError> {
    let id = waiting_id(mark);
    let mut all = rows::edits_of(change, content)?;
    all.retain(|it| it.step == COVER && it.to()["id"] == *id);
    Ok(all)
}

/// The file is there, so the changes that wait for it get its real id.
fn fill_in_covers(change: &Transaction, file: &WikiEdit, media: &str) -> Result<(), StoreError> {
    let waiting = waiting_id(&file.about);
    for mut it in rows::edits_of(change, file.content)? {
        if it.step != COVER {
            continue;
        }
        for side in ["from", "to"] {
            if it.data[side]["id"] == *waiting {
                it.data[side]["id"] = media.into();
            }
        }
        rows::set_data(change, it.id, &it.data)?;
    }
    Ok(())
}

/// Has the file of a new header picture go before it, also when an undo brings that one back.
/// `false` when the file isn't here any more.
pub(super) fn send_cover(
    change: &Transaction,
    set: &Set,
    now: DateTime<Utc>,
) -> Result<bool, StoreError> {
    let Some(mark) = set.data["to"]["id"].as_str().and_then(mark_in) else {
        return Ok(true);
    };
    let Some(file) = new_file(change, mark)? else {
        return Ok(false);
    };
    let mut all = rows::edits_of(change, set.content)?.into_iter();
    if !all.any(|it| it.step == FILE && it.about == mark) {
        goes_to(change, mark, set.content)?;
        let data = json!({"name": file.name, "cover": true});
        rows::insert(change, set.content, (FILE, mark), &data, now)?;
    }
    Ok(true)
}

/// A header picture that nobody wants any more doesn't go out. An undo can still want its file, so
/// that stays until [`Store::forget_new_files`].
pub(super) fn drop_unused_covers(change: &Transaction, content: u64) -> Result<(), StoreError> {
    for it in rows::edits_of(change, content)? {
        let is_unused = it.step == FILE
            && it.data["cover"] == true
            && it.is_here()
            && covers_with(change, content, &it.about)?.is_empty();
        if is_unused {
            rows::remove(change, it.id)?;
        }
    }
    Ok(())
}

impl Store {
    /// Adds a picture to a page and makes it the header picture, once Confluence has it. Until
    /// then the cover has a [`waiting_id`]. Reads the file, so not for the thread of the screen.
    pub fn set_new_cover(
        &mut self,
        content: u64,
        (name, from): (&str, FileBytes),
        position: f64,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, FileError> {
        let mark = self.keep_file(name, from, now)?;
        let cover = Cover {
            id: waiting_id(&mark),
            position,
        };
        Ok(self.set_cover(content, Some(&cover), now)?)
    }

    /// Keeps a file for a text that isn't published yet, and gives its mark. A picture with
    /// [`waiting_id`](crate::edits::waiting_id) of that as its id is that file. It goes to
    /// Confluence with the publish of a text that has it. Reads the file, so not for the thread
    /// of the screen.
    pub fn keep_file(
        &mut self,
        name: &str,
        from: FileBytes,
        now: DateTime<Utc>,
    ) -> Result<String, FileError> {
        let mark = new_mark();
        // Confluence leaves out spaces around it, and what is before a backslash.
        let name = name_in_jira(name.trim());
        match from {
            FileBytes::Here(bytes) => {
                let about = (&*name, bytes.len() as u64);
                self.put_new_file(&mark, about, Ok(bytes), now)?;
            }
            FileBytes::Path(path) => {
                let (size, from) = FileFrom::on_disk(path)?;
                let bytes = from.read_to_keep(size)?;
                let from = bytes.as_deref().ok_or(&from);
                self.put_new_file(&mark, (&name, size), from, now)?;
            }
        }
        Ok(mark)
    }

    /// The same for a text that has these marks. When one of them is this file, that is the one.
    pub fn keep_file_once(
        &mut self,
        name: &str,
        from: FileBytes,
        marks: &[String],
        now: DateTime<Utc>,
    ) -> Result<String, FileError> {
        let mark = self.keep_file(name, from, now)?;
        let (Some(new), Some(bytes)) = (self.new_file(&mark)?, self.file_bytes(&mark)?) else {
            // Too large to look at.
            return Ok(mark);
        };
        for old in marks {
            let is_same = |it: crate::wiki::NewFile| it.name == new.name && it.size == new.size;
            if self.new_file(old)?.is_some_and(is_same)
                && self.file_bytes(old)?.as_ref() == Some(&bytes)
            {
                drop_file(&self.db, &mark)?;
                return Ok(old.clone());
            }
        }
        Ok(mark)
    }

    /// Adds a file to a page, whatever is in its text. When the page has the name already, it gets
    /// another one, such as "image 2.png". Gives the id of the edit.
    pub fn add_file(
        &mut self,
        content: u64,
        name: &str,
        from: FileBytes,
        now: DateTime<Utc>,
    ) -> Result<i64, FileError> {
        let data = json!({"name": name_in_jira(name.trim())});
        self.add_kept(content, name, from, data, now)
    }

    /// Adds a new version of a file. It keeps its name, because a text finds it by that.
    pub fn add_version(
        &mut self,
        file: &FileOf,
        from: FileBytes,
        now: DateTime<Utc>,
    ) -> Result<i64, FileError> {
        let data = json!({"name": file.name, "version_of": file.id});
        self.add_kept(file.page, &file.name, from, data, now)
    }

    fn add_kept(
        &mut self,
        content: u64,
        name: &str,
        from: FileBytes,
        data: Value,
        now: DateTime<Utc>,
    ) -> Result<i64, FileError> {
        let mark = self.keep_file(name, from, now)?;
        let change = self.change().map_err(StoreError::from)?;
        let id = real_id(&change, content)?;
        goes_to(&change, &mark, id)?;
        let edit = rows::insert(&change, id, (PAGE_FILE, &mark), &data, now)?;
        change.commit().map_err(StoreError::from)?;
        Ok(edit)
    }

    fn set_file_progress(&mut self, id: i64, new: &Progress) -> Result<(), StoreError> {
        rows::set_progress(&self.db, id, new)
    }

    fn file_arrived(&mut self, edit: &WikiEdit, file: &FileOf) -> Result<(), StoreError> {
        let change = self.change()?;
        file_is_there(&change, &edit.about, file)?;
        let before: Option<Progress> = progress(&change, edit.id)?;
        if let Some(name) = before.and_then(|it| it.title) {
            let waiting = rows::edits_of_steps(&change, &[CHANGE_FILE])?;
            // This person just chose another one.
            // One that was refused doesn't go out.
            if !waiting
                .iter()
                .any(|it| is_waiting(it) && it.about == file.id && !it.data["name"].is_null())
            {
                let data = json!({"name": name, CALLED: name});
                rows::insert(
                    &change,
                    file.page,
                    (CHANGE_FILE, &file.id),
                    &data,
                    edit.made,
                )?;
            }
        }
        match edit.data["cover"] == true {
            true => fill_in_covers(&change, edit, &file.media)?,
            false if edit.data["picture"] == true => {}
            false => drop_file(&change, &edit.about)?,
        }
        rows::remove(&change, edit.id)?;
        Ok(change.commit()?)
    }
}
