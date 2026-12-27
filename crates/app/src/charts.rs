//! Charts. They get numbers and know nothing about Jira.
//!
//! Someone moves through the points of a chart with the pointer or the arrow keys. The point they
//! are at is in the [`ChartState`], so a table next to the chart can mark the same one.

mod bars;
mod dots;
mod legend;
mod overview;
mod picture;
mod pie;
#[cfg(test)]
mod tests;
mod time;

use std::rc::Rc;

use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Entity, FocusHandle, Hsla, Length, PathBuilder, Pixels,
    Point, Rems, Role, SharedString, Size, TextAlign, Window,
    base::{
        TestSupportExt,
        plot::{
            PlotLabel,
            label::{Text, measure_text_width, truncate_text_to_width},
        },
    },
    canvas,
    component::{ActiveTheme, h_flex, v_flex},
    div, fill, point,
    prelude::*,
    px, quad, relative, rems, size,
};

pub use bars::{BarChart, LegendSide, Look};
pub use dots::{Bubble, BubbleChart, Dot, DotChart, Place};
pub use overview::Overview;
pub use picture::png;
pub(crate) use picture::{Svg, colour};
pub use pie::{PieChart, Slice, share};
pub use time::{Band, TimeChart};

use crate::{
    shortcuts,
    theme::{ActiveRoles, Roles, ring},
};
use legend::{Key, Shape, legend};

/// What a colour means. The first eight are for series without a meaning of their own, in this
/// order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChartColour {
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    /// A guideline, a forecast, or "Other".
    Quiet,
    Remaining,
    Done,
    Scope,
}

/// A legend for something that isn't drawn here.
pub fn legend_of(
    keys: impl Iterator<Item = (SharedString, ChartColour)>,
    are_dots: bool,
    cx: &App,
) -> Option<gpui_kit::Div> {
    let shape = if are_dots { Shape::Dot } else { Shape::Bar };
    let keys = keys.map(|(name, colour)| Key::new(shape, colour.of(cx.roles()), name));
    legend(keys.collect(), false, cx)
}

/// A chart with its legend where the writer put it.
pub fn with_legend(
    side: LegendSide,
    legend: Option<gpui_kit::Div>,
    chart: gpui_kit::Div,
) -> gpui_kit::Div {
    let Some(legend) = legend else {
        return chart.w_full();
    };
    let beside = |legend: gpui_kit::Div| {
        let legend = legend.flex_col().flex_nowrap().items_start();
        legend.flex_shrink_0().max_w(relative(0.3))
    };
    let row = h_flex().w_full().gap_4().items_start();
    let column = v_flex().w_full().gap_2();
    match side {
        LegendSide::Nowhere => chart.w_full(),
        LegendSide::Top => column.child(legend).child(chart),
        LegendSide::Bottom => column.child(chart).child(legend),
        LegendSide::Left => row.child(beside(legend)).child(chart.flex_1().min_w_0()),
        LegendSide::Right => row.child(chart.flex_1().min_w_0()).child(beside(legend)),
    }
}

/// The first of our colours for series that look like these, each one once as long as there are
/// enough. The writer's own would be hard to see in one of the two themes. `None` is for a series
/// without a colour. It is the same in both themes, whose hues differ a little.
pub fn series_colours(chosen: &[Option<[u8; 3]>]) -> Vec<ChartColour> {
    use ChartColour::*;
    const ALL: [ChartColour; 8] = [One, Two, Three, Four, Five, Six, Seven, Eight];
    let roles = crate::theme::light();
    let mut taken = Vec::new();
    let mut found = vec![None; chosen.len()];
    // Those that someone chose go first.
    for (at, colour) in chosen.iter().enumerate() {
        let Some(own) = colour.map(|it| {
            Hsla::from(gpui_kit::Rgba {
                r: f32::from(it[0]) / 255.,
                g: f32::from(it[1]) / 255.,
                b: f32::from(it[2]) / 255.,
                a: 1.,
            })
        }) else {
            continue;
        };
        let away = |other: &ChartColour| {
            let turn = (other.of(roles).h - own.h).abs();
            turn.min(1. - turn)
        };
        let free = ALL.iter().filter(|it| !taken.contains(*it));
        let nearest = match own.s < 0.12 {
            true => Some(Quiet).filter(|it| !taken.contains(it)),
            false => None,
        };
        let nearest = nearest.or_else(|| {
            free.min_by(|one, other| away(one).total_cmp(&away(other)))
                .copied()
        });
        taken.extend(nearest);
        found[at] = nearest;
    }
    let mut rest = ALL.into_iter().filter(|it| !taken.contains(it));
    let found = found.into_iter().enumerate();
    let found = found.map(|(at, own)| own.or_else(|| rest.next()).unwrap_or(ALL[at % 8]));
    found.collect()
}

impl ChartColour {
    pub fn of(self, roles: &Roles) -> Hsla {
        match self {
            // Not `in_progress`, which is as light as `done`, so those two would be equal in greys.
            ChartColour::One | ChartColour::Remaining => roles.chart_1,
            ChartColour::Two => roles.chart_2,
            ChartColour::Three => roles.chart_3,
            ChartColour::Four => roles.chart_4,
            ChartColour::Five => roles.chart_5,
            ChartColour::Six => roles.chart_6,
            ChartColour::Seven | ChartColour::Scope => roles.chart_7,
            ChartColour::Eight => roles.chart_8,
            ChartColour::Quiet => roles.line_input,
            ChartColour::Done => roles.done,
        }
    }
}

