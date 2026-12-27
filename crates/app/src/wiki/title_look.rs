//! What makes a page easy to recognise: an emoji, a header picture and its width.

use std::{fs, path::PathBuf, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, DragMoveEvent, Empty, Entity, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Role, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    api::MAX_FILE,
    edits::mark_in,
    wiki::{
        Content, Cover, Store,
        edits::{FileBytes, FileError},
    },
};

use super::{
    actions::{Refusal, plainly},
    edit::NOT_NOW,
    page::PageView,
    pick::{self, Choice, Found, Look, Source},
    tree::letters,
};
use crate::{
    editor::insert::find_emoji,
    new_files,
    panel::rich_text::{Picture, strip},
    shell::Shell,
    shortcuts,
    theme::{ActiveRoles, ring},
};

const HIGH: Pixels = px(180.);
/// Beside other things there is less room.
const LOW: Pixels = px(120.);
const DIALOG: f32 = 640.;
/// How far one press of an arrow moves the picture, in percent.
const STEP: f64 = 5.;

pub fn is_wide(content: &Content) -> bool {
    let extras = content.extras.as_ref();
    extras.is_some_and(|it| it.wide == Some(true))
}

pub fn turn_width(shell: &mut Shell, id: u64, _: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let wide = !is_wide(&target.content);
    let said = match wide {
        true => "This page has the full width now, for everyone",
        false => "This page has the normal width now, for everyone",
    };
    let act = move |store: &mut Store, now| plainly(store.set_width(id, wide, now));
    shell.change_content(id, Some(said.into()), act, cx);
}

// The emoji.

const NO_EMOJI: &str = "none";

/// As Confluence writes it.
fn code_of(emoji: &str) -> String {
    let codes = emoji.chars().map(|it| format!("{:x}", u32::from(it)));
    codes.collect::<Vec<_>>().join("-")
}

pub fn choose_emoji(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let now = target.content.extras.and_then(|it| it.emoji);
    let current = now.clone();
    let known = move |typed: &str, cx: &App| {
        let mut all: Vec<Choice> = Vec::new();
        if let Some(sign) = current.as_deref().and_then(letters)
            && typed.is_empty()
        {
            all.push(Choice {
                id: NO_EMOJI.into(),
                name: "No emoji".into(),
                hint: Some(format!("Takes {sign} away").into()),
                look: Look::Icon(IconName::X),
                is_on: false,
            });
        }
        let found = find_emoji(typed, cx).into_iter().filter_map(|it| {
            let code = code_of(it.as_str());
            // One that the tree couldn't show.
            letters(&code)?;
            Some(Choice {
                is_on: current.as_ref() == Some(&code),
                id: code,
                name: it.name().into(),
                hint: None,
                look: Look::Emoji(it.as_str().into()),
            })
        });
        all.extend(found);
        Found { all, note: None }
    };
    let weak = cx.weak_entity();
    let source = Source {
        hint: "Search an emoji",
        label: "Emoji in the title".into(),
        known: Rc::new(known),
        ask: None,
        stays: false,
        choose: Rc::new(move |it, _, cx| {
            let emoji = (it.id != NO_EMOJI).then_some(it.id);
            let said = match &emoji {
                Some(_) => format!("The title has the emoji {} now", it.name),
                None => "Removed the emoji".into(),
            };
            let _ = weak.update(cx, |shell, cx| {
                let act = move |store: &mut Store, now| {
                    plainly(store.set_emoji(id, emoji.as_deref(), now))
                };
                shell.change_content(id, Some(said), act, cx);
            });
        }),
    };
    pick::open("Emoji in the title", source, window, cx);
}

// The header picture.

fn is_web(id: &str) -> bool {
    id.starts_with("http://") || id.starts_with("https://")
}

/// How many pixels a picture has.
fn size_of(picture: &Picture) -> Option<(f32, f32)> {
    let Picture::Ready(image) = picture else {
        return None;
    };
    let size = imagesize::blob_size(image.bytes()).ok()?;
    let is_real = size.width > 0 && size.height > 0;
    is_real.then_some((size.width as f32, size.height as f32))
}

/// Why it can't be a header.
fn problem_of(picture: &Picture) -> Option<SharedString> {
    match picture {
        Picture::Ready(_) | Picture::Loading => None,
        Picture::TooLarge => Some("This picture is too large".into()),
        Picture::Missing(why) => Some(why.clone()),
        Picture::File(_) | Picture::Film(_) => Some("Jirst can't show this kind of file".into()),
    }
}

