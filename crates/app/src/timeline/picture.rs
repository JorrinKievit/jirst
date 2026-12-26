//! A timeline as a PNG in Downloads: the rows, the days, the bars with the lines between them, and
//! what the colours mean.

use std::{
    fmt::{Display, Write},
    path::Path,
};

use chrono::NaiveDate;
use gpui_kit::{
    App, Context, Entity, Focusable, Hsla, IntoElement, Render, Role, SharedString, Subscription,
    Task, TextAlign, WeakEntity, Window,
    base::{
        TestSupportExt,
        plot::label::{measure_text_width, truncate_text_to_width},
    },
    component::{
        ActiveTheme, Sizable, Size, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{InputEvent, InputState},
        notification::Notification,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    board::CardColour,
    files,
    spans::From,
    timeline::{BarColour, Zoom},
};
use resvg::{tiny_skia, usvg};

use super::{
    Timeline, ZOOMS,
    axis::{day_width, number, parts, units},
    bars::card_paint,
    lines::{HALF_DOT, STUB, line_colour, sides, way},
    settings::{day_field, day_input, read_days, zoom_name},
};
use crate::{
    board::card::{shown_key, summary},
    charts::{Svg, colour},
    theme::{ActiveRoles, stripe_colour},
    ui::{Paint, StatusCategory, bar_colour, chosen, problem},
};

/// More rows than this nobody reads in a picture.
const MOST: usize = 500;
const ROW: f32 = 28.;
/// The names of the rows.
const NAMES: f32 = 340.;
const LINE: f32 = 24.;
const EDGE: f32 = 24.;
const TITLE: f32 = 36.;
const TEXT: f32 = 12.;
/// Room above and below a bar.
const GAP: f32 = 4.;
/// What this many pixels take in memory is still fine: 320 MB.
const PIXELS: f32 = 80_000_000.;

/// How much larger a picture can be drawn than its text says. `None` when it is too large for that
/// to be readable.
fn scale_of(width: f32, height: f32) -> Option<f32> {
    let scale = (PIXELS / (width * height)).sqrt().min(2.);
    (scale >= 1.).then_some(scale)
}

/// The SVG as a PNG. Takes a while, because it reads the fonts of the system.
pub fn png(svg: &str) -> Result<Vec<u8>, String> {
    let failed = |error: &dyn Display| format!("Jirst couldn't draw this picture: {error}");
    let mut options = usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg, &options).map_err(|error| failed(&error))?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = scale_of(width, height).ok_or(TOO_LARGE)?;
    let side = |length: f32| (length * scale).ceil() as u32;
    let pixels = tiny_skia::Pixmap::new(side(width), side(height));
    let mut pixels = pixels.ok_or(TOO_LARGE)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixels.as_mut());
    pixels.encode_png().map_err(|error| failed(&error))
}

const TOO_LARGE: &str = "This picture would be too large. Choose fewer days, or another zoom";

/// What a picture is made of.
pub struct Wanted {
    pub name: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Not a [`Zoom::Range`], because a picture has no width to fill.
    pub zoom: Zoom,
}

impl Wanted {
    fn day_width(&self) -> f32 {
        day_width(self.zoom, 0.) as f32
    }

    fn width(&self) -> f32 {
        (number(self.to) - number(self.from) + 1) as f32 * self.day_width()
    }
}

/// Always with the year, because a file is still there in the next one.
fn with_year(day: NaiveDate) -> String {
    day.format("%-d %B %Y").to_string()
}

/// The definitions in the SVG that a bar can be filled with.
struct Fills {
    page: Hsla,
}

impl Fills {
    /// Stripes for dates that come from children, on dark and on light bars, and a side that runs
    /// out.
    fn write(&self) -> String {
        let stripes = |id: &str, ink: &str| {
            format!(
                r#"<pattern id="{id}" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="2" height="8" {ink}/></pattern>"#
            )
        };
        let page = colour(self.page);
        let page = page.replace("fill-opacity", "stop-opacity");
        let page = page.replace("fill=", "stop-color=");
        let clear = page.replace("stop-opacity=\"1\"", "stop-opacity=\"0\"");
        let fade = |id: &str, from: &str, to: &str| {
            format!(
                r#"<linearGradient id="{id}"><stop offset="0" {from}/><stop offset="1" {to}/></linearGradient>"#
            )
        };
        let mut defs = String::from("<defs>");
        defs += &stripes("on-dark", &colour(stripe_colour(true)));
        defs += &stripes("on-light", &colour(stripe_colour(false)));
        defs += &fade("no-start", &page, &clear);
        defs += &fade("no-end", &clear, &page);
        defs + "</defs>"
    }
}

