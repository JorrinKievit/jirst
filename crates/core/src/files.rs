//! Attachments on this computer: the ones Jirst keeps, and the ones someone opens or saves.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{
    avatars::Kept,
    session::{Session, delete_copy},
    store::{DbKey, StoreError, keep_a_log},
};

/// Such as "1.2 MB".
pub fn size_text(bytes: u64) -> String {
    let (size, unit) = match bytes {
        ..1_000 => return format!("{bytes} B"),
        1_000..1_000_000 => (bytes as f64 / 1e3, "KB"),
        1_000_000..1_000_000_000 => (bytes as f64 / 1e6, "MB"),
        _ => (bytes as f64 / 1e9, "GB"),
    };
    match size {
        ..10. => format!("{size:.1} {unit}"),
        _ => format!("{size:.0} {unit}"),
    }
}

/// By its name, because nobody else says what a new file is.
pub fn is_picture(name: &str) -> bool {
    const ENDINGS: [&str; 9] = [
        "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico",
    ];
    has_ending(name, &ENDINGS)
}

pub fn has_ending(name: &str, endings: &[&str]) -> bool {
    let ending = Path::new(name).extension().and_then(|it| it.to_str());
    ending.is_some_and(|it| endings.iter().any(|one| it.eq_ignore_ascii_case(one)))
}

/// How many bytes are kept together.
const LIMIT: u64 = 200 * 1024 * 1024;
/// A larger file isn't kept.
const LARGEST: usize = 50 * 1024 * 1024;

/// The layout this version reads and writes. A file with another one starts again.
const LAYOUT: i64 = 3;
/// The bytes are on their own, because marking a file as used writes its whole row again.
const TABLES: &str = "
    CREATE TABLE file (id INTEGER PRIMARY KEY, attachment TEXT NOT NULL,
        thumbnail INTEGER NOT NULL, size INTEGER NOT NULL, used INTEGER NOT NULL,
        UNIQUE (attachment, thumbnail));
    CREATE INDEX file_used ON file (used);
    CREATE TABLE content (id INTEGER PRIMARY KEY, bytes BLOB NOT NULL);";
/// Files that Jira doesn't have yet. The ids are random. Counted ones would start again with a new
/// file database, and then an edit from before that would send the bytes of another file.
const OUTGOING: &str = "
    CREATE TABLE outgoing (id INTEGER PRIMARY KEY, bytes BLOB NOT NULL);";
/// Profile pictures by their address, without bytes when there is none to show. `again` is when to
/// ask for it again.
const AVATARS: &str = "
    CREATE TABLE avatar (address TEXT PRIMARY KEY, size INTEGER NOT NULL,
        again INTEGER NOT NULL, used INTEGER NOT NULL, bytes BLOB);
    CREATE INDEX avatar_used ON avatar (used, size);";
/// How many bytes of those are kept together.
const AVATAR_LIMIT: i64 = 20 * 1024 * 1024;

/// Windows allows 255 characters in a name and Linux 255 bytes, but Office wants a short path.
const LONGEST_NAME: usize = 150;
/// What comes after the last dot is only an ending when it is short.
const LONGEST_ENDING: usize = 16;

/// Names that Windows keeps for devices, next to `com1` and the like.
const RESERVED: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];

/// What a click opens. Not the old Office files, because nobody can see whether one has macros.
const MAY_OPEN: [&str; 33] = [
    "avif", "bmp", "gif", "heic", "jpeg", "jpg", "png", "tif", "tiff", "webp", // pictures
    "csv", "json", "log", "md", "pdf", "tsv", "txt", // text
    "docx", "odp", "ods", "odt", "pptx", "xlsx", // office
    "aac", "avi", "flac", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "wav", // audio and video
];

/// The name of an attachment as a plain file name that works on every system.
pub fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !changes_the_look(*c))
        .map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    // Windows drops dots and spaces at the end, which would give the file another ending.
    let around = |c: char| c == '.' || c.is_whitespace();
    let name = name.trim_matches(around);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if ending.len() <= LONGEST_ENDING => (stem, Some(ending)),
        _ => (name, None),
    };
    let room = LONGEST_NAME - ending.map_or(0, |ending| ending.len() + 1);
    let stem = stem[..stem.floor_char_boundary(room)].trim_end_matches(around);
    let name = match ending {
        Some(ending) => format!("{stem}.{ending}"),
        // Cut in the middle of a long ending, what is left can be another one, such as `exe`.
        None => match stem.rsplit_once('.') {
            Some((start, end)) if end.len() <= LONGEST_ENDING => format!("{start}_{end}"),
            _ => stem.into(),
        },
    };
    if name.is_empty() {
        return "file".into();
    }
    if is_reserved(&name) {
        return format!("_{name}");
    }
    name
}

