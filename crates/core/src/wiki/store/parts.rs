//! Which texts in the copy have the source of a synced block, and which have a decision.

use std::collections::HashSet;

use rusqlite::{Transaction, params};
use serde_json::Value;

use super::{Store, layout::Feature};
use crate::{
    adf::{self, synced},
    store::StoreError,
    wiki::Content,
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "parts",
        // `synced` is the id of a source, and empty for a text with a decision.
        //
        // The texts that are here already come again, because only then they are looked through.
        "CREATE TABLE part (synced TEXT NOT NULL, content INTEGER NOT NULL,
            PRIMARY KEY (synced, content)) WITHOUT ROWID;
         CREATE INDEX part_content ON part (content);
         INSERT OR IGNORE INTO text_again SELECT content FROM text;",
    )],
    forget: &["DELETE FROM part WHERE content IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

/// Looks through a text again.
pub(super) fn save(change: &Transaction, id: u64, doc: &Value) -> Result<(), StoreError> {
    change
        .prepare_cached("DELETE FROM part WHERE content = ?1")?
        .execute([id as i64])?;
    let mut parts = synced::sources(&doc["content"]);
    if !adf::decisions(doc).is_empty() {
        parts.insert(String::new());
    }
    let mut add = change.prepare_cached("INSERT INTO part (synced, content) VALUES (?1, ?2)")?;
    for it in parts {
        add.execute(params![it, id as i64])?;
    }
    Ok(())
}

/// The page that the id of a copy names, as in `confluence-page/{page}/{source}`.
pub fn page_in(id: &str) -> Option<u64> {
    let (page, _) = id.strip_prefix("confluence-page/")?.split_once('/')?;
    page.parse().ok()
}

impl Store {
    /// What has a decision in its text.
    pub(crate) fn with_decisions(&self) -> Result<HashSet<u64>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT content FROM part WHERE synced = ''")?;
        let ids = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// The page with the source of a synced block, and what is in that block. The id can also be
    /// what comes after the last `/`. A copied page has the same source, so when the id names a page
    /// only that one counts, and otherwise the oldest.
    pub fn synced_source(&self, id: &str) -> Result<Option<(Content, Vec<Value>)>, StoreError> {
        let last = id.rsplit('/').next().unwrap_or_default();
        let named = page_in(id);
        for id in [id, last].into_iter().filter(|it| !it.is_empty()) {
            let sql = "SELECT content FROM part JOIN content ON content.id = part.content
                       WHERE synced = ?1 AND status IN ('current', 'archived')
                       ORDER BY status DESC, content";
            let mut query = self.db.prepare_cached(sql)?;
            let pages = query.query_map([id], |row| Ok(row.get::<_, i64>(0)? as u64))?;
            let pages = pages.collect::<rusqlite::Result<Vec<_>>>()?.into_iter();
            for page in pages.filter(|it| named.is_none_or(|named| named == *it)) {
                let (Some(content), Some(text)) = (self.content(page)?, self.text(page)?) else {
                    continue;
                };
                if let Some(source) = synced::find(&text.doc, id) {
                    return Ok(Some((content, adf::content(source).to_vec())));
                }
            }
        }
        Ok(None)
    }
}
