//! What sync wants to know about the copy: what is in it, and what is still missing.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use super::{
    Store,
    comments::{comment, damaged, thread},
    content::{put_content, read_content},
    from_time,
    layout::Feature,
    to_json,
};
use crate::{
    store::StoreError,
    wiki::{About, Comment, Kind, Life, Version, calls::content::Around, notices::on_comments},
};

pub(super) const FEATURE: Feature = Feature {
    // The texts themselves are spread over many pages of the file, and each has to be decrypted.
    steps: &[
        (
            "versions of texts",
            "CREATE INDEX text_version ON text (content, version_at, version);",
        ),
        // Their text changed without a new version.
        (
            "texts to ask again",
            "CREATE TABLE text_again (content INTEGER PRIMARY KEY);",
        ),
    ],
    forget: &["DELETE FROM text_again WHERE content IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

/// All lists came in once.
const LISTS_DONE: &str = "sync.lists_done";
/// Everything that sync gets by itself has its text.
const TEXTS_DONE: &str = "sync.texts_done";
/// Labels, stars and the like were read for everything once.
const EXTRAS_DONE: &str = "sync.extras_done";
const COMMENTS_DONE: &str = "sync.comments_done";
const FILES_DONE: &str = "sync.files_done";
/// The texts that sync gets without anyone asking: those of the pages that changed last.
const TEXTS: usize = 20_000;

/// Something in the copy, without what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    pub kind: Kind,
    pub space: u64,
    pub status: Life,
}

/// A comment in the copy, without its text.
#[derive(Clone, PartialEq)]
pub(crate) struct KnownComment {
    pub page: u64,
    pub parent: Option<u64>,
    pub version: Version,
    pub about: Option<About>,
}

impl Store {
    /// Whether the tree of every space is whole. Until then something can be missing.
    pub fn is_copied(&self) -> Result<bool, StoreError> {
        Ok(self.setting(LISTS_DONE)?.is_some())
    }

    /// Whether search can find words in all texts that Jirst keeps.
    pub fn texts_complete(&self) -> Result<bool, StoreError> {
        Ok(self.setting(TEXTS_DONE)?.is_some())
    }

    /// Whether the labels, stars, likes, statuses and restrictions of everything are known. Until
    /// then a list, count or filter on them has to say that it can miss some.
    pub fn extras_complete(&self) -> Result<bool, StoreError> {
        Ok(self.setting(EXTRAS_DONE)?.is_some())
    }

    /// Whether every comment is here.
    pub fn comments_complete(&self) -> Result<bool, StoreError> {
        Ok(self.setting(COMMENTS_DONE)?.is_some())
    }

    /// Whether the list of files of every page is here.
    pub fn files_complete(&self) -> Result<bool, StoreError> {
        Ok(self.setting(FILES_DONE)?.is_some())
    }

    pub(crate) fn set_copied(&mut self) -> Result<(), StoreError> {
        self.set_setting(LISTS_DONE, "yes")
    }

    pub(crate) fn set_texts_complete(&mut self) -> Result<(), StoreError> {
        self.set_setting(TEXTS_DONE, "yes")
    }

    pub(crate) fn set_extras_complete(&mut self) -> Result<(), StoreError> {
        self.set_setting(EXTRAS_DONE, "yes")
    }

    pub(crate) fn set_comments_complete(&mut self) -> Result<(), StoreError> {
        // A page that comes later can have older ones.
        let sql = "INSERT OR IGNORE INTO comments_read SELECT id FROM content";
        self.db.execute(sql, [])?;
        self.set_setting(COMMENTS_DONE, "yes")
    }

    pub(crate) fn set_files_complete(&mut self) -> Result<(), StoreError> {
        self.set_setting(FILES_DONE, "yes")
    }

    pub(crate) fn drop_setting(&mut self, name: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM setting WHERE name = ?1", [name])?;
        Ok(())
    }

    /// Everything that Confluence has, also what is in the trash, of one space or of all.
    pub(crate) fn known(&self, space: Option<u64>) -> Result<HashMap<u64, Known>, StoreError> {
        let sql = "SELECT id, kind, space, status FROM content
                   WHERE (?1 IS NULL OR space = ?1) AND id < 1 << 62 AND status <> 'draft'";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([space.map(|it| it as i64)])?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            let (kind, status): (String, String) = (row.get(1)?, row.get(3)?);
            let kind = Kind::ALL.into_iter().find(|it| it.name() == kind);
            let status = Life::ALL.into_iter().find(|it| it.name() == status);
            let known = Known {
                kind: kind.ok_or(StoreError::Damaged)?,
                space: row.get::<_, i64>(2)? as u64,
                status: status.ok_or(StoreError::Damaged)?,
            };
            all.insert(row.get::<_, i64>(0)? as u64, known);
        }
        Ok(all)
    }

    /// `None` when it isn't in the copy.
    pub(crate) fn space_of(&self, id: u64) -> Result<Option<u64>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT space FROM content WHERE id = ?1")?;
        let space = query.query_row([id as i64], |row| row.get::<_, i64>(0));
        Ok(space.optional()?.map(|it| it as u64))
    }

    /// Each space once.
    pub(crate) fn spaces_of(&self, ids: &[u64]) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT DISTINCT space FROM content
                   WHERE id IN (SELECT value FROM json_each(?1))";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([to_json(&ids)?], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn known_kind(&self, id: u64) -> Result<Option<Kind>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT kind FROM content WHERE id = ?1")?;
        let kind = query.query_row([id as i64], |row| row.get::<_, String>(0));
        let kind = kind.optional()?;
        Ok(kind.and_then(|kind| Kind::ALL.into_iter().find(|it| it.name() == kind)))
    }

    /// The version that the copy has of a content. The inner one is `None` when it has none.
    pub(crate) fn version_of(&self, id: u64) -> Result<Option<Option<Version>>, StoreError> {
        let sql = "SELECT version, version_at FROM content WHERE id = ?1";
        version_with(&self.db, sql, id as i64)
    }

    pub(crate) fn version_of_comment(&self, id: u64) -> Result<Option<Version>, StoreError> {
        let sql = "SELECT version, version_at FROM comment WHERE id = ?1";
        Ok(version_with(&self.db, sql, id as i64)?.flatten())
    }

    pub(crate) fn version_of_file(&self, id: &str) -> Result<Option<Version>, StoreError> {
        let sql = "SELECT iif(size IS NULL, 0, version), version_at FROM file WHERE id = ?1";
        Ok(version_with(&self.db, sql, id)?.flatten())
    }

    /// The pages and blog posts whose text is missing or isn't that of their version, the last
    /// changed first: the newest 20,000, and everything that this person opened, starred, or has in
    /// a space that they starred. Also those with a new comment on words.
    pub(crate) fn texts_missing(&self) -> Result<Vec<(u64, Kind, Version)>, StoreError> {
        let of_text = "kind IN ('page', 'blog') AND status IN ('current', 'archived')
                       AND version_at IS NOT NULL AND id < 1 << 62";
        let sql = format!(
            "SELECT id, kind, version, version_at FROM content
             WHERE {of_text} AND (id IN (SELECT content FROM text_again) OR
                 NOT EXISTS (SELECT 1 FROM text WHERE text.content = content.id
                     AND text.version_at = content.version_at AND text.version = content.version)
                 AND (version_at >= ifnull((SELECT version_at FROM content WHERE {of_text}
                         ORDER BY version_at DESC LIMIT 1 OFFSET ?1), 0)
                     OR id IN (SELECT content FROM visit)
                     OR space IN (SELECT id FROM space WHERE json_extract(data, '$.starred'))
                     OR json_extract(data, '$.extras.starred')))
             ORDER BY version_at DESC, id"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let mut rows = query.query([TEXTS as i64 - 1])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let kind = match row.get::<_, String>(1)?.as_str() {
                "page" => Kind::Page,
                _ => Kind::Blog,
            };
            let version = Version {
                number: row.get::<_, i64>(2)? as u64,
                at: from_time(row.get(3)?)?,
            };
            all.push((row.get::<_, i64>(0)? as u64, kind, version));
        }
        Ok(all)
    }

    /// What search can know, in the order of their ids, from behind this one.
    pub(crate) fn ids_after(&self, id: u64, most: usize) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT id FROM content WHERE id > ?1 AND id < 1 << 62 AND status = 'current'
                   ORDER BY id LIMIT ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([id as i64, most as i64], |row| {
            Ok(row.get::<_, i64>(0)? as u64)
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn count_texts(&self) -> Result<u64, StoreError> {
        let sql = "SELECT count(*) FROM text";
        Ok(self.db.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
    }

    /// Stores what is around content that is in the copy, and gives the ids of what differs.
    pub(crate) fn put_around(&mut self, all: &[Around]) -> Result<Vec<u64>, StoreError> {
        let change = self.change()?;
        let mut changed = Vec::new();
        for it in all {
            let mut content = match read_content(&change, it.id) {
                // The next list writes it again.
                Ok(None) | Err(StoreError::Damaged) => continue,
                Ok(Some(content)) => content,
                Err(error) => return Err(error),
            };
            content.extras = it.extras.clone().or(content.extras);
            content.limits = it.limits.clone().or(content.limits);
            content.contributed = it.contributed.or(content.contributed);
            if put_content(&change, &content)? {
                changed.push(it.id);
            }
        }
        change.commit()?;
        Ok(changed)
    }

    /// Every comment on something that isn't in the trash or the archive, because the lists of
    /// comments may not have those.
    pub(crate) fn known_comments(&self) -> Result<HashMap<u64, KnownComment>, StoreError> {
        let sql = "SELECT comment.id, page, comment.parent, comment.version, comment.version_at,
                       about FROM comment JOIN content ON content.id = page
                   WHERE status = 'current'";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            let about: Option<String> = row.get(5)?;
            let known = KnownComment {
                page: row.get::<_, i64>(1)? as u64,
                parent: row.get::<_, Option<i64>>(2)?.map(|it| it as u64),
                version: Version {
                    number: row.get::<_, i64>(3)? as u64,
                    at: from_time(row.get(4)?)?,
                },
                about: about.map(|it| super::from_json(&it)).transpose()?,
            };
            all.insert(row.get::<_, i64>(0)? as u64, known);
        }
        Ok(all)
    }

    /// What changes on a comment without a new version: which one it answers, and whether it is
    /// resolved.
    pub(crate) fn put_comment_state(
        &mut self,
        all: &[(u64, Option<u64>, Option<About>)],
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        let mut new = Vec::new();
        for (id, parent, about) in all {
            if let Some(old) = comment(&change, *id).or_else(damaged)? {
                let (parent, about) = (*parent, about.clone());
                new.push((
                    Some(old.clone()),
                    Comment {
                        parent,
                        about,
                        ..old
                    },
                ));
            }
            let sql = "UPDATE comment SET parent = ?2, about = ?3 WHERE id = ?1";
            let about = about.as_ref().map(to_json).transpose()?;
            change.prepare_cached(sql)?.execute(params![
                *id as i64,
                parent.map(|it| it as i64),
                about
            ])?;
        }
        on_comments(&change, &new, |it| thread(&change, it))?;
        Ok(change.commit()?)
    }

    /// Every file of something that isn't in the trash or the archive, with its page and name.
    pub(crate) fn known_files(
        &self,
    ) -> Result<HashMap<String, (u64, String, Version)>, StoreError> {
        // One without a size is from before Jirst kept that, so it has to come again.
        let sql = "SELECT file.id, page, iif(file.size IS NULL, 0, file.version),
                       file.version_at, name FROM file
                   JOIN content ON content.id = page WHERE status = 'current'";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            let version = Version {
                number: row.get::<_, i64>(2)? as u64,
                at: from_time(row.get(3)?)?,
            };
            let page = row.get::<_, i64>(1)? as u64;
            all.insert(row.get(0)?, (page, row.get(4)?, version));
        }
        Ok(all)
    }
}

/// `None` when there is no such row.
fn version_with(
    db: &Connection,
    sql: &str,
    id: impl rusqlite::ToSql,
) -> Result<Option<Option<Version>>, StoreError> {
    let mut query = db.prepare_cached(sql)?;
    let row = query.query_row([id], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?))
    });
    let Some((number, at)) = row.optional()? else {
        return Ok(None);
    };
    let version = number.zip(at).map(|(number, at)| {
        let at: DateTime<Utc> = from_time(at)?;
        Ok::<_, StoreError>(Version {
            number: number as u64,
            at,
        })
    });
    Ok(Some(version.transpose()?))
}
