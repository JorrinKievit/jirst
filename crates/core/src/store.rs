//! The local copy: an encrypted SQLite file per site and account.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    fmt::Write,
    path::Path,
    sync::{
        Once,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc, Weekday};
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior,
    params,
};
use serde_json::Value;

use crate::{
    adf::synced,
    avatars,
    board::{Answer, Answers, BoardSettings, BoardView, Cover, Sprint},
    duration::WorkTime,
    edits::{Edit, NOT_IN_JIRA, board_with_edits, is_deleted, is_hidden, is_new, with_edits},
    facts::{self, Fact, Facts},
    log::{CLOSED_SPRINTS, mark_old, side_by_side},
    model::{RefKind, Reference, WorkItem},
    notices,
    query::{AnsweredBy, JqlWords, Results},
    search::save_words,
};

/// The layout this version reads and writes, kept in `PRAGMA user_version`.
const LAYOUT: i64 = 26;

const LAYOUT_1: &str = "
    CREATE TABLE work_item (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE,
        space_key TEXT NOT NULL, updated INTEGER NOT NULL, fields TEXT NOT NULL);
    CREATE TABLE reference (kind TEXT NOT NULL, id TEXT NOT NULL,
        name TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (kind, id));
    CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL);";

/// Facts per work item, and the order in which Jira lists references.
const LAYOUT_2: &str = "
    CREATE TABLE facts (id INTEGER PRIMARY KEY, data TEXT NOT NULL);
    ALTER TABLE reference ADD COLUMN position INTEGER NOT NULL DEFAULT 0;";

/// What Jira told about the boards. A refused query has a message, and no ids.
const LAYOUT_3: &str = "
    CREATE TABLE board (id TEXT PRIMARY KEY, settings TEXT NOT NULL);
    CREATE TABLE answer (board_id TEXT NOT NULL, jql TEXT NOT NULL, ids TEXT, message TEXT,
        at INTEGER NOT NULL, PRIMARY KEY (board_id, jql));";

/// Changes that Jira doesn't have yet, the moves it allows, and comments someone is still writing.
const LAYOUT_4: &str = "
    CREATE TABLE edit (id INTEGER PRIMARY KEY AUTOINCREMENT, item INTEGER NOT NULL,
        key TEXT NOT NULL, summary TEXT NOT NULL, change TEXT NOT NULL, state TEXT NOT NULL,
        made INTEGER NOT NULL, may_have_arrived INTEGER NOT NULL DEFAULT 0,
        tries INTEGER NOT NULL DEFAULT 0, first_try INTEGER, last_try INTEGER, next_try INTEGER,
        marker TEXT NOT NULL);
    CREATE INDEX edit_item ON edit (item);
    CREATE TABLE transitions (item INTEGER PRIMARY KEY, status TEXT NOT NULL,
        list TEXT NOT NULL, at INTEGER NOT NULL);
    CREATE TABLE draft (item INTEGER PRIMARY KEY, text TEXT NOT NULL);";

/// The words that search finds, without the texts themselves. They go with the facts.
const LAYOUT_5: &str = "
    CREATE VIRTUAL TABLE words USING fts5(summary, description, comments, content='',
        contentless_delete=1, tokenize='unicode61 remove_diacritics 2', prefix='2 3');
    CREATE TRIGGER facts_deleted AFTER DELETE ON facts BEGIN
        DELETE FROM words WHERE rowid = old.id;
    END;";

/// Jira's answers to queries, and what was opened in Jirst.
const LAYOUT_6: &str = "
    CREATE TABLE query_answer (jql TEXT PRIMARY KEY, ids TEXT NOT NULL, part TEXT NOT NULL,
        complete INTEGER NOT NULL, at INTEGER NOT NULL);
    CREATE TABLE viewed (kind TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL,
        PRIMARY KEY (kind, id));";
/// How many answers of Jira stay, for when there is no connection.
const QUERY_ANSWERS: i64 = 50;
/// What the setting with the cover of a work item starts with.
const COVER: &str = "app.cover.";
/// How many viewed things stay.
const VIEWED: i64 = 100;

/// What Jira lets someone fill in and do, and one draft per place instead of per work item.
const LAYOUT_7: &str = "
    CREATE TABLE form (space TEXT NOT NULL, work_type TEXT NOT NULL, purpose TEXT NOT NULL,
        fields TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (space, work_type, purpose));
    CREATE TABLE statuses (space TEXT NOT NULL, work_type TEXT NOT NULL, list TEXT NOT NULL,
        PRIMARY KEY (space, work_type));
    CREATE TABLE permission (space TEXT PRIMARY KEY, list TEXT NOT NULL, at INTEGER NOT NULL);
    ALTER TABLE draft RENAME TO old_draft;
    CREATE TABLE draft (item INTEGER NOT NULL, place TEXT NOT NULL, format TEXT NOT NULL,
        body TEXT NOT NULL, PRIMARY KEY (item, place));
    INSERT INTO draft SELECT item, 'comment', 'markdown', text FROM old_draft;
    DROP TABLE old_draft;";

/// What an edit waits for. That was a part of a comment, for the move it was written with.
const LAYOUT_8: &str = "
    CREATE TABLE edit_after (edit INTEGER NOT NULL, waits_for INTEGER NOT NULL,
        PRIMARY KEY (edit, waits_for)) WITHOUT ROWID;
    CREATE INDEX edit_waited_for ON edit_after (waits_for);
    INSERT INTO edit_after SELECT id, json_extract(change, '$.AddComment.after') FROM edit
        WHERE json_extract(change, '$.AddComment.after') IN (SELECT id FROM edit);
    UPDATE edit SET change = json_remove(change, '$.AddComment.after')
        WHERE json_type(change, '$.AddComment') IS NOT NULL;";

/// Changes to sprints and boards that aren't finished, and what the spaces have turned on.
/// Permissions have more in them now, so sync asks for them again.
const LAYOUT_9: &str = "
    CREATE TABLE unfinished (id INTEGER PRIMARY KEY AUTOINCREMENT, change TEXT NOT NULL,
        before TEXT NOT NULL, open TEXT NOT NULL, made TEXT, tried INTEGER NOT NULL, stuck TEXT);
    CREATE TABLE features (space TEXT PRIMARY KEY, list TEXT NOT NULL, at INTEGER NOT NULL);
    DELETE FROM permission;";

/// The other work item of a link, in the change of an edit. The index has the same words.
pub(crate) const OTHER_END: &str = "ifnull(json_extract(change, '$.Link.other.id'),
        json_extract(change, '$.Unlink.other.id'))";

/// What Jira keeps apart from a work item, and links from both ends. An older Jirst kept only the
/// first 20 entries of a work log, so sync fetches those work items again.
const LAYOUT_10: &str = "
    CREATE TABLE web_link (item INTEGER NOT NULL, id INTEGER NOT NULL, link TEXT NOT NULL,
        PRIMARY KEY (item, id)) WITHOUT ROWID;
    CREATE TABLE history (item INTEGER PRIMARY KEY, events TEXT NOT NULL, at INTEGER NOT NULL);
    CREATE TRIGGER work_item_deleted AFTER DELETE ON work_item BEGIN
        DELETE FROM web_link WHERE item = old.id;
        DELETE FROM history WHERE item = old.id;
    END;
    INSERT INTO setting SELECT 'sync.incomplete', json_group_array(id) FROM work_item
        WHERE iif(json_valid(fields), json_extract(fields, '$.worklog.total')
            > json_array_length(fields, '$.worklog.worklogs'), 0) HAVING count(*) > 0;";

/// The status changes of the cards that someone looked at. They end in `status`, and `updated` is
/// that of the work item they belong to.
const LAYOUT_11: &str = "
    CREATE TABLE status_change (item INTEGER PRIMARY KEY, list TEXT NOT NULL, status TEXT,
        updated INTEGER NOT NULL);
    CREATE TRIGGER status_change_deleted AFTER DELETE ON facts BEGIN
        DELETE FROM status_change WHERE item = old.id;
    END;";

/// What became of the files of pictures: an id of the media store, or only a name. And the files
/// that a work item had before one was added, by their ids.
const LAYOUT_12: &str = "
    CREATE TABLE mark (mark TEXT PRIMARY KEY, media TEXT, name TEXT NOT NULL);
    ALTER TABLE edit ADD COLUMN there TEXT;";

/// What changed on work items, of which `status_change` had a part. A list per field, because a
/// row per change takes several times as long to read. `log_state` tells which fields were asked
/// for, and the status that the changes end in. `log_wanted` are the work items that need more of
/// their history.
const LAYOUT_13: &str = "
    CREATE TABLE log (item INTEGER NOT NULL, field TEXT NOT NULL, list TEXT NOT NULL,
        PRIMARY KEY (item, field)) WITHOUT ROWID;
    CREATE TABLE log_state (item INTEGER PRIMARY KEY, updated INTEGER NOT NULL,
        fields TEXT NOT NULL, status TEXT);
    CREATE TABLE log_wanted (item INTEGER PRIMARY KEY);
    CREATE TABLE person (number INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
        name TEXT NOT NULL);
    CREATE TABLE board_sprint (board TEXT NOT NULL, sprint TEXT NOT NULL,
        PRIMARY KEY (board, sprint)) WITHOUT ROWID;
    CREATE INDEX work_item_updated ON work_item (updated);
    INSERT INTO log SELECT item, 'status', (SELECT json_group_array(json_array(key,
            json_extract(value, '$.at'), NULL, json_extract(value, '$.from'),
            json_extract(value, '$.to'))) FROM json_each(list))
        FROM status_change WHERE list <> '[]';
    INSERT INTO log_state SELECT item, updated, '[\"status\"]', status FROM status_change;
    DROP TRIGGER status_change_deleted;
    DROP TABLE status_change;
    CREATE TRIGGER log_deleted AFTER DELETE ON facts BEGIN
        DELETE FROM log WHERE item = old.id;
        DELETE FROM log_state WHERE item = old.id;
        DELETE FROM log_wanted WHERE item = old.id;
    END;";

/// Whether someone filled in something else since an earlier try to make a sprint or a version.
const LAYOUT_14: &str = "ALTER TABLE unfinished ADD COLUMN refill INTEGER NOT NULL DEFAULT 0;";

/// What others did to the work of this person. `notice_since` says per space, by its id, from when
/// changes count. `notice_state` has when a work item was updated in the version for which its
/// history was looked at last, empty when it wasn't in the copy. `desktop` are the messages that can
/// still be on the desktop. A notice that is gone leaves its row there until that is dismissed.
/// `notice_gone` has when a work item that went was last updated, for when it comes back.
const LAYOUT_16: &str = "
    CREATE TABLE notice (id TEXT PRIMARY KEY, item INTEGER NOT NULL, kind TEXT NOT NULL,
        person TEXT, at INTEGER NOT NULL, words TEXT NOT NULL, direct INTEGER NOT NULL,
        read INTEGER NOT NULL, told INTEGER NOT NULL);
    CREATE INDEX notice_item ON notice (item);
    CREATE TABLE notice_state (item INTEGER PRIMARY KEY, updated INTEGER);
    CREATE TABLE notice_since (space TEXT PRIMARY KEY, at INTEGER NOT NULL);
    CREATE TABLE desktop (tag TEXT NOT NULL, item INTEGER NOT NULL,
        PRIMARY KEY (tag, item)) WITHOUT ROWID;
    CREATE TABLE muted (item INTEGER PRIMARY KEY);
    CREATE TABLE notice_gone (item INTEGER PRIMARY KEY, at INTEGER NOT NULL);";

/// The gadgets of the dashboards that someone opened, and how this person set some of them up. Those
/// go by the id of the gadget, which is never used twice on a site.
const LAYOUT_17: &str = "
    CREATE TABLE dashboard (id TEXT PRIMARY KEY, gadgets TEXT NOT NULL);
    CREATE TABLE my_setup (gadget INTEGER PRIMARY KEY, setup TEXT NOT NULL);";

/// Where the profile picture of each person is, also of those whose picture isn't asked for.
const LAYOUT_18: &str = "
    CREATE TABLE avatar (account TEXT PRIMARY KEY, address TEXT NOT NULL) WITHOUT ROWID;";
/// Files for texts and new work items that aren't saved yet, as JSON.
const LAYOUT_19: &str = "CREATE TABLE new_file (mark TEXT PRIMARY KEY, file TEXT NOT NULL);";

/// Comments that this person hasn't answered, and when they last did something with a work item.
/// `talk_left` are the work items of an older copy whose comments nobody looked at yet. Sync does
/// that together with the words, because it takes a while.
const LAYOUT_20: &str = "
    CREATE TABLE talk (item INTEGER NOT NULL, comment TEXT NOT NULL, at INTEGER NOT NULL,
        person TEXT, mentions INTEGER NOT NULL, words TEXT NOT NULL,
        PRIMARY KEY (item, comment)) WITHOUT ROWID;
    CREATE TABLE worked (item INTEGER PRIMARY KEY, at INTEGER NOT NULL);
    CREATE TABLE talk_left (item INTEGER PRIMARY KEY);
    INSERT INTO talk_left SELECT id FROM work_item;
    CREATE TRIGGER talk_deleted AFTER DELETE ON facts BEGIN
        DELETE FROM talk WHERE item = old.id;
        DELETE FROM worked WHERE item = old.id;
        DELETE FROM talk_left WHERE item = old.id;
    END;";

