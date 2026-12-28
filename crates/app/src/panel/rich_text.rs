//! Draws rich text from Jira: descriptions, comments and fields.
//!
//! It asks nobody anything: pictures come from [`Around::picture`], and whatever is pressed goes to
//! [`Around::open`]. The functions with sizes and boxes are here for the editor too, so nothing
//! moves when you start to edit.

mod caret;
mod code;
mod copying;
mod headings;
pub mod layouts;
mod letters;
mod macros;
mod reader;
mod wide;
mod words;

use std::{
    cell::{self, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Bounds, Div, ElementId, Entity, FocusHandle, FontWeight, Image, ImageFormat,
    IntoElement, MouseButton, ObjectFit, Pixels, Point, Role, ScrollHandle, SharedString, Stateful,
    Styled, StyledImage, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::Button,
        h_flex,
        scroll::{Scrollbar, ScrollbarMode},
        tooltip::Tooltip,
        v_flex,
    },
    div, img, point,
    prelude::*,
    px, relative, rems, size,
};
use jirst_core::{
    adf::{self, Align, Block, Cell, Inline, Macro, Marks, Media, PanelKind, Task, Width},
    edits::mark_in,
    wiki::macros::list_of,
};
use serde_json::Value;
use url::Url;

pub(crate) use self::headings::aligned;
#[allow(unused_imports, reason = "for the editor")]
pub use self::words::{AROUND, Commented, Look, link, marks, missing, raised_or_lowered, special};
pub(crate) use self::{
    layouts::{BETWEEN, COLUMNS_FROM, FULL, TEXT, WIDE, Widths, shares},
    reader::EdgeFn,
    wide::{NUMBERS, widths},
};
pub use self::{
    macros::{Macros, Seat, Shown, name as macro_name, variable_of},
    reader::Reader,
};
use self::{
    reader::{Goal, Page},
    words::{Extra, Line, Words},
};
pub use self::{
    wide::AtBottom,
    words::{with_keys_elsewhere, with_menu_at_pointer, with_other_ways},
};
use crate::{
    new_files,
    theme::{ActiveRoles, chosen_background, chosen_line, mono, picture_edge, ring},
    ui::READING,
    window_tabs::InTab,
};

/// A picture with more pixels isn't decoded: this many already take 200 MB of memory.
const MOST_PIXELS: usize = 50_000_000;
/// The narrowest a column gets. A table that needs more room than there is scrolls sideways.
pub const COLUMN: f32 = 100.;
/// The column with row numbers takes one part of the width, every other column this many.
pub const PARTS: usize = 3;
/// Deeper lists stay below each other, or there would be no room left for their text.
pub const DEEPEST: usize = 6;
/// What is nested deeper isn't drawn. Every level takes room on the stack, and Windows gives a
/// program 1 MB of it.
const MOST_LEVELS: usize = 12;

/// Something in the text that was pressed.
#[derive(Clone, PartialEq)]
pub enum Open {
    /// A web page or mail address. Only safe ones, but it can be a work item of this site.
    Link(SharedString),
    /// The same, with words that look like the address of somewhere else.
    FalseLink(SharedString),
    /// A picture or file.
    Media(Box<Media>),
    /// A picture of a gallery, with all pictures of that.
    InGallery(Box<Media>, Rc<[Media]>),
    /// Something Jirst can't show or change, in the browser: this address, or the work item itself.
    Browser(Option<SharedString>),
    /// Words or a picture with comments, by the ids of those.
    Comments(Vec<String>),
    /// Someone, by their account id.
    Person(SharedString),
}

/// Another way to open a link than a plain press.
#[derive(Clone, Copy, PartialEq)]
pub enum Beside {
    /// In the side panel.
    Side,
    /// Behind what is in there.
    Behind,
    /// In a tab of the window.
    Tab(InTab),
    /// With a menu, at this place.
    Menu(Point<Pixels>),
}

pub type OpenFn = dyn Fn(&Open, &mut Window, &mut App);
pub type BesideFn = dyn Fn(&Open, Beside, &mut Window, &mut App);
/// Gets which task of the document was pressed, for [`jirst_core::adf::tick`].
pub type TickFn = dyn Fn(usize, &mut Window, &mut App);
type PictureFn = dyn Fn(&Media, &App) -> Picture;
type AboutFileFn = dyn Fn(&Media) -> Option<SharedString>;
type AttachmentFn = dyn Fn(&str) -> Option<String>;
type SyncedFn = dyn Fn(&str, &mut App) -> Synced;
type TitleFn = dyn Fn(&str) -> Option<Title>;
/// Gets what stands behind the `#` of the address of a heading.
pub type HeadingFn = dyn Fn(&str, &mut Window, &mut App);

/// What a copy of a synced block shows.
#[derive(Clone)]
pub enum Synced {
    There(Rc<Source>),
    /// Another thread looks for it.
    Waits,
    /// Jirst doesn't have it, or this person can't see it.
    Missing,
}

impl Synced {
    pub fn source(self) -> Option<Rc<Source>> {
        match self {
            Synced::There(it) => Some(it),
            Synced::Waits | Synced::Missing => None,
        }
    }
}

/// The work item or page that has the content of a synced block.
pub struct Source {
    /// Its key or title.
    pub key: SharedString,
    /// `None` while Jira doesn't have it.
    pub url: Option<SharedString>,
    /// When it changed last, in words.
    pub changed: Option<SharedString>,
    /// Whether this person may change it there, as far as Jirst knows.
    pub may_edit: bool,
    /// To put in another text.
    pub document: Value,
    pub blocks: Rc<[Block]>,
}

/// What to show instead of the address of something on this site.
#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    pub text: String,
    /// Of a work item: its name, and its colour as Jira calls it.
    pub status: Option<(String, &'static str)>,
}

/// What rich text needs from the screen it is on.
pub struct Around {
    /// Called for every frame, so it only looks up what is already there. Not called for pictures
    /// on other sites.
    pub picture: Box<PictureFn>,
    pub open: Rc<OpenFn>,
    /// What to say below the name of a file: its size, or how far getting it is. Called for every
    /// frame.
    pub about_file: Box<AboutFileFn>,
    /// Opens a link in another way. Without it, every press is a plain one.
    pub beside: Option<Rc<BesideFn>>,
    /// The attachment behind the id of a picture, as far as Jira has it.
    pub attachment: Box<AttachmentFn>,
    /// The source of a copy of a synced block, by the id in the copy. Called for every frame.
    pub synced: Box<SyncedFn>,
    /// The title behind an address, as far as Jirst has it. Called for every frame.
    pub title: Box<TitleFn>,
    /// Whether an address is that of a page that doesn't exist yet. Called for every frame.
    pub is_missing: Box<dyn Fn(&str) -> bool>,
    /// `picture` knows the files that Atlassian doesn't have yet too. Otherwise those are Jira's.
    pub has_new_files: bool,
    /// Whether [`Open::Browser`] can open the work item itself: not in a form without one, and not
    /// when Jira doesn't have it yet.
    pub has_page: cell::Cell<bool>,
    /// Works out macros. Without an answer they are a box with their name and what is in them.
    pub macros: Option<Rc<dyn Macros>>,
    /// Copies the link to a heading. Only on a page.
    pub on_heading: Option<Rc<HeadingFn>>,
    /// How to show that words have the comment with this id: not when it is solved. Called for
    /// every frame.
    pub comments: Box<dyn Fn(&str) -> Commented>,
    /// The day it is, for tasks that are late. Without it none is.
    pub today: Box<dyn Fn() -> Option<NaiveDate>>,
    /// Whether a mention opens the profile of that person, and shows their card.
    pub has_profiles: bool,
}

/// For a document without pictures. One that is there anyway shows as a file with its name.
impl Default for Around {
    fn default() -> Around {
        Around {
            picture: Box::new(|_, _| Picture::File(None)),
            open: Rc::new(|_, _, _| ()),
            about_file: Box::new(|_| None),
            beside: None,
            attachment: Box::new(|_| None),
            synced: Box::new(|_, _| Synced::Missing),
            title: Box::new(|_| None),
            is_missing: Box::new(|_| false),
            has_new_files: false,
            has_page: cell::Cell::new(false),
            macros: None,
            on_heading: None,
            comments: Box::new(|_| Commented::Not),
            today: Box::new(|| None),
            has_profiles: false,
        }
    }
}

impl Around {
    /// Where a synced block can be changed: the work item or page with its source, or this one.
    pub fn page_of(&self, source: Option<&Source>) -> Option<Open> {
        match source {
            Some(source) => source.url.clone().map(|url| Open::Browser(Some(url))),
            None => self.has_page.get().then_some(Open::Browser(None)),
        }
    }
}

