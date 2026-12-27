//! What Confluence doesn't have yet: files with their bytes, and which real id took over from a
//! temporary one.

use std::path::PathBuf;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use super::{Store, from_json, layers, layout::Feature, put_layers, time, to_json};
use crate::{
    edits::{FileFrom, Real, change_pictures, is_new, mark_of, marks_in},
    store::StoreError,
    wiki::{Content, FileOf, Layer, Text},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "new pages and files",
        // `place` says where the file is on the disk when it is too large to have its bytes here.
        // `page` is the only one where `media` means something. The bytes are last, because reading
        // a column goes past all those before it.
        "CREATE TABLE new_file (mark TEXT PRIMARY KEY, name TEXT NOT NULL, size INTEGER NOT NULL,
            place TEXT, page INTEGER, media TEXT, kept_at INTEGER NOT NULL, width INTEGER,
            height INTEGER, bytes BLOB);
        CREATE TABLE made (was INTEGER PRIMARY KEY, id INTEGER NOT NULL);",
    )],
    // A picture can be pasted in another page, and an editor can still have a temporary id.
    forget: &[],
    forget_spaces: &[],
    mine: &[("new_file", "1"), ("made", "1")],
};

/// Every place with an id that can be a temporary one. `new_content_is_everywhere` in the tests
/// fails when a table isn't in here.
pub(super) const TEMPORARY: &[(&str, &str)] = &[
    ("content", "parent"),
    ("edit", "content"),
    ("half_comment", "page"),
    ("new_file", "page"),
    ("remark", "content"),
    ("was_at", "content"),
    ("visit", "content"),
];

/// How long a file stays that is in no text. An editor that just opened may not have stored its
/// text yet.
const STAYS: TimeDelta = TimeDelta::days(1);

/// A file that Confluence doesn't have, or that an open editor can still show from here.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct NewFile {
    pub name: String,
    pub size: u64,
    /// Where it goes or went, when that is known.
    pub(crate) page: Option<u64>,
    /// What Confluence calls it in a text of that page.
    pub(crate) media: Option<String>,
    /// On the disk, when it is too large to be here.
    pub(crate) place: Option<Value>,
    /// Width and height of a picture.
    pub shape: Option<(usize, usize)>,
}

impl NewFile {
    /// Where it is on the disk, when it is too large to be here.
    pub fn on_disk(&self) -> Option<PathBuf> {
        match serde_json::from_value(self.place.clone()?).ok()? {
            FileFrom::Disk { path, .. } => Some(path),
            _ => None,
        }
    }
}

/// The id that Confluence gave, for a temporary one. Any other id stays as it is, and so does one
/// of a page that isn't made.
pub(crate) fn real_id(db: &Connection, id: u64) -> Result<u64, StoreError> {
    if !is_new(id) {
        return Ok(id);
    }
    let mut query = db.prepare_cached("SELECT id FROM made WHERE was = ?1")?;
    let real = query.query_row([id as i64], |row| row.get::<_, i64>(0));
    Ok(real.optional()?.map_or(id, |it| it as u64))
}

/// Confluence made a page, so its id takes over everywhere.
pub(crate) fn take_real_id(
    change: &Transaction,
    was: u64,
    made: &Content,
) -> Result<(), StoreError> {
    let id = made.id;
    // Someone can have written on it already, when it came with the changes before its own answer.
    let mut all = layers(change, was)?;
    all.extend(layers(change, id)?);
    put_layers(change, was, &[])?;
    for (table, column) in TEMPORARY {
        let sql = format!("UPDATE OR REPLACE {table} SET {column} = ?2 WHERE {column} = ?1");
        change.execute(&sql, params![was as i64, id as i64])?;
    }
    change.execute("DELETE FROM content WHERE id = ?1", [was as i64])?;
    change.execute("DELETE FROM words WHERE rowid = ?1", [was as i64])?;
    super::content::put_content(change, made)?;
    super::tree_edits::wake_moves(change)?;
    let sql = "INSERT OR REPLACE INTO made (was, id) VALUES (?1, ?2)";
    change.execute(sql, params![was as i64, id as i64])?;
    put_layers(change, id, &all)
}

/// The same for a space. Until it is made, only the queue has its temporary id.
pub(crate) fn take_real_space(change: &Transaction, was: u64, id: u64) -> Result<(), StoreError> {
    let ids = params![was as i64, id as i64];
    change.execute("UPDATE edit SET content = ?2 WHERE content = ?1", ids)?;
    change.execute("INSERT OR REPLACE INTO made (was, id) VALUES (?1, ?2)", ids)?;
    Ok(())
}

pub(crate) fn new_file(db: &Connection, mark: &str) -> Result<Option<NewFile>, StoreError> {
    let sql = "SELECT name, size, page, media, place, width, height FROM new_file WHERE mark = ?1";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([mark])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let place: Option<String> = row.get(4)?;
    Ok(Some(NewFile {
        name: row.get(0)?,
        size: row.get::<_, i64>(1)? as u64,
        page: row.get::<_, Option<i64>>(2)?.map(|it| it as u64),
        media: row.get(3)?,
        place: place.map(|it| from_json(&it)).transpose()?,
        shape: row
            .get::<_, Option<i64>>(5)?
            .zip(row.get::<_, Option<i64>>(6)?)
            .map(|(width, height)| (width as usize, height as usize)),
    }))
}

/// Says to which page a file goes.
pub(crate) fn goes_to(db: &Connection, mark: &str, page: u64) -> Result<(), StoreError> {
    let sql = "UPDATE new_file SET page = ?2, media = NULL WHERE mark = ?1";
    db.execute(sql, params![mark, page as i64])?;
    Ok(())
}

