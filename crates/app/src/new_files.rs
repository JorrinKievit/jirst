//! Files that Jira doesn't have yet: taking them in, showing them, and where dragged ones land.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use chrono::Local;
use gpui_kit::{
    AnyElement, App, AppContext, BorrowAppContext, DragMoveEvent, ExternalPaths, Global, Image,
    ImageFormat, IntoElement, PathPromptOptions, PlatformInput, Role, SharedString, Task,
    WeakEntity, Window,
    base::TestSupportExt,
    component::{ActiveTheme, WindowExt, h_flex},
    div,
    prelude::*,
};
use jirst_core::{
    api::ApiError,
    ask::Questions,
    edits::{Change, FileFrom, NewFile, mark_in, name_in_jira, new_mark, waiting_id},
    files::Files,
    session::Session,
};

use crate::{
    editor::{RichText, RichTextEvent},
    message::Notification,
    panel::{
        pictures::{Source, why_not},
        rich_text::Picture,
    },
    shell::LocalCopy,
    theme::ActiveRoles,
};

const NO_FOLDERS: &str = "Jira doesn't take folders";
/// What the id of an attachment starts with while its file is still on its way.
const WAITING: &str = "edit-";

/// Whether this attachment isn't in Jira yet.
pub fn is_waiting(attachment: &str) -> bool {
    attachment.starts_with(WAITING)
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

/// Set by the main window, for every text on it.
pub struct NewFiles {
    copy: LocalCopy,
    source: Source,
    /// By the id of the picture in a text or of the waiting attachment. They stay after the file
    /// arrived, because a text that someone is writing still has the old id.
    // ponytail: all of this session. Let go of the oldest if that ever takes much memory.
    known: HashMap<String, Known>,
    /// The text that dragged files are over.
    over: Option<WeakEntity<RichText>>,
}

impl Global for NewFiles {}

#[derive(Clone)]
struct Known {
    /// `None` when nobody knows this file.
    file: Option<NewFile>,
    picture: Picture,
}

/// A file that someone wants in Jira, with its size when it is a picture.
pub struct Fresh {
    pub file: NewFile,
    size: Option<(u32, u32)>,
}

/// One that has a place in the local copy, by its mark.
pub struct Added {
    pub id: String,
    pub name: String,
    pub size: Option<(u32, u32)>,
}

pub fn init(
    copy: LocalCopy,
    session: Session,
    questions: Option<Arc<dyn Questions>>,
    cx: &mut App,
) {
    let source = Source {
        reader: copy.reader(),
        session,
        questions,
    };
    cx.set_global(NewFiles {
        copy,
        source,
        known: HashMap::new(),
        over: None,
    });
}

pub const NOT_ALLOWED: &str = "You can't add attachments here";

/// Whether files can be taken in here. Not in the gallery.
pub fn is_on(cx: &App) -> bool {
    cx.has_global::<NewFiles>()
}

/// Whether files can go to work items in this space, as far as anyone knows.
pub fn may_attach(space: &str, copy: &LocalCopy) -> bool {
    let store = copy.store.borrow();
    let may = store.as_ref().and_then(|it| it.may(space).ok()?);
    may.is_none_or(|may| may.attach)
}

/// Looks at files, and says what is wrong with those that can't go to Jira.
pub fn read(paths: &[PathBuf]) -> (Vec<Fresh>, Vec<String>) {
    let (mut files, mut problems) = (Vec::new(), Vec::new());
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name_in_jira(&name);
        match FileFrom::on_disk(path) {
            Ok((bytes, from)) => {
                let size = is_picture(&name).then(|| imagesize::size(path).ok());
                let size = size.flatten().and_then(as_numbers);
                files.push(Fresh {
                    file: NewFile {
                        name,
                        size: bytes,
                        from,
                    },
                    size,
                });
            }
            Err(error) => {
                let problem = match error.kind() {
                    io::ErrorKind::IsADirectory => NO_FOLDERS.into(),
                    _ => format!("Can't read {name}: {error}"),
                };
                if !problems.contains(&problem) {
                    problems.push(problem);
                }
            }
        }
    }
    (files, problems)
}

