//! The rows of the queue of edits, and what a page has to say about an edit that went out.

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    Store, from_json, from_time, layout::Feature, new::real_id, pack, time, to_json, unpack,
};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::edits::{
        CHANGE_FILE, CREATE, MAKE, MAKE_SPACE, Remark, Why, WikiEdit, WikiState,
        comments::{Turn, turn},
    },
    wiki::live::make_way,
};

/// `edit` itself is in `drafts.rs`.
pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "sending edits",
        "ALTER TABLE edit ADD COLUMN about TEXT NOT NULL DEFAULT '';
        ALTER TABLE edit ADD COLUMN why TEXT;
        ALTER TABLE edit ADD COLUMN progress BLOB;
        ALTER TABLE edit ADD COLUMN may_have_arrived INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE edit ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE edit ADD COLUMN last_try INTEGER;
        ALTER TABLE edit ADD COLUMN next_try INTEGER;
        CREATE TABLE remark (content INTEGER NOT NULL, what TEXT NOT NULL,
            PRIMARY KEY (content, what)) WITHOUT ROWID;",
    )],
    forget: &["DELETE FROM remark WHERE content IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

/// The steps that go beside the others of their page.
macro_rules! beside {
    () => {
        "('comment', 'edit comment', 'resolve', 'like comment', 'delete comment', 'comment file',
        'page file', 'change file', 'delete file', 'file label')"
    };
}
const BESIDE: [&str; 10] = [
    "comment",
    "edit comment",
    "resolve",
    "like comment",
    "delete comment",
    "comment file",
    "page file",
    "change file",
    "delete file",
    "file label",
];

/// How long an edit waits after Confluence gave an error on it, each time longer.
const RETRY_AFTER: [i64; 5] = [5, 10, 20, 60, 5 * 60];
/// Longer than an edit ever waits. A later moment means that the clock of this computer went back.
const LONGEST_WAIT: TimeDelta = TimeDelta::minutes(10);

