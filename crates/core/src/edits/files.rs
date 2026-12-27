//! Files that go to Jira, and the pictures in texts that wait for them.
//!
//! Jira takes a picture in a text only by the id that its media store gives it, and only on the work
//! item that has the file. So the text waits for the file. Until then the picture has a mark.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Change, Edit, EditError, EditState, NewItem, OWN, Person, is_new,
    send::{Next, refuse},
    stored::{
        STILL_WORKING, add, delete, edits_of, fail, failed_among, go_again, read_edit, read_edits,
        reason_behind, refresh_facts, set_after, undo, waiting_for, write,
    },
};
use crate::{
    api::{ApiError, Client, Failed, list, text},
    files::Files,
    store::{Store, StoreError, read_setting},
    sync::{Command, SyncError, SyncEvent, Syncer},
};

/// What the id of a picture starts with while its file isn't in Jira.
const WAITING: &str = "jirst:";
/// A larger file stays where it is until it is sent.
const LARGEST_KEPT: u64 = 100 * 1024 * 1024;
/// The largest file that Jira takes on this site, in bytes.
pub(crate) const UPLOAD_LIMIT: &str = "site.upload_limit";
/// The work item that someone is making. The app keeps it here.
const BEING_MADE: &str = "app.create";
pub(crate) const FILE_CHANGED: &str = "The file isn't there any more, or it changed";

/// Where the bytes of a file are until Jira has them.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum FileFrom {
    /// In [`Files`], from [`Files::keep`].
    Kept(i64),
    /// Too large to keep.
    Disk {
        path: PathBuf,
        modified: DateTime<Utc>,
    },
    /// Of another work item. Fetched just before it is uploaded again, and kept from then on.
    Jira { attachment: String },
}

impl FileFrom {
    /// Keeps a file as it is now, unless it is too large for that. Gives its size too.
    pub fn of(path: &Path, files: &mut Files) -> io::Result<(u64, FileFrom)> {
        let (size, from) = FileFrom::on_disk(path)?;
        let from = match from.read_to_keep(size)? {
            Some(bytes) => FileFrom::Kept(files.keep(&bytes).map_err(io::Error::other)?),
            None => from,
        };
        Ok((size, from))
    }

    /// A file where it is now, with its size. Quick enough for the screen. An error for a folder.
    pub fn on_disk(path: &Path) -> io::Result<(u64, FileFrom)> {
        let (size, modified) = look_at(path)?;
        let path = path.to_path_buf();
        Ok((size, FileFrom::Disk { path, modified }))
    }

    /// The bytes of a file on the disk, for [`Files::keep`] and then [`Store::file_is_kept`]. `None`
    /// when it is too large for that, or isn't on the disk. An error when it isn't what it was.
    pub fn read_to_keep(&self, size: u64) -> io::Result<Option<Vec<u8>>> {
        let FileFrom::Disk { path, modified } = self else {
            return Ok(None);
        };
        if size > LARGEST_KEPT {
            return Ok(None);
        }
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != size || look_at(path)? != (size, *modified) {
            return Err(io::Error::other(FILE_CHANGED));
        }
        Ok(Some(bytes))
    }
}

/// A file for a text that isn't saved yet, or for a new work item that isn't made yet. The local
/// copy has it by its mark, see [`Store::add_new_file`].
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct NewFile {
    pub name: String,
    pub size: u64,
    pub from: FileFrom,
}

/// The id of the picture of a file that isn't in Jira, from its mark.
pub fn waiting_id(mark: &str) -> String {
    format!("{WAITING}{mark}")
}

/// The mark in the id of a picture. `None` when Jira has its file.
pub fn mark_in(id: &str) -> Option<&str> {
    id.strip_prefix(WAITING)
}

fn look_at(path: &Path) -> io::Result<(u64, DateTime<Utc>)> {
    let about = fs::metadata(path)?;
    if !about.is_file() {
        return Err(io::ErrorKind::IsADirectory.into());
    }
    Ok((about.len(), about.modified()?.into()))
}

/// A mark for [`Change::AddFile`]. A picture in a text that waits for that file is a `media` node
/// with id `jirst:<mark>`. The file goes along with the text when [`Store::add_new_file`] has it.
/// Otherwise add it in one chain with the text. A text on its own would go to Jira with the name in
/// place of the picture, and a file that is in no text goes away with the next change to a text.
pub fn new_mark() -> String {
    // The system can always give these.
    let random = getrandom::u64().expect("no random numbers");
    let more = getrandom::u64().expect("no random numbers");
    format!("{random:016x}{more:016x}")
}

/// A name as Jira keeps it. Otherwise nobody could find the file back by its name.
pub fn name_in_jira(name: &str) -> String {
    let changes = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    let name: String = name
        .chars()
        .map(|c| if changes(c) { '_' } else { c })
        .collect();
    if name.is_empty() { "file".into() } else { name }
}

// Pictures in texts.

/// What becomes of a picture in a text.
#[derive(Clone)]
pub(crate) enum Real {
    /// It gets this id.
    Media(String),
    /// The same in Confluence, where it also says which page has the file.
    OnPage {
        media: String,
        page: u64,
        /// For a picture that doesn't say its own.
        size: Option<(usize, usize)>,
    },
    /// This name takes its place.
    Name(String),
}

