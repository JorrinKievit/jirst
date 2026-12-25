//! The files of a work item: listing, opening and saving them.

use std::{
    fmt::Display,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, ObjectFit, Role, SharedString, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{adf::Media, api::ApiError, files};
use serde_json::Value;

use super::{
    Content, Open, Panel, ROWS, date_text, more, part, pictures,
    rich_text::{Picture, picture},
    time_of,
    viewer::Viewer,
};
use crate::{
    theme::{ActiveRoles, picture_edge, ring},
    ui::name,
};

pub(crate) struct Attachment {
    pub id: String,
    pub name: SharedString,
    pub size: Option<u64>,
    created: Option<DateTime<Utc>>,
    /// Whether it can be shown large in Jirst.
    pub is_picture: bool,
    /// Whether Jira has a small picture of it.
    pub has_preview: bool,
}

/// The newest first.
pub(crate) fn read(all: &Value) -> Vec<Attachment> {
    let all = all.as_array().into_iter().flatten();
    let all = all.filter_map(|file| {
        let kind = file["mimeType"].as_str().unwrap_or_default();
        Some(Attachment {
            id: file["id"].as_str()?.into(),
            name: file["filename"]
                .as_str()
                .unwrap_or("Attachment")
                .to_string()
                .into(),
            size: file["size"].as_u64(),
            created: time_of(&file["created"]),
            is_picture: kind.starts_with("image/") && !kind.contains("svg"),
            has_preview: file["thumbnail"].is_string(),
        })
    });
    let mut all: Vec<Attachment> = all.collect();
    all.sort_by_key(|file| std::cmp::Reverse(file.created));
    all
}

/// What someone wants with a file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Wish {
    /// Only saves and shows a file that could be a program.
    Open,
    /// Saves it in Downloads.
    Save,
    /// Also shows it in its folder, because a click that seems to do nothing is confusing.
    SaveAndShow,
}

/// How far that is.
pub(super) enum Transfer {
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
    fn text(&self, file: &str) -> SharedString {
        match self {
            Transfer::Busy => "Getting this file…".into(),
            Transfer::Failed { why, .. } => why.clone(),
            Transfer::Saved(path) => match path.file_name().unwrap_or_default().to_string_lossy() {
                name if name == file => "Saved in Downloads".into(),
                name => format!("Saved in Downloads as {name}").into(),
            },
        }
    }
}