fn as_numbers(size: imagesize::ImageSize) -> Option<(u32, u32)> {
    Some((size.width.try_into().ok()?, size.height.try_into().ok()?))
}

/// A name for a picture on the clipboard, which has none.
pub fn name_for(image: &Image) -> Result<String, String> {
    let ending = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        _ => return Err("Jirst can't read this picture".into()),
    };
    let name = Local::now().format("image-%Y%m%d-%H%M%S");
    Ok(format!("{name}.{ending}"))
}

/// The same as [`read`] for a picture on the clipboard, which is nowhere else.
fn read_picture(image: &Image, cx: &App) -> Result<Fresh, String> {
    let name = name_for(image)?;
    let source = &cx.global::<NewFiles>().source;
    let kept = source
        .reader
        .read(|| Files::open(&source.session)?.keep(&image.bytes));
    let kept = kept.ok_or("Jirst is closing")?;
    let kept = kept.map_err(|error| error.to_string())?;
    Ok(Fresh {
        file: NewFile {
            name,
            size: image.bytes.len() as u64,
            from: FileFrom::Kept(kept),
        },
        size: imagesize::blob_size(&image.bytes).ok().and_then(as_numbers),
    })
}

/// The files of a paste or a drop.
pub fn read_all(event: &RichTextEvent, cx: &App) -> (Vec<Fresh>, Vec<String>) {
    match event {
        RichTextEvent::Files(paths) => read(paths),
        RichTextEvent::Picture(image) => match read_picture(image, cx) {
            Ok(file) => (vec![file], Vec::new()),
            Err(problem) => (Vec::new(), vec![problem]),
        },
        _ => Default::default(),
    }
}

/// Puts files in the local copy, for a text that isn't saved or a work item that isn't made. What
/// can't go to Jira joins the problems.
pub fn add(files: Vec<Fresh>, problems: &mut Vec<String>, cx: &mut App) -> Vec<Added> {
    let mut all = Vec::new();
    for Fresh { file, size } in files {
        let mark = new_mark();
        let saved = {
            let copy = &cx.global::<NewFiles>().copy;
            let mut store = copy.store.borrow_mut();
            store.as_mut().map(|it| it.add_new_file(&mark, &file))
        };
        match saved {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                problems.push(format!("{}: {error}", file.name));
                continue;
            }
            None => continue,
        }
        keep_soon(&file, cx);
        all.push(Added {
            id: waiting_id(&mark),
            name: file.name,
            size,
        });
    }
    all
}

/// Copies a file away from the screen, so someone can change or delete theirs. Until then, and
/// when it is too large for that, it goes to Jira from where it is.
pub fn keep_soon(file: &NewFile, cx: &App) {
    if !matches!(file.from, FileFrom::Disk { .. }) {
        return;
    }
    let source = cx.global::<NewFiles>().source.clone();
    let (from, size) = (file.from.clone(), file.size);
    cx.spawn(async move |cx| {
        let was = from.clone();
        let keeping = cx.background_spawn(async move {
            // One at a time, or they wait for each other in the database until that gives up.
            static LINE: Mutex<()> = Mutex::new(());
            let _turn = LINE.lock().unwrap_or_else(PoisonError::into_inner);
            // First, because signing out waits for the reader, and a disk can be slow.
            let bytes = from.read_to_keep(size).ok()??;
            let keep = || Files::open(&source.session)?.keep(&bytes);
            source.reader.read(keep)?.ok()
        });
        let Some(kept) = keeping.await else { return };
        cx.update(|cx| {
            let copy = &cx.global::<NewFiles>().copy;
            if let Some(store) = copy.store.borrow_mut().as_mut() {
                // Without it, it still goes from where it is.
                let _ = store.file_is_kept(&was, kept);
            }
        });
    })
    .detach();
}

