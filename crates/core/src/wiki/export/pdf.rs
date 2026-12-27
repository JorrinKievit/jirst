//! Pages as a PDF. Edge or Chrome prints the HTML, without a window and without the network.

use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

use url::Url;

use super::{
    Pack, Report, Saver, Set,
    html::{For, one_file},
    in_folder,
};
use crate::files;

#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    #[error("Install Edge or Chrome, or export HTML and print it")]
    NoBrowser,
    #[error("Making the PDF took too long. Try fewer pages.")]
    TooLong,
    #[error("The browser couldn't make the PDF. Export HTML and print it instead.")]
    Browser,
    #[error("Stopped")]
    Stopped,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// What the names of the temporary folders start with.
const FOLDER: &str = "jirst-pdf-";
const PRINTED: &str = "printed.pdf";

/// All pages in one PDF at `to`, which only gets its name when it is whole. `browser` is that of
/// [`find_browser`].
pub fn pdf(
    pack: &Pack,
    to: &Path,
    browser: Option<&Path>,
    stop: &AtomicBool,
) -> Result<Report, PdfError> {
    let limit = Duration::from_secs(60 + pack.pages.len() as u64);
    pdf_within(pack, to, browser, stop, limit)
}

pub(super) fn pdf_within(
    pack: &Pack,
    to: &Path,
    browser: Option<&Path>,
    stop: &AtomicBool,
    limit: Duration,
) -> Result<Report, PdfError> {
    let browser = browser.ok_or(PdfError::NoBrowser)?;
    clean_up();
    let folder = Folder::new()?;
    let set = Set::new(pack, "html");
    let mut write = in_folder(&folder.0);
    let mut put = |name: &str, bytes: &[u8]| match stop.load(Ordering::Relaxed) {
        true => Err(io::ErrorKind::Interrupted.into()),
        false => write(name, bytes),
    };
    let mut saver = Saver::new(Some(&mut put));
    let written = one_file(&set, For::Paper, &mut saver);
    let written = written.and_then(|text| saver.write("pages.html", &text));
    if stop.load(Ordering::Relaxed) {
        return Err(PdfError::Stopped);
    }
    written?;
    print(browser, &folder.0, stop, limit)?;
    let mut printed = fs::File::open(folder.0.join(PRINTED)).map_err(|_| PdfError::Browser)?;
    files::write_whole(to, |out| io::copy(&mut printed, out).map(drop))?;
    Ok(set.report.into_inner())
}

/// Prints `pages.html` in this folder.
fn print(
    browser: &Path,
    folder: &Path,
    stop: &AtomicBool,
    limit: Duration,
) -> Result<(), PdfError> {
    let option = |name: &str, path: PathBuf| {
        let mut option = OsString::from(name);
        option.push(path);
        option
    };
    let pages = Url::from_file_path(folder.join("pages.html")).map_err(|()| PdfError::Browser)?;
    let mut command = Command::new(browser);
    command
        .args(["--headless", "--no-first-run", "--no-default-browser-check"])
        .args(["--disable-extensions", "--disable-sync"])
        .args(["--disable-background-networking", "--no-pdf-header-footer"])
        .arg(option("--user-data-dir=", folder.join("profile")))
        .arg(option("--print-to-pdf=", folder.join(PRINTED)))
        .arg(pages.as_str())
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    in_a_group(&mut command);
    let mut running = Running(command.spawn().map_err(|_| PdfError::Browser)?);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = running.0.try_wait()? {
            break status;
        }
        if stop.load(Ordering::Relaxed) {
            return Err(PdfError::Stopped);
        }
        if start.elapsed() > limit {
            return Err(PdfError::TooLong);
        }
        thread::sleep(Duration::from_millis(50));
    };
    // It writes errors to its log also when it worked, so only these two count.
    let is_pdf = || {
        let mut start = [0; 5];
        let mut file = fs::File::open(folder.join(PRINTED))?;
        io::Read::read_exact(&mut file, &mut start)?;
        Ok::<_, io::Error>(&start == b"%PDF-")
    };
    match status.success() && is_pdf().unwrap_or(false) {
        true => Ok(()),
        false => Err(PdfError::Browser),
    }
}