/// Numbers with one name. In a [`TimeChart`] x is a moment in seconds since 1970, in a [`BarChart`]
/// it is which place.
#[derive(Clone, Debug)]
pub struct Series {
    pub name: SharedString,
    pub colour: ChartColour,
    pub points: Vec<(f64, f64)>,
}

impl Series {
    pub fn new(
        name: impl Into<SharedString>,
        colour: ChartColour,
        points: impl IntoIterator<Item = (f64, f64)>,
    ) -> Series {
        let is_real = |point: &(f64, f64)| point.0.is_finite() && point.1.is_finite();
        let mut points: Vec<_> = points.into_iter().filter(is_real).collect();
        points.sort_by(|one, other| one.0.total_cmp(&other.0));
        Series {
            name: name.into(),
            colour,
            points,
        }
    }
}

/// What the numbers of a chart are, and so how they are written.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Unit {
    Number,
    /// To a tenth, because nobody needs more of how long something took.
    Days,
    /// Seconds of work, written as "2w 3d". A site decides how long a day and a week are.
    Time {
        hours_per_day: f64,
        days_per_week: f64,
    },
}

impl Unit {
    /// The number, short enough for next to an axis and exact enough for a tooltip.
    pub fn write(self, value: f64) -> String {
        if self == Unit::Days {
            return match (1e-6..0.05).contains(&value) {
                true => "<0.1".into(),
                false => number((value * 10.).round() / 10.),
            };
        }
        let Unit::Time {
            hours_per_day,
            days_per_week,
        } = self
        else {
            // Something is never "0". Less than this is only how a computer counts.
            return match (1e-6..0.005).contains(&value) {
                true => "<0.01".into(),
                false => number(value),
            };
        };
        let minutes = (value.abs() / 60.).round();
        let day = (hours_per_day * 60.).round();
        let mut left = minutes;
        let mut parts = Vec::new();
        for (length, name) in [
            ((hours_per_day * 60. * days_per_week).round(), "w"),
            (day, "d"),
            (60., "h"),
            (1., "m"),
        ] {
            let count = (left / length).floor();
            if count > 0. {
                parts.push(format!("{}{name}", number(count)));
                left -= count * length;
            }
        }
        // Two parts say enough: nobody needs the minutes of a week.
        parts.truncate(2);
        match parts.is_empty() {
            true => "0h".into(),
            false => format!("{}{}", if value < 0. { "-" } else { "" }, parts.join(" ")),
        }
    }

    /// Steps between round numbers, from small to large.
    fn steps(self) -> impl Iterator<Item = f64> {
        let tens = |unit: f64, from: i32| {
            (from..).flat_map(move |ten| [1., 2., 5.].map(|step| unit * step * 10f64.powi(ten)))
        };
        let (small, large) = match self {
            Unit::Number => (Vec::new(), tens(1., -2)),
            Unit::Days => (Vec::new(), tens(1., -1)),
            Unit::Time {
                hours_per_day,
                days_per_week,
            } => {
                let day = hours_per_day * 3600.;
                let small = [900., 1800., 3600., 7200., 14400., day];
                (small.into(), tens(day * days_per_week, 0))
            }
        };
        small.into_iter().chain(large)
    }
}

/// With thousands apart and at most two decimals: "1,204.5".
pub(crate) fn number(value: f64) -> String {
    let hundredths = (value.abs() * 100.).round();
    let mut text = crate::shell::thousands((hundredths / 100.).floor() as u64);
    let rest = (hundredths % 100.) as u64;
    if rest > 0 {
        text += format!(".{rest:02}").trim_end_matches('0');
    }
    if value < 0. && hundredths > 0. {
        text.insert(0, '-');
    }
    text
}

/// How an axis gives room to its numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bend {
    Straight,
    /// Large numbers get less room, so a few of them don't flatten the rest.
    CubeRoot,
    /// Every ten times as much gets the same room. Starts at 0, so it is of one more.
    Log,
}

impl Bend {
    pub fn of(self, value: f64) -> f64 {
        match self {
            Bend::Straight => value,
            Bend::CubeRoot => value.cbrt(),
            Bend::Log => value.max(0.).ln_1p(),
        }
    }
}

/// From numbers to pixels along one axis.
#[derive(Clone, Copy, Debug)]
struct Scale {
    /// The numbers at both ends.
    ends: (f64, f64),
    pixels: (f32, f32),
    bend: Bend,
}

impl Scale {
    fn at(&self, value: f64) -> f32 {
        let bend = |value: f64| self.bend.of(value);
        let (low, high) = (bend(self.ends.0), bend(self.ends.1));
        let share = match high > low {
            true => (bend(value) - low) / (high - low),
            false => 0.5,
        };
        self.pixels.0 + (self.pixels.1 - self.pixels.0) * share as f32
    }
}