/// How far a picture is. It takes the same room in every state, so nothing moves. Only a picture
/// that is too small for words grows when it can't be shown.
#[derive(Clone)]
pub enum Picture {
    Loading,
    Ready(Arc<Image>),
    /// It would take too much memory.
    TooLarge,
    /// It is another kind of file, with its name if that isn't in the text.
    File(Option<SharedString>),
    /// A frame of a film. Another program plays it.
    Film(Arc<Image>),
    /// Why it isn't there.
    Missing(SharedString),
}

impl Picture {
    /// Looks at the first bytes only. A picture is decoded when it is drawn.
    pub fn read(bytes: Vec<u8>) -> Picture {
        use imagesize::ImageType;
        let format = match imagesize::image_type(&bytes) {
            Ok(ImageType::Png) => ImageFormat::Png,
            Ok(ImageType::Jpeg) => ImageFormat::Jpeg,
            Ok(ImageType::Gif) => ImageFormat::Gif,
            Ok(ImageType::Webp) => ImageFormat::Webp,
            Ok(ImageType::Bmp) => ImageFormat::Bmp,
            Ok(ImageType::Tiff) => ImageFormat::Tiff,
            Ok(ImageType::Ico) => ImageFormat::Ico,
            _ => return Picture::File(None),
        };
        let Ok(size) = imagesize::blob_size(&bytes) else {
            return Picture::Missing("This picture is damaged".into());
        };
        let whole = size.width.saturating_mul(size.height);
        // All pictures of an animation are decoded at once, each as large as the whole.
        let pixels = match format {
            ImageFormat::Gif => {
                let frames = gif_frames(&bytes).into_iter();
                let pixels = frames.fold(0, |sum: usize, one| sum.saturating_add(one.max(whole)));
                pixels.max(whole)
            }
            ImageFormat::Webp => {
                // By chance there can be more of these than frames, but never fewer.
                let frames = bytes.windows(4).filter(|at| at == b"ANMF").count();
                whole.saturating_mul(frames.max(1))
            }
            _ => whole,
        };
        if pixels > MOST_PIXELS {
            return Picture::TooLarge;
        }
        Picture::Ready(Arc::new(Image::from_bytes(format, bytes)))
    }
}

/// The pixels of every picture in a gif. It goes from block to block, as a decoder does.
fn gif_frames(bytes: &[u8]) -> Vec<usize> {
    let colors = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 3 << ((flags & 7) + 1),
    };
    // Data is in pieces with their length in front, and a piece of nothing at the end.
    let after_data = |mut at: usize| loop {
        match bytes.get(at) {
            None | Some(0) => return at + 1,
            Some(length) => at += 1 + usize::from(*length),
        }
    };
    let mut frames = Vec::new();
    let mut at = 13 + bytes.get(10).map_or(0, |flags| colors(*flags));
    loop {
        match bytes.get(at) {
            Some(0x21) => at = after_data(at + 2),
            Some(0x2c) => {
                let Some(head) = bytes.get(at..at + 10) else {
                    return frames;
                };
                let side = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
                frames.push(side(5) * side(7));
                // The first piece can be empty without being the end.
                let first = at + 11 + colors(head[9]);
                let length = bytes.get(first).copied().unwrap_or(0);
                at = after_data(first + 1 + usize::from(length));
            }
            _ => return frames,
        }
    }
}

/// Draws a picture in the room it gets. Only while it is near the screen: decoded pictures are large.
pub fn picture(image: &Arc<Image>, fit: ObjectFit, cx: &App) -> impl IntoElement + use<> {
    drawn(image, fit, cx.theme().radius, Box::new(|room| room), cx)
}

/// A strip of a picture as wide as its room. `position` says how far down the strip is, from 0 to 100.
/// What draws this has to hide what is outside of it.
pub fn strip(
    image: &Arc<Image>,
    (wide, high): (f32, f32),
    position: f64,
    cx: &App,
) -> impl IntoElement + use<> {
    let place = move |room: Bounds<Pixels>| {
        let scale = (room.size.width / px(wide)).max(room.size.height / px(high));
        let whole = size(px(wide) * scale, px(high) * scale);
        let hidden = whole.height - room.size.height;
        let left = room.left() - (whole.width - room.size.width) / 2.;
        let top = room.top() - hidden * (position as f32 / 100.);
        Bounds::new(point(left, top), whole)
    };
    drawn(image, ObjectFit::Fill, px(0.), Box::new(place), cx)
}

fn drawn(
    image: &Arc<Image>,
    fit: ObjectFit,
    radius: Pixels,
    place: Box<dyn Fn(Bounds<Pixels>) -> Bounds<Pixels>>,
    cx: &App,
) -> impl IntoElement + use<> {
    let roles = cx.roles();
    let damaged = move || {
        h_flex()
            .size_full()
            .justify_center()
            .child(
                Icon::new(IconName::ImageOff)
                    .size_4()
                    .text_color(roles.text_muted),
            )
            .into_any_element()
    };
    let image = image.clone();
    canvas(
        move |bounds, window, cx| {
            // Decoded pictures are large, so only those on the screen are, and one screen
            // around it. GPUI keeps them until someone says they can go.
            let near = window.viewport_size().height;
            let near = window.content_mask().bounds.dilate(near);
            if !near.intersects(&bounds) {
                return None;
            }
            let bounds = place(bounds);
            let kept = image.clone();
            window.use_keyed_state(("decoded", image.id()), cx, move |_, cx| {
                kept.claim_asset(cx);
                cx.on_release(|kept: &mut Arc<Image>, cx| kept.clone().release_asset(cx))
                    .detach();
                kept
            });
            let mut picture = img(image)
                // An animation needs it.
                .id("picture")
                .size_full()
                // Without it, a tall picture gets higher than its room.
                .aspect_ratio(bounds.size.width / bounds.size.height)
                .rounded(radius)
                .object_fit(fit)
                .with_fallback(damaged)
                .into_any_element();
            picture.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            Some(picture)
        },
        |_, picture, window, cx| {
            if let Some(mut picture) = picture {
                picture.paint(window, cx);
            }
        },
    )
    .size_full()
}

/// What stands in the place of something Jirst can't show. `kind` is Jira's name for it.
fn cannot_show(kind: &str) -> String {
    let mut name = String::new();
    for letter in kind.chars() {
        if letter.is_uppercase() {
            name.push(' ');
        }
        name.extend(letter.to_lowercase());
    }
    format!("Jirst can't show this yet ({})", name.trim_start())
}

/// An address as people read it, with the name of the site as the browser reads it. What stands in
/// front of that name is left out: it can look like another site.
pub fn address(url: &str) -> SharedString {
    /// A site that exists has at most 253 letters.
    const LONGEST: usize = 300;
    let web = Url::parse(url).ok();
    let web = web.filter(|web| matches!(web.scheme(), "http" | "https"));
    let Some((web, (_, rest))) = web.as_ref().zip(url.split_once(':')) else {
        return cut(url, LONGEST).into();
    };
    let rest = rest.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let port = web
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    let site = web.host_str().unwrap_or_default();
    let address = format!("{}://{site}{port}{}", web.scheme(), &rest[end..]);
    cut(&address, LONGEST).into()
}

fn cut(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

/// A long file name without its middle. Names often differ at the end, and the end says what it is.
fn short_name(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    match letters.len() {
        0..=22 => name.into(),
        count => {
            let (start, end) = (&letters[..11], &letters[count - 10..]);
            start.iter().chain(&['…']).chain(end).collect()
        }
    }
}

/// The kinds of text that have a size of their own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Body,
    /// From 1 to 6, as in Jira.
    Heading(u8),
    Code,
}

/// How much larger than usual the text is, for someone who presents it.
fn scale(window: &Window) -> f32 {
    window.rem_size() / px(16.)
}

/// Gives text its size, weight and line height.
pub fn text_style<E: Styled>(text: E, kind: TextKind, cx: &App) -> E {
    let muted = cx.roles().text_muted;
    let heading = |text: E| {
        text.font_weight(FontWeight::SEMIBOLD)
            .line_height(relative(1.4))
    };
    match kind {
        TextKind::Body => text.text_sm().line_height(relative(READING)),
        TextKind::Heading(0 | 1) => heading(text).text_lg(),
        TextKind::Heading(2) => heading(text).text_base(),
        TextKind::Heading(3) => heading(text).text_sm(),
        TextKind::Heading(4) => heading(text).text_sm().text_color(muted),
        TextKind::Heading(5) => heading(text).text_xs(),
        TextKind::Heading(_) => heading(text).text_xs().text_color(muted),
        TextKind::Code => text
            .text_sm()
            .line_height(relative(READING))
            .font_family(mono(cx))
            .whitespace_nowrap(),
    }
}