/// Which descriptions have the content of a synced block. A row goes together with the facts.
const LAYOUT_21: &str = "
    CREATE TABLE synced (id TEXT NOT NULL, item INTEGER NOT NULL, PRIMARY KEY (id, item))
        WITHOUT ROWID;
    CREATE INDEX synced_item ON synced (item);
    CREATE TRIGGER synced_deleted AFTER DELETE ON facts BEGIN
        DELETE FROM synced WHERE item = old.id;
    END;";

/// Changes to the gadgets of a dashboard that Jira doesn't have yet. `before` are the gadgets that
/// were there when a new one was sent.
const LAYOUT_24: &str = "
    CREATE TABLE waiting_change (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL,
        change TEXT NOT NULL, copy TEXT, before TEXT, made INTEGER NOT NULL);";

/// Whether the description changed since the version that `notice_state` is about.
const LAYOUT_25: &str =
    "ALTER TABLE notice_state ADD COLUMN has_new_text INTEGER NOT NULL DEFAULT 0;";

/// The parent of a sub-task, and nothing for any other work item. The index has the same words.
const PARENT_OF_SUBTASK: &str = "iif(json_valid(fields),
        iif(json_extract(fields, '$.issuetype.subtask'),
            CAST(json_extract(fields, '$.parent.id') AS INTEGER), NULL), NULL)";

/// Jira's order of references.
const IN_ORDER: &str = "position, id";

/// The time zone of the account, such as `Europe/Amsterdam`.
pub(crate) const TIME_ZONE: &str = "me.time_zone";
/// The first day of the week on this site, such as `Mon`.
pub(crate) const WEEK_START: &str = "me.week_start";
const STARRED_SPACES: &str = "app.starred_spaces";
/// The fields and functions of JQL, as JSON.
pub(crate) const JQL_WORDS: &str = "jql.words";
/// The account that is signed in.
pub(crate) const MY_ID: &str = "me.id";
pub(crate) const MY_NAME: &str = "me.name";
/// How long a day and a week of work are on this site.
pub(crate) const WORK_TIME: &str = "site.work_time";
/// The start of the setting with the title of a page.
const PAGE: &str = "page.";
pub(crate) const TRACKS_TIME: &str = "site.tracks_time";
pub(crate) const VOTES: &str = "site.votes";
pub(crate) const WATCHES: &str = "site.watches";
pub(crate) const CONFLUENCE: &str = "site.confluence";

/// The key of the local copy. It lives in the keychain and never in debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct DbKey([u8; 32]);

impl DbKey {
    pub fn random() -> Result<DbKey, getrandom::Error> {
        let mut key = [0; 32];
        getrandom::fill(&mut key)?;
        Ok(DbKey(key))
    }

    /// Opens an encrypted database. Only the first read tells whether the key fits.
    pub(crate) fn connect(&self, path: &Path) -> Result<Connection, StoreError> {
        self.connect_with(path, OpenFlags::default())
    }

    pub(crate) fn connect_with(
        &self,
        path: &Path,
        flags: OpenFlags,
    ) -> Result<Connection, StoreError> {
        // SQLCipher sets itself up at the first key, and refuses one that comes in the middle of that.
        static IS_SET_UP: Once = Once::new();
        let set_key = format!("PRAGMA key = \"x'{}'\";", self.to_hex());
        IS_SET_UP.call_once(|| {
            let _ = Connection::open_in_memory().and_then(|db| db.execute_batch(&set_key));
        });
        let db = Connection::open_with_flags(path, flags)?;
        db.execute_batch(&set_key)?;
        Ok(db)
    }

    pub(crate) fn to_hex(&self) -> String {
        self.0.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }

    pub(crate) fn from_hex(hex: &str) -> Option<DbKey> {
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut key = [0; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(DbKey(key))
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(***)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Another key, or a damaged file.
    #[error("The local copy can't be opened")]
    WrongKey,
    #[error("This copy was made by a newer Jirst. Update Jirst to open it.")]
    NewerLayout,
    #[error("The local copy gave an error: {0}")]
    Sqlite(rusqlite::Error),
    #[error("The local copy holds something unreadable")]
    Damaged,
}

/// A text that someone is still writing.
#[derive(Clone, PartialEq)]
pub enum Draft {
    Markdown(String),
    /// Rich text as Jira has it.
    Document(Value),
}

/// Without the text, so it can't end up in a log.
impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Draft(***)")
    }
}

impl StoreError {
    /// Whether the file itself is wrong. A full disk or a file in use isn't.
    pub(crate) fn is_broken_file(&self) -> bool {
        match self {
            StoreError::WrongKey => true,
            StoreError::Sqlite(error) => {
                error.sqlite_error_code() == Some(ErrorCode::DatabaseCorrupt)
            }
            _ => false,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> StoreError {
        match error.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => StoreError::WrongKey,
            _ => StoreError::Sqlite(error),
        }
    }
}

/// When a connection last had to wait for another one that was writing.
static LAST_WAIT: AtomicI64 = AtomicI64::new(0);

/// Has a connection wait for another one that is writing, instead of failing.
pub(crate) fn wait_for_others(db: &mut Connection) -> rusqlite::Result<()> {
    db.busy_handler(Some(|tries| {
        LAST_WAIT.store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(2));
        // About 5 seconds.
        tries < 2500
    }))
}

/// What a file with an older layout is called, next to the one that has the new layout.
pub(crate) const OLD_LAYOUT: &str = "-before-update";

/// Copies the file before its layout changes, because an older Jirst can't open it after that.
/// `change` is what holds others off, and has done nothing yet. [`empty_the_log`] comes first.
///
/// Without room on the disk there is no copy, and Jirst goes on: the change happens as a whole or
/// not at all. `has_room` is what [`with_old_kept`] gives.
pub(crate) fn keep_old(change: &Connection, has_room: bool) {
    if let Some(path) = change.path().filter(|it| !it.is_empty()) {
        let old = format!("{path}{OLD_LAYOUT}");
        // With something in the log, because another connection was reading, the file isn't all.
        let log = std::fs::metadata(format!("{path}-wal"));
        let is_whole = log.map_or(true, |it| it.len() == 0);
        if !has_room || !is_whole || std::fs::copy(path, &old).is_err() {
            let _ = std::fs::remove_file(&old);
        }
    }
}

/// Changes the layout, and does it again without [`keep_old`] when the disk is too full for both.
pub(crate) fn with_old_kept<T>(
    mut change: impl FnMut(bool) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    match change(true) {
        Err(StoreError::Sqlite(error))
            if error.sqlite_error_code() == Some(ErrorCode::DiskFull) =>
        {
            change(false)
        }
        done => done,
    }
}

/// Puts everything that was written in the file itself. When another connection is in the way,
/// [`keep_old`] sees that, and there is only no copy.
pub(crate) fn empty_the_log(db: &Connection) {
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
}

/// Has readers go on while someone writes.
pub(crate) fn keep_a_log(db: &Connection) -> rusqlite::Result<()> {
    // SQLite doesn't ask the busy handler here when two connections open a new file at once.
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        match db.execute_batch("PRAGMA journal_mode = WAL") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// Has a commit survive a power cut. Otherwise that can undo the last ones, and with them the mark
/// that a comment may have arrived.
pub(crate) const EVERY_COMMIT: &str = "PRAGMA synchronous = FULL";

/// Starts a change. It waits for another connection that is writing. One that would start
/// with reading fails at once when someone else wrote in the meantime.
pub(crate) fn begin(db: &mut Connection) -> rusqlite::Result<Transaction<'_>> {
    // Whoever writes one change after another would take the lock back before a connection
    // that waits for it notices, over and over, until that one gives up.
    let waited = Utc::now().timestamp_millis() - LAST_WAIT.load(Ordering::Relaxed);
    if (0..20).contains(&waited) {
        std::thread::sleep(Duration::from_millis(10));
    }
    db.transaction_with_behavior(TransactionBehavior::Immediate)
}

/// Something that can be opened in Jirst.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Viewed {
    Item(u64),
    /// The others by their id in Jira.
    Board(String),
    Space(String),
    Filter(String),
}

pub struct Store {
    pub(crate) db: Connection,
    key: DbKey,
}

impl Store {
    pub fn open(path: &Path, key: &DbKey) -> Result<Store, StoreError> {
        with_old_kept(|has_room| Store::open_once(path, key, has_room))
    }

    fn open_once(path: &Path, key: &DbKey, has_room: bool) -> Result<Store, StoreError> {
        let mut db = key.connect(path)?;
        wait_for_others(&mut db)?;
        // One change of an edit takes more than the usual 16, and then each is read again and again.
        db.set_prepared_statement_cache_capacity(128);
        // The first read is what tells whether the key fits.
        let layout =
            |db: &Connection| db.pragma_query_value(None, "user_version", |row| row.get(0));
        let found: i64 = layout(&db)?;
        if found > LAYOUT {
            return Err(StoreError::NewerLayout);
        }
        keep_a_log(&db)?;
        db.execute_batch(EVERY_COMMIT)?;
        if found < LAYOUT {
            // A new file has nothing to keep, and others can be opening it right now.
            if found > 0 {
                empty_the_log(&db);
            }
            let change = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Read again, because another connection can have done it in the meantime.
            let found = layout(&change)?;
            if (1..LAYOUT).contains(&found) {
                keep_old(&change, has_room);
            }
            if found < 1 {
                change.execute_batch(LAYOUT_1)?;
            }
            if found < 2 {
                change.execute_batch(LAYOUT_2)?;
            }
            if found < 3 {
                change.execute_batch(LAYOUT_3)?;
            }
            if found < 4 {
                change.execute_batch(LAYOUT_4)?;
            }
            // Sync adds the words, because that takes a while.
            if found < 5 {
                change.execute_batch(LAYOUT_5)?;
            }
            if found < 6 {
                change.execute_batch(LAYOUT_6)?;
            }
            if found < 7 {
                change.execute_batch(LAYOUT_7)?;
            }
            if found < 8 {
                change.execute_batch(LAYOUT_8)?;
            }
            if found < 9 {
                change.execute_batch(LAYOUT_9)?;
            }
            if found < 10 {
                change.execute_batch(LAYOUT_10)?;
                change.execute(
                    &format!("CREATE INDEX edit_other ON edit ({OTHER_END})"),
                    [],
                )?;
            }
            if found < 11 {
                change.execute_batch(LAYOUT_11)?;
            }
            if found < 12 {
                change.execute_batch(LAYOUT_12)?;
            }
            if found < 13 {
                change.execute_batch(LAYOUT_13)?;
            }
            if found < 14 {
                change.execute_batch(LAYOUT_14)?;
            }
            if found < 15 {
                // Finds the sub-tasks of a work item, also those that its own version doesn't list.
                change.execute(
                    &format!("CREATE INDEX work_item_parent ON work_item ({PARENT_OF_SUBTASK})"),
                    [],
                )?;
            }
            if found < 16 {
                change.execute_batch(LAYOUT_16)?;
                // A new work item only has a temporary id, which nothing remembers.
                change.execute_batch(&format!(
                    "CREATE TRIGGER notice_deleted AFTER DELETE ON work_item BEGIN
                        DELETE FROM notice WHERE item = old.id;
                        DELETE FROM notice_state WHERE item = old.id;
                        DELETE FROM muted WHERE item = old.id;
                        INSERT OR REPLACE INTO notice_gone
                            SELECT old.id, old.updated WHERE old.id < {NOT_IN_JIRA};
                    END;"
                ))?;
                notices::start_notices(&change, Utc::now())?;
            }
            if found < 17 {
                change.execute_batch(LAYOUT_17)?;
            }
            if found < 18 {
                change.execute_batch(LAYOUT_18)?;
                fill_avatars(&change)?;
            }
            if found < 19 {
                change.execute_batch(LAYOUT_19)?;
            }
            if found < 20 {
                change.execute_batch(LAYOUT_20)?;
            }
            if found < 21 {
                change.execute_batch(LAYOUT_21)?;
            }
            if found < 24 {
                change.execute_batch(LAYOUT_24)?;
            }
            if found < 25 {
                change.execute_batch(LAYOUT_25)?;
            }
            // Last, because it needs all tables.
            if found < 2 {
                add_facts(&change, "")?;
            } else if found < 7 {
                // Facts have groups now. Few work items have one.
                add_facts(&change, "WHERE instr(fields, '\"groupId\"')")?;
            }
            if (2..11).contains(&found) {
                // Facts have links and the start of long texts now.
                write_all_facts(&change)?;
            }
            if (2..21).contains(&found) {
                synced::fill(&change)?;
            }
            if (2..22).contains(&found) {
                // Facts have goals and Atlassian projects now, and forms say which fields those are.
                add_facts(&change, "WHERE instr(fields, 'ari:cloud:townsquare:')")?;
            }
            if (2..26).contains(&found) {
                // Facts have agent sessions now.
                add_facts(&change, "WHERE instr(fields, '\"sessionId\"')")?;
            }
            if (2..23).contains(&found) {
                // They know which fields have goals and projects now, and leave out the rank. All of
                // them go, or a space has only some of its work types until Jira answers.
                change.execute_batch("DELETE FROM form; UPDATE permission SET at = -1;")?;
            }
            change.pragma_update(None, "user_version", LAYOUT)?;
            change.commit()?;
        }
        let key = key.clone();
        Ok(Store { db, key })
    }

