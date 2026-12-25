//! What someone puts at the top of a card: a colour, or a picture that is attached. Only they see
//! it, because Jira doesn't share its own covers.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, IntoElement, ObjectFit, Pixels,
    Render, Role, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    board::{CardColour, Cover},
};

use super::BoardArea;
use crate::{
    panel::{
        attachments::{self, Attachment},
        pictures::{File, Source, can_pass, why_not},
        rich_text::{Picture, picture},
    },
    shell::Shell,
    theme::{ActiveRoles, picture_edge},
    ui::{card_colour, section},
};

const COLOUR: f32 = 24.;
const PICTURE: f32 = 120.;
/// How many are fetched at the same time.
const LANES: usize = 4;
/// Larger ones take too much memory with a board full of them, so there Jira's small picture is used.
const MOST_PIXELS: usize = 10_000_000;
/// A picture is on the board every day, so not one that takes long to get.
const LARGEST: u64 = 20_000_000;

/// The pictures of the covers that were in view.
// ponytail: they stay until the app stops, as files and not decoded. Drop the ones of boards that
// aren't open if that ever takes much memory.
#[derive(Default)]
pub struct Covers {
    files: RefCell<HashMap<File, Picture>>,
    /// Those that failed for a reason that can pass.
    again: RefCell<HashSet<File>>,
    waiting: RefCell<VecDeque<File>>,
    busy: Cell<usize>,
}

impl Covers {
    /// Has what failed without a connection be asked for again.
    pub fn try_again(&self) {
        let mut files = self.files.borrow_mut();
        for file in self.again.take() {
            files.remove(&file);
        }
    }
}

/// How high it is. The same before the picture is there, so nothing moves.
pub fn height(cover: &Cover) -> f32 {
    match cover {
        Cover::Colour(_) => COLOUR,
        Cover::Picture { .. } => PICTURE,
    }
}

/// The top of a card. `shown` is the picture, for a cover that is one.
pub fn draw(cover: &Cover, shown: Option<&Picture>, cx: &App) -> AnyElement {
    let roles = cx.roles();
    let box_of = div()
        .id("cover")
        .w_full()
        .h(px(height(cover)))
        .flex_shrink_0();
    let box_of = box_of.rounded_t(cx.theme().radius).overflow_hidden();
    match cover {
        Cover::Colour(colour) => box_of.bg(card_colour(*colour, cx).1),
        Cover::Picture { .. } => {
            let content = match shown {
                Some(Picture::Ready(image)) => {
                    let image = picture(image, ObjectFit::Cover, cx);
                    let edge = div().absolute().inset_0().border_b_1();
                    let edge = edge.border_color(picture_edge(cx));
                    // It rounds all its corners, and here the lower ones have to stay out of view.
                    let below = cx.theme().radius;
                    let image = div().w_full().h(px(PICTURE) + below).child(image);
                    let both = div().size_full().relative().child(image).child(edge);
                    both.into_any_element()
                }
                None | Some(Picture::Loading) => div().into_any_element(),
                Some(picture) => {
                    let why = match picture {
                        Picture::Missing(why) => why.clone(),
                        Picture::TooLarge => "This picture is too large to show here".into(),
                        _ => "Jirst can't show this kind of picture".into(),
                    };
                    let icon = Icon::new(IconName::ImageOff).size_4();
                    let icon = icon.text_color(roles.text_muted);
                    let middle = h_flex().id("no-cover").size_full().justify_center();
                    let middle = middle.role(Role::Image).aria_label(why.clone()).child(icon);
                    let middle = middle
                        .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx));
                    middle.into_any_element()
                }
            };
            box_of.bg(roles.sunken).child(content)
        }
    }
    .test_support()
    .into_any_element()
}

/// Jira's small picture is 200 pixels wide, which is blurry on a card.
fn get(source: &Source, file: &File) -> Result<Picture, ApiError> {
    let read = |file: &File| {
        let bytes = match source.kept(file) {
            Some(bytes) => bytes,
            None => source.fetch(file)?,
        };
        let pixels = imagesize::blob_size(&bytes).map(|it| it.width.saturating_mul(it.height));
        let is_large = pixels.is_ok_and(|pixels| pixels > MOST_PIXELS);
        Ok(match is_large {
            true => Picture::TooLarge,
            false => Picture::read(bytes),
        })
    };
    match read(file)? {
        Picture::TooLarge if !file.1 => read(&(file.0.clone(), true)),
        picture => Ok(picture),
    }
}