/// The first or last block that is drawn for this one. That is another one for columns.
fn edge(block: &Block, last: bool) -> &Block {
    let Block::Layout { columns, .. } = block else {
        return block;
    };
    let mut blocks = columns.iter().flat_map(|column| &column.blocks);
    let found = if last {
        blocks.next_back()
    } else {
        blocks.next()
    };
    found.map_or(block, |found| edge(found, last))
}

/// The room between two blocks. A heading belongs to what is below it.
pub fn gap(above: Option<&Block>, below: &Block) -> Pixels {
    match (above.map(|it| edge(it, true)), edge(below, false)) {
        (None, _) => px(0.),
        (Some(Block::Heading { .. }), Block::Heading { .. }) => px(8.),
        (_, Block::Heading { level: 0..=2, .. }) => px(20.),
        (_, Block::Heading { .. }) => px(16.),
        (Some(Block::Heading { .. }), _) => px(4.),
        // What a list says is often announced by the line above it.
        (Some(Block::Paragraph { .. }), Block::List { .. }) => ITEM_GAP,
        _ => px(8.),
    }
}

/// The room between two items of a list.
pub const ITEM_GAP: Pixels = px(4.);

/// How far the text of a list is from its edge. All numbers of a list take the same room.
pub fn indent(first: Option<u64>, items: usize) -> Pixels {
    let digits = first.map_or(0, |first| {
        let last = first.saturating_add(items as u64);
        last.to_string().len()
    });
    px(24_f32.max(digits as f32 * 8. + 12.))
}

/// What is in front of an item: Jira has another kind for every level.
pub fn marker(first: Option<u64>, index: usize, depth: usize) -> String {
    let Some(first) = first else {
        return ["•", "◦", "▪"][depth % 3].into();
    };
    let number = first.saturating_add(index as u64);
    let number = match depth % 3 {
        1 => letters(number),
        2 => roman(number),
        _ => None,
    }
    .unwrap_or_else(|| number.to_string());
    number + "."
}

/// How much lower a marker is when its item starts with a box, so it is next to the text in there.
pub fn marker_top(first: Option<&Block>) -> Pixels {
    match first {
        Some(
            Block::Code { .. }
            | Block::Panel { .. }
            | Block::Decisions(_)
            | Block::Unknown { .. }
            | Block::Macro(_)
            | Block::Chart(_),
        ) => px(8.),
        _ => px(0.),
    }
}

/// 1 is a, 27 is aa. Only as long as it fits in front of the item.
fn letters(mut number: u64) -> Option<String> {
    if !(1..=26 * 27).contains(&number) {
        return None;
    }
    let mut out = String::new();
    while number > 0 {
        number -= 1;
        out.insert(0, char::from(b'a' + (number % 26) as u8));
        number /= 26;
    }
    Some(out)
}

fn roman(mut number: u64) -> Option<String> {
    if !(1..=17).contains(&number) {
        return None;
    }
    let mut out = String::new();
    for (worth, letters) in [(10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while number >= worth {
            out += letters;
            number -= worth;
        }
    }
    Some(out)
}

pub fn quote(cx: &App) -> Div {
    v_flex()
        .pl_3()
        .border_l_2()
        .border_color(cx.roles().line_input)
}

pub fn code(cx: &App) -> Div {
    div()
        .rounded(cx.theme().radius)
        .bg(cx.roles().sunken)
        .px_3()
        .py_2()
}

/// A coloured box with an icon. The text goes in a child that takes the rest of the width.
/// Give it an id: the icon has the same one in every panel of this kind.
pub fn panel(kind: &PanelKind, cx: &App) -> Div {
    let roles = cx.roles();
    let icon = |icon, name: &'static str, color| {
        let icon = Icon::new(icon).size_4().text_color(color);
        div()
            .id(name)
            .role(Role::Image)
            .aria_label(name)
            .child(icon)
    };
    let (tint, icon) = match kind {
        PanelKind::Info => (
            roles.info_tint,
            Some(icon(IconName::Info, "Info", roles.info)),
        ),
        PanelKind::Note => {
            let icon = icon(IconName::StickyNote, "Note", roles.note);
            (roles.note_tint, Some(icon))
        }
        PanelKind::Tip => {
            let icon = icon(IconName::Lightbulb, "Tip", roles.success);
            (roles.success_tint, Some(icon))
        }
        PanelKind::Success => {
            let icon = icon(IconName::CircleCheck, "Success", roles.success);
            (roles.success_tint, Some(icon))
        }
        PanelKind::Warning => {
            let icon = icon(IconName::TriangleAlert, "Warning", roles.warning);
            (roles.warning_tint, Some(icon))
        }
        PanelKind::Error => {
            let icon = icon(IconName::CircleX, "Error", roles.danger);
            (roles.danger_tint, Some(icon))
        }
        PanelKind::Custom { icon, colour } => {
            let tint = colour.as_deref();
            let tint = tint.and_then(|color| chosen_background(color, cx));
            let icon = icon.clone().map(|icon| {
                // An emoji is wider than an icon, and the texts start at one line.
                let icon = h_flex().w_4().justify_center().child(icon);
                div().id("icon").child(icon)
            });
            (tint.unwrap_or(roles.sunken), icon)
        }
    };
    let icon = icon.map(|icon| {
        text_style(div(), TextKind::Body, cx)
            .flex_shrink_0()
            // The height of a line of text, so the icon is in the middle of the first one.
            .h(rems(0.875 * READING))
            .flex()
            .items_center()
            .child(icon)
    });
    h_flex()
        .items_start()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(cx.theme().radius)
        .bg(tint)
        .children(icon)
}

/// A cell of a table. The table itself has the line above and the one on the left.
pub fn cell(header: bool, cx: &App) -> Div {
    let roles = cx.roles();
    div()
        .min_w_0()
        .px_2()
        .py_1p5()
        .border_r_1()
        .border_b_1()
        .border_color(roles.line)
        .when(header, |cell| {
            cell.bg(roles.sunken).font_weight(FontWeight::SEMIBOLD)
        })
}

/// Where a cell is: the first column and row, and how many it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    column: usize,
    row: usize,
    columns: usize,
    rows: usize,
}

/// The place of every cell, row by row, and which columns there are: one in which no cell starts
/// can't be seen, but would take room.
fn places(rows: &[Vec<Cell>]) -> (Vec<Place>, Vec<usize>) {
    /// As in browsers. More is a mistake.
    const WIDEST: usize = 1000;
    let mut places = Vec::new();
    // The first row that is free again, per column.
    let mut free: Vec<usize> = Vec::new();
    for (row, cells) in rows.iter().enumerate() {
        let mut column = 0;
        for cell in cells {
            while free.get(column).is_some_and(|free| *free > row) {
                column += 1;
            }
            let wanted = usize::from(cell.columns).clamp(1, WIDEST);
            // Not over a cell that comes down from a row above.
            let taken = |at: &usize| free.get(*at).is_some_and(|free| *free > row);
            let end = (column..column + wanted).find(taken);
            let end = end.unwrap_or(column + wanted);
            let height = usize::from(cell.rows).clamp(1, rows.len() - row);
            free.resize(free.len().max(end), 0);
            free[column..end].fill(row + height);
            places.push(Place {
                column,
                row,
                columns: end - column,
                rows: height,
            });
            column = end;
        }
    }
    let starts: HashSet<usize> = places.iter().map(|place| place.column).collect();
    let mut before = Vec::with_capacity(free.len() + 1);
    let mut count = 0;
    for column in 0..=free.len() {
        before.push(count);
        count += usize::from(starts.contains(&column));
    }
    for place in &mut places {
        let end = before[place.column + place.columns];
        place.column = before[place.column];
        place.columns = end - place.column;
    }
    let mut starts: Vec<_> = starts.into_iter().collect();
    starts.sort_unstable();
    (places, starts)
}

/// A document. `blocks` come from [`jirst_core::adf::read`], once for every version of the text.
#[derive(IntoElement)]
pub struct RichText {
    id: ElementId,
    blocks: Rc<[Block]>,
    around: Rc<Around>,
    still: bool,
    /// Macros show what they work out.
    has_macros: bool,
    like_a_page: bool,
    tick: Option<Rc<TickFn>>,
    places: Option<Rc<RefCell<Vec<Bounds<Pixels>>>>>,
    page: Option<OfPage>,
}

/// What only a page has.
struct OfPage {
    reader: Entity<Reader>,
    width: Width,
    label: Option<SharedString>,
    above: Option<Rc<EdgeFn>>,
    below: Option<Rc<EdgeFn>>,
}