    /// Another connection to the same local copy.
    pub(crate) fn again(&self) -> Result<Store, StoreError> {
        let path = self.db.path().ok_or(StoreError::Damaged)?;
        Store::open(Path::new(path), &self.key)
    }

    /// See [`begin`].
    pub(crate) fn change(&mut self) -> rusqlite::Result<Transaction<'_>> {
        begin(&mut self.db)
    }

    /// Whether the lists of the site have everything that this work item refers to.
    pub(crate) fn knows_lists_of(&self, item: &WorkItem) -> Result<bool, StoreError> {
        let sql = "SELECT 1 FROM reference WHERE kind = ?1 AND id = ?2";
        for (kind, field) in [
            (RefKind::WorkType, "issuetype"),
            (RefKind::Status, "status"),
            (RefKind::Priority, "priority"),
            (RefKind::Space, "project"),
        ] {
            if let Some(id) = item.fields[field]["id"].as_str()
                && !self.db.prepare_cached(sql)?.exists([kind.name(), id])?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Saves work items. A version older than the stored one is skipped.
    /// Tells whether that changed the lists of sprints, versions or components.
    pub fn save_work_items(&mut self, items: &[WorkItem]) -> Result<bool, StoreError> {
        self.save_page(items, &[])
    }

    /// Saves work items and settings together, or nothing at all.
    pub fn save_page(
        &mut self,
        items: &[WorkItem],
        settings: &[(&str, &str)],
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let mut lists_changed = false;
        for item in items {
            lists_changed |= save_work_item(&change, item)?;
        }
        for (name, value) in settings {
            set_setting(&change, name, value)?;
        }
        change.commit()?;
        Ok(lists_changed)
    }

    /// A work item with its pending edits, as people see it. Also an archived one that is still
    /// here, but not one that waits to be deleted.
    pub fn work_item(&self, key: &str) -> Result<Option<WorkItem>, StoreError> {
        // Both from the same moment. Otherwise an edit can be gone when its result isn't here yet.
        let now = self.db.unchecked_transaction()?;
        let sql = "SELECT id, key, space_key, updated, fields FROM work_item WHERE key = ?1";
        let row = now
            .prepare_cached(sql)?
            .query_row([key], |row| Ok(read_work_item(row)))
            .optional()?;
        let item = row.transpose()?.map(|item| with_edits(&now, item));
        Ok(item.transpose()?.filter(|item| !is_deleted(item)))
    }

    /// The key that a work item has now. It gets another one in another space.
    pub fn key_of(&self, id: u64) -> Result<Option<String>, StoreError> {
        let sql = "SELECT key FROM work_item WHERE id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([id as i64], |row| row.get(0)).optional()?)
    }

    /// A work item as Jira last gave it.
    pub fn work_item_in_jira(&self, id: u64) -> Result<Option<WorkItem>, StoreError> {
        work_item_in_jira(&self.db, id)
    }

    /// The work items that an agent did something on, without those that are archived.
    pub(crate) fn with_sessions(&self) -> Result<Vec<WorkItem>, StoreError> {
        // Goes over all facts, which are a fraction of the work items themselves.
        let sql = "SELECT id FROM facts WHERE instr(data, '\"agent\":') > 0";
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map([], |row| row.get::<_, i64>(0))?;
        let mut items = Vec::new();
        for id in ids {
            match self.work_item_in_jira(id? as u64) {
                // Sync gets a new one when it changes.
                Err(StoreError::Damaged) => {}
                item => items.extend(item?),
            }
        }
        Ok(items)
    }

    /// The ids of the sub-tasks of a work item that are here and that Jira has.
    pub(crate) fn subtasks_in_jira(&self, item: u64) -> Result<Vec<u64>, StoreError> {
        let mut ids = subtasks_of(&self.db, item)?;
        ids.retain(|id| !is_new(*id));
        Ok(ids)
    }

    /// The keys of the sub-tasks of a work item that are here. With a plain `id`, SQLite would
    /// compare as numbers and read every work item instead of the index.
    pub fn subtask_keys(&self, key: &str) -> Result<Vec<String>, StoreError> {
        let sql = format!(
            "SELECT key FROM work_item
             WHERE {PARENT_OF_SUBTASK} = (SELECT +id FROM work_item WHERE key = ?1)"
        );
        let mut query = self.db.prepare_cached(&sql)?;
        let keys = query.query_map([key], |row| row.get(0))?;
        Ok(keys.collect::<rusqlite::Result<_>>()?)
    }

    /// All work items with their pending edits, without archived ones.
    pub fn work_items(&self) -> Result<Vec<WorkItem>, StoreError> {
        let now = self.db.unchecked_transaction()?;
        let sql = "SELECT id, key, space_key, updated, fields FROM work_item";
        let mut query = now.prepare_cached(sql)?;
        query
            .query_map([], |row| Ok(read_work_item(row)))?
            .map(|row| with_edits(&now, row??))
            .filter(|item| !item.as_ref().is_ok_and(is_hidden))
            .collect()
    }

    /// When someone other than the reporter first commented on each of these work items. Has only
    /// the ones where that happened. A comment that Jira doesn't have yet doesn't count.
    pub fn first_responses(
        &self,
        items: &[u64],
    ) -> Result<HashMap<u64, DateTime<Utc>>, StoreError> {
        #[derive(serde::Deserialize)]
        struct Comment {
            created: Option<String>,
            author: Option<Value>,
        }
        let first = |reporter: Option<&str>, comments: Vec<Comment>| {
            let theirs = comments.into_iter().filter(|it| {
                let author = it.author.as_ref().and_then(|it| it["accountId"].as_str());
                author.is_none() || author != reporter
            });
            theirs.filter_map(|it| facts::time(&it.created?)).min()
        };
        let sql = "SELECT id, coalesce(json_extract(fields, '$.reporter.accountId'),
                json_extract(fields, '$.creator.accountId')),
                json_extract(fields, '$.comment.comments') FROM work_item
            WHERE id IN (SELECT value FROM json_each(?1))
                AND json_array_length(fields, '$.comment.comments') > 0";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([serde_json::json!(items).to_string()])?;
        let mut all = HashMap::new();
        while let Some(row) = rows.next()? {
            let reporter: Option<String> = row.get(1)?;
            let comments = row.get_ref(2)?.as_str().map_err(|_| StoreError::Damaged)?;
            let comments = serde_json::from_str(comments).map_err(|_| StoreError::Damaged)?;
            let at = first(reporter.as_deref(), comments);
            all.extend(at.map(|at| (row.get::<_, i64>(0).unwrap_or_default() as u64, at)));
        }
        Ok(all)
    }

    /// The facts of one work item.
    pub(crate) fn facts(&self, key: &str) -> Result<Option<Facts>, StoreError> {
        let sql = "SELECT id, data FROM facts WHERE id = (SELECT id FROM work_item WHERE key = ?1)";
        let mut query = self.db.prepare_cached(sql)?;
        let row = query
            .query_row([key], |row| Ok(read_facts(row)))
            .optional()?;
        row.transpose()
    }

    /// Goes over the facts of all work items, without reading the work items themselves.
    pub(crate) fn each_facts(&self, mut f: impl FnMut(Facts)) -> Result<(), StoreError> {
        const AT_ONCE: usize = 4_000;
        let mut query = self.db.prepare_cached("SELECT id, data FROM facts")?;
        let mut rows = query.query([])?;
        loop {
            // Parsing takes longest. Not all of it at once, because the texts take a lot of memory.
            let mut texts: Vec<(u64, String)> = Vec::with_capacity(AT_ONCE);
            while texts.len() < AT_ONCE
                && let Some(row) = rows.next()?
            {
                texts.push((row.get::<_, i64>(0)? as u64, row.get(1)?));
            }
            if texts.is_empty() {
                return Ok(());
            }
            let all = side_by_side(texts, |(id, text)| parse_facts(id, &text))?;
            all.into_iter().for_each(&mut f);
        }
    }

    /// The newest work item in Jira for which `wanted` accepts the time it was created.
    pub(crate) fn newest_created(
        &self,
        wanted: impl Fn(DateTime<Utc>) -> bool,
    ) -> Result<Option<(u64, DateTime<Utc>)>, StoreError> {
        let sql = "SELECT id, data FROM facts ORDER BY id DESC";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let facts = read_facts(row)?;
            if is_new(facts.id) {
                continue;
            }
            if let Some(Fact::Time(created)) = facts.get("created")
                && wanted(*created)
            {
                return Ok(Some((facts.id, *created)));
            }
        }
        Ok(None)
    }

    /// Of the work items that Jira has. New and archived ones aren't in it, and those that wait to
    /// be deleted neither.
    pub fn work_item_ids(&self) -> Result<HashSet<u64>, StoreError> {
        let sql = "SELECT id FROM facts WHERE id < ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map([NOT_IN_JIRA as i64], |row| row.get::<_, i64>(0))?;
        Ok(ids
            .map(|id| Ok(id? as u64))
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn work_item_count(&self) -> Result<u64, StoreError> {
        let sql = "SELECT count(*) FROM work_item";
        Ok(self.db.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
    }

    /// Gives the keys of the work items it removed.
    pub fn remove_work_items(&mut self, ids: &[u64]) -> Result<Vec<String>, StoreError> {
        let mut keys = Vec::new();
        let change = self.change()?;
        for id in ids {
            let sql = "DELETE FROM work_item WHERE id = ?1 RETURNING key";
            let key = change
                .prepare_cached(sql)?
                .query_row([*id as i64], |row| row.get(0));
            keys.extend(key.optional()?);
            let sql = "DELETE FROM facts WHERE id = ?1";
            change.prepare_cached(sql)?.execute([*id as i64])?;
        }
        change.commit()?;
        Ok(keys)
    }

    pub fn replace_references(
        &mut self,
        kind: RefKind,
        all: &[Reference],
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        change.execute("DELETE FROM reference WHERE kind = ?1", [kind.name()])?;
        insert_references(&change, all)?;
        if kind == RefKind::Dashboard {
            let sql = "DELETE FROM dashboard WHERE id NOT IN
                       (SELECT id FROM reference WHERE kind = 'dashboard')";
            change.execute(sql, [])?;
        }
        Ok(change.commit()?)
    }

    /// Replaces the versions or components of one space, and leaves other spaces alone.
    /// Tells whether that changed anything.
    pub fn replace_in_space(
        &mut self,
        kind: RefKind,
        space_id: &str,
        all: &[Reference],
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let changed = replace_in_space(&change, kind, space_id, all)?;
        change.commit()?;
        Ok(changed)
    }

    /// Adds or updates these, and leaves all others alone. Tells whether that changed anything.
    pub fn save_references(&mut self, some: &[Reference]) -> Result<bool, StoreError> {
        let change = self.change()?;
        let changed = save_references(&change, some)?;
        change.commit()?;
        Ok(changed)
    }

    /// Takes something out of the lists. With a board goes what Jira told about it.
    pub fn remove_reference(&mut self, kind: RefKind, id: &str) -> Result<(), StoreError> {
        let change = self.change()?;
        let sql = "DELETE FROM reference WHERE kind = ?1 AND id = ?2";
        change.execute(sql, [kind.name(), id])?;
        if kind == RefKind::Board {
            change.execute("DELETE FROM board WHERE id = ?1", [id])?;
            change.execute("DELETE FROM answer WHERE board_id = ?1", [id])?;
        }
        if kind == RefKind::Dashboard {
            change.execute("DELETE FROM dashboard WHERE id = ?1", [id])?;
        }
        Ok(change.commit()?)
    }

    /// Takes away how this person looked at a board that is deleted, for every screen it had.
    pub fn forget_board(&mut self, id: &str) -> Result<(), StoreError> {
        let change = self.change()?;
        let own = ["board", "days_off", "timeline", "views.timeline"];
        let own = own.map(|name| format!("app.{name}.{id}"));
        for name in own.into_iter().chain([format!("{CLOSED_SPRINTS}{id}")]) {
            change.execute("DELETE FROM setting WHERE name = ?1", [name])?;
        }
        // One per report.
        let sql = "DELETE FROM setting WHERE name LIKE ?1";
        change.execute(sql, [format!("app.report.{id}.%")])?;
        change.execute("DELETE FROM board_sprint WHERE board = ?1", [id])?;
        let sql = "DELETE FROM viewed WHERE kind = 'board' AND id = ?1";
        change.execute(sql, [id])?;
        Ok(change.commit()?)
    }

    /// Adds or updates these, and puts them in this order in the places they have together.
    pub(crate) fn save_in_order(&mut self, some: &[Reference]) -> Result<(), StoreError> {
        let change = self.change()?;
        save_references(&change, some)?;
        let mut places = Vec::new();
        for reference in some {
            let sql = "SELECT position FROM reference WHERE kind = ?1 AND id = ?2";
            let place = change
                .prepare_cached(sql)?
                .query_row([reference.kind.name(), &reference.id], |row| {
                    row.get::<_, i64>(0)
                })?;
            places.push(place);
        }
        places.sort();
        // Lists from different spaces can have the same places.
        for at in 1..places.len() {
            places[at] = places[at].max(places[at - 1] + 1);
        }
        for (reference, place) in some.iter().zip(places) {
            let sql = "UPDATE reference SET position = ?3 WHERE kind = ?1 AND id = ?2";
            let values = params![reference.kind.name(), reference.id, place];
            change.prepare_cached(sql)?.execute(values)?;
        }
        Ok(change.commit()?)
    }

    /// All references of one kind, by name.
    pub fn references(&self, kind: RefKind) -> Result<Vec<Reference>, StoreError> {
        sorted_references(&self.db, kind, "name COLLATE NOCASE, id")
    }

    /// All references of one kind, in Jira's order. Versions and components are in order
    /// within their space.
    pub fn references_in_order(&self, kind: RefKind) -> Result<Vec<Reference>, StoreError> {
        sorted_references(&self.db, kind, IN_ORDER)
    }

    /// What Jira told about a board, with the work items that wait to go to its backlog or out of
    /// it. `None` when it has to be fetched first, also after an update
    /// of Jirst that reads more of it.
    pub fn board_settings(&self, id: &str) -> Result<Option<BoardSettings>, StoreError> {
        // Both from the same moment, as in `work_item`.
        let now = self.db.unchecked_transaction()?;
        read_board(&now, id)?
            .map(|settings| board_with_edits(&now, settings))
            .transpose()
    }

    /// The boards that have readable settings here.
    pub(crate) fn boards_with_settings(&self) -> Result<HashSet<String>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT id, settings FROM board")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut ids = HashSet::new();
        for row in rows {
            let (id, json): (String, String) = row?;
            if serde_json::from_str::<BoardSettings>(&json).is_ok() {
                ids.insert(id);
            }
        }
        Ok(ids)
    }

    /// Saves the settings of a board with the sprints that came with them, or nothing at all.
    /// Tells whether the settings changed, and whether the sprints did.
    pub fn save_board(
        &mut self,
        settings: &BoardSettings,
        sprints: &[Reference],
    ) -> Result<(bool, bool), StoreError> {
        let json = serde_json::to_string(settings).map_err(|_| StoreError::Damaged)?;
        let old = self.board_settings(&settings.id)?;
        let open = old.iter().flat_map(|old| &old.sprints);
        let open: Vec<u64> = open.map(|sprint| sprint.id).collect();
        let change = self.change()?;
        // Jira answers within the filter of the board, so another one makes them all wrong.
        if old.is_none_or(|old| old.filter != settings.filter) {
            change.execute("DELETE FROM answer WHERE board_id = ?1", [&settings.id])?;
        }
        let sql = "INSERT INTO board (id, settings) VALUES (?1, ?2)
                   ON CONFLICT (id) DO UPDATE SET settings = ?2 WHERE settings <> ?2";
        let changed = change.execute(sql, [&settings.id, &json])? > 0;
        // One that isn't open any more is closed. It can have started since the last time.
        let is_open = |id: u64| settings.sprints.iter().any(|sprint| sprint.id == id);
        if open.iter().any(|id| !is_open(*id)) {
            let sql = "DELETE FROM setting WHERE name = ?1";
            change.execute(sql, [format!("{CLOSED_SPRINTS}{}", settings.id)])?;
        }
        let sprints_changed = save_references(&change, sprints)?;
        change.commit()?;
        Ok((changed, sprints_changed))
    }

    /// Has every board know what became of a sprint that was changed here, before sync looks at
    /// the board again. `None` when it is gone. Sprints that a board doesn't list yet go on the
    /// board they were made on.
    pub(crate) fn show_sprint(
        &mut self,
        id: &str,
        now: Option<&Reference>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        show_sprint(&change, id, now)?;
        Ok(change.commit()?)
    }

    /// Puts the open sprints of a board in this order.
    pub(crate) fn order_sprints(
        &mut self,
        board: &str,
        all: &[Reference],
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        if let Some(mut settings) = read_board(&change, board)? {
            let place = |sprint: &Sprint| {
                let id = sprint.id.to_string();
                all.iter().position(|it| it.id == id)
            };
            settings
                .sprints
                .sort_by_key(|it| place(it).unwrap_or(usize::MAX));
            write_board(&change, &settings)?;
        }
        Ok(change.commit()?)
    }

    /// What Jira last said about the queries of a board.
    pub fn board_answers(&self, id: &str) -> Result<Answers, StoreError> {
        let sql = "SELECT jql, ids, message, at FROM answer WHERE board_id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        rows.map(|row| {
            let (jql, ids, message, at): (String, Option<String>, Option<String>, i64) = row?;
            let answer = match (ids, message) {
                (_, Some(message)) => Answer::Refused { message },
                (Some(ids), None) => Answer::Ids {
                    ids: serde_json::from_str(&ids).map_err(|_| StoreError::Damaged)?,
                    at: DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?,
                },
                (None, None) => return Err(StoreError::Damaged),
            };
            Ok((jql, answer))
        })
        .collect()
    }

    /// Adds these answers, or replaces the ones to the same queries.
    pub fn save_answers(
        &mut self,
        id: &str,
        answers: &[(String, Answer)],
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        let sql = "INSERT OR REPLACE INTO answer (board_id, jql, ids, message, at)
                   VALUES (?1, ?2, ?3, ?4, ?5)";
        for (jql, answer) in answers {
            let (ids, message, at) = match answer {
                Answer::Ids { ids, at } => (
                    Some(serde_json::json!(ids).to_string()),
                    None,
                    at.timestamp_millis(),
                ),
                Answer::Refused { message } => (None, Some(message), 0),
            };
            let values = params![id, jql, ids, message, at];
            change.prepare_cached(sql)?.execute(values)?;
        }
        Ok(change.commit()?)
    }

    /// Forgets the answers of a board to all other queries.
    pub(crate) fn keep_answers(&mut self, id: &str, asks: &[String]) -> Result<(), StoreError> {
        let sql = "DELETE FROM answer WHERE board_id = ?1
                   AND jql NOT IN (SELECT value FROM json_each(?2))";
        let asks = serde_json::json!(asks).to_string();
        self.db.prepare_cached(sql)?.execute([id, &asks])?;
        Ok(())
    }

    /// Every cover that someone chose. One that can't be read is as if there is none.
    pub(crate) fn covers(&self) -> Result<HashMap<u64, Cover>, StoreError> {
        let sql = "SELECT substr(name, length(?1) + 1), value FROM setting
                   WHERE substr(name, 1, length(?1)) = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([COVER], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut all = HashMap::new();
        for row in rows {
            let (id, json): (String, String) = row?;
            if let (Ok(id), Ok(cover)) = (id.parse(), serde_json::from_str(&json)) {
                all.insert(id, cover);
            }
        }
        Ok(all)
    }

    pub(crate) fn cover(&self, id: u64) -> Result<Option<Cover>, StoreError> {
        let json = self.setting(&format!("{COVER}{id}"))?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// Puts a cover on the card of a work item, or takes it off. The index has it after it reads
    /// this work item again.
    pub fn set_cover(&mut self, id: u64, cover: Option<&Cover>) -> Result<(), StoreError> {
        let name = format!("{COVER}{id}");
        let Some(cover) = cover else {
            self.db
                .execute("DELETE FROM setting WHERE name = ?1", [name])?;
            return Ok(());
        };
        let json = serde_json::to_string(cover).map_err(|_| StoreError::Damaged)?;
        self.set_setting(&name, &json)
    }

    /// What Jira last said about a query.
    pub fn answer(&self, jql: &str) -> Result<Option<Results>, StoreError> {
        let sql = "SELECT ids, part, complete, at,
                       (SELECT count(*) FROM json_each(ids)
                        WHERE value NOT IN (SELECT id FROM work_item))
                   FROM query_answer WHERE jql = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let row = query.query_row([jql], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get::<_, i64>(4)?,
            ))
        });
        let Some((ids, part, complete, at, missing)) = row.optional()? else {
            return Ok(None);
        };
        let at = DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?;
        Ok(Some(Results {
            ids: serde_json::from_str(&ids).map_err(|_| StoreError::Damaged)?,
            by: AnsweredBy::Jira { part, at },
            missing: missing as usize,
            complete,
            failed: false,
            only_copied_spaces: false,
        }))
    }

    /// Keeps an answer of Jira for when there is no connection. One that Jirst gave can be given
    /// again, so it isn't kept. One that failed halfway doesn't take the place of a complete one.
    pub fn save_answer(&mut self, jql: &str, results: &Results) -> Result<(), StoreError> {
        let AnsweredBy::Jira { part, at } = &results.by else {
            return Ok(());
        };
        let change = self.change()?;
        let ids = serde_json::json!(results.ids).to_string();
        let sql = "INSERT INTO query_answer (jql, ids, part, complete, at)
                   VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (jql) DO UPDATE
                   SET ids = ?2, part = ?3, complete = ?4, at = ?5 WHERE NOT ?6 OR NOT complete";
        let values = params![
            jql,
            ids,
            part,
            results.complete,
            at.timestamp_millis(),
            results.failed
        ];
        change.execute(sql, values)?;
        let sql = "DELETE FROM query_answer WHERE jql NOT IN
                   (SELECT jql FROM query_answer ORDER BY at DESC, rowid DESC LIMIT ?1)";
        change.execute(sql, [QUERY_ANSWERS])?;
        Ok(change.commit()?)
    }

    /// The fields and functions of JQL, once sync knows them.
    pub fn jql_words(&self) -> Result<JqlWords, StoreError> {
        let words = self.setting(JQL_WORDS)?;
        let words = words.and_then(|json| serde_json::from_str(&json).ok());
        Ok(words.unwrap_or_default())
    }

    /// What was opened in Jirst, the last first, without what is gone from the site.
    pub fn viewed(&self) -> Result<Vec<(Viewed, DateTime<Utc>)>, StoreError> {
        let sql = "SELECT kind, id, at FROM viewed
                   WHERE CASE kind WHEN 'item' THEN id IN (SELECT id FROM facts)
                         ELSE (kind, id) IN (SELECT kind, id FROM reference) END
                   ORDER BY at DESC, rowid DESC";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.map(|row| {
            let (kind, id, at): (String, String, i64) = row?;
            let what = match &*kind {
                "item" => Viewed::Item(id.parse().map_err(|_| StoreError::Damaged)?),
                "board" => Viewed::Board(id),
                "space" => Viewed::Space(id),
                "filter" => Viewed::Filter(id),
                _ => return Err(StoreError::Damaged),
            };
            let at = DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?;
            Ok((what, at))
        })
        .collect()
    }

    /// Remembers that someone opened this. The notices about a work item are read then.
    pub fn view(&mut self, what: &Viewed, now: DateTime<Utc>) -> Result<(), StoreError> {
        let (kind, id) = match what {
            Viewed::Item(id) => ("item", id.to_string()),
            Viewed::Board(id) => (RefKind::Board.name(), id.clone()),
            Viewed::Space(id) => (RefKind::Space.name(), id.clone()),
            Viewed::Filter(id) => (RefKind::Filter.name(), id.clone()),
        };
        let change = self.change()?;
        let sql = "INSERT OR REPLACE INTO viewed (kind, id, at) VALUES (?1, ?2, ?3)";
        change.execute(sql, params![kind, id, now.timestamp_millis()])?;
        if let Viewed::Item(id) = what {
            let sql = "UPDATE notice SET read = 1 WHERE item = ?1 AND NOT read";
            change.execute(sql, [*id as i64])?;
        }
        let sql = "DELETE FROM viewed WHERE rowid NOT IN
                   (SELECT rowid FROM viewed ORDER BY at DESC, rowid DESC LIMIT ?1)";
        change.execute(sql, [VIEWED])?;
        Ok(change.commit()?)
    }

    /// How this person looks at a board. A part that can't be read is as when nobody chose it.
    pub fn board_view(&self, id: &str) -> Result<BoardView, StoreError> {
        let view = self.setting(&format!("app.board.{id}"))?;
        let view = view.and_then(|json| serde_json::from_str(&json).ok());
        Ok(view.unwrap_or_default())
    }

    pub fn set_board_view(&mut self, id: &str, view: &BoardView) -> Result<(), StoreError> {
        let json = serde_json::to_string(view).map_err(|_| StoreError::Damaged)?;
        self.set_setting(&format!("app.board.{id}"), &json)
    }

    /// Where the picture of this person is, by the work item that came in last.
    pub fn avatar_address(&self, account_id: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT address FROM avatar WHERE account = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([account_id], |row| row.get(0)).optional()?)
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>, StoreError> {
        read_setting(&self.db, name)
    }

    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<(), StoreError> {
        set_setting(&self.db, name, value)
    }

    /// The time zone in which Jira reads dates in JQL, once sync knows it.
    pub fn time_zone(&self) -> Result<Option<chrono_tz::Tz>, StoreError> {
        Ok(self.setting(TIME_ZONE)?.and_then(|zone| zone.parse().ok()))
    }

    /// How long a day and a week of work are on this site. Jira's own default until sync knows it.
    pub fn work_time(&self) -> Result<WorkTime, StoreError> {
        read_work_time(&self.db)
    }

    /// Whether people can log time on this site. They can until sync knows better.
    pub fn tracks_time(&self) -> Result<bool, StoreError> {
        Ok(self.setting(TRACKS_TIME)?.as_deref() != Some("false"))
    }

    /// Whether people can vote on this site. They can until sync knows better, as with the next.
    pub fn has_votes(&self) -> Result<bool, StoreError> {
        Ok(self.setting(VOTES)?.as_deref() != Some("false"))
    }

    pub fn has_watchers(&self) -> Result<bool, StoreError> {
        Ok(self.setting(WATCHES)?.as_deref() != Some("false"))
    }

    /// Whether this person can read pages in the Confluence of the site.
    pub fn has_confluence(&self) -> Result<bool, StoreError> {
        Ok(self.setting(CONFLUENCE)?.as_deref() == Some("true"))
    }

    /// The title of a page in Confluence, once someone asked for it.
    pub fn page_title(&self, page: &str) -> Result<Option<String>, StoreError> {
        let title = self.setting(&format!("{PAGE}{page}"))?;
        Ok(title.filter(|title| !title.is_empty()))
    }

    /// `None` when this person can't read it.
    pub(crate) fn save_page_title(
        &mut self,
        page: &str,
        title: Option<&str>,
    ) -> Result<(), StoreError> {
        self.set_setting(&format!("{PAGE}{page}"), title.unwrap_or_default())
    }

    /// The ids of the starred spaces. Those of Jira until someone stars one here, because Jira
    /// says which ones have a star but has no public API to change that.
    pub fn starred_spaces(&self) -> Result<Vec<String>, StoreError> {
        let own = self.setting(STARRED_SPACES)?;
        if let Some(own) = own.and_then(|json| serde_json::from_str(&json).ok()) {
            return Ok(own);
        }
        let all = self.references(RefKind::Space)?.into_iter();
        let starred = all.filter(|it| it.json["favourite"] == true);
        Ok(starred.map(|it| it.id).collect())
    }

    pub fn star_space(&mut self, id: &str, on: bool) -> Result<(), StoreError> {
        let mut all = self.starred_spaces()?;
        all.retain(|it| it != id);
        if on {
            all.push(id.into());
        }
        self.set_setting(STARRED_SPACES, &serde_json::json!(all).to_string())
    }

    /// The first day of the week on this site, once sync knows it.
    pub fn week_start(&self) -> Result<Option<Weekday>, StoreError> {
        Ok(self.setting(WEEK_START)?.and_then(|day| day.parse().ok()))
    }
}