impl BoardArea {
    /// The picture of a cover. Gets it when it isn't here yet. `small` is for choosing one.
    pub(super) fn cover_picture(
        &self,
        attachment: &str,
        small: bool,
        cx: &mut Context<Self>,
    ) -> Picture {
        let file = (attachment.to_string(), small);
        if let Some(picture) = self.covers.files.borrow().get(&file) {
            return picture.clone();
        }
        let mut files = self.covers.files.borrow_mut();
        files.insert(file.clone(), Picture::Loading);
        self.covers.waiting.borrow_mut().push_back(file);
        self.next_cover(cx);
        Picture::Loading
    }

    fn next_cover(&self, cx: &mut Context<Self>) {
        if self.covers.busy.get() == LANES {
            return;
        }
        let Some(file) = self.covers.waiting.borrow_mut().pop_front() else {
            return;
        };
        self.covers.busy.update(|busy| busy + 1);
        let source = Source {
            reader: self.copy.reader(),
            session: self.session.clone(),
            questions: self.questions.clone(),
        };
        let wanted = file.clone();
        let getting = cx.background_spawn(async move { get(&source, &wanted) });
        cx.spawn(async move |this, cx| {
            let found = getting.await;
            let _ = this.update(cx, |this, cx| {
                let covers = &this.covers;
                covers.busy.update(|busy| busy - 1);
                let picture = found.unwrap_or_else(|error| {
                    if can_pass(&error) {
                        covers.again.borrow_mut().insert(file.clone());
                    }
                    Picture::Missing(why_not(&error))
                });
                covers.files.borrow_mut().insert(file, picture);
                this.next_cover(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The picture for the cover of a card, if it has one.
    pub(super) fn picture_of(
        &self,
        cover: Option<&Cover>,
        cx: &mut Context<Self>,
    ) -> Option<Picture> {
        match cover? {
            Cover::Colour(_) => None,
            Cover::Picture { attachment } => Some(self.cover_picture(attachment, false, cx)),
        }
    }
}

/// The list of colours and pictures to choose from.
pub struct CoverPicker {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    item: u64,
    now: Option<Cover>,
    pictures: Vec<Attachment>,
    /// Of its first control.
    pub first: FocusHandle,
    _getting: Subscription,
}

impl CoverPicker {
    fn button(
        &self,
        id: String,
        label: SharedString,
        cover: Cover,
        cx: &mut Context<Self>,
    ) -> Button {
        let is_on = self.now.as_ref() == Some(&cover);
        let item = self.item;
        Button::new(SharedString::from(id))
            .ghost()
            .p_0()
            .toggled(is_on)
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.close_floating(window, cx);
                    shell.set_cover(item, Some(cover.clone()), cx);
                });
            }))
    }
}

impl Render for CoverPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let radius = cx.theme().radius_tokens().sm;
        // The one that is chosen is smaller, with an edge around it. A button cuts off a shadow.
        let framed = |cover: &Cover, radius: Pixels, content: AnyElement| {
            let frame = div().size_full().rounded(radius);
            let frame = frame.when(self.now.as_ref() == Some(cover), |frame| {
                frame.border_2().border_color(roles.accent_text).p_0p5()
            });
            frame.child(content)
        };
        let colours = CardColour::ALL.into_iter().enumerate().map(|(at, colour)| {
            let (name, fill) = card_colour(colour, cx);
            let cover = Cover::Colour(colour);
            let square = div().size_full().rounded(radius).bg(fill);
            let square = framed(&cover, radius, square.into_any_element());
            self.button(format!("cover-{name}"), name.into(), cover, cx)
                .size_6()
                .when(at == 0, |button| button.track_focus(&self.first))
                .child(square)
        });
        let colours: Vec<_> = colours.collect();
        let area = self.area.clone();
        let pictures = self.pictures.iter().map(|file| {
            let cover = Cover::Picture {
                attachment: file.id.clone(),
            };
            let shown = area.update(cx, |area, cx| area.cover_picture(&file.id, true, cx));
            let content = match shown {
                Picture::Ready(image) => picture(&image, ObjectFit::Cover, cx).into_any_element(),
                other => {
                    let icon = match other {
                        Picture::Loading => IconName::Image,
                        _ => IconName::ImageOff,
                    };
                    let icon = Icon::new(icon).size_4();
                    icon.text_color(roles.text_muted).into_any_element()
                }
            };
            let tile = h_flex().size_full().justify_center().overflow_hidden();
            let tile = tile
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .child(content);
            let tile = framed(&cover, cx.theme().radius, tile.into_any_element());
            self.button(format!("cover-{}", file.id), file.name.clone(), cover, cx)
                .w_20()
                .h_12()
                .child(tile)
        });
        let pictures: Vec<_> = pictures.collect();
        let small = |text: &'static str| div().text_xs().text_color(roles.text_muted).child(text);
        let item = self.item;
        let remove = self.now.is_some().then(|| {
            let button = Button::new("remove-cover").ghost().small();
            let button = button.label("Remove cover");
            h_flex().child(button.on_click(cx.listener(move |this, _, window, cx| {
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.close_floating(window, cx);
                    shell.set_cover(item, None, cx);
                });
            })))
        });
        v_flex()
            .w(px(280.))
            .p_3()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Select cover"),
                    )
                    .child(small(
                        "Only you see it. Covers from Jira can't be shown here.",
                    )),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(section("Colour", cx))
                    .child(h_flex().gap_1().children(colours)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(section("Attached picture", cx))
                    .map(|part| match pictures.is_empty() {
                        true => part.child(small("There are no pictures attached")),
                        false => part.child(
                            div()
                                .id("cover-pictures")
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                // Room for the ring of the keyboard.
                                .m(px(-4.))
                                .p_1()
                                .child(h_flex().flex_wrap().gap_2().children(pictures)),
                        ),
                    }),
            )
            .children(remove)
    }
}