/// Goes over the files of this site in a text, in order. Tells whether that changed anything.
pub(crate) fn change_pictures(
    value: &mut Value,
    f: &mut impl FnMut(&Value) -> Option<Real>,
) -> bool {
    match value {
        Value::Object(fields) => {
            let mut changed = false;
            for value in fields.values_mut() {
                changed |= change_pictures(value, f);
            }
            changed
        }
        Value::Array(nodes) => {
            let mut changed = false;
            let mut all = Vec::with_capacity(nodes.len());
            for mut node in std::mem::take(nodes) {
                match node["type"].as_str() {
                    Some("mediaSingle" | "mediaGroup") => {
                        let (one, after) = change_holder(&mut node, f);
                        changed |= one;
                        all.extend((!node.is_null()).then_some(node));
                        all.extend(after);
                    }
                    Some("mediaInline") => {
                        match change_picture(&mut node, f) {
                            Some(None) => changed = true,
                            Some(Some(name)) => {
                                changed = true;
                                node = json!({"type": "text", "text": name});
                            }
                            None => {}
                        }
                        all.push(node);
                    }
                    _ => {
                        changed |= change_pictures(&mut node, f);
                        all.push(node);
                    }
                }
            }
            *nodes = all;
            changed
        }
        _ => false,
    }
}

/// The block around pictures. It becomes null when none is left. Gives the names of the others,
/// each in a paragraph.
fn change_holder(
    holder: &mut Value,
    f: &mut impl FnMut(&Value) -> Option<Real>,
) -> (bool, Vec<Value>) {
    let (mut changed, mut after) = (false, Vec::new());
    let paragraph = |content: Value| json!({"type": "paragraph", "content": content});
    if let Some(content) = holder["content"].as_array_mut() {
        content.retain_mut(|node| match change_picture(node, f) {
            Some(Some(name)) => {
                changed = true;
                after.push(paragraph(json!([{"type": "text", "text": name}])));
                false
            }
            other => {
                changed |= other.is_some();
                true
            }
        });
        if !after.is_empty() && !content.iter().any(|node| node["type"] == "media") {
            // A caption says something without its picture too.
            for caption in content.iter_mut() {
                let words = caption["content"].take();
                if words.as_array().is_some_and(|words| !words.is_empty()) {
                    after.push(paragraph(words));
                }
            }
            *holder = Value::Null;
        }
    }
    (changed, after)
}

/// `None` when nothing changes, and otherwise the name that takes its place, if any.
fn change_picture(
    node: &mut Value,
    f: &mut impl FnMut(&Value) -> Option<Real>,
) -> Option<Option<String>> {
    let attrs = &node["attrs"];
    let is_ours = matches!(node["type"].as_str(), Some("media" | "mediaInline"))
        && attrs["type"] != "external"
        && attrs["id"].as_str().is_some_and(|id| !id.is_empty());
    if !is_ours {
        return None;
    }
    match f(attrs)? {
        Real::Media(id) => {
            node["attrs"]["id"] = json!(id);
            Some(None)
        }
        Real::OnPage { media, page, size } => {
            let has_size = !node["attrs"]["width"].is_null() || !node["attrs"]["height"].is_null();
            if let Some((width, height)) = size
                && node["type"] == "media"
                && !has_size
            {
                node["attrs"]["width"] = json!(width);
                node["attrs"]["height"] = json!(height);
            }
            node["attrs"]["id"] = json!(media);
            node["attrs"]["collection"] = json!(format!("contentId-{page}"));
            Some(None)
        }
        Real::Name(name) if name.is_empty() => Some(Some("file".into())),
        Real::Name(name) => Some(Some(name)),
    }
}

/// The mark of a picture whose file is only here.
pub(crate) fn mark_of(attrs: &Value) -> Option<&str> {
    attrs["id"].as_str()?.strip_prefix(WAITING)
}

pub(crate) fn name_of(attrs: &Value) -> String {
    // The second one is what Confluence says about a file.
    let name = attrs["alt"].as_str().or(attrs["__fileName"].as_str());
    name.unwrap_or_default().into()
}

/// The text as Jira can take it now, with the name of the file where a waiting picture is. `None`
/// when there is no such picture.
pub fn without_waiting(document: &Value) -> Option<Value> {
    let mut document = document.clone();
    let name = |attrs: &Value| mark_of(attrs).map(|_| Real::Name(name_of(attrs)));
    change_pictures(&mut document, &mut { name }).then_some(document)
}

/// The names of the pictures in a text, in the order that [`bring_along`] wants them.
pub fn picture_names(document: &Value) -> Vec<String> {
    let mut names = Vec::new();
    change_pictures(&mut document.clone(), &mut |attrs| {
        names.push(name_of(attrs));
        None
    });
    names
}

/// Gives every picture the id that `f` has for its id and name, or puts its name in its place. Tells
/// whether there was one.
pub(crate) fn new_ids(
    content: &mut Value,
    f: &mut dyn FnMut(&str, &str) -> Option<String>,
) -> bool {
    change_pictures(content, &mut |attrs| {
        let id = attrs["id"].as_str().unwrap_or_default();
        let name = name_of(attrs);
        Some(f(id, &name).map_or(Real::Name(name), Real::Media))
    })
}

/// For a text that goes to another work item: each picture becomes a waiting one, and the changes
/// bring their files along. `attachments` has the id and name for each picture in order. One
/// without gets its name as text.
pub fn bring_along(
    document: &Value,
    attachments: &[Option<(String, String)>],
) -> (Value, Vec<Change>) {
    let mut document = document.clone();
    let mut marks: HashMap<&str, String> = HashMap::new();
    let mut files = Vec::new();
    let mut attachments = attachments.iter();
    change_pictures(&mut document, &mut |attrs| {
        let Some((id, name)) = attachments.next().and_then(Option::as_ref) else {
            return Some(Real::Name(name_of(attrs)));
        };
        // The same picture twice is one file.
        let mark = marks.entry(id).or_insert_with(|| {
            let mark = new_mark();
            files.push(Change::AddFile {
                name: name.clone(),
                size: 0,
                from: FileFrom::Jira {
                    attachment: id.clone(),
                },
                mark: Some(mark.clone()),
            });
            mark
        });
        Some(Real::Media(format!("{WAITING}{mark}")))
    });
    (document, files)
}