impl RichText {
    /// A page that fills its place and scrolls by itself. The reader has its text.
    pub fn page(
        id: impl Into<ElementId>,
        reader: &Entity<Reader>,
        around: Rc<Around>,
        cx: &App,
    ) -> RichText {
        let mut text = RichText::new(id, reader.read(cx).blocks().clone(), around);
        text.page = Some(OfPage {
            reader: reader.clone(),
            width: Width::Text,
            label: None,
            above: None,
            below: None,
        });
        text
    }

    /// How wide the lines of a page are.
    pub fn width(mut self, width: Width) -> RichText {
        if let Some(page) = &mut self.page {
            page.width = width;
        }
        self
    }

    /// What a screen reader calls a page: its title.
    pub fn label(mut self, title: impl Into<SharedString>) -> RichText {
        if let Some(page) = &mut self.page {
            page.label = Some(title.into());
        }
        self
    }

    /// What scrolls along above the text of a page, such as its title.
    pub fn above(
        mut self,
        draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> RichText {
        if let Some(page) = &mut self.page {
            page.above = Some(Rc::new(draw));
        }
        self
    }

    /// The same below it, such as the comments.
    pub fn below(
        mut self,
        draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> RichText {
        if let Some(page) = &mut self.page {
            page.below = Some(Rc::new(draw));
        }
        self
    }

    /// The id is for one document: what is unfolded or scrolled in it belongs to that.
    pub fn new(id: impl Into<ElementId>, blocks: Rc<[Block]>, around: Rc<Around>) -> RichText {
        RichText {
            id: id.into(),
            blocks,
            around,
            still: false,
            has_macros: false,
            like_a_page: false,
            tick: None,
            places: None,
            page: None,
        }
    }

    /// Where each block of the document itself is, with the room above it.
    pub fn tells_places(mut self, places: Rc<RefCell<Vec<Bounds<Pixels>>>>) -> RichText {
        self.places = Some(places);
        self
    }

    /// Makes the boxes of its tasks something to press.
    pub fn on_tick(mut self, tick: Option<Rc<TickFn>>) -> RichText {
        self.tick = tick;
        self
    }

    /// Pictures stand where they do on a page, as large as someone made them.
    pub fn like_a_page(mut self, is_so: bool) -> RichText {
        self.like_a_page = is_so;
        self
    }

    /// Only shows, so the keyboard passes by. The editor has blocks that are selected as one.
    pub fn still(mut self) -> RichText {
        self.still = true;
        self
    }

    /// Still, but with what the macros of the page show.
    pub fn still_with_macros(mut self) -> RichText {
        self.has_macros = true;
        self.still()
    }
}

impl RenderOnce for RichText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(page) = self.page {
            let page = Page {
                id: self.id,
                reader: page.reader,
                around: self.around,
                tick: self.tick,
                width: page.width,
                label: page.label,
                above: page.above,
                below: page.below,
            };
            return page.draw(window, cx);
        }
        let mut draw = Draw::new(self.id.clone(), self.around, window, cx);
        draw.still = self.still;
        draw.has_macros = self.has_macros || !self.still;
        draw.like_a_page = self.like_a_page;
        draw.tick = self.tick;
        draw.places = self.places;
        let blocks = draw.blocks(&self.blocks, 0);
        text_style(blocks, TextKind::Body, cx)
            .id(self.id)
            // A press puts the focus here. Without a focus, Ctrl+C would reach nothing.
            .when(!self.still, |text| text.focusable())
            .text_color(cx.roles().text)
            .test_support()
            .into_any_element()
    }
}

/// Opens an expand, or closes it.
type Turn = Box<dyn Fn(&mut App)>;

/// Goes through a document from top to bottom.
struct Draw<'a> {
    id: ElementId,
    around: Rc<Around>,
    still: bool,
    /// Macros show what they work out.
    has_macros: bool,
    like_a_page: bool,
    tick: Option<Rc<TickFn>>,
    count: usize,
    /// Per kind, for what stays between frames: a new paragraph above it doesn't change this one.
    counts: HashMap<&'static str, usize>,
    levels: usize,
    /// In the content of a copy. Another copy in there isn't looked up, because the two can have
    /// each other.
    in_copy: bool,
    places: Option<Rc<RefCell<Vec<Bounds<Pixels>>>>>,
    page: Option<OnPage>,
    window: &'a mut Window,
    cx: &'a mut App,
}

/// Where it is on a page.
#[derive(Clone)]
struct OnPage {
    reader: Entity<Reader>,
    /// The id of the block.
    block: u64,
    /// How many lines and headings came before in this block.
    line: usize,
    heading: usize,
    /// The room there is here. Close enough to choose the widths of a table.
    width: Pixels,
}

/// The words of a line of the text itself, with titles for addresses.
fn said(inlines: &[Inline], around: &Around, cx: &App) -> Words {
    let named = with_titles(inlines, around, cx);
    let extra = Extra {
        comments: &*around.comments,
        is_missing: &*around.is_missing,
        late_before: None,
        has_profiles: around.has_profiles,
    };
    Words::new(named.as_deref().unwrap_or(inlines), &extra, cx)
}

/// A line with a title in the place of an address, and what a macro says in its place. `None` when
/// there are none. Words that someone gave a link stay.
fn with_titles(inlines: &[Inline], around: &Around, cx: &App) -> Option<Vec<Inline>> {
    let instead = instead(inlines, around, cx);
    if instead.iter().all(Option::is_none) {
        return None;
    }
    let all = inlines.iter().zip(instead);
    let all = all.flat_map(|(inline, instead)| instead.unwrap_or_else(|| vec![inline.clone()]));
    Some(all.collect())
}

/// What shows in the place of each part of a line, if that is something else.
fn instead(inlines: &[Inline], around: &Around, cx: &App) -> Vec<Option<Vec<Inline>>> {
    let title = |inline: &Inline| {
        let url = match inline {
            Inline::Link { url } => url,
            Inline::Text { text, marks } => marks.link.as_ref().filter(|url| *url == text)?,
            _ => return None,
        };
        let title = (around.title)(url)?;
        let marks = Marks {
            link: Some(url.clone()),
            ..Marks::default()
        };
        let text = title.text;
        let mut all = vec![Inline::Text { text, marks }];
        if let Some((text, colour)) = title.status {
            all.push(Inline::Text {
                text: "  ".into(),
                marks: Marks::default(),
            });
            all.push(Inline::Status {
                text,
                colour: colour.into(),
            });
        }
        Some(all)
    };
    let instead = |inline: &Inline| match inline {
        Inline::Macro(it) => {
            let said = around.macros.as_ref()?.inline(it, cx)?.into_iter();
            // It can be the address of a work item.
            let said = said.flat_map(|it| title(&it).unwrap_or_else(|| vec![it]));
            Some(said.collect())
        }
        _ => title(inline),
    };
    inlines.iter().map(instead).collect()
}