/// The same file under another mark, for another page.
pub(crate) fn copy_file(db: &Connection, mark: &str, to: &str) -> Result<(), StoreError> {
    let sql = "INSERT INTO new_file (mark, name, size, place, kept_at, width, height, bytes)
               SELECT ?2, name, size, place, kept_at, width, height, bytes FROM new_file WHERE mark = ?1";
    db.execute(sql, [mark, to])?;
    Ok(())
}

pub(crate) fn drop_file(db: &Connection, mark: &str) -> Result<(), StoreError> {
    db.execute("DELETE FROM new_file WHERE mark = ?1", [mark])?;
    Ok(())
}

/// Gives the pictures in a text of this page the files that Confluence has by now.
pub(crate) fn fill_in(db: &Connection, page: u64, doc: &mut Value) -> Result<bool, StoreError> {
    let mut known = std::collections::HashMap::new();
    for mark in marks_in(&doc.to_string()) {
        if let Some(file) = new_file(db, mark)?
            && file.page == Some(page)
            && let Some(media) = file.media
        {
            // Confluence fills in the size, and that would look like a change of someone.
            known.insert(mark.to_string(), (media, file.shape));
        }
    }
    if known.is_empty() {
        return Ok(false);
    }
    Ok(change_pictures(doc, &mut |attrs| {
        let (media, size) = known.get(mark_of(attrs)?)?.clone();
        Some(Real::OnPage { media, page, size })
    }))
}

/// Changes the pictures in the comments that wait and in every layer of a page at once, also in
/// what they were written on, so that nothing looks like a change of someone.
pub(crate) fn change_texts(
    change: &Transaction,
    page: u64,
    mut act: impl FnMut(&mut Value) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    for mut edit in super::edits::beside(change, page)? {
        if let Some(doc) = edit.data.get_mut("doc")
            && act(doc)?
        {
            super::edits::set_data(change, edit.id, &edit.data)?;
        }
    }
    let mut all = layers(change, page)?;
    let mut has_changed = false;
    for Layer { on, text, .. } in &mut all {
        for Text { doc, .. } in on.iter_mut().chain([text]) {
            has_changed |= act(doc)?;
        }
    }
    match has_changed {
        true => put_layers(change, page, &all),
        false => Ok(()),
    }
}

/// Confluence has the file of this mark.
pub(crate) fn file_is_there(
    change: &Transaction,
    mark: &str,
    file: &FileOf,
) -> Result<(), StoreError> {
    let sql = "UPDATE new_file SET page = ?2, media = ?3 WHERE mark = ?1";
    change.execute(sql, params![mark, file.page as i64, file.media])?;
    change_texts(change, file.page, |doc| fill_in(change, file.page, doc))
}

impl Store {
    /// The id that Confluence gave a page, for a screen that still has the temporary one.
    pub fn real_id(&self, id: u64) -> Result<u64, StoreError> {
        real_id(&self.db, id)
    }

    /// The file behind a mark, see [`Store::keep_file`].
    pub fn new_file(&self, mark: &str) -> Result<Option<NewFile>, StoreError> {
        new_file(&self.db, mark)
    }

    /// The bytes of a new file, to show it. `None` when it is too large to be here.
    pub fn file_bytes(&self, mark: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT bytes FROM new_file WHERE mark = ?1")?;
        let bytes = query.query_row([mark], |row| row.get(0)).optional()?;
        Ok(bytes.flatten())
    }

    pub(crate) fn put_new_file(
        &mut self,
        mark: &str,
        (name, size): (&str, u64),
        from: Result<&[u8], &FileFrom>,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let sql = "INSERT INTO new_file (mark, name, size, place, kept_at, bytes, width, height)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
        let place = from.err().map(to_json).transpose()?;
        let bytes = from.ok();
        let shape = bytes.and_then(|it| imagesize::blob_size(it).ok());
        let (width, height) = shape.map(|it| (it.width as i64, it.height as i64)).unzip();
        let row = params![
            mark,
            name,
            size as i64,
            place,
            time(now),
            bytes,
            width,
            height
        ];
        self.db.execute(sql, row)?;
        Ok(())
    }

    /// Forgets the files that are in no text and no edit any more.
    pub(crate) fn forget_new_files(&mut self, now: DateTime<Utc>) -> Result<(), StoreError> {
        let change = self.change()?;
        let sql = "SELECT mark FROM new_file WHERE kept_at < ?1";
        let mut query = change.prepare(sql)?;
        let old = query.query_map([time(now - STAYS)], |row| row.get(0))?;
        let mut old: Vec<String> = old.collect::<rusqlite::Result<_>>()?;
        drop(query);
        if old.is_empty() {
            return Ok(());
        }
        let mut query = change.prepare("SELECT DISTINCT content FROM layer")?;
        let pages = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        let pages: Vec<u64> = pages.collect::<rusqlite::Result<_>>()?;
        drop(query);
        let mut texts = Vec::new();
        for page in pages {
            // One that can't be read keeps every file, because nobody knows what is in it.
            for it in layers(&change, page)? {
                texts.push(it.text.doc.to_string());
            }
        }
        let mut query = change.prepare(
            "SELECT doc FROM half_comment UNION ALL SELECT about || ' ' || data FROM edit",
        )?;
        let others = query.query_map([], |row| row.get(0))?;
        texts.extend(others.collect::<rusqlite::Result<Vec<String>>>()?);
        drop(query);
        old.retain(|mark| !texts.iter().any(|it| it.contains(&**mark)));
        for mark in old {
            drop_file(&change, &mark)?;
        }
        Ok(change.commit()?)
    }
}