/// The browser, and all that it started. They stop when this goes.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        stop_group(&mut self.0);
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(windows)]
fn in_a_group(command: &mut Command) {
    use std::os::windows::process::CommandExt;

    const NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(NO_WINDOW);
}

/// Windows finds the others only while the first one still runs. After a normal end they stop by
/// themselves.
#[cfg(windows)]
fn stop_group(browser: &mut Child) {
    if matches!(browser.try_wait(), Ok(None)) {
        let system = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut command = Command::new(Path::new(&system).join(r"System32\taskkill.exe"));
        command.args(["/T", "/F", "/PID", &browser.id().to_string()]);
        run_quietly(command);
    }
}

#[cfg(unix)]
fn in_a_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(unix)]
fn stop_group(browser: &mut Child) {
    let mut command = Command::new("/bin/kill");
    command.args(["-KILL", "--", &format!("-{}", browser.id())]);
    run_quietly(command);
}

fn run_quietly(mut command: Command) {
    in_a_group(&mut command);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let _ = command.stdin(Stdio::null()).status();
}

/// A folder that only this person can read, which goes away with all that is in it. The pages in it
/// can be restricted.
struct Folder(PathBuf);

impl Folder {
    fn new() -> io::Result<Folder> {
        let random = getrandom::u64().map_err(io::Error::other)?;
        let path = env::temp_dir().join(format!("{FOLDER}{random:016x}"));
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(&path)?;
        // On Windows the temporary folder is that of this person alone.
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The last parts of the browser can hold a file for a moment after it ended.
        for _ in 0..50 {
            match fs::remove_dir_all(&self.0) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    thread::sleep(Duration::from_millis(100));
                }
                _ => return,
            }
        }
    }
}

/// Deletes what an export left behind when the computer or Jirst stopped in the middle of it. Call
/// it at the start too.
pub fn clean_up() {
    // Longer than any export runs, because another Jirst can be busy with one.
    const OLD: Duration = Duration::from_secs(24 * 60 * 60);
    clean_up_before(SystemTime::now() - OLD, &env::temp_dir());
}

pub(super) fn clean_up_before(time: SystemTime, folder: &Path) {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    for entry in entries {
        let is_ours = entry.file_name().to_string_lossy().starts_with(FOLDER);
        // Not of a link, which could go anywhere.
        let about = entry.metadata().ok().filter(|it| is_ours && it.is_dir());
        let is_old = about
            .and_then(|it| it.modified().ok())
            .is_some_and(|it| it < time);
        if is_old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Edge or Chrome on this computer.
pub fn find_browser() -> Option<PathBuf> {
    browsers().into_iter().find(|it| it.is_file())
}

#[cfg(windows)]
fn browsers() -> Vec<PathBuf> {
    let folders = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].map(env::var_os);
    let names = [
        r"Microsoft\Edge\Application\msedge.exe",
        r"Google\Chrome\Application\chrome.exe",
    ];
    let in_folders = |name| {
        let folders = folders.iter().flatten();
        folders.map(move |it| Path::new(it).join(name))
    };
    names.into_iter().flat_map(in_folders).collect()
}

#[cfg(target_os = "macos")]
fn browsers() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let names = ["Google Chrome", "Microsoft Edge", "Chromium"];
    let folders = [Path::new("/").to_path_buf(), home];
    let paths = names.iter().flat_map(|name| {
        let path = format!("Applications/{name}.app/Contents/MacOS/{name}");
        folders.iter().map(move |it| it.join(&path))
    });
    paths.collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn browsers() -> Vec<PathBuf> {
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "microsoft-edge",
        "microsoft-edge-stable",
        "chromium",
        "chromium-browser",
    ];
    let path = env::var_os("PATH").unwrap_or_default();
    let folders: Vec<_> = env::split_paths(&path).collect();
    let in_folders = |name| folders.iter().map(move |it: &PathBuf| it.join(name));
    names.into_iter().flat_map(in_folders).collect()
}