impl<'a> Draw<'a> {
    fn new(id: ElementId, around: Rc<Around>, window: &'a mut Window, cx: &'a mut App) -> Draw<'a> {
        Draw {
            id,
            around,
            still: false,
            has_macros: true,
            like_a_page: false,
            tick: None,
            count: 0,
            counts: HashMap::new(),
            levels: 0,
            in_copy: false,
            places: None,
            page: None,
            window,
            cx,
        }
    }

    /// Draws something in a place that is this much narrower.
    fn narrower<T>(&mut self, by: Pixels, draw: impl FnOnce(&mut Self) -> T) -> T {
        let change = |draw: &mut Self, by: Pixels| {
            if let Some(page) = &mut draw.page {
                page.width -= by;
            }
        };
        change(self, by);
        let drawn = draw(self);
        change(self, -by);
        drawn
    }

    /// Passes over blocks that aren't drawn.
    fn skip(&mut self, blocks: &[Block]) {
        if let Some(page) = self.page.as_mut().filter(|_| !self.in_copy) {
            reader::skip(page, blocks);
        }
    }

    /// What the page scrolls to, when it is in this block.
    fn goal(&self) -> Option<Goal> {
        let page = self.page.as_ref()?;
        page.reader.read(self.cx).goal(page.block)
    }

    fn next(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    fn next_of(&mut self, kind: &'static str) -> usize {
        let count = self.counts.entry(kind).or_default();
        *count += 1;
        *count
    }

    /// Something that stays between frames, for one part of the document.
    fn state<S: 'static>(
        &mut self,
        name: String,
        first: impl FnOnce(&mut gpui_kit::Context<S>) -> S,
    ) -> Entity<S> {
        let id = ElementId::from((self.id.clone(), name));
        if let Some(page) = &self.page {
            return Reader::keep(&page.reader, (page.block, id), first, self.cx);
        }
        self.window.use_keyed_state(id, self.cx, |_, cx| first(cx))
    }

    fn blocks(&mut self, blocks: &[Block], depth: usize) -> Div {
        let mut all = v_flex().w_full().min_w_0();
        if self.levels == MOST_LEVELS && !blocks.is_empty() {
            self.skip(blocks);
            return all.child(self.unknown("deep nesting"));
        }
        self.levels += 1;
        let mut above = None;
        let places = self.places.take();
        for (index, block) in blocks.iter().enumerate() {
            let drawn = self.block(block, depth);
            let room = gap(above, block) * scale(self.window);
            let drawn = div().w_full().pt(room).child(drawn);
            all = all.child(match places.clone() {
                Some(places) => drawn
                    .on_prepaint(move |bounds, _, _| {
                        let mut places = places.borrow_mut();
                        places.truncate(index);
                        places.push(bounds);
                    })
                    .into_any_element(),
                None => drawn.into_any_element(),
            });
            above = Some(block);
        }
        self.levels -= 1;
        all
    }

    fn line(&mut self, mut words: Words) -> Line {
        if self.still {
            words.press_nothing();
        }
        let id = ("line", self.next());
        let line = Line::new(id, words, self.around.open.clone(), self.cx);
        line.beside(self.around.beside.clone())
    }

    /// Has the macros in a line worked out.
    fn near(&mut self, inlines: &[Inline]) {
        let around = self.around.clone();
        let Some(macros) = around.macros.as_ref().filter(|_| !self.still) else {
            return;
        };
        for inline in inlines {
            if let Inline::Macro(it) = inline {
                macros.near(it, self.cx);
            }
        }
    }

    /// Words of the text itself, which count as a line of it.
    fn text(&mut self, inlines: &[Inline]) -> Line {
        self.near(inlines);
        let words = said(inlines, &self.around, self.cx);
        self.own_line(words, inlines, false)
    }

    /// A line of the text itself. `inlines` are what it was made from.
    fn own_line(&mut self, words: Words, inlines: &[Inline], is_heading: bool) -> Line {
        let goal = self.goal().and_then(|goal| match goal {
            Goal::Heading(wanted) => {
                let here = self.page.as_ref().map(|it| it.heading);
                (is_heading && here == Some(wanted)).then_some(0)
            }
            goal => {
                let named = with_titles(inlines, &self.around, self.cx);
                // A title takes the place of what has the goal.
                let part = |all: &[Inline]| all.iter().position(|it| goal.is(it));
                let start = part(inlines).map(|_| 0);
                let named = named.as_deref().unwrap_or(inlines);
                part(named).map(|at| words.start_of(at)).or(start)
            }
        });
        let line = self.line(words);
        if self.page.is_none() {
            // In a macro of a page.
            return line.spoken(!is_heading && self.around.macros.is_some());
        }
        // What is in a copy isn't text of this page.
        let Some(page) = self.page.as_mut().filter(|_| !self.in_copy) else {
            return line.spoken(!is_heading);
        };
        page.line += 1;
        line.on_page(words::OnPage {
            reader: page.reader.clone(),
            at: (page.block, page.line - 1),
            goal,
            numbered: false,
            is_spoken: !is_heading,
            is_late: false,
        })
    }

    /// The macro in a paragraph with nothing else, when its result isn't a line. Confluence saves a
    /// content tree and a search box like that.
    fn alone<'b>(&self, inlines: &'b [Inline]) -> Option<&'b Macro> {
        let macros = self.around.macros.as_ref().filter(|_| !self.still)?;
        let is_blank = |it: &Inline| match it {
            Inline::Text { text, .. } => text.trim().is_empty(),
            Inline::Break => true,
            _ => false,
        };
        let mut all = inlines.iter().filter(|it| !is_blank(it));
        let (Some(Inline::Macro(one)), None) = (all.next(), all.next()) else {
            return None;
        };
        let is_line = !macros.is_block(one, self.cx) && macros.inline(one, self.cx).is_some();
        let is_line = is_line || one.anchor().is_some();
        (!is_line).then_some(one)
    }

    fn block(&mut self, block: &Block, depth: usize) -> AnyElement {
        if let Block::Paragraph { text, .. } = block
            && let Some(one) = self.alone(text)
        {
            self.skip(std::slice::from_ref(block));
            return self.a_macro(one, depth);
        }
        match block {
            Block::Paragraph { text, look } => match self.page {
                Some(_) => self.aligned(text, look),
                None => self.text(text).into_any_element(),
            },
            Block::Heading { level, text, look } => self.heading(*level, text, look),
            Block::List { first, items } => self.list(*first, items, depth).into_any_element(),
            Block::Tasks(tasks) => self.tasks(tasks).into_any_element(),
            Block::Decisions(decisions) => self.decisions(decisions).into_any_element(),
            Block::Code { .. } if self.page.is_some() => self.code_on_page(block),
            Block::Code { text, .. } => {
                let line = self.line(Words::plain(text));
                // The room around the text scrolls with it, or it looks cut off in the box.
                let line = div().flex_none().px_3().py_2().child(line);
                let line = self.sideways("code", "Code", div().flex().child(line));
                text_style(code(self.cx).p_0(), TextKind::Code, self.cx)
                    .child(line)
                    .into_any_element()
            }
            Block::Quote(blocks) => {
                let blocks = self.narrower(px(14.), |draw| draw.blocks(blocks, depth));
                quote(self.cx).child(blocks).into_any_element()
            }
            Block::Panel { kind, blocks } => {
                // Its edges, and the icon.
                let blocks = self.narrower(px(48.), |draw| draw.blocks(blocks, depth));
                panel(kind, self.cx)
                    .id(("panel", self.next()))
                    .child(blocks.flex_1())
                    .into_any_element()
            }
            Block::Expand { title, blocks, .. } => self.expand(title, blocks, depth),
            Block::Table { .. } if self.page.is_some() => self.table_on_page(block, depth),
            Block::Table { rows, numbered, .. } => self.table(rows, *numbered, depth),
            Block::Media(all) => self.media(all).into_any_element(),
            Block::Rule => {
                let line = div().h_px().w_full().bg(self.cx.roles().line);
                div().py_2().child(line).into_any_element()
            }
            Block::Synced { id, blocks } => self.synced(id, blocks.as_deref(), depth),
            Block::Layout { columns, .. } => self.columns(columns, depth),
            Block::Card {
                url,
                source: Some(source),
                ..
            } if self.around.macros.is_some()
                && !self.still
                && let Some(list) = list_of(url.as_deref(), source) =>
            {
                let shown = self.a_macro(&list, depth);
                self.skip(std::slice::from_ref(block));
                shown
            }
            Block::Card {
                url: Some(url),
                embed,
                ..
            } if !self.still
                && let Some(macros) = self.around.macros.clone()
                && let Some(one) = macros.card(url, *embed) =>
            {
                let shown = self.a_macro(&one, depth);
                // Its address is a line for who counts them.
                self.skip(std::slice::from_ref(block));
                shown
            }
            Block::Card { url: Some(url), .. } => self
                .text(&[Inline::Link { url: url.clone() }])
                .into_any_element(),
            Block::Card {
                url: None, embed, ..
            } => {
                let kind = if *embed { "embedCard" } else { "blockCard" };
                self.unknown(kind).into_any_element()
            }
            Block::Macro(it) | Block::Chart(it) => self.a_macro(it, depth),
            Block::Unknown { kind, .. } => self.unknown(kind).into_any_element(),
        }
    }

    fn list(&mut self, first: Option<u64>, items: &[Vec<Block>], depth: usize) -> Div {
        let muted = self.cx.roles().text_muted;
        let width = indent(first, items.len()) * scale(self.window);
        let items = items.iter().enumerate().map(|(index, item)| {
            let marker = h_flex()
                .w(width)
                .pr_2()
                .flex_shrink_0()
                .justify_end()
                .pt(marker_top(item.first()))
                .text_color(muted)
                .child(marker(first, index, depth));
            let item = self.narrower(width, |draw| draw.blocks(item, depth + 1));
            let item = item.flex_1();
            h_flex().items_start().child(marker).child(item)
        });
        let items: Vec<_> = items.collect();
        v_flex()
            .gap(ITEM_GAP)
            .when(depth >= DEEPEST, |list| list.ml(-width))
            .children(items)
    }

    fn tasks(&mut self, tasks: &[Task]) -> Div {
        let roles = self.cx.roles();
        let tasks = tasks.iter().map(|task| {
            let (icon, name) = match task.done {
                true => (IconName::SquareCheck, "Done"),
                false => (IconName::Square, "To do"),
            };
            let id = ("task", self.next());
            let mark = h_flex().id(id).h(rems(0.875 * READING)).flex_shrink_0();
            let mark = match self.tick.clone() {
                Some(tick) => {
                    let at = task.at;
                    let (color, words) = match task.done {
                        true => (roles.accent_text, adf::words(&task.text)),
                        false => (roles.line_input, adf::words(&task.text)),
                    };
                    mark.role(Role::CheckBox)
                        .aria_label(words)
                        .aria_toggled(match task.done {
                            true => gpui_kit::accesskit::Toggled::True,
                            false => gpui_kit::accesskit::Toggled::False,
                        })
                        .tab_index(0)
                        // Easier to hit, and in the same place.
                        .px_1()
                        .mx(px(-4.))
                        .rounded(self.cx.theme().radius)
                        .cursor_pointer()
                        .hover(|mark| mark.bg(roles.hover))
                        .focus_visible(|mark| {
                            mark.bg(roles.hover)
                                .shadow(vec![ring(roles.accent_text, 2.)])
                        })
                        .child(Icon::new(icon).size_4().text_color(color))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            tick(at, window, cx);
                        })
                        .test_support()
                        .a11y_disabled(false)
                        .into_any_element()
                }
                // Muted, because pressing it does nothing.
                None => mark
                    .role(Role::Image)
                    .aria_label(name)
                    .child(Icon::new(icon).size_4().text_color(roles.text_muted))
                    // Nor does it do what a press on the text does.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .test_support()
                    .into_any_element(),
            };
            let depth = usize::from(task.depth).min(DEEPEST);
            let is_goal = self.goal() == Some(reader::Goal::Task(task.at));
            let page = self.page.as_ref().filter(|_| is_goal);
            let goal = page.map(|page| reader::finds(&page.reader));
            let text = self.task(task);
            let text = div().flex_1().min_w_0().children(goal).child(text);
            h_flex()
                .items_start()
                .gap_2()
                .pl(px(depth as f32 * 24. + 4.))
                .child(mark)
                .child(text)
        });
        v_flex().gap(ITEM_GAP).children(tasks.collect::<Vec<_>>())
    }

    fn decisions(&mut self, decisions: &[Vec<Inline>]) -> Div {
        let roles = self.cx.roles();
        let radius = self.cx.theme().radius;
        let decisions = decisions.iter().map(|decision| {
            let mark = h_flex()
                .id(("decision", self.next()))
                .role(Role::Image)
                .aria_label("Decision")
                .h(rems(0.875 * READING))
                .flex_shrink_0()
                .child(
                    Icon::new(IconName::Milestone)
                        .size_4()
                        .text_color(roles.success),
                );
            let text = div().flex_1().min_w_0().child(self.text(decision));
            h_flex()
                .items_start()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(radius)
                .bg(roles.sunken)
                .child(mark)
                .child(text)
        });
        v_flex()
            .gap(ITEM_GAP)
            .children(decisions.collect::<Vec<_>>())
    }

    /// A box that scrolls sideways by itself when its content is wider.
    fn sideways(
        &mut self,
        name: &'static str,
        label: impl Into<SharedString>,
        content: Div,
    ) -> Div {
        let scrolls = self.scroll_of(name);
        self.sideways_in(scrolls, name, label, content)
    }

    /// How far the next part with this name is scrolled, and its focus.
    fn scroll_of(&mut self, name: &'static str) -> (usize, Entity<(ScrollHandle, FocusHandle)>) {
        let index = self.next_of(name);
        let kept = self.state(format!("{name}-{index}"), |cx| {
            (ScrollHandle::new(), cx.focus_handle().tab_stop(true))
        });
        (index, kept)
    }

    fn sideways_in(
        &mut self,
        (index, kept): (usize, Entity<(ScrollHandle, FocusHandle)>),
        name: &'static str,
        label: impl Into<SharedString>,
        content: Div,
    ) -> Div {
        const STEP: Pixels = px(40.);
        let label = label.into();
        let (scroll, focus) = kept.read(self.cx).clone();
        let is_wide = scroll.max_offset().x > px(0.);
        let is_focused = focus.is_focused(self.window) && self.window.last_input_was_keyboard();
        let area = content
            .id((name, index))
            .w_full()
            .overflow_x_scroll()
            // The wheel is for the whole text. Shift turns it sideways.
            .restrict_scroll_to_axis()
            .track_scroll(&scroll)
            .when(is_wide && !self.still, |area| {
                let scroll = scroll.clone();
                area.role(Role::Group)
                    .aria_label(label)
                    .track_focus(&focus)
                    .on_key_down(move |event, window, cx| {
                        let step = match event.keystroke.key.as_str() {
                            _ if event.keystroke.modifiers.modified() => return,
                            "left" => STEP,
                            "right" => -STEP,
                            _ => return,
                        };
                        let at = scroll.offset();
                        let x = (at.x + step).clamp(-scroll.max_offset().x, px(0.));
                        scroll.set_offset(point(x, at.y));
                        window.refresh();
                        cx.stop_propagation();
                    })
            })
            .test_support()
            // Tab scrolls to it.
            .a11y_disabled(false);
        let scrollbar = Scrollbar::horizontal(&scroll)
            .id((name, index))
            // `AtBottom` moves it.
            .viewport_from_layout()
            .mode(ScrollbarMode::Always);
        // Only after the layout it is known if it fits.
        let check = canvas(
            move |_, window, _| {
                if (scroll.max_offset().x > px(0.)) != is_wide {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| (),
        );
        let ring = self.cx.roles().accent_text;
        let radius = self.cx.theme().radius;
        div()
            .relative()
            .w_full()
            .child(area)
            .child(check.absolute().size_0())
            .child(wide::AtBottom(
                div()
                    .absolute()
                    .inset_0()
                    .child(scrollbar)
                    .into_any_element(),
            ))
            .when(is_wide && is_focused, |all| {
                let ring = div().border_2().border_color(ring).rounded(radius);
                all.child(ring.absolute().inset_0())
            })
    }

    /// Blocks that are numbered by themselves, so what comes after them keeps its state.
    fn apart(&mut self, name: String, blocks: &[Block], depth: usize) -> Div {
        let inside = ElementId::from((self.id.clone(), name));
        let outside = (
            std::mem::replace(&mut self.id, inside),
            std::mem::take(&mut self.count),
            std::mem::take(&mut self.counts),
        );
        let body = self.blocks(blocks, depth);
        (self.id, self.count, self.counts) = outside;
        body
    }

    /// What Jirst says about a copy of a synced block.
    fn about_copy(&mut self, words: &str) -> Line {
        let is_on_page = self.around.macros.is_some();
        self.line(Words::plain(words)).spoken(is_on_page)
    }

    /// A text that several work items and pages share. It is changed in the browser, because only
    /// Atlassian passes a change on to the copies.
    fn synced(&mut self, id: &str, content: Option<&[Block]>, depth: usize) -> AnyElement {
        let index = self.next_of("synced");
        let around = self.around.clone();
        let found = match content {
            Some(_) => Synced::Missing,
            None => (around.synced)(id, self.cx),
        };
        let waits = matches!(found, Synced::Waits);
        let source = found.source();
        let blocks = match (content, &source) {
            (Some(blocks), _) => Some(blocks),
            (None, Some(source)) if !self.in_copy => Some(&source.blocks[..]),
            _ => None,
        };
        let has_content = blocks.is_some();
        let to = around.page_of(source.as_deref());
        let body = match blocks {
            Some(blocks) => {
                let was = (self.in_copy, self.tick.take());
                self.in_copy |= content.is_none();
                let body = self.apart(format!("synced-{index}"), blocks, depth);
                (self.in_copy, self.tick) = was;
                // Without an id around them, its lines have the same one as those of the frame, and
                // two lines that share a selection never stop drawing.
                v_flex().child(div().id(("inside", index)).child(body))
            }
            None if waits => v_flex().child(self.about_copy("Looking for this text…")),
            None => {
                let words = self.about_copy("This text lives in another place.");
                // The editor has a menu for it, here and below.
                let open = to.clone().filter(|_| !self.still).map(|to| {
                    let open = Words::link("Open in browser", to, self.cx);
                    self.line(open.about("synced block"))
                });
                let words = div().max_w_full().child(words);
                h_flex().flex_wrap().gap_x_3().child(words).children(open)
            }
        };
        let from = source.as_ref().map(|it| {
            let words = format!("From {}", it.key);
            self.line(match it.url.clone().filter(|_| !self.still) {
                Some(url) => Words::link(&words, Open::Link(url), self.cx),
                None => Words::plain(&words),
            })
        });
        let changed = source.as_ref().and_then(|it| it.changed.clone());
        let changed = changed.map(|it| self.about_copy(&it));
        let may_edit = source.as_ref().is_none_or(|it| it.may_edit);
        let change = to.filter(|_| has_content && may_edit && !self.still);
        let change = change.map(|to| self.line(Words::link("Edit in browser", to, self.cx)));
        let roles = self.cx.roles();
        let icon = Icon::new(IconName::RefreshCw).size_3().flex_shrink_0();
        let head = h_flex()
            .flex_wrap()
            .gap_x_3()
            .text_xs()
            .text_color(roles.text_muted)
            .child(h_flex().gap_1().child(icon).child("Synced"))
            .children(from)
            .children(changed)
            .child(div().flex_1())
            .children(change);
        v_flex()
            .id(("synced", index))
            .role(Role::Group)
            .aria_label("Synced block")
            .gap_1()
            .px_3()
            .py_2()
            .rounded(self.cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .child(head)
            .child(body)
            .test_support()
            .into_any_element()
    }

    /// Whether an expand is open, and what turns it.
    fn is_open(&mut self, index: usize, title: &str, blocks: &[Block]) -> (bool, Turn) {
        if self.page.is_some() && !self.in_copy {
            return self.is_open_on_page(blocks);
        }
        // With its title, so that no other one is open when one above it is new.
        let is_open = self.state(format!("expand-{index}-{title}"), |_| false);
        let now = *is_open.read(self.cx);
        let turn = move |cx: &mut App| {
            is_open.update(cx, |open, cx| {
                *open = !*open;
                cx.notify();
            });
        };
        (now, Box::new(turn))
    }

    fn expand(&mut self, title: &str, blocks: &[Block], depth: usize) -> AnyElement {
        let index = self.next_of("expand");
        let still = self.still;
        let roles = self.cx.roles();
        let (is_open, turn) = self.is_open(index, title, blocks);
        // What can't be opened is open, as every expand in the editor.
        let open = still || is_open;
        let title = match title.trim() {
            "" => "Details",
            title => title,
        };
        let title = SharedString::from(title.to_string());
        let icon = match open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let icon = h_flex()
            .h(rems(0.875 * READING))
            .flex_shrink_0()
            .child(Icon::new(icon).size_4().text_color(roles.text_muted));
        let head = h_flex()
            .id(("expand", index))
            .items_start()
            .gap_2()
            .px_1()
            .py_0p5()
            .when(!still, |head| {
                head.role(Role::Button)
                    .aria_label(title.clone())
                    .aria_expanded(open)
                    .tab_index(0)
                    .rounded(self.cx.theme().radius)
                    .cursor_pointer()
                    .hover(|head| head.bg(roles.raised_hover))
                    .active(|head| head.bg(roles.pressed))
                    .focus_visible(|head| {
                        head.bg(roles.hover)
                            .shadow(vec![ring(roles.accent_text, 2.)])
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        turn(cx);
                    })
            })
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .test_support()
            .a11y_disabled(false);
        if !open {
            self.skip(blocks);
        }
        let body = open.then(|| {
            let body = self.narrower(px(28.), |draw| {
                draw.apart(format!("inside-{index}"), blocks, depth)
            });
            div().id(("inside", index)).pl_7().pt_1().child(body)
        });
        v_flex().child(head).children(body).into_any_element()
    }

    fn table(&mut self, rows: &[Vec<Cell>], numbered: bool, depth: usize) -> AnyElement {
        let (places, columns) = places(rows);
        let columns = columns.len();
        if places.is_empty() {
            return div().into_any_element();
        }
        let line = self.cx.roles().line;
        let muted = self.cx.roles().text_muted;
        let before = usize::from(numbered);
        let put = |cell: Div, column: usize, columns: usize, row: usize, rows: usize| {
            // Lines between the columns and rows, counted from 1.
            let line = |at: usize| i16::try_from(at + 1).unwrap_or(i16::MAX);
            cell.col_start(line(column))
                .col_end(line(column + columns))
                .row_start(line(row))
                .row_end(line(row + rows))
        };
        let mut grid = div()
            .grid()
            .grid_cols(u16::try_from(columns * PARTS + before).unwrap_or(u16::MAX))
            .w_full()
            .min_w(px(
                columns as f32 * COLUMN + before as f32 * COLUMN / PARTS as f32
            ))
            .border_t_1()
            .border_l_1()
            .border_color(line);
        if numbered {
            // Jira doesn't count the row with headers.
            let is_header = |row: &Vec<Cell>| row.iter().all(|cell| cell.header);
            let headers = usize::from(rows.first().is_some_and(is_header));
            for row in 0..rows.len() {
                let number = (row >= headers).then(|| (row + 1 - headers).to_string());
                let number = cell(true, self.cx)
                    .px_1()
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .children(number);
                grid = grid.child(put(number, 0, before, row, 1));
            }
        }
        let cells = rows.iter().flatten();
        for (content, place) in cells.zip(places) {
            let blocks = self.blocks(&content.blocks, depth);
            let index = self.next();
            let colour = content.colour.as_deref();
            let colour = colour.and_then(|colour| chosen_background(colour, self.cx));
            let drawn = cell(content.header, self.cx)
                .when_some(colour, |cell, colour| cell.bg(colour))
                .child(blocks);
            let first = place.column * PARTS + before;
            let drawn = put(drawn, first, place.columns * PARTS, place.row, place.rows);
            grid = grid.child(drawn.id(("cell", index)).test_support());
        }
        self.sideways("table", "Table", div().child(grid))
            .into_any_element()
    }

    fn unknown(&mut self, kind: &str) -> Div {
        let words = self.line(Words::plain(&cannot_show(kind)));
        self.elsewhere_only(words, kind)
    }

    /// A line for something that is only in the browser.
    fn elsewhere_only(&mut self, words: Line, about: &str) -> Div {
        let roles = self.cx.roles();
        let open = Words::link("Open in browser", Open::Browser(None), self.cx);
        let open = self.line(open.about(about));
        h_flex()
            .items_start()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(self.cx.theme().radius)
            .bg(roles.sunken)
            .child(
                h_flex().h(rems(0.875 * READING)).flex_shrink_0().child(
                    Icon::new(IconName::Puzzle)
                        .size_4()
                        .text_color(roles.text_muted),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x_3()
                    .child(div().max_w_full().text_color(roles.text_muted).child(words))
                    .child(open),
            )
    }

    fn media(&mut self, all: &[Media]) -> Div {
        let align = all.first().map(|it| it.look.align);
        let is_page = self.page.is_some() || self.like_a_page;
        let align = align.filter(|_| is_page);
        let all = all.iter().map(|media| match (&media.media_id, &media.url) {
            (None, Some(url)) => self.elsewhere(media, url).into_any_element(),
            _ if is_page => self.picture_on_page(media),
            _ => self.picture(media),
        });
        h_flex()
            .when(align == Some(Align::Center), |all| all.justify_center())
            .when(matches!(align, Some(Align::End | Align::WrapEnd)), |all| {
                all.justify_end()
            })
            .flex_wrap()
            .items_start()
            .gap_2()
            .children(all.collect::<Vec<_>>())
    }

    /// A picture on another site. Fetching it would tell that site who reads this.
    fn elsewhere(&mut self, media: &Media, url: &str) -> Div {
        let name = media.name.as_ref().map(|name| Inline::Text {
            text: format!("{name} "),
            marks: Marks::default(),
        });
        let link = Inline::Link { url: url.into() };
        let words: Vec<_> = name.into_iter().chain([link]).collect();
        let words = said(&words, &self.around, self.cx);
        let link = self.line(words);
        let color = self.cx.roles().text_muted;
        h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .child(
                h_flex()
                    .h(rems(0.875 * READING))
                    .flex_shrink_0()
                    .child(Icon::new(IconName::Image).size_4().text_color(color)),
            )
            .child(div().flex_1().min_w_0().child(link))
    }

    /// A picture as large as someone made it, with its border and its comments.
    fn picture_on_page(&mut self, media: &Media) -> AnyElement {
        let mut media = media.clone();
        if let (Some(wanted), Some(width)) = (media.look.size, media.width)
            && wanted.is_finite()
            && width >= 1.
        {
            media.height = media.height.map(|height| height * wanted / width);
            media.width = Some(wanted);
        }
        let border = media.border.as_ref().and_then(|border| {
            let colour = chosen_line(&border.colour, self.cx)?;
            Some((border.size.clamp(1., 4.), colour))
        });
        let ids = media
            .comments
            .iter()
            .filter(|id| (self.around.comments)(id) != Commented::Not);
        let ids: Vec<_> = ids.cloned().collect();
        let goal = self.goal().filter(|_| !media.comments.is_empty());
        let is_goal = matches!(goal, Some(Goal::Comment(id)) if media.comments.contains(&id));
        let page = self.page.as_ref().filter(|_| is_goal);
        let finds = page.map(|page| reader::finds(&page.reader));
        let page = self.page.as_ref().filter(|_| !ids.is_empty());
        let tells = page.map(|page| reader::tells_comments(&page.reader, ids.clone()));
        let index = self.next();
        let how = ids.iter().map(|id| (self.around.comments)(id)).max();
        let comments = (!ids.is_empty()).then(|| {
            let open = self.around.open.clone();
            let is_open = how == Some(Commented::Open);
            let button = crate::ui::chosen(Button::new(("comments", index)), is_open, self.cx)
                .xsmall()
                .icon(Icon::new(IconName::MessageSquare))
                .tooltip("Show comment")
                .accessibility_label("Show the comment on this picture")
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    open(&Open::Comments(ids.clone()), window, cx);
                });
            // The button can be see-through, and a picture has any colour.
            let button = div()
                .bg(self.cx.roles().raised)
                .rounded(self.cx.theme().radius)
                .child(button);
            div().absolute().top_1().right_1().child(button)
        });
        let width = media.width.filter(|it| it.is_finite() && *it >= 1.);
        let has_size = width.is_some() && media.height.is_some();
        let scale = scale(self.window);
        let picture = self.picture(&media);
        div()
            .relative()
            .min_w_0()
            .when(has_size, |room| room.w_full())
            .when_some(width.filter(|_| has_size), |room, width| {
                room.max_w(px(width.max(24.) * scale))
            })
            // Its own layer, or it would lie on top of the focus ring of the picture.
            .when_some(border, |room, (size, colour)| {
                let line = div().absolute().inset_0().border(px(size));
                let radius = self.cx.theme().radius;
                room.p(px(size))
                    .child(line.border_color(colour).rounded(radius))
            })
            .children(finds)
            .children(tells)
            .child(picture)
            .children(comments)
            .into_any_element()
    }

    fn picture(&mut self, media: &Media) -> AnyElement {
        /// Smaller can't be seen or pressed.
        const LOWEST: f32 = 24.;
        let index = self.next();
        let roles = self.cx.roles();
        let radius = self.cx.theme().radius;
        let waiting = media.media_id.as_ref().filter(|id| mark_in(id).is_some());
        let picture = match waiting {
            Some(id) if !self.around.has_new_files => new_files::picture(id, self.cx),
            _ => (self.around.picture)(media, self.cx),
        };
        let is_page = self.page.is_some() || self.like_a_page;
        let border = media.border.as_ref().filter(|_| is_page);
        let border = border.map_or(0., |it| it.size.clamp(1., 4.));
        let of_file = media.file.as_ref().and_then(|it| it.name.clone());
        let name = match &picture {
            Picture::File(Some(name)) => Some(name.clone()),
            _ => media.name.clone().or(of_file).map(SharedString::from),
        };
        let usable = |size: Option<f32>| size.filter(|size| size.is_finite() && *size >= 1.);
        let size = usable(media.width).zip(usable(media.height));
        let room = div().id(("media", index)).relative().rounded(radius);
        // A tile is filled, everything else is shown whole.
        let fit = match size {
            Some((width, height)) if width.min(height) < LOWEST => ObjectFit::ScaleDown,
            Some(_) => ObjectFit::Contain,
            None => ObjectFit::Cover,
        };
        let room = match size {
            // A very long picture gets empty edges, or you would scroll for minutes.
            Some((width, height)) => room
                .w_full()
                .max_w(px(width * scale(self.window)))
                .aspect_ratio((width / height).max(0.2))
                .min_w(px(LOWEST))
                .min_h(px(LOWEST)),
            // Jira doesn't say how large it is, so it gets a tile, as in Jira.
            None => room.w(px(160.)).h(px(120.)).bg(roles.sunken),
        };
        let (icon, words, is_there) = match &picture {
            Picture::Ready(image) => {
                let open = media.link.as_deref().and_then(|link| {
                    let is_safe = jirst_core::adf::is_safe_link(link);
                    is_safe.then(|| Open::Link(link.to_string().into()))
                });
                let open = open.unwrap_or_else(|| Open::Media(Box::new(media.clone())));
                return self.shown(room, (image, fit), name, open, None, border);
            }
            Picture::Film(image) => {
                let label = name.unwrap_or_else(|| "Film".into());
                let says = (self.around.about_file)(media);
                let open = Open::Media(Box::new(media.clone()));
                let name = Some(format!("Play {label}").into());
                return self.shown(room, (image, fit), name, open, Some(says), border);
            }
            Picture::Loading => {
                let label = name.unwrap_or_else(|| "Picture".into());
                return room
                    .bg(roles.sunken)
                    .role(Role::Image)
                    .aria_label(format!("{label}, loading"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::Image)
                            .size_4()
                            .text_color(roles.text_muted),
                    )
                    .test_support()
                    .into_any_element();
            }
            Picture::TooLarge => (
                IconName::Image,
                "This picture is too large to show here".into(),
                true,
            ),
            Picture::File(_) => (
                IconName::File,
                name.clone().unwrap_or_else(|| "Attachment".into()),
                true,
            ),
            Picture::Missing(why) => (IconName::ImageOff, why.clone(), false),
        };
        let open = match is_there {
            // Only their room.
            true if self.still => div().h_6().into_any_element(),
            false if self.still => {
                let words = Words::link("Open in browser", Open::Browser(None), self.cx);
                div().invisible().child(self.line(words)).into_any_element()
            }
            true => {
                let (open, to) = (
                    self.around.open.clone(),
                    Open::Media(Box::new(media.clone())),
                );
                Button::new(("open", index))
                    .small()
                    .label("Open")
                    .accessibility_label(format!("Open: {}", name.as_deref().unwrap_or("picture")))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open(&to, window, cx)
                    })
                    .into_any_element()
            }
            false => {
                let link = Words::link("Open in browser", Open::Browser(None), self.cx);
                let link = link.about(name.as_deref().unwrap_or("picture"));
                self.line(link).into_any_element()
            }
        };
        let is_file = matches!(picture, Picture::File(_));
        let about = is_file.then(|| (self.around.about_file)(media)).flatten();
        room
            // Room for the words, also when the picture itself is tiny.
            .when(size.is_some(), |room| room.min_w(px(160.)).min_h(px(120.)))
            // A file has no size of its own, whatever the text says. In Confluence it had that room
            // while it was loading, so it keeps it.
            .when(is_file && size.is_some() && media.file.is_none(), |room| {
                room.max_w(px(320.))
            })
            .bg(roles.sunken)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_2()
            .text_xs()
            .child(Icon::new(icon).size_4().text_color(roles.text_muted))
            .child(if is_file {
                div()
                    .id("words")
                    .max_w_full()
                    .truncate()
                    .child(short_name(&words))
                    .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            } else {
                div().id("words").max_w_full().text_center().child(words)
            })
            .children(about.map(|about| div().text_color(roles.text_muted).child(about)))
            .child(open)
            .test_support()
            .into_any_element()
    }

    fn shown(
        &mut self,
        room: Stateful<Div>,
        (image, fit): (&Arc<Image>, ObjectFit),
        name: Option<SharedString>,
        to: Open,
        // For a film, with what there is to say about it.
        film: Option<Option<SharedString>>,
        // How wide its border is, which the focus ring goes around.
        border: f32,
    ) -> AnyElement {
        let radius = self.cx.theme().radius;
        let roles = self.cx.roles();
        let hint = to.hint("");
        let open = self.around.open.clone();
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .border_1()
            .border_color(picture_edge(self.cx))
            .group_hover("picture", |edge| edge.border_color(roles.line_input));
        let picture = picture(image, fit, self.cx);
        let play = film.map(|says| {
            let label = h_flex()
                .gap_1p5()
                .px_2()
                .py_1()
                .rounded(radius)
                .bg(roles.menu)
                .text_xs()
                .text_color(roles.text)
                .child(Icon::new(IconName::Play).size_4())
                .children(says);
            let middle = h_flex().absolute().inset_0().justify_center();
            middle.child(label)
        });
        let still = self.still;
        room.role(if still { Role::Image } else { Role::Button })
            .aria_label(name.unwrap_or_else(|| "Picture".into()))
            .when(!still, |room| {
                room.tab_index(0)
                    .cursor_pointer()
                    .group("picture")
                    // A picture can be see-through, and the ring lies behind it.
                    .focus_visible(|room| {
                        room.bg(roles.sunken)
                            .shadow(vec![ring(roles.accent_text, 2. + border)])
                    })
                    .when_some(hint, |room, hint| {
                        room.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open(&to, window, cx)
                    })
            })
            // Jira can be wrong about the shape of a picture. The room stays as it is.
            .child(div().absolute().inset_0().child(picture))
            .child(edge)
            .children(play)
            .test_support()
            .a11y_disabled(false)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod page_tests;