/// The marks in a piece of JSON, wherever they are in it.
pub(crate) fn marks_in(json: &str) -> HashSet<&str> {
    let after = json.split(WAITING).skip(1);
    let marks = after.map(|rest| {
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
        &rest[..end.unwrap_or(rest.len())]
    });
    marks.filter(|mark| !mark.is_empty()).collect()
}

/// The files of [`Files`] that a piece of JSON names. That can be JSON in a text of JSON too.
fn kept_in(json: &str) -> impl Iterator<Item = i64> {
    json.split("Kept").skip(1).filter_map(|rest| {
        let number = rest.trim_start_matches(['\\', '"', ':', ' ']);
        let end = number.find(|c: char| !c.is_ascii_digit());
        number[..end.unwrap_or(number.len())].parse().ok()
    })
}

impl Change {
    /// Everything in it that can be a rich text.
    fn texts(&mut self) -> Vec<&mut Value> {
        match self {
            Change::Status { form, .. } | Change::Action { form, .. } => form.iter_mut().collect(),
            Change::AddComment { body, .. } => vec![body],
            Change::EditComment { from, to, .. } | Change::Field { from, to, .. } => {
                vec![from, to]
            }
            Change::DeleteComment { from, .. } => vec![from],
            Change::Create(new) => new.fields.values_mut().collect(),
            Change::LogTime(entry) => entry.note.iter_mut().collect(),
            Change::EditTime { from, to, .. } => {
                let mut texts = vec![from];
                texts.extend(&mut to.note);
                texts
            }
            Change::RemoveTime { from, .. } => vec![from],
            Change::Move(to) => to.fields.values_mut().collect(),
            Change::Assignee { .. }
            | Change::AddNote { .. }
            | Change::Rank { .. }
            | Change::Items { .. }
            | Change::Estimate { .. }
            | Change::OnBoard { .. }
            | Change::Epic { .. }
            | Change::Link { .. }
            | Change::Unlink { .. }
            | Change::WebLink { .. }
            | Change::RemoveWebLink { .. }
            | Change::Watch { .. }
            | Change::Vote { .. }
            | Change::Share { .. }
            | Change::AddFile { .. }
            | Change::RemoveFile { .. }
            | Change::Archive
            | Change::Restore
            | Change::Delete { .. } => Vec::new(),
        }
    }

    /// Whether it changes a text that can have pictures.
    pub(super) fn is_rich(&self) -> bool {
        match self {
            Change::Field { from, to, .. } => from["type"] == "doc" || to["type"] == "doc",
            Change::Status { form, .. } | Change::Action { form, .. } => form.is_some(),
            Change::Move(to) => !to.fields.is_empty(),
            Change::AddComment { .. }
            | Change::EditComment { .. }
            | Change::DeleteComment { .. }
            | Change::LogTime(_)
            | Change::EditTime { .. }
            | Change::RemoveTime { .. }
            | Change::Create(_) => true,
            _ => false,
        }
    }

    /// The marks in what it sends.
    fn marks(&self) -> HashSet<String> {
        let sent = match self {
            Change::EditComment { to, .. } | Change::Field { to, .. } => to.to_string(),
            Change::AddComment { body, .. } => body.to_string(),
            Change::LogTime(entry) | Change::EditTime { to: entry, .. } => {
                json!(entry.note).to_string()
            }
            Change::Status { form, .. } | Change::Action { form, .. } => json!(form).to_string(),
            Change::Move(to) => json!(to.fields).to_string(),
            _ => return HashSet::new(),
        };
        marks_in(&sent).into_iter().map(String::from).collect()
    }

    fn mark(&self) -> Option<&str> {
        match self {
            Change::AddFile { mark, .. } => mark.as_deref(),
            _ => None,
        }
    }

    pub(super) fn is_file(&self) -> bool {
        matches!(self, Change::AddFile { .. })
    }
}

/// Gives the pictures in a text what became of their files, for those that aren't waiting any more.
fn fill_in(db: &Connection, text: &mut Value) -> Result<bool, StoreError> {
    let json = text.to_string();
    let mut known = HashMap::new();
    for mark in marks_in(&json) {
        let sql = "SELECT media, name FROM mark WHERE mark = ?1";
        let mut query = db.prepare_cached(sql)?;
        let found = query.query_row([mark], |row| {
            Ok(match row.get::<_, Option<String>>(0)? {
                Some(media) => Real::Media(media),
                None => Real::Name(row.get(1)?),
            })
        });
        if let Some(real) = found.optional()? {
            known.insert(mark, real);
        }
    }
    if known.is_empty() {
        return Ok(false);
    }
    let mut real = |attrs: &Value| known.get(mark_of(attrs)?).cloned();
    Ok(change_pictures(text, &mut real))
}

/// The same for all texts of a change. An editor that was open for a while still has the marks.
pub(super) fn fill_in_change(db: &Connection, change: &mut Change) -> Result<(), StoreError> {
    for text in change.texts() {
        fill_in(db, text)?;
    }
    Ok(())
}

/// The same for a draft, which is JSON when it is rich text.
pub(super) fn fill_in_draft(db: &Connection, body: String) -> Result<String, StoreError> {
    if !body.contains(WAITING) {
        return Ok(body);
    }
    let Ok(mut document) = serde_json::from_str(&body) else {
        return Ok(body);
    };
    Ok(match fill_in(db, &mut document)? {
        true => document.to_string(),
        false => body,
    })
}