fn filled(svg: &mut Svg, (x, y): (f32, f32), (width, height): (f32, f32), fill: &str) {
    let _ = write!(
        svg.0,
        r##"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="5" fill="url(#{fill})"/>"##
    );
}

fn bar(svg: &mut Svg, (x, y): (f32, f32), (width, height): (f32, f32), paint: &Paint) {
    svg.rect((x, y), (width, height), 6., paint.edge);
    let inside = (width - 2., height - 2.);
    svg.rect((x + 1., y + 1.), inside, 5., paint.fill);
}

fn stripes_on(paint: &Paint) -> &'static str {
    match paint.text.l > 0.5 {
        true => "on-dark",
        false => "on-light",
    }
}

fn arrow(svg: &mut Svg, corners: &[(f32, f32)], late: bool, has_arrow: bool, ink: Hsla) {
    svg.line(corners, 1.5, late, ink);
    if let (true, Some((x, y))) = (has_arrow, corners.last().copied()) {
        let tip = [(x, y), (x - 7., y - 4.5), (x - 7., y + 4.5)];
        svg.area(tip.iter(), ink);
    }
}

/// The icon of a link with how many there are, and a triangle when one is late. `x` is its left, or
/// its right when it `ends` there.
fn badge(
    svg: &mut Svg,
    (x, y): (f32, f32),
    ends: bool,
    (count, late): (Option<usize>, bool),
    (ink, page): (Hsla, Hsla),
) {
    let count = count.map(|it| it.to_string()).unwrap_or_default();
    let digits = count.len() as f32 * 7.;
    let width = 14. + digits + if late { 16. } else { 0. };
    let left = if ends { x - width } else { x };
    svg.rect((left - 2., y - 9.), (width + 4., 18.), 0., page);
    let ink_of = colour(ink).replace("fill", "stroke");
    let mut sign = |x: f32, path: &str| {
        let _ = write!(
            svg.0,
            r#"<path transform="translate({x} {}) scale(0.5)" d="{path}" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" {ink_of}/>"#,
            y - 6.
        );
    };
    // Link and TriangleAlert of Lucide, as on the screen.
    sign(
        left,
        "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
    );
    if late {
        sign(
            left + 16. + digits,
            "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3M12 9v4M12 17h.01",
        );
    }
    if !count.is_empty() {
        svg.text(&count, (left + 14., y), TEXT, TextAlign::Left, ink);
    }
}

impl Timeline {
    fn row_count(&self, cx: &App) -> usize {
        let table = self.table.read(cx);
        let rows = 0..table.row_count(cx);
        rows.filter(|row| table.title_at(*row, cx).is_some())
            .count()
    }

    /// How large the picture is, and how much of that is above and below the rows.
    fn size_of(&self, wanted: &Wanted, cx: &App) -> (f32, f32) {
        let on_top = self.on_top(wanted.day_width().into(), cx);
        let lanes = on_top
            .iter()
            .map(|(_, _, lanes)| lanes.iter().max().map_or(0, |last| last + 1) as f32 * LINE);
        let rows = self.row_count(cx).min(MOST) as f32 * ROW;
        // The legend needs at most this many lines.
        let below = 8. * LINE;
        let height = 2. * EDGE + TITLE + lanes.sum::<f32>() + 2. * LINE + rows + below;
        (NAMES + wanted.width() + 2. * EDGE, height)
    }

