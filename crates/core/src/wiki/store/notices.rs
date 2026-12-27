//! What others did, what this person watches, and what they want to hear. The tables are those of
//! Jira's notices, so that [`NoticeStore`] reads both.

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;

use super::{Store, from_json, layout::Feature, to_json};
use crate::{
    notices::{KEPT_FOR, Notice, NoticeKind, NoticeStore, Wish},
    store::StoreError,
    wiki::notices::{News, Wishes},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "notices",
        "CREATE TABLE notice (id TEXT PRIMARY KEY, item INTEGER NOT NULL, comment INTEGER,
            kind TEXT NOT NULL, person TEXT, at INTEGER NOT NULL, words TEXT NOT NULL,
            direct INTEGER NOT NULL, read INTEGER NOT NULL, told INTEGER NOT NULL);
        CREATE INDEX notice_item ON notice (item);
        CREATE INDEX notice_untold ON notice (at) WHERE NOT told;
        CREATE TABLE notice_since (space INTEGER PRIMARY KEY, at INTEGER NOT NULL);
        CREATE TABLE notice_gone (item INTEGER PRIMARY KEY, at INTEGER NOT NULL);
        CREATE TABLE desktop (tag TEXT NOT NULL, item INTEGER NOT NULL,
            PRIMARY KEY (tag, item)) WITHOUT ROWID;
        -- `is_on` is 0 for a page that this person stopped watching here, and `at` is when they
        -- changed it here. Confluence's own answer has 0 there.
        CREATE TABLE watched (id INTEGER NOT NULL, is_space INTEGER NOT NULL,
            is_on INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (id, is_space)) WITHOUT ROWID;",
    )],
    // The first one needs the content and its comments, so this feature is above theirs. What it
    // had isn't news when it comes back.
    forget: &[
        "INSERT OR REPLACE INTO notice_gone SELECT id, max(ifnull(version_at, 0),
                ifnull((SELECT max(version_at) FROM comment WHERE page = content.id), 0)) / 1000
            FROM content WHERE id IN (SELECT value FROM json_each(?1))",
        "DELETE FROM notice WHERE item IN (SELECT value FROM json_each(?1))",
        "DELETE FROM watched WHERE NOT is_space AND id IN (SELECT value FROM json_each(?1))",
    ],
    forget_spaces: &[
        "DELETE FROM notice_since WHERE space IN (SELECT value FROM json_each(?1))",
        "DELETE FROM watched WHERE is_space AND id IN (SELECT value FROM json_each(?1))",
    ],
    // Those messages are still on the desktop.
    mine: &[("desktop", "1")],
};

/// Search is up to half a minute behind, so for this long what someone changed here counts more.
const SEARCH_LAGS: TimeDelta = TimeDelta::minutes(2);

const WISHES: &str = "notices.wishes";
const ME: &str = "notices.me";

/// Who it is for, and what they have to do with one page.
pub(in crate::wiki) struct Reader {
    pub me: String,
    /// In milliseconds. Nothing from before this counts.
    pub since: i64,
    /// `None` when that isn't known: they never did, or stopped in the browser.
    pub watches_page: Option<bool>,
    pub watches_space: bool,
}

/// `None` while nothing in this space counts, because the first copy isn't done.
pub(in crate::wiki) fn reader(
    db: &Connection,
    space: u64,
    page: u64,
) -> Result<Option<Reader>, StoreError> {
    let sql = "SELECT max(at, ifnull((SELECT at FROM notice_gone WHERE item = ?2), 0)),
                   (SELECT value FROM setting WHERE name = ?3),
                   (SELECT is_on FROM watched WHERE id = ?2 AND NOT is_space),
                   ifnull((SELECT is_on FROM watched WHERE id = ?1 AND is_space), 0)
               FROM notice_since WHERE space = ?1";
    let mut query = db.prepare_cached(sql)?;
    let row = query.query_row(params![space as i64, page as i64, ME], |row| {
        let me: Option<String> = row.get(1)?;
        let (since, watches_page, watches_space) = (row.get(0)?, row.get(2)?, row.get(3)?);
        // A page can come back, or be shared, long after someone mentioned this person on it.
        let oldest = (Utc::now() - KEPT_FOR).timestamp_millis();
        let since = oldest.max(since);
        Ok(me.map(|me| Reader {
            me,
            since,
            watches_page,
            watches_space,
        }))
    });
    Ok(row.optional()?.flatten())
}

/// When likes of this page were told last.
pub(in crate::wiki) fn last_like(
    db: &Connection,
    page: u64,
) -> Result<Option<DateTime<Utc>>, StoreError> {
    let kind = to_json(&NoticeKind::Page(News::Liked))?;
    let sql = "SELECT max(at) FROM notice WHERE item = ?1 AND kind = ?2";
    let mut query = db.prepare_cached(sql)?;
    let at: Option<i64> = query.query_row(params![page as i64, kind], |row| row.get(0))?;
    Ok(at.and_then(DateTime::from_timestamp_millis))
}

fn wishes(db: &Connection) -> Result<Wishes, StoreError> {
    let sql = "SELECT value FROM setting WHERE name = ?1";
    let mut query = db.prepare_cached(sql)?;
    let json: Option<String> = query.query_row([WISHES], |row| row.get(0)).optional()?;
    Ok(json.and_then(|it| from_json(&it).ok()).unwrap_or_default())
}