impl Store {
    /// Everything that Confluence doesn't have yet, in the order in which it was made.
    pub fn edits(&self) -> Result<Vec<WikiEdit>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT * FROM edit ORDER BY id")?;
        let mut rows = query.query([])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        Ok(all)
    }

    pub fn edit(&self, id: i64) -> Result<Option<WikiEdit>, StoreError> {
        edit(&self.db, id)
    }

    /// The edit that can go now, and otherwise when the next one can. Only the first edit of a
    /// content can go, so one that someone has to look at holds up the later ones: a text must
    /// never go before the restriction that it waited for. A new page goes before all else about it,
    /// and after the page above it is published. Until it is there, nothing else about it can go.
    /// One that is halfway goes first: what it already did can be in the wrong place. Deleting a
    /// space only waits for what is on its way.
    /// Labels aren't content, so what is about those has 0, and each label its own order. Comments
    /// go beside all that, see [`turn`](crate::wiki::edits::comments::turn).
    ///
    /// A cell or entry of a database that someone has to look at doesn't hold up the others. But a
    /// new entry waits while nobody knows whether the one before it arrived: two with the same words
    /// can't be told apart. A link to a work item that has no place doesn't hold up the page either.
    pub(crate) fn next_edit(
        &self,
        now: DateTime<Utc>,
        tried: &[i64],
    ) -> Result<(Option<WikiEdit>, Option<DateTime<Utc>>), StoreError> {
        let sql = concat!(
            "SELECT * FROM edit AS it WHERE state IN ('waiting', 'sending')
                   AND (step IN ",
            beside!(),
            " OR NOT EXISTS (SELECT 1 FROM edit
                       WHERE content = it.content AND step NOT IN ",
            beside!(),
            "
                       AND iif(it.step IN ('create', 'make'), 0,
                           step IN ('create', 'make') OR id < it.id)
                       AND (it.content <> 0 OR about = it.about)
                       AND (it.step <> 'delete space' OR state IN ('waiting', 'sending'))
                       AND NOT (step IN ('add entries', 'change entries')
                           AND it.step IN ('add entries', 'change entries')
                           AND (state IN ('refused', 'conflict') OR state = 'unsure'
                               AND NOT (step = 'add entries' AND it.step = 'add entries')))
                       AND (step <> 'link items' OR state IN ('waiting', 'sending'))))
                   AND NOT (step IN ('create', 'make') AND EXISTS (SELECT 1 FROM content AS new
                       JOIN content AS above ON above.id = new.parent AND above.status = 'draft'
                       JOIN edit AS first ON first.content = above.id AND first.step IN ('publish', 'make')
                       WHERE new.id = it.content))
                   ORDER BY state <> 'sending', id"
        );
        let batched = self.batched()?;
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let mut soonest: Option<DateTime<Utc>> = None;
        while let Some(row) = rows.next()? {
            let edit = read(row)?;
            // Confluence has to have the page first.
            if edit.is_unreadable()
                || is_new(edit.content) && ![CREATE, MAKE, MAKE_SPACE].contains(&&*edit.step)
                || crate::wiki::edits::step(&edit.step).is_none()
            {
                continue;
            }
            let mut later = edit.next_try;
            if batched.contains(&edit.made) {
                later = later.max(self.batch_from);
            }
            if is_beside(&edit.step) {
                match turn(&self.db, &edit) {
                    Ok(Turn::Now) => {}
                    Ok(Turn::Waits) => continue,
                    // What is damaged is about this page, and the others go on.
                    Ok(Turn::LookAgain) | Err(StoreError::Damaged) => {
                        later = Some(now + TimeDelta::minutes(1))
                    }
                    Err(error) => return Err(error),
                }
            }
            match later.filter(|at| *at > now && *at < now + LONGEST_WAIT) {
                Some(at) => soonest = Some(soonest.map_or(at, |it| it.min(at))),
                None if tried.contains(&edit.id) => {}
                None => return Ok((Some(edit), None)),
            }
        }
        Ok((None, soonest))
    }

    /// The request that changes something goes out now, so from here on it may have arrived.
    /// `false` when the person took the edit back.
    pub(crate) fn trying_edit(&mut self, id: i64, now: DateTime<Utc>) -> Result<bool, StoreError> {
        trying(&self.db, id, now)
    }

    /// That request can't have arrived after all.
    pub(crate) fn never_arrived(&mut self, id: i64) -> Result<(), StoreError> {
        never_arrived(&self.db, id)
    }

    /// Lets it wait until then.
    pub(crate) fn wait_until(&mut self, id: i64, at: DateTime<Utc>) -> Result<(), StoreError> {
        let sql = "UPDATE edit SET next_try = ?2,
                       state = iif(may_have_arrived, 'sending', 'waiting') WHERE id = ?1";
        self.db.execute(sql, params![id, time(at)])?;
        Ok(())
    }

    /// Confluence gave an error on this one, so it waits longer each time.
    pub(crate) fn failed_edit(&mut self, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
        let Some(edit) = self.edit(id)? else {
            return Ok(());
        };
        let wait = RETRY_AFTER[(edit.tries as usize).min(RETRY_AFTER.len() - 1)];
        self.wait_until(id, now + TimeDelta::seconds(wait))?;
        let sql = "UPDATE edit SET tries = tries + 1 WHERE id = ?1";
        self.db.execute(sql, [id])?;
        Ok(())
    }

    /// It isn't on its way any more, and someone has to look at it unless the state is waiting.
    pub(crate) fn stop_edit(&mut self, id: i64, state: &WikiState) -> Result<(), StoreError> {
        set_state(&self.db, id, state)
    }

    pub(crate) fn remove_edit(&mut self, id: i64) -> Result<(), StoreError> {
        remove(&self.db, id)
    }

    pub(crate) fn set_edit_data(&mut self, id: i64, data: &Value) -> Result<(), StoreError> {
        set_data(&self.db, id, data)
    }

    /// Its page is back from the trash. Leaves alone what else this person just asked of it.
    pub(crate) fn is_restored(&mut self, id: i64) -> Result<(), StoreError> {
        let sql = "UPDATE edit SET data = json_set(data, '$.restore', json('false')) WHERE id = ?1";
        self.db.execute(sql, [id])?;
        Ok(())
    }

    /// What the page has to say about what was published last.
    pub fn remarks(&self, content: u64) -> Result<Vec<Remark>, StoreError> {
        let content = real_id(&self.db, content)?;
        let sql = "SELECT what FROM remark WHERE content = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([content as i64], |row| row.get::<_, String>(0))?;
        let all: Vec<String> = all.collect::<rusqlite::Result<_>>()?;
        let known = Remark::ALL.into_iter();
        Ok(known.filter(|it| all.contains(&it.name().into())).collect())
    }

    /// Someone read them. That says nothing about what they took back.
    pub fn clear_remarks(&mut self, content: u64) -> Result<(), StoreError> {
        let content = real_id(&self.db, content)?;
        self.db
            .prepare_cached("DELETE FROM remark WHERE content = ?1 AND what <> ?2")?
            .execute(params![content as i64, Remark::TakenBack.name()])?;
        Ok(())
    }

    pub(in crate::wiki) fn was_taken_back(&self, content: u64) -> Result<bool, StoreError> {
        Ok(self.remarks(content)?.contains(&Remark::TakenBack))
    }

    pub(in crate::wiki) fn forget_taken_back(&mut self, content: u64) -> Result<(), StoreError> {
        let content = real_id(&self.db, content)?;
        self.db
            .prepare_cached("DELETE FROM remark WHERE content = ?1 AND what = ?2")?
            .execute(params![content as i64, Remark::TakenBack.name()])?;
        Ok(())
    }
}