/// Characters that nobody sees, and that can make `exe.pdf` of `fdp.exe`.
fn changes_the_look(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
        | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Windows goes by what is before the first dot, so `con.tar.gz` is a device too.
fn is_reserved(name: &str) -> bool {
    // This one changes how Windows shows the folder it is in.
    if name.eq_ignore_ascii_case("desktop.ini") {
        return true;
    }
    let first = name.split('.').next().unwrap_or_default();
    let first = first.trim_end().to_lowercase();
    let port = first.strip_prefix("com").or(first.strip_prefix("lpt"));
    let mut number = port.unwrap_or_default().chars();
    let numbered = matches!(number.next(), Some('0'..='9' | '¹' | '²' | '³'));
    RESERVED.contains(&&*first) || (numbered && number.next().is_none())
}

/// Whether a click may open this file. Others are only saved, because opening them can run them.
pub fn may_open(name: &str) -> bool {
    let name = safe_name(name);
    let ending = Path::new(&name).extension().and_then(|end| end.to_str());
    ending.is_some_and(|end| MAY_OPEN.contains(&&*end.to_ascii_lowercase()))
}

/// Where this person's downloads go.
pub fn downloads() -> Option<PathBuf> {
    dirs::download_dir()
}

/// Writes an attachment to where another program can open it. The same one is written once.
pub fn write_opened(dir: &Path, attachment: &str, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    // ponytail: one at a time, so two clicks on a file don't write it twice.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|error| error.into_inner());
    let opened = dir.join("opened");
    let folder = opened.join(safe_name(attachment));
    let path = folder.join(safe_name(name));
    if path.exists() {
        return Ok(path);
    }
    fs::create_dir_all(&folder)?;
    // Under another name first, so a stop halfway leaves no half file with the right name.
    let new = opened.join("new");
    let _ = remove(&new);
    fs::write(&new, bytes)?;
    mark_as_downloaded(&new)?;
    let mut permissions = fs::metadata(&new)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&new, permissions)?;
    fs::rename(&new, &path)?;
    Ok(path)
}

/// Deletes the opened files, and gives the names of those that are still in use.
pub fn empty_opened(dir: &Path) -> io::Result<Vec<String>> {
    let mut in_use = Vec::new();
    empty(&dir.join("opened"), &mut in_use)?;
    in_use.sort();
    Ok(in_use)
}

/// Deletes the opened files with an id that starts like this, as far as no program has them open.
pub fn remove_opened(dir: &Path, start: &str) {
    // The rest of a name can't change what the start becomes.
    let start = safe_name(&format!("{start}x"));
    let start = start.trim_end_matches('x');
    for folder in fs::read_dir(dir.join("opened")).into_iter().flatten() {
        if let Ok(folder) = folder
            && folder.file_name().to_string_lossy().starts_with(start)
            && folder.path().is_dir()
        {
            let _ = empty(&folder.path(), &mut Vec::new());
        }
    }
}

fn empty(folder: &Path, in_use: &mut Vec<String>) -> io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            empty(&entry.path(), in_use)?;
        } else if remove(&entry.path()).is_err() {
            in_use.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    // This fails when something is left, and an empty folder that stays does no harm.
    let _ = fs::remove_dir(folder);
    Ok(())
}

fn remove(path: &Path) -> io::Result<()> {
    // Windows doesn't delete a file that is read-only.
    #[cfg(windows)]
    let old = {
        let old = fs::metadata(path)?.permissions();
        let mut permissions = old.clone();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
        old
    };
    let removed = fs::remove_file(path);
    // Otherwise someone could change a file that the next start deletes.
    #[cfg(windows)]
    if removed.is_err() {
        let _ = fs::set_permissions(path, old);
    }
    removed
}

/// Makes a folder for several files, under a name that isn't taken yet.
pub fn new_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let name = safe_name(name);
    let mut path = dir.join(&name);
    let mut number = 0;
    loop {
        match fs::create_dir(&path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                number += 1;
                path = dir.join(format!("{name} ({number})"));
            }
            made => return made.map(|()| path),
        }
    }
}