/// Stores the ones that someone wants in this space. One that is here already stays as it is.
pub(in crate::wiki) fn keep(
    change: &Connection,
    space: u64,
    all: &[Notice],
) -> Result<(), StoreError> {
    if all.is_empty() {
        return Ok(());
    }
    let wishes = wishes(change)?;
    for notice in all {
        let NoticeKind::Page(news) = notice.kind else {
            continue;
        };
        if wishes.in_space(Some(space)).of(news) == Wish::Nothing {
            continue;
        }
        let kind = to_json(&notice.kind)?;
        let person = notice.by.as_ref().map(|by| json!([by.id, by.name]));
        let person = person.map(|it| it.to_string());
        if news == News::Changed {
            // Someone who saves ten times gives one, and a live doc has a version for every pause.
            let sql = "DELETE FROM notice WHERE item = ?1 AND kind = ?2 AND person IS ?3
                       AND NOT read AND at < ?4";
            let at = notice.at.timestamp_millis();
            let row = params![notice.item as i64, kind, person, at];
            change.prepare_cached(sql)?.execute(row)?;
        }
        let sql = "INSERT OR IGNORE INTO notice
                       (id, item, comment, kind, person, at, words, direct, read, told)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)";
        change.prepare_cached(sql)?.execute(params![
            notice.id,
            notice.item as i64,
            news.comment().map(|it| it as i64),
            kind,
            person,
            notice.at.timestamp_millis(),
            notice.words,
            notice.direct,
            notice.read,
        ])?;
    }
    Ok(())
}

pub(super) fn drop_comments(change: &Transaction, ids: &[u64]) -> Result<(), StoreError> {
    let sql = "DELETE FROM notice WHERE comment IN (SELECT value FROM json_each(?1))";
    change.prepare_cached(sql)?.execute([to_json(&ids)?])?;
    Ok(())
}

pub(super) fn opened(db: &Connection, page: u64) -> Result<(), StoreError> {
    let sql = "UPDATE notice SET read = 1 WHERE item = ?1 AND NOT read";
    db.prepare_cached(sql)?.execute([page as i64])?;
    Ok(())
}

impl NoticeStore for Store {
    /// Not archived or in the trash.
    const IS_HERE: &str = "EXISTS (SELECT 1 FROM content
        WHERE content.id = notice.item AND content.status = 'current')";

    fn db(&self) -> &Connection {
        &self.db
    }

    fn begin(&mut self) -> Result<Transaction<'_>, StoreError> {
        Ok(self.change()?)
    }

    /// The names of people come after what they did.
    fn complete(&self, notice: &mut Notice) -> Result<(), StoreError> {
        if let Some(by) = &mut notice.by {
            if let Some(name) = self.person(&by.id)? {
                by.name = name;
            }
            if by.name.is_empty() {
                by.name = "Someone".into();
            }
        }
        Ok(())
    }
}

impl Store {
    /// What someone wants to be told about pages.
    pub fn wishes(&self) -> Result<Wishes, StoreError> {
        wishes(&self.db)
    }

    pub fn set_wishes(&mut self, wishes: &Wishes) -> Result<(), StoreError> {
        self.set_setting(WISHES, &to_json(wishes)?)
    }

    /// The spaces that are here now get notices from this moment on, and those that had them
    /// already keep theirs.
    pub fn start_notices(&mut self, me: &str, now: DateTime<Utc>) -> Result<(), StoreError> {
        let change = self.change()?;
        let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)";
        change.execute(sql, [ME, me])?;
        let sql = "INSERT OR IGNORE INTO notice_since (space, at) SELECT id, ?1 FROM space";
        change.execute(sql, [now.timestamp_millis()])?;
        Ok(change.commit()?)
    }

    /// Everything that this person watches, as Confluence has it now. Spaces go by their key.
    pub fn set_watched(
        &mut self,
        content: &[u64],
        spaces: &[String],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let settled = (now - SEARCH_LAGS).timestamp_millis();
        let change = self.change()?;
        let content = to_json(&content)?;
        // A page that isn't in the answer stays stopped, and so does what is too new for search.
        change.execute("DELETE FROM watched WHERE is_on AND at <= ?1", [settled])?;
        let sql = "INSERT INTO watched SELECT value, 0, 1, 0 FROM json_each(?1) WHERE true
                   ON CONFLICT DO UPDATE SET is_on = 1, at = 0 WHERE at <= ?2";
        change.execute(sql, params![content, settled])?;
        let sql = "INSERT INTO watched SELECT id, 1, 1, 0 FROM space
                   WHERE iif(json_valid(data), data ->> 'key', NULL)
                       IN (SELECT value FROM json_each(?1))
                   ON CONFLICT DO UPDATE SET is_on = 1, at = 0 WHERE at <= ?2";
        change.execute(sql, params![to_json(&spaces)?, settled])?;
        Ok(change.commit()?)
    }

    /// This person started or stopped watching a page or a space here.
    pub fn watches(
        &mut self,
        id: u64,
        is_space: bool,
        on: bool,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let sql = "INSERT OR REPLACE INTO watched VALUES (?1, ?2, ?3, ?4)";
        let at = now.timestamp_millis();
        self.db.execute(sql, params![id as i64, is_space, on, at])?;
        Ok(())
    }

    /// The ids of the content and of the spaces that this person watches.
    pub(crate) fn watched(&self, is_space: bool) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT id FROM watched WHERE is_space = ?1 AND is_on";
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map([is_space], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores these as if sync worked them out, for a made-up site.
    #[doc(hidden)]
    pub fn add_notices(&mut self, all: &[Notice]) -> Result<(), StoreError> {
        let change = self.change()?;
        for notice in all {
            let space = super::content::read_space_of(&change, notice.item)?;
            keep(&change, space.unwrap_or(0), std::slice::from_ref(notice))?;
        }
        Ok(change.commit()?)
    }
}
