//! The local copy of Confluence: a second encrypted file next to the one of Jira, with the same
//! key. Each file in here has its own tables, and `layout.rs` joins them.

mod batch;
mod blog;
mod comments;
mod content;
pub(crate) mod databases;
pub(crate) mod drafts;
pub(crate) mod edits;
mod files;
mod layout;
mod links;
mod macros;
mod new;
pub(crate) mod notices;
mod parts;
mod people;
mod progress;
mod settings;
mod spaces;
mod tasks;
mod templates;
mod tree_edits;

use std::{
    io::{Read, Write},
    path::Path,
};

use chrono::{DateTime, Utc};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rusqlite::{Connection, OpenFlags, Transaction};
use serde::{Serialize, de::DeserializeOwned};

pub use self::{
    batch::Batch,
    blog::Post,
    content::{Lock, Node, Tree},
    drafts::{Unpublished, Unsent},
    links::LeadsTo,
    new::NewFile,
    parts::page_in,
    templates::KeptTemplates,
};
pub(crate) use self::{
    batch::kind_of_batch,
    comments::{comment, replies},
    content::{put_content, put_text, read_content, read_doc, read_text},
    drafts::{layers, put_layers},
    edits::{progress, set_progress},
    macros::MacroResult,
    new::{
        change_texts, copy_file, drop_file, file_is_there, fill_in, goes_to, new_file, real_id,
        take_real_id, take_real_space,
    },
    progress::Known,
    spaces::read_space,
    tree_edits::{Places, WasAt, below as all_below, drop_new, forget_was_at, put_new, sorted},
};
use super::words;
use crate::store::{DbKey, StoreError, begin, wait_for_others};

/// 32 MB of decrypted pages per connection. With the usual 2 MB, one search or tree pushes out what
/// the next one needs, and decrypting takes most of the time.
const CACHE: &str = "PRAGMA cache_size = -32000";

pub struct Store {
    pub(crate) db: Connection,
    /// The half-written comment that the next comment or change is.
    pub(crate) sends: Option<String>,
    /// The next change of a batch waits until then.
    batch_from: Option<DateTime<Utc>>,
}

impl Store {
    pub fn open(path: &Path, key: &DbKey) -> Result<Store, StoreError> {
        let mut db = key.connect(path)?;
        wait_for_others(&mut db)?;
        db.set_prepared_statement_cache_capacity(128);
        db.execute_batch(CACHE)?;
        layout::update(&mut db, layout::FEATURES)?;
        db.execute_batch(words::VOCABULARY)?;
        Ok(Store {
            db,
            sends: None,
            batch_from: None,
        })
    }

    /// For a screen: it can't change anything, and never makes a file that isn't there.
    pub fn read_only(path: &Path, key: &DbKey) -> Result<Store, StoreError> {
        let flags = OpenFlags::default().difference(OpenFlags::SQLITE_OPEN_CREATE);
        let mut db = key.connect_with(path, flags)?;
        wait_for_others(&mut db)?;
        db.set_prepared_statement_cache_capacity(128);
        db.execute_batch(CACHE)?;
        layout::update(&mut db, layout::FEATURES)?;
        db.execute_batch(words::VOCABULARY)?;
        db.execute_batch("PRAGMA query_only = ON")?;
        Ok(Store {
            db,
            sends: None,
            batch_from: None,
        })
    }

    pub(crate) fn change(&mut self) -> rusqlite::Result<Transaction<'_>> {
        begin(&mut self.db)
    }

    /// Takes content out of the copy with everything around it, because it is gone or this person
    /// can't see it any more. What they wrote and didn't send stays.
    ///
    /// What was below it keeps it as its parent until Confluence says otherwise, so the tree shows
    /// that under "Other content".
    pub fn remove(&mut self, ids: &[u64]) -> Result<(), StoreError> {
        let change = self.change()?;
        layout::forget(&change, ids)?;
        Ok(change.commit()?)
    }

    /// The same for whole spaces.
    pub fn remove_spaces(&mut self, ids: &[u64]) -> Result<(), StoreError> {
        let change = self.change()?;
        layout::forget_spaces(&change, ids)?;
        Ok(change.commit()?)
    }

    /// Empties the copy, so that sync gets everything again. What this person wrote and didn't
    /// send stays.
    pub fn copy_again(&mut self) -> Result<(), StoreError> {
        let change = self.change()?;
        layout::empty(&change)?;
        Ok(change.commit()?)
    }
}

/// As JSON, compressed. Texts of pages are large, and most of it is the same words.
fn pack(value: &impl Serialize) -> Result<Vec<u8>, StoreError> {
    let mut out = ZlibEncoder::new(Vec::new(), Compression::fast());
    let packed = serde_json::to_vec(value).map_err(|_| StoreError::Damaged)?;
    out.write_all(&packed).map_err(|_| StoreError::Damaged)?;
    out.finish().map_err(|_| StoreError::Damaged)
}

fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StoreError> {
    let mut json = Vec::new();
    let read = ZlibDecoder::new(bytes).read_to_end(&mut json);
    read.map_err(|_| StoreError::Damaged)?;
    serde_json::from_slice(&json).map_err(|_| StoreError::Damaged)
}

fn to_json(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Damaged)
}

fn from_json<T: DeserializeOwned>(json: &str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}

/// Confluence gives milliseconds. This keeps more, so what is stored equals what came in.
pub(super) fn time(at: DateTime<Utc>) -> i64 {
    at.timestamp_micros()
}

pub(crate) fn from_time(at: i64) -> Result<DateTime<Utc>, StoreError> {
    DateTime::from_timestamp_micros(at).ok_or(StoreError::Damaged)
}

#[cfg(test)]
mod tests;