/// This person publishes again, so all of it goes.
pub(crate) fn clear_remarks(db: &Connection, content: u64) -> Result<(), StoreError> {
    let content = real_id(db, content)?;
    db.prepare_cached("DELETE FROM remark WHERE content = ?1")?
        .execute([content as i64])?;
    Ok(())
}

pub(crate) fn put_remark(db: &Connection, content: u64, what: Remark) -> Result<(), StoreError> {
    db.prepare_cached("INSERT OR IGNORE INTO remark VALUES (?1, ?2)")?
        .execute(params![content as i64, what.name()])?;
    Ok(())
}

pub(crate) fn trying(db: &Connection, id: i64, now: DateTime<Utc>) -> Result<bool, StoreError> {
    let sql = "UPDATE edit SET state = 'sending', may_have_arrived = 1, last_try = ?2
               WHERE id = ?1";
    Ok(db.prepare_cached(sql)?.execute(params![id, time(now)])? == 1)
}

pub(crate) fn never_arrived(db: &Connection, id: i64) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET state = 'waiting', may_have_arrived = 0 WHERE id = ?1";
    db.prepare_cached(sql)?.execute([id])?;
    Ok(())
}

pub(crate) fn set_state(db: &Connection, id: i64, state: &WikiState) -> Result<(), StoreError> {
    let why = match state {
        WikiState::Refused(why) => Some(to_json(why)?),
        _ => None,
    };
    let sql = "UPDATE edit SET state = ?2, why = ?3, may_have_arrived = 0, tries = 0,
                   next_try = NULL WHERE id = ?1";
    db.prepare_cached(sql)?
        .execute(params![id, state.name(), why])?;
    Ok(())
}

