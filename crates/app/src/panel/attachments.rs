//! The files of a work item: listing, opening and saving them.

use std::{
    fmt::Display,
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, DragMoveEvent, ExternalPaths, IntoElement,
    ObjectFit, Role, SharedString, Task, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Media, media_in},
    api::ApiError,
    edits::{NewFile, mark_in},
    files,
};
use serde_json::Value;
use url::Url;

use super::{
    Content, Open, Panel, ROWS, date_text, more, part,
    pictures::{self, Source},
    rich_text::{Picture, picture},
    time_of,
    viewer::{OfItem, Viewer},
};
use crate::{
    board::card::shown_key,
    edit::note,
    message::Notification,
    new_files::{self, is_waiting},
    shell::Reader,
    theme::{ActiveRoles, picture_edge, ring},
    ui::{Hint, chosen, clamped, name},
};

pub(crate) struct Attachment {
    pub id: String,
    pub name: SharedString,
    pub size: Option<u64>,
    created: Option<DateTime<Utc>>,
    /// The id of who added it.
    author: Option<String>,
    kind: Kind,
    /// Whether it can be shown large in Jirst.
    pub is_picture: bool,
    /// Whether there is a small picture of it.
    pub has_preview: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Video,
    /// Anything else.
    Document,
}

impl Kind {
    /// Jira says nothing about a file that it doesn't have yet.
    fn of(mime: Option<&str>, name: &str) -> Kind {
        const VIDEOS: [&str; 6] = ["mp4", "mov", "webm", "avi", "mkv", "m4v"];
        match mime {
            Some(mime) if mime.starts_with("image/") => Kind::Image,
            Some(mime) if mime.starts_with("video/") => Kind::Video,
            Some(_) => Kind::Document,
            None if new_files::is_picture(name) => Kind::Image,
            None if new_files::has_ending(name, &VIDEOS) => Kind::Video,
            None => Kind::Document,
        }
    }
}

const GRID: &str = "app.attachments_grid";
const SHOWN: &str = "app.attachments_shown";
/// With fewer files than this, nobody needs a filter.
const FEW: usize = 5;

/// How the list of attachments looks, for all work items.
pub(super) struct Looks {
    is_grid: bool,
    /// `None` for all of them.
    only: Option<Kind>,
}

impl Looks {
    const CHOICES: [(&str, Option<Kind>); 4] = [
        ("All", None),
        ("Documents", Some(Kind::Document)),
        ("Images", Some(Kind::Image)),
        ("Videos", Some(Kind::Video)),
    ];

    pub(super) fn read(setting: impl Fn(&str) -> Option<String>) -> Looks {
        let shown = setting(SHOWN);
        let mut all = Looks::CHOICES.into_iter();
        let only = all.find(|(name, _)| Some(*name) == shown.as_deref());
        Looks {
            is_grid: setting(GRID).as_deref() == Some("true"),
            only: only.and_then(|(_, kind)| kind),
        }
    }
}

/// Every file of a work item on its way to a folder.
pub(super) struct SavingAll {
    /// The id of the work item.
    item: u64,
    folder: Option<PathBuf>,
    done: usize,
    total: usize,
    /// The names of those that aren't there, and why the last one isn't.
    failed: Vec<SharedString>,
    why: SharedString,
    state: Saving,
    _task: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saving {
    Busy,
    Stopped,
    Ended,
}

impl SavingAll {
    fn text(&self) -> String {
        let folder = self.folder.as_ref().and_then(|it| it.file_name());
        let folder = folder.unwrap_or_default().to_string_lossy();
        let (saved, total) = (self.done - self.failed.len(), self.total);
        match self.state {
            Saving::Busy => format!("Downloading {} of {total}", (self.done + 1).min(total)),
            Saving::Stopped => match saved {
                0 => "Stopped".into(),
                _ => format!("Stopped. {saved} of {total} are in {folder}"),
            },
            Saving::Ended if self.failed.is_empty() => match &*self.why {
                "" => format!("Saved in {folder}"),
                why => why.into(),
            },
            Saving::Ended => {
                let names = self.failed.join(", ");
                let rest = match saved {
                    0 => String::new(),
                    _ => format!(". The rest is in {folder}"),
                };
                format!("Can't download {names}: {}{rest}", self.why)
            }
        }
    }
}

/// The newest first.
pub(crate) fn read(all: &Value) -> Vec<Attachment> {
    let all = all.as_array().into_iter().flatten();
    let all = all.filter_map(|file| {
        let mime = file["mimeType"].as_str();
        let name = file["filename"].as_str().unwrap_or("Attachment");
        let id = file["id"].as_str()?;
        let kind = Kind::of(mime, name);
        let is_picture = kind == Kind::Image && mime.is_none_or(|it| !it.contains("svg"));
        Some(Attachment {
            id: id.into(),
            name: name.to_string().into(),
            size: file["size"].as_u64(),
            created: time_of(&file["created"]),
            author: file["author"]["accountId"].as_str().map(Into::into),
            kind,
            is_picture,
            has_preview: match is_waiting(id) {
                true => is_picture,
                false => file["thumbnail"].is_string(),
            },
        })
    });
    let mut all: Vec<Attachment> = all.collect();
    all.sort_by_key(|file| std::cmp::Reverse(file.created));
    all
}

/// What someone wants with a file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wish {
    /// Only saves and shows a file that could be a program.
    Open,
    /// Saves it in Downloads.
    Save,
    /// Also shows it in its folder, because a click that seems to do nothing is confusing.
    SaveAndShow,
}