impl Shell {
    pub(crate) fn has_cover(&self, item: u64, cx: &App) -> bool {
        let index = self.board_area.read(cx).index();
        index.is_some_and(|index| index.cover(item).is_some())
    }

    /// Opens the colours and pictures to choose a cover from.
    pub(crate) fn choose_cover(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.id_now(item);
        let Some(shown) = self.item(item) else { return };
        let area = self.board_area.clone();
        let index = area.read(cx).index();
        let now = index.and_then(|index| index.cover(item).cloned());
        let mut pictures = attachments::read(&shown.fields["attachment"]);
        pictures.retain(|it| {
            let fits = it.size.is_none_or(|size| size <= LARGEST);
            it.is_picture && it.has_preview && fits
        });
        let shell = cx.weak_entity();
        let picker = cx.new(|cx| CoverPicker {
            shell,
            _getting: cx.observe(&area, |_, _, cx| cx.notify()),
            area,
            item,
            now,
            pictures,
            first: cx.focus_handle(),
        });
        self.float_cover(picker, window, cx);
    }

    /// Puts a cover on a card, or takes it off. Jira doesn't hear about it.
    pub(crate) fn set_cover(&mut self, item: u64, cover: Option<Cover>, cx: &mut Context<Self>) {
        // Jira can have made it while the list was open.
        let item = self.id_now(item);
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.set_cover(item, cover.as_ref()),
            None => return,
        };
        if let Err(error) = saved {
            return self.say(format!("Can't save the cover: {error}"), cx);
        }
        let key = self.key_now(item);
        self.board_area.update(cx, |area, cx| {
            area.show_changes(item, Some(key), None, cx);
            let is_hidden = area.open.as_ref().is_some_and(|open| !open.view.covers);
            // Someone who chooses one wants to see it.
            if cover.is_some() && is_hidden {
                area.change_view(|view| view.covers = true, cx);
            }
        });
    }
}
