//! Live docs have no "Publish": what someone types goes to Confluence by itself. Each time the
//! editor is stored, its text is a publish that waits for a pause. So it is in the queue from the
//! first second, and closing Jirst, a crash or a day offline need nothing of their own.

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, Transaction, params};

use super::{
    Store, Text,
    editing::{Stored, Writing},
    edits::{NotNow, PUBLISH, RESTRICT, WikiEdit, WikiState},
    publish::{mark_conflict, publish},
    store::{edits as rows, real_id, time},
};
use crate::store::StoreError;

/// It goes when nobody typed for this long.
pub const PAUSE: TimeDelta = TimeDelta::seconds(30);
/// And this long after the first letter, also while someone types on.
pub const LONGEST: TimeDelta = TimeDelta::minutes(5);

/// When a text goes to Confluence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goes {
    /// After [`PAUSE`] or [`LONGEST`].
    Soon,
    Now,
}

impl WikiEdit {
    /// The text of a live doc, and not what someone published.
    pub fn is_live(&self) -> bool {
        self.step == PUBLISH && self.data["since"].is_i64()
    }

    /// It only waits until someone stops typing.
    pub fn is_held(&self, now: DateTime<Utc>) -> bool {
        self.is_live()
            && self.state == WikiState::Waiting
            && self.tries == 0
            && !self.may_have_arrived
            && self.next_try.is_some_and(|at| at > now)
    }
}

impl Store {
    /// Puts what someone wrote in a live doc in the queue, or moves the moment on which it goes. One
    /// that Confluence refused waits for "Try again", with the newest text. Says whether something
    /// waits now: not when nobody changed anything.
    pub fn save_live(
        &mut self,
        content: u64,
        goes: Goes,
        now: DateTime<Utc>,
    ) -> Result<Result<bool, NotNow>, StoreError> {
        let change = self.change()?;
        let content = real_id(&change, content)?;
        let top = super::store::layers(&change, content)?.pop();
        if top.is_some_and(|it| it.text.title.trim().is_empty()) {
            return Ok(Err(NotNow::NoTitle));
        }
        let before = rows::edits_of(&change, content)?.pop();
        let before = before.filter(|it| it.step == PUBLISH && it.is_here());
        let id = match publish(&change, content, "", now)? {
            Ok(id) => id,
            Err(NotNow::Nothing) => {
                if goes == Goes::Now {
                    let_go(&change, content)?;
                }
                let all = rows::edits_of(&change, content)?;
                change.commit()?;
                return Ok(Ok(all.iter().any(|it| it.step == PUBLISH)));
            }
            Err(why) => return Ok(Err(why)),
        };
        let since = before.as_ref().map(|it| {
            let since = it.data["since"].as_i64();
            since.and_then(DateTime::from_timestamp_millis)
        });
        let since = since.flatten().unwrap_or(now);
        let sql = "UPDATE edit SET data = json_set(data, '$.since', ?2) WHERE id = ?1";
        change.execute(sql, params![id, since.timestamp_millis()])?;
        if goes == Goes::Soon {
            // A clock that went back may not keep it here.
            let last = (since + LONGEST).min(now + LONGEST);
            hold(&change, id, (now + PAUSE).min(last))?;
        }
        if let Some(before) = before {
            match &before.state {
                WikiState::Refused(_) => rows::set_state(&change, id, &before.state)?,
                // Confluence gave an error on it, and typing is no reason to ask again sooner.
                _ if before.tries > 0 => {
                    let sql = "UPDATE edit SET tries = ?2, next_try = ?3 WHERE id = ?1";
                    let at = before.next_try.map(time);
                    change.execute(sql, params![id, before.tries, at])?;
                }
                _ => {}
            }
        }
        mark_conflict(&change, content)?;
        change.commit()?;
        Ok(Ok(true))
    }

    /// Someone leaves a live doc, so what waits for a pause goes now.
    pub fn live_goes(&mut self, content: u64) -> Result<(), StoreError> {
        let content = real_id(&self.db, content)?;
        let_go(&self.db, content)
    }
}