/// Text height of everything in a chart: `text_xs`.
const SMALL: Pixels = px(12.);
/// Between the lines of the grid, at least.
const GRID: f32 = 36.;
/// Between two dates below a chart, at least.
const DATE_GAP: f32 = 12.;
/// Room above the highest line, for half a number, and at the right.
const EDGE: f32 = 8.;
/// Room for a number above or below a bar.
const NUMBER: f32 = 12.;
/// A line of text above a chart, with the room below it.
const LINE: Pixels = px(24.);
/// Below this height a chart on a wallboard has no room for both a legend and the name of its axis.
const TIGHT: Pixels = px(150.);
/// Room for what is below the chart.
const BELOW: f32 = 24.;

/// Round numbers for a vertical axis that has this many pixels. The last one is at or above
/// `high`.
fn ticks(low: f64, high: f64, unit: Unit, whole: bool, room: f32) -> Vec<f64> {
    let (low, high) = (low.min(0.), high.max(0.));
    let high = if low == high { 1. } else { high };
    // Above and below zero there are always two steps.
    let least = if low < 0. && high > 0. { 2. } else { 1. };
    let most = f64::from((room / GRID).floor().max(least));
    let fits = |step: &f64| (high / step).ceil() - (low / step).floor() <= most;
    let too_small = |step: &f64| whole && unit == Unit::Number && *step < 1.;
    let step = unit.steps().find(|step| !too_small(step) && fits(step));
    let step = step.unwrap_or(high - low);
    let (first, last) = ((low / step).floor() as i64, (high / step).ceil() as i64);
    (first..=last).map(|at| at as f64 * step).collect()
}

/// Round numbers from below the lowest to above the highest, without 0 when that is far away.
fn steps_between((low, high): (f64, f64), most: f64, whole: bool) -> Vec<f64> {
    let (low, high) = match high > low {
        true => (low, high),
        false => (low - 1., low + 1.),
    };
    let fits = |step: &f64| {
        let has_room = (high / step).ceil() - (low / step).floor() <= most;
        has_room && !(whole && *step < 1.)
    };
    let step = Unit::Number.steps().find(fits).unwrap_or(high - low);
    let (first, last) = ((low / step).floor(), (high / step).ceil());
    let count = (last - first) as usize;
    (0..=count).map(|at| (first + at as f64) * step).collect()
}

/// The same for an axis that isn't straight, where the lines are never evenly spaced. `gap` is what
/// they have between them at least.
fn bent_ticks(high: f64, unit: Unit, bend: Bend, room: f32, gap: f32) -> Vec<f64> {
    let high = if high > 0. { high } else { 1. };
    let top = unit.steps().find(|step| *step >= high).unwrap_or(high);
    let scale = Scale {
        ends: (0., top),
        pixels: (0., room),
        bend,
    };
    let mut found = vec![0.];
    // Close to zero every line would be a tiny number that nobody looks for.
    let least = match bend {
        Bend::Log => 1.,
        _ => top / 100.,
    };
    let real = unit.steps().skip_while(|step| *step < least);
    for step in real.take_while(|step| *step < top) {
        let at = scale.at(step);
        if at - scale.at(found[found.len() - 1]) >= gap && room - at >= gap {
            found.push(step);
        }
    }
    found.push(top);
    found
}

/// The moment a day starts. In some places midnight doesn't exist when the clock goes forward.
pub fn day_start(day: NaiveDate, zone: Tz) -> f64 {
    let hours = (0..4).filter_map(|hour| day.and_hms_opt(hour, 0, 0));
    let start = hours
        .filter_map(|time| zone.from_local_datetime(&time).earliest())
        .next();
    start.map_or(0., |time| time.timestamp() as f64)
}

fn moment(x: f64, zone: Tz) -> DateTime<Tz> {
    let time = DateTime::from_timestamp(x as i64, 0).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    time.with_timezone(&zone)
}

/// "Thu 3 Dec 2026", with the time unless it is midnight.
fn write_moment(x: f64, zone: Tz) -> String {
    let time = moment(x, zone);
    let is_day = x == day_start(time.date_naive(), zone);
    let pattern = if is_day {
        "%a %-d %b %Y"
    } else {
        "%a %-d %b %Y, %H:%M"
    };
    time.format(pattern).to_string()
}

/// Dates below a chart: days, weeks from Monday, months or years, as many as fit.
/// Each is the middle of its text, and the text.
fn dates(scale: Scale, zone: Tz, measure: &mut dyn FnMut(&str) -> f32) -> Vec<(f32, String)> {
    let (first, last) = (moment(scale.ends.0, zone), moment(scale.ends.1, zone));
    let day = first.date_naive();
    let monday = day - Days::new(u64::from(day.weekday().num_days_from_monday()));
    let every = |start: NaiveDate, days: usize| -> Box<dyn Iterator<Item = NaiveDate>> {
        Box::new(start.iter_days().step_by(days))
    };
    let months = |count: u32| -> Box<dyn Iterator<Item = NaiveDate>> {
        // Counted from January, so every third month is a quarter.
        let from = first.year() * 12;
        let at = move |step: u32| {
            let month = from + (step * count) as i32;
            NaiveDate::from_ymd_opt(month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1)
        };
        Box::new((0..).map_while(at))
    };
    let choices = [1, 2, 3]
        .map(|days| (every(day, days), false))
        .into_iter()
        .chain([7, 14].map(|days| (every(monday, days), false)))
        .chain([1, 3, 6, 12, 24, 60, 120].map(|count| (months(count), true)));
    let inside = scale.pixels.0..=scale.pixels.1;
    for (days, is_months) in choices {
        let mut end = f32::NEG_INFINITY;
        let mut found = Vec::new();
        let mut fits = true;
        for day in days.take_while(|day| *day <= last.date_naive()) {
            let x = scale.at(day_start(day, zone));
            if !inside.contains(&x) {
                continue;
            }
            let pattern = match (is_months, day.month()) {
                (true, 1) => "%Y",
                (true, _) => "%b",
                _ => "%-d %b",
            };
            let text = day.format(pattern).to_string();
            let half = measure(&text) / 2.;
            if x - half < end + DATE_GAP {
                fits = false;
                break;
            }
            end = x + half;
            found.push((x, text));
        }
        if fits && !found.is_empty() {
            return found;
        }
    }
    // Less than a day: say which one.
    let text = first.format("%-d %b").to_string();
    vec![((scale.pixels.0 + scale.pixels.1) / 2., text)]
}

