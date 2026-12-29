//! Signing in and out, the keychain and the data folder.

use std::{
    env,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    api::{ApiError, Client},
    files,
    model::{Account, Credentials, Token},
    site::SiteUrl,
    store::DbKey,
};

const SESSION_FILE: &str = "session.json";

/// Where secrets are kept. The app uses [`Keychain`].
pub trait Secrets: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, SecretsError>;
    fn set(&self, name: &str, value: &str) -> Result<(), SecretsError>;
    fn delete(&self, name: &str) -> Result<(), SecretsError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the keychain can't be used")]
pub struct SecretsError;

/// What this Jirst is called, for people and for the system. One that someone built has a name of
/// its own, and with it a folder and a place in the keychain. So it never touches the data of the
/// installed one.
pub const NAME: &str = match option_env!("JIRST_RELEASE") {
    Some(_) => "Jirst",
    None => "Jirst Dev",
};

/// The keychain of the system: Credential Manager, Keychain or Secret Service.
pub struct Keychain;

impl Keychain {
    fn entry(name: &str) -> Result<keyring::Entry, SecretsError> {
        keyring::Entry::new(NAME, name).map_err(|_| SecretsError)
    }
}

impl Secrets for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>, SecretsError> {
        match Keychain::entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(SecretsError),
        }
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretsError> {
        let entry = Keychain::entry(name)?;
        entry.set_password(value).map_err(|_| SecretsError)
    }

    fn delete(&self, name: &str) -> Result<(), SecretsError> {
        match Keychain::entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(SecretsError),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("Jirst can't reach this computer's keychain, so it can't store your sign-in safely.")]
    NoKeychain,
    #[error("Jirst can't use its folder: {0}")]
    Folder(#[from] io::Error),
    /// Another program has this attachment open.
    #[error("Close {0} first.")]
    InUse(String),
}

impl From<SecretsError> for SessionError {
    fn from(_: SecretsError) -> SessionError {
        SessionError::NoKeychain
    }
}

/// Everything needed to open the local copy and sync it.
#[derive(Clone, Debug)]
pub struct Session {
    pub credentials: Credentials,
    pub account: Account,
    pub db_path: PathBuf,
    pub db_key: DbKey,
}

impl Session {
    /// The local copy of Confluence.
    pub fn wiki_path(&self) -> PathBuf {
        self.next_to_copy("-wiki.db")
    }

    /// Where [`Files`](crate::files::Files) keeps attachments.
    pub(crate) fn files_path(&self) -> PathBuf {
        self.next_to_copy("-files.db")
    }

    fn next_to_copy(&self, end: &str) -> PathBuf {
        let mut name = self.db_path.file_stem().unwrap_or_default().to_owned();
        name.push(end);
        self.db_path.with_file_name(name)
    }

    /// Deletes everything of this account that is encrypted with its key: both local copies and
    /// the attachments.
    pub fn delete_copies(&self) -> io::Result<()> {
        delete_with_old(&self.files_path())?;
        delete_with_old(&self.wiki_path())?;
        delete_with_old(&self.db_path)
    }
}

/// What `session.json` holds. No secrets.
#[derive(Serialize, Deserialize)]
struct SessionFile {
    site: String,
    email: String,
    account_id: String,
    display_name: String,
}

/// The folder Jirst keeps its files in. `JIRST_DIR` points to another one, for trying things out.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("JIRST_DIR") {
        return Some(dir.into());
    }
    Some(dirs::data_local_dir()?.join(NAME))
}

/// Held while Jirst runs, so it can't run twice on the same folder.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("Jirst is already running.")]
    AlreadyRunning,
    #[error("Jirst can't use its folder: {0}")]
    Folder(#[from] io::Error),
}