impl RefKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            RefKind::Space => "space",
            RefKind::Board => "board",
            RefKind::Filter => "filter",
            RefKind::Status => "status",
            RefKind::Field => "field",
            RefKind::WorkType => "work_type",
            RefKind::Priority => "priority",
            RefKind::Version => "version",
            RefKind::Component => "component",
            RefKind::Sprint => "sprint",
            RefKind::LinkType => "link_type",
            RefKind::Dashboard => "dashboard",
            RefKind::Goal => "goal",
            RefKind::AtlassianProject => "atlassian_project",
        }
    }
}

/// Tells whether that changed the lists of sprints, versions or components.
pub(crate) fn save_work_item(change: &Transaction, item: &WorkItem) -> Result<bool, StoreError> {
    save_version(change, item, &[])
}

/// The same, for a version that has these edits in it. They are gone from the copy already.
pub(crate) fn save_version(
    change: &Transaction,
    item: &WorkItem,
    sent: &[Edit],
) -> Result<bool, StoreError> {
    let (id, updated) = (item.id as i64, item.updated.timestamp_millis());
    let sql = "SELECT updated > ?2,
            iif(json_valid(fields), json_extract(fields, '$.parent.id'), NULL)
        FROM work_item WHERE id = ?1";
    let old: Option<(bool, Option<String>)> = change
        .prepare_cached(sql)?
        .query_row([id, updated], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    if old.as_ref().is_some_and(|(is_newer, _)| *is_newer) {
        return Ok(false);
    }
    notices::on_version(change, item, sent)?;
    // A parent has in its history which children came and went, without being updated for it.
    // Jira doesn't know a new work item yet.
    let was = old.and_then(|(_, parent)| parent);
    let parent = item.fields["parent"]["id"].as_str();
    if was.as_deref() != parent && !is_new(item.id) {
        let both = [was.as_deref(), parent].into_iter().flatten();
        let both: Vec<u64> = both.filter_map(|id| id.parse().ok()).collect();
        mark_old(change, &both)?;
    }
    // A moved work item keeps its id and gets a new key, so an old row can still hold this key.
    for sql in [
        "DELETE FROM facts WHERE id = (SELECT id FROM work_item WHERE key = ?1 AND id <> ?2)",
        "DELETE FROM work_item WHERE key = ?1 AND id <> ?2",
    ] {
        change.prepare_cached(sql)?.execute(params![item.key, id])?;
    }
    // A changed workflow gives a work item another status, and leaves the time of its last update.
    // Without this, sync wouldn't ask for its history again.
    let sql = "UPDATE log_state SET updated = -1
               WHERE item = ?1 AND updated = ?2 AND status IS NOT ?3";
    let values = params![id, updated, item.fields["status"]["id"].as_str()];
    change.prepare_cached(sql)?.execute(values)?;
    let sql = "INSERT OR REPLACE INTO work_item (id, key, space_key, updated, fields)
               VALUES (?1, ?2, ?3, ?4, ?5)";
    let fields = item.fields.to_string();
    let values = params![id, item.key, item.space_key, updated, fields];
    change.prepare_cached(sql)?.execute(values)?;
    save_avatars(change, &item.fields)?;
    derive(change, item)
}

/// Remembers where the pictures of the people in a work item are.
fn save_avatars(change: &Transaction, fields: &Value) -> Result<(), StoreError> {
    let mut people = Vec::new();
    avatars::people_in(fields, &mut people);
    people.sort();
    people.dedup();
    let sql = "INSERT INTO avatar (account, address) VALUES (?1, ?2)
               ON CONFLICT (account) DO UPDATE SET address = ?2 WHERE address <> ?2";
    let mut query = change.prepare_cached(sql)?;
    for (account, address) in people {
        query.execute([account, address])?;
    }
    Ok(())
}

/// For a copy from before there were pictures. The newest address of someone wins.
fn fill_avatars(change: &Transaction) -> Result<(), StoreError> {
    let mut query = change.prepare("SELECT fields FROM work_item ORDER BY updated")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        // Sync brings a damaged one back when it changes.
        if let Ok(fields) = serde_json::from_str(row.get_ref(0)?.as_str().unwrap_or_default()) {
            save_avatars(change, &fields)?;
        }
    }
    Ok(())
}