/// New pages below this one were refused because nobody published it.
pub(crate) fn wake_below(change: &Transaction, content: u64) -> Result<(), StoreError> {
    let sql = "SELECT id FROM content WHERE parent = ?1 AND status = 'draft'";
    let mut query = change.prepare_cached(sql)?;
    let below = query.query_map([content as i64], |row| row.get::<_, i64>(0))?;
    for id in below.collect::<rusqlite::Result<Vec<_>>>()? {
        for edit in edits_of(change, id as u64)? {
            if edit.step == CREATE && edit.state == WikiState::Refused(Why::AboveIsNew) {
                set_state(change, edit.id, &WikiState::Waiting)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn insert(
    change: &Transaction,
    content: u64,
    (step, about): (&str, &str),
    data: &Value,
    now: DateTime<Utc>,
) -> Result<i64, StoreError> {
    let content = real_id(change, content)?;
    let sql = "INSERT INTO edit (content, step, about, data, state, made)
               VALUES (?1, ?2, ?3, ?4, 'waiting', ?5)";
    let row = params![content as i64, step, about, to_json(data)?, time(now)];
    change.prepare_cached(sql)?.execute(row)?;
    let id = change.last_insert_rowid();
    make_way(change, content, step)?;
    Ok(id)
}

/// Someone changed it again, so it counts as made now.
pub(crate) fn set_made(db: &Connection, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
    db.prepare_cached("UPDATE edit SET made = ?2 WHERE id = ?1")?
        .execute(params![id, time(now)])?;
    Ok(())
}

pub(crate) fn set_data(db: &Connection, id: i64, data: &Value) -> Result<(), StoreError> {
    db.prepare_cached("UPDATE edit SET data = ?2 WHERE id = ?1")?
        .execute(params![id, to_json(data)?])?;
    Ok(())
}

/// Makes another kind of edit of it that didn't go out yet, in the same place in the queue.
pub(crate) fn becomes(
    change: &Transaction,
    id: i64,
    step: &str,
    data: &Value,
) -> Result<(), StoreError> {
    let sql =
        "UPDATE edit SET step = ?2, data = ?3, progress = NULL, last_try = NULL WHERE id = ?1";
    change
        .prepare_cached(sql)?
        .execute(params![id, step, to_json(data)?])?;
    set_state(change, id, &WikiState::Waiting)
}

pub(crate) fn remove(db: &Connection, id: i64) -> Result<(), StoreError> {
    db.prepare_cached("DELETE FROM edit WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}

pub(crate) fn edit(db: &Connection, id: i64) -> Result<Option<WikiEdit>, StoreError> {
    let mut query = db.prepare_cached("SELECT * FROM edit WHERE id = ?1")?;
    let mut rows = query.query([id])?;
    rows.next()?.map(read).transpose()
}

/// Those of these kinds, in the order in which they were made.
pub(crate) fn edits_of_steps(db: &Connection, steps: &[&str]) -> Result<Vec<WikiEdit>, StoreError> {
    let sql = "SELECT * FROM edit WHERE step IN (SELECT value FROM json_each(?1)) ORDER BY id";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([to_json(&steps)?])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

pub(crate) fn is_beside(step: &str) -> bool {
    BESIDE.contains(&step)
}

/// The changes of the comments of a page, and the files for them, in the order in which they were
/// made.
pub(crate) fn beside(db: &Connection, content: u64) -> Result<Vec<WikiEdit>, StoreError> {
    let content = real_id(db, content)?;
    let sql = concat!(
        "SELECT * FROM edit WHERE content = ?1 AND step IN ",
        beside!(),
        " ORDER BY id"
    );
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([content as i64])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

/// Both, and the files that move here from another page, in the order in which they were made.
pub(crate) fn all_of(db: &Connection, content: u64) -> Result<Vec<WikiEdit>, StoreError> {
    let content = real_id(db, content)?;
    let mut all = edits_of(db, content)?;
    all.extend(beside(db, content)?);
    let mut moves = edits_of_steps(db, &[CHANGE_FILE])?;
    moves.retain(|it| it.content != content && it.data["page"] == content);
    all.extend(moves);
    all.sort_by_key(|it| (![CREATE, MAKE].contains(&&*it.step), it.id));
    Ok(all)
}

/// The comment that an edit is about, by its real id when it has one. 0 for a file.
pub(crate) fn about_comment(db: &Connection, edit: &WikiEdit) -> Result<u64, StoreError> {
    real_id(db, edit.about.parse().unwrap_or(0))
}

/// Whether Confluence made this for an edit that was here.
pub(crate) fn is_made(db: &Connection, id: u64) -> Result<bool, StoreError> {
    let mut query = db.prepare_cached("SELECT 1 FROM made WHERE id = ?1")?;
    Ok(query.exists([id as i64])?)
}

/// The real id of a comment, for its temporary one. A half-written answer has that in its place.
pub(crate) fn comment_is_made(change: &Transaction, was: &str, id: u64) -> Result<(), StoreError> {
    let was_id: i64 = was.parse().map_err(|_| StoreError::Damaged)?;
    let sql = "INSERT OR REPLACE INTO made (was, id) VALUES (?1, ?2)";
    change.execute(sql, params![was_id, id as i64])?;
    let sql = "UPDATE OR REPLACE half_comment SET place = replace(place, ?1, ?2)
               WHERE instr(place, ?1) > 0";
    change.execute(sql, [was, &id.to_string()])?;
    Ok(())
}

pub(crate) fn set_step(db: &Connection, id: i64, step: &str) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET step = ?2 WHERE id = ?1";
    db.prepare_cached(sql)?.execute(params![id, step])?;
    Ok(())
}

/// In the order in which they go: a page has to be there before anything else about it. Without
/// those that go [`beside`] them.
pub(crate) fn edits_of(db: &Connection, content: u64) -> Result<Vec<WikiEdit>, StoreError> {
    let content = real_id(db, content)?;
    let sql = concat!(
        "SELECT * FROM edit WHERE content = ?1 AND step NOT IN ",
        beside!(),
        "
               ORDER BY step NOT IN ('create', 'make'), id"
    );
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([content as i64])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

/// What waits around any content, in the order in which it goes. There are few of these.
pub(crate) fn around(db: &Connection) -> Result<Vec<WikiEdit>, StoreError> {
    let sql = "SELECT * FROM edit WHERE step NOT IN ('publish', 'rename')
                   AND state IN ('waiting', 'sending') ORDER BY id";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

/// What a step remembers between its requests. `None` also when it can't be read, see
/// [`WikiEdit::is_unreadable`].
pub(crate) fn progress<T: DeserializeOwned>(
    db: &Connection,
    id: i64,
) -> Result<Option<T>, StoreError> {
    let mut query = db.prepare_cached("SELECT progress FROM edit WHERE id = ?1")?;
    let progress = query.query_row([id], |row| row.get::<_, Option<Vec<u8>>>(0));
    let progress = progress.optional()?.flatten();
    Ok(progress.and_then(|it| unpack(&it).ok()))
}

pub(crate) fn set_progress(
    db: &Connection,
    id: i64,
    progress: &impl Serialize,
) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET progress = ?2 WHERE id = ?1";
    db.prepare_cached(sql)?
        .execute(params![id, pack(progress)?])?;
    Ok(())
}

fn read(row: &Row) -> Result<WikiEdit, StoreError> {
    let at = |name| {
        let at: Option<i64> = row.get(name)?;
        at.map(from_time).transpose()
    };
    let what = || -> Result<_, StoreError> {
        let state: String = row.get("state")?;
        let why: Option<String> = row.get("why")?;
        let why = why.map(|it| from_json(&it)).transpose()?;
        let progress: Option<Vec<u8>> = row.get("progress")?;
        progress.map(|it| unpack::<Value>(&it)).transpose()?;
        let data = from_json(&row.get::<_, String>("data")?)?;
        let state = WikiState::read(&state, why).ok_or(StoreError::Damaged)?;
        Ok((data, state, row.get("may_have_arrived")?))
    };
    // It is never sent again, holds up only its own content, and can be taken away.
    let unreadable = |_| (Value::Null, WikiState::Refused(Why::Unreadable), false);
    let (data, state, may_have_arrived) = what().unwrap_or_else(unreadable);
    Ok(WikiEdit {
        id: row.get("id")?,
        content: row.get::<_, i64>("content")? as u64,
        step: row.get("step")?,
        about: row.get("about")?,
        data,
        state,
        made: from_time(row.get("made")?)?,
        next_try: at("next_try")?,
        last_try: at("last_try")?,
        may_have_arrived,
        tries: row.get("tries")?,
    })
}
