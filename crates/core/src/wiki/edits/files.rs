//! New files, and the pictures in texts that wait for them.
//!
//! A text has a file by an id that only exists when the file is there. Until then a picture has a
//! mark, as in Jira, and its file goes before the text.

use std::{cell::Cell, collections::HashSet, io, path::Path};

use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Arrived, COMMENT_FILE, FILE, Next, Place, Step, Why, WikiEdit, comments::marks_of};
use crate::{
    api::{ApiError, Failed},
    edits::{FileFrom, Outgoing, Real, change_pictures, mark_of, name_in_jira, name_of, new_mark},
    store::StoreError,
    wiki::{
        Asked, FileOf, LayerKind, Life, Store,
        calls::files,
        store::{
            change_texts, copy_file, drop_file,
            edits::{self as rows, progress},
            file_is_there, fill_in, goes_to, layers, new_file, real_id,
        },
        sync::{Halt, WikiSyncer},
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

/// What went out, to find it back without an answer.
#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// The files that the page had before that.
    there: Vec<String>,
    /// The one that was free.
    name: String,
}

pub(super) struct File;

impl Step for File {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(file) = to.store.new_file(&edit.about)? else {
            return Ok(super::refuse(Why::FileChanged));
        };
        let page = match to.look_at(edit.content)? {
            Place::Here(page, _) => page,
            Place::Not(Why::Trashed) if edit.data["restore"] == true => {
                return match to.bring_back(edit.content)? {
                    true => self.send(to, edit),
                    false => Ok(super::refuse(Why::Trashed)),
                };
            }
            Place::Not(why) => return Ok(super::refuse(why)),
        };
        if edit.data["restore"] == true {
            // It is back, and that was asked for once.
            to.store.is_restored(edit.id)?;
        }
        // Confluence only finds a draft when it is asked for one, and nothing else then.
        let of = match page.status {
            Life::Draft => "?status=draft",
            _ => "",
        };
        let path = files::place(page.id, of);
        let (kind, id) = (page.kind, page.id);
        for _ in 0..AGAIN {
            let there = to.ask(|client| files::of_page(client, kind, id))?;
            if edit.may_have_arrived
                && let Some(ours) = to.find_file(edit, file.size, &there)?
            {
                return to.take_file(edit, ours);
            }
            let names: Vec<&str> = there.iter().map(|it| &*it.file.name).collect();
            let name = free_name(&file.name, &names);
            let progress = Progress {
                there: there.iter().map(|it| it.file.id.clone()).collect(),
                name: name.clone(),
            };
            to.store.set_file_progress(edit.id, &progress)?;
            let bytes = to.store.file_bytes(&edit.about)?;
            let from = file.place.clone().map(serde_json::from_value::<FileFrom>);
            let has_changed = Cell::new(false);
            let stop = to.way.stop_sign();
            // ponytail: sync of Confluence stands still while a file goes out. A thread of its own,
            // with its progress, comes with the list of files (C32).
            let sent = to.write_with(edit, |client| {
                let outgoing = match (&bytes, &from) {
                    (Some(bytes), _) => Some(Outgoing::of(bytes.clone(), stop.clone())),
                    (None, Some(Ok(FileFrom::Disk { path, modified }))) => {
                        Outgoing::from_disk(path.clone(), file.size, *modified, stop.clone())
                    }
                    _ => None,
                };
                let Some(mut outgoing) = outgoing else {
                    has_changed.set(true);
                    let why = ApiError::Unexpected("a file that isn't there".into());
                    return Err(Failed::new(why, false));
                };
                let size = outgoing.size;
                let answer = client.upload(&path, &name, size, &mut outgoing);
                has_changed.set(outgoing.has_changed);
                answer.map_err(|failed| Failed {
                    // Confluence never got all of it.
                    may_have_arrived: failed.may_have_arrived && !outgoing.has_changed,
                    ..failed
                })
            });
            to.way.check_stop()?;
            if has_changed.get() {
                return Ok(super::refuse(Why::FileChanged));
            }
            match sent {
                Ok(None) => return Ok(Next::Dropped),
                Ok(Some(answer)) => {
                    let new = files::read_new(page.id, &answer);
                    let unreadable = || Asked::Unexpected("a new file without its ids".into());
                    return to.take_file(edit, new.ok_or_else(unreadable)?);
                }
                Err(halt @ Halt::Asked(Asked::Refused { status: 400, .. })) => {
                    let there = to.ask(|client| files::of_page(client, kind, id))?;
                    if let Some(ours) = to.find_file(edit, file.size, &there)? {
                        return to.take_file(edit, ours);
                    }
                    let is_taken = there.iter().any(|it| is_same_name(&it.file.name, &name));
                    if !is_taken {
                        return Err(halt);
                    }
                }
                Err(halt) => return Err(halt),
            }
        }
        Ok(Next::Later(std::time::Duration::from_secs(30)))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(file) = to.store.new_file(&edit.about)? else {
            return Ok(Arrived::No);
        };
        let Some((page, _)) = to.look_anywhere(edit.content)? else {
            // It says why.
            return Ok(Arrived::No);
        };
        let there = to.ask(|client| files::of_page(client, page.kind, page.id))?;
        Ok(match to.find_file(edit, file.size, &there)? {
            Some(ours) => {
                to.take_file(edit, ours)?;
                Arrived::Yes
            }
            None => Arrived::NotYet,
        })
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

impl WikiSyncer {
    /// The one that a request without an answer made: it wasn't there before.
    fn find_file(
        &self,
        edit: &WikiEdit,
        size: u64,
        there: &[files::Found],
    ) -> Result<Option<FileOf>, Halt> {
        let before: Progress = progress(&self.store.db, edit.id)?.unwrap_or_default();
        let me = self.way.site.account_id();
        let ours = there.iter().find(|it| {
            !before.there.contains(&it.file.id)
                && it.file.name == before.name
                && it.size == size
                && it.by.as_deref() == Some(me)
        });
        Ok(ours.map(|it| it.file.clone()))
    }

    fn take_file(&mut self, edit: &WikiEdit, file: FileOf) -> Result<Next, Halt> {
        self.store.put_files(std::slice::from_ref(&file))?;
        self.store.file_arrived(edit, &file)?;
        Ok(Next::Done)
    }
}

/// Confluence doesn't look at capitals, and doesn't refuse the same name with other ones: the new
/// file takes the place of the old one then, without a word.
fn is_same_name(a: &str, b: &str) -> bool {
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

impl Store {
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

    /// Adds a file to a page, whatever is in its text. Gives the id of the edit.
    pub fn add_file(
        &mut self,
        content: u64,
        name: &str,
        from: FileBytes,
        now: DateTime<Utc>,
    ) -> Result<i64, FileError> {
        let mark = self.keep_file(name, from, now)?;
        let change = self.change().map_err(StoreError::from)?;
        let id = real_id(&change, content)?;
        goes_to(&change, &mark, id)?;
        let data = json!({"name": name_in_jira(name.trim())});
        let edit = rows::insert(&change, id, (FILE, &mark), &data, now)?;
        change.commit().map_err(StoreError::from)?;
        Ok(edit)
    }

    fn set_file_progress(&mut self, id: i64, new: &Progress) -> Result<(), StoreError> {
        rows::set_progress(&self.db, id, new)
    }

    fn file_arrived(&mut self, edit: &WikiEdit, file: &FileOf) -> Result<(), StoreError> {
        let change = self.change()?;
        file_is_there(&change, &edit.about, file)?;
        if edit.data["picture"] != true {
            drop_file(&change, &edit.about)?;
        }
        rows::remove(&change, edit.id)?;
        Ok(change.commit()?)
    }
}