/// What a chart says about one point.
struct Readout {
    title: SharedString,
    rows: Vec<Row>,
}

struct Row {
    colour: Option<ChartColour>,
    name: SharedString,
    value: SharedString,
}

impl Readout {
    /// In one line, for a screen reader.
    fn text(&self) -> String {
        let rows = self.rows.iter().map(|row| match row.value.is_empty() {
            true => row.name.to_string(),
            false => format!("{}: {}", row.name, row.value),
        });
        format!("{}. {}", self.title, rows.collect::<Vec<_>>().join(", "))
    }
}

/// The point someone is at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Marked {
    /// Which slice, dot or place, in the order they were given. In a [`TimeChart`]: which moment
    /// from the left, so use `x` to find a row in a table.
    pub index: usize,
    /// Its x: a moment, or which place.
    pub x: f64,
}

/// Keeps where someone is in a chart. A screen has one for each of its charts, and can read
/// [`ChartState::marked`] to mark the same moment in a table.
pub struct ChartState {
    focus: FocusHandle,
    /// With its place in the chart.
    marked: Option<(usize, Marked)>,
    by_keyboard: bool,
    /// Where the chart is, and its points in it, from the last time it was drawn.
    bounds: Bounds<Pixels>,
    points: Rc<[Point<f32>]>,
    /// Where the names next to a pie are.
    names: Bounds<Pixels>,
    /// Which dots are one depends on the size of the chart.
    groups: bool,
    /// Someone drags over it, to choose days.
    drag: Option<Drag>,
    /// The click that ends a drag isn't one.
    was_drag: bool,
}

/// From where to where someone drags, in pixels from the left of the chart.
#[derive(Clone, Copy)]
struct Drag {
    from: f32,
    to: f32,
    /// It went far enough. A hand moves a little during a click too.
    is_real: bool,
}