/// Adds the new files of the pictures in a change. One that is on another work item already goes
/// here too, under a mark of its own: the same comment can go to several.
pub(super) fn add_new(
    saving: &Transaction,
    item: u64,
    change: &mut Change,
    now: DateTime<Utc>,
) -> Result<(), EditError> {
    for mark in change.marks() {
        let added = added_as(saving, &mark)?;
        if added.iter().any(|edit| edit.item == item) {
            continue;
        }
        let Some(file) = new_file(saving, &mark)? else {
            continue;
        };
        let own = if added.is_empty() {
            mark.clone()
        } else {
            new_mark()
        };
        if own != mark {
            let mut other = |attrs: &Value| {
                (mark_of(attrs) == Some(&mark)).then(|| Real::Media(waiting_id(&own)))
            };
            for text in change.texts() {
                change_pictures(text, &mut other);
            }
        }
        let NewFile { name, size, from } = file;
        let mark = Some(own);
        let file = Change::AddFile {
            name,
            size,
            from,
            mark,
        };
        add(saving, item, file, now, &[])?;
    }
    Ok(())
}

/// The edits that add the file of this mark.
fn added_as(db: &Connection, mark: &str) -> Result<Vec<Edit>, StoreError> {
    let mut edits = read_edits(db, "WHERE instr(change, ?1)", [mark])?;
    edits.retain(|edit| edit.change.mark() == Some(mark));
    Ok(edits)
}

fn new_file(db: &Connection, mark: &str) -> Result<Option<NewFile>, StoreError> {
    if let Some(edit) = added_as(db, mark)?.into_iter().next()
        && let Change::AddFile {
            name, size, from, ..
        } = edit.change
    {
        return Ok(Some(NewFile { name, size, from }));
    }
    let sql = "SELECT file FROM new_file WHERE mark = ?1";
    let mut query = db.prepare_cached(sql)?;
    let file: Option<String> = query.query_row([mark], |row| row.get(0)).optional()?;
    // Unreadable is the same as gone: the name takes the place of the picture.
    Ok(file.and_then(|json| serde_json::from_str(&json).ok()))
}

/// The largest file that this site takes, if Jira said that.
fn set_new_file(db: &Connection, mark: &str, file: &NewFile) -> Result<(), StoreError> {
    let json = serde_json::to_string(file).map_err(|_| StoreError::Damaged)?;
    let sql = "INSERT OR REPLACE INTO new_file (mark, file) VALUES (?1, ?2)";
    db.execute(sql, [mark, &json])?;
    Ok(())
}

fn check_size(db: &Connection, size: u64) -> Result<(), EditError> {
    let limit = read_setting(db, UPLOAD_LIMIT)?.and_then(|it| it.parse().ok());
    match limit {
        Some(limit) if size > limit => Err(EditError::TooLarge(limit)),
        _ => Ok(()),
    }
}

/// Has no mark go to Jira, whatever happened to its file.
pub(super) fn without_marks(db: &Connection, change: &mut Change) -> Result<(), StoreError> {
    fill_in_change(db, change)?;
    for text in change.texts() {
        if let Some(sendable) = without_waiting(text) {
            *text = sendable;
        }
    }
    Ok(())
}

/// Takes the waiting pictures out of a new work item. Gives the fields that follow with them, each
/// with the text that Jira gets first.
pub(super) fn take_out(new: &mut NewItem) -> Vec<(String, Value, Value)> {
    let mut later = Vec::new();
    for (field, value) in &mut new.fields {
        if let Some(first) = without_waiting(value) {
            let full = std::mem::replace(value, first.clone());
            later.push((field.clone(), first, full));
        }
    }
    later
}

