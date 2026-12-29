//! New versions of Jirst: looks for one, downloads it, and puts it in the place of this one.
//!
//! `latest.json` of the newest release names the files with their SHA-256, and is signed with a key
//! that only the release workflow has. Nothing is opened or run before both fit.
//!
//! An update goes in at the start of Jirst, before anything opens the local copy.

#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    env, fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    str::FromStr,
    time::Duration,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ureq::Agent;

const RELEASES: &str = "https://github.com/JorrinKievit/jirst/releases";
/// The other half is a secret of the release workflow, and the owner has a copy.
const KEY: &str = "b9lRX4TsMPGHG8yEErf3jPkJwQaBgBLXE+7ih9rU7Bo=";
/// What this computer downloads. The README links to these names too.
#[cfg(target_os = "macos")]
const FILE: &str = "Jirst-mac-arm64.zip";
#[cfg(windows)]
const FILE: &str = "Jirst-windows-x64-setup.exe";
#[cfg(not(any(target_os = "macos", windows)))]
const FILE: &str = "Jirst-linux-x64.AppImage";

const FEED: &str = "latest.json";
/// The version that Jirst already tried to put in place.
const TRIED: &str = "tried";
/// More than any release will be, so that a wrong answer can't fill the disk.
const MAX_FEED: u64 = 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Version {
        Version([major, minor, patch])
    }

    /// That of this Jirst.
    pub fn this() -> Version {
        env!("CARGO_PKG_VERSION").parse().unwrap_or(Version([0; 3]))
    }
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Version, ()> {
        let parts: Vec<u32> = text
            .split('.')
            .map(|it| it.parse().map_err(|_| ()))
            .collect::<Result<_, _>>()?;
        parts.try_into().map(Version).map_err(|_| ())
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("Jirst can't reach GitHub.")]
    NoConnection,
    #[error("GitHub gave an unexpected answer.")]
    Answer,
    #[error("The update isn't from Jirst, or it was damaged on the way. It was deleted.")]
    NotOurs,
    #[error("Jirst can't change the folder that it is in: {0}")]
    Place(io::Error),
    #[error("Jirst can't save the update: {0}")]
    Disk(io::Error),
}

#[derive(Deserialize)]
struct Envelope {
    /// The JSON of a [`Release`] as text, because that is what the signature is about.
    signed: String,
    signature: String,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    /// The part of `WHATS_NEW.md` about this version.
    notes: String,
    files: HashMap<String, Listed>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Listed {
    size: u64,
    sha256: String,
}

/// A newer version, with a signature that fits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: Version,
    pub notes: String,
    file: Listed,
    /// All of `latest.json`, to check it again at the next start.
    feed: String,
}

impl Update {
    /// For tests of the app. It has no file, so it never goes in.
    #[doc(hidden)]
    pub fn made_up(version: Version, notes: &str) -> Update {
        let file = Listed {
            size: 0,
            sha256: String::new(),
        };
        Update {
            version,
            notes: notes.into(),
            file,
            feed: String::new(),
        }
    }
}

/// Where this Jirst is, to put another one there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place(pub PathBuf);

impl Place {
    /// `None` when this isn't a Jirst that someone installed.
    pub fn of_this() -> Option<Place> {
        if cfg!(windows) {
            return env::current_exe().ok().map(Place);
        }
        if cfg!(target_os = "macos") {
            let program = env::current_exe().ok()?;
            // Jirst.app/Contents/MacOS/jirst
            let app = program.ancestors().nth(3)?;
            return (app.extension()? == "app").then(|| Place(app.into()));
        }
        // Jirst taken out of its AppImage can be started by another one, such as that of an editor.
        let inside = fs::canonicalize(env::var_os("APPDIR")?).ok()?;
        let program = env::current_exe().ok()?;
        let place = env::var_os("APPIMAGE")?;
        program.starts_with(inside).then(|| Place(place.into()))
    }

    /// Whether another program can go in the place of this one.
    pub fn can_change(&self) -> Result<(), UpdateError> {
        // The installer finds its own place on Windows.
        if cfg!(windows) {
            return Ok(());
        }
        let folder = self.0.parent().unwrap_or(Path::new("/"));
        let probe = folder.join(".jirst-can-write");
        File::create(&probe).map_err(UpdateError::Place)?;
        fs::remove_file(&probe).map_err(UpdateError::Place)
    }
}

/// Looks for new versions, and keeps the one it downloaded.
#[derive(Clone)]
pub struct Updates {
    releases: String,
    key: Vec<u8>,
    now: Version,
    /// Only for updates. Jirst empties it.
    dir: PathBuf,
    agent: Agent,
}

