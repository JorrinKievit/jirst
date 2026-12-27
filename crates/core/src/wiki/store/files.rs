//! Which files the pages have. Their bytes are in [`Files`](crate::files::Files).

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{OptionalExtension, Row, params};

use super::{
    Store, content::is_here, from_json, from_time, layout::Feature, new::real_id, time, to_json,
};
use crate::{
    search::fold,
    store::StoreError,
    wiki::{AboutFile, FileOf, FilesOf, Version},
};

/// How long search can be behind. Measured: some 30 seconds.
const BEHIND: TimeDelta = TimeDelta::minutes(3);

pub(super) const FEATURE: Feature = Feature {
    steps: &[
        (
            "files",
            "CREATE TABLE file (id TEXT PRIMARY KEY, page INTEGER NOT NULL, name TEXT NOT NULL,
            kind TEXT NOT NULL, media TEXT NOT NULL, version INTEGER NOT NULL,
            version_at INTEGER NOT NULL);
        CREATE INDEX file_page ON file (page);",
        ),
        (
            "files by time",
            "CREATE INDEX file_time ON file (version_at, id, page);",
        ),
        (
            // `size` is NULL for one from before this step, and then it comes again. `labels` is a
            // JSON list, and NULL until someone looked at the files of its page. `labels_at` is when a
            // change of them went out from here.
            "about files",
            "ALTER TABLE file ADD COLUMN size INTEGER;
        ALTER TABLE file ADD COLUMN changed_by TEXT;
        ALTER TABLE file ADD COLUMN comment TEXT NOT NULL DEFAULT '';
        ALTER TABLE file ADD COLUMN labels TEXT;
        ALTER TABLE file ADD COLUMN labels_at INTEGER;",
        ),
    ],
    forget: &["DELETE FROM file WHERE page IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

/// What [`read`] reads.
macro_rules! columns {
    () => {
        "file.id, file.page, file.name, file.kind, file.media, file.version, file.version_at,
        file.size, file.changed_by, file.comment"
    };
}

/// A file with its labels. `None` for labels that never came.
pub(crate) type WithLabels = (FileOf, Option<Vec<String>>);

impl Store {
    /// The files of a page by name.
    pub fn files(&self, page: u64) -> Result<Vec<FileOf>, StoreError> {
        let sql = concat!(
            "SELECT ",
            columns!(),
            " FROM file WHERE page = ?1 ORDER BY name, id"
        );
        let mut query = self.db.prepare_cached(sql)?;
        let page = real_id(&self.db, page)?;
        let mut rows = query.query([page as i64])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        Ok(all)
    }

    /// The files with all these words somewhere in their names, by name.
    // ponytail: reads every name, so with 100,000 files it takes some 100 ms. An index of words
    // when a search box needs it faster.
    pub fn find_files(&self, typed: &str) -> Result<Vec<FileOf>, StoreError> {
        let typed = fold(typed);
        let words: Vec<&str> = typed.split_whitespace().collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let sql = concat!("SELECT ", columns!(), " FROM file ORDER BY name, id");
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(2)?;
            let name = fold(&name);
            if words.iter().all(|it| name.contains(it)) {
                found.push(read(row)?);
            }
        }
        Ok(found)
    }

    /// The files of every page.
    pub(crate) fn all_files(&self) -> Result<Vec<FileOf>, StoreError> {
        let sql = concat!("SELECT ", columns!(), " FROM file");
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        Ok(all)
    }

    /// The last changed files of current content in these spaces, newest first.
    pub(crate) fn last_files(
        &self,
        spaces: &HashSet<u64>,
        most: usize,
    ) -> Result<Vec<FileOf>, StoreError> {
        let sql = concat!(
            "SELECT ",
            columns!(),
            " FROM file CROSS JOIN content ON content.id = file.page
                   WHERE content.status = 'current'
                       AND content.space IN (SELECT value FROM json_each(?1))
                   ORDER BY file.version_at DESC, file.id DESC LIMIT ?2"
        );
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query(params![to_json(spaces)?, most as i64])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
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
            // Its labels don't come with it, so they stay.
            let sql = "INSERT INTO file (id, page, name, kind, media, version, version_at, size,
                           changed_by, comment)
                       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                       ON CONFLICT (id) DO UPDATE SET page = excluded.page, name = excluded.name,
                           kind = excluded.kind, media = excluded.media,
                           version = excluded.version, version_at = excluded.version_at,
                           size = excluded.size, changed_by = excluded.changed_by,
                           comment = excluded.comment";
            change.prepare_cached(sql)?.execute(params![
                it.id,
                it.page as i64,
                it.name,
                it.kind,
                it.media,
                it.version.number as i64,
                time(it.version.at),
                it.about.size.map(|it| it as i64),
                it.about.by,
                it.about.comment,
            ])?;
        }
        Ok(change.commit()?)
    }

    /// The files with their labels, without what waits. See [`Store::file_rows`].
    pub(crate) fn files_with_labels(&self, of: FilesOf) -> Result<Vec<WithLabels>, StoreError> {
        let (sql, id) = match of {
            FilesOf::Page(page) => (
                concat!(
                    "SELECT ",
                    columns!(),
                    ", file.labels FROM file WHERE page = ?1"
                ),
                real_id(&self.db, page)?,
            ),
            FilesOf::Space(space) => (
                concat!(
                    "SELECT ",
                    columns!(),
                    ", file.labels FROM file JOIN content ON content.id = file.page
                    WHERE content.space = ?1 AND content.status = 'current'"
                ),
                space,
            ),
        };
        self.with_labels(sql, id as i64)
    }

    pub(crate) fn file_with_labels(&self, id: &str) -> Result<Option<WithLabels>, StoreError> {
        let sql = concat!(
            "SELECT ",
            columns!(),
            ", file.labels FROM file WHERE id = ?1"
        );
        Ok(self.with_labels(sql, id)?.pop())
    }

    fn with_labels(
        &self,
        sql: &str,
        id: impl rusqlite::ToSql,
    ) -> Result<Vec<WithLabels>, StoreError> {
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([id])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let labels: Option<String> = row.get(10)?;
            let labels = labels.map(|it| from_json(&it)).transpose()?;
            all.push((read(row)?, labels));
        }
        Ok(all)
    }

    /// The labels of files as search has them. It can be behind, so it doesn't count for one whose
    /// labels just changed from here.
    pub fn put_file_labels(
        &mut self,
        all: &[(String, Vec<String>)],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        for (id, labels) in all {
            let sql = "UPDATE file SET labels = ?2 WHERE id = ?1
                       AND (labels_at IS NULL OR abs(labels_at - ?3) > ?4)";
            change.prepare_cached(sql)?.execute(params![
                id,
                to_json(labels)?,
                time(now),
                BEHIND.num_microseconds()
            ])?;
        }
        Ok(change.commit()?)
    }

    /// The labels of a file right after they changed, from the file itself.
    pub(crate) fn labels_of_now(
        &mut self,
        id: &str,
        labels: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let sql = "UPDATE file SET labels = ?2, labels_at = ?3 WHERE id = ?1";
        self.db
            .execute(sql, params![id, to_json(&labels)?, time(now)])?;
        Ok(())
    }

    pub fn remove_files(&mut self, ids: &[String]) -> Result<(), StoreError> {
        let sql = "DELETE FROM file WHERE id IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [to_json(&ids)?])?;
        Ok(())
    }
}

fn read(row: &Row) -> Result<FileOf, StoreError> {
    Ok(FileOf {
        id: row.get(0)?,
        page: row.get::<_, i64>(1)? as u64,
        name: row.get(2)?,
        kind: row.get(3)?,
        media: row.get(4)?,
        version: Version {
            number: row.get::<_, i64>(5)? as u64,
            at: from_time(row.get(6)?)?,
        },
        about: AboutFile {
            size: row.get::<_, Option<i64>>(7)?.map(|it| it as u64),
            by: row.get(8)?,
            comment: row.get(9)?,
        },
    })
}