pub(crate) fn work_item_in_jira(db: &Connection, id: u64) -> Result<Option<WorkItem>, StoreError> {
    let sql = "SELECT id, key, space_key, updated, fields FROM work_item WHERE id = ?1";
    let row = db
        .prepare_cached(sql)?
        .query_row([id as i64], |row| Ok(read_work_item(row)))
        .optional()?;
    row.transpose()
}

/// Stores what follows from a work item that Jira just gave: its facts and words, and the sprints,
/// versions and components it names. The lists win when they already have one, unless it is a
/// sprint that was reopened.
fn derive(change: &Transaction, item: &WorkItem) -> Result<bool, StoreError> {
    save_facts(change, item)?;
    let mut added = false;
    for reference in facts::references_in(item) {
        added |= add_reference(change, &reference)?;
    }
    Ok(added)
}

/// Stores the facts and words of a work item with its pending edits. It comes as Jira gave it.
pub(crate) fn save_facts(change: &Transaction, item: &WorkItem) -> Result<(), StoreError> {
    let with_edits = with_edits(change, item.clone())?;
    match write_facts(change, &with_edits)? {
        true => save_words(change, &with_edits),
        false => Ok(()),
    }
}

/// Takes a work item with its pending edits. One that is archived or waits to be deleted has no
/// facts, so nothing that lists work items finds it. Tells whether this one has.
pub(crate) fn write_facts(change: &Transaction, item: &WorkItem) -> Result<bool, StoreError> {
    if is_hidden(item) {
        let sql = "DELETE FROM facts WHERE id = ?1";
        change.prepare_cached(sql)?.execute([item.id as i64])?;
        return Ok(false);
    }
    let facts = Facts::of(item);
    let fields: Vec<_> = facts.fields().collect();
    let data = serde_json::to_string(&(&facts.key, fields, &facts.links));
    let data = data.map_err(|_| StoreError::Damaged)?;
    let sql = "INSERT OR REPLACE INTO facts (id, data) VALUES (?1, ?2)";
    change
        .prepare_cached(sql)?
        .execute(params![facts.id as i64, data])?;
    Ok(true)
}

/// Writes the facts of a stored copy again, without the words because those stay the same.
fn write_all_facts(change: &Transaction) -> Result<(), StoreError> {
    let mut query = change.prepare("SELECT id, key, space_key, updated, fields FROM work_item")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        match read_work_item(row).and_then(|item| with_edits(change, item)) {
            // Sync brings it back when it changes.
            Err(StoreError::Damaged) => {
                change.execute("DELETE FROM facts WHERE id = ?1", [id])?;
            }
            item => drop(write_facts(change, &item?)?),
        }
    }
    Ok(())
}

fn add_facts(change: &Transaction, filter: &str) -> Result<(), StoreError> {
    let sql = format!("SELECT id, key, space_key, updated, fields FROM work_item {filter}");
    let mut query = change.prepare(&sql)?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        derive(change, &read_work_item(row)?)?;
    }
    Ok(())
}

/// Adds a reference at the end, unless it is there already. Tells whether it changed anything.
fn add_reference(change: &Transaction, reference: &Reference) -> Result<bool, StoreError> {
    let Reference {
        kind,
        id,
        name,
        json,
    } = reference;
    let sql = "SELECT json FROM reference WHERE kind = ?1 AND id = ?2";
    let known: Option<String> = change
        .prepare_cached(sql)?
        .query_row([kind.name(), id], |row| row.get(0))
        .optional()?;
    if let Some(known) = known {
        // Sync doesn't ask for closed sprints, so only a work item tells that one is open again.
        // If that is old news, the next refresh of the lists puts it right.
        let reopened = *kind == RefKind::Sprint
            && json["state"] != "closed"
            && parse(&known)?["state"] == "closed";
        if reopened {
            let sql = "UPDATE reference SET name = ?3, json = ?4 WHERE kind = ?1 AND id = ?2";
            let values = params![kind.name(), id, name, json.to_string()];
            change.prepare_cached(sql)?.execute(values)?;
        }
        return Ok(reopened);
    }
    let sql = "INSERT INTO reference (kind, id, name, json, position) VALUES (?1, ?2, ?3, ?4,
                   (SELECT ifnull(max(position), -1) + 1 FROM reference WHERE kind = ?1))";
    let values = params![kind.name(), id, name, json.to_string()];
    change.prepare_cached(sql)?.execute(values)?;
    Ok(true)
}

fn replace_in_space(
    change: &Transaction,
    kind: RefKind,
    space_id: &str,
    all: &[Reference],
) -> Result<bool, StoreError> {
    let in_space = |reference: &Reference| match &reference.json["projectId"] {
        Value::String(id) => id == space_id,
        Value::Number(id) => id.to_string() == space_id,
        _ => false,
    };
    let mut old = sorted_references(change, kind, IN_ORDER)?;
    old.retain(in_space);
    if old == all {
        return Ok(false);
    }
    for Reference { id, .. } in &old {
        let sql = "DELETE FROM reference WHERE kind = ?1 AND id = ?2";
        change.prepare_cached(sql)?.execute([kind.name(), id])?;
    }
    insert_references(change, all)?;
    Ok(true)
}

pub(crate) fn save_references(
    change: &Transaction,
    some: &[Reference],
) -> Result<bool, StoreError> {
    let mut changed = false;
    for reference in some {
        let Reference {
            kind,
            id,
            name,
            json,
        } = reference;
        let sql = "UPDATE reference SET name = ?3, json = ?4
                   WHERE kind = ?1 AND id = ?2 AND (name <> ?3 OR json <> ?4)";
        let values = params![kind.name(), id, name, json.to_string()];
        changed |= change.prepare_cached(sql)?.execute(values)? > 0;
        changed |= add_reference(change, reference)?;
    }
    Ok(changed)
}

fn sorted_references(
    db: &Connection,
    kind: RefKind,
    order: &str,
) -> Result<Vec<Reference>, StoreError> {
    let sql = format!("SELECT id, name, json FROM reference WHERE kind = ?1 ORDER BY {order}");
    let mut query = db.prepare_cached(&sql)?;
    let rows = query.query_map([kind.name()], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
    })?;
    rows.map(|row| {
        let (id, name, json) = row?;
        let json = parse(&json)?;
        Ok(Reference {
            kind,
            id,
            name,
            json,
        })
    })
    .collect()
}

