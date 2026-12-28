//! Pictures next to each other, and what stands in the place of a web page.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, KeyDownEvent, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Media,
    wiki::{
        FilesOf,
        macros::{Gallery, Web},
    },
};

use super::MacroView;
use crate::{
    panel::{
        attachments::preview,
        rich_text::{Open, Picture, TextKind, address, text_style},
    },
    screens::Screen,
    shell::Shell,
    shortcuts::LIST,
    theme::ActiveRoles,
    ui,
    wiki::{links::with_shell, page_files::MOST_FOR_PREVIEW, rows::Rows, screens::WikiScreen},
};

/// So many pictures show at first, and so many more each time. Confluence only gives whole ones.
const STEP: usize = 24;
const WIDTH: f32 = 160.;
const HEIGHT: f32 = 120.;
const GAP: f32 = 8.;

/// What someone did with a gallery.
#[derive(Default)]
pub struct GalleryPart {
    rows: Rows,
    more: usize,
    /// The first new one after "Show more", for the keyboard.
    first_new: Option<usize>,
}

impl MacroView {
    pub(super) fn draw_gallery(
        &mut self,
        it: &Gallery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gaps = it.gaps.map(|it| self.note("gaps", it, cx));
        let title = it.title.as_ref().map(|title| {
            text_style(div(), TextKind::Heading(3), cx)
                .id("gallery-title")
                .role(Role::Heading)
                .aria_level(3_usize)
                .aria_label(title.clone())
                .child(title.clone())
        });
        let count = it.pictures.len();
        let shown = count.min(STEP + self.gallery.more);
        let id = |media: &Media| media.media_id.clone().unwrap_or_default();
        let keys = it.pictures[..shown].iter().map(|it| id(&it.file).into());
        let gone = self.gallery.rows.fit(keys, cx);
        let is_lost = gone.iter().any(|it| it.is_focused(window));
        let next = is_lost.then(|| self.gallery.rows.at());
        if let Some(at) = self.gallery.first_new.take().or(next)
            && let Some(focus) = self.gallery.rows.go_to(at)
        {
            cx.defer_in(window, move |_, window, cx| focus.focus(window, cx));
        }
        let muted = cx.roles().text_muted;
        let all: Rc<[Media]> = it.pictures.iter().map(|it| it.file.clone()).collect();
        let tiles = it.pictures[..shown].iter().enumerate().map(|(at, one)| {
            let media = &one.file;
            let size = media.file.as_ref().and_then(|it| it.size);
            let look = match size.is_some_and(|size| size > MOST_FOR_PREVIEW) {
                true => Picture::File(None),
                false => (self.around.picture)(media, cx),
            };
            let name = SharedString::from(media.name.clone().unwrap_or_default());
            let said = match one.comment.is_empty() {
                true => name.clone(),
                false => format!("{name}, {}", one.comment).into(),
            };
            let (open, to) = (
                self.around.open.clone(),
                Open::InGallery(Box::new(media.clone()), all.clone()),
            );
            let button = Button::new(("gallery-picture", at))
                .ghost()
                .h_auto()
                .p_0()
                .accessibility_label(said)
                .tooltip(name)
                .child(preview(&look, true, cx).w(px(WIDTH)).h(px(HEIGHT)))
                .on_click(move |_, window, cx| open(&to, window, cx));
            let comment = (!one.comment.is_empty()).then(|| {
                div().text_xs().text_color(muted).child(ui::clamped(
                    "gallery-comment",
                    one.comment.clone(),
                    2,
                ))
            });
            v_flex()
                .id(("gallery-tile", at))
                .w(px(WIDTH))
                .gap_1()
                .child(self.gallery.rows.button(at, button))
                .children(comment)
        });
        let tiles: Vec<_> = tiles.collect();
        let more = (shown < count).then(|| {
            Button::new("gallery-more")
                .ghost()
                .small()
                .label("Show more")
                .accessibility_label(format!("Show more, {shown} of {count} pictures"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.gallery.more += STEP;
                    this.gallery.first_new = window.last_input_was_keyboard().then_some(shown);
                    cx.notify();
                }))
        });
        let columns = it.columns.clamp(1, 100) as f32;
        let nothing = (count == 0).then(|| self.note("nothing", Gallery::EMPTY, cx));
        let name = it.title.clone().unwrap_or_else(|| "Pictures".into());
        let pictures = if count == 1 { "picture" } else { "pictures" };
        v_flex()
            .id("gallery")
            .key_context(LIST)
            .role(Role::Group)
            .aria_label(format!("{name}, {count} {pictures}"))
            .test_support()
            .w_full()
            .gap_2()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let mut event = event.clone();
                // They stand beside each other.
                let key = &mut event.keystroke.key;
                match &**key {
                    "left" => *key = "up".into(),
                    "right" => *key = "down".into(),
                    _ => {}
                }
                if this.gallery.rows.press(&event, window, cx) {
                    cx.notify();
                }
            }))
            .children(title)
            .children(nothing)
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(GAP))
                    // They go on in the next row, and earlier when there is no room.
                    .max_w(px(columns * (WIDTH + GAP) - GAP + 1.))
                    .children(tiles),
            )
            .children(more)
            .children(gaps)
            .into_any_element()
    }

    /// Nothing of it loads, or that site would know who reads this page.
    pub(super) fn draw_web(&self, it: &Web, cx: &Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let shown = address(&it.url);
        let (open, to) = (self.around.open.clone(), Open::Link(it.url.clone().into()));
        let button = Button::new("open-web")
            .small()
            .icon(IconName::ExternalLink)
            .label("Open in browser")
            .accessibility_label(format!("Open in browser: {shown}"))
            .on_click(move |_, window, cx| open(&to, window, cx));
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(ui::name("web-name", it.name.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(ui::name("web-address", shown.clone())),
            );
        h_flex()
            .id("macro-web")
            .role(Role::Group)
            .aria_label(format!("Web page, {}, {shown}", it.name))
            .test_support()
            .w_full()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .text_sm()
            .child(
                Icon::new(IconName::Globe)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(roles.text_muted),
            )
            .child(words)
            .child(button)
            .into_any_element()
    }

    /// To the list where someone can add, label, save and delete these files.
    pub(super) fn all_files(&self, of: FilesOf, cx: &Context<Self>) -> AnyElement {
        let shell = self.works.read(cx).shell.clone();
        let (to, label) = match of {
            FilesOf::Page(id) => (
                WikiScreen::PageFiles { id: id.to_string() },
                "Change or add files",
            ),
            FilesOf::Space(id) => (
                WikiScreen::SpaceFiles {
                    space: id.to_string(),
                },
                "Filter or change files",
            ),
        };
        let button = Button::new("macro-all-files")
            .ghost()
            .small()
            .label(label)
            .on_click(move |_, window, cx| {
                let to = to.clone();
                let act = move |shell: &mut Shell, window: &mut _, cx: &mut Context<Shell>| {
                    shell.go(Screen::Wiki(to), window, cx);
                };
                with_shell(&shell, act, window, cx);
            });
        h_flex().ml(px(-8.)).child(button).into_any_element()
    }
}