/// Saves a file for the person, under a name that isn't taken yet.
pub fn save(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let name = safe_name(name);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (&*name, String::new()),
    };
    let mut path = folder.join(&name);
    let mut number = 0;
    let mut file = loop {
        match File::create_new(&path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                number += 1;
                path = folder.join(format!("{stem} ({number}){ending}"));
            }
            file => break file?,
        }
    };
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    drop(file);
    // Some disks can't keep the mark. Browsers save the file there too.
    let _ = mark_as_downloaded(&path);
    Ok(path)
}

/// Writes a file where someone wants it. Only when all of it is there it gets its name, so what had
/// that name stays until then, and also when `write` fails.
pub fn write_whole(
    path: &Path,
    write: impl FnOnce(&mut io::BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let now = chrono::Utc::now().timestamp_micros();
    // In the same folder, because a file can't get a name on another disk.
    let half = path.with_file_name(format!("jirst-{}-{now}.part", std::process::id()));
    let file = File::create_new(&half)?;
    let whole = || {
        let mut out = io::BufWriter::new(file);
        write(&mut out)?;
        // A full disk can say so only now.
        out.into_inner()?.sync_all()?;
        fs::rename(&half, path)
    };
    let written = whole();
    if written.is_err() {
        let _ = fs::remove_file(&half);
    }
    written
}

/// As browsers do, so Office opens the file protected and Windows warns for a program.
pub(crate) fn mark_as_downloaded(path: &Path) -> io::Result<()> {
    if cfg!(windows) {
        let mut mark = path.as_os_str().to_owned();
        mark.push(":Zone.Identifier");
        fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n")?;
    }
    Ok(())
}

/// The attachments that Jirst keeps, encrypted, so they show without a connection.
/// They have a file of their own, so a large picture never holds up sync.
pub struct Files {
    db: Connection,
    path: PathBuf,
    key: DbKey,
    limit: u64,
}

impl Files {
    pub fn open(session: &Session) -> Result<Files, StoreError> {
        let (path, key) = (session.files_path(), session.db_key.clone());
        let db = match connect(&path, &key) {
            Err(error) if error.is_broken_file() => start_again(&path, &key)?,
            db => db?,
        };
        Ok(Files {
            db,
            path,
            key,
            limit: LIMIT,
        })
    }

    pub fn get(
        &mut self,
        attachment: &str,
        thumbnail: bool,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        match self.read(attachment, thumbnail) {
            Err(error) if error.is_broken_file() => {
                self.start_again()?;
                Ok(None)
            }
            found => found,
        }
    }

    /// Keeps a file. The ones that were used longest ago make room for it.
    pub fn put(
        &mut self,
        attachment: &str,
        thumbnail: bool,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        match self.write(attachment, thumbnail, bytes) {
            Err(error) if error.is_broken_file() => {
                self.start_again()?;
                self.write(attachment, thumbnail, bytes)
            }
            done => done,
        }
    }

    /// Removes the files with a name that starts like this and that this says yes to.
    pub(crate) fn forget(
        &mut self,
        start: &str,
        is_gone: impl Fn(&str) -> bool,
    ) -> Result<(), StoreError> {
        let mut query = self.db.prepare("SELECT id, attachment FROM file")?;
        let all = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let all: Vec<(i64, String)> = all.collect::<rusqlite::Result<_>>()?;
        drop(query);
        for (id, name) in all {
            if name.starts_with(start) && is_gone(&name) {
                let change = self.db.unchecked_transaction()?;
                change.execute("DELETE FROM file WHERE id = ?1", [id])?;
                change.execute("DELETE FROM content WHERE id = ?1", [id])?;
                change.commit()?;
            }
        }
        Ok(())
    }

    /// Keeps the bytes of a file until Jira has it, for [`FileFrom::Kept`](crate::edits::FileFrom).
    /// Nothing makes room for others here.
    pub fn keep(&mut self, bytes: &[u8]) -> Result<i64, StoreError> {
        match self.keep_once(bytes) {
            Err(error) if error.is_broken_file() => {
                self.start_again()?;
                self.keep_once(bytes)
            }
            done => done,
        }
    }

    fn keep_once(&mut self, bytes: &[u8]) -> Result<i64, StoreError> {
        let random = getrandom::u64().map_err(|_| StoreError::Damaged)?;
        let id = (random >> 1) as i64;
        // Nobody else may have these, so a power cut right after this mustn't undo it.
        self.db.execute_batch("PRAGMA synchronous = FULL;")?;
        let sql = "INSERT INTO outgoing (id, bytes) VALUES (?1, ?2)";
        let kept = self.db.execute(sql, params![id, bytes]);
        self.db.execute_batch("PRAGMA synchronous = NORMAL;")?;
        kept?;
        Ok(id)
    }

    /// The bytes that [`Files::keep`] got.
    pub fn kept(&mut self, id: i64) -> Result<Option<Vec<u8>>, StoreError> {
        let sql = "SELECT bytes FROM outgoing WHERE id = ?1";
        let bytes = self.db.query_row(sql, [id], |row| row.get(0)).optional();
        match bytes.map_err(StoreError::from) {
            Err(error) if error.is_broken_file() => {
                self.start_again()?;
                Ok(None)
            }
            bytes => bytes,
        }
    }

    /// Removes the kept files that this says yes to.
    pub(crate) fn let_go(&mut self, is_done: impl Fn(i64) -> bool) -> Result<(), StoreError> {
        let mut query = self.db.prepare("SELECT id FROM outgoing")?;
        let ids = query.query_map([], |row| row.get(0))?;
        let ids: Vec<i64> = ids.collect::<rusqlite::Result<_>>()?;
        drop(query);
        for id in ids.into_iter().filter(|id| is_done(*id)) {
            self.db
                .execute("DELETE FROM outgoing WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    /// What is known about the profile picture at an address.
    pub fn avatar(&mut self, address: &str) -> Result<Option<Kept>, StoreError> {
        match self.read_avatar(address) {
            Err(error) if error.is_broken_file() => {
                self.start_again()?;
                Ok(None)
            }
            found => found,
        }
    }

    fn read_avatar(&self, address: &str) -> Result<Option<Kept>, StoreError> {
        let sql = "UPDATE avatar SET used = (SELECT max(used) + 1 FROM avatar) WHERE address = ?1
                   RETURNING bytes, again";
        let found = self.db.query_row(sql, [address], |row| {
            let again = DateTime::from_timestamp_millis(row.get(1)?).unwrap_or_default();
            Ok(Kept {
                bytes: row.get(0)?,
                again,
            })
        });
        Ok(found.optional()?)
    }

    /// A failure leaves the picture that was there. The ones that were used longest ago make room.
    pub(crate) fn put_avatar(&mut self, address: &str, new: &Kept) -> Result<(), StoreError> {
        let bytes = new.bytes.as_deref();
        // With the address, or those without a picture would never have to go.
        let size = (bytes.map_or(0, <[u8]>::len) + address.len()) as i64;
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = "INSERT INTO avatar (address, bytes, size, again, used)
                   VALUES (?1, ?2, ?3, ?4, (SELECT coalesce(max(used), 0) + 1 FROM avatar))
                   ON CONFLICT (address) DO UPDATE SET again = excluded.again,
                       used = excluded.used, bytes = coalesce(excluded.bytes, bytes),
                       size = iif(excluded.bytes IS NULL, size, excluded.size)";
        change.execute(
            sql,
            params![address, bytes, size, new.again.timestamp_millis()],
        )?;
        let sql = "DELETE FROM avatar WHERE address IN (SELECT address FROM
                       (SELECT address, sum(size) OVER (ORDER BY used DESC) AS total FROM avatar)
                       WHERE total > ?1)";
        change.execute(sql, [AVATAR_LIMIT])?;
        Ok(change.commit()?)
    }

    fn start_again(&mut self) -> Result<(), StoreError> {
        // Closes the file, because Windows doesn't delete one that is open.
        self.db = Connection::open_in_memory()?;
        self.db = start_again(&self.path, &self.key)?;
        Ok(())
    }

    fn read(&mut self, attachment: &str, thumbnail: bool) -> Result<Option<Vec<u8>>, StoreError> {
        let sql = "SELECT id, bytes FROM file JOIN content USING (id)
                   WHERE attachment = ?1 AND thumbnail = ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let found: Option<(i64, Vec<u8>)> = query
            .query_row(params![attachment, thumbnail], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((id, bytes)) = found else {
            return Ok(None);
        };
        let sql = "UPDATE file SET used = (SELECT max(used) + 1 FROM file)
                   WHERE id = ?1 AND used < (SELECT max(used) FROM file)";
        self.db.prepare_cached(sql)?.execute([id])?;
        Ok(Some(bytes))
    }

    fn write(&mut self, attachment: &str, thumbnail: bool, bytes: &[u8]) -> Result<(), StoreError> {
        if bytes.len() > LARGEST {
            return Ok(());
        }
        let size = bytes.len() as i64;
        let change = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forget = |id: i64| -> Result<(), StoreError> {
            change.execute("DELETE FROM file WHERE id = ?1", [id])?;
            change.execute("DELETE FROM content WHERE id = ?1", [id])?;
            Ok(())
        };
        let sql = "SELECT id FROM file WHERE attachment = ?1 AND thumbnail = ?2";
        let old = change.query_row(sql, params![attachment, thumbnail], |row| row.get(0));
        if let Some(old) = old.optional()? {
            forget(old)?;
        }
        let sql = "SELECT coalesce(sum(size), 0) FROM file";
        let mut total: i64 = change.query_row(sql, [], |row| row.get(0))?;
        while total + size > self.limit as i64 {
            let sql = "SELECT id, size FROM file ORDER BY used LIMIT 1";
            let oldest = change.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)));
            let Some((id, freed)): Option<(i64, i64)> = oldest.optional()? else {
                break;
            };
            forget(id)?;
            total -= freed;
        }
        let sql = "INSERT INTO file (attachment, thumbnail, size, used)
                   VALUES (?1, ?2, ?3, (SELECT coalesce(max(used), 0) + 1 FROM file))";
        change.execute(sql, params![attachment, thumbnail, size])?;
        let sql = "INSERT INTO content (id, bytes) VALUES (?1, ?2)";
        change.execute(sql, params![change.last_insert_rowid(), bytes])?;
        Ok(change.commit()?)
    }
}

/// Almost everything in it can be fetched again. An upload whose bytes are gone says so.
fn start_again(path: &Path, key: &DbKey) -> Result<Connection, StoreError> {
    delete_copy(path).map_err(|_| StoreError::WrongKey)?;
    connect(path, key)
}

fn connect(path: &Path, key: &DbKey) -> Result<Connection, StoreError> {
    let mut db = key.connect(path)?;
    // The first read is what tells whether the key fits.
    let layout = |db: &Connection| db.pragma_query_value(None, "user_version", |row| row.get(0));
    let _: i64 = layout(&db)?;
    // Without the limit, the log stays as large as the largest file that went through it.
    db.execute_batch("PRAGMA busy_timeout = 5000")?;
    keep_a_log(&db)?;
    db.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA journal_size_limit = 1000000;")?;
    let change = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match layout(&change)? {
        0 => {
            change.execute_batch(TABLES)?;
            change.execute_batch(OUTGOING)?;
            change.execute_batch(AVATARS)?;
            change.pragma_update(None, "user_version", LAYOUT)?;
        }
        found @ (1 | 2) => {
            if found == 1 {
                change.execute_batch(OUTGOING)?;
            }
            change.execute_batch(AVATARS)?;
            change.pragma_update(None, "user_version", LAYOUT)?;
        }
        LAYOUT => {}
        _ => return Err(StoreError::WrongKey),
    }
    change.commit()?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::{
        model::{Account, Credentials, Token},
        site::SiteUrl,
    };

    fn session(dir: &TempDir) -> Session {
        Session {
            credentials: Credentials {
                site: SiteUrl::parse("example").unwrap(),
                email: "sam@example.com".into(),
                token: Token::new("made-up"),
            },
            account: Account {
                account_id: "sam".into(),
                display_name: "Sam".into(),
            },
            db_path: dir.path().join("example.db"),
            db_key: DbKey::random().unwrap(),
        }
    }

    fn new_files() -> (TempDir, Files) {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::open(&session(&dir)).unwrap();
        (dir, files)
    }

    #[test]
    fn whole_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.csv");
        let names = || fs::read_dir(dir.path()).unwrap().count();
        let full = |out: &mut io::BufWriter<File>| {
            out.write_all(b"half")?;
            out.flush()?;
            Err(io::ErrorKind::StorageFull.into())
        };
        let error = write_whole(&path, full).unwrap_err();
        assert_eq!((error.kind(), names()), (io::ErrorKind::StorageFull, 0));
        write_whole(&path, |out| out.write_all(b"one")).unwrap();
        // What was there stays when the next one fails, and goes when it doesn't.
        write_whole(&path, full).unwrap_err();
        assert_eq!((fs::read(&path).unwrap(), names()), (b"one".into(), 1));
        write_whole(&path, |out| out.write_all(b"two")).unwrap();
        assert_eq!((fs::read(&path).unwrap(), names()), (b"two".into(), 1));
        assert!(write_whole(&dir.path().join("gone/a.csv"), |_| Ok(())).is_err());
    }

    #[test]
    fn safe_names() {
        let long = "x".repeat(300);
        let long_ending = format!("a.{long}");
        for (name, safe) in [
            ("Offer 12.pdf", "Offer 12.pdf"),
            ("Prijs €5 ± 顧客 👩‍👩‍👧.png", "Prijs €5 ± 顧客 👩‍👩‍👧.png"),
            (r"..\..\start.bat", "_.._start.bat"),
            ("a/b.png", "a_b.png"),
            ("C:x", "C_x"),
            ("x.pdf:evil.exe", "x.pdf_evil.exe"),
            ("CON.txt", "_CON.txt"),
            ("con", "_con"),
            ("Com1 .tar.gz", "_Com1 .tar.gz"),
            ("LPT¹.txt", "_LPT¹.txt"),
            ("CONTRACT.txt", "CONTRACT.txt"),
            ("desktop.ini", "_desktop.ini"),
            ("desktop.png", "desktop.png"),
            ("x.pdf.", "x.pdf"),
            ("x.pdf . .", "x.pdf"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            ("a\nb\0.txt", "ab.txt"),
            ("what?<*>|\".txt", "what______.txt"),
            ("", "file"),
            ("..", "file"),
            (" \u{202e}", "file"),
            (
                &format!("{long}.docx"),
                &format!("{}.docx", "x".repeat(145)),
            ),
            (&long, &"x".repeat(150)),
            // Shorter, it would be a program.
            (
                &format!("{}.exe{long}", "x".repeat(146)),
                &format!("{}_exe", "x".repeat(146)),
            ),
            (&long_ending, &format!("a.{}", "x".repeat(148))),
            // Cut between letters, and without a space in front of the ending.
            (
                &format!("{}.pdf", "顧".repeat(300)),
                &format!("{}.pdf", "顧".repeat(48)),
            ),
            (
                &format!("{} {long}.pdf", "x".repeat(145)),
                &format!("{}.pdf", "x".repeat(145)),
            ),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
            assert_eq!(safe_name(safe), safe, "again: {safe:?}");
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(safe), "x").unwrap();
            let files = fs::read_dir(dir.path()).unwrap();
            let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
            assert_eq!(names, [safe], "on disk");
        }
    }

    #[test]
    fn what_a_click_opens() {
        for name in [
            "a.png",
            "A.JPG",
            "b.pdf",
            "c.txt",
            "d.csv",
            "e.json",
            "f.docx",
            "g.xlsx",
            "h.pptx",
            "i.mp3",
            "j.mp4",
            "invoice.exe.pdf",
            "x.pdf.",
        ] {
            assert!(may_open(name), "{name}");
        }
        for name in [
            "a.exe",
            "b.bat",
            "c.lnk",
            "d.html",
            "e.svg",
            "f.docm",
            "invoice.pdf.exe",
            "README",
            "",
            ".pdf",
            "pdf",
            "invoice\u{202e}fdp.exe",
            "x.pdf:evil.exe",
            "x.exe .",
            "x.url",
            "x.pdf/x.scr",
        ] {
            assert!(!may_open(name), "{name}");
        }
    }

    #[test]
    fn files_stay_under_200_mb() {
        let (_dir, mut files) = new_files();
        assert_eq!(files.limit, 200 * 1024 * 1024);
        files.limit = 1000;
        for attachment in ["1", "2", "3"] {
            files.put(attachment, false, &[7; 300]).unwrap();
        }
        files.put("1", true, &[8; 50]).unwrap();
        // Used again, so 2 is now the one that was used longest ago.
        assert_eq!(files.get("1", false).unwrap(), Some(vec![7; 300]));
        files.put("4", false, &[9; 300]).unwrap();
        assert_eq!(files.get("2", false).unwrap(), None);
        for (attachment, thumbnail) in [("1", false), ("3", false), ("1", true), ("4", false)] {
            assert!(files.get(attachment, thumbnail).unwrap().is_some());
        }
        // The same one again takes no extra room.
        files.put("4", false, &[9; 300]).unwrap();
        assert!(files.get("1", false).unwrap().is_some());
        // What went away is gone from the file too.
        let sql = "SELECT count(*), sum(length(bytes)) FROM content";
        let read = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
        let kept: (i64, i64) = files.db.query_row(sql, [], read).unwrap();
        assert_eq!(kept, (4, 950));

        files.limit = LIMIT;
        files.put("5", false, &vec![0; LARGEST + 1]).unwrap();
        assert_eq!(files.get("5", false).unwrap(), None);
        assert!(files.get("1", false).unwrap().is_some());
    }

    #[test]
    fn files_with_layout_1() {
        let dir = tempfile::tempdir().unwrap();
        let session = session(&dir);
        let db = session.db_key.connect(&session.files_path()).unwrap();
        db.execute_batch(TABLES).unwrap();
        db.execute_batch(
            "INSERT INTO file VALUES (1, 'a', 0, 1, 1); INSERT INTO content VALUES (1, x'07');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(db);
        for _ in 0..2 {
            let mut files = Files::open(&session).unwrap();
            assert_eq!(files.get("a", false).unwrap(), Some(vec![7]));
            let id = files.keep(&[8]).unwrap();
            assert_eq!(files.kept(id).unwrap(), Some(vec![8]));
        }
        // An id never comes back for another file, also when the file database starts again.
        let mut files = Files::open(&session).unwrap();
        let old = files.keep(&[8]).unwrap();
        files.start_again().unwrap();
        assert_ne!(files.keep(&[9]).unwrap(), old);
        assert_eq!(files.kept(old).unwrap(), None);
    }

    #[test]
    fn opened_files_of_one_page() {
        let dir = tempfile::tempdir().unwrap();
        let open = |id: &str| write_opened(dir.path(), id, "a.txt", b"x").unwrap();
        let [one, other, jira] = ["wiki:1:att1:1", "wiki:12:att1:1", "1"].map(open);
        remove_opened(dir.path(), "wiki:1:");
        assert!(!one.exists());
        assert!(other.exists() && jira.exists());
    }

    #[test]
    fn avatars_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let session = session(&dir);
        let db = session.db_key.connect(&session.files_path()).unwrap();
        db.execute_batch(TABLES).unwrap();
        db.execute_batch(OUTGOING).unwrap();
        db.execute_batch("PRAGMA user_version = 2;").unwrap();
        drop(db);
        let day = |day: i64| DateTime::from_timestamp_millis(day * 86_400_000).unwrap();
        let kept = |bytes: Option<Vec<u8>>, at| Kept {
            bytes,
            again: day(at),
        };
        let mut files = Files::open(&session).unwrap();
        assert!(files.avatar("kim").unwrap().is_none());
        let first = kept(Some(vec![1]), 30);
        assert!(files.keep_avatar("kim", &first).unwrap() == first);
        drop(files);
        let mut files = Files::open(&session).unwrap();
        assert!(files.avatar("kim").unwrap() == Some(first));
        // A failure leaves the old one, and a new one replaces it.
        let failed = files.keep_avatar("kim", &kept(None, 31)).unwrap();
        assert!(failed == kept(Some(vec![1]), 31));
        let new = kept(Some(vec![2]), 61);
        assert!(files.keep_avatar("kim", &new).unwrap() == new);
        // Without any picture, it stays known that there is none.
        let none = kept(None, 1);
        assert!(files.keep_avatar("lee", &none).unwrap() == none);
        // Of 21 with 1 MB, the ones used longest ago make room.
        let large = kept(Some(vec![0; 1024 * 1024]), 30);
        for at in 0..19 {
            files.put_avatar(&at.to_string(), &large).unwrap();
        }
        assert!(files.avatar("0").unwrap().is_some());
        files.put_avatar("19", &large).unwrap();
        assert!(files.avatar("0").unwrap().is_some());
        for gone in ["kim", "lee", "1"] {
            assert!(files.avatar(gone).unwrap().is_none(), "{gone}");
        }
        assert!(files.avatar("2").unwrap().is_some());
    }

    #[test]
    fn files_are_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let session = session(&dir);
        let mut files = Files::open(&session).unwrap();
        let picture = b"made-up picture ".repeat(1000);
        files.put("10001", false, &picture).unwrap();
        for file in fs::read_dir(dir.path()).unwrap() {
            let bytes = fs::read(file.unwrap().path()).unwrap();
            assert!(!bytes.windows(15).any(|part| part == b"made-up picture"));
        }
        drop(files);
        let mut files = Files::open(&session).unwrap();
        assert_eq!(files.get("10001", false).unwrap(), Some(picture));
    }

    /// Everything in it can be fetched again, so nobody has to be asked.
    #[test]
    fn unreadable_files_start_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session(&dir);
        let mut files = Files::open(&session).unwrap();
        files.put("1", false, b"x").unwrap();
        drop(files);
        session.db_key = DbKey::random().unwrap();
        let mut files = Files::open(&session).unwrap();
        assert_eq!(files.get("1", false).unwrap(), None);
        files.put("1", false, b"y").unwrap();
        assert_eq!(files.get("1", false).unwrap().as_deref(), Some(&b"y"[..]));
    }

    #[test]
    fn damaged_files_start_again() {
        let dir = tempfile::tempdir().unwrap();
        let session = session(&dir);
        let damage = || {
            let mut files = Files::open(&session).unwrap();
            files.put("1", false, &[7; 100_000]).unwrap();
            drop(files);
            // Only the first page stays, so opening it works.
            let mut bytes = fs::read(session.files_path()).unwrap();
            bytes[4096..].fill(1);
            fs::write(session.files_path(), bytes).unwrap();
            Files::open(&session).unwrap()
        };
        let mut files = damage();
        assert_eq!(files.get("1", false).unwrap(), None);
        files.put("1", false, b"y").unwrap();
        assert_eq!(files.get("1", false).unwrap().as_deref(), Some(&b"y"[..]));
        drop(files);

        let mut files = damage();
        files.put("2", false, b"z").unwrap();
        assert_eq!(files.get("2", false).unwrap().as_deref(), Some(&b"z"[..]));
    }

    #[test]
    fn opens_inside_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_opened(dir.path(), "10001", r"..\..\start.pdf", b"x").unwrap();
        let folder = dir.path().join("opened").join("10001");
        assert_eq!(path, folder.join("_.._start.pdf"));
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        // It can still be open in another program.
        let again = write_opened(dir.path(), "10001", r"..\..\start.pdf", b"x").unwrap();
        assert_eq!(again, path);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        let other = write_opened(dir.path(), "../..", "a.txt", b"x").unwrap();
        assert!(other.starts_with(dir.path().join("opened")));

        assert_eq!(empty_opened(dir.path()).unwrap(), Vec::<String>::new());
        assert!(!dir.path().join("opened").exists());
        assert_eq!(empty_opened(dir.path()).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn saves_next_to_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.pdf", "a (1).pdf", "a (2).pdf"] {
            let path = save(dir.path(), "a.pdf", name.as_bytes()).unwrap();
            assert_eq!(path, dir.path().join(name));
        }
        assert_eq!(fs::read(dir.path().join("a.pdf")).unwrap(), b"a.pdf");
        save(dir.path(), "README", b"x").unwrap();
        let path = save(dir.path(), "README", b"x").unwrap();
        assert_eq!(path, dir.path().join("README (1)"));
    }

    #[cfg(windows)]
    #[test]
    fn marked_as_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            write_opened(dir.path(), "1", "a.docx", b"x").unwrap(),
            save(dir.path(), "a.docx", b"x").unwrap(),
        ] {
            let mut mark = path.into_os_string();
            mark.push(":Zone.Identifier");
            assert!(fs::read_to_string(mark).unwrap().contains("ZoneId=3"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_skipped() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let open = write_opened(dir.path(), "1", "a.pdf", b"x").unwrap();
        let closed = write_opened(dir.path(), "2", "b.pdf", b"x").unwrap();
        // As Word and Acrobat do: others may read it, and not delete it.
        let program = fs::File::options().read(true).share_mode(1).open(&open);
        assert_eq!(empty_opened(dir.path()).unwrap(), ["a.pdf"]);
        assert!(open.exists() && !closed.exists());
        // Otherwise someone can change it, and the next start throws that away.
        assert!(fs::metadata(&open).unwrap().permissions().readonly());
        drop(program);
        assert_eq!(empty_opened(dir.path()).unwrap(), Vec::<String>::new());
    }
}
