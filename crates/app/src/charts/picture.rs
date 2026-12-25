//! A chart as a picture, for the clipboard. The same code that draws it in the window writes an SVG.

use std::{fmt::Write, sync::Arc};

use gpui_kit::{Image, ImageFormat, Rgba, SvgRenderer};

use super::*;
use crate::theme::{band_wash, chart_wash};

const WIDTH: f32 = 960.;
const EDGE_ROOM: f32 = 24.;
/// How wide the chart itself is.
pub(super) const ROOM: f32 = WIDTH - 2. * EDGE_ROOM;
/// The title and the room below it.
const TITLE: f32 = 32.;

pub(crate) fn colour(colour: Hsla) -> String {
    let it = Rgba::from(colour);
    let [r, g, b] = [it.r, it.g, it.b].map(|part| (part * 255.).round() as u8);
    format!("fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{}\"", it.a)
}

/// What the parts of a chart are written to.
pub(crate) struct Svg(pub String);

impl Svg {
    pub fn rect(
        &mut self,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
        round: f32,
        fill: Hsla,
    ) {
        let (width, height, fill) = (width.max(0.), height.max(0.), colour(fill));
        let _ = write!(
            self.0,
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="{round}" {fill}/>"#
        );
    }

    /// `y` is the middle of the text.
    pub fn text(
        &mut self,
        text: &str,
        (x, y): (f32, f32),
        size: f32,
        align: TextAlign,
        fill: Hsla,
    ) {
        let anchor = match align {
            TextAlign::Left => "start",
            TextAlign::Center => "middle",
            TextAlign::Right => "end",
        };
        // Text from Jira can hold signs that an XML file can't.
        let is_text = |it: &char| !it.is_control() && !matches!(it, '\u{fffe}' | '\u{ffff}');
        let text: String = text.chars().filter(is_text).collect();
        let text = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let (y, fill) = (y + size * 0.35, colour(fill));
        let _ = write!(
            self.0,
            r#"<text x="{x}" y="{y}" font-family="Segoe UI, sans-serif" font-size="{size}" text-anchor="{anchor}" {fill}>{text}</text>"#
        );
    }

    pub fn line(&mut self, points: &[(f32, f32)], width: f32, is_dashed: bool, stroke: Hsla) {
        let points: String = points.iter().map(|(x, y)| format!("{x},{y} ")).collect();
        let stroke = colour(stroke).replace("fill", "stroke");
        let dashes = if is_dashed {
            r#" stroke-dasharray="6 4""#
        } else {
            ""
        };
        let _ = write!(
            self.0,
            r#"<polyline points="{points}" fill="none" stroke-width="{width}"{dashes} {stroke}/>"#
        );
    }

    pub fn area<'a>(&mut self, points: impl Iterator<Item = &'a (f32, f32)>, fill: Hsla) {
        let points: String = points.map(|(x, y)| format!("{x},{y} ")).collect();
        let _ = write!(self.0, r#"<polygon points="{points}" {}/>"#, colour(fill));
    }

    pub fn dot(&mut self, (x, y): (f32, f32), radius: f32, fill: Hsla) {
        let _ = write!(
            self.0,
            r#"<circle cx="{x}" cy="{y}" r="{radius}" {}/>"#,
            colour(fill)
        );
    }
}

/// The same sign as in the legend on the screen. `y` is its middle.
fn key_sign(key: &Key, (x, y): (f32, f32), ink: &mut Ink) {
    let colour = key.colour;
    match key.shape {
        Shape::Line => ink.rect((x, y - 1.), (12., 2.), colour),
        Shape::Dashes => {
            ink.rect((x, y - 1.), (5., 2.), colour);
            ink.rect((x + 7., y - 1.), (5., 2.), colour);
        }
        Shape::Area => {
            ink.rect((x, y - 6.), (12., 12.), chart_wash(colour));
            ink.rect((x, y - 6.), (12., 2.), colour);
        }
        Shape::Band => ink.rect((x, y - 6.), (12., 12.), band_wash(colour)),
        Shape::Bar => ink.rect((x, y - 6.), (12., 12.), colour),
        Shape::Dot => ink.dot((x + 6., y), 4., colour),
    }
}

/// The whole picture: the title, what the colours mean, what the numbers are, the chart, and what
/// someone has to know about it.
pub(super) fn draw(
    (title, notes): (&str, &[String]),
    keys: Vec<Key>,
    axis: Option<SharedString>,
    height: Pixels,
    window: &mut Window,
    cx: &mut App,
    paint: impl FnOnce((f32, f32), &mut Ink),
) -> String {
    let roles = cx.roles();
    let width = ROOM;
    let mut ink = Ink {
        origin: point(px(0.), px(0.)),
        scale: 1.,
        width,
        roles,
        window,
        cx,
        svg: Some(Svg(String::new())),
    };
    let mut y = TITLE;
    let mut x = 0.;
    for key in &keys {
        let room = ink.measure(&key.name) + 18.;
        if x > 0. && x + room > width {
            (x, y) = (0., y + LINE.as_f32());
        }
        key_sign(key, (x, y), &mut ink);
        ink.text(&key.name, (x + 18., y), TextAlign::Left, roles.text_muted);
        x += room + 16.;
    }
    if !keys.is_empty() {
        y += LINE.as_f32();
    }
    if let Some(axis) = axis {
        ink.text(&axis, (0., y), TextAlign::Left, roles.text_muted);
        y += LINE.as_f32();
    }
    let above = ink.svg.take().map(|svg| svg.0).unwrap_or_default();
    ink.svg = Some(Svg(String::new()));
    paint((width, height.as_f32()), &mut ink);
    let mut below = height.as_f32();
    for note in notes {
        below += LINE.as_f32();
        let note = ink.fit(note, width);
        ink.text(&note, (0., below - 4.), TextAlign::Left, roles.text_muted);
    }
    let chart = ink.svg.take().map(|svg| svg.0).unwrap_or_default();

    let mut head = Svg(String::new());
    head.text(title, (0., 8.), 16., TextAlign::Left, roles.text);
    let title = head.0.replacen("<text ", "<text font-weight=\"600\" ", 1);
    let whole = y + below + 2. * EDGE_ROOM;
    let back = colour(roles.raised);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{whole}"><rect width="{WIDTH}" height="{whole}" {back}/><g transform="translate({EDGE_ROOM} {EDGE_ROOM})">{title}{above}<g transform="translate(0 {y})">{chart}</g></g></svg>"#
    )
}

/// The SVG as a PNG, twice as large, because few programs take an SVG from the clipboard. Takes a
/// while the first time: it reads the fonts of the system.
pub fn png(svg: &str, renderer: &SvgRenderer) -> Option<Arc<Image>> {
    let image = renderer.render_single_frame(svg.as_bytes(), 1.).ok()?;
    let size = image.size(0);
    let mut pixels = image.as_bytes(0)?.to_vec();
    // GPUI has blue first.
    pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|pixel| pixel.swap(0, 2));
    let image = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)?;
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        png.into_inner(),
    )))
}