/// Has the pictures of another text go to a new place too. `attachment` is what Jira has of it.
/// `None` when nobody has its file.
pub fn bring(id: &str, name: &str, attachment: Option<&String>, cx: &App) -> Option<String> {
    let copy = &cx.try_global::<NewFiles>()?.copy;
    let mut store = copy.store.borrow_mut();
    let store = store.as_mut()?;
    let file = match mark_in(id) {
        Some(mark) => store.new_file(mark).ok()??,
        None => NewFile {
            name: match name {
                "" => "picture.png".into(),
                name => name_in_jira(name),
            },
            size: 0,
            from: FileFrom::Jira {
                attachment: attachment?.clone(),
            },
        },
    };
    let mark = new_mark();
    store.add_new_file(&mark, &file).ok()?;
    Some(waiting_id(&mark))
}

fn find(id: &str, copy: &LocalCopy) -> Option<NewFile> {
    let store = copy.store.borrow();
    let store = store.as_ref()?;
    if let Some(mark) = mark_in(id) {
        return store.new_file(mark).ok()?;
    }
    let edit: i64 = id.strip_prefix(WAITING)?.parse().ok()?;
    let edit = store.edits().ok()?.into_iter().find(|it| it.id == edit)?;
    match edit.change {
        Change::AddFile {
            name, size, from, ..
        } => Some(NewFile { name, size, from }),
        _ => None,
    }
}

/// The file behind the id of a picture in a text or of a waiting attachment, as it is now.
pub fn file(id: &str, cx: &App) -> Option<NewFile> {
    let files = cx.try_global::<NewFiles>()?;
    let now = find(id, &files.copy);
    now.or_else(|| files.known.get(id)?.file.clone())
}

/// Its name and how many bytes it has. Quick enough for every frame.
pub fn about(id: &str, cx: &mut App) -> Option<(SharedString, u64)> {
    let file = known(id, cx)?.file?;
    Some((file.name.into(), file.size))
}

/// How it looks. Quick enough for every frame.
pub fn picture(id: &str, cx: &mut App) -> Picture {
    known(id, cx).map_or(Picture::File(None), |it| it.picture)
}

fn known(id: &str, cx: &mut App) -> Option<Known> {
    let files = cx.try_global::<NewFiles>()?;
    if let Some(known) = files.known.get(id) {
        return Some(known.clone());
    }
    let (file, source) = (find(id, &files.copy), files.source.clone());
    let shows = file.clone().filter(|it| is_picture(&it.name));
    let picture = match shows {
        Some(_) => Picture::Loading,
        None => Picture::File(None),
    };
    let known = Known { file, picture };
    if let Some(file) = shows {
        let id = id.to_string();
        cx.spawn(async move |cx| {
            let reading = cx.background_spawn(async move {
                match bytes(&file.from, &source) {
                    Ok(bytes) => Picture::read(bytes),
                    Err(why) => Picture::Missing(why),
                }
            });
            let picture = reading.await;
            cx.update(|cx| {
                cx.update_global(|files: &mut NewFiles, _| {
                    if let Some(known) = files.known.get_mut(&id) {
                        known.picture = picture;
                    }
                });
                cx.refresh_windows();
            });
        })
        .detach();
    }
    let new = known.clone();
    cx.update_global(|files: &mut NewFiles, _| files.known.insert(id.into(), new));
    Some(known)
}

/// Gets a picture of a text of Jira with its name, for a page of Confluence. Not for the thread of
/// the screen. `attachment` is what Jira has of it. `None` when nobody has its file.
pub fn whole(
    id: &str,
    name: &str,
    attachment: Option<&String>,
    cx: &App,
) -> Option<impl FnOnce() -> Result<(String, Vec<u8>), SharedString> + Send + use<>> {
    let source = cx.try_global::<NewFiles>()?.source.clone();
    let (name, from) = match mark_in(id) {
        Some(_) => file(id, cx).map(|it| (it.name, it.from))?,
        None => {
            let attachment = attachment?.clone();
            (name.into(), FileFrom::Jira { attachment })
        }
    };
    Some(move || Ok((name, bytes(&from, &source)?)))
}

