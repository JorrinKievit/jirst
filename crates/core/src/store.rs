//! The local copy: an encrypted SQLite file per site and account.

use std::{collections::HashSet, fmt, fmt::Write, path::Path};

use chrono::DateTime;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, Transaction, params};
use serde_json::Value;

use crate::model::{RefKind, Reference, WorkItem};

/// The layout this version reads and writes, kept in `PRAGMA user_version`.
const LAYOUT: i64 = 1;

/// The key of the local copy. It lives in the keychain and never in debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct DbKey([u8; 32]);

impl DbKey {
    pub fn random() -> Result<DbKey, getrandom::Error> {
        let mut key = [0; 32];
        getrandom::fill(&mut key)?;
        Ok(DbKey(key))
    }

    pub(crate) fn to_hex(&self) -> String {
        self.0.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }

    pub(crate) fn from_hex(hex: &str) -> Option<DbKey> {
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut key = [0; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(DbKey(key))
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(***)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Another key, a damaged file, or a layout from a newer Jirst.
    #[error("the local copy can't be opened")]
    WrongKey,
    #[error("the local copy gave an error: {0}")]
    Sqlite(rusqlite::Error),
    #[error("the local copy holds something unreadable")]
    Damaged,
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> StoreError {
        match error.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => StoreError::WrongKey,
            _ => StoreError::Sqlite(error),
        }
    }
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path, key: &DbKey) -> Result<Store, StoreError> {
        let mut db = Connection::open(path)?;
        db.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))?;
        // The first read is what tells whether the key fits.
        let layout =
            |db: &Connection| db.pragma_query_value(None, "user_version", |row| row.get(0));
        let found: i64 = layout(&db)?;
        if found > LAYOUT {
            return Err(StoreError::WrongKey);
        }
        db.execute_batch(
            "PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;",
        )?;
        if found == 0 {
            let change = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if layout(&change)? == 0 {
                change.execute_batch(
                    "CREATE TABLE work_item (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE,
                         space_key TEXT NOT NULL, updated INTEGER NOT NULL, fields TEXT NOT NULL);
                     CREATE TABLE reference (kind TEXT NOT NULL, id TEXT NOT NULL,
                         name TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (kind, id));
                     CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL);",
                )?;
                change.pragma_update(None, "user_version", LAYOUT)?;
            }
            change.commit()?;
        }
        Ok(Store { db })
    }

    /// Saves work items. A version older than the stored one is skipped.
    pub fn save_work_items(&mut self, items: &[WorkItem]) -> Result<(), StoreError> {
        self.save_page(items, &[])
    }

    /// Saves work items and settings together, or nothing at all.
    pub fn save_page(
        &mut self,
        items: &[WorkItem],
        settings: &[(&str, &str)],
    ) -> Result<(), StoreError> {
        let change = self.db.transaction()?;
        for item in items {
            save_work_item(&change, item)?;
        }
        for (name, value) in settings {
            set_setting(&change, name, value)?;
        }
        Ok(change.commit()?)
    }

    pub fn work_item(&self, key: &str) -> Result<Option<WorkItem>, StoreError> {
        let sql = "SELECT id, key, space_key, updated, fields FROM work_item WHERE key = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let row = query
            .query_row([key], |row| Ok(read_work_item(row)))
            .optional()?;
        row.transpose()
    }

    pub fn work_items(&self) -> Result<Vec<WorkItem>, StoreError> {
        let sql = "SELECT id, key, space_key, updated, fields FROM work_item";
        let mut query = self.db.prepare_cached(sql)?;
        query
            .query_map([], |row| Ok(read_work_item(row)))?
            .map(|row| row?)
            .collect()
    }

    pub fn work_item_ids(&self) -> Result<HashSet<u64>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT id FROM work_item")?;
        let ids = query.query_map([], |row| row.get::<_, i64>(0))?;
        Ok(ids
            .map(|id| Ok(id? as u64))
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn work_item_count(&self) -> Result<u64, StoreError> {
        let sql = "SELECT count(*) FROM work_item";
        Ok(self.db.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
    }

    /// Gives the keys of the work items it removed.
    pub fn remove_work_items(&mut self, ids: &[u64]) -> Result<Vec<String>, StoreError> {
        let mut keys = Vec::new();
        let change = self.db.transaction()?;
        for id in ids {
            let sql = "DELETE FROM work_item WHERE id = ?1 RETURNING key";
            let key = change
                .prepare_cached(sql)?
                .query_row([*id as i64], |row| row.get(0));
            keys.extend(key.optional()?);
        }
        change.commit()?;
        Ok(keys)
    }

    pub fn replace_references(
        &mut self,
        kind: RefKind,
        all: &[Reference],
    ) -> Result<(), StoreError> {
        let change = self.db.transaction()?;
        change.execute("DELETE FROM reference WHERE kind = ?1", [kind.name()])?;
        for reference in all {
            let Reference { id, name, json, .. } = reference;
            change.execute(
                "INSERT OR REPLACE INTO reference (kind, id, name, json) VALUES (?1, ?2, ?3, ?4)",
                params![kind.name(), id, name, json.to_string()],
            )?;
        }
        Ok(change.commit()?)
    }

    /// All references of one kind, by name.
    pub fn references(&self, kind: RefKind) -> Result<Vec<Reference>, StoreError> {
        let sql = "SELECT id, name, json FROM reference WHERE kind = ?1
                   ORDER BY name COLLATE NOCASE, id";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([kind.name()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
        })?;
        rows.map(|row| {
            let (id, name, json) = row?;
            let json = parse(&json)?;
            Ok(Reference {
                kind,
                id,
                name,
                json,
            })
        })
        .collect()
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT value FROM setting WHERE name = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([name], |row| row.get(0)).optional()?)
    }

    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<(), StoreError> {
        set_setting(&self.db, name, value)
    }
}