    /// The picture as an SVG, in the colours of the window, with a legend.
    pub fn svg(&mut self, wanted: &Wanted, window: &mut Window, cx: &App) -> String {
        self.follow_links(cx);
        let roles = cx.roles();
        let day = wanted.day_width();
        let (width, days) = (wanted.width(), (number(wanted.from), number(wanted.to) + 1));
        let x = |at: i64| NAMES + (at - days.0) as f32 * day;
        let right = NAMES + width;
        let mut svg = Svg(String::new());
        let fit = |text: &str, size: f32, room: f32, window: &mut Window| {
            let text = text.replace(['\n', '\r'], " ").into();
            truncate_text_to_width(&text, px(size), room, window)
        };

        let mut y = TITLE;
        for (name, all, lanes) in self.on_top(day.into(), cx) {
            svg.text(
                name,
                (0., y + LINE / 2.),
                TEXT,
                TextAlign::Left,
                roles.text_muted,
            );
            for (it, lane) in all.iter().zip(&lanes) {
                let top = y + *lane as f32 * LINE;
                let last = number(it.last) + 1;
                let first = it.first.map_or(last - 1, number);
                if last <= days.0 || first >= days.1 {
                    continue;
                }
                let (tint, ink) = it.state.colours(roles);
                let (left, end) = (x(first).max(NAMES), x(last).min(right));
                match it.first {
                    Some(_) => {
                        svg.rect((left, top + 2.), (end - left - 2., LINE - 4.), 4., tint);
                        let text = fit(&it.name, TEXT, end - left - 12., window);
                        svg.text(
                            &text,
                            (left + 6., top + LINE / 2.),
                            TEXT,
                            TextAlign::Left,
                            ink,
                        );
                    }
                    None => {
                        svg.dot((left + 4., top + LINE / 2.), 4., ink);
                        let text = format!("{}, {}", it.name, it.state.words().to_lowercase());
                        let text = fit(&text, TEXT, right - left - 14., window);
                        let at = (left + 12., top + LINE / 2.);
                        svg.text(&text, at, TEXT, TextAlign::Left, ink);
                    }
                }
            }
            let count = lanes.iter().max().map_or(0, |last| last + 1);
            y += count as f32 * LINE;
        }

        // The days, with a line down through the rows.
        let table = self.table.read(cx);
        let rows = 0..table.row_count(cx);
        let titled = rows.filter_map(|row| Some((row, table.title_at(row, cx)?)));
        let titled: Vec<_> = titled.collect();
        let shown = &titled[..titled.len().min(MOST)];
        let top = y + 2. * LINE;
        let bottom = top + shown.len() as f32 * ROW;
        let names = self.area.read(cx).names();
        let week = names.map_or(chrono::Weekday::Mon, |names| names.week_start());
        let (lower, upper) = units(day.into(), week);
        for (unit, is_upper) in [(upper, true), (lower, false)] {
            let line = if is_upper { y } else { y + LINE };
            for part in parts(unit, days.0, days.1, is_upper) {
                let (left, end) = (x(part.first).max(NAMES), x(part.end).min(right));
                if !is_upper || part.first >= days.0 {
                    let until = if is_upper { line + LINE } else { bottom };
                    svg.rect((left, line), (1., until - line), 0., roles.line);
                }
                if measure_text_width(&part.name.clone().into(), px(TEXT), window) < end - left - 8.
                {
                    let ink = if is_upper {
                        roles.text
                    } else {
                        roles.text_muted
                    };
                    let at = (left + 6., line + LINE / 2.);
                    svg.text(&part.name, at, TEXT, TextAlign::Left, ink);
                }
            }
        }
        let today = number(self.today(cx));
        if (days.0..days.1).contains(&today) {
            let at = x(today) + day / 2. - 1.;
            svg.rect((at, top), (2., bottom - top), 0., roles.accent_text);
        }

        // Lines behind the bars, as on the screen.
        let place: std::collections::HashMap<usize, f32> = (shown.iter().enumerate())
            .map(|(at, (row, _))| (*row, top + at as f32 * ROW))
            .collect();
        let bar_of = |row: usize| {
            let span = self.data.spans.get(&table.id_at(row, cx)?)?;
            Some((span, sides(span, x)?))
        };
        let mut lines = Svg(String::new());
        for (from, to, late, has_arrow) in self.all_lines(0..table.row_count(cx)) {
            let (Some(one), Some(other)) = (place.get(&from), place.get(&to)) else {
                continue;
            };
            let (Some((_, one_bar)), Some((_, other_bar))) = (bar_of(from), bar_of(to)) else {
                continue;
            };
            let to = (other_bar.0, other + ROW / 2.);
            let corners = way(one_bar, one + ROW / 2., to, ROW);
            arrow(
                &mut lines,
                &corners,
                late,
                has_arrow,
                line_colour(late, roles),
            );
        }

        let index = self.area.read(cx).index();
        let mut bars = Svg(String::new());
        // Over the bars, which go on outside the period.
        let mut titles = Svg(String::new());
        let high = bottom - top;
        titles.rect((-EDGE, top), (NAMES + EDGE, high), 0., roles.page);
        titles.rect((right, top), (EDGE, high), 0., roles.page);
        for (row, (depth, title)) in shown {
            let top = place[row];
            svg.rect((0., top), (right, 1.), 0., roles.line);
            titles.rect((0., top), (NAMES, 1.), 0., roles.line);
            let indent = f32::from(*depth) * 16.;
            let room = NAMES - indent - 12.;
            let middle = top + ROW / 2.;
            if let Some(title) = title {
                let title = fit(title, TEXT, room, window);
                titles.text(&title, (indent, middle), TEXT, TextAlign::Left, roles.text);
                continue;
            }
            let id = table.id_at(*row, cx);
            let facts = id.zip(index).and_then(|(id, index)| index.item(id));
            let Some(((facts, index), names)) = facts.zip(index).zip(names) else {
                continue;
            };
            let name = summary(facts).to_string();
            let key = shown_key(&facts.key).to_string();
            let key_room = measure_text_width(&key.clone().into(), px(TEXT), window) + 8.;
            titles.text(
                &key,
                (indent, middle),
                TEXT,
                TextAlign::Left,
                roles.text_muted,
            );
            let text = fit(&name, TEXT, room - key_room, window);
            let at = (indent + key_room, middle);
            titles.text(&text, at, TEXT, TextAlign::Left, roles.text);

            let Some((span, (left, end, is_mark))) = bar_of(*row) else {
                continue;
            };
            if let Some((links, counts)) = self.on_badge(*row) {
                let late = self.any_late(links);
                let what = (counts.then_some(links.len()), late);
                // The name of a dot is at its right.
                let x = if is_mark { left - STUB } else { end + STUB };
                let inks = (line_colour(late, roles), roles.page);
                badge(&mut bars, (x, middle), is_mark, what, inks);
            }
            let paint = self.paint(facts, index, names, cx);
            if is_mark {
                let at = ((left + end) / 2., middle);
                bars.dot(at, HALF_DOT, paint.edge);
                bars.dot(at, HALF_DOT - 2., paint.fill);
                let room = (right - end - 8.).min(220.);
                if room > 24. {
                    let text = fit(&name, TEXT, room, window);
                    let width = measure_text_width(&text, px(TEXT), window) + 8.;
                    // The lines behind it don't run through it.
                    bars.rect((end, middle - 9.), (width, 18.), 0., roles.page);
                    let at = (end + 4., middle);
                    bars.text(&text, at, TEXT, TextAlign::Left, roles.text);
                }
                continue;
            }
            let (at, size) = ((left, top + GAP), (end - left, ROW - 2. * GAP));
            bar(&mut bars, at, size, &paint);
            let from_children =
                |side: Option<(NaiveDate, From)>| side.is_some_and(|it| it.1 == From::Children);
            if from_children(span.start) || from_children(span.end) {
                filled(&mut bars, at, size, stripes_on(&paint));
            }
            let fade = (size.0 / 2.).min(24.);
            if span.open_start {
                filled(
                    &mut bars,
                    (left - 1., at.1 - 1.),
                    (fade, size.1 + 2.),
                    "no-start",
                );
            }
            if span.open_end {
                let at = (end - fade + 1., at.1 - 1.);
                filled(&mut bars, at, (fade, size.1 + 2.), "no-end");
            }
            // The name starts where the bar is in the picture.
            let (from, until) = (left.max(NAMES), end.min(right));
            let start = if span.open_start && from == left {
                24.
            } else {
                8.
            };
            let stop = if span.open_end { 24. } else { 8. };
            if until - from - start - stop > 24. {
                let text = fit(&name, TEXT, until - from - start - stop, window);
                let at = (from + start, middle);
                bars.text(&text, at, TEXT, TextAlign::Left, paint.text);
            }
        }
        svg.rect((0., bottom), (right, 1.), 0., roles.line);

        let mut below = Svg(String::new());
        let mut y = bottom + LINE;
        if titled.len() > MOST {
            let text = format!("The first {MOST} of {} rows", titled.len());
            let at = (0., y);
            below.text(&text, at, TEXT, TextAlign::Left, roles.text_muted);
            y += LINE;
        }
        let has_today = (days.0..days.1).contains(&today);
        let y = self.legend_below(&mut below, (y, right), has_today, window, cx);

        let (whole, height) = (right + 2. * EDGE, y + LINE + 2. * EDGE);
        let title = format!(
            "{}, {} to {}",
            wanted.name,
            with_year(wanted.from),
            with_year(wanted.to)
        );
        let mut head = Svg(String::new());
        let title = fit(&title, 16., right, window);
        head.text(&title, (0., 10.), 16., TextAlign::Left, roles.text);
        let title = head.0.replacen("<text ", "<text font-weight=\"600\" ", 1);
        let back = colour(roles.page);
        let defs = Fills { page: roles.page }.write();
        let (svg, lines, bars) = (svg.0, lines.0, bars.0);
        let (titles, below) = (titles.0, below.0);
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{whole}" height="{height}">{defs}<rect width="{whole}" height="{height}" {back}/><g transform="translate({EDGE} {EDGE})">{title}{svg}{lines}{bars}{titles}{below}</g></svg>"##
        )
    }

    /// What the colours and lines mean. Gives the height of its last line.
    fn legend_below(
        &self,
        svg: &mut Svg,
        (mut y, width): (f32, f32),
        has_today: bool,
        window: &mut Window,
        cx: &App,
    ) -> f32 {
        enum Sign {
            Bar(Paint),
            Striped,
            Open,
            Today,
            Line(bool, bool),
            Badge(bool),
        }
        let roles = cx.roles();
        let mut all: Vec<(String, Sign)> = Vec::new();
        match &self.view.colour {
            BarColour::Status => {
                for (name, category) in [
                    ("To do", StatusCategory::ToDo),
                    ("In progress", StatusCategory::InProgress),
                    ("Done", StatusCategory::Done),
                ] {
                    let (text, fill) = category.colors(roles);
                    let paint = Paint {
                        fill,
                        edge: text,
                        text,
                    };
                    all.push((name.into(), Sign::Bar(paint)));
                }
            }
            BarColour::Own => {
                let paint = bar_colour("purple", cx);
                all.push(("The colour of its epic".into(), Sign::Bar(paint)));
            }
            BarColour::Field(..) => {
                // More would be a longer list than the picture itself.
                for (value, colour) in self.values.iter().take(12) {
                    let paint = card_paint(*colour, cx);
                    all.push((value.name.to_string(), Sign::Bar(paint)));
                }
                let paint = card_paint(CardColour::Grey, cx);
                all.push(("Nothing filled in".into(), Sign::Bar(paint)));
            }
        }
        all.push(("Dates of its child items".into(), Sign::Striped));
        all.push(("A child item has no date here".into(), Sign::Open));
        if has_today {
            let today = with_year(self.today(cx));
            all.push((format!("Today, {today}"), Sign::Today));
        }
        if !self.all_lines(0..usize::MAX).is_empty() {
            let lines = self.meanings();
            all.extend(lines.map(|(late, arrow, name)| (name.into(), Sign::Line(late, arrow))));
        }
        let table = self.table.read(cx);
        let mut badges = (0..table.row_count(cx)).filter_map(|row| self.on_badge(row));
        if let Some((links, _)) = badges.next() {
            all.push(("Its links".into(), Sign::Badge(false)));
            if self.any_late(links) || badges.any(|(links, _)| self.any_late(links)) {
                all.push(("One starts too early".into(), Sign::Badge(true)));
            }
        }
        let mut x = 0.;
        for (name, sign) in all {
            let text = truncate_text_to_width(&name.into(), px(TEXT), 480., window);
            let room = 40. + measure_text_width(&text, px(TEXT), window) + 20.;
            if x > 0. && x + room > width {
                (x, y) = (0., y + LINE);
            }
            let (at, size) = ((x, y - 7.), (32., 14.));
            let purple = bar_colour("purple", cx);
            match sign {
                Sign::Bar(paint) => bar(svg, at, size, &paint),
                Sign::Striped => {
                    bar(svg, at, size, &purple);
                    filled(svg, at, size, stripes_on(&purple));
                }
                Sign::Open => {
                    bar(svg, at, size, &purple);
                    filled(svg, (x + 13., y - 8.), (20., 16.), "no-end");
                }
                Sign::Today => svg.rect((x + 15., y - 8.), (2., 16.), 0., roles.accent_text),
                Sign::Line(late, has_arrow) => {
                    let corners = [(x, y), (x + 32., y)];
                    arrow(svg, &corners, late, has_arrow, line_colour(late, roles));
                }
                Sign::Badge(late) => {
                    let inks = (line_colour(late, roles), roles.page);
                    badge(svg, (x + 2., y), false, (None, late), inks);
                }
            }
            svg.text(&text, (x + 40., y), TEXT, TextAlign::Left, roles.text_muted);
            x += room;
        }
        y
    }

    /// Opens the dialog for a picture. `name` is that of the board, space or plan.
    pub fn ask_export(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let (this, days) = (cx.weak_entity(), self.days_in_view(cx));
        let rows = self.row_count(cx);
        let zoom = match self.view.zoom {
            Zoom::Range(..) => Zoom::Months,
            zoom => zoom,
        };
        let form = cx.new(|cx| ExportForm::new(this, name, days, zoom, rows, window, cx));
        window.defer(cx, move |window, cx| {
            let view = form.clone();
            window.open_dialog(cx, move |dialog, _, cx| {
                let sending = view.clone();
                dialog
                    .bg(cx.roles().menu)
                    .title("Export as a picture")
                    .w(px(400.))
                    .entrance(DialogEntrance::None)
                    .on_ok(move |_, window, cx| {
                        sending.update(cx, |form, cx| form.export(window, cx));
                        // It closes itself when the picture is there.
                        false
                    })
                    .child(view.clone())
            });
            form.read(cx).from.focus_handle(cx).focus(window, cx);
        });
    }
}

