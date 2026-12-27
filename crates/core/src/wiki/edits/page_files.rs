//! The files of a page or a space as a list shows them, and what changes about one: its name,
//! comment, page and labels. Confluence doesn't look whether the page has a name already, and then
//! it has two of them that a text can't tell apart. So Jirst looks.

#[cfg(test)]
mod tests;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, CHANGE_FILE, DELETE_FILE, FILE_LABEL, Next, NotNow, PAGE_FILE, Step, Why, WikiEdit,
    WikiState,
    comments::Turn,
    files::{is_same_name, take_back, version_of},
    label, read_data, refuse, rows, step,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        AboutFile, Asked, FileOf, FilesOf, Life, Store, Version,
        calls::{V1, V2, address, files},
        store::{new_file, read_content, real_id},
        sync::{Halt, WikiEvent, WikiSyncer},
    },
};

/// What the file is called when someone changes it, for when it is gone.
pub(super) const CALLED: &str = "file";
/// The setting with the edits that someone heard of.
const TOLD: &str = "files.stopped";
const STEPS: [&str; 4] = [PAGE_FILE, CHANGE_FILE, DELETE_FILE, FILE_LABEL];
/// In letters. Confluence gives an error that says nothing for a longer one.
const LONGEST_NAME: usize = 255;

/// What becomes of a file. What isn't in here stays.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u64>,
}

impl FileChange {
    fn lay(&self, on: &mut FileOf) {
        if let Some(name) = &self.name {
            on.name = name.clone();
        }
        if let Some(comment) = &self.comment {
            on.about.comment = comment.clone();
        }
        on.page = self.page.unwrap_or(on.page);
    }

    fn is_in(&self, file: &FileOf) -> bool {
        let mut new = file.clone();
        self.lay(&mut new);
        new == *file
    }
}

/// A file in a list, with what waits laid over it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct FileRow {
    /// For one that Confluence doesn't have, the id is its mark.
    pub file: FileOf,
    /// The page that Confluence has it on. Another one than that of `file` while it moves.
    pub on: u64,
    pub labels: Vec<String>,
    /// Whether Jirst ever got its labels. Otherwise there can be more than those.
    pub knows_labels: bool,
    /// Someone deleted it in Confluence, and there is still a change of it here.
    pub is_gone: bool,
    /// It waits for a change of its page that stopped.
    pub is_held: bool,
    /// What Confluence doesn't have of it yet, in order. What was refused is in here, and doesn't
    /// show in the rest.
    pub edits: Vec<WikiEdit>,
}

impl FileRow {
    /// Whether Confluence doesn't have it: not yet, or not any more.
    pub fn is_new(&self) -> bool {
        let is_own = |it: &WikiEdit| it.about == self.file.id && it.step == PAGE_FILE;
        self.is_gone || self.edits.iter().any(is_own)
    }
}

/// What of a file didn't get to Confluence.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum StoppedAbout {
    /// The file, or a new version of it.
    File,
    Change,
    Delete,
}

/// A change of a file that needs someone to look at it.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct StoppedFile {
    pub page: u64,
    pub name: String,
    /// Its id, or the mark of a new one.
    pub file: String,
    pub about: StoppedAbout,
    pub state: WikiState,
}

pub(super) fn is_about_file(edit: &WikiEdit) -> bool {
    STEPS.contains(&&*edit.step)
}

/// The file on the site that an edit is about. `None` for a new one.
fn file_of(edit: &WikiEdit) -> Option<&str> {
    match &*edit.step {
        PAGE_FILE => version_of(edit),
        _ => edit.about.split(' ').next(),
    }
}

pub(super) fn is_waiting(edit: &WikiEdit) -> bool {
    matches!(edit.state, WikiState::Waiting | WikiState::Sending)
}