/// All of a file, away from the screen. Or why that didn't go.
pub(crate) fn bytes(from: &FileFrom, source: &Source) -> Result<Vec<u8>, SharedString> {
    const GONE: &str = "This file isn't there any more";
    match from {
        FileFrom::Kept(id) => {
            let read = || Files::open(&source.session)?.kept(*id);
            let read = source.reader.read(read).ok_or("Jirst is closing")?;
            let bytes = read.map_err(|error| error.to_string())?;
            bytes.ok_or(GONE.into())
        }
        FileFrom::Disk { path, .. } => fs::read(path).map_err(|_| GONE.into()),
        FileFrom::Jira { attachment } => {
            let file = (attachment.clone(), false);
            match source.kept(&file) {
                Some(bytes) => Ok(bytes),
                None => source
                    .fetch(&file)
                    .map_err(|error: ApiError| why_not(&error)),
            }
        }
    }
}

/// Says which files don't go to Jira.
pub fn say(problems: Vec<String>, window: &mut Window, cx: &mut App) {
    if let Some(note) = problem_note(problems) {
        window.push_notification(note, cx);
    }
}

pub fn problem_note(problems: Vec<String>) -> Option<Notification> {
    (!problems.is_empty()).then(|| Notification::error(problems.join("\n")))
}

/// Has someone choose files on this computer. Nothing when they choose none.
pub fn choose(cx: &App) -> Task<Vec<PathBuf>> {
    let asking = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    cx.spawn(async move |_| {
        let answer = asking.await.ok().and_then(Result::ok);
        answer.flatten().unwrap_or_default()
    })
}

// Dragging files from another program.

/// Says whether the files are over what listens to this. After a key press GPUI finds nothing under
/// the mouse until the mouse moves, and files dragged in from another app don't count as that: the
/// drop would be lost.
pub fn follow(drag: &DragMoveEvent<ExternalPaths>, window: &mut Window, cx: &mut App) -> bool {
    if window.last_input_was_keyboard() {
        let moved = drag.event.clone();
        window.defer(cx, move |window, cx| {
            window.dispatch_event(PlatformInput::MouseMove(moved), cx);
        });
    }
    drag.bounds.contains(&drag.event.position)
}

/// Whether dragged files are over this text now.
pub fn set_over(text: &WeakEntity<RichText>, is_over: bool, cx: &mut App) {
    let Some(files) = cx.try_global::<NewFiles>() else {
        return;
    };
    let was_over = files.over.as_ref() == Some(text);
    if was_over != is_over {
        cx.global_mut::<NewFiles>().over = is_over.then(|| text.clone());
        cx.refresh_windows();
    }
}

/// Whether that is this text.
pub fn is_over(text: &WeakEntity<RichText>, cx: &App) -> bool {
    let files = cx.try_global::<NewFiles>();
    cx.has_active_drag() && files.is_some_and(|it| it.over.as_ref() == Some(text))
}

/// Whether that is any text on the screen.
pub fn is_over_text(cx: &App) -> bool {
    let over = cx.try_global::<NewFiles>().and_then(|it| it.over.as_ref());
    over.is_some_and(|text| text.upgrade().is_some())
}

/// What happens to the files that someone holds over this. Goes in something `relative`.
pub fn drop_hint(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let (roles, text) = (cx.roles(), text.into());
    let hint = div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .max_w_full()
        .px_3()
        .py_1p5()
        .rounded(cx.theme().radius)
        .bg(roles.menu)
        .border_1()
        .border_color(roles.accent_text)
        .shadow_md()
        .text_sm()
        .text_color(roles.text)
        .child(text);
    h_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom_4()
        .px_4()
        .justify_center()
        .child(hint)
        .into_any_element()
}