fn insert_references(change: &Transaction, all: &[Reference]) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO reference (kind, id, name, json, position)
               VALUES (?1, ?2, ?3, ?4, ?5)";
    for (position, reference) in all.iter().enumerate() {
        let Reference {
            kind,
            id,
            name,
            json,
        } = reference;
        let values = params![kind.name(), id, name, json.to_string(), position as i64];
        change.prepare_cached(sql)?.execute(values)?;
    }
    Ok(())
}

/// The ids of the sub-tasks of a work item that are here.
pub(crate) fn subtasks_of(db: &Connection, item: u64) -> Result<Vec<u64>, StoreError> {
    let sql = format!("SELECT id FROM work_item WHERE {PARENT_OF_SUBTASK} = ?1");
    let mut query = db.prepare_cached(&sql)?;
    let ids = query.query_map([item as i64], |row| row.get::<_, i64>(0))?;
    Ok(ids
        .map(|id| Ok(id? as u64))
        .collect::<rusqlite::Result<_>>()?)
}

/// What Jira told about a board, without the edits.
pub(crate) fn read_board(db: &Connection, id: &str) -> Result<Option<BoardSettings>, StoreError> {
    let sql = "SELECT settings FROM board WHERE id = ?1";
    let mut query = db.prepare_cached(sql)?;
    let json: Option<String> = query.query_row([id], |row| row.get(0)).optional()?;
    Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
}

fn write_board(change: &Transaction, settings: &BoardSettings) -> Result<(), StoreError> {
    let json = serde_json::to_string(settings).map_err(|_| StoreError::Damaged)?;
    let sql = "UPDATE board SET settings = ?2 WHERE id = ?1";
    change.prepare_cached(sql)?.execute([&settings.id, &json])?;
    Ok(())
}

pub(crate) fn show_sprint(
    change: &Transaction,
    id: &str,
    now: Option<&Reference>,
) -> Result<(), StoreError> {
    let is_closed = now.is_some_and(|it| it.json["state"] == "closed");
    let now = now.and_then(|it| Sprint::of(&it.id, &it.name, &it.json));
    let own_board = now.as_ref().map(|it| it.board.to_string());
    let open = now.filter(|_| !is_closed);
    let boards: Vec<String> = {
        let mut query = change.prepare_cached("SELECT id FROM board")?;
        let ids = query.query_map([], |row| row.get(0))?;
        ids.collect::<Result<_, _>>()?
    };
    for board in boards {
        let Some(mut settings) = read_board(change, &board)? else {
            continue;
        };
        let at = settings
            .sprints
            .iter()
            .position(|it| it.id.to_string() == id);
        // It is one of the closed ones already, so its report and the next name are right before
        // sync brings the whole list. Sync can have taken it off its own board by now.
        if is_closed && (at.is_some() || own_board.as_ref() == Some(&board)) {
            let sql = "INSERT OR IGNORE INTO board_sprint (board, sprint) VALUES (?1, ?2)";
            change.execute(sql, [&*board, id])?;
        }
        match (at, &open) {
            (Some(at), Some(now)) => settings.sprints[at] = now.clone(),
            (Some(at), None) => {
                settings.sprints.remove(at);
                // The closed ones of this board are different now.
                let sql = "DELETE FROM setting WHERE name = ?1";
                change.execute(sql, [format!("{CLOSED_SPRINTS}{board}")])?;
            }
            (None, Some(now)) if settings.kind.has_sprints() && now.board.to_string() == board => {
                settings.sprints.push(now.clone());
            }
            _ => continue,
        }
        // As Jira orders them.
        settings.sprints.sort_by_key(|it| !it.active);
        write_board(change, &settings)?;
    }
    Ok(())
}

pub(crate) fn read_setting(db: &Connection, name: &str) -> Result<Option<String>, StoreError> {
    let sql = "SELECT value FROM setting WHERE name = ?1";
    let mut query = db.prepare_cached(sql)?;
    Ok(query.query_row([name], |row| row.get(0)).optional()?)
}

pub(crate) fn read_work_time(db: &Connection) -> Result<WorkTime, StoreError> {
    let time = read_setting(db, WORK_TIME)?;
    let time = time.and_then(|json| serde_json::from_str(&json).ok());
    Ok(time.unwrap_or_default())
}

pub(crate) fn set_setting(db: &Connection, name: &str, value: &str) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)";
    db.prepare_cached(sql)?.execute([name, value])?;
    Ok(())
}

fn read_work_item(row: &Row) -> Result<WorkItem, StoreError> {
    let updated = DateTime::from_timestamp_millis(row.get(3)?).ok_or(StoreError::Damaged)?;
    Ok(WorkItem {
        id: row.get::<_, i64>(0)? as u64,
        key: row.get(1)?,
        space_key: row.get(2)?,
        updated,
        fields: parse(&row.get::<_, String>(4)?)?,
    })
}

fn read_facts(row: &Row) -> Result<Facts, StoreError> {
    let data = row.get_ref(1)?.as_str().map_err(|_| StoreError::Damaged)?;
    parse_facts(row.get::<_, i64>(0)? as u64, data)
}

fn parse_facts(id: u64, data: &str) -> Result<Facts, StoreError> {
    let (key, fields, links) = serde_json::from_str(data).map_err(|_| StoreError::Damaged)?;
    Ok(Facts::new(id, key, fields, links))
}