pub fn lock(dir: &Path) -> Result<Lock, LockError> {
    fs::create_dir_all(dir)?;
    let file = File::create(dir.join("jirst.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock { _file: file }),
        Err(TryLockError::WouldBlock) => Err(LockError::AlreadyRunning),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Checks the token with Jira and remembers the sign-in. Nothing is stored when it fails.
/// Signing in again to the same account keeps its local copy.
pub fn sign_in(
    dir: &Path,
    secrets: &dyn Secrets,
    client: &Client,
    credentials: Credentials,
) -> Result<Session, SessionError> {
    let account = client.myself()?;
    remember(dir, secrets, credentials, account)
}

/// Stores a sign-in that Jira accepted.
pub fn remember(
    dir: &Path,
    secrets: &dyn Secrets,
    credentials: Credentials,
    account: Account,
) -> Result<Session, SessionError> {
    let db_path = db_path(dir, &credentials.site, &account.account_id);
    let (token_name, key_name) = secret_names(&credentials.site, &account.account_id);

    let stored_key = secrets
        .get(&key_name)?
        .and_then(|hex| DbKey::from_hex(&hex));
    let is_key_lost = stored_key.is_none();
    let db_key = match stored_key {
        Some(key) => key,
        None => DbKey::random().map_err(io::Error::other)?,
    };
    let session = Session {
        credentials,
        account,
        db_path,
        db_key,
    };
    if is_key_lost {
        // Nothing can ever read them again. Before the new key is stored, so that this happens
        // again after a file that was in use.
        session.delete_copies()?;
        secrets.set(&key_name, &session.db_key.to_hex())?;
    }
    let (credentials, account) = (&session.credentials, &session.account);
    secrets.set(&token_name, credentials.token.secret())?;

    let file = SessionFile {
        site: credentials.site.to_string(),
        email: credentials.email.clone(),
        account_id: account.account_id.clone(),
        display_name: account.display_name.clone(),
    };
    fs::create_dir_all(dir)?;
    let new = dir.join("session.json.new");
    fs::write(
        &new,
        serde_json::to_vec_pretty(&file).map_err(io::Error::from)?,
    )?;
    fs::rename(new, dir.join(SESSION_FILE))?;
    Ok(session)
}

/// The stored sign-in, or `None` when someone has to sign in first.
pub fn resume(dir: &Path, secrets: &dyn Secrets) -> Result<Option<Session>, SessionError> {
    let file = match fs::read(dir.join(SESSION_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Ok(file) = serde_json::from_slice::<SessionFile>(&file) else {
        return Ok(None);
    };
    let Ok(site) = SiteUrl::parse(&file.site) else {
        return Ok(None);
    };
    let (token_name, key_name) = secret_names(&site, &file.account_id);
    let token = secrets.get(&token_name)?;
    let key = secrets.get(&key_name)?;
    let (Some(token), Some(db_key)) = (token, key.and_then(|hex| DbKey::from_hex(&hex))) else {
        return Ok(None);
    };
    Ok(Some(Session {
        db_path: db_path(dir, &site, &file.account_id),
        db_key,
        credentials: Credentials {
            site,
            email: file.email,
            token: Token::new(token),
        },
        account: Account {
            account_id: file.account_id,
            display_name: file.display_name,
        },
    }))
}

/// Deletes the local copies, the attachments and the sign-in. Close every `Store` and `Files` first.
pub fn sign_out(dir: &Path, secrets: &dyn Secrets, session: Session) -> Result<(), SessionError> {
    // First, because only this can fail on what someone has open, and then nothing is lost yet.
    if let Some(name) = files::empty_opened(dir)?.into_iter().next() {
        return Err(SessionError::InUse(name));
    }
    session.delete_copies()?;
    let site = &session.credentials.site;
    let (token_name, key_name) = secret_names(site, &session.account.account_id);
    secrets.delete(&token_name)?;
    secrets.delete(&key_name)?;
    // Last, because without it nobody knows which secrets are left.
    delete_file(&dir.join(SESSION_FILE))?;
    Ok(())
}

/// Deletes one encrypted file, so it can be made again. What it was before an update stays, because
/// edits that Jira doesn't have can be in there.
pub fn delete_copy(db_path: &Path) -> io::Result<()> {
    delete_ending(db_path, &["", "-wal", "-shm"])
}

pub(crate) fn delete_with_old(db_path: &Path) -> io::Result<()> {
    delete_copy(db_path)?;
    delete_ending(db_path, &[crate::store::OLD_LAYOUT])
}

fn delete_ending(db_path: &Path, suffixes: &[&str]) -> io::Result<()> {
    for suffix in suffixes {
        let mut path = db_path.as_os_str().to_owned();
        path.push(suffix);
        delete_file(Path::new(&path))?;
    }
    Ok(())
}

fn delete_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn db_path(dir: &Path, site: &SiteUrl, account_id: &str) -> PathBuf {
    // Account ids hold a colon, which Windows doesn't allow in file names.
    let name = format!("{}-{account_id}.db", site.host());
    dir.join(name.replace(
        |c: char| !c.is_ascii_alphanumeric() && !"-._".contains(c),
        "_",
    ))
}

fn secret_names(site: &SiteUrl, account_id: &str) -> (String, String) {
    let account = format!("{}/{account_id}", site.host());
    (format!("{account}/token"), format!("{account}/db-key"))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use super::*;
    use crate::{
        fake_jira::{ACCOUNT_ID, FakeJira},
        files::Files,
        store::Store,
        sync::{SyncHandle, Syncer},
        wiki,
    };

    #[derive(Default)]
    struct Memory {
        secrets: Mutex<HashMap<String, String>>,
        broken: bool,
    }

    impl Memory {
        fn check(&self) -> Result<(), SecretsError> {
            if self.broken {
                Err(SecretsError)
            } else {
                Ok(())
            }
        }
    }

    impl Secrets for Memory {
        fn get(&self, name: &str) -> Result<Option<String>, SecretsError> {
            self.check()?;
            Ok(self.secrets.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> Result<(), SecretsError> {
            self.check()?;
            self.secrets
                .lock()
                .unwrap()
                .insert(name.into(), value.into());
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<(), SecretsError> {
            self.check()?;
            self.secrets.lock().unwrap().remove(name);
            Ok(())
        }
    }

    fn files(dir: &Path) -> Vec<String> {
        let files = fs::read_dir(dir).unwrap();
        files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    /// Signs in on the fake. `resume` only accepts real sites, so tests that use it
    /// sign in with a real address and the fake's client.
    fn sign_in_to(fake: &FakeJira, dir: &Path, secrets: &Memory, token: &str) -> Session {
        let credentials = Credentials {
            site: SiteUrl::parse("example").unwrap(),
            email: "sam@example.com".into(),
            token: Token::new(token),
        };
        sign_in(dir, secrets, &fake.client(), credentials).unwrap()
    }

    #[test]
    fn sign_in_checks_the_token_first() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        fake.set_token_valid(false);
        let error = sign_in(dir.path(), &secrets, &fake.client(), fake.credentials());
        assert!(matches!(error, Err(SessionError::Api(ApiError::SignIn))));
        assert_eq!(files(dir.path()), Vec::<String>::new());
        assert!(secrets.secrets.lock().unwrap().is_empty());
    }

    #[test]
    fn resumes_after_signing_in() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        assert!(resume(dir.path(), &secrets).unwrap().is_none());
        let session = sign_in_to(&fake, dir.path(), &secrets, "one");
        let again = resume(dir.path(), &secrets).unwrap().unwrap();
        assert_eq!(again.credentials, session.credentials);
        assert_eq!(again.account.account_id, ACCOUNT_ID);
        assert_eq!(
            (again.db_path, again.db_key),
            (session.db_path, session.db_key)
        );
        let file = fs::read_to_string(dir.path().join(SESSION_FILE)).unwrap();
        assert!(!file.contains("one"));
    }

    #[test]
    fn signing_in_again_keeps_the_copy() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        let first = sign_in_to(&fake, dir.path(), &secrets, "one");
        let mut store = Store::open(&first.db_path, &first.db_key).unwrap();
        store.set_setting("kept", "yes").unwrap();
        drop(store);

        let second = sign_in_to(&fake, dir.path(), &secrets, "two");
        assert_eq!(second.db_key, first.db_key);
        let store = Store::open(&second.db_path, &second.db_key).unwrap();
        assert_eq!(store.setting("kept").unwrap().as_deref(), Some("yes"));
        let token = resume(dir.path(), &secrets)
            .unwrap()
            .unwrap()
            .credentials
            .token;
        assert_eq!(token, Token::new("two"));
    }

    #[test]
    fn sign_out_deletes_both() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        let session = sign_in_to(&fake, dir.path(), &secrets, "one");
        drop(Store::open(&session.db_path, &session.db_key).unwrap());
        drop(wiki::Store::open(&session.wiki_path(), &session.db_key).unwrap());
        let mut kept = Files::open(&session).unwrap();
        kept.put("1", false, b"x").unwrap();
        drop(kept);
        assert!(session.wiki_path().exists());
        files::write_opened(dir.path(), "1", "a.pdf", b"x").unwrap();
        // As if the app was killed while syncing.
        for copy in [session.db_path.clone(), session.wiki_path()] {
            for end in ["-wal", "-shm"] {
                let mut left = copy.clone().into_os_string();
                left.push(end);
                fs::write(left, "left over").unwrap();
            }
        }

        sign_out(dir.path(), &secrets, session).unwrap();
        assert_eq!(files(dir.path()), Vec::<String>::new());
        assert!(secrets.secrets.lock().unwrap().is_empty());
    }

    #[test]
    fn a_lost_key_takes_both_copies() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        let first = sign_in_to(&fake, dir.path(), &secrets, "one");
        drop(Store::open(&first.db_path, &first.db_key).unwrap());
        drop(wiki::Store::open(&first.wiki_path(), &first.db_key).unwrap());
        secrets.secrets.lock().unwrap().clear();
        let second = sign_in_to(&fake, dir.path(), &secrets, "one");
        assert!(!second.db_path.exists() && !second.wiki_path().exists());
        Store::open(&second.db_path, &second.db_key).unwrap();
        wiki::Store::open(&second.wiki_path(), &second.db_key).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn sign_out_waits_for_an_open_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        let session = sign_in_to(&fake, dir.path(), &secrets, "one");
        drop(Store::open(&session.db_path, &session.db_key).unwrap());
        let path = files::write_opened(dir.path(), "1", "invoice.pdf", b"x").unwrap();
        let program = File::options().read(true).share_mode(1).open(path).unwrap();
        let error = sign_out(dir.path(), &secrets, session.clone()).unwrap_err();
        assert_eq!(error.to_string(), "Close invoice.pdf first.");
        assert!(session.db_path.exists());
        assert!(resume(dir.path(), &secrets).unwrap().is_some());
        drop(program);
        sign_out(dir.path(), &secrets, session).unwrap();
        assert_eq!(files(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn second_start_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("new");
        let first = lock(&folder).unwrap();
        assert!(matches!(lock(&folder), Err(LockError::AlreadyRunning)));
        drop(first);
        lock(&folder).unwrap();
    }

    #[test]
    fn signs_out_while_sync_was_running() {
        let (fake, dir, secrets) = (
            FakeJira::start(),
            tempfile::tempdir().unwrap(),
            Memory::default(),
        );
        let session = sign_in_to(&fake, dir.path(), &secrets, "one");
        let store = Store::open(&session.db_path, &session.db_key).unwrap();
        let (sender, events) = async_channel::unbounded();
        let syncer = Syncer::new(fake.client(), store, session.account.clone(), sender);
        let sync = SyncHandle::start(syncer);
        events.recv_blocking().unwrap();
        sync.stop();
        sign_out(dir.path(), &secrets, session).unwrap();
        assert_eq!(files(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn sign_out_that_fails_can_be_repeated() {
        let (fake, dir) = (FakeJira::start(), tempfile::tempdir().unwrap());
        let mut secrets = Memory::default();
        let session = sign_in_to(&fake, dir.path(), &secrets, "one");
        secrets.broken = true;
        assert!(sign_out(dir.path(), &secrets, session.clone()).is_err());
        secrets.broken = false;
        assert!(resume(dir.path(), &secrets).unwrap().is_some());
        sign_out(dir.path(), &secrets, session).unwrap();
        assert_eq!(files(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn no_keychain_stores_nothing() {
        let (fake, dir) = (FakeJira::start(), tempfile::tempdir().unwrap());
        let secrets = Memory {
            broken: true,
            ..Memory::default()
        };
        let error = sign_in(dir.path(), &secrets, &fake.client(), fake.credentials());
        assert!(matches!(error, Err(SessionError::NoKeychain)));
        assert_eq!(files(dir.path()), Vec::<String>::new());
    }
}