impl RefKind {
    fn name(self) -> &'static str {
        match self {
            RefKind::Space => "space",
            RefKind::Board => "board",
            RefKind::Filter => "filter",
            RefKind::Status => "status",
            RefKind::Field => "field",
            RefKind::WorkType => "work_type",
            RefKind::Priority => "priority",
        }
    }
}

fn save_work_item(change: &Transaction, item: &WorkItem) -> Result<(), StoreError> {
    let (id, updated) = (item.id as i64, item.updated.timestamp_millis());
    let sql = "SELECT updated > ?2 FROM work_item WHERE id = ?1";
    let mut newer = change.prepare_cached(sql)?;
    let newer: Option<bool> = newer
        .query_row([id, updated], |row| row.get(0))
        .optional()?;
    if newer == Some(true) {
        return Ok(());
    }
    // A moved work item keeps its id and gets a new key, so an old row can still hold this key.
    let sql = "DELETE FROM work_item WHERE key = ?1 AND id <> ?2";
    change.prepare_cached(sql)?.execute(params![item.key, id])?;
    let sql = "INSERT OR REPLACE INTO work_item (id, key, space_key, updated, fields)
               VALUES (?1, ?2, ?3, ?4, ?5)";
    let fields = item.fields.to_string();
    let values = params![id, item.key, item.space_key, updated, fields];
    change.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

fn set_setting(db: &Connection, name: &str, value: &str) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)";
    db.prepare_cached(sql)?.execute([name, value])?;
    Ok(())
}

fn read_work_item(row: &Row) -> Result<WorkItem, StoreError> {
    let updated = DateTime::from_timestamp_millis(row.get(3)?).ok_or(StoreError::Damaged)?;
    Ok(WorkItem {
        id: row.get::<_, i64>(0)? as u64,
        key: row.get(1)?,
        space_key: row.get(2)?,
        updated,
        fields: parse(&row.get::<_, String>(4)?)?,
    })
}