fn parse(json: &str) -> Result<Value, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;
    use tempfile::TempDir;

    use super::*;

    fn item(id: u64, key: &str, updated: &str) -> WorkItem {
        WorkItem {
            id,
            key: key.into(),
            space_key: key.split_once('-').unwrap().0.into(),
            updated: updated.parse().unwrap(),
            fields: json!({"summary": format!("Unmistakable summary {updated}")}),
        }
    }

    fn new_store() -> (TempDir, PathBuf, DbKey, Store) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let store = Store::open(&path, &key).unwrap();
        (dir, path, key, store)
    }

    const TEN: &str = "2026-01-05T10:00:00.123Z";
    const ELEVEN: &str = "2026-01-05T11:00:00Z";

    #[test]
    fn keeps_work_items_after_reopening() {
        let (_dir, path, key, mut store) = new_store();
        let items = [item(1, "AB-1", TEN), item(2, "CD-1", ELEVEN)];
        store.save_work_items(&items).unwrap();
        drop(store);
        let store = Store::open(&path, &key).unwrap();
        for item in items {
            assert_eq!(store.work_item(&item.key).unwrap(), Some(item));
        }
        assert_eq!(store.work_item_ids().unwrap(), HashSet::from([1, 2]));
        assert_eq!(store.work_item("AB-9").unwrap(), None);
    }

    #[test]
    fn file_is_unreadable_without_the_key() {
        let (dir, _path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        // Checked while open, so the write-ahead log is looked at too.
        for file in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            for secret in [&b"Unmistakable"[..], b"SQLite format 3"] {
                assert!(!bytes.windows(secret.len()).any(|part| part == secret));
            }
        }
    }

    #[test]
    fn wrong_key_is_reported() {
        let (_dir, path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        drop(store);
        let before = std::fs::read(&path).unwrap();
        let other = DbKey::random().unwrap();
        assert!(matches!(
            Store::open(&path, &other),
            Err(StoreError::WrongKey)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn older_version_never_overwrites_newer() {
        let (_dir, _path, _key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", ELEVEN)]).unwrap();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        assert_eq!(
            store.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", ELEVEN))
        );
    }

    #[test]
    fn moved_work_item_gets_its_new_key() {
        let (_dir, _path, _key, mut store) = new_store();
        store
            .save_work_items(&[item(1, "AB-1", TEN), item(2, "CD-1", TEN)])
            .unwrap();
        store.save_work_items(&[item(1, "CD-1", ELEVEN)]).unwrap();
        assert_eq!(store.work_item("CD-1").unwrap().unwrap().id, 1);
        assert_eq!(store.work_item("AB-1").unwrap(), None);
        assert_eq!(store.work_item_ids().unwrap(), HashSet::from([1]));
    }

    #[test]
    fn reading_works_while_writing() {
        let (_dir, path, key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        let writing = store.db.transaction().unwrap();
        save_work_item(&writing, &item(1, "AB-1", ELEVEN)).unwrap();
        let reader = Store::open(&path, &key).unwrap();
        assert_eq!(
            reader.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", TEN))
        );
        writing.commit().unwrap();
        assert_eq!(
            reader.work_item("AB-1").unwrap(),
            Some(item(1, "AB-1", ELEVEN))
        );
    }

    #[test]
    fn references_are_replaced_and_sorted() {
        let (_dir, _path, _key, mut store) = new_store();
        let space = |id: &str, name: &str| Reference {
            kind: RefKind::Space,
            id: id.into(),
            name: name.into(),
            json: json!({"key": id}),
        };
        store
            .replace_references(RefKind::Space, &[space("9", "Old")])
            .unwrap();
        let (one, two) = (space("1", "beta"), space("2", "Alpha"));
        store
            .replace_references(RefKind::Space, &[one.clone(), two.clone()])
            .unwrap();
        assert_eq!(store.references(RefKind::Space).unwrap(), [two, one]);
        assert_eq!(store.references(RefKind::Board).unwrap(), []);
    }

    #[test]
    fn removes_work_items_and_names_them() {
        let (_dir, _path, _key, mut store) = new_store();
        store
            .save_work_items(&[item(1, "AB-1", TEN), item(2, "AB-2", TEN)])
            .unwrap();
        assert_eq!(store.remove_work_items(&[2, 3]).unwrap(), ["AB-2"]);
        assert_eq!(store.work_item_count().unwrap(), 1);
    }

    /// The time in these is their name, so a later one is a later version.
    fn with_fields(id: u64, updated: &str, fields: Value) -> WorkItem {
        let mut item = item(id, &format!("AB-{id}"), updated);
        item.fields = fields;
        item
    }

    fn reference(kind: RefKind, id: &str, name: &str, json: Value) -> Reference {
        Reference {
            kind,
            id: id.into(),
            name: name.into(),
            json,
        }
    }

    fn ids(references: Vec<Reference>) -> Vec<String> {
        references.into_iter().map(|one| one.id).collect()
    }

    #[test]
    fn copy_from_a_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let store = Store::open(&path, &key).unwrap();
        store
            .db
            .pragma_update(None, "user_version", LAYOUT + 1)
            .unwrap();
        drop(store);
        let error = Store::open(&path, &key).err();
        assert!(matches!(error, Some(StoreError::NewerLayout)));
    }

    #[test]
    fn copy_with_layout_3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [LAYOUT_1, LAYOUT_2, LAYOUT_3] {
            old.execute_batch(layout).unwrap();
        }
        old.execute_batch(
            r#"INSERT INTO reference (kind, id, name, json) VALUES ('space', '7', 'Made up', '{}');
               INSERT INTO setting VALUES ('last', '1');
               INSERT INTO work_item VALUES (1, 'AB-1', 'AB', 5, '{"summary":"One"}');
               INSERT INTO facts VALUES (1, '{}');
               INSERT INTO board VALUES ('1', '{}');
               INSERT INTO answer VALUES ('1', 'a = b', '[1]', NULL, 5);
               PRAGMA user_version = 3;"#,
        )
        .unwrap();
        let mut before = everything(&old);
        assert!(before.iter().all(|(_, rows)| rows.len() == 1), "{before:?}");
        drop(old);

        let store = Store::open(&path, &key).unwrap();
        let mut after = everything(&store.db);
        const NEW: [&str; 35] = [
            "synced",
            "new_file",
            "mark",
            "web_link",
            "history",
            // Written again.
            "facts",
            "log",
            "log_state",
            "log_wanted",
            "person",
            "board_sprint",
            "query_answer",
            "viewed",
            "edit_after",
            "edit",
            "transitions",
            "draft",
            "form",
            "statuses",
            "permission",
            "unfinished",
            "features",
            "notice",
            "notice_state",
            "notice_since",
            "desktop",
            "muted",
            "notice_gone",
            "dashboard",
            "my_setup",
            "avatar",
            "talk",
            "worked",
            "talk_left",
            "waiting_change",
        ];
        // FTS5 has a few tables of its own for `words`.
        after.retain(|(name, _)| !NEW.contains(&&**name) && !name.starts_with("words"));
        before.retain(|(name, _)| name != "facts");
        assert_eq!(after, before);
        assert_eq!(store.edits().unwrap(), []);
        let layout = store
            .db
            .pragma_query_value(None, "user_version", |row| row.get(0));
        assert_eq!(layout, Ok(LAYOUT));

        // The old one is still there, and goes when someone signs out.
        let kept = dir.path().join("copy.db-before-update");
        let old = key.connect(&kept).unwrap();
        let layout = |db: &Connection| -> i64 {
            db.pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap()
        };
        assert_eq!(layout(&old), 3);
        let mut same = everything(&old);
        same.retain(|(name, _)| name != "facts");
        assert_eq!(same, before);
        drop((old, store));
        // Opening it again changes nothing, so the copy stays the old one.
        drop(Store::open(&path, &key).unwrap());
        assert_eq!(layout(&key.connect(&kept).unwrap()), 3);
        // "Copy again" leaves it, because what someone hadn't sent is still in there.
        crate::session::delete_copy(&path).unwrap();
        assert!(kept.exists());
        crate::session::delete_with_old(&path).unwrap();
        assert!(!kept.exists());
    }

    /// Every table with its rows.
    fn everything(db: &Connection) -> Vec<(String, Vec<String>)> {
        let sql = "SELECT name FROM sqlite_schema WHERE type = 'table'
                   AND name NOT LIKE 'sqlite_%' ORDER BY name";
        let mut query = db.prepare(sql).unwrap();
        let names = query.query_map([], |row| row.get(0)).unwrap();
        let rows = |name: &String| {
            let mut query = db.prepare(&format!("SELECT * FROM {name}")).unwrap();
            let columns = query.column_count();
            let row = |row: &rusqlite::Row| {
                let values = (0..columns).map(|at| format!("{:?}", row.get_ref(at).unwrap()));
                Ok(values.collect::<Vec<_>>().join(", "))
            };
            let rows = query.query_map([], row).unwrap();
            rows.map(Result::unwrap).collect()
        };
        let names: Vec<String> = names.map(Result::unwrap).collect();
        names
            .into_iter()
            .map(|name| (name.clone(), rows(&name)))
            .collect()
    }

    #[test]
    fn old_copy_gets_facts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let sprints = json!([
            {"id": 5, "name": "Done", "state": "closed", "boardId": 3},
            {"id": 6, "name": "Now", "state": "active", "boardId": 3},
        ]);
        let version = json!([{"id": "10", "name": "1.0", "released": true}]);
        let items = [
            with_fields(1, TEN, json!({"summary": "One", "customfield_1": sprints})),
            with_fields(
                2,
                TEN,
                json!({"project": {"id": "7"}, "fixVersions": version}),
            ),
        ];
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        old.execute_batch(LAYOUT_1).unwrap();
        old.execute_batch(
            r#"INSERT INTO reference VALUES ('space', '7', 'Made up', '{"key":"AB"}');
               INSERT INTO reference VALUES ('sprint', '6', 'From the list', '{"state":"future"}');
               INSERT INTO setting VALUES ('last', '1');
               PRAGMA user_version = 1;"#,
        )
        .unwrap();
        for item in &items {
            let updated = item.updated.timestamp_millis();
            let values = params![item.id as i64, item.key, updated, item.fields.to_string()];
            old.execute(
                "INSERT INTO work_item VALUES (?1, ?2, 'AB', ?3, ?4)",
                values,
            )
            .unwrap();
        }
        drop(old);

        for _ in 0..2 {
            let store = Store::open(&path, &key).unwrap();
            for item in &items {
                assert_eq!(store.work_item(&item.key).unwrap().as_ref(), Some(item));
                assert!(store.facts(&item.key).unwrap() == Some(Facts::of(item)));
            }
            assert!(store.board_settings("1").unwrap().is_none());
            assert!(store.board_answers("1").unwrap() == Answers::default());
            assert_eq!(store.work_item_count().unwrap(), 2);
            assert_eq!(store.setting("last").unwrap().as_deref(), Some("1"));
            assert_eq!(store.references(RefKind::Space).unwrap()[0].name, "Made up");
            let sprints = store.references(RefKind::Sprint).unwrap();
            let sprints: Vec<_> = sprints.iter().map(|s| (&*s.id, &*s.name)).collect();
            assert_eq!(sprints, [("5", "Done"), ("6", "From the list")]);
            let versions = store.references(RefKind::Version).unwrap();
            assert_eq!(versions[0].json["projectId"], 7);
        }
    }

    #[test]
    fn old_copy_gets_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4] {
            old.execute_batch(layout).unwrap();
        }
        old.pragma_update(None, "user_version", 4).unwrap();
        for id in 1..=3 {
            let text = crate::adf::from_markdown("Printer on fire");
            let item = with_fields(id, TEN, json!({"summary": "Help", "description": text}));
            let facts = Facts::of(&item);
            let facts =
                serde_json::to_string(&(&facts.key, facts.fields().collect::<Vec<_>>())).unwrap();
            let fields = item.fields.to_string();
            let values = params![id as i64, item.key, item.updated.timestamp_millis(), fields];
            old.execute(
                "INSERT INTO work_item VALUES (?1, ?2, 'AB', ?3, ?4)",
                values,
            )
            .unwrap();
            old.execute(
                "INSERT INTO facts VALUES (?1, ?2)",
                params![id as i64, facts],
            )
            .unwrap();
        }
        drop(old);

        let mut store = Store::open(&path, &key).unwrap();
        // Sync says whose copy it is before it reads the words.
        store.set_setting(MY_ID, "me").unwrap();
        let index = facts::Index::load(&store).unwrap();
        let count = |store: &Store, words: &str| {
            let hits = crate::search::find(words, &index, store, 9).unwrap();
            hits.len()
        };
        assert_eq!((count(&store, "help"), count(&store, "fire")), (3, 0));
        assert_eq!(store.without_words().unwrap(), [1, 2, 3]);
        // One changes and one goes before their turn comes.
        store
            .save_work_items(&[with_fields(2, ELEVEN, json!({"summary": "Fire is out"}))])
            .unwrap();
        store.remove_work_items(&[3]).unwrap();
        store.add_words(&[1, 2, 3]).unwrap();
        assert_eq!(count(&store, "fire"), 2);
        assert_eq!(count(&store, "printer"), 1);
        // As in an old copy with a comment that still waits.
        let body = crate::adf::from_markdown("Extinguisher");
        let comment = crate::edits::Change::AddComment {
            body,
            to_customer: false,
            reply_to: None,
        };
        store.add_edit(1, comment, Utc::now()).unwrap();
        store.db.execute("DELETE FROM words", []).unwrap();
        store.add_words(&[1, 2]).unwrap();
        assert_eq!(count(&store, "extinguisher"), 1);
        drop(store);
        let store = Store::open(&path, &key).unwrap();
        assert_eq!(store.without_words().unwrap(), Vec::<u64>::new());
        assert_eq!(count(&store, "printer"), 1);
    }

    #[test]
    fn copy_with_layout_6() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4, LAYOUT_5, LAYOUT_6] {
            old.execute_batch(layout).unwrap();
        }
        old.pragma_update(None, "user_version", 6).unwrap();
        let link = json!({"id": "3", "type": {"id": "4"}, "inwardIssue": {"id": "7"}});
        let fields = json!({"customfield_1": {"groupId": "g-1", "name": "Developers"},
            "issuelinks": [link]});
        old.execute(
            "INSERT INTO work_item VALUES (1, 'AB-1', 'AB', 0, ?1)",
            [fields.to_string()],
        )
        .unwrap();
        old.execute_batch(
            "INSERT INTO facts VALUES (1, '[\"AB-1\",[[\"customfield_1\",\"l\"]]]');
             INSERT INTO draft VALUES (1, 'Still wri');",
        )
        .unwrap();
        drop(old);

        for _ in 0..2 {
            let store = Store::open(&path, &key).unwrap();
            let draft = store.draft(1, "comment").unwrap();
            assert_eq!(draft, Some(Draft::Markdown("Still wri".into())));
            let facts = store.facts("AB-1").unwrap().unwrap();
            assert_eq!(&*facts.first("customfield_1").unwrap().name, "Developers");
            // `old_copy_gets_links`
            assert_eq!(facts.links()[0].other, 7);
            let layout = store
                .db
                .pragma_query_value(None, "user_version", |row| row.get(0));
            assert_eq!(layout, Ok(LAYOUT));
        }
    }

    #[test]
    fn copy_with_layout_7() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [
            LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4, LAYOUT_5, LAYOUT_6, LAYOUT_7,
        ] {
            old.execute_batch(layout).unwrap();
        }
        old.execute_batch(
            r#"INSERT INTO edit (id, item, key, summary, change, state, made, marker) VALUES
               (4, 1, 'AB-1', 'x', '{"Action":{"transition":"1","name":"Go","form":null}}',
                '"Waiting"', 5, 'a'),
               (5, 1, 'AB-1', 'x', '{"AddComment":{"body":{},"after":4}}', '"Waiting"', 5, 'b'),
               (6, 1, 'AB-1', 'x', '{"AddComment":{"body":{},"after":null}}', '"Waiting"', 5, 'c');
               PRAGMA user_version = 7;"#,
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path, &key).unwrap();
            let edits = store.edits().unwrap();
            let after: Vec<&[i64]> = edits.iter().map(|edit| &*edit.after).collect();
            assert_eq!(after, [&[][..], &[4], &[]]);
            let sql = "SELECT count(*) FROM edit WHERE instr(change, 'after')";
            let left: i64 = store.db.query_row(sql, [], |row| row.get(0)).unwrap();
            assert_eq!(left, 0);
        }
    }

    #[test]
    fn copy_with_layout_8() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = key.connect(&path).unwrap();
        for layout in [
            LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4, LAYOUT_5, LAYOUT_6, LAYOUT_7, LAYOUT_8,
        ] {
            old.execute_batch(layout).unwrap();
        }
        old.execute_batch(
            r#"INSERT INTO work_item VALUES
                   (1, 'AB-1', 'AB', 0, '{"worklog": {"total": 2, "worklogs": [{"id": "1"}]}}'),
                   (2, 'AB-2', 'AB', 0, '{"worklog": {"total": 1, "worklogs": [{"id": "2"}]}}'),
                   (3, 'AB-3', 'AB', 0, '{}'), (4, 'AB-4', 'AB', 0, 'unreadable');
               PRAGMA user_version = 8;"#,
        )
        .unwrap();
        drop(old);
        let store = Store::open(&path, &key).unwrap();
        // Sync fetches the one that misses an entry.
        let incomplete = store.setting("sync.incomplete").unwrap();
        assert_eq!(incomplete.as_deref(), Some("[1]"));
        assert_eq!(store.web_links(1).unwrap(), []);
        assert_eq!(store.history(1).unwrap(), None);
        // Without the index, every work item would go over all edits.
        let sql =
            format!("EXPLAIN QUERY PLAN SELECT id FROM edit WHERE item = 1 OR {OTHER_END} = 1");
        let mut query = store.db.prepare(&sql).unwrap();
        let steps = query.query_map([], |row| row.get::<_, String>(3)).unwrap();
        let steps: Vec<String> = steps.map(Result::unwrap).collect();
        assert!(
            steps.iter().any(|it| it.contains("edit_other")),
            "{steps:?}"
        );
    }

    #[test]
    fn copy_with_layout_17() {
        let (_dir, path, key, mut store) = new_store();
        let with = |id, updated: &str, url: &str| {
            let who = json!({"accountId": "kim", "avatarUrls": {"48x48": url}});
            with_fields(id, updated, json!({"assignee": who}))
        };
        let newest = with(1, "2026-12-02T10:00:00Z", "https://x/new");
        let oldest = with(2, "2026-12-01T10:00:00Z", "https://x/old");
        store.save_work_items(&[newest, oldest]).unwrap();
        store
            .db
            .execute_batch(
                "DROP TABLE avatar; DROP TABLE new_file; DROP TRIGGER talk_deleted; DROP TABLE talk;
                 DROP TABLE worked; DROP TABLE talk_left; DROP TRIGGER synced_deleted; DROP TABLE synced;
                 DROP TABLE waiting_change; ALTER TABLE notice_state DROP COLUMN has_new_text;
                 PRAGMA user_version = 17;",
            )
            .unwrap();
        drop(store);
        let mut store = Store::open(&path, &key).unwrap();
        let address = |store: &Store| store.avatar_address("kim").unwrap();
        assert_eq!(address(&store).as_deref(), Some("https://x/new"));
        assert_eq!(store.avatar_address("lee").unwrap(), None);
        let newer = with(1, "2026-12-03T10:00:00Z", "https://x/newer");
        store.save_work_items(&[newer]).unwrap();
        assert_eq!(address(&store).as_deref(), Some("https://x/newer"));
    }

    #[test]
    fn old_copy_knows_its_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&path, &key).unwrap();
        let sessions = json!([{"sessionId": "s", "agentAccountId": "robin", "state": "WORKING",
            "startTime": "2026-12-01T10:00:00Z", "lastStateChangeAt": "2026-12-01T10:00:00Z"}]);
        let fields = json!({"agents": sessions, "summary": "One"});
        store
            .save_work_items(&[with_fields(1, "2026-12-02T10:00:00Z", fields)])
            .unwrap();
        // What an older Jirst made of a list that it didn't know.
        let old = r#"UPDATE facts SET data = replace(data, substr(data, instr(data, '{"a":['),
            instr(data, ']}') - instr(data, '{"a":[') + 2), '{"l":""}');
            PRAGMA user_version = 25;"#;
        store.db.execute_batch(old).unwrap();
        let fact = |store: &Store| {
            crate::facts::Index::load(store)
                .unwrap()
                .item(1)
                .unwrap()
                .get("agents")
                .cloned()
        };
        assert!(matches!(fact(&store), Some(Fact::Long(_))));
        drop(store);
        let store = Store::open(&path, &key).unwrap();
        let Some(Fact::Agents(all)) = fact(&store) else {
            panic!("no sessions");
        };
        assert_eq!(&*all[0].agent, "robin");
    }

    #[test]
    fn copy_with_layout_10() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [
            LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4, LAYOUT_5, LAYOUT_6, LAYOUT_7, LAYOUT_8,
            LAYOUT_9, LAYOUT_10,
        ] {
            old.execute_batch(layout).unwrap();
        }
        old.execute_batch(
            r#"INSERT INTO work_item VALUES (1, 'AB-1', 'AB', 0, '{"issuelinks":
                   [{"id": "3", "type": {"id": "4"}, "inwardIssue": {"id": "7"}}]}');
               INSERT INTO facts VALUES (1, '["AB-1",[["customfield_1","l"]]]');
               INSERT INTO work_item VALUES (2, 'AB-2', 'AB', 0, 'unreadable');
               INSERT INTO facts VALUES (2, '["AB-2",[]]');
               PRAGMA user_version = 10;"#,
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path, &key).unwrap();
            let index = facts::Index::load(&store).unwrap();
            assert_eq!(index.item(1).unwrap().links()[0].other, 7);
            // One that can't be read doesn't take the rest along.
            assert!(index.item(2).is_none());
        }
    }

    #[test]
    fn takes_over_status_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        let key = DbKey::random().unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("PRAGMA key = \"x'{}'\";", key.to_hex()))
            .unwrap();
        for layout in [
            LAYOUT_1, LAYOUT_2, LAYOUT_3, LAYOUT_4, LAYOUT_5, LAYOUT_6, LAYOUT_7, LAYOUT_8,
            LAYOUT_9, LAYOUT_10, LAYOUT_11, LAYOUT_12,
        ] {
            old.execute_batch(layout).unwrap();
        }
        old.execute_batch(
            r#"INSERT INTO work_item VALUES (1, 'AB-1', 'AB', 5, '{"status":{"id":"1","name":"x"}}'),
                   (2, 'AB-2', 'AB', 5, '{"status":{"id":"1","name":"x"}}'),
                   (3, 'AB-3', 'AB', 5, '{}');
               INSERT INTO facts SELECT id, json_array(key, json_array(json_array('status',
                   json('{"i":[{"i":"1","n":"x"}]}'))), json_array()) FROM work_item;
               INSERT INTO status_change VALUES (1, '[{"at":2000,"from":"1","to":"2"},
                   {"at":3000,"from":"2","to":"1"}]', '1', 5), (2, '[]', '1', 5);
               PRAGMA user_version = 12;"#,
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path, &key).unwrap();
            let index = facts::Index::load(&store).unwrap();
            let changes = index.status_changes(1).unwrap().iter();
            let changes: Vec<_> = changes
                .map(|it| (it.at.timestamp(), &*it.from, &*it.to))
                .collect();
            assert_eq!(changes, [(2, "1", "2"), (3, "2", "1")]);
            assert_eq!(index.status_changes(2), Some(&[][..]));
            assert_eq!(index.status_changes(3), None);
            // The other fields come in the background.
            let first = ["status".to_string(), "child".into()];
            assert_eq!(store.history_missing(&first[..1], 9).unwrap(), [3]);
            assert_eq!(store.history_missing(&first, 9).unwrap(), [1, 2, 3]);
        }
    }

    #[test]
    fn sub_tasks_come_from_the_index() {
        let (_dir, _path, _key, store) = new_store();
        for value in ["?1", "(SELECT +id FROM work_item WHERE key = ?1)"] {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT key FROM work_item WHERE {PARENT_OF_SUBTASK} = {value}"
            );
            let mut query = store.db.prepare(&sql).unwrap();
            let steps = query.query_map(["1"], |row| row.get::<_, String>(3));
            let steps: Vec<String> = steps.unwrap().map(Result::unwrap).collect();
            assert!(
                steps.iter().any(|it| it.contains("work_item_parent")),
                "{steps:?}"
            );
        }
    }

    #[test]
    fn status_changes_go_with_the_work_item() {
        let (_dir, _path, _key, mut store) = new_store();
        store
            .save_work_items(&[item(1, "AB-1", TEN), item(2, "AB-2", TEN)])
            .unwrap();
        let updated = TEN.parse().unwrap();
        let none = [(1, updated, Vec::new()), (2, updated, Vec::new())];
        store.save_log(&none, &["status".into()]).unwrap();
        assert_eq!(store.all_status_histories().unwrap().len(), 2);
        // Another work item takes over the key of the first.
        store.save_work_items(&[item(3, "AB-1", TEN)]).unwrap();
        // A new version keeps them.
        store.save_work_items(&[item(2, "AB-2", ELEVEN)]).unwrap();
        let left = store.all_status_histories().unwrap();
        assert_eq!(left.into_keys().collect::<Vec<_>>(), [2]);
        store.remove_work_items(&[2]).unwrap();
        assert!(store.all_status_histories().unwrap().is_empty());
    }

    #[test]
    fn facts_follow_the_work_item() {
        let (_dir, _path, _key, mut store) = new_store();
        let summary = |store: &Store, key: &str| match store.facts(key).unwrap()?.get("summary") {
            Some(Fact::Text(text)) => Some(text.to_string()),
            _ => None,
        };
        let version = |updated, summary| with_fields(1, updated, json!({"summary": summary}));
        store.save_work_items(&[version(TEN, "First")]).unwrap();
        store.save_work_items(&[version(ELEVEN, "Newer")]).unwrap();
        assert_eq!(summary(&store, "AB-1").as_deref(), Some("Newer"));
        store.save_work_items(&[version(TEN, "Older")]).unwrap();
        assert_eq!(summary(&store, "AB-1").as_deref(), Some("Newer"));

        // Another work item takes over the key.
        store.save_work_items(&[item(2, "AB-1", TEN)]).unwrap();
        let mut found = Vec::new();
        store.each_facts(|facts| found.push(facts.id)).unwrap();
        assert_eq!(found, [2]);
        store.remove_work_items(&[2]).unwrap();
        store.each_facts(|_| panic!("nothing is left")).unwrap();
    }

    #[test]
    fn references_keep_jiras_order() {
        let (_dir, _path, _key, mut store) = new_store();
        let priority = |id: &str, name: &str| reference(RefKind::Priority, id, name, json!({}));
        let all = [
            priority("9", "High"),
            priority("1", "Medium"),
            priority("5", "Low"),
        ];
        store.replace_references(RefKind::Priority, &all).unwrap();
        assert_eq!(store.references_in_order(RefKind::Priority).unwrap(), all);
        assert_eq!(
            ids(store.references(RefKind::Priority).unwrap()),
            ["9", "5", "1"]
        );

        // An update stays where it is, and a new one comes last.
        let some = [priority("1", "Normal"), priority("0", "None")];
        assert!(store.save_references(&some).unwrap());
        assert!(!store.save_references(&some).unwrap());
        let now = store.references_in_order(RefKind::Priority).unwrap();
        assert_eq!(now[1].name, "Normal");
        assert_eq!(ids(now), ["9", "1", "5", "0"]);
    }

    #[test]
    fn one_space_at_a_time() {
        let (_dir, _path, _key, mut store) = new_store();
        let version = |id: &str, space: Value| {
            reference(RefKind::Version, id, id, json!({"projectId": space}))
        };
        let (kind, ab) = (
            RefKind::Version,
            [version("3", json!(1)), version("2", json!(1))],
        );
        assert!(store.replace_in_space(kind, "1", &ab).unwrap());
        assert!(
            store
                .replace_in_space(kind, "11", &[version("4", json!("11"))])
                .unwrap()
        );
        assert!(!store.replace_in_space(kind, "1", &ab).unwrap());
        // Only the order changed.
        let turned = [ab[1].clone(), ab[0].clone()];
        assert!(store.replace_in_space(kind, "1", &turned).unwrap());
        assert!(store.replace_in_space(kind, "1", &turned[..1]).unwrap());
        assert_eq!(ids(store.references(kind).unwrap()), ["2", "4"]);
        assert!(store.replace_in_space(kind, "1", &[]).unwrap());
        assert_eq!(ids(store.references(kind).unwrap()), ["4"]);
    }

    #[test]
    fn stars_of_spaces() {
        let (_dir, _path, _key, mut store) = new_store();
        let space = |id: &str, favourite: bool| Reference {
            kind: RefKind::Space,
            id: id.into(),
            name: id.into(),
            json: serde_json::json!({"favourite": favourite}),
        };
        let all = [space("1", true), space("2", false)];
        store.replace_references(RefKind::Space, &all).unwrap();
        // Those of Jira, until someone changes one here.
        assert_eq!(store.starred_spaces().unwrap(), ["1"]);
        store.star_space("2", true).unwrap();
        store.star_space("1", false).unwrap();
        assert_eq!(store.starred_spaces().unwrap(), ["2"]);
    }

    #[test]
    fn unknown_time_zone_is_none() {
        let (_dir, _path, _key, mut store) = new_store();
        assert_eq!(store.time_zone().unwrap(), None);
        assert_eq!(store.week_start().unwrap(), None);
        store.set_setting(TIME_ZONE, "Mars/Olympus").unwrap();
        assert_eq!(store.time_zone().unwrap(), None);
        store.set_setting(TIME_ZONE, "Europe/Amsterdam").unwrap();
        store.set_setting(WEEK_START, "Sun").unwrap();
        assert_eq!(
            store.time_zone().unwrap(),
            Some(chrono_tz::Europe::Amsterdam)
        );
        assert_eq!(store.week_start().unwrap(), Some(Weekday::Sun));
    }

    #[test]
    fn last_answer_offline() {
        let (_dir, path, key, mut store) = new_store();
        store.save_work_items(&[item(1, "AB-1", TEN)]).unwrap();
        let answer = |ids: &[u64], minute: i64| Results {
            ids: ids.into(),
            by: AnsweredBy::Jira {
                part: "membersOf()".into(),
                at: DateTime::from_timestamp(minute * 60, 0).unwrap(),
            },
            missing: ids.len() - 1,
            complete: minute != 3,
            failed: false,
            only_copied_spaces: false,
        };
        for minute in 0..=50 {
            let jql = format!("query {minute}");
            store.save_answer(&jql, &answer(&[7, 1], minute)).unwrap();
        }
        // The same query again takes the place of the old answer.
        store.save_answer("query 3", &answer(&[1], 3)).unwrap();
        // The connection dropped halfway, so the older one says more.
        let half = Results {
            complete: false,
            failed: true,
            ..answer(&[7], 50)
        };
        store.save_answer("query 50", &half).unwrap();
        // Someone wanted no more than this, and it is newer.
        let first = Results {
            failed: false,
            missing: 1,
            ..half
        };
        store.save_answer("query 49", &first).unwrap();
        let ours = Results {
            by: AnsweredBy::Jirst,
            ..answer(&[1], 60)
        };
        store.save_answer("ours", &ours).unwrap();

        let store = Store::open(&path, &key).unwrap();
        assert!(store.answer("query 0").unwrap().is_none());
        assert!(store.answer("query 1").unwrap() == Some(answer(&[7, 1], 1)));
        assert!(store.answer("query 3").unwrap() == Some(answer(&[1], 3)));
        assert!(store.answer("query 50").unwrap() == Some(answer(&[7, 1], 50)));
        assert!(store.answer("query 49").unwrap() == Some(first));
        assert!(store.answer("ours").unwrap().is_none());
    }

    #[test]
    fn viewed() {
        let (_dir, _path, _key, mut store) = new_store();
        let at = |second| DateTime::from_timestamp(second, 0).unwrap();
        let all: Vec<_> = (1..=100)
            .map(|id| item(id, &format!("AB-{id}"), TEN))
            .collect();
        store.save_work_items(&all).unwrap();
        for kind in [RefKind::Board, RefKind::Space, RefKind::Filter] {
            let one = reference(kind, "1", "x", json!({}));
            store.replace_references(kind, &[one]).unwrap();
        }
        let others = [
            Viewed::Board("1".into()),
            Viewed::Space("1".into()),
            Viewed::Filter("1".into()),
        ];
        for id in 1..=100 {
            store.view(&Viewed::Item(id), at(id as i64)).unwrap();
        }
        for (second, what) in (101..).zip(&others) {
            store.view(what, at(second)).unwrap();
        }
        // Once each, at the last time.
        store.view(&Viewed::Item(50), at(200)).unwrap();
        let viewed = store.viewed().unwrap();
        assert_eq!(viewed.len(), 100);
        assert_eq!(viewed[0], (Viewed::Item(50), at(200)));
        assert_eq!(viewed[1], (others[2].clone(), at(103)));
        assert_eq!(viewed[99], (Viewed::Item(4), at(4)));

        store.remove_work_items(&[50]).unwrap();
        store.replace_references(RefKind::Filter, &[]).unwrap();
        let viewed = store.viewed().unwrap();
        assert_eq!(viewed.len(), 98);
        assert_eq!(viewed[0].0, others[1]);
    }

    #[test]
    fn keeps_settings() {
        let (_dir, path, key, mut store) = new_store();
        store.set_setting("last", "1").unwrap();
        store.set_setting("last", "2").unwrap();
        let store = Store::open(&path, &key).unwrap();
        assert_eq!(store.setting("last").unwrap().as_deref(), Some("2"));
        assert_eq!(store.setting("other").unwrap(), None);
    }
}