fn not_here(why: &str) -> String {
    format!("There is no header picture here: {why}.")
}

impl PageView {
    /// The header picture as far as it is here.
    fn cover_picture(&self, cover: &Cover, cx: &App) -> Picture {
        if mark_in(&cover.id).is_some() {
            // It isn't in Confluence yet.
            return match &self.new_cover {
                Some((id, picture)) if *id == cover.id => picture.clone(),
                _ => Picture::Loading,
            };
        }
        let media = adf::Media {
            media_id: Some(cover.id.clone()),
            ..adf::Media::default()
        };
        self.media.read(cx).known.borrow_mut().look(&media)
    }

    fn cover(&self) -> Option<&Cover> {
        self.about
            .as_ref()?
            .target
            .content
            .extras
            .as_ref()?
            .cover
            .as_ref()
    }

    /// Reads a header picture that waits to go to Confluence.
    pub(super) fn load_new_cover(&mut self, cx: &mut Context<Self>) {
        let id = self.cover().map(|it| it.id.clone());
        let Some((id, mark)) = id.and_then(|id| Some((id.clone(), mark_in(&id)?.to_string())))
        else {
            self.new_cover = None;
            return;
        };
        if self.new_cover.as_ref().is_some_and(|it| it.0 == id) {
            return;
        }
        self.new_cover = Some((id.clone(), Picture::Loading));
        let reading = self
            .copy
            .read_soon(move |store| store.file_bytes(&mark), cx);
        cx.spawn(async move |this, cx| {
            let bytes = reading.await.ok().flatten().flatten();
            let picture = bytes.map_or_else(
                || Picture::Missing("it shows once Confluence has it".into()),
                Picture::read,
            );
            let _ = this.update(cx, |this, cx| {
                if let Some(new) = this.new_cover.as_mut().filter(|it| it.0 == id) {
                    new.1 = picture;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// How large the preview in the dialog is.
const PREVIEW: (Pixels, Pixels) = (px(605.), px(140.));

/// Whether part of a picture of this shape is out of sight in the preview.
fn can_move((width, height): (f32, f32)) -> bool {
    PREVIEW.0.as_f32() * height / width > PREVIEW.1.as_f32() + 1.
}

/// Above everything else of the page.
pub fn cover(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let cover = page.cover()?;
    let roles = cx.roles();
    let line = |text: String| {
        let line = div()
            .id("no-header-picture")
            .role(Role::Note)
            .aria_label(text.clone())
            .test_support();
        let line = line.pt_4().text_xs().text_color(roles.text_muted);
        Some(line.child(text).into_any_element())
    };
    if is_web(&cover.id) {
        return line(
            "The header picture of this page is on another site. The browser shows it.".into(),
        );
    }
    let picture = page.cover_picture(cover, cx);
    if let Some(why) = problem_of(&picture) {
        return line(not_here(&why));
    }
    let drawn = match (&picture, size_of(&picture)) {
        (Picture::Ready(image), Some(size)) => {
            Some(strip(image, size, cover.position, cx).into_any_element())
        }
        _ => None,
    };
    let room = div()
        .id("header-picture")
        .role(Role::Image)
        .aria_label("Header picture")
        .test_support()
        .mt_4()
        .w_full()
        .h(if page.is_narrow() { LOW } else { HIGH })
        .overflow_hidden()
        .bg(roles.sunken)
        .children(drawn);
    Some(room.into_any_element())
}

/// Being dragged up or down.
struct Held;

struct CoverDialog {
    shell: WeakEntity<Shell>,
    id: u64,
    /// It has the picture of now, when it is open.
    page: Option<Entity<PageView>>,
    was: Option<Cover>,
    /// A file on this computer.
    chosen: Option<(PathBuf, Picture)>,
    position: f64,
    /// Where the pointer took it, and its position then.
    held: Option<(Pixels, f64)>,
    focus: FocusHandle,
    problem: Option<SharedString>,
    _choosing: Task<()>,
}

pub fn open_cover(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let was = target.content.extras.and_then(|it| it.cover);
    let mut pages = shell.wiki_pages().into_iter();
    let page = pages.find(|it| it.read(cx).id == id);
    let weak = cx.weak_entity();
    let view = cx.new(|cx: &mut Context<CoverDialog>| {
        if let Some(page) = &page {
            // Its picture can still be on its way.
            cx.observe(page, |_, _, cx| cx.notify()).detach();
        }
        CoverDialog {
            shell: weak,
            id,
            page,
            position: was.as_ref().map_or(50., |it| it.position),
            was,
            chosen: None,
            held: None,
            focus: cx.focus_handle().tab_stop(true),
            problem: None,
            _choosing: Task::ready(()),
        }
    });
    pick::dialog("Header picture".into(), DIALOG, view, window, cx);
}

/// Reads a file that someone chose, away from the screen.
fn read_file(path: &PathBuf) -> Result<Picture, String> {
    let size = fs::metadata(path).map_err(|why| format!("Can't read this file: {why}"))?;
    if size.len() > MAX_FILE {
        return Err("This file is too large".into());
    }
    let bytes = fs::read(path).map_err(|why| format!("Can't read this file: {why}"))?;
    let picture = Picture::read(bytes);
    match problem_of(&picture) {
        None => Ok(picture),
        Some(_) if matches!(picture, Picture::File(_)) => {
            Err("This isn't a picture. Choose a PNG, JPEG, GIF or WebP file".into())
        }
        Some(why) => Err(why.to_string()),
    }
}

/// Where it is after a move by so many pixels. Pulling it down shows what is higher.
fn pulled(position: f64, by: f32, hidden: f32) -> f64 {
    if hidden <= 0. {
        return position;
    }
    (position - f64::from(by / hidden) * 100.).clamp(0., 100.)
}

impl CoverDialog {
    fn choose(&mut self, cx: &mut Context<Self>) {
        let asking = new_files::choose(cx);
        self._choosing = cx.spawn(async move |this, cx| {
            let Some(path) = asking.await.into_iter().next() else {
                return;
            };
            let file = path.clone();
            let read = cx.background_spawn(async move { read_file(&file) }).await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(picture) => {
                        this.chosen = Some((path, picture));
                        this.position = 50.;
                        this.problem = None;
                    }
                    Err(why) => this.problem = Some(why.into()),
                }
                cx.notify();
            });
        });
    }

    fn picture(&self, cx: &App) -> Option<Picture> {
        if let Some((_, picture)) = &self.chosen {
            return Some(picture.clone());
        }
        let cover = self.was.as_ref().filter(|it| !is_web(&it.id))?;
        Some(self.page.as_ref()?.read(cx).cover_picture(cover, cx))
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, position) = (self.id, self.position);
        let chosen = self.chosen.take().map(|it| it.0);
        let was = self.was.clone();
        window.close_dialog(cx);
        let act = move |store: &mut Store, now| {
            let Some(path) = chosen else {
                let cover = was.map(|it| Cover { position, ..it });
                return plainly(store.set_cover(id, cover.as_ref(), now));
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let file = (&*name, FileBytes::Path(&path));
            match store.set_new_cover(id, file, position, now) {
                Ok(done) => done.map_err(Refusal::from),
                Err(FileError::Store(_)) => Err(Refusal::Said(NOT_NOW.into())),
                Err(why) => Err(Refusal::Said(why.to_string())),
            }
        };
        let said = "Changed the header picture".to_string();
        let _ = self.shell.update(cx, |shell, cx| {
            shell.change_content(id, Some(said), act, cx);
        });
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.close_dialog(cx);
        let act = move |store: &mut Store, now| plainly(store.set_cover(id, None, now));
        let _ = self.shell.update(cx, |shell, cx| {
            shell.change_content(id, Some("Removed the header picture".into()), act, cx);
        });
    }

    fn press(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let size = self.picture(cx).as_ref().and_then(size_of);
        if event.keystroke.modifiers.modified() || !size.is_some_and(can_move) {
            return;
        }
        self.position = match event.keystroke.key.as_str() {
            "up" | "left" => self.position - STEP,
            "down" | "right" => self.position + STEP,
            "home" => 0.,
            "end" => 100.,
            _ => return,
        }
        .clamp(0., 100.);
        cx.stop_propagation();
        cx.notify();
    }

    /// The part that will show, to move up and down.
    fn preview(&self, picture: &Picture, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let room = div()
            .w_full()
            .h(PREVIEW.1)
            .overflow_hidden()
            .bg(roles.sunken);
        let (Picture::Ready(image), Some(size)) = (picture, size_of(picture)) else {
            let text = match problem_of(picture) {
                Some(why) => not_here(&why),
                None => "Getting the picture…".into(),
            };
            let line = div().p_3().text_sm().text_color(roles.text_muted);
            return room.child(line.child(text)).into_any_element();
        };
        let moved = move |this: &mut Self,
                          event: &DragMoveEvent<Held>,
                          _: &mut Window,
                          cx: &mut Context<Self>| {
            let Some((from, position)) = this.held else {
                return;
            };
            let room = event.bounds.size;
            let high = room.width.as_f32() * size.1 / size.0;
            let hidden = high - room.height.as_f32();
            let by = (event.event.position.y - from).as_f32();
            this.position = pulled(position, by, hidden);
            cx.notify();
        };
        let ring = ring(roles.accent_text, 2.);
        let position = self.position.round();
        div()
            .id("move-picture")
            .role(Role::Slider)
            .aria_label("Which part of the picture shows")
            .aria_value(format!("{position}% from the top"))
            .aria_numeric_value(position)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .test_support()
            .key_context(shortcuts::LIST)
            .track_focus(&self.focus)
            .focus_visible(|it| it.shadow(vec![ring]))
            .cursor_row_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.held = Some((event.position.y, this.position));
                }),
            )
            .on_drag(Held, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(cx.listener(moved))
            .on_key_down(cx.listener(Self::press))
            .child(room.child(strip(image, size, self.position, cx)))
            .into_any_element()
    }
}

impl Render for CoverDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let picture = self.picture(cx);
        let size = picture.as_ref().and_then(size_of);
        let can_move = size.is_some_and(can_move);
        // The buttons stay where they are when someone chooses one.
        let preview = match &picture {
            Some(it) => self.preview(it, cx),
            None => div()
                .w_full()
                .h(PREVIEW.1)
                .bg(roles.sunken)
                .into_any_element(),
        };
        let about = match (&self.was, &self.chosen) {
            _ if can_move => {
                "Drag the picture up or down, or use the arrow keys. Everyone sees it above the page."
            }
            _ if size.is_some() => {
                "All of the picture fits, so there is nothing to move. Everyone sees it above the \
                 page."
            }
            (Some(it), None) if is_web(&it.id) => {
                "The picture of now is on another site. You can choose another one here."
            }
            (Some(_), None) if self.page.is_none() => {
                "Open the page to move the picture that it has. You can choose another one here."
            }
            (Some(_), None) => "",
            _ => "Choose a picture of at least 1100 pixels wide. Everyone sees it above the page.",
        };
        let has_moved = self
            .was
            .as_ref()
            .is_some_and(|it| it.position != self.position);
        let choose = Button::new("choose-picture")
            .icon(IconName::Image)
            .label(match picture {
                Some(_) => "Choose another",
                None => "Choose a picture",
            })
            .on_click(cx.listener(|this, _, _, cx| this.choose(cx)));
        let remove = self.was.is_some().then(|| {
            Button::new("remove-picture")
                .ghost()
                .label("Remove")
                .accessibility_label("Remove the header picture")
                .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))
        });
        let cancel = Button::new("cancel-picture")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let apply = Button::new("apply-picture")
            .primary()
            .label("Apply")
            .disabled(self.chosen.is_none() && !(has_moved && can_move))
            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)));
        v_flex()
            .id("header-picture-dialog")
            .test_support()
            .gap_3()
            .child(preview)
            .child(div().text_sm().text_color(roles.text_muted).child(about))
            // There is always room for it.
            .child(
                div()
                    .min_h_5()
                    .text_sm()
                    .text_color(roles.danger)
                    .child(pick::says(
                        "picture-problem",
                        self.problem.clone().unwrap_or_default(),
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(choose)
                    .children(remove)
                    .child(div().flex_1())
                    .child(cancel)
                    .child(apply),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulling_a_picture() {
        // A hand that goes down 50 of the 200 hidden pixels.
        assert_eq!(pulled(50., 50., 200.), 25.);
        assert_eq!(pulled(50., -50., 200.), 75.);
        assert_eq!(pulled(10., 500., 200.), 0.);
        // Nothing is hidden, so nothing moves.
        assert_eq!(pulled(50., 50., 0.), 50.);
    }

    #[test]
    fn too_wide_to_move() {
        assert!(can_move((1600., 900.)));
        assert!(!can_move((5000., 500.)));
    }

    #[test]
    fn code_of_an_emoji() {
        assert_eq!(code_of("😀"), "1f600");
        let flag = code_of("🇳🇱");
        assert_eq!(flag, "1f1f3-1f1f1");
        assert_eq!(letters(&flag).unwrap(), "🇳🇱");
    }
}