fn size_text(bytes: u64) -> String {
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

fn show_in_folder(path: &Path, cx: &App) {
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
        // Whatever asks for it: Jira's word that a file is a picture doesn't make it one.
        let wish = match wish {
            Wish::Open if !files::may_open(&name) => Wish::SaveAndShow,
            wish => wish,
        };
        self.transfers.insert(id.into(), Transfer::Busy);
        cx.notify();
        let (source, downloads) = (self.source(), self.downloads.clone());
        let attachment = id.to_string();
        let working = cx.background_spawn(async move {
            let file = (attachment, false);
            let bytes = match source.kept(&file) {
                Some(bytes) => bytes,
                None => source.fetch(&file).map_err(|error| {
                    let why = match error {
                        ApiError::Offline => "This file needs a connection".into(),
                        ApiError::SignIn => "Sign in again to get this file".into(),
                        ref error => error.to_string(),
                    };
                    (why, pictures::can_pass(&error))
                })?,
            };
            let failed = |what: &str, error: &dyn Display| (format!("{what}: {error}"), true);
            if wish != Wish::Open {
                let folder = downloads.ok_or(("Jirst can't find Downloads".to_string(), false))?;
                let saved = files::save(&folder, &name, &bytes);
                return saved.map_err(|error| failed("Can't save this file", &error));
            }
            let folder = source.session.db_path.parent().unwrap_or(".".as_ref());
            // Not after signing out has emptied that folder.
            let written = source
                .reader
                .read(|| files::write_opened(folder, &file.0, &name, &bytes));
            let written = written.ok_or(("Jirst is closing".to_string(), false))?;
            written.map_err(|error| failed("Can't open this file", &error))
        });
        let id = id.to_string();
        // This goes on when someone looks at another work item.
        cx.spawn(async move |this, cx| {
            let done = working.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(path) if wish == Wish::Open => {
                        cx.open_with_system(&path);
                        this.transfers.remove(&id);
                    }
                    Ok(path) => {
                        if wish == Wish::SaveAndShow {
                            show_in_folder(&path, cx);
                        }
                        this.transfers.insert(id, Transfer::Saved(path));
                    }
                    Err((why, can_pass)) => {
                        let why = why.into();
                        let failed = Transfer::Failed {
                            why,
                            wish,
                            can_pass,
                        };
                        this.transfers.insert(id, failed);
                    }
                }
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
        Viewer::open(cx.entity(), open.pictures.clone(), all, at, window, cx);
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
            let id = pictures.attachment(media)?.clone();
            let is_large = matches!(pictures.of(media), Picture::TooLarge);
            let mut all = open.content.as_ref()?.attachments.iter();
            all.any(|file| file.id == id).then_some((id, is_large))
        });
        match found {
            Some((id, true)) => self.transfer(&id, Wish::Open, cx),
            Some((id, false)) => self.press(&id, window, cx),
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
        let shown = content.attachments.iter().take(open.view.attachments);
        let rows: Vec<_> = shown.map(|file| self.attachment(open, file, cx)).collect();
        let left = total - rows.len();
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
        let count = crate::ui::section(total.to_string(), cx).into_any_element();
        let attachments = part("Attachments", Some(count), cx)
            .child(v_flex().mx_neg_2().children(rows))
            .children(more);
        Some(attachments.into_any_element())
    }

    /// How far getting a file is.
    pub(super) fn state(
        &self,
        id: &'static str,
        transfer: &Transfer,
        file: &SharedString,
        cx: &App,
    ) -> AnyElement {
        let text = transfer.text(file);
        let has_failed = matches!(transfer, Transfer::Failed { .. });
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
            .child(name("text", text))
            .into_any_element()
    }

    /// The button for what someone can do after getting a file, or after that failed.
    pub(super) fn next_step(
        &self,
        id: &str,
        file: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        // Next to the button of the file and not in it, because that can't have another one inside.
        let button = |name: &str, label: &'static str| {
            Button::new(SharedString::from(format!("{name}-{id}")))
                .link()
                .xsmall()
                .label(label)
                .accessibility_label(format!("{label}: {file}"))
        };
        match self.transfers.get(id)? {
            Transfer::Busy => None,
            Transfer::Failed {
                wish,
                can_pass: true,
                ..
            } => {
                let (id, wish) = (id.to_string(), *wish);
                let again = button("again", "Try again");
                Some(again.on_click(cx.listener(move |this, _, _, cx| {
                    this.transfer(&id, wish, cx);
                })))
            }
            Transfer::Failed { .. } => {
                let open = button("browser", "Open in browser");
                Some(open.on_click(cx.listener(|this, _, _, cx| cx.open_url(&this.url()))))
            }
            Transfer::Saved(path) => {
                let path = path.clone();
                let show = button("folder", "Show in folder");
                Some(show.on_click(move |_, _, cx| show_in_folder(&path, cx)))
            }
        }
    }

    fn attachment(&self, open: &Open, file: &Attachment, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let preview = match open.pictures.borrow().file(&file.id, true) {
            Picture::Ready(image) if file.has_preview => {
                let edge = div()
                    .absolute()
                    .inset_0()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(picture_edge(cx));
                let image = picture(&image, ObjectFit::Cover, cx);
                div().size_full().relative().child(image).child(edge)
            }
            _ => {
                let icon = match file.is_picture {
                    true => IconName::Image,
                    false => IconName::File,
                };
                let icon = Icon::new(icon).size_4().text_color(roles.text_muted);
                h_flex().size_full().justify_center().child(icon)
            }
        };
        let preview = div()
            .w_12()
            .h_9()
            .flex_shrink_0()
            .rounded(cx.theme().radius)
            .bg(roles.sunken)
            .child(preview);
        let size = file.size.map(size_text);
        let about = size.into_iter().chain(file.created.map(date_text));
        let about = about.collect::<Vec<_>>().join(" · ");
        let transfer = self.transfers.get(&file.id);
        let state = transfer.map(|it| self.state("state", it, &file.name, cx));
        let act = self.next_step(&file.id, &file.name, cx);
        let said = transfer.map_or(about.clone().into(), |it| it.text(&file.name));
        let id = file.id.clone();
        let open_it = h_flex()
            .id(SharedString::from(format!("attachment-{}", file.id)))
            .role(Role::Button)
            .aria_label(file.name.clone())
            .aria_description(said)
            .test_support()
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .gap_2p5()
            .px_2()
            .py_1p5()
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
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(name("name", file.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(state.unwrap_or_else(|| name("about", about))),
                    ),
            )
            .a11y_disabled(false);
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
            .into_any_element()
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