/// A file waits for an earlier change of the same one. And it waits for a change of its page, or of
/// the one that it moves to, that can decide who sees it.
pub(super) fn turn(db: &Connection, edit: &WikiEdit) -> Result<Turn, StoreError> {
    if let Some(own) = file_of(edit) {
        let all = rows::edits_of_steps(db, &STEPS)?;
        let is_first =
            |it: &WikiEdit| it.id < edit.id && is_waiting(it) && file_of(it) == Some(own);
        if all.iter().any(is_first) {
            return Ok(Turn::Waits);
        }
    }
    if edit.step == DELETE_FILE {
        return Ok(Turn::Now);
    }
    Ok(match holds(db, edit, |_| true)? {
        true => Turn::Waits,
        false => Turn::Now,
    })
}

/// Whether one of these earlier changes of its page, or of the page that the file moves to, can
/// decide who sees it.
fn holds(
    db: &Connection,
    edit: &WikiEdit,
    of: impl Fn(&WikiEdit) -> bool,
) -> Result<bool, StoreError> {
    for page in [Some(edit.content), edit.data["page"].as_u64()]
        .into_iter()
        .flatten()
    {
        let holds = |it: &WikiEdit| {
            it.id < edit.id && of(it) && step(&it.step).is_none_or(|step| step.holds_comments())
        };
        if rows::edits_of(db, page)?.iter().any(holds) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct ChangeFile;

impl Step for ChangeFile {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let want: FileChange = read_data(edit)?;
        let Some(now) = to.file_on_site(&edit.about)? else {
            return Ok(refuse(Why::FileGone));
        };
        if want.is_in(&now) {
            return Ok(Next::Done);
        }
        let mut new = now.clone();
        want.lay(&mut new);
        let page = match to.look_anywhere(new.page)? {
            None => return Ok(refuse(Why::Gone)),
            Some((page, _)) if page.status == Life::Trashed => return Ok(refuse(Why::Trashed)),
            Some((page, _)) => page,
        };
        if new.name != now.name || new.page != now.page {
            let there = to.ask(|client| files::of_page(client, page.kind, page.id))?;
            if is_taken(&there, &now.id, &new.name) {
                return Ok(refuse(Why::FileTaken));
            }
        }
        let mut body = json!({
            "id": now.id, "type": "attachment", "version": {"number": now.version.number},
        });
        if new.name != now.name {
            body["title"] = json!(new.name);
        }
        if new.about.comment != now.about.comment {
            body["metadata"] = json!({"comment": new.about.comment});
        }
        if new.page != now.page {
            body["container"] = json!({"id": new.page.to_string(), "type": page.kind.name()});
        }
        let path = files::place_of(now.page, &now.id).map_err(|_| Asked::Gone)?;
        to.change_file(edit, Method::PUT, &path, &body)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let want: FileChange = read_data(edit)?;
        Ok(match to.file_on_site(&edit.about)? {
            // It says why.
            None => Arrived::No,
            Some(now) => Arrived::when(want.is_in(&now)),
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.take_from_site(&edit.about)?;
        Ok(Next::Done)
    }
}

pub(super) struct DeleteFile;

impl Step for DeleteFile {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        if to.file_on_site(&edit.about)?.is_none() {
            return Ok(Next::Done);
        }
        let path = format!("{V2}/attachments/{}", edit.about);
        to.change_file(edit, Method::DELETE, &path, &Value::Null)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(Arrived::when(to.file_on_site(&edit.about)?.is_none()))
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.take_from_site(&edit.about)?;
        Ok(Next::Done)
    }
}

pub(super) struct FileLabel;

impl FileLabel {
    fn parts(edit: &WikiEdit) -> Result<(&str, &str), StoreError> {
        edit.about.split_once(' ').ok_or(StoreError::Damaged)
    }
}

impl Step for FileLabel {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (id, name) = FileLabel::parts(edit)?;
        if to.file_on_site(id)?.is_none() {
            return Ok(refuse(Why::FileGone));
        }
        let path = format!("{V1}/content/{id}/label");
        if edit.is_on() {
            let body = json!([{"prefix": "global", "name": name}]);
            return to.change_file(edit, Method::POST, &path, &body);
        }
        if !to
            .ask(|client| files::labels(client, id))?
            .iter()
            .any(|it| it == name)
        {
            return Ok(Next::Done);
        }
        let path = address(&path, &[("name", name)]);
        to.change_file(edit, Method::DELETE, &path, &Value::Null)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let (id, name) = FileLabel::parts(edit)?;
        if to.file_on_site(id)?.is_none() {
            // It says why.
            return Ok(Arrived::No);
        }
        let labels = to.ask(|client| files::labels(client, id))?;
        Ok(Arrived::when(
            labels.iter().any(|it| it == name) == edit.is_on(),
        ))
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let (id, _) = FileLabel::parts(edit)?;
        let labels = to.ask(|client| files::labels(client, id))?;
        let now = to.now();
        to.store.labels_of_now(id, &labels, now)?;
        Ok(Next::Done)
    }
}

impl WikiSyncer {
    /// A file as the site has it now. `None` when it is gone or in the trash.
    pub(super) fn file_on_site(&mut self, id: &str) -> Result<Option<FileOf>, Halt> {
        let found = self.ask(|client| files::one(client, id))?;
        if found.is_none() {
            // A login that stopped working must not look like a file that is gone.
            self.check_sign_in()?;
        }
        Ok(found)
    }

    /// Has the copy get what the site has of a file now.
    fn take_from_site(&mut self, id: &str) -> Result<(), Halt> {
        match self.file_on_site(id)? {
            Some(file) => {
                self.store.put_files(std::slice::from_ref(&file))?;
                self.way.tell(WikiEvent::Changed(vec![file.page]));
            }
            None => self.store.remove_files(&[id.into()])?,
        }
        Ok(())
    }

    /// Sends a change of a file that was there just now.
    fn change_file(
        &mut self,
        edit: &WikiEdit,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<Next, Halt> {
        match self.write(edit, method, path, body) {
            Ok(Some(_)) => Ok(Next::Done),
            Ok(None) => Ok(Next::Dropped),
            // It says the same for what this person may not do.
            Err(Halt::Asked(Asked::Gone)) => {
                let id = file_of(edit).unwrap_or_default();
                Ok(refuse(match self.file_on_site(id)? {
                    Some(_) => Why::NotAllowed,
                    None => Why::FileGone,
                }))
            }
            Err(halt) => Err(halt),
        }
    }
}

fn data_of(new: &FileChange, file: &FileOf) -> Result<Value, StoreError> {
    let mut data = serde_json::to_value(new).map_err(|_| StoreError::Damaged)?;
    data[CALLED] = json!(file.name);
    Ok(data)
}

fn is_taken(there: &[FileOf], own: &str, name: &str) -> bool {
    there
        .iter()
        .any(|it| it.id != own && is_same_name(&it.name, name))
}

/// Whether a text names this file: a picture by its id, and a macro by its name.
fn has_file(doc: &Value, file: &FileOf) -> bool {
    match doc {
        Value::String(it) => *it == file.media || *it == file.name,
        Value::Array(all) => all.iter().any(|it| has_file(it, file)),
        // Words that are the same as the name are only words.
        Value::Object(all) => all
            .iter()
            .any(|(key, it)| key != "text" && has_file(it, file)),
        _ => false,
    }
}

/// A row for a file that Confluence doesn't have, as far as a change of it tells.
fn gone_row(id: &str, edit: &WikiEdit) -> FileRow {
    let name = edit.data[match &*edit.step {
        PAGE_FILE => "name",
        _ => CALLED,
    }]
    .as_str();
    FileRow {
        on: edit.content,
        file: FileOf {
            id: id.into(),
            page: edit.content,
            name: name.unwrap_or("A file").into(),
            kind: String::new(),
            media: String::new(),
            version: Version {
                number: 1,
                at: edit.made,
            },
            about: AboutFile::default(),
        },
        labels: Vec::new(),
        knows_labels: true,
        is_gone: true,
        is_held: false,
        edits: Vec::new(),
    }
}

impl Store {
    /// The files of a page or space with what waits: new ones, other names, comments, labels and
    /// pages, and without those that are being deleted.
    pub fn file_rows(&self, of: FilesOf) -> Result<Vec<FileRow>, StoreError> {
        let of = match of {
            FilesOf::Page(page) => FilesOf::Page(real_id(&self.db, page)?),
            space => space,
        };
        let is_in = |page: u64| {
            Ok::<_, StoreError>(match of {
                FilesOf::Page(own) => page == own,
                FilesOf::Space(space) => self.space_of(page)? == Some(space),
            })
        };
        let row = |(file, labels): (FileOf, Option<Vec<String>>)| FileRow {
            on: file.page,
            file,
            knows_labels: labels.is_some(),
            labels: labels.unwrap_or_default(),
            is_gone: false,
            is_held: false,
            edits: Vec::new(),
        };
        let mut all: Vec<FileRow> = self.files_with_labels(of)?.into_iter().map(row).collect();
        let edits = rows::edits_of_steps(&self.db, &STEPS)?;
        for edit in &edits {
            if edit.step == CHANGE_FILE
                && let Some(page) = edit.data["page"].as_u64()
                && is_in(page)?
                && !all.iter().any(|it| it.file.id == edit.about)
            {
                all.extend(self.file_with_labels(&edit.about)?.map(row));
            }
        }
        let mut deleted = Vec::new();
        for edit in edits {
            let id = file_of(&edit).map(String::from);
            let Some(id) = id else {
                if is_in(edit.content)? {
                    all.push(self.new_row(edit)?);
                }
                continue;
            };
            let at = match all.iter().position(|it| it.file.id == id) {
                Some(at) => at,
                // Its file went, and nobody would hear that this never arrived.
                None if edit.step != DELETE_FILE
                    && is_in(edit.content)?
                    && self.file_with_labels(&id)?.is_none() =>
                {
                    all.push(gone_row(&id, &edit));
                    all.len() - 1
                }
                None => continue,
            };
            let it = &mut all[at];
            // A file that is gone stays where it was, so that the change is found there.
            if edit.is_going() && !it.is_gone {
                match &*edit.step {
                    CHANGE_FILE => read_data::<FileChange>(&edit)?.lay(&mut it.file),
                    DELETE_FILE => deleted.push(id),
                    FILE_LABEL => {
                        let (_, name) = FileLabel::parts(&edit)?;
                        it.labels.retain(|it| it != name);
                        if edit.is_on() {
                            it.labels.push(name.into());
                        }
                    }
                    _ => {}
                }
            }
            it.edits.push(edit);
        }
        all.retain(|it| !deleted.contains(&it.file.id));
        let mut left = Vec::new();
        for mut it in all {
            if is_in(it.file.page)? {
                for edit in &it.edits {
                    it.is_held |= edit.state == WikiState::Waiting
                        && edit.step != DELETE_FILE
                        && holds(&self.db, edit, |it| !is_waiting(it))?;
                }
                left.push(it);
            }
        }
        Ok(left)
    }

    fn new_row(&self, edit: WikiEdit) -> Result<FileRow, StoreError> {
        let file = new_file(&self.db, &edit.about)?;
        let mut row = gone_row(&edit.about, &edit);
        if let Some(file) = file {
            row.file.name = file.name;
            row.file.about.size = Some(file.size);
        }
        row.is_gone = false;
        row.edits = vec![edit];
        Ok(row)
    }

    /// Someone chose something else while this change of a file was on its way, and then it was
    /// refused. "Try again" must not bring that back.
    pub(super) fn leave_to_later(&mut self, edit: &WikiEdit) -> Result<(), StoreError> {
        if edit.step != CHANGE_FILE {
            return Ok(());
        }
        let change = self.change()?;
        let mut data = edit.data.clone();
        for later in rows::edits_of_steps(&change, &[CHANGE_FILE])? {
            if later.id > edit.id && later.about == edit.about && is_waiting(&later) {
                for field in ["name", "comment", "page"] {
                    if !later.data[field].is_null() {
                        data[field] = Value::Null;
                    }
                }
            }
        }
        if data != edit.data {
            let left: FileChange = serde_json::from_value(data).map_err(|_| StoreError::Damaged)?;
            match left == FileChange::default() {
                true => rows::remove(&change, edit.id)?,
                false => {
                    let mut left = serde_json::to_value(&left).map_err(|_| StoreError::Damaged)?;
                    left[CALLED] = edit.data[CALLED].clone();
                    rows::set_data(&change, edit.id, &left)?;
                }
            }
        }
        Ok(change.commit()?)
    }

    /// What stopped about files since the last time that someone asked this, also before a restart.
    pub fn files_that_stopped(&mut self) -> Result<Vec<StoppedFile>, StoreError> {
        let all = rows::edits_of_steps(&self.db, &STEPS)?;
        let all: Vec<_> = all.into_iter().filter(|it| !is_waiting(it)).collect();
        let ids: Vec<i64> = all.iter().map(|it| it.id).collect();
        let ids = serde_json::to_string(&ids).map_err(|_| StoreError::Damaged)?;
        let told = self.setting(TOLD)?;
        if told.as_deref().unwrap_or("[]") == ids {
            return Ok(Vec::new());
        }
        self.set_setting(TOLD, &ids)?;
        let told: Vec<i64> = told
            .and_then(|it| serde_json::from_str(&it).ok())
            .unwrap_or_default();
        let new = all.into_iter().filter(|it| !told.contains(&it.id));
        let mut stopped = Vec::new();
        for edit in new {
            let mut name = gone_row("", &edit).file.name;
            if let Some(id) = file_of(&edit)
                && let Some((file, _)) = self.file_with_labels(id)?
            {
                name = file.name;
            }
            stopped.push(StoppedFile {
                page: edit.content,
                name,
                file: file_of(&edit).unwrap_or(&edit.about).into(),
                about: match &*edit.step {
                    PAGE_FILE => StoppedAbout::File,
                    DELETE_FILE => StoppedAbout::Delete,
                    _ => StoppedAbout::Change,
                },
                state: edit.state,
            });
        }
        Ok(stopped)
    }

    /// Whether the page of a file names it: in its text, in what this person wrote on it, or in a
    /// comment.
    // ponytail: another page can show the file too. Looking there reads every text of the site.
    pub fn is_file_used(&self, file: &FileOf) -> Result<bool, StoreError> {
        let mut docs: Vec<Value> = self
            .layers(file.page)?
            .into_iter()
            .map(|it| it.text.doc)
            .collect();
        docs.extend(self.shown(file.page)?.map(|it| it.doc));
        docs.extend(self.comments(file.page)?.into_iter().map(|it| it.doc));
        let waiting = rows::beside(&self.db, file.page)?;
        docs.extend(waiting.into_iter().map(|it| it.data["doc"].clone()));
        Ok(docs.iter().any(|it| has_file(it, file)))
    }

    /// Gives a file another name, comment or page. Gives `None` when that is what it has already.
    pub fn change_file(
        &mut self,
        id: &str,
        mut new: FileChange,
        now: DateTime<Utc>,
    ) -> Result<Result<Option<i64>, NotNow>, StoreError> {
        let Some((file, _)) = self.file_with_labels(id)? else {
            return Ok(Err(NotNow::NoFile));
        };
        if let Some(name) = &mut new.name {
            *name = name.trim().into();
            if name.is_empty() {
                return Ok(Err(NotNow::NoFileName));
            }
            if name.chars().count() > LONGEST_NAME {
                return Ok(Err(NotNow::LongFileName));
            }
        }
        if let Some(page) = &mut new.page {
            *page = real_id(&self.db, *page)?;
            if is_new(*page) || read_content(&self.db, *page)?.is_none() {
                return Ok(Err(NotNow::NotPublished));
            }
        }
        // What waits goes along with it. What was refused doesn't, because nobody asked for it again,
        // but what is chosen now takes the place of it.
        let mut old = rows::edits_of_steps(&self.db, &[CHANGE_FILE])?;
        old.retain(|it| it.about == id);
        let (mut shown, mut before) = (file.clone(), FileChange::default());
        let mut refused = Vec::new();
        for it in &old {
            let data: FileChange = read_data(it).unwrap_or_default();
            if it.is_going() {
                data.lay(&mut shown);
            }
            if !it.is_here() {
                continue;
            }
            if it.state == WikiState::Waiting {
                before = FileChange {
                    name: data.name.or(before.name),
                    comment: data.comment.or(before.comment),
                    page: data.page.or(before.page),
                };
            } else {
                let left = FileChange {
                    name: data.name.filter(|_| new.name.is_none()),
                    comment: data.comment.filter(|_| new.comment.is_none()),
                    page: data.page.filter(|_| new.page.is_none()),
                };
                refused.push((it.id, left));
            }
        }
        old.retain(|it| it.is_here() && it.state == WikiState::Waiting);
        let new = FileChange {
            name: new.name.or(before.name),
            comment: new.comment.or(before.comment),
            page: new.page.or(before.page),
        };
        let mut after = shown.clone();
        new.lay(&mut after);
        if (after.page, &after.name) != (file.page, &file.name) {
            let there = self.file_rows(FilesOf::Page(after.page))?;
            let there = there.into_iter().filter(|it| !it.is_gone);
            let there: Vec<FileOf> = there.map(|it| it.file).collect();
            if is_taken(&there, id, &after.name) {
                return Ok(Err(NotNow::FileTaken));
            }
        }
        let change = self.change()?;
        for it in &old {
            rows::remove(&change, it.id)?;
        }
        for (old, left) in refused {
            match left == FileChange::default() {
                true => rows::remove(&change, old)?,
                false => rows::set_data(&change, old, &data_of(&left, &file)?)?,
            }
        }
        // One that is on its way can still make it differ.
        let is_on_its_way = rows::edits_of_steps(&change, &[CHANGE_FILE])?
            .iter()
            .any(|it| it.about == id && is_waiting(it));
        let made = match new.is_in(&file) && !is_on_its_way {
            true => None,
            false => {
                let data = data_of(&new, &file)?;
                Some(rows::insert(
                    &change,
                    file.page,
                    (CHANGE_FILE, id),
                    &data,
                    now,
                )?)
            }
        };
        change.commit()?;
        Ok(Ok(made))
    }

    /// Puts a file in the trash of its space. What waits for it and didn't go out goes away.
    pub fn delete_file(&mut self, id: &str, now: DateTime<Utc>) -> Result<Option<i64>, StoreError> {
        let Some((file, _)) = self.file_with_labels(id)? else {
            return Ok(None);
        };
        let change = self.change()?;
        for it in rows::edits_of_steps(&change, &STEPS)? {
            if file_of(&it) == Some(id) && it.is_here() {
                if it.step == PAGE_FILE {
                    take_back(&change, &it)?;
                }
                rows::remove(&change, it.id)?;
            }
        }
        let made = rows::insert(
            &change,
            file.page,
            (DELETE_FILE, id),
            &json!({CALLED: file.name}),
            now,
        )?;
        change.commit()?;
        Ok(Some(made))
    }

    /// Adds and removes labels of a file, and leaves those that others added alone.
    pub fn label_file(
        &mut self,
        id: &str,
        add: &[&str],
        remove: &[&str],
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let Some((file, _)) = self.file_with_labels(id)? else {
            return Ok(Err(NotNow::NoFile));
        };
        let mut all: Vec<(String, bool)> =
            remove.iter().map(|it| (it.to_string(), false)).collect();
        for typed in add {
            match label(typed) {
                Ok(name) if name.is_empty() => {}
                Ok(name) => all.push((name, true)),
                Err(why) => return Ok(Err(why)),
            }
        }
        let change = self.change()?;
        for (name, is_on) in all {
            let about = format!("{id} {name}");
            for old in rows::edits_of_steps(&change, &[FILE_LABEL])? {
                if old.about == about && old.is_here() {
                    rows::remove(&change, old.id)?;
                }
            }
            // Also when the copy says that it is so already: that can be old.
            let data = json!({"from": !is_on, "to": is_on, CALLED: file.name});
            rows::insert(&change, file.page, (FILE_LABEL, &about), &data, now)?;
        }
        change.commit()?;
        Ok(Ok(()))
    }
}