fn parse(json: &str) -> Result<Value, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;
    use tempfile::TempDir;

    use super::*;

    fn item(id: u64, key: &str, updated: &str) -> WorkItem {
        WorkItem {
            id,
            key: key.into(),
            space_key: key.split_once('-').unwrap().0.into(),
            updated: updated.parse().unwrap(),
            fields: json!({"summary": format!("Unmistakable summary {updated}")}),
        }
    }

    fn new_store() -> (TempDir, PathBuf, DbKey, Store) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let store = Store::open(&path, &key).unwrap();
        (dir, path, key, store)
    }

    const TEN: &str = "2026-01-05T10:00:00.123Z";
    const ELEVEN: &str = "2026-01-05T11:00:00Z";

    #[test]
    fn keeps_work_items_after_reopening() {
        let (_dir, path, key, mut store) = new_store();
        let items = [item(1, "AB-1", TEN), item(2, "CD-1", ELEVEN)];
        store.save_work_items(&items).unwrap();
        drop(store);
        let store = Store::open(&path, &key).unwrap();
        for item in items {
            assert_eq!(store.work_item(&item.key).unwrap(), Some(item));
        }
        assert_eq!(store.work_item_ids().unwrap(), HashSet::from([1, 2]));
        assert_eq!(store.work_item("AB-9").unwrap(), None);
    }

    #[test]
    fn file_is_unreadable_without_the_key() {
        let (dir, _path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        // Checked while open, so the write-ahead log is looked at too.
        for file in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            for secret in [&b"Unmistakable"[..], b"SQLite format 3"] {
                assert!(!bytes.windows(secret.len()).any(|part| part == secret));
            }
        }
    }

    #[test]
    fn wrong_key_is_reported() {
        let (_dir, path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        drop(store);
        let before = std::fs::read(&path).unwrap();
        let other = DbKey::random().unwrap();
        assert!(matches!(
            Store::open(&path, &other),
            Err(StoreError::WrongKey)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn older_version_never_overwrites_newer() {
        let (_dir, _path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", ELEVEN)]).unwrap();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        assert_eq!(
            store.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", ELEVEN))
        );
    }

    #[test]
    fn moved_work_item_gets_its_new_key() {
        let (_dir, _path, _key, mut store) = new_store();
        store
            .save_work_items(&[item(1, "AB-1", TEN), item(2, "CD-1", TEN)])
            .unwrap();
        store.save_work_items(&[item(1, "CD-1", ELEVEN)]).unwrap();
        assert_eq!(store.work_item("CD-1").unwrap().unwrap().id, 1);
        assert_eq!(store.work_item("AB-1").unwrap(), None);
        assert_eq!(store.work_item_ids().unwrap(), HashSet::from([1]));
    }

    #[test]
    fn reading_works_while_writing() {
        let (_dir, path, key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        let writing = store.db.transaction().unwrap();
        save_work_item(&writing, &item(1, "AB-1", ELEVEN)).unwrap();
        let reader = Store::open(&path, &key).unwrap();
        assert_eq!(
            reader.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", TEN))
        );
        writing.commit().unwrap();
        assert_eq!(
            reader.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", ELEVEN))
        );
    }

    #[test]
    fn references_are_replaced_and_sorted() {
        let (_dir, _path, _key, mut store) = new_store();
        let space = |id: &str, name: &str| Reference {
            kind: RefKind::Space,
            id: id.into(),
            name: name.into(),
            json: json!({"key": id}),
        };
        store
            .replace_references(RefKind::Space, &[space("9", "Old")])
            .unwrap();
        let (one, two) = (space("1", "beta"), space("2", "Alpha"));
        store
            .replace_references(RefKind::Space, &[one.clone(), two.clone()])
            .unwrap();
        assert_eq!(store.references(RefKind::Space).unwrap(), [two, one]);
        assert_eq!(store.references(RefKind::Board).unwrap(), []);
    }

    #[test]
    fn removes_work_items_and_names_them() {
        let (_dir, _path, _key, mut store) = new_store();
        store
            .save_work_items(&[item(1, "AB-1", TEN), item(2, "AB-2", TEN)])
            .unwrap();
        assert_eq!(store.remove_work_items(&[2, 3]).unwrap(), ["AB-2"]);
        assert_eq!(store.work_item_count().unwrap(), 1);
    }

    #[test]
    fn keeps_settings() {
        let (_dir, path, key, mut store) = new_store();
        store.set_setting("last", "1").unwrap();
        store.set_setting("last", "2").unwrap();
        let store = Store::open(&path, &key).unwrap();
        assert_eq!(store.setting("last").unwrap().as_deref(), Some("2"));
        assert_eq!(store.setting("other").unwrap(), None);
    }
}