impl Wish {
    /// Whatever asks for it: the word of the site that a file is a picture doesn't make it one.
    pub(crate) fn for_file(self, name: &str) -> Wish {
        match self {
            Wish::Open if !files::may_open(name) => Wish::SaveAndShow,
            wish => wish,
        }
    }
}

/// How far that is.
#[derive(Clone)]
pub(crate) enum Transfer {
    Busy,
    Failed {
        why: SharedString,
        wish: Wish,
        /// Whether trying again can help.
        can_pass: bool,
    },
    Saved(PathBuf),
}

impl Transfer {
    /// `file` is the name in Jira.
    pub(crate) fn text(&self, file: &str) -> SharedString {
        match self {
            Transfer::Busy => "Getting this file…".into(),
            Transfer::Failed { why, .. } => why.clone(),
            Transfer::Saved(path) => match path.file_name().unwrap_or_default().to_string_lossy() {
                name if name == file => "Saved in Downloads".into(),
                name => format!("Saved in Downloads as {name}").into(),
            },
        }
    }

    /// What is left to say when it ended. `None` when another program has it now.
    pub(crate) fn end(
        done: Result<PathBuf, (String, bool)>,
        wish: Wish,
        cx: &App,
    ) -> Option<Transfer> {
        match done {
            Ok(path) if wish == Wish::Open => {
                cx.open_with_system(&path);
                None
            }
            Ok(path) => {
                if wish == Wish::SaveAndShow {
                    show_in_folder(&path, cx);
                }
                Some(Transfer::Saved(path))
            }
            Err((why, can_pass)) => Some(Transfer::Failed {
                why: why.into(),
                wish,
                can_pass,
            }),
        }
    }

    /// How far getting a file is.
    pub(crate) fn line(
        &self,
        id: &'static str,
        file: &SharedString,
        can_wrap: bool,
        cx: &App,
    ) -> AnyElement {
        let text = self.text(file);
        let has_failed = matches!(self, Transfer::Failed { .. });
        let icon = Icon::new(IconName::CircleX).size_3().flex_shrink_0();
        h_flex()
            .id(id)
            .role(Role::Status)
            .aria_label(format!("{file}: {text}"))
            .test_support()
            .min_w_0()
            .gap_1()
            .when(has_failed, |state| {
                state.text_color(cx.roles().danger).child(icon)
            })
            .child(match can_wrap {
                true => clamped("text", text.to_string(), 2).into_any_element(),
                false => name("text", text),
            })
            .into_any_element()
    }

    /// The button for what someone can do after getting a file, or after that failed. `page` is
    /// where the browser has it.
    pub(crate) fn next_step(
        &self,
        id: &str,
        file: &SharedString,
        again: impl Fn(Wish, &mut App) + 'static,
        page: String,
    ) -> Option<Button> {
        // Next to the button of the file and not in it, because that can't have another one inside.
        let button = |name: &str, label: &'static str| {
            Button::new(SharedString::from(format!("{name}-{id}")))
                .link()
                .xsmall()
                .label(label)
                .accessibility_label(format!("{label}: {file}"))
        };
        Some(match self {
            Transfer::Busy => return None,
            Transfer::Failed {
                wish,
                can_pass: true,
                ..
            } => {
                let wish = *wish;
                button("again", "Try again").on_click(move |_, _, cx| again(wish, cx))
            }
            Transfer::Failed { .. } => {
                button("browser", "Open in browser").on_click(move |_, _, cx| cx.open_url(&page))
            }
            Transfer::Saved(path) => {
                let path = path.clone();
                button("folder", "Show in folder")
                    .on_click(move |_, _, cx| show_in_folder(&path, cx))
            }
        })
    }
}