impl ChartState {
    pub fn new(cx: &App) -> ChartState {
        ChartState {
            focus: cx.focus_handle().tab_stop(true),
            marked: None,
            by_keyboard: false,
            bounds: Bounds::default(),
            points: Rc::new([]),
            names: Bounds::default(),
            groups: false,
            drag: None,
            was_drag: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Nothing once the keyboard is somewhere else. In the frame in which the numbers of a chart
    /// change this is still the old point, so look its row up with `get`.
    pub fn marked(&self, window: &Window) -> Option<Marked> {
        self.place(window).map(|(_, marked)| marked)
    }

    fn place(&self, window: &Window) -> Option<(usize, Marked)> {
        self.marked
            .filter(|_| !self.by_keyboard || self.focus.is_focused(window))
    }

    fn mark(
        &mut self,
        marked: Option<(usize, Marked)>,
        by_keyboard: bool,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        if self.marked != marked || self.by_keyboard != by_keyboard {
            (self.marked, self.by_keyboard) = (marked, by_keyboard);
            cx.notify();
        }
    }
}

type OnOpen = Rc<dyn Fn(Marked, &mut Window, &mut App)>;
/// Which point someone means with this place in the chart.
type Nearest = Rc<dyn Fn(Point<f32>, &ChartState) -> Option<usize>>;
type Read = Rc<dyn Fn(usize) -> Readout>;

/// What every chart has: a name, a place for the keyboard, the pointer and a tooltip.
struct Frame {
    state: Entity<ChartState>,
    label: SharedString,
    why_empty: SharedString,
    height: Pixels,
    /// As high as what it is in, for a wallboard.
    fills: bool,
    on_open: Option<OnOpen>,
}

/// How much larger than usual everything is. Only a wallboard has other text than 16 pixels.
fn scale(window: &Window) -> f32 {
    window.rem_size() / px(16.)
}

/// This many pixels, or more on a wallboard.
fn scaled(size: impl Into<Pixels>) -> Rems {
    rems(size.into() / px(16.))
}

/// The points of a chart, for the pointer and the keyboard.
struct Points {
    /// From left to right, so sorted.
    xs: Rc<[f64]>,
    /// What the caller calls each of them.
    ids: Rc<[usize]>,
    nearest: Nearest,
    read: Read,
    /// For bars: half of the widest that the bars of one place get. The tooltip stays off them.
    half: f32,
    /// They are below each other, so the up and down keys work too.
    is_list: bool,
}

impl Points {
    fn at(&self, place: usize) -> Option<(usize, Marked)> {
        let marked = Marked {
            index: *self.ids.get(place)?,
            x: *self.xs.get(place)?,
        };
        Some((place, marked))
    }
}

impl Frame {
    fn new(state: &Entity<ChartState>, label: SharedString, why_empty: SharedString) -> Frame {
        Frame {
            state: state.clone(),
            label,
            why_empty,
            height: px(280.),
            fills: false,
            on_open: None,
        }
    }

    /// Of what is painted.
    fn high(&self) -> Length {
        match self.fills {
            true => relative(1.).into(),
            false => scaled(self.height).into(),
        }
    }

    /// The point someone is at. After a change in the numbers that is the one closest to where
    /// they were, and the screen is drawn again, because it may have marked the old one.
    fn marked(&self, points: &Points, window: &Window, cx: &mut App) -> Option<usize> {
        let (place, marked) = self.state.read(cx).place(window)?;
        let now = match points.at(place) {
            Some((_, same)) if same == marked => return Some(place),
            _ => closest(&points.xs, marked.x).and_then(|place| points.at(place)),
        };
        self.state.update(cx, |state, _| state.marked = now);
        notify_later(&self.state, cx);
        now.map(|(place, _)| place)
    }

    /// `body` draws the chart. It gets the point someone is at.
    fn render(
        self,
        points: Points,
        window: &mut Window,
        cx: &mut App,
        body: impl FnOnce(Option<usize>, &mut Window, &mut App) -> AnyElement,
    ) -> AnyElement {
        self.render_with(points, true, window, cx, body)
    }

    /// Without a tooltip when all numbers are already next to the chart.
    fn render_with(
        self,
        points: Points,
        has_tooltip: bool,
        window: &mut Window,
        cx: &mut App,
        body: impl FnOnce(Option<usize>, &mut Window, &mut App) -> AnyElement,
    ) -> AnyElement {
        let roles = cx.roles();
        let id = ("chart", self.state.entity_id());
        let index = self.marked(&points, window, cx);
        if points.xs.is_empty() {
            return h_flex()
                .id(id)
                .role(Role::Image)
                .aria_label(format!("{}. {}", self.label, self.why_empty))
                .h(self.high())
                .w_full()
                .p_4()
                .justify_center()
                .text_sm()
                .text_center()
                .text_color(roles.text_muted)
                .child(div().min_w_0().max_w_96().child(self.why_empty))
                .test_support()
                .into_any_element();
        }
        let body = body(index, window, cx);
        let count = points.xs.len();
        let tooltip = index.map(|index| {
            let readout = (points.read)(index);
            let state = self.state.read(cx);
            // Screen readers read this when the arrow keys move to another point.
            let spoken = div()
                .id("point")
                .absolute()
                .size_0()
                .role(Role::ListBoxOption)
                .aria_label(readout.text())
                .aria_selected(true)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .aria_active_descendant()
                .test_support();
            let at = state.points.get(index).copied().unwrap_or_default();
            let width = state.bounds.size.width.as_f32();
            let half = match state.points.get(..2) {
                Some([one, other]) if points.half > 0. => (other.x - one.x) / 2.,
                _ => 0.,
            };
            let tooltip =
                has_tooltip.then(|| tooltip(&readout, at, (points.half, half), width, cx));
            div().absolute().inset_0().child(spoken).children(tooltip)
        });

        let points = Rc::new(points);
        let at = {
            let (state, points) = (self.state.clone(), points.clone());
            move |position: Point<Pixels>, cx: &App| {
                let state = state.read(cx);
                let place = position - state.bounds.origin;
                let place = point(place.x.as_f32(), place.y.as_f32());
                points.at((points.nearest)(place, state)?)
            }
        };
        let (at_move, at_click) = (at.clone(), at);
        let (moved, left, pressed, clicked) = (
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
        );
        let on_open = self.on_open;
        div()
            .id(id)
            .role(Role::ListBox)
            .aria_label(self.label)
            .test_support()
            .track_focus(&self.state.read(cx).focus)
            .key_context(
                match index.is_some() || self.state.read(cx).drag.is_some() {
                    true => shortcuts::CHART_POINT,
                    false => shortcuts::CHART,
                },
            )
            .relative()
            .w_full()
            .when(self.fills, |chart| chart.flex_1().min_h_0())
            .rounded(cx.theme().radius)
            // A shadow also lies under the chart, and without this it would show through.
            .bg(roles.raised)
            .focus_visible(|chart| chart.shadow(vec![ring(roles.accent_text, 2.)]))
            .when(on_open.is_some() && index.is_some(), |chart| {
                chart.cursor_pointer()
            })
            .on_mouse_move(move |event, _, cx| {
                // Such as a handle of the overview.
                if event.dragging() {
                    return;
                }
                let marked = at_move(event.position, cx);
                moved.update(cx, |state, cx| state.mark(marked, false, cx));
            })
            .on_hover(move |inside, _, cx| {
                left.update(cx, |state, cx| {
                    if !inside && !state.by_keyboard {
                        state.mark(None, false, cx);
                    }
                });
            })
            .on_key_down(move |event, window, cx| {
                let now = pressed.read(cx).place(window).map(|(place, _)| place);
                let last = count - 1;
                let far = (count / 10).max(1);
                let keystroke = &event.keystroke;
                if keystroke.modifiers.modified() {
                    return;
                }
                if keystroke.key == "escape" && pressed.read(cx).drag.is_some() {
                    pressed.update(cx, |state, cx| {
                        // Letting go after that isn't a click either.
                        (state.drag, state.was_drag) = (None, true);
                        cx.notify();
                    });
                    return cx.stop_propagation();
                }
                let key = match keystroke.key.as_str() {
                    "up" if points.is_list => "left",
                    "down" if points.is_list => "right",
                    key => key,
                };
                let next = match (key, now) {
                    ("pagedown", now) => Some(now.map_or(0, |now| (now + far).min(last))),
                    ("pageup", now) => Some(now.map_or(last, |now| now.saturating_sub(far))),
                    ("escape", Some(_)) => None,
                    ("home", _) | ("right", None) => Some(0),
                    ("end", _) | ("left", None) => Some(last),
                    ("right", Some(now)) => Some((now + 1).min(last)),
                    ("left", Some(now)) => Some(now.min(last).saturating_sub(1)),
                    _ => return,
                };
                let next = next.and_then(|place| points.at(place));
                pressed.update(cx, |state, cx| state.mark(next, true, cx));
                cx.stop_propagation();
            })
            .when_some(on_open, |chart, on_open| {
                // GPUI makes a click of Enter and the space bar too.
                chart.on_click(move |event, window, cx| {
                    // The first click can have moved something else to this place.
                    if event.click_count() > 1 {
                        return;
                    }
                    if !event.is_keyboard() && clicked.read(cx).was_drag {
                        return;
                    }
                    let marked = match event.is_keyboard() {
                        true => clicked.read(cx).place(window),
                        false => at_click(event.position(), cx),
                    };
                    if let Some((_, marked)) = marked {
                        on_open(marked, window, cx);
                    }
                })
            })
            .child(body)
            .children(tooltip)
            .into_any_element()
    }
}

/// The numbers at one point, on the side of it that has the most room, so it stays in the chart.
/// `halves` are those of the bars and of their whole place.
fn tooltip(
    readout: &Readout,
    at: Point<f32>,
    halves: (f32, f32),
    width: f32,
    cx: &App,
) -> AnyElement {
    const NARROWEST: f32 = 160.;
    let roles = cx.roles();
    let on_left = at.x > width / 2.;
    let room = if on_left { at.x } else { width - at.x };
    // Next to the bars, unless there is too little left to read it.
    let least = halves.0.max(8.) + 8.;
    let away = match room - halves.1 >= NARROWEST {
        true => halves.1.max(least),
        false => least,
    };
    let rows = readout.rows.iter().map(|row| {
        h_flex()
            .gap_2()
            .children(row.colour.map(|colour| {
                div()
                    .flex_shrink_0()
                    .w_3()
                    .h(px(3.))
                    .rounded_full()
                    .bg(colour.of(roles))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(roles.text_muted)
                    .child(row.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(row.value.clone()),
            )
    });
    v_flex()
        .id("tooltip")
        .absolute()
        .top_0()
        .map(|tip| match on_left {
            true => tip.right(px(width - at.x + away)),
            false => tip.left(px(at.x + away)),
        })
        .max_w(px((room - away).max(0.)))
        .p_2()
        .gap_0p5()
        .line_height(relative(1.3))
        .rounded(cx.theme().radius)
        .bg(roles.menu)
        .border_1()
        .border_color(roles.line)
        .shadow_md()
        .text_xs()
        .child(div().truncate().child(readout.title.clone()))
        .children(rows)
        .test_support()
        .into_any_element()
}

/// Which of these sorted numbers is closest.
fn closest(sorted: &[f64], x: f64) -> Option<usize> {
    let after = sorted.partition_point(|at| *at < x);
    let before = after.checked_sub(1);
    match (before, sorted.get(after)) {
        (Some(before), Some(next)) if x - sorted[before] <= next - x => Some(before),
        (_, Some(_)) => Some(after),
        (before, None) => before,
    }
}

/// The same for points of a chart that are drawn from left to right.
fn closest_point(at: Point<f32>, state: &ChartState) -> Option<usize> {
    let points = &state.points;
    let after = points.partition_point(|point| point.x < at.x);
    let before = after.checked_sub(1);
    match (before, points.get(after)) {
        (Some(before), Some(next)) if at.x - points[before].x <= next.x - at.x => Some(before),
        (_, Some(_)) => Some(after),
        (before, None) => before,
    }
}

/// Where the axes of a chart are. All pixels are from its top left corner.
#[derive(Debug)]
struct Plan {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    /// Where the texts below the chart start.
    below: f32,
    y: Scale,
    /// The lines of the grid.
    ticks: Vec<(f32, String)>,
}

/// What the vertical axis has to show.
#[derive(Clone, Copy)]
struct Range {
    low: f64,
    high: f64,
    /// Every number is a whole one, so the axis has no halves.
    whole: bool,
    unit: Unit,
    bend: Bend,
}

impl Range {
    fn of(values: impl IntoIterator<Item = f64>, unit: Unit) -> Range {
        let start = Range {
            low: 0.,
            high: 0.,
            whole: true,
            unit,
            bend: Bend::Straight,
        };
        values.into_iter().fold(start, |range, value| Range {
            low: range.low.min(value),
            high: range.high.max(value),
            whole: range.whole && value.fract() == 0.,
            ..range
        })
    }
}

impl Plan {
    /// `names` is the room at the right for the names of areas, and `numbers` the extra room
    /// above and below for the numbers of bars.
    fn new(
        size: (f32, f32),
        range: Range,
        names: f32,
        numbers: (f32, f32),
        measure: &mut dyn FnMut(&str) -> f32,
    ) -> Plan {
        let top = EDGE + numbers.0;
        let bottom = (size.1 - BELOW - numbers.1).max(top + 1.);
        let room = bottom - top;
        let ticks = match range.bend {
            Bend::Straight => ticks(range.low, range.high, range.unit, range.whole, room),
            bend => bent_ticks(range.high, range.unit, bend, room, GRID),
        };
        let y = Scale {
            ends: (ticks[0], ticks[ticks.len() - 1]),
            pixels: (bottom, top),
            bend: range.bend,
        };
        let ticks: Vec<_> = ticks
            .into_iter()
            .map(|tick| (y.at(tick), range.unit.write(tick)))
            .collect();
        let widest = ticks.iter().map(|(_, text)| measure(text));
        let left = widest.fold(0., f32::max).ceil() + EDGE;
        Plan {
            left,
            right: (size.0 - EDGE - names).max(left + 1.),
            top,
            bottom,
            below: bottom + numbers.1,
            y,
            ticks,
        }
    }

    /// The grid, the numbers next to it and what is written below it.
    fn paint(&self, below: &[(f32, String)], ink: &mut Ink) {
        let roles = ink.roles;
        let zero = self.y.at(0.);
        for (y, text) in &self.ticks {
            let colour = if *y == zero {
                roles.line_input
            } else {
                roles.line
            };
            ink.rect((self.left, *y), (self.right - self.left, 1.), colour);
            let at = (self.left - EDGE, *y);
            ink.text(text, at, TextAlign::Right, roles.text_muted);
        }
        for (x, text) in below {
            let half = ink.measure(text) / 2.;
            let x = x.min(ink.width - half).max(half);
            let at = (x, self.below + BELOW / 2. + 2.);
            ink.text(text, at, TextAlign::Center, roles.text_muted);
        }
    }
}

/// Paints in pixels from the top left corner of a chart.
struct Ink<'a> {
    origin: Point<Pixels>,
    /// How many real pixels one of its own is.
    scale: f32,
    width: f32,
    roles: &'static Roles,
    window: &'a mut Window,
    cx: &'a mut App,
    /// Where it writes a picture, instead of drawing in the window.
    svg: Option<picture::Svg>,
}

/// GPUI stops the app when a text that it paints has a new line in it.
fn one_line(text: &str) -> SharedString {
    text.replace(['\n', '\r'], " ").into()
}

/// Dashes of what isn't data: a guideline, an average, today.
const DASHES: [Pixels; 2] = [px(6.), px(4.)];

impl Ink<'_> {
    fn at(&self, x: f32, y: f32) -> Point<Pixels> {
        self.origin + point(self.long(x), self.long(y))
    }

    fn long(&self, length: f32) -> Pixels {
        px(length * self.scale)
    }

    fn measure(&mut self, text: &str) -> f32 {
        measure_text_width(&one_line(text), SMALL, self.window)
    }

    /// The text, cut off when it is wider than this.
    fn fit(&mut self, text: &str, width: f32) -> SharedString {
        truncate_text_to_width(&one_line(text), SMALL, width, self.window)
    }

    fn rect(&mut self, from: (f32, f32), (width, height): (f32, f32), colour: Hsla) {
        if let Some(svg) = &mut self.svg {
            return svg.rect(from, (width, height), 0., colour);
        }
        let bounds = Bounds::new(
            self.at(from.0, from.1),
            size(self.long(width), self.long(height)),
        );
        self.window.paint_quad(fill(bounds, colour));
    }

    /// `y` is the middle of the text.
    fn text(&mut self, text: &str, (x, y): (f32, f32), align: TextAlign, colour: Hsla) {
        if let Some(svg) = &mut self.svg {
            return svg.text(text, (x, y), SMALL.as_f32(), align, colour);
        }
        let size = SMALL * self.scale;
        let from = point(self.long(x), self.long(y) - size / 2.);
        let text = Text::new(one_line(text), from, colour)
            .font_size(size)
            .align(align);
        let bounds = Bounds::new(self.origin, gpui_kit::size(self.long(self.width), px(0.)));
        PlotLabel::new(vec![text]).paint(&bounds, self.window, self.cx);
    }

    fn line(&mut self, points: &[(f32, f32)], width: f32, is_dashed: bool, colour: Hsla) {
        let [first, rest @ ..] = points else { return };
        if rest.is_empty() {
            return self.dot(*first, 4., colour);
        }
        if let Some(svg) = &mut self.svg {
            return svg.line(points, width, is_dashed, colour);
        }
        let mut path = PathBuilder::stroke(self.long(width));
        if is_dashed {
            path = path.dash_array(&DASHES.map(|it| it * self.scale));
        }
        path.move_to(self.at(first.0, first.1));
        for (x, y) in rest {
            path.line_to(self.at(*x, *y));
        }
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// A line that stays level until the next point. In rectangles, because GPUI needs 30 ms to
    /// draw a path with thousands of corners.
    fn steps(&mut self, points: &[(f32, f32)], colour: Hsla) {
        if let [only] = points {
            return self.dot(*only, 4., colour);
        }
        for pair in points.windows(2) {
            let ((from, y), (to, next)) = (pair[0], pair[1]);
            self.rect((from - 1., y - 1.), (to - from + 2., 2.), colour);
            self.rect(
                (to - 1., y.min(next) - 1.),
                (2., (next - y).abs() + 2.),
                colour,
            );
        }
    }

    /// One number for the whole chart. With an edge, so it can be seen on a bar too.
    fn across(&mut self, plan: &Plan, value: f64) {
        let y = plan.y.at(value);
        self.rect(
            (plan.left, y - 2.),
            (plan.right - plan.left, 4.),
            self.roles.raised,
        );
        let line = [(plan.left, y), (plan.right, y)];
        self.line(&line, 1.5, true, self.roles.text);
    }

    /// What is between two lines that go from left to right.
    fn between(&mut self, upper: &[(f32, f32)], lower: &[(f32, f32)], colour: Hsla) {
        if let Some(svg) = &mut self.svg {
            return svg.area(upper.iter().chain(lower.iter().rev()), colour);
        }
        let mut outline = upper.iter().chain(lower.iter().rev());
        let Some((x, y)) = outline.next() else { return };
        let mut path = PathBuilder::fill();
        path.move_to(self.at(*x, *y));
        for (x, y) in outline {
            path.line_to(self.at(*x, *y));
        }
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// See-through, so the ones below it still show.
    fn bubble(&mut self, (x, y): (f32, f32), radius: f32, fill: Hsla, edge: Hsla, width: f32) {
        let from = self.at(x - radius, y - radius);
        self.window.paint_quad(quad(
            Bounds::new(from, size(self.long(radius * 2.), self.long(radius * 2.))),
            self.long(radius),
            fill,
            self.long(width),
            edge,
            BorderStyle::Solid,
        ));
    }

    /// With an edge in the colour of what is behind it, so dots that overlap stay apart.
    fn dot(&mut self, (x, y): (f32, f32), radius: f32, colour: Hsla) {
        if let Some(svg) = &mut self.svg {
            return svg.dot((x, y), radius, colour);
        }
        let side = self.long((radius + 1.) * 2.);
        let from = self.at(x - radius - 1., y - radius - 1.);
        self.window.paint_quad(quad(
            Bounds::new(from, size(side, side)),
            side / 2.,
            colour,
            self.long(1.),
            self.roles.raised,
            BorderStyle::Solid,
        ));
    }
}

/// A line with at most four points per pixel: where it comes in, its lowest, its highest and where
/// it goes out. It looks the same, and thousands of points are drawn in time.
fn thin(points: impl IntoIterator<Item = (f32, f32)>) -> Vec<(f32, f32)> {
    let mut found: Vec<(f32, f32)> = Vec::new();
    // Where the points of this pixel start in `found`.
    let mut start = 0;
    for (x, y) in points {
        let same = found
            .get(start)
            .is_some_and(|first| first.0.floor() == x.floor());
        if !same {
            // Flat within the pixel that is done now: one point says it all.
            let heights = found[start..].iter().map(|point| point.1);
            let (low, high) = heights.fold((f32::MAX, f32::MIN), |ends, y| {
                (ends.0.min(y), ends.1.max(y))
            });
            if high - low < 0.5 {
                found.truncate(start + 1);
            }
            start = found.len();
        }
        found.push((x, y));
        if found.len() - start > 4 {
            // Of the three in the middle, the one that isn't the lowest or the highest goes.
            let middle = &found[start + 1..start + 4];
            let by_height =
                |one: &usize, other: &usize| middle[*one].1.total_cmp(&middle[*other].1);
            let mut order = [0, 1, 2];
            order.sort_by(|one, other| by_height(one, other));
            found.remove(start + 1 + order[1]);
        }
    }
    found
}

/// The part of a chart that is painted. `paint` gets the size and says where the points are.
fn plot(
    state: Entity<ChartState>,
    height: Length,
    paint: impl FnOnce((f32, f32), &mut Ink) -> Rc<[Point<f32>]> + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let roles = cx.roles();
            let scale = scale(window);
            let size = bounds.size.map(|it| it.as_f32() / scale);
            let size = (size.width, size.height);
            let mut ink = Ink {
                origin: bounds.origin,
                scale,
                width: size.0,
                roles,
                window,
                cx,
                svg: None,
            };
            let points = paint(size, &mut ink);
            let changed = state.update(cx, |state, _| {
                let changed = state.bounds != bounds || state.points != points;
                let is_resized = state.bounds.size != bounds.size;
                (state.bounds, state.points) = (bounds, points);
                changed && state.marked.is_some() || is_resized && state.groups
            });
            // The tooltip was placed before this.
            if changed {
                notify_later(&state, cx);
            }
        },
    )
    .w_full()
    .h(height)
    .into_any_element()
}

/// Draws everything that reads this again, after the frame that is being drawn now.
fn notify_later(state: &Entity<ChartState>, cx: &mut App) {
    let state = state.clone();
    cx.defer(move |cx| state.update(cx, |_, cx| cx.notify()));
}