impl Updates {
    /// `None` in a Jirst that the release workflow didn't make. `dir` is the folder of Jirst.
    pub fn of_release(dir: &Path) -> Option<Updates> {
        option_env!("JIRST_RELEASE")?;
        Updates::of_any(dir)
    }

    /// Also in a Jirst that someone built, to look for a newer version. That one can't install it.
    pub fn of_any(dir: &Path) -> Option<Updates> {
        let key = BASE64_STANDARD.decode(KEY).ok()?;
        // To try an update before it is published. The signature has to fit there too.
        let releases = env::var("JIRST_RELEASES").unwrap_or_else(|_| RELEASES.into());
        Some(Updates::new(releases, key, Version::this(), dir))
    }

    fn new(releases: String, key: Vec<u8>, now: Version, dir: &Path) -> Updates {
        let agent = Agent::config_builder()
            .https_only(releases.starts_with("https:"))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            // For the whole file on a slow connection.
            .timeout_global(Some(Duration::from_secs(60 * 60)))
            .user_agent(concat!("Jirst/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Updates {
            releases,
            key,
            now,
            dir: dir.join("updates"),
            agent,
        }
    }

    fn get(&self, address: &str) -> Result<ureq::Body, UpdateError> {
        match self.agent.get(address).call() {
            Ok(answer) => Ok(answer.into_body()),
            // GitHub has a problem, or got too many questions. That passes.
            Err(ureq::Error::StatusCode(429 | 500..)) => Err(UpdateError::NoConnection),
            Err(ureq::Error::StatusCode(_)) => Err(UpdateError::Answer),
            Err(_) => Err(UpdateError::NoConnection),
        }
    }

    /// The newest version, when it is newer than this one.
    pub fn check(&self) -> Result<Option<Update>, UpdateError> {
        let address = format!("{}/latest/download/{FEED}", self.releases);
        let mut feed = String::new();
        self.get(&address)?
            .into_reader()
            .take(MAX_FEED)
            .read_to_string(&mut feed)
            .map_err(|_| UpdateError::NoConnection)?;
        self.read(feed)
    }

    fn read(&self, feed: String) -> Result<Option<Update>, UpdateError> {
        let envelope: Envelope = serde_json::from_str(&feed).map_err(|_| UpdateError::Answer)?;
        let signature = BASE64_STANDARD.decode(&envelope.signature);
        let signature = signature.map_err(|_| UpdateError::NotOurs)?;
        UnparsedPublicKey::new(&ED25519, &self.key)
            .verify(envelope.signed.as_bytes(), &signature)
            .map_err(|_| UpdateError::NotOurs)?;
        let mut release: Release =
            serde_json::from_str(&envelope.signed).map_err(|_| UpdateError::Answer)?;
        let version = release.version.parse().map_err(|()| UpdateError::Answer)?;
        if version <= self.now {
            return Ok(None);
        }
        // A release without a file for this system has nothing for this person.
        Ok(release.files.remove(FILE).map(|file| Update {
            version,
            notes: release.notes,
            file,
            feed,
        }))
    }

    /// Downloads it and keeps it for the next start.
    pub fn download(&self, update: &Update) -> Result<(), UpdateError> {
        if self.fits(update) && self.pending().is_some_and(|it| it == *update) {
            return Ok(());
        }
        self.clear();
        let done = self.fetch(update);
        if done.is_err() {
            self.clear();
        }
        done
    }

    fn fetch(&self, update: &Update) -> Result<(), UpdateError> {
        fs::create_dir_all(&self.dir).map_err(UpdateError::Disk)?;
        let address = format!("{}/download/v{}/{FILE}", self.releases, update.version);
        let limit = update.file.size.min(MAX_FILE);
        let mut from = self.get(&address)?.into_reader().take(limit + 1);
        let mut to = File::create(self.dir.join(FILE)).map_err(UpdateError::Disk)?;
        let mut part = vec![0; 64 * 1024];
        loop {
            let count = from
                .read(&mut part)
                .map_err(|_| UpdateError::NoConnection)?;
            if count == 0 {
                break;
            }
            to.write_all(&part[..count]).map_err(UpdateError::Disk)?;
        }
        to.sync_all().map_err(UpdateError::Disk)?;
        drop(to);
        if !self.fits(update) {
            return Err(UpdateError::NotOurs);
        }
        // Last, because with this one it counts as downloaded.
        fs::write(self.dir.join(FEED), &update.feed).map_err(UpdateError::Disk)
    }

    /// Whether the file on the disk is the one that was signed.
    fn fits(&self, update: &Update) -> bool {
        let hash = || {
            let mut file = File::open(self.dir.join(FILE))?;
            let mut hash = Sha256::new();
            let mut part = vec![0; 64 * 1024];
            loop {
                match file.read(&mut part)? {
                    0 => break,
                    count => hash.update(&part[..count]),
                }
            }
            io::Result::Ok(hash.finalize())
        };
        let hash = hash().map(|it| it.iter().map(|it| format!("{it:02x}")).collect::<String>());
        hash.is_ok_and(|it| it.eq_ignore_ascii_case(&update.file.sha256))
    }

    /// The update that waits for the next start. Without a look at the file itself.
    pub fn pending(&self) -> Option<Update> {
        let feed = fs::read_to_string(self.dir.join(FEED)).ok()?;
        self.read(feed).ok()?
    }

    /// Whether Jirst already tried to put this one in place, and is still the old one.
    pub fn was_tried(&self, update: &Update) -> bool {
        let tried = fs::read_to_string(self.dir.join(TRIED));
        tried.is_ok_and(|it| it == update.version.to_string())
    }

    /// Has the next start try it again.
    pub fn try_again(&self) {
        let _ = fs::remove_file(self.dir.join(TRIED));
    }

    /// Puts the update that waits in place. Call it before anything of Jirst is opened, while
    /// holding its lock. `Ok(true)` means that the new Jirst is starting and this one has to end.
    pub fn install(&self, place: &Place) -> Result<bool, UpdateError> {
        let Some(update) = self.pending() else {
            // Nothing, or it is in: this is the new one.
            self.clear();
            return Ok(false);
        };
        if self.was_tried(&update) {
            return Ok(false);
        }
        if !self.fits(&update) {
            self.clear();
            return Err(UpdateError::NotOurs);
        }
        // Before, so that an update that stops Jirst doesn't do so at every start.
        fs::write(self.dir.join(TRIED), update.version.to_string()).map_err(UpdateError::Disk)?;
        replace(&self.dir.join(FILE), place)?;
        Ok(true)
    }

    fn clear(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Without questions, and with its own window that shows how far it is. It waits until this Jirst
/// has ended, and starts the new one.
#[cfg(windows)]
fn replace(file: &Path, _: &Place) -> Result<(), UpdateError> {
    let mut setup = Command::new(file);
    setup.args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATE=1"]);
    setup.spawn().map(drop).map_err(UpdateError::Place)
}

#[cfg(target_os = "macos")]
fn replace(file: &Path, place: &Place) -> Result<(), UpdateError> {
    place.can_change()?;
    let folder = place.0.parent().unwrap_or(Path::new("/"));
    // Next to it, because only then is a rename one step.
    let fresh = folder.join(".Jirst-new");
    let _ = fs::remove_dir_all(&fresh);
    let unpacked = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .args([file, &fresh])
        .status()
        .map_err(UpdateError::Place)?;
    let app = fresh.join("Jirst.app");
    let done = if unpacked.success() && app.join("Contents/MacOS/jirst").is_file() {
        // On the disk first, for when the power goes.
        rustix::fs::sync();
        swap(&app, &place.0).map_err(UpdateError::Place)
    } else {
        Err(UpdateError::NotOurs)
    };
    // The old one is in there now.
    let _ = fs::remove_dir_all(&fresh);
    done?;
    start(Command::new("/usr/bin/open").arg("-n").arg(&place.0))
}

/// Has them change places in one step, so there is always a Jirst.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn swap(fresh: &Path, place: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    Ok(renameat_with(
        CWD,
        fresh,
        CWD,
        place,
        RenameFlags::EXCHANGE,
    )?)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn replace(file: &Path, place: &Place) -> Result<(), UpdateError> {
    use std::os::unix::fs::PermissionsExt;

    place.can_change()?;
    // Next to it, because only then is the rename one step.
    let fresh = place.0.with_extension("new");
    let put = || {
        fs::copy(file, &fresh)?;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o755))?;
        // Otherwise a power cut can leave half a program.
        File::open(&fresh)?.sync_all()?;
        fs::rename(&fresh, &place.0)
    };
    put().map_err(|error| {
        let _ = fs::remove_file(&fresh);
        UpdateError::Place(error)
    })?;
    start(&mut Command::new(&place.0))
}

/// The new one is there already, so when it doesn't start by itself someone can start it.
#[cfg(not(windows))]
fn start(command: &mut Command) -> Result<(), UpdateError> {
    command.spawn().map(drop).map_err(UpdateError::Place)
}
