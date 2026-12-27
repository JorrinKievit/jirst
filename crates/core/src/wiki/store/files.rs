//! Which files the pages have. Their bytes are in [`Files`](crate::files::Files).

use rusqlite::{OptionalExtension, params};

use super::{Store, content::is_here, from_time, layout::Feature, time, to_json};
use crate::{
    store::StoreError,
    wiki::{FileOf, Version},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "files",
        "CREATE TABLE file (id TEXT PRIMARY KEY, page INTEGER NOT NULL, name TEXT NOT NULL,
            kind TEXT NOT NULL, media TEXT NOT NULL, version INTEGER NOT NULL,
            version_at INTEGER NOT NULL);
        CREATE INDEX file_page ON file (page);",
    )],
    forget: &["DELETE FROM file WHERE page IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

impl Store {
    /// The files of a page by name.
    pub fn files(&self, page: u64) -> Result<Vec<FileOf>, StoreError> {
        let sql = "SELECT id, page, name, kind, media, version, version_at FROM file
                   WHERE page = ?1 ORDER BY name, id";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([page as i64])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(FileOf {
                id: row.get(0)?,
                page: row.get::<_, i64>(1)? as u64,
                name: row.get(2)?,
                kind: row.get(3)?,
                media: row.get(4)?,
                version: Version {
                    number: row.get::<_, i64>(5)? as u64,
                    at: from_time(row.get(6)?)?,
                },
            });
        }
        Ok(all)
    }

    /// Adds or changes files. Leaves out the same ones as [`Store::put_comments`].
    pub fn put_files(&mut self, files: &[FileOf]) -> Result<(), StoreError> {
        let change = self.change()?;
        for it in files {
            let mut stored = change.prepare_cached("SELECT version_at FROM file WHERE id = ?1")?;
            let stored = stored.query_row([&it.id], |row| row.get::<_, i64>(0));
            let is_older = stored
                .optional()?
                .is_some_and(|at| time(it.version.at) < at);
            if is_older || !is_here(&change, it.page)? {
                continue;
            }
            let sql = "INSERT OR REPLACE INTO file
                       (id, page, name, kind, media, version, version_at)
                       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
            change.prepare_cached(sql)?.execute(params![
                it.id,
                it.page as i64,
                it.name,
                it.kind,
                it.media,
                it.version.number as i64,
                time(it.version.at),
            ])?;
        }
        Ok(change.commit()?)
    }

    pub fn remove_files(&mut self, ids: &[String]) -> Result<(), StoreError> {
        let sql = "DELETE FROM file WHERE id IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [to_json(&ids)?])?;
        Ok(())
    }
}