impl Writing {
    /// Stores the text of the editor, and puts it in the queue. A conflict stays here until someone
    /// solved it, and so does a draft that this editor didn't leave itself, see
    /// [`Stored::is_back`]. Without `goes` it is only stored.
    pub fn save_live(
        &mut self,
        store: &mut Store,
        text: &Text,
        goes: Option<Goes>,
        now: DateTime<Utc>,
    ) -> Result<(Stored, Result<bool, NotNow>), StoreError> {
        let id = self.content();
        if std::mem::take(&mut self.sends) {
            store.forget_taken_back(id)?;
            self.is_own = true;
        }
        let is_back =
            store.draft_of(id)?.is_some() && (!self.is_own || store.was_taken_back(id)?);
        let mut stored = self.store(store, text, now)?;
        let saved = match goes.filter(|_| !is_back) {
            Some(goes) => {
                let saved = store.save_live(id, goes, now)?;
                stored.has_draft &= saved.is_err();
                saved
            }
            None => Ok(false),
        };
        stored.is_back = is_back && stored.has_draft;
        if is_back && !stored.has_draft {
            store.forget_taken_back(id)?;
        }
        self.is_own = stored.has_draft && !is_back;
        Ok((stored, saved))
    }

    /// "Send": this person wants what is only here to go after all, with the next
    /// [`Writing::save_live`].
    pub fn sends(&mut self) {
        self.sends = true;
    }
}

fn hold(change: &Connection, id: i64, until: DateTime<Utc>) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET next_try = ?2 WHERE id = ?1";
    change.execute(sql, params![id, time(until)])?;
    Ok(())
}

/// Those that wait for a pause and nothing else.
const HELD: &str = "content = ?1 AND step = 'publish' AND state = 'waiting' AND tries = 0
    AND may_have_arrived = 0 AND next_try IS NOT NULL
    AND iif(json_valid(data), data ->> 'since', NULL) IS NOT NULL";

fn let_go(db: &Connection, content: u64) -> Result<(), StoreError> {
    let sql = format!("UPDATE edit SET next_try = NULL WHERE {HELD}");
    db.prepare_cached(&sql)?.execute([content as i64])?;
    Ok(())
}

/// The texts from the first one of a live doc on, with the files of their pictures, as far as they
/// didn't leave yet. A later text can be of a page, and changing places with it would give each the
/// words of the other.
const HERE: &str = "content = ?1 AND state <> 'sending' AND may_have_arrived = 0 AND (
    (step = 'publish' AND id >= ?3)
    OR (step = 'file' AND iif(json_valid(data), data ->> 'picture', NULL) = 1 AND id > ?4))";

/// Another change of the same content comes in the queue. It may not wait until someone stops
/// typing, so the text goes at once. But never before a restriction: what someone typed just before
/// they chose who can see it, was meant for those.
pub(in crate::wiki) fn make_way(
    change: &Transaction,
    content: u64,
    step: &str,
) -> Result<(), StoreError> {
    if step == PUBLISH {
        return Ok(());
    }
    if step != RESTRICT {
        return let_go(change, content);
    }
    let last = change.last_insert_rowid();
    let mut all = rows::edits_of(change, content)?;
    all.retain(|it| it.step == PUBLISH);
    let Some(at) = all.iter().position(|it| it.is_live() && it.is_here()) else {
        return Ok(());
    };
    let before = at.checked_sub(1).map_or(0, |at| all[at].id);
    let sql = format!(
        "INSERT INTO edit
             (content, step, about, data, state, made, why, progress, tries, last_try, next_try)
         SELECT content, step, about, data, state, made, why, progress, tries, last_try, next_try
         FROM edit WHERE {HERE} AND id <= ?2 ORDER BY id"
    );
    let row = params![content as i64, last, all[at].id, before];
    change.prepare_cached(&sql)?.execute(row)?;
    let sql = format!("DELETE FROM edit WHERE {HERE} AND id <= ?2");
    change.prepare_cached(&sql)?.execute(row)?;
    Ok(())
}

#[cfg(test)]
mod tests;
