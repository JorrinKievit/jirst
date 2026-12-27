//! What this person wrote and Confluence doesn't have: the layers of a page, comments that they are
//! still writing, and the queue of edits. No step may ever drop these tables.

use std::hash::{DefaultHasher, Hash, Hasher};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::Value;

use super::{
    Store, from_json, from_time, layout::Feature, new::real_id, pack, time, to_json, unpack,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{Layer, LayerKind, Text},
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[
        (
            "layers",
            "CREATE TABLE layer (content INTEGER NOT NULL, place INTEGER NOT NULL,
                kind TEXT NOT NULL, on_text BLOB, title TEXT NOT NULL, text BLOB NOT NULL,
                changed INTEGER NOT NULL, PRIMARY KEY (content, place));",
        ),
        (
            "half-written comments",
            "CREATE TABLE half_comment (page INTEGER NOT NULL, place TEXT NOT NULL,
                doc TEXT NOT NULL, PRIMARY KEY (page, place)) WITHOUT ROWID;",
        ),
        // `state` has the words of `EditState`, so 'sent' is one that Confluence has.
        (
            "edits",
            "CREATE TABLE edit (id INTEGER PRIMARY KEY AUTOINCREMENT, content INTEGER NOT NULL,
                step TEXT NOT NULL, data TEXT NOT NULL, state TEXT NOT NULL,
                made INTEGER NOT NULL);
            CREATE INDEX edit_content ON edit (content);",
        ),
    ],
    // They stay when their page goes, and then say that it is gone.
    forget: &[],
    forget_spaces: &[],
    mine: &[("layer", "1"), ("half_comment", "1"), ("edit", "1")],
};

/// One thing that is lost when someone signs out now.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Unsent {
    /// The page or space that it is about. 0 for a template.
    pub content: u64,
    /// Empty for a page without a title, `None` when that isn't in the copy any more.
    pub title: Option<String>,
    /// Tells it apart from every other change of that page. For a text it's about the text, so it
    /// stays the same when closing the editor stores that again or makes it the draft.
    pub what: String,
}

/// A page with changes that this person didn't publish.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Unpublished {
    pub content: u64,
    pub title: String,
    pub changed: DateTime<Utc>,
    /// As they last saw it. `None` when the copy can't read it.
    pub text: Option<Text>,
}

impl Store {
    /// What this person wrote on a page, from the bottom up: publishes that wait, in order, the
    /// draft and the open editor.
    pub fn layers(&self, content: u64) -> Result<Vec<Layer>, StoreError> {
        layers(&self.db, content)
    }

    /// Replaces all layers of a page at once, from the bottom up. None takes them away.
    pub fn put_layers(&mut self, content: u64, all: &[Layer]) -> Result<(), StoreError> {
        let change = self.change()?;
        put_layers(&change, content, all)?;
        Ok(change.commit()?)
    }