/// Remembers what became of a file, and tells every text that has its picture. `media` is `None`
/// when the name takes its place. Gives the work items with those texts.
fn became(
    saving: &Transaction,
    mark: &str,
    media: Option<&str>,
    name: &str,
) -> Result<HashSet<u64>, StoreError> {
    let sql = "INSERT OR REPLACE INTO mark (mark, media, name) VALUES (?1, ?2, ?3)";
    saving.execute(sql, params![mark, media, name])?;
    let mut touched = HashSet::new();
    let waiting = format!("{WAITING}{mark}");
    for mut edit in read_edits(saving, "WHERE instr(change, ?1)", [&waiting])? {
        fill_in_change(saving, &mut edit.change)?;
        write(saving, &edit)?;
        touched.insert(edit.item);
    }
    let sql = "SELECT item, place, body FROM draft WHERE instr(body, ?1)";
    let mut query = saving.prepare(sql)?;
    let drafts = query.query_map([&waiting], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    let drafts: Vec<(i64, String, String)> = drafts.collect::<rusqlite::Result<_>>()?;
    for (item, place, body) in drafts {
        let body = fill_in_draft(saving, body)?;
        let sql = "UPDATE draft SET body = ?3 WHERE item = ?1 AND place = ?2";
        saving.execute(sql, params![item, place, body])?;
    }
    Ok(touched)
}

/// Whether a text still has the picture of this mark, sent or not.
fn is_in_a_text(db: &Connection, mark: &str) -> Result<bool, StoreError> {
    let sql = "SELECT 1 WHERE EXISTS (SELECT 1 FROM edit WHERE instr(change, ?1))
                   OR EXISTS (SELECT 1 FROM draft WHERE instr(body, ?1))
                   OR EXISTS (SELECT 1 FROM setting WHERE name = ?2 AND instr(value, ?1))";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.exists([&*format!("{WAITING}{mark}"), BEING_MADE])?)
}

/// Has every waiting text of a work item wait for the files of the pictures in it. After a change
/// to a text, `is_cleaned` also takes back the files whose picture is in no text any more.
pub(super) fn follow_pictures(
    saving: &Transaction,
    item: u64,
    is_cleaned: bool,
) -> Result<(), EditError> {
    let sql = "SELECT 1 FROM edit WHERE item = ?1 AND instr(change, '\"AddFile\"')";
    if !saving.prepare_cached(sql)?.exists([item as i64])? {
        return Ok(());
    }
    let marked = |edit: &Edit| edit.change.mark().is_some() && edit.state != EditState::Sent;
    if is_cleaned {
        for file in edits_of(saving, item)?.iter().filter(|it| marked(it)) {
            let mark = file.change.mark().unwrap_or_default();
            if file.is_untouched() && !is_in_a_text(saving, mark)? {
                // Someone can have cut the picture, and paste it in another text.
                if let Change::AddFile {
                    name, size, from, ..
                } = &file.change
                {
                    let (name, size, from) = (name.clone(), *size, from.clone());
                    set_new_file(saving, mark, &NewFile { name, size, from })?;
                }
                take_back(saving, file, true)?;
            }
        }
    }
    let edits = edits_of(saving, item)?;
    let files: Vec<&Edit> = edits.iter().filter(|it| marked(it)).collect();
    for edit in &edits {
        let is_late = matches!(edit.state, EditState::Sending | EditState::Sent);
        if is_late || edit.change.is_file() || edit.is_create() {
            continue;
        }
        let marks = edit.change.marks();
        let is_in_it = |file: &&&Edit| file.change.mark().is_some_and(|it| marks.contains(it));
        let mut edit = edit.clone();
        let old = edit.after.clone();
        edit.after.retain(|id| !files.iter().any(|it| it.id == *id));
        edit.after
            .extend(files.iter().filter(is_in_it).map(|it| it.id));
        edit.after.sort_unstable();
        if edit.after != old {
            set_after(saving, edit.id, &edit.after)?;
        }
        let refused = files.iter().filter(is_in_it).find(|it| it.is_refused());
        if let Some(file) = refused {
            fail(saving, edit, &reason_behind(file))?;
        }
    }
    Ok(())
}

/// Takes back a file that Jira doesn't have. Its name takes the place of its picture, and texts
/// don't wait for it any more. What waits for a file without a picture doesn't happen either. When
/// it `can_come_back`, its picture still means that file.
pub(super) fn take_back(
    saving: &Transaction,
    file: &Edit,
    can_come_back: bool,
) -> Result<(), EditError> {
    let Change::AddFile { name, mark, .. } = &file.change else {
        return Ok(());
    };
    let Some(mark) = mark else {
        undo(saving, file)?;
        return Ok(delete(saving, file.id)?);
    };
    let waiting = waiting_for(saving, file.id)?;
    let mut touched = match can_come_back {
        true => HashSet::new(),
        false => became(saving, mark, None, name)?,
    };
    delete(saving, file.id)?;
    for next in waiting {
        // Again, because it has the name in it now.
        if let Some(mut next) = read_edit(saving, next.id)?
            && file.is_refused()
            && next.is_refused()
            && failed_among(saving, &next.after)?.is_empty()
        {
            go_again(saving, &mut next)?;
            touched.insert(next.item);
        }
    }
    for item in touched {
        refresh_facts(saving, item)?;
    }
    Ok(())
}

/// What has to happen to a change of files before it is saved. Gives the id of the edit when there
/// is one already, and an inner `None` when nothing is left to do.
pub(super) fn prepare(
    saving: &Transaction,
    item: u64,
    change: &mut Change,
) -> Result<Option<Option<i64>>, EditError> {
    match change {
        Change::AddFile { name, size, .. } => {
            *name = name_in_jira(name);
            check_size(saving, *size)?;
            Ok(None)
        }
        Change::RemoveFile { id, .. } => {
            if let Some(id) = id.strip_prefix(OWN).and_then(|id| id.parse().ok()) {
                let file = read_edit(saving, id)?.filter(|it| it.change.is_file());
                let file = file.filter(Edit::is_untouched);
                take_back(saving, &file.ok_or(EditError::BeingSent)?, false)?;
                return Ok(Some(None));
            }
            for old in edits_of(saving, item)? {
                if old.change != *change {
                    continue;
                }
                if !old.is_refused() {
                    return Ok(Some(Some(old.id)));
                }
                delete(saving, old.id)?;
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

/// Whether this attachment is the file of an edit, which wasn't there before the first try.
pub(super) fn is_the_file(attachment: &Value, edit: &Edit, me: &str) -> bool {
    let Change::AddFile { name, size, .. } = &edit.change else {
        return false;
    };
    let was_there = |id: &Value| {
        let mut there = edit.there.iter().flatten();
        there.any(|it| id == it.as_str())
    };
    edit.first_try.is_some()
        && attachment["author"]["accountId"] == *me
        && attachment["filename"] == **name
        && attachment["size"] == *size
        && !was_there(&attachment["id"])
}

/// A file in the list of a work item, until Jira has it.
pub(super) fn as_attachment(edit: &Edit, me: &Person, made: &str) -> Option<Value> {
    let Change::AddFile { name, size, .. } = &edit.change else {
        return None;
    };
    Some(json!({
        "id": format!("{OWN}{}", edit.id), "filename": name, "size": size,
        "author": me.json(), "created": made,
    }))
}

/// Shows a size the way Jira's limits are written, so 1 GB is 1024 MB.
pub(super) fn in_words(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0x4000_0000.. => (0x4000_0000 as f64, "GB"),
        0x10_0000.. => (0x10_0000 as f64, "MB"),
        _ => (1024.0, "KB"),
    };
    let number = format!("{:.1}", bytes as f64 / unit);
    format!("{} {name}", number.trim_end_matches(".0"))
}

impl Store {
    /// Has a file ready for when a text with its mark is saved. It goes along by itself then, and
    /// until then the mark can be in a draft or in the create dialog. One that is in none of those
    /// goes away with the next start. The name has to be from [`name_in_jira`].
    pub fn add_new_file(&mut self, mark: &str, file: &NewFile) -> Result<(), EditError> {
        check_size(&self.db, file.size)?;
        Ok(set_new_file(&self.db, mark, file)?)
    }

    /// The file of a mark, while Jira doesn't have it.
    pub fn new_file(&self, mark: &str) -> Result<Option<NewFile>, StoreError> {
        new_file(&self.db, mark)
    }

    /// There is a copy of a file from the disk now, so the original can go.
    pub fn file_is_kept(&mut self, was: &FileFrom, kept: i64) -> Result<(), StoreError> {
        let saving = self.change()?;
        for mut edit in read_edits(&saving, "WHERE instr(change, ?1)", ["\"AddFile\""])? {
            if let Change::AddFile { from, .. } = &mut edit.change
                && from == was
            {
                *from = FileFrom::Kept(kept);
                write(&saving, &edit)?;
            }
        }
        let mut query = saving.prepare("SELECT mark, file FROM new_file")?;
        let all = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let all: Vec<(String, String)> = all.collect::<rusqlite::Result<_>>()?;
        drop(query);
        for (mark, json) in all {
            let Ok(mut file) = serde_json::from_str::<NewFile>(&json) else {
                continue;
            };
            if file.from == *was {
                file.from = FileFrom::Kept(kept);
                let json = serde_json::to_string(&file).map_err(|_| StoreError::Damaged)?;
                let sql = "UPDATE new_file SET file = ?2 WHERE mark = ?1";
                saving.execute(sql, [&mark, &json])?;
            }
        }
        Ok(saving.commit()?)
    }

    /// The app can have made a copy of a file since this edit was read.
    fn look_at_file_again(&self, edit: &mut Edit) -> Result<(), StoreError> {
        if let Some(now) = read_edit(&self.db, edit.id)? {
            edit.change = now.change;
        }
        Ok(())
    }

    /// What Jira had before the first try, to know our file from those.
    pub(super) fn set_there(&mut self, id: i64, there: &[String]) -> Result<(), StoreError> {
        let sql = "UPDATE edit SET there = ?2 WHERE id = ?1";
        self.db
            .execute(sql, params![id, json!(there).to_string()])?;
        Ok(())
    }

    /// Jira has the file of an edit. Its picture is `media`, when Jira told that.
    fn file_arrived(&mut self, file: &Edit, media: Option<&str>) -> Result<(), StoreError> {
        let Change::AddFile { name, mark, .. } = &file.change else {
            return Ok(());
        };
        let Some(mark) = mark else { return Ok(()) };
        let saving = self.change()?;
        for item in became(&saving, mark, media, name)? {
            refresh_facts(&saving, item)?;
        }
        Ok(saving.commit()?)
    }

    /// A file of another work item is here now.
    fn file_fetched(&mut self, id: i64, kept: i64, bytes: u64) -> Result<(), StoreError> {
        let saving = self.change()?;
        if let Some(mut edit) = read_edit(&saving, id)? {
            if let Change::AddFile { size, from, .. } = &mut edit.change {
                (*size, *from) = (bytes, FileFrom::Kept(kept));
            }
            edit.state = EditState::Waiting;
            write(&saving, &edit)?;
            refresh_facts(&saving, edit.item)?;
        }
        Ok(saving.commit()?)
    }

    /// The JSON of everything that can name a mark or a kept file.
    fn all_with_files(&self) -> Result<Vec<String>, StoreError> {
        let sql = "SELECT change FROM edit UNION ALL SELECT body FROM draft
                   UNION ALL SELECT value FROM setting WHERE name = ?1
                   UNION ALL SELECT file FROM new_file";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([BEING_MADE], |row| row.get(0))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    fn is_kept_needed(&self, id: i64) -> Result<bool, StoreError> {
        let all = self.all_with_files()?;
        Ok(all.iter().any(|json| kept_in(json).any(|it| it == id)))
    }

    /// Forgets the marks and the kept files that nothing names any more.
    fn forget_files(&mut self, files: &mut Files) -> Result<(), StoreError> {
        let all = self.all_with_files()?;
        let marks: HashSet<&str> = all.iter().flat_map(|json| marks_in(json)).collect();
        let sql = "DELETE FROM mark WHERE mark NOT IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [json!(marks).to_string()])?;
        let sql = "DELETE FROM new_file WHERE mark NOT IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [json!(marks).to_string()])?;
        let all = self.all_with_files()?;
        let kept: HashSet<i64> = all.iter().flat_map(|json| kept_in(json)).collect();
        files.let_go(|id| !kept.contains(&id))
    }
}

/// A file on its way to Jira, on a thread of its own. Without this, the thread stops.
pub(crate) struct Upload {
    edit: Edit,
    answer: mpsc::Receiver<Done>,
    stop: Arc<AtomicBool>,
}

impl Drop for Upload {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

enum Done {
    Fetched(Result<Vec<u8>, ApiError>),
    Uploaded(Result<Value, Failed>),
    /// The file on this computer isn't the one that was added.
    Changed,
}

/// The bytes of a file while they go out.
pub(crate) struct Outgoing {
    bytes: Box<dyn Read + Send>,
    left: u64,
    /// The file that they come from, and how it was.
    disk: Option<(PathBuf, u64, DateTime<Utc>)>,
    pub has_changed: bool,
    stop: Arc<AtomicBool>,
    pub size: u64,
    /// What was told last, in percent.
    told: u64,
    tell: Box<dyn Fn(u8) + Send>,
}

impl Outgoing {
    /// Of bytes that are here.
    pub fn of(bytes: Vec<u8>, stop: Arc<AtomicBool>) -> Outgoing {
        Outgoing {
            left: bytes.len() as u64,
            size: bytes.len() as u64,
            bytes: Box::new(io::Cursor::new(bytes)),
            disk: None,
            has_changed: false,
            stop,
            told: 0,
            tell: Box::new(|_| {}),
        }
    }

    /// Of a file that is still what it was. `None` when it isn't.
    pub fn from_disk(
        path: PathBuf,
        size: u64,
        modified: DateTime<Utc>,
        stop: Arc<AtomicBool>,
    ) -> Option<Outgoing> {
        let out = Outgoing {
            bytes: Box::new(File::open(&path).ok()?),
            left: size,
            size,
            disk: Some((path, size, modified)),
            ..Outgoing::of(Vec::new(), stop)
        };
        out.is_same().then_some(out)
    }

    /// `tell` hears how much of it went, in percent.
    pub fn telling(self, tell: impl Fn(u8) + Send + 'static) -> Outgoing {
        Outgoing {
            tell: Box::new(tell),
            ..self
        }
    }

    fn is_same(&self) -> bool {
        let same = |(path, size, modified): &(PathBuf, u64, DateTime<Utc>)| {
            look_at(path).is_ok_and(|now| now == (*size, *modified))
        };
        self.disk.as_ref().is_none_or(same)
    }
}

impl Read for Outgoing {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("stopped"));
        }
        if self.left == 0 || buffer.is_empty() {
            return Ok(0);
        }
        let room = buffer.len().min(self.left.try_into().unwrap_or(usize::MAX));
        let read = self.bytes.read(&mut buffer[..room])?;
        self.left -= read as u64;
        // Not 100 before Jira says so.
        let percent = ((self.size - self.left) * 100 / self.size).min(99);
        if percent > self.told {
            self.told = percent;
            (self.tell)(percent as u8);
        }
        // Before the last bytes go, so Jira never gets a whole file that is half another one.
        if read == 0 || (self.left == 0 && !self.is_same()) {
            self.has_changed = true;
            return Err(io::Error::other("the file changed"));
        }
        Ok(read)
    }
}

impl Syncer {
    /// Without these, no file can go to Jira. Forgets those that nothing needs any more, so do this
    /// before anything can add one.
    pub fn with_files(mut self, mut files: Files) -> Result<Syncer, StoreError> {
        self.store.forget_files(&mut files)?;
        self.files = Some(files);
        Ok(self)
    }

    /// The files that have to wait, because another one is on its way.
    pub(super) fn files_in_line(&self) -> Result<HashSet<i64>, StoreError> {
        if self.upload.is_none() {
            return Ok(HashSet::new());
        }
        let files = self.store.edits()?.into_iter();
        let files = files.filter(|edit| edit.change.is_file() && edit.state == EditState::Waiting);
        Ok(files.map(|edit| edit.id).collect())
    }

    pub(super) fn is_uploading(&self, edit: i64) -> bool {
        self.upload.as_ref().is_some_and(|it| it.edit.id == edit)
    }

    fn start(
        &mut self,
        edit: &Edit,
        work: impl FnOnce(Client, Arc<AtomicBool>) -> Done + Send + 'static,
    ) -> Next {
        let (sender, answer) = mpsc::channel();
        let stop = Arc::<AtomicBool>::default();
        let (client, wake, stopping) = (self.client.clone(), self.wake.clone(), stop.clone());
        std::thread::spawn(move || {
            let _ = sender.send(work(client, stopping));
            if let Some(commands) = wake.upgrade() {
                let _ = commands.send(Command::Send);
            }
        });
        self.upload = Some(Upload {
            edit: edit.clone(),
            answer,
            stop,
        });
        Next::OnItsWay
    }

    /// Looks whether Jira has a file already, and otherwise starts sending it.
    pub(super) fn send_file(
        &mut self,
        edit: &mut Edit,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Next, SyncError> {
        self.check_stop()?;
        self.store.look_at_file_again(edit)?;
        let Change::AddFile {
            name, size, from, ..
        } = edit.change.clone()
        else {
            return Err(StoreError::Damaged.into());
        };
        if is_new(edit.item) {
            return Err(StoreError::Damaged.into());
        }
        if let FileFrom::Jira { attachment } = &from {
            let path = format!("/rest/api/3/attachment/content/{attachment}");
            return Ok(self.start(edit, move |client, _| Done::Fetched(client.file(&path))));
        }
        let there = self.attachments_in_jira(edit.item)?;
        if edit.may_have_arrived {
            let me = &*self.account.account_id;
            if let Some(ours) = there.iter().find(|it| is_the_file(it, edit, me)) {
                let id = text(ours, "id")?;
                return self.file_is_there(edit, &id);
            }
            // Also when the clock went back a little.
            let since = edit.last_try.map(|last| (now() - last).abs());
            if since.is_some_and(|since| since < STILL_WORKING) {
                return Ok(Next::LookAgain);
            }
        } else {
            let there: Result<Vec<_>, _> = there.iter().map(|it| text(it, "id")).collect();
            let there = there?;
            self.store.set_there(edit.id, &there)?;
            edit.there = Some(there);
        }
        let (bytes, size, disk): (Box<dyn Read + Send>, _, _) = match from {
            FileFrom::Kept(id) => {
                let files = self.files.as_mut().ok_or(StoreError::Damaged)?;
                let Some(bytes) = files.kept(id)? else {
                    return Ok(refuse(FILE_CHANGED));
                };
                let size = bytes.len() as u64;
                (Box::new(io::Cursor::new(bytes)), size, None)
            }
            FileFrom::Disk { path, modified } => match File::open(&path) {
                Ok(file) => (Box::new(file), size, Some((path, size, modified))),
                Err(_) => return self.file_changed(edit),
            },
            FileFrom::Jira { .. } => return Err(StoreError::Damaged.into()),
        };
        let mut outgoing = Outgoing {
            bytes,
            left: size,
            disk,
            has_changed: false,
            stop: Arc::default(),
            size,
            told: 0,
            tell: {
                let (events, edit) = (self.events.clone(), edit.id);
                Box::new(move |percent| {
                    let _ = events.try_send(SyncEvent::Uploading { edit, percent });
                })
            },
        };
        if !outgoing.is_same() {
            return self.file_changed(edit);
        }
        self.check_stop()?;
        self.store.trying_edit(edit.id, now())?;
        let item = edit.item;
        Ok(self.start(edit, move |client, stop| {
            outgoing.stop = stop;
            let path = format!("/rest/api/3/issue/{item}/attachments");
            let answer = client.upload(&path, &name, size, &mut outgoing);
            match outgoing.has_changed {
                true => Done::Changed,
                false => Done::Uploaded(answer),
            }
        }))
    }

    /// Goes on with a file when its upload is over, however that went.
    pub(super) fn finish_upload(
        &mut self,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<(), SyncError> {
        let Some(upload) = &self.upload else {
            return Ok(());
        };
        let done = match upload.answer.try_recv() {
            Ok(done) => done,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            // Its thread is gone, so nobody knows how far it came.
            Err(mpsc::TryRecvError::Disconnected) => {
                Done::Uploaded(Err(Failed::new(ApiError::Offline, true)))
            }
        };
        let mut edit = upload.edit.clone();
        self.upload = None;
        let next = self.after_upload(&edit, done, now);
        let result = self.came_of(&edit, next, now);
        self.store.release_edit(edit.id)?;
        self.store.look_at_file_again(&mut edit)?;
        self.tell_about(std::slice::from_ref(&edit))?;
        if result? {
            self.fetch_sent(std::slice::from_ref(&edit), now())?;
        }
        Ok(())
    }

    fn after_upload(
        &mut self,
        edit: &Edit,
        done: Done,
        now: &impl Fn() -> DateTime<Utc>,
    ) -> Result<Next, SyncError> {
        let Change::AddFile { name, .. } = &edit.change else {
            return Err(StoreError::Damaged.into());
        };
        match done {
            Done::Changed => {
                // Jira never got all of this one.
                self.store
                    .tried_edit(edit.id, edit.may_have_arrived, now())?;
                self.file_changed(edit)
            }
            Done::Fetched(Ok(bytes)) => {
                let files = self.files.as_mut().ok_or(StoreError::Damaged)?;
                let kept = files.keep(&bytes)?;
                let size = bytes.len() as u64;
                self.store.file_fetched(edit.id, kept, size)?;
                Ok(Next::Done)
            }
            Done::Fetched(Err(ApiError::NotFound | ApiError::NotAllowed)) => {
                self.check_sign_in()?;
                Ok(refuse(format!("Jira doesn't have {name} any more")))
            }
            // Such as one that is larger than Jirst fetches.
            Done::Fetched(Err(ApiError::Unexpected(_))) => {
                Ok(refuse(format!("Jirst can't fetch {name} from Jira")))
            }
            Done::Fetched(Err(error)) => Err(error.into()),
            Done::Uploaded(Ok(answer)) => {
                let id = text(&answer[0], "id")?;
                self.file_is_there(edit, &id)
            }
            Done::Uploaded(Err(failed)) => {
                // An earlier try can still arrive, whatever happened to this one.
                let may_have_arrived = failed.may_have_arrived || edit.may_have_arrived;
                self.store.tried_edit(edit.id, may_have_arrived, now())?;
                Err(failed.error.into())
            }
        }
    }

    /// The original isn't what it was. When there is a copy by now, that one goes instead.
    fn file_changed(&mut self, edit: &Edit) -> Result<Next, SyncError> {
        let mut latest = edit.clone();
        self.store.look_at_file_again(&mut latest)?;
        if latest.change == edit.change {
            return Ok(refuse(FILE_CHANGED));
        }
        self.store.release_edit(edit.id)?;
        Ok(Next::Done)
    }

    fn attachments_in_jira(&self, item: u64) -> Result<Vec<Value>, SyncError> {
        let path = format!("/rest/api/3/issue/{item}");
        let mut item = self.client.get(&path, &[("fields", "attachment")])?;
        match &item["fields"]["attachment"] {
            Value::Null => Ok(Vec::new()),
            _ => Ok(list(&mut item["fields"], "attachment")?),
        }
    }

    /// Jira has the file with this id, so the texts with its picture can go.
    fn file_is_there(&mut self, edit: &Edit, id: &str) -> Result<Next, SyncError> {
        if edit.change.mark().is_some() {
            let media = self.client.media_id(id)?;
            self.store.file_arrived(edit, media.as_deref())?;
        }
        Ok(Next::Arrived)
    }

    pub(super) fn look_at_old_file(&self, item: u64, id: &str) -> Result<Next, SyncError> {
        let there = self.attachments_in_jira(item)?;
        if !there.iter().any(|it| it["id"] == *id) {
            return Ok(Next::Arrived);
        }
        let path = format!("/rest/api/3/attachment/{id}");
        Ok(Next::Send(Method::DELETE, path, None))
    }

    /// The files of a work item that Jira has, and that aren't fetched yet.
    pub(super) fn sent_files(&self, item: u64) -> Result<Vec<Edit>, StoreError> {
        let mut edits = self.store.edits()?;
        edits.retain(|it| it.item == item && it.change.is_file() && it.state == EditState::Sent);
        Ok(edits)
    }

    /// Jira has the file of this edit, so nobody needs our copy of it.
    pub(super) fn let_go_of_file(&mut self, edit: &Edit) -> Result<(), StoreError> {
        if let (
            Change::AddFile {
                from: FileFrom::Kept(kept),
                ..
            },
            Some(files),
        ) = (&edit.change, &mut self.files)
            && !self.store.is_kept_needed(*kept)?
        {
            files.let_go(|id| id == *kept)?;
        }
        Ok(())
    }
}
