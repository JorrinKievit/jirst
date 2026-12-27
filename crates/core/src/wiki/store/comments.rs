//! Comments that Confluence has. One that someone is still writing is in `drafts.rs`.

use rusqlite::{OptionalExtension, Row, params};

use super::{Store, content::is_here, from_json, from_time, layout::Feature, time, to_json};
use crate::{
    store::StoreError,
    wiki::{Comment, Version},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "comments",
        "CREATE TABLE comment (id INTEGER PRIMARY KEY, page INTEGER NOT NULL, parent INTEGER,
            person TEXT, at INTEGER NOT NULL, version INTEGER NOT NULL,
            version_at INTEGER NOT NULL, doc TEXT NOT NULL, likes INTEGER, about TEXT);
        CREATE INDEX comment_page ON comment (page);",
    )],
    forget: &["DELETE FROM comment WHERE page IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

impl Store {
    /// Those below a page and those in its text, with their replies, oldest first.
    pub fn comments(&self, page: u64) -> Result<Vec<Comment>, StoreError> {
        let sql = "SELECT * FROM comment WHERE page = ?1 ORDER BY at, id";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([page as i64])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        Ok(all)
    }

    /// Adds or changes comments. One of a page that isn't in the copy is left out, because this
    /// person may have lost the page while Confluence answered. So is a version that is older than
    /// the stored one.
    /// Gives the pages whose text has to come again: with a comment on words the text gets a mark,
    /// without a new version.
    pub fn put_comments(&mut self, comments: &[Comment]) -> Result<Vec<u64>, StoreError> {
        let change = self.change()?;
        let mut marked = Vec::new();
        for it in comments {
            let sql = "SELECT version_at FROM comment WHERE id = ?1";
            let mut stored = change.prepare_cached(sql)?;
            let stored = stored.query_row([it.id as i64], |row| row.get::<_, i64>(0));
            let stored = stored.optional()?;
            let is_older = stored.is_some_and(|at| time(it.version.at) < at);
            if is_older || !is_here(&change, it.page)? {
                continue;
            }
            let sql = "INSERT OR REPLACE INTO comment
                       (id, page, parent, person, at, version, version_at, doc, likes, about)
                       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                           ifnull(?9, (SELECT likes FROM comment WHERE id = ?1)), ?10)";
            change.prepare_cached(sql)?.execute(params![
                it.id as i64,
                it.page as i64,
                it.parent.map(|id| id as i64),
                it.by,
                time(it.at),
                it.version.number as i64,
                time(it.version.at),
                to_json(&it.doc)?,
                it.likes.map(|likes| likes as i64),
                it.about.as_ref().map(to_json).transpose()?,
            ])?;
            let has_text = "SELECT 1 FROM text WHERE content = ?1";
            if stored.is_none()
                && it.about.is_some()
                && change.prepare_cached(has_text)?.exists([it.page as i64])?
            {
                let sql = "INSERT OR IGNORE INTO text_again VALUES (?1)";
                change.prepare_cached(sql)?.execute([it.page as i64])?;
                marked.push(it.page);
            }
        }
        Ok(change.commit().map(|()| marked)?)
    }

    pub fn remove_comments(&mut self, ids: &[u64]) -> Result<(), StoreError> {
        let sql = "DELETE FROM comment WHERE id IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [to_json(&ids)?])?;
        Ok(())
    }
}

fn read(row: &Row) -> Result<Comment, StoreError> {
    let number = |name| row.get::<_, i64>(name);
    let about: Option<String> = row.get("about")?;
    Ok(Comment {
        id: number("id")? as u64,
        page: number("page")? as u64,
        parent: row.get::<_, Option<i64>>("parent")?.map(|id| id as u64),
        by: row.get("person")?,
        at: from_time(number("at")?)?,
        version: Version {
            number: number("version")? as u64,
            at: from_time(number("version_at")?)?,
        },
        doc: from_json(&row.get::<_, String>("doc")?)?,
        likes: row.get::<_, Option<i64>>("likes")?.map(|it| it as u64),
        about: about.map(|it| from_json(&it)).transpose()?,
    })
}