    /// The pages with changes that this person didn't publish, also new pages, the last changed one
    /// first.
    pub fn drafts(&self) -> Result<Vec<Unpublished>, StoreError> {
        let sql = "SELECT content, title, changed, text FROM layer AS it
                   WHERE place = (SELECT max(place) FROM layer WHERE content = it.content)
                       AND EXISTS (SELECT 1 FROM layer
                           WHERE content = it.content AND kind IN ('draft', 'editor'))
                   ORDER BY changed DESC, content";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(Unpublished {
                content: row.get::<_, i64>(0)? as u64,
                title: row.get(1)?,
                changed: from_time(row.get(2)?)?,
                // One that is damaged may not hide the others.
                text: unpack(&row.get::<_, Vec<u8>>(3)?).ok(),
            });
        }
        Ok(all)
    }

    /// A comment that someone is still writing. `place` tells which one on the page, such as a new
    /// one or the answer to another. The id of a comment stands between spaces in it.
    pub fn half_comment(&self, page: u64, place: &str) -> Result<Option<Value>, StoreError> {
        let page = real_id(&self.db, page)?;
        let place = real_place(&self.db, place)?;
        let sql = "SELECT doc FROM half_comment WHERE page = ?1 AND place = ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let doc = query.query_row(params![page as i64, place], |row| row.get::<_, String>(0));
        doc.optional()?.map(|doc| from_json(&doc)).transpose()
    }

    /// Every comment that someone is still writing on a page, with its place.
    pub fn half_comments(&self, page: u64) -> Result<Vec<(String, Value)>, StoreError> {
        let page = real_id(&self.db, page)?;
        let sql = "SELECT place, doc FROM half_comment WHERE page = ?1 ORDER BY place";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([page as i64], |row| Ok((row.get(0)?, row.get(1)?)))?;
        all.map(|it| {
            let (place, doc): (String, String) = it?;
            Ok((place, from_json(&doc)?))
        })
        .collect()
    }

    /// `None` when it was sent or thrown away.
    pub fn set_half_comment(
        &mut self,
        page: u64,
        place: &str,
        doc: Option<&Value>,
    ) -> Result<(), StoreError> {
        let page = real_id(&self.db, page)?;
        let place = real_place(&self.db, place)?;
        match doc {
            Some(doc) => {
                let sql =
                    "INSERT OR REPLACE INTO half_comment (page, place, doc) VALUES (?1, ?2, ?3)";
                self.db
                    .execute(sql, params![page as i64, place, to_json(doc)?])?
            }
            None => {
                forget_half(&self.db, page, &place)?;
                0
            }
        };
        Ok(())
    }

    /// The next comment or change that is made is the one that someone was writing there. Then it
    /// isn't half-written any more, together with that.
    pub fn sending(&mut self, place: &str) {
        self.sends = Some(place.into());
    }

    /// Everything that signing out loses: each layer, half-written comment and pending edit. A
    /// publish that waits is a layer and an edit, and counts once, also for a new page. Templates
    /// that aren't in Confluence come last.
    pub fn unsent(&self) -> Result<Vec<Unsent>, StoreError> {
        let sql = "WITH unsent (content, kind, place, words) AS (
                SELECT content, 'text', '', title || hex(text) FROM layer
                UNION ALL SELECT page, 'comment', place, doc FROM half_comment
                UNION ALL SELECT content, 'edit', id, '' FROM edit
                    WHERE state <> 'sent' AND NOT (step IN ('create', 'publish') AND EXISTS (SELECT 1 FROM layer
                        WHERE layer.content = edit.content AND kind = 'publish')))
            SELECT content, ifnull(
                (SELECT title FROM layer WHERE layer.content = unsent.content
                    ORDER BY place DESC LIMIT 1),
                ifnull((SELECT title FROM content WHERE id = unsent.content),
                ifnull((SELECT iif(json_valid(data), data ->> 'name', NULL) FROM space
                    WHERE id = unsent.content),
                (SELECT iif(json_valid(data), data ->> 'name', NULL) FROM edit
                    WHERE edit.content = unsent.content AND step = 'make space')))),
                kind || ' ' || place, words
            FROM unsent ORDER BY content";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([], |row| {
            let mut words = DefaultHasher::new();
            row.get::<_, String>(3)?.hash(&mut words);
            Ok(Unsent {
                content: row.get::<_, i64>(0)? as u64,
                title: row.get(1)?,
                what: format!("{} {:x}", row.get::<_, String>(2)?, words.finish()),
            })
        })?;
        let mut all: Vec<_> = all.collect::<rusqlite::Result<_>>()?;
        all.extend(self.unsent_templates()?);
        Ok(all)
    }
}

/// With the real id of a comment that was only here when the screen opened.
fn real_place(db: &Connection, place: &str) -> Result<String, StoreError> {
    let words = place.split(' ').map(|it| match it.parse() {
        Ok(id) if is_new(id) => Ok(real_id(db, id)?.to_string()),
        _ => Ok(it.to_string()),
    });
    Ok(words.collect::<Result<Vec<_>, StoreError>>()?.join(" "))
}

pub(crate) fn layers(db: &Connection, content: u64) -> Result<Vec<Layer>, StoreError> {
    let content = real_id(db, content)?;
    let sql = "SELECT * FROM layer WHERE content = ?1 ORDER BY place";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([content as i64])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read_layer(row)?);
    }
    Ok(all)
}

pub(crate) fn put_layers(
    change: &Transaction,
    content: u64,
    all: &[Layer],
) -> Result<(), StoreError> {
    let content = real_id(change, content)?;
    change
        .prepare_cached("DELETE FROM layer WHERE content = ?1")?
        .execute([content as i64])?;
    let sql = "INSERT INTO layer (content, place, kind, on_text, title, text, changed)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
    for (place, layer) in all.iter().enumerate() {
        change.prepare_cached(sql)?.execute(params![
            content as i64,
            place as i64,
            layer.kind.name(),
            layer.on.as_ref().map(pack).transpose()?,
            layer.text.title,
            pack(&layer.text)?,
            time(layer.changed),
        ])?;
    }
    Ok(())
}

fn read_layer(row: &Row) -> Result<Layer, StoreError> {
    let kind: String = row.get("kind")?;
    let kind = LayerKind::ALL.into_iter().find(|it| it.name() == kind);
    let on: Option<Vec<u8>> = row.get("on_text")?;
    let changed: DateTime<Utc> = from_time(row.get("changed")?)?;
    Ok(Layer {
        content: row.get::<_, i64>("content")? as u64,
        kind: kind.ok_or(StoreError::Damaged)?,
        on: on.map(|it| unpack(&it)).transpose()?,
        text: unpack(&row.get::<_, Vec<u8>>("text")?)?,
        changed,
    })
}

/// What someone was writing there was sent or thrown away.
pub(crate) fn forget_half(db: &Connection, page: u64, place: &str) -> Result<(), StoreError> {
    let place = real_place(db, place)?;
    let sql = "DELETE FROM half_comment WHERE page = ?1 AND place = ?2";
    db.execute(sql, params![page as i64, place])?;
    Ok(())
}