/// Which days go in a picture, and how wide those are.
struct ExportForm {
    timeline: WeakEntity<Timeline>,
    name: String,
    from: Entity<InputState>,
    to: Entity<InputState>,
    zoom: Zoom,
    rows: usize,
    wrong: Option<SharedString>,
    /// Whether that is in the first field, when it is about a day.
    wrong_day: Option<bool>,
    is_busy: bool,
    working: Task<()>,
    _typing: [Subscription; 2],
}

impl ExportForm {
    fn new(
        timeline: WeakEntity<Timeline>,
        name: String,
        (first, last): (NaiveDate, NaiveDate),
        zoom: Zoom,
        rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ExportForm {
        let (from, to) = (day_input(first, window, cx), day_input(last, window, cx));
        let typing = [&from, &to].map(|input| {
            cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.export(window, cx),
                InputEvent::Change => {
                    (this.wrong, this.wrong_day) = (None, None);
                    cx.notify();
                }
                _ => {}
            })
        });
        ExportForm {
            timeline,
            name,
            from,
            to,
            zoom,
            rows,
            wrong: None,
            wrong_day: None,
            is_busy: false,
            working: Task::ready(()),
            _typing: typing,
        }
    }

    fn fail(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        (self.wrong, self.is_busy) = (Some(why.into()), false);
        cx.notify();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let (from, to) = match read_days(&self.from, &self.to, cx) {
            Ok(days) => days,
            Err((is_first, why)) => {
                let field = if is_first { &self.from } else { &self.to };
                field.focus_handle(cx).focus(window, cx);
                self.wrong_day = Some(is_first);
                return self.fail(why, cx);
            }
        };
        self.wrong_day = None;
        let wanted = Wanted {
            name: self.name.clone(),
            from,
            to,
            zoom: self.zoom,
        };
        let Some(timeline) = self.timeline.upgrade() else {
            return;
        };
        let (width, height) = timeline.read(cx).size_of(&wanted, cx);
        if scale_of(width, height).is_none() {
            return self.fail(TOO_LARGE, cx);
        }
        let folder = timeline.read(cx).downloads.clone();
        let Some(folder) = folder else {
            return self.fail("Jirst can't find Downloads", cx);
        };
        self.is_busy = true;
        self.wrong = None;
        cx.notify();
        let svg = timeline.update(cx, |timeline, cx| timeline.svg(&wanted, window, cx));
        let file = format!("{} {from} to {to}.png", self.name);
        let drawing = cx.background_spawn(async move { png(&svg) });
        let shell = timeline.read(cx).shell.clone();
        // It stops when this form goes, so "Cancel" leaves no file while it still draws.
        self.working = cx.spawn_in(window, async move |this, cx| {
            let done = match drawing.await {
                Ok(picture) => {
                    let saving = cx.background_spawn(async move {
                        let saved = files::save(&folder, &file, &picture);
                        saved.map_err(|error| format!("Can't save this picture: {error}"))
                    });
                    saving.await
                }
                Err(why) => Err(why),
            };
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(path) => {
                    this.is_busy = false;
                    show_in_folder(&path, cx);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!("Saved in Downloads as {name}");
                    let _ = shell.update(cx, |shell, cx| {
                        shell.notify(Notification::success(text), cx);
                    });
                    window.close_dialog(cx);
                }
                Err(why) => this.fail(why, cx),
            });
        });
    }
}