/// Where a file goes on this computer.
pub(crate) struct To {
    pub downloads: Option<PathBuf>,
    /// What another program opens is in here.
    pub opened: PathBuf,
    pub reader: Reader,
}

impl To {
    /// Away from the screen. `id` keeps files with the same name apart. Otherwise why it didn't go,
    /// and whether trying again can help.
    pub(crate) fn write(
        self,
        wish: Wish,
        id: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, (String, bool)> {
        let failed = |what: &str, error: &dyn Display| (format!("{what}: {error}"), true);
        if wish != Wish::Open {
            let folder = self.downloads;
            let folder = folder.ok_or(("Jirst can't find Downloads".to_string(), false))?;
            let saved = files::save(&folder, name, bytes);
            return saved.map_err(|error| failed("Can't save this file", &error));
        }
        // Not after signing out has emptied that folder.
        let write = || files::write_opened(&self.opened, id, name, bytes);
        let written = self.reader.read(write);
        let written = written.ok_or(("Jirst is closing".to_string(), false))?;
        written.map_err(|error| failed("Can't open this file", &error))
    }
}

pub(crate) fn size_text(bytes: u64) -> String {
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

pub(crate) fn show_in_folder(path: &Path, cx: &App) {
    // The screen of a test can't do it.
    if !cfg!(test) {
        cx.reveal_path(path);
    }
}

impl Panel {
    /// Opens or saves a file, after getting it.
    pub(super) fn transfer(&mut self, id: &str, wish: Wish, cx: &mut Context<Self>) {
        let content = self.content();
        let file = content.and_then(|it| it.attachments.iter().find(|file| file.id == id));
        let Some(name) = file.map(|file| file.name.clone()) else {
            return;
        };
        if matches!(self.transfers.get(id), Some(Transfer::Busy)) {
            return;
        }
        let wish = wish.for_file(&name);
        self.transfers.insert(id.into(), Transfer::Busy);
        cx.notify();
        let (source, downloads) = (self.source(), self.downloads.clone());
        let getting = Getting::new(id, cx);
        let attachment = id.to_string();
        let folder = source.session.db_path.parent().unwrap_or(".".as_ref());
        let to = To {
            downloads,
            opened: folder.into(),
            reader: source.reader.clone(),
        };
        let working = cx.background_spawn(async move {
            let bytes = getting.bytes(&source)?;
            to.write(wish, &attachment, &name, &bytes)
        });
        let id = id.to_string();
        // This goes on when someone looks at another work item.
        cx.spawn(async move |this, cx| {
            let done = working.await;
            let _ = this.update(cx, |this, cx| {
                match Transfer::end(done, wish, cx) {
                    Some(end) => this.transfers.insert(id, end),
                    None => this.transfers.remove(&id),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// What a click on a file does.
    fn press(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.content();
        let file = content.and_then(|it| it.attachments.iter().find(|file| file.id == id));
        let Some(file) = file else { return };
        if file.is_picture {
            return self.view_picture(id, window, cx);
        }
        self.transfer(id, Wish::Open, cx);
    }

    /// Shows a picture large. The arrow keys go to the others.
    fn view_picture(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            open.going = None;
        }
        let (Some(open), Some(content)) = (&self.open, self.content()) else {
            return;
        };
        let all = content.attachments.iter().filter(|file| file.is_picture);
        let all: Vec<_> = all.map(|it| (it.id.clone(), it.name.clone())).collect();
        let at = all.iter().position(|(it, _)| it == id).unwrap_or(0);
        let from = OfItem {
            panel: cx.entity(),
            pictures: open.pictures.clone(),
        };
        Viewer::open(Rc::new(from), all, at, window, cx);
    }

    /// Opens what is behind a picture or file in a text.
    pub(super) fn open_media(
        &mut self,
        media: &Media,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.open.as_ref().and_then(|open| {
            let pictures = open.pictures.borrow();
            let media_id = media.media_id.as_ref()?;
            if let Some(mark) = mark_in(media_id) {
                let shell = self.shell.upgrade()?;
                return Some((shell.read(cx).attachment_of_mark(mark), false));
            }
            let id = pictures.attachment_of(media_id)?;
            let is_large = matches!(pictures.of(media), Picture::TooLarge);
            let mut all = open.content.as_ref()?.attachments.iter();
            all.any(|file| file.id == id)
                .then_some((Some(id), is_large))
        });
        match found {
            Some((Some(id), true)) => self.transfer(&id, Wish::Open, cx),
            Some((Some(id), false)) => self.press(&id, window, cx),
            // In a text that isn't saved yet.
            Some((None, _)) => {}
            None => cx.open_url(&self.url()),
        }
    }

    pub(super) fn attachments(
        &self,
        open: &Open,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let total = content.attachments.len();
        if total == 0 {
            return None;
        }
        let filter = (total > FEW).then(|| self.filter(cx));
        let only = self.looks.only.filter(|_| filter.is_some());
        let all = content.attachments.iter();
        let fitting: Vec<_> = all
            .filter(|it| only.is_none_or(|only| it.kind == only))
            .collect();
        let is_grid = self.looks.is_grid;
        let shown = fitting.iter().take(open.view.attachments);
        let newest = fitting.first().map(|it| &*it.id);
        let rows = shown.map(|file| {
            let row = self.attachment(open, content, file, is_grid, cx);
            match newest == Some(&*file.id) {
                true => {
                    let row = div().child(row);
                    let row = row.on_prepaint(open.reveals(&open.reveal_file));
                    row.into_any_element()
                }
                false => row,
            }
        });
        let rows: Vec<_> = rows.collect();
        let left = fitting.len() - rows.len();
        let more = (left > 0).then(|| {
            let more = more("more-attachments", format!("Show {} more", left.min(ROWS)));
            h_flex().child(more.on_click(cx.listener(|this, _, _, cx| {
                if let Some(open) = &mut this.open {
                    open.view.attachments += ROWS;
                }
                this.load(cx);
                cx.notify();
            })))
        });
        let nothing = rows.is_empty().then(|| {
            let text = Looks::CHOICES.iter().find(|(_, kind)| *kind == only);
            let text = text.map_or("", |(name, _)| *name).to_lowercase();
            note(format!("No {text}"), cx)
        });
        let rows = match is_grid {
            // The pictures are in line with the heading.
            true => {
                let grid = h_flex().mx(px(-6.)).flex_wrap().items_start();
                grid.gap_2().children(rows)
            }
            false => v_flex().mx_neg_2().children(rows),
        };
        let count = match only {
            Some(_) => format!("{} of {total}", fitting.len()),
            None => total.to_string(),
        };
        let attachments = part("Attachments", Some(self.tools(count, cx)), cx)
            .children(self.saving_all(open, cx))
            .children(filter)
            .children(nothing)
            .child(rows)
            .children(more);
        Some(attachments.into_any_element())
    }

    /// How many there are, and what someone can do with all of them.
    fn tools(&self, count: String, cx: &mut Context<Self>) -> AnyElement {
        let is_grid = self.looks.is_grid;
        let (icon, label) = match is_grid {
            true => (IconName::List, "Show as a list"),
            false => (IconName::LayoutGrid, "Show as a grid"),
        };
        let look = Button::new("attachments-look")
            .ghost()
            .small()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.looks.is_grid = !is_grid;
                this.remember(GRID, &(!is_grid).to_string());
                cx.notify();
            }));
        let this = cx.weak_entity();
        let more = Button::new("attachments-more")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label("More actions for all attachments")
            .hint("More actions")
            .dropdown_menu(move |menu, _, _| {
                let this = this.clone();
                let all = PopupMenuItem::new("Download all").icon(IconName::Download);
                menu.item(all.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.download_all(cx));
                }))
            });
        let count = div().pr_1().child(crate::ui::section(count, cx));
        let tools = h_flex().child(count).child(look).child(more);
        tools.into_any_element()
    }

    fn filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let buttons = Looks::CHOICES.map(|(name, only)| {
            let button = Button::new(SharedString::from(format!("attachments-{name}")))
                .ghost()
                .small()
                .label(name);
            let is_on = self.looks.only == only;
            chosen(button, is_on, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.looks.only = only;
                this.remember(SHOWN, name);
                cx.notify();
            }))
        });
        let line = h_flex().mx_neg_2().flex_wrap().children(buttons);
        line.into_any_element()
    }

    /// Someone who isn't the owner of a file needs more rights to delete it.
    fn may_delete(&self, content: &Content, file: &Attachment) -> bool {
        let is_own = file.author.as_deref() == Some(&*self.session.account.account_id);
        let may = &content.may;
        // Nobody else knows about a file that isn't in Jira.
        (is_waiting(&file.id) && content.closed.is_none())
            || may.delete_all_attachments
            || (is_own && may.delete_own_attachments)
    }

    /// Asks whether a file can go.
    fn delete(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(item), Some(open)) = (self.item(), &self.open) else {
            return;
        };
        let Some(content) = &open.content else { return };
        let mut all = content.attachments.iter();
        let Some(file) = all.find(|it| it.id == id) else {
            return;
        };
        let pictures = open.pictures.borrow();
        let shell = self.shell.upgrade();
        let behind = |media: &str| match (mark_in(media), &shell) {
            (Some(mark), Some(shell)) => shell.read(cx).attachment_of_mark(mark),
            _ => pictures.attachment_of(media),
        };
        let mut ids = media_in(&content.description).into_iter();
        let is_used = ids.any(|it| {
            let media = it.media_id.as_ref();
            media.is_some_and(|media| behind(media).as_deref() == Some(id))
        });
        let warning = is_used.then_some("It is used in the description, and goes from there too.");
        let file = (id.to_string(), file.name.clone());
        let shell = self.shell.clone();
        // The shell reads the panel again.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.ask_delete_file(item, file, warning, window, cx)
            });
        });
    }

    /// The menu of one file.
    fn more_for(&self, content: &Content, file: &Attachment, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let site = self.session.credentials.site.to_string();
        let (id, name, page) = (file.id.clone(), file.name.clone(), self.url());
        let is_in_jira = !is_waiting(&id);
        let may_delete = self.may_delete(content, file);
        // In the list these are buttons in the row.
        let after = self.transfers.get(&id).filter(|_| self.looks.is_grid);
        let after = after.cloned();
        Button::new(SharedString::from(format!("more-{id}")))
            .ghost()
            .small()
            .icon(Icon::new(IconName::Ellipsis).text_color(cx.roles().text_muted))
            .accessibility_label(format!("More actions for {name}"))
            .hint("More actions")
            .dropdown_menu(move |menu, _, _| {
                let on = |act: fn(&mut Panel, &str, &mut Window, &mut Context<Panel>)| {
                    let (this, id) = (this.clone(), id.clone());
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| act(this, &id, window, cx));
                    }
                };
                let menu = match &after {
                    Some(Transfer::Saved(path)) => {
                        let path = path.clone();
                        let show = PopupMenuItem::new("Show in folder").icon(IconName::Folder);
                        menu.item(show.on_click(move |_, _, cx| show_in_folder(&path, cx)))
                    }
                    Some(Transfer::Failed { wish, can_pass, .. }) => {
                        let (this, id, wish) = (this.clone(), id.clone(), *wish);
                        let page = page.clone();
                        match can_pass {
                            true => {
                                let again =
                                    PopupMenuItem::new("Try again").icon(IconName::RefreshCw);
                                menu.item(again.on_click(move |_, _, cx| {
                                    let _ =
                                        this.update(cx, |this, cx| this.transfer(&id, wish, cx));
                                }))
                            }
                            false => {
                                let open = PopupMenuItem::new("Open in browser")
                                    .icon(IconName::ExternalLink);
                                menu.item(open.on_click(move |_, _, cx| cx.open_url(&page)))
                            }
                        }
                    }
                    _ => menu,
                };
                let save = PopupMenuItem::new("Download").icon(IconName::Download);
                let save = save.on_click(on(|this, id, _, cx| this.transfer(id, Wish::Save, cx)));
                let menu = menu.item(save);
                let menu = menu.when(is_in_jira, |menu| {
                    let (this, name) = (this.clone(), name.clone());
                    let (link, page) = (link_to(&site, &id, &name), page.clone());
                    let copy = PopupMenuItem::new("Copy link").icon(IconName::Copy);
                    let rename =
                        PopupMenuItem::new("Rename in browser").icon(IconName::ExternalLink);
                    menu.item(copy.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            let said = format!("Copied the link to {name}");
                            let link = link.clone();
                            let _ = this
                                .shell
                                .update(cx, |shell, cx| shell.copy_text(link, said, cx));
                        });
                    }))
                    .item(rename.on_click(move |_, _, cx| cx.open_url(&page)))
                });
                menu.when(may_delete, |menu| {
                    let delete = PopupMenuItem::new("Delete").icon(IconName::Trash);
                    menu.separator()
                        .item(delete.on_click(on(|this, id, window, cx| {
                            this.delete(id, window, cx);
                        })))
                })
            })
            .into_any_element()
    }

    /// Saves every file in a new folder in Downloads. It goes on when someone looks at another
    /// work item.
    pub(super) fn download_all(&mut self, cx: &mut Context<Self>) {
        let is_busy = |it: &SavingAll| it.state == Saving::Busy;
        let (Some(item), Some(content)) = (self.item(), self.content()) else {
            return;
        };
        if self.saving.as_ref().is_some_and(is_busy) {
            let text = "Jirst is still downloading the files of another work item";
            if self.saving.as_ref().is_some_and(|it| it.item != item) {
                let note = Notification::info(text);
                let _ = self.shell.update(cx, |shell, cx| shell.notify(note, cx));
            }
            return;
        }
        let name = shown_key(&content.item.key).to_string();
        let all = content.attachments.iter();
        let all: Vec<_> = all.map(|it| (it.id.clone(), it.name.clone())).collect();
        let (source, downloads) = (self.source(), self.downloads.clone());
        let total = all.len();
        let made = downloads.ok_or("Jirst can't find Downloads".to_string());
        let made = made.and_then(|downloads| {
            files::new_folder(&downloads, &name)
                .map_err(|error| format!("Can't make a folder in Downloads: {error}"))
        });
        let mut saving = SavingAll {
            item,
            folder: None,
            done: 0,
            total,
            failed: Vec::new(),
            why: SharedString::default(),
            state: Saving::Busy,
            _task: Task::ready(()),
        };
        let folder = match made {
            Ok(folder) => folder,
            Err(why) => {
                (saving.state, saving.why) = (Saving::Ended, why.into());
                self.saving = Some(saving);
                return cx.notify();
            }
        };
        saving.folder = Some(folder.clone());
        saving._task = cx.spawn(async move |this, cx| {
            for (id, name) in all {
                let Ok(getting) = this.update(cx, |_, cx| Getting::new(&id, cx)) else {
                    return;
                };
                let (source, folder, file) = (source.clone(), folder.clone(), name.clone());
                let saved = cx.background_spawn(async move {
                    let bytes = getting.bytes(&source).map_err(|(why, _)| why)?;
                    files::save(&folder, &file, &bytes).map_err(|error| error.to_string())
                });
                let saved = saved.await;
                let told = this.update(cx, |this, cx| {
                    let Some(saving) = &mut this.saving else {
                        return;
                    };
                    saving.done += 1;
                    if let Err(why) = saved {
                        saving.failed.push(name);
                        saving.why = why.into();
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                let Some(saving) = &mut this.saving else {
                    return;
                };
                saving.state = Saving::Ended;
                match saving.failed.len() < saving.total {
                    true => cx.open_with_system(&folder),
                    // It is empty, or it wouldn't go.
                    false => drop(std::fs::remove_dir(&folder)),
                }
                cx.notify();
            });
        });
        self.saving = Some(saving);
        cx.notify();
    }

    /// How far that is.
    fn saving_all(&self, open: &Open, cx: &mut Context<Self>) -> Option<AnyElement> {
        let saving = self.saving.as_ref().filter(|it| it.item == open.view.id)?;
        let text = SharedString::from(saving.text());
        let is_wrong = saving.state == Saving::Ended && !saving.why.is_empty();
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).link().xsmall().flex_shrink_0().label(label)
        };
        let act = match saving.state {
            Saving::Busy => button("stop-all", "Stop").on_click(cx.listener(|this, _, _, cx| {
                if let Some(saving) = &mut this.saving {
                    saving.state = Saving::Stopped;
                    saving._task = Task::ready(());
                    if let Some(folder) = saving.folder.as_ref().filter(|_| saving.done == 0) {
                        let _ = std::fs::remove_dir(folder);
                    }
                }
                cx.notify();
            })),
            _ => button("close-all", "Close").on_click(cx.listener(|this, _, _, cx| {
                this.saving = None;
                cx.notify();
            })),
        };
        let icon = Icon::new(IconName::CircleX).size_3().flex_shrink_0();
        let line = h_flex()
            .gap_2()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .when(is_wrong, |line| {
                line.text_color(cx.roles().danger).child(icon)
            })
            .child(
                div()
                    .id("saving-all")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .test_support()
                    .min_w_0()
                    .child(text),
            )
            .child(act);
        Some(line.into_any_element())
    }

    /// Whether files can go to the open work item.
    pub(crate) fn may_attach(&self) -> bool {
        self.content()
            .is_some_and(|it| it.may.attach && it.closed.is_none())
    }

    /// Has what someone just added in view.
    pub(crate) fn show_new_files(&mut self, item: u64, cx: &mut Context<Self>) {
        if self.item() != Some(item) {
            return;
        }
        if self.looks.only.take().is_some() {
            self.remember(SHOWN, "All");
        }
        if let Some(open) = &self.open {
            open.reveal_file.set(true);
        }
        cx.notify();
    }

    pub(super) fn choose_files(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.item() else { return };
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.choose_files(item, cx));
    }

    /// Follows files that someone drags over the window.
    pub(super) fn files_move(
        &mut self,
        drag: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_over = Some(new_files::follow(drag, window, cx));
        if self.files_over != is_over {
            self.files_over = is_over;
            cx.notify();
        }
    }

    pub(super) fn drop_files(
        &mut self,
        files: &ExternalPaths,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self.item().filter(|_| self.may_attach()) {
            let files = files.paths().to_vec();
            let shell = self.shell.clone();
            // The shell reads the panel again.
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.attach(item, files, cx));
            });
        }
    }

    /// What happens to files that someone lets go here.
    pub(super) fn drop_hint(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            self.files_over = None;
        }
        let is_over = self.files_over?;
        if !self.may_attach() || window.has_active_dialog(cx) || new_files::is_over_text(cx) {
            return None;
        }
        let key = shown_key(&self.open.as_ref()?.key).to_string();
        let edge = is_over.then(|| {
            let edge = div().absolute().inset_0().border_2();
            edge.border_color(cx.roles().accent_text)
        });
        let hint = new_files::drop_hint("drop-to-attach", format!("Drop to attach to {key}"), cx);
        // Not behind the bar of a new work item.
        let hint = div().absolute().inset_0().bottom(self.covered).child(hint);
        let all = div().absolute().inset_0().children(edge).child(hint);
        Some(all.into_any_element())
    }

    /// What someone can do after getting a file, or after that failed.
    pub(super) fn next_step(
        &self,
        transfer: &Transfer,
        id: &str,
        file: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let (this, again) = (cx.weak_entity(), id.to_string());
        let again = move |wish, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.transfer(&again, wish, cx));
        };
        transfer.next_step(id, file, again, self.url().into())
    }

    fn attachment(
        &self,
        open: &Open,
        content: &Content,
        file: &Attachment,
        is_grid: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let known = match is_waiting(&file.id) {
            true => new_files::picture(&file.id, cx),
            false => open.pictures.borrow().file(&file.id, true),
        };
        let known = match file.has_preview {
            true => known,
            false => Picture::File(None),
        };
        let preview = preview(&known, file.is_picture, cx).map(|it| match is_grid {
            true => it.w_full().h(px(96.)),
            false => it.w_12().h_9(),
        });
        let waits = self.shell.upgrade();
        let waits = waits.and_then(|it| it.read(cx).file_state(&file.id));
        let is_here = waits.is_none();
        // A tile has no room for both.
        let size = file.size.filter(|_| is_here || !is_grid).map(size_text);
        let about = size
            .into_iter()
            .chain(waits)
            .chain(file.created.filter(|_| is_here).map(date_text));
        let about = about.collect::<Vec<_>>().join(" · ");
        let transfer = self.transfers.get(&file.id);
        let state = transfer.map(|it| it.line("state", &file.name, is_grid, cx));
        let said = transfer.map_or(about.clone().into(), |it| it.text(&file.name));
        let id = file.id.clone();
        let open_it = h_flex()
            .id(SharedString::from(format!("attachment-{}", file.id)))
            .role(Role::Button)
            .aria_label(file.name.clone())
            .aria_description(said)
            .test_support()
            .tab_index(0)
            .min_w_0()
            .map(|it| match is_grid {
                true => it.w_full().flex_col().items_start().gap_1p5().p_1p5(),
                false => it.flex_1().gap_2p5().px_2().py_1p5(),
            })
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .hover(|row| row.bg(roles.raised_hover))
            .active(|row| row.bg(roles.pressed))
            .focus_visible(|row| {
                row.bg(roles.raised)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .on_click(cx.listener(move |this, _, window, cx| this.press(&id, window, cx)))
            .child(preview)
            .child(
                v_flex()
                    .map(|it| match is_grid {
                        true => it.w_full(),
                        false => it.flex_1(),
                    })
                    .min_w_0()
                    .text_sm()
                    .child(name("name", file.name.clone()))
                    .child(
                        div()
                            // The menu is next to it.
                            .when(is_grid, |it| it.pr_6())
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(state.unwrap_or_else(|| match is_grid && !is_here {
                                true => clamped("about", about, 2).into_any_element(),
                                false => name("about", about),
                            })),
                    ),
            )
            .a11y_disabled(false);
        let more = self.more_for(content, file, cx);
        if is_grid {
            // Beside the first small line, also when there is a second one.
            let more = div().absolute().right_1().top(px(127.)).child(more);
            return v_flex()
                .id(SharedString::from(format!("file-{}", file.id)))
                .relative()
                .w(px(148.))
                .child(open_it)
                .child(more)
                .into_any_element();
        }
        let act = transfer.and_then(|it| self.next_step(it, &file.id, &file.name, cx));
        let id = file.id.clone();
        let save = Button::new(SharedString::from(format!("download-{}", file.id)))
            .ghost()
            .small()
            .icon(Icon::new(IconName::Download).text_color(roles.text_muted))
            .tooltip("Download")
            .accessibility_label(format!("Download {}", file.name))
            .disabled(matches!(transfer, Some(Transfer::Busy)))
            .on_click(cx.listener(move |this, _, _, cx| this.transfer(&id, Wish::Save, cx)));
        h_flex()
            .id(SharedString::from(format!("file-{}", file.id)))
            .gap_1()
            .pr_2()
            .min_h(px(48.))
            .child(open_it)
            .children(act)
            .child(save)
            .child(more)
            .into_any_element()
    }
}

/// A small picture of a file, or an icon. Without a size of its own.
pub(crate) fn preview(look: &Picture, is_picture: bool, cx: &App) -> Div {
    let roles = cx.roles();
    let inside = match look {
        Picture::Ready(image) => {
            let edge = div()
                .absolute()
                .inset_0()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(picture_edge(cx));
            let image = picture(image, ObjectFit::Cover, cx);
            div().size_full().relative().child(image).child(edge)
        }
        _ => {
            let icon = match is_picture {
                true => IconName::Image,
                false => IconName::File,
            };
            let icon = Icon::new(icon).size_4().text_color(roles.text_muted);
            h_flex().size_full().justify_center().child(icon)
        }
    };
    div()
        .flex_shrink_0()
        .rounded(cx.theme().radius)
        .bg(roles.sunken)
        .child(inside)
}

/// The address of a file in Jira.
fn link_to(site: &str, id: &str, name: &str) -> String {
    let link = Url::parse(&format!("{site}/secure/attachment/{id}/"));
    let link = link.ok().and_then(|mut link| {
        link.path_segments_mut().ok()?.pop_if_empty().push(name);
        Some(link.to_string())
    });
    link.unwrap_or_else(|| site.into())
}

/// How to get all of a file, away from the screen.
enum Getting {
    InJira(String),
    /// `None` when it isn't here any more.
    Waiting(Option<NewFile>),
}

impl Getting {
    fn new(id: &str, cx: &App) -> Getting {
        match is_waiting(id) {
            true => Getting::Waiting(new_files::file(id, cx)),
            false => Getting::InJira(id.into()),
        }
    }

    /// Or why that didn't go, and whether trying again can help.
    fn bytes(&self, source: &Source) -> Result<Vec<u8>, (String, bool)> {
        let id = match self {
            Getting::InJira(id) => id.clone(),
            Getting::Waiting(file) => {
                let gone = || ("This file isn't there any more".to_string(), false);
                let file = file.as_ref().ok_or_else(gone)?;
                let bytes = new_files::bytes(&file.from, source);
                return bytes.map_err(|why| (why.to_string(), false));
            }
        };
        let file = (id, false);
        if let Some(bytes) = source.kept(&file) {
            return Ok(bytes);
        }
        source.fetch(&file).map_err(|error| {
            let why = match error {
                ApiError::Offline => "This file needs a connection".into(),
                ApiError::SignIn => "Sign in again to get this file".into(),
                ref error => error.to_string(),
            };
            (why, pictures::can_pass(&error))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::size_text;

    #[test]
    fn sizes() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_500, "1.5 KB"),
            (48_200, "48 KB"),
            (2_140_000, "2.1 MB"),
            (3_000_000_000, "3.0 GB"),
        ] {
            assert_eq!(size_text(bytes), text);
        }
    }
}
