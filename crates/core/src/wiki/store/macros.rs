//! What Confluence made of the macros that Jirst can't work out.

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use super::{Store, from_time, layout::Feature, pack, time, unpack};
use crate::store::StoreError;

/// Any result can have the title of any content, so all of them go when some content does.
const FORGET: &str = "DELETE FROM macro_result WHERE true";

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "macro results",
        // `asked` says which question a row waits for. `doc` stays until the answer is there.
        "CREATE TABLE macro_result (page INTEGER NOT NULL, macro TEXT NOT NULL,
            asked INTEGER NOT NULL, asked_at INTEGER NOT NULL, version INTEGER, at INTEGER,
            doc BLOB, PRIMARY KEY (page, macro)) WITHOUT ROWID;",
    )],
    forget: &[FORGET],
    forget_spaces: &[FORGET],
    mine: &[],
};

/// How long a result stays that nobody asked for again.
const KEPT: chrono::TimeDelta = chrono::TimeDelta::days(30);

pub(crate) struct MacroResult {
    /// ADF.
    pub doc: Value,
    pub at: DateTime<Utc>,
    /// When the page changed, for the version that the macro was on.
    pub version: Option<DateTime<Utc>>,
}

impl Store {
    /// This person lost something that the results can name, and that isn't in this copy, such as a
    /// space of Jira. An answer that is still on its way is dropped too.
    pub fn forget_macros(&mut self) -> Result<(), StoreError> {
        self.db.execute(FORGET, [])?;
        Ok(())
    }

    /// `hash` is a hash of the macro with everything in it.
    pub(crate) fn macro_result(
        &self,
        page: u64,
        hash: &str,
    ) -> Result<Option<MacroResult>, StoreError> {
        let sql = "SELECT doc, at, version FROM macro_result
                   WHERE page = ?1 AND macro = ?2 AND doc IS NOT NULL";
        let mut query = self.db.prepare_cached(sql)?;
        let row = query.query_row(params![page as i64, hash], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        });
        let row: Option<(Vec<u8>, i64, Option<i64>)> = row.optional()?;
        let Some((doc, at, version)) = row else {
            return Ok(None);
        };
        // One that can't be read is as good as none: Confluence can give it again.
        let Ok(doc) = unpack(&doc) else {
            return Ok(None);
        };
        Ok(Some(MacroResult {
            doc,
            at: from_time(at)?,
            version: version.map(from_time).transpose()?,
        }))
    }

    /// Notes that Confluence is asked now, and gives a number for the answer.
    pub(crate) fn ask_macro(
        &mut self,
        page: u64,
        hash: &str,
        now: DateTime<Utc>,
    ) -> Result<i64, StoreError> {
        // A number from the table would come back once the table is emptied.
        let asked = getrandom::u64().map_err(|_| StoreError::Damaged)? as i64;
        let change = self.change()?;
        change.execute(
            "DELETE FROM macro_result WHERE asked_at < ?1",
            [time(now - KEPT)],
        )?;
        let sql = "INSERT INTO macro_result (page, macro, asked, asked_at) VALUES (?1, ?2, ?3, ?4)
                   ON CONFLICT (page, macro) DO UPDATE SET asked = ?3, asked_at = ?4";
        change
            .prepare_cached(sql)?
            .execute(params![page as i64, hash, asked, time(now)])?;
        change.commit()?;
        Ok(asked)
    }

    /// Stores the answer. `false` when content left the copy since the question: this person may
    /// have lost something that the answer names, so it can't be shown either.
    pub(crate) fn answer_macro(
        &mut self,
        asked: i64,
        result: &MacroResult,
    ) -> Result<bool, StoreError> {
        let sql = "UPDATE macro_result SET doc = ?2, at = ?3, version = ?4 WHERE asked = ?1";
        let stored = self.db.prepare_cached(sql)?.execute(params![
            asked,
            pack(&result.doc)?,
            time(result.at),
            result.version.map(time),
        ])?;
        Ok(stored > 0)
    }
}