fn show_in_folder(path: &Path, cx: &App) {
    // The screen of a test can't do it.
    if !cfg!(test) {
        cx.reveal_path(path);
    }
}

impl Render for ExportForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: &Entity<InputState>, is_first| {
            let why = self.wrong.as_deref();
            let why = why.filter(|_| self.wrong_day == Some(is_first));
            let input = day_field(label, input, why, Size::Medium, window, cx);
            v_flex().flex_1().gap_1().child(label).child(input)
        };
        let zooms = ZOOMS.map(|zoom| {
            let is_on = zoom == self.zoom;
            let button = Button::new(SharedString::from(format!("export-{}", zoom_name(zoom))))
                .ghost()
                .small()
                .label(zoom_name(zoom))
                .aria_selected(is_on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    (this.zoom, this.wrong, this.wrong_day) = (zoom, None, None);
                    cx.notify();
                }));
            chosen(button, is_on, cx)
        });
        let muted = cx.roles().text_muted;
        let note = (self.rows > MOST).then(|| {
            let rows = crate::shell::thousands(self.rows as u64);
            let text = format!("This timeline has {rows} rows. The picture has the first {MOST}.");
            div()
                .id("export-note")
                .aria_label(text.clone())
                .text_color(muted)
                .child(text)
                .test_support()
        });
        let save = Button::new("save-picture")
            .primary()
            .label("Export")
            .loading(self.is_busy)
            // Room for the sign that it is busy, so "Cancel" stays where it is.
            .min_w(px(88.))
            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)));
        let cancel = Button::new("cancel-picture")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_4()
            .text_sm()
            .child(
                h_flex()
                    .gap_3()
                    .child(field("First day", &self.from, true))
                    .child(field("Last day", &self.to, false)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child("Zoom")
                    .child(h_flex().gap_0p5().children(zooms)),
            )
            .children(note)
            .children(self.wrong.clone().map(|why| {
                div()
                    .id("wrong-days")
                    .role(Role::Alert)
                    .aria_label(why.clone())
                    .child(problem(why, cx))
                    .test_support()
            }))
            .child(h_flex().justify_end().gap_2().child(cancel).child(save))
            .rounded(cx.theme().radius)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_or_not_at_all() {
        assert_eq!(scale_of(1000., 1000.), Some(2.));
        let scale = scale_of(5000., 14_000.).unwrap();
        assert!((1.0..2.0).contains(&scale));
        assert_eq!(scale_of(20_000., 14_000.), None);
    }

    #[test]
    fn larger_than_gpui_can() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="9000"><rect width="10" height="9000"/></svg>"#;
        let picture = png(svg).unwrap();
        let picture = image::load_from_memory(&picture).unwrap();
        assert_eq!((picture.width(), picture.height()), (20, 18_000));
    }
}
