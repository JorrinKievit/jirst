//! Numbers over time: lines, areas on top of each other, bands, dots, and moments with a name.

use gpui_kit::{
    CursorStyle, DispatchPhase, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, RenderOnce,
};

use super::*;
use crate::theme::{band_wash, chart_wash};

/// Between two numbers that belong together, such as an average and its spread.
#[derive(Clone, Debug)]
pub struct Band {
    pub name: SharedString,
    pub colour: ChartColour,
    /// A moment, the lowest and the highest.
    pub points: Vec<(f64, f64, f64)>,
}

/// How far someone drags before it is more than a click, in pixels.
const LEAST_DRAG: f32 = 4.;
/// The colour before the name of an area, with the room after it.
const SIGN: f32 = 7.;
/// The most room for the names of areas.
const MOST_NAME: f32 = 160.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Course {
    Straight,
    Steps,
    /// Straight and dashed, for what should happen and not what did.
    Guide,
}

struct Line {
    series: Series,
    course: Course,
}

/// Lines, areas and marks over time.
#[derive(IntoElement)]
pub struct TimeChart {
    pub(super) frame: Frame,
    zone: Tz,
    unit: Unit,
    axis: Option<SharedString>,
    lines: Vec<Line>,
    /// Whether what is between the first two lines has a colour.
    is_compared: bool,
    areas: Vec<Series>,
    bands: Vec<Band>,
    off: Vec<(f64, f64)>,
    marks: Vec<(f64, SharedString)>,
    events: Vec<(f64, SharedString)>,
    also: Vec<Series>,
    is_daily: bool,
    across: Vec<(f64, SharedString)>,
    /// From when until when something can happen.
    ranges: Vec<(f64, f64, SharedString)>,
    span: Option<(f64, f64)>,
    is_stacked: bool,
    names_at_end: bool,
    /// With their place in what the caller gave.
    pub(super) dots: Vec<(usize, Dot)>,
    pub(super) dots_name: SharedString,
    pub(super) bend: Bend,
    /// The axis goes at least this far, also when dots that are one now don't.
    pub(super) highest: f64,
    pub(super) on_days: Option<OnDays>,
}

pub(super) type OnDays = Rc<dyn Fn((NaiveDate, NaiveDate), &mut Window, &mut App)>;

impl TimeChart {
    /// `label` is for screen readers and says what the chart shows. `why_empty` is on the chart
    /// when it has no numbers.
    pub fn new(
        state: &Entity<ChartState>,
        label: impl Into<SharedString>,
        why_empty: impl Into<SharedString>,
        zone: Tz,
    ) -> TimeChart {
        TimeChart {
            frame: Frame::new(state, label.into(), why_empty.into()),
            zone,
            unit: Unit::Number,
            axis: None,
            lines: Vec::new(),
            is_compared: false,
            areas: Vec::new(),
            bands: Vec::new(),
            off: Vec::new(),
            marks: Vec::new(),
            events: Vec::new(),
            also: Vec::new(),
            is_daily: false,
            across: Vec::new(),
            ranges: Vec::new(),
            span: None,
            is_stacked: true,
            names_at_end: false,
            dots: Vec::new(),
            dots_name: SharedString::default(),
            bend: Bend::Straight,
            highest: 0.,
            on_days: None,
        }
    }

    /// A straight line from point to point.
    pub fn line(self, series: Series) -> TimeChart {
        self.with_line(series, Course::Straight)
    }

    /// Two lines with the room between them in the colour of the upper one. Both have a number at
    /// the same moments, and they are the first lines of the chart.
    pub fn compared(mut self, one: Series, other: Series) -> TimeChart {
        self.is_compared = self.lines.is_empty();
        self.line(one).line(other)
    }

    /// A line that stays the same until the next point. It ends at its last one: add one for now.
    pub fn steps(self, series: Series) -> TimeChart {
        self.with_line(series, Course::Steps)
    }

    /// A dashed line for what was planned. Without points it isn't in the legend either.
    pub fn guide(self, series: Series) -> TimeChart {
        match series.points.is_empty() {
            true => self,
            false => self.with_line(series, Course::Guide),
        }
    }

    fn with_line(mut self, series: Series, course: Course) -> TimeChart {
        self.lines.push(Line { series, course });
        self
    }

    /// An area on top of the ones before it. The first is at the bottom.
    pub fn area(mut self, series: Series) -> TimeChart {
        self.areas.push(series);
        self
    }

    /// Has every area start at the bottom, for parts of the area before it. Give the largest first.
    pub fn overlapping(mut self) -> TimeChart {
        self.is_stacked = false;
        self
    }

    pub fn band(mut self, mut band: Band) -> TimeChart {
        band.points
            .retain(|(x, low, high)| x.is_finite() && low.is_finite() && high.is_finite());
        self.bands.push(band);
        self
    }

    /// Days nobody works, from one moment to another.
    pub fn off(mut self, off: impl IntoIterator<Item = (f64, f64)>) -> TimeChart {
        self.off.extend(off);
        self
    }

    /// When something can happen, from the earliest moment to the latest.
    pub fn range(mut self, from: f64, to: f64, name: impl Into<SharedString>) -> TimeChart {
        self.ranges.push((from, to, name.into()));
        self
    }

    /// A moment with a name, such as "Today". When two names don't fit next to each other, the one
    /// that was given first stays.
    pub fn mark(mut self, x: f64, name: impl Into<SharedString>) -> TimeChart {
        self.marks.push((x, name.into()));
        self
    }

    /// What happened at the points, for the tooltip.
    pub fn events(mut self, events: impl IntoIterator<Item = (f64, SharedString)>) -> TimeChart {
        self.events.extend(events);
        self
    }

    /// Numbers that are only in the tooltip, such as how many are in progress.
    pub fn also(mut self, series: Series) -> TimeChart {
        self.also.push(series);
        self
    }

    /// Each point is about a whole day, so the tooltip leaves out the time.
    pub fn daily(mut self) -> TimeChart {
        self.is_daily = true;
        self
    }

    /// One number for the whole chart, such as an average.
    pub fn across(mut self, value: f64, name: impl Into<SharedString>) -> TimeChart {
        self.across.push((value, name.into()));
        self
    }

    /// From when until when. Otherwise from the first point until the last.
    pub fn span(mut self, from: f64, to: f64) -> TimeChart {
        self.span = Some((from, to));
        self
    }

    pub fn unit(mut self, unit: Unit) -> TimeChart {
        self.unit = unit;
        self
    }

    /// What the numbers at the left are, such as "Elapsed time, in days".
    pub fn axis(mut self, name: impl Into<SharedString>) -> TimeChart {
        self.axis = Some(name.into());
        self
    }

    /// Writes the name of each area next to its right end, and leaves the legend out.
    pub fn names_at_end(mut self) -> TimeChart {
        self.names_at_end = true;
        self
    }

    pub fn height(mut self, height: impl Into<Pixels>) -> TimeChart {
        self.frame.height = height.into();
        self
    }

    /// As high as what it is in, which is this much. When that is little, the chart needs it more
    /// than the name of its axis does.
    pub fn fill(mut self, height: Pixels) -> TimeChart {
        self.frame.fills = true;
        self.frame.height = height;
        self
    }

    /// A click on a point, or Enter.
    pub fn on_open(
        mut self,
        on_open: impl Fn(Marked, &mut Window, &mut App) + 'static,
    ) -> TimeChart {
        self.frame.on_open = Some(Rc::new(on_open));
        self
    }

    /// The chart with this title, as an SVG.
    pub fn picture(
        &self,
        title: &str,
        notes: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> String {
        let (keys, axis) = (self.keys(cx.roles()), self.axis.clone());
        let height = self.frame.height;
        picture::draw(
            (title, notes),
            keys,
            axis,
            height,
            window,
            cx,
            |size, ink| {
                let moments = self.moments();
                let placed = self.plan(size, &moments, &mut |text| ink.measure(text));
                self.paint(&placed, &moments, None, ink);
            },
        )
    }

    /// From when until when, or nothing if there are no numbers.
    fn ends(&self) -> Option<(f64, f64)> {
        let lines = self.lines.iter().map(|line| &line.series);
        let points = lines.chain(&self.areas).flat_map(|series| &series.points);
        let bands = self.bands.iter().flat_map(|band| &band.points);
        let xs = points.map(|point| point.0);
        let xs = xs.chain(bands.map(|point| point.0));
        let xs = xs.chain(self.dots.iter().map(|(_, dot)| dot.x));
        let (from, to) = xs.fold((f64::MAX, f64::MIN), |ends, x| {
            (ends.0.min(x), ends.1.max(x))
        });
        if from > to {
            return None;
        }
        let (from, to) = self.span.unwrap_or((from, to));
        // One moment is in the middle of its day and the ones around it.
        const DAY: f64 = 86_400.;
        Some(if to > from {
            (from, to)
        } else {
            (from - DAY, from + DAY)
        })
    }

    /// The dots that can be seen.
    fn seen(&self) -> impl Iterator<Item = &(usize, Dot)> {
        let ends = self.ends();
        let dots = self.dots.iter();
        dots.filter(move |(_, dot)| ends.is_some_and(|(from, to)| from <= dot.x && dot.x <= to))
    }

    /// Every moment that can be seen and has a number or a name.
    pub(super) fn moments(&self) -> Vec<f64> {
        let Some((from, to)) = self.ends() else {
            return Vec::new();
        };
        if self.has_dots() {
            return self.seen().map(|(_, dot)| dot.x).collect();
        }
        // A guideline has no points of its own to stop at, unless there is nothing else.
        let is_real = |line: &&Line| line.course != Course::Guide && !line.series.points.is_empty();
        let has_real = self.areas.iter().any(|area| !area.points.is_empty())
            || self.lines.iter().any(|line| is_real(&line));
        let lines = self.lines.iter();
        let lines = lines.filter(|line| !has_real || is_real(line));
        let mut xs: Vec<f64> = lines
            .map(|line| &line.series)
            .chain(&self.areas)
            .flat_map(|series| series.points.iter().map(|point| point.0))
            .chain(self.marks.iter().map(|(at, _)| *at))
            .filter(|x| (from..=to).contains(x))
            .collect();
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        if xs.is_empty() {
            // Something can cross this part of the time without a point in it.
            let lines = self.lines.iter().map(|line| &line.series);
            let all: Vec<_> = lines.chain(&self.areas).collect();
            let has_value = |x: &f64| {
                let mut values = all.iter().map(|series| value_at(&series.points, *x, false));
                values.any(|value| value.is_some())
            };
            xs = [from, to].into_iter().filter(has_value).collect();
        }
        xs
    }

    pub(super) fn has_dots(&self) -> bool {
        !self.dots_name.is_empty()
    }

    fn keys(&self, roles: &Roles) -> Vec<Key> {
        let mut keys = Vec::new();
        if self.has_dots() {
            keys.push(Key::new(Shape::Dot, roles.chart_1, self.dots_name.clone()));
        }
        // The one on top first, as in the chart.
        let areas = self.areas.iter().rev().filter(|_| !self.names_at_end);
        keys.extend(
            areas.map(|area| Key::new(Shape::Area, area.colour.of(roles), area.name.clone())),
        );
        keys.extend(self.lines.iter().map(|line| {
            let shape = match line.course {
                Course::Guide => Shape::Dashes,
                _ => Shape::Line,
            };
            let colour = line.series.colour.of(roles);
            Key::new(shape, colour, line.series.name.clone())
        }));
        let bands = self.bands.iter();
        keys.extend(
            bands.map(|band| Key::new(Shape::Band, band.colour.of(roles), band.name.clone())),
        );
        let ranges = self.ranges.iter();
        keys.extend(ranges.map(|(.., name)| Key::new(Shape::Band, roles.text_muted, name.clone())));
        keys.extend(self.across.iter().map(|(value, name)| {
            let name = format!("{name} {}", self.unit.write(*value));
            Key::new(Shape::Dashes, roles.text, name)
        }));
        keys
    }

    fn readout(&self, moments: &[f64], index: usize) -> Readout {
        let x = moments[index];
        let row = |colour, name: &SharedString, value: f64| Row {
            colour: Some(colour),
            name: name.clone(),
            value: self.unit.write(value).into(),
        };
        let mut rows = Vec::new();
        if self.has_dots()
            && let Some((_, dot)) = self.seen().nth(index)
        {
            rows.push(row(ChartColour::One, &dot.name, dot.y));
        }
        for Line { series, course } in &self.lines {
            if let Some(value) = value_at(&series.points, x, *course == Course::Steps) {
                // Nobody planned a hundredth of a point.
                let value = match (course, self.unit) {
                    (Course::Guide, Unit::Number) => (value * 10.).round() / 10.,
                    _ => value,
                };
                rows.push(row(series.colour, &series.name, value));
            }
        }
        for area in self.areas.iter().rev() {
            if let Some(value) = value_at(&area.points, x, false) {
                rows.push(row(area.colour, &area.name, value));
            }
        }
        for band in &self.bands {
            let edge = |high: bool| {
                let points = band.points.iter();
                let points = points.map(|point| (point.0, if high { point.2 } else { point.1 }));
                value_at(&points.collect::<Vec<_>>(), x, false)
            };
            if let (Some(low), Some(high)) = (edge(false), edge(true)) {
                rows.push(Row {
                    colour: Some(band.colour),
                    name: band.name.clone(),
                    value: format!("{} to {}", self.unit.write(low), self.unit.write(high)).into(),
                });
            }
        }
        for series in &self.also {
            if let Some(value) = value_at(&series.points, x, false) {
                rows.push(Row {
                    colour: None,
                    ..row(series.colour, &series.name, value)
                });
            }
        }
        const MOST: usize = 3;
        let events = self.events.iter().filter(|(at, _)| *at == x);
        let mut texts: Vec<_> = events.map(|(_, text)| text.clone()).collect();
        if texts.len() > MOST {
            texts = vec![format!("{} changes", texts.len()).into()];
        }
        let marks = self.marks.iter().filter(|(at, _)| *at == x);
        texts.extend(marks.map(|(_, name)| name.clone()));
        rows.extend(texts.into_iter().map(|name| Row {
            colour: None,
            name,
            value: SharedString::default(),
        }));

        Readout {
            title: match self.is_daily {
                true => moment(x, self.zone).format("%a %-d %b %Y").to_string(),
                false => write_moment(x, self.zone),
            }
            .into(),
            rows,
        }
    }

    /// The lower and upper edge of each area, in numbers.
    fn stack(&self) -> Vec<Vec<(f64, f64, f64)>> {
        let mut xs: Vec<f64> = self
            .areas
            .iter()
            .flat_map(|area| area.points.iter().map(|point| point.0))
            .collect();
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        // Up to the edges of the chart, also when no point is there.
        if let (Some((from, to)), Some(first), Some(last)) =
            (self.ends(), xs.first().copied(), xs.last().copied())
        {
            xs.retain(|x| (from..=to).contains(x));
            if first < from && from <= last {
                xs.insert(0, from);
            }
            if first <= to && to < last {
                xs.push(to);
            }
        }
        // One moment with a span around it holds for all of that.
        let only = match (&xs[..], self.span) {
            ([only], Some(_)) if self.is_stacked => Some(*only),
            _ => None,
        };
        if let (Some(_), Some((from, to))) = (only, self.ends()) {
            xs = vec![from, to];
        }
        let mut tops = vec![0.; xs.len()];
        let areas = self.areas.iter().map(|area| {
            let edges = xs.iter().zip(&mut tops).map(|(x, top)| {
                let low = if self.is_stacked { *top } else { 0. };
                *top = low + value_at(&area.points, only.unwrap_or(*x), false).unwrap_or(0.);
                (*x, low, *top)
            });
            edges.collect()
        });
        areas.collect()
    }

    fn heights(&self, stack: &[Vec<(f64, f64, f64)>]) -> Range {
        let lines = self.lines.iter().flat_map(|line| &line.series.points);
        let bands = self.bands.iter().flat_map(|band| &band.points);
        let values = lines
            .map(|point| point.1)
            .chain(stack.iter().flatten().map(|edge| edge.2))
            .chain(bands.flat_map(|(_, low, high)| [*low, *high]))
            .chain(self.seen().map(|(_, dot)| dot.y))
            .chain(self.across.iter().map(|(value, _)| *value))
            .chain([self.highest]);
        Range {
            bend: self.bend,
            ..Range::of(values, self.unit)
        }
    }

    /// Where everything goes in a chart of this size.
    pub(super) fn plan(
        &self,
        size: (f32, f32),
        moments: &[f64],
        measure: &mut dyn FnMut(&str) -> f32,
    ) -> Placed {
        let stack = self.stack();
        let names = match self.names_at_end {
            true => {
                self.areas
                    .iter()
                    .map(|area| measure(&area.name))
                    .fold(0., f32::max)
                    + EDGE
                    + SIGN
            }
            false => 0.,
        };
        // Names that don't fit are cut off. The tooltip has them.
        let names = names.min(MOST_NAME).min(size.0 / 3.);
        let plan = Plan::new(size, self.heights(&stack), names, (0., 0.), measure);
        let (from, to) = self.ends().unwrap_or((0., 1.));

        let x = Scale {
            ends: (from, to),
            pixels: (plan.left, plan.right),
            bend: Bend::Straight,
        };
        let dates = dates(x, self.zone, measure);
        let points = match self.has_dots() {
            true => self
                .seen()
                .map(|(_, dot)| point(x.at(dot.x), plan.y.at(dot.y)))
                .collect(),
            false => moments
                .iter()
                .map(|moment| point(x.at(*moment), plan.top))
                .collect(),
        };

        Placed {
            plan,
            x,
            dates,
            stack,
            names,
            points,
        }
    }

    fn paint(&self, placed: &Placed, moments: &[f64], marked: Option<usize>, ink: &mut Ink) {
        let Placed { plan, x, .. } = placed;
        let roles = ink.roles;
        let inside = |at: f32| at.clamp(plan.left, plan.right);
        let at = |(moment, value): (f64, f64)| (inside(x.at(moment)), plan.y.at(value));
        let height = plan.bottom - plan.top;
        for (from, to) in &self.off {
            let (from, to) = (inside(x.at(*from)), inside(x.at(*to)));
            ink.rect((from, plan.top), (to - from, height), roles.day_off);
        }
        for (from, to, _) in &self.ranges {
            let (from, to) = (inside(x.at(*from)), inside(x.at(*to)));
            let colour = band_wash(roles.text_muted);
            ink.rect((from, plan.top), (to - from, height), colour);
        }
        plan.paint(&placed.dates, ink);
        // Below the lines, because the only line can be at the same moment.
        for (moment, _) in &self.marks {
            let at = x.at(*moment);
            if (plan.left..=plan.right).contains(&at) {
                let line = [(at, plan.top), (at, plan.bottom)];
                ink.line(&line, 1.5, true, roles.text_muted);
            }
        }

        for (area, edges) in self.areas.iter().zip(&placed.stack) {
            let colour = area.colour.of(roles);
            let upper = thin(edges.iter().map(|(x, _, high)| at((*x, *high))));
            let lower = thin(edges.iter().map(|(x, low, _)| at((*x, *low))));
            ink.between(&upper, &lower, chart_wash(colour));
            // Where there is nothing, its edge would lie over the one below it.
            if self.areas.len() == 1 || !self.is_stacked {
                ink.line(&upper, 2., false, colour);
                continue;
            }
            for part in edges.chunk_by(|one, other| one.2 > one.1 || other.2 > other.1) {
                if part.iter().any(|(_, low, high)| high > low) {
                    let part = thin(part.iter().map(|(x, _, high)| at((*x, *high))));
                    ink.line(&part, 2., false, colour);
                }
            }
        }
        if let (true, [one, other, ..]) = (self.is_compared, &self.lines[..]) {
            for (is_first, one_edge, other_edge) in
                between(&one.series.points, &other.series.points)
            {
                let line = if is_first { one } else { other };
                let edge = |points: Vec<_>| thin(points.into_iter().map(at));
                let wash = band_wash(line.series.colour.of(roles));
                ink.between(&edge(one_edge), &edge(other_edge), wash);
            }
        }
        for band in &self.bands {
            let edge = |high: bool| {
                let points = band.points.iter();
                let points = points.map(|point| (point.0, if high { point.2 } else { point.1 }));
                thin(
                    cut(&points.collect::<Vec<_>>(), x.ends, false)
                        .into_iter()
                        .map(at),
                )
            };
            ink.between(&edge(true), &edge(false), band_wash(band.colour.of(roles)));
        }
        for (value, _) in &self.across {
            ink.across(plan, *value);
        }
        for (_, dot) in self.seen() {
            ink.dot(at((dot.x, dot.y)), dot.radius(), roles.chart_1);
        }
        for Line { series, course } in &self.lines {
            let points = cut(&series.points, x.ends, *course == Course::Steps);
            let points = thin(points.into_iter().map(at));
            if *course == Course::Steps {
                ink.steps(&points, series.colour.of(roles));
                continue;
            }
            let is_guide = *course == Course::Guide;
            let width = if is_guide { 1.5 } else { 2. };
            ink.line(&points, width, is_guide, series.colour.of(roles));
        }

        // Names of moments that would lie over another one are only in the tooltip.
        let mut taken: Vec<(f32, f32)> = Vec::new();
        for (moment, name) in &self.marks {
            let at = x.at(*moment);
            if at < plan.left || at > plan.right {
                continue;
            }
            let width = ink.measure(name);
            let from = if at + 4. + width > ink.width {
                at - 4. - width
            } else {
                at + 4.
            };
            let until = from + width;
            if (taken.iter()).all(|(start, end)| from > end + 4. || until + 4. < *start) {
                ink.text(name, (from, plan.top + 6.), TextAlign::Left, roles.text);
                taken.push((from, until));
            }
        }
        if self.names_at_end {
            self.paint_names(placed, ink);
        }

        let Some(index) = marked else { return };
        if self.has_dots() {
            let Some((_, dot)) = self.seen().nth(index) else {
                return;
            };
            let place = at((dot.x, dot.y));
            ink.dot(place, dot.radius() + 4., roles.text);
            ink.dot(place, dot.radius() + 1., roles.chart_1);
            return;
        }
        let moment = moments[index];
        let here = inside(x.at(moment));
        ink.rect((here, plan.top), (1., height), roles.text_muted);
        for (area, edges) in self.areas.iter().zip(&placed.stack) {
            let found = edges.binary_search_by(|edge| edge.0.total_cmp(&moment));
            if let Ok(found) = found
                && (edges[found].2 > edges[found].1 || self.areas.len() == 1 || !self.is_stacked)
            {
                ink.dot((here, plan.y.at(edges[found].2)), 4., area.colour.of(roles));
            }
        }
        // Not on a guideline: its dot would hide the one of a line that it crosses.
        for Line { series, course } in &self.lines {
            if *course == Course::Guide {
                continue;
            }
            if let Some(value) = value_at(&series.points, moment, *course == Course::Steps) {
                ink.dot((here, plan.y.at(value)), 4., series.colour.of(roles));
            }
        }
    }

    /// The days that someone drags over, and what happens when they let go.
    fn drag_days(&self, placed: &Placed, on_days: OnDays, ink: &mut Ink) {
        let (state, x, plan) = (&self.frame.state, placed.x, &placed.plan);
        let Some(drag) = state.read(ink.cx).drag else {
            return;
        };
        let zone = self.zone;
        if drag.is_real {
            let days = days_between(x, (drag.from, drag.to), zone);
            let edge = |at: f64| x.at(at).clamp(plan.left, plan.right);
            let from = edge(day_start(days.0, zone));
            let to = edge(day_start(days.1 + Days::new(1), zone));
            let (roles, height) = (ink.roles, plan.bottom - plan.top);
            let colour = band_wash(roles.accent_text);
            ink.rect((from, plan.top), (to - from, height), colour);
            for edge in [from, to] {
                ink.rect((edge - 0.5, plan.top), (1., height), roles.text_muted);
            }
            let write = |day: NaiveDate| day.format("%-d %b %Y").to_string();
            let text = match days.0 == days.1 {
                true => write(days.0),
                false => format!("{} – {}", write(days.0), write(days.1)),
            };
            let half = ink.measure(&text) / 2. + 4.;
            let middle = ((from + to) / 2.).min(ink.width - half).max(half);
            // The dots go on behind it.
            ink.rect((middle - half, plan.top), (half * 2., 16.), roles.raised);
            let at = (middle, plan.top + 8.);
            ink.text(&text, at, TextAlign::Center, roles.text);
        }

        ink.window.set_window_cursor_style(CursorStyle::Crosshair);
        let (left, scale) = (ink.origin.x, ink.scale);
        let ends = (plan.left, plan.right);
        // Also outside the chart.
        let moving = state.downgrade();
        ink.window
            .on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let _ = moving.update(cx, |state, cx| {
                    let Some(drag) = &mut state.drag else { return };
                    // They let go outside the window.
                    if !event.dragging() {
                        state.drag = None;
                        return cx.notify();
                    }
                    let place = |it: f32| it.clamp(ends.0, ends.1);
                    // It can start on the numbers beside the chart.
                    drag.from = place(drag.from);
                    drag.to = place((event.position.x - left).as_f32() / scale);
                    drag.is_real |= (drag.to - drag.from).abs() >= LEAST_DRAG;
                    if drag.is_real {
                        state.marked = None;
                    }
                    cx.notify();
                });
            });
        let ended = state.downgrade();
        ink.window
            .on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                let drag = ended.update(cx, |state, cx| {
                    cx.notify();
                    let drag = state.drag.take().filter(|drag| drag.is_real);
                    state.was_drag |= drag.is_some();
                    drag
                });
                // Escape can have stopped it since this was drawn.
                if let Ok(Some(drag)) = drag {
                    on_days(days_between(x, (drag.from, drag.to), zone), window, cx);
                }
            });
    }

    /// The names of areas next to the middle of their right end.
    fn paint_names(&self, placed: &Placed, ink: &mut Ink) {
        let plan = &placed.plan;
        let middles = placed.stack.iter().map(|edges| {
            let (_, low, high) = edges.last().copied().unwrap_or_default();
            plan.y.at((low + high) / 2.)
        });
        let places = spread(&middles.collect::<Vec<_>>(), 16., plan.bottom);
        for (area, y) in self.areas.iter().zip(places) {
            let from = plan.right + EDGE;
            ink.rect((from, y - 4.), (3., 8.), area.colour.of(ink.roles));
            let room = placed.names - EDGE - SIGN + 1.;
            let name = ink.fit(&area.name, room);
            ink.text(&name, (from + SIGN, y), TextAlign::Left, ink.roles.text);
        }
    }
}

/// A chart in pixels.
pub(super) struct Placed {
    pub plan: Plan,
    pub x: Scale,
    dates: Vec<(f32, String)>,
    stack: Vec<Vec<(f64, f64, f64)>>,
    names: f32,
    points: Rc<[Point<f32>]>,
}

/// The first and the last day between two places, whichever comes first.
pub(super) fn days_between(x: Scale, (one, other): (f32, f32), zone: Tz) -> (NaiveDate, NaiveDate) {
    let (from, to) = (x.ends.0, x.ends.1);
    let width = f64::from((x.pixels.1 - x.pixels.0).max(1.));
    let at = |place: f32| from + (to - from) * f64::from(place - x.pixels.0) / width;
    let first = moment(at(one.min(other)), zone).date_naive();
    // The end is the first moment of the next day.
    let last = moment(at(one.max(other)).min(to - 1.), zone).date_naive();
    (first, last.max(first))
}

/// The value of a line at a moment, and nothing before its start or after its end.
pub(super) fn value_at(points: &[(f64, f64)], x: f64, in_steps: bool) -> Option<f64> {
    let after = points.partition_point(|point| point.0 <= x);
    // The last one at this moment, because several things can happen at once.
    let (from, value) = *points.get(after.checked_sub(1)?)?;
    if from == x {
        return Some(value);
    }
    let (to, next) = *points.get(after)?;
    match in_steps {
        true => Some(value),
        false => Some(value + (next - value) * (x - from) / (to - from)),
    }
}

/// A part where one line is above the other: whether that is the first, and both edges.
type Part = (bool, Vec<(f64, f64)>, Vec<(f64, f64)>);

/// Where two lines with the same moments differ. A part ends where they cross.
pub(super) fn between(one: &[(f64, f64)], other: &[(f64, f64)]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut now: Option<Part> = None;
    let mut last: Option<(f64, f64, f64)> = None;
    for (a, b) in one.iter().zip(other) {
        let (x, high) = (a.0, a.1 - b.1);
        let is_first = match high {
            0. => now.as_ref().is_some_and(|it| it.0),
            _ => high > 0.,
        };
        // It crossed, or the lines were the same until the last moment.
        let is_same = now.as_ref().is_some_and(|it| it.0 == is_first);
        if !is_same || last.is_some_and(|(_, _, before)| before == 0.) {
            let from = last.map(|(at, y, before)| {
                let share = if before == high {
                    0.
                } else {
                    before / (before - high)
                };
                (at + (x - at) * share, y + (a.1 - y) * share)
            });
            if let Some(mut part) = now.take() {
                part.1.extend(from);
                part.2.extend(from);
                parts.push(part);
            }
            now = Some((
                is_first,
                from.into_iter().collect(),
                from.into_iter().collect(),
            ));
        }
        if let Some(part) = &mut now {
            part.1.push(*a);
            part.2.push(*b);
        }
        last = Some((x, a.1, high));
    }
    parts.extend(now);
    // Without any difference there is nothing to colour.
    parts.retain(|(_, one, other)| one != other);
    parts
}

/// The part of a line between two moments. Where it goes on outside, it stops at the edge at the
/// height it has there.
pub(super) fn cut(
    points: &[(f64, f64)],
    (from, to): (f64, f64),
    in_steps: bool,
) -> Vec<(f64, f64)> {
    let inside = points.iter().filter(|point| (from..=to).contains(&point.0));
    let mut found: Vec<_> = inside.copied().collect();
    if found.first().is_none_or(|first| first.0 > from)
        && let Some(value) = value_at(points, from, in_steps)
    {
        found.insert(0, (from, value));
    }
    if found.last().is_none_or(|last| last.0 < to)
        && let Some(value) = value_at(points, to, in_steps)
    {
        found.push((to, value));
    }
    found
}

/// Moves texts apart that would overlap. The first is the lowest, and none goes below `bottom`.
pub(super) fn spread(middles: &[f32], height: f32, bottom: f32) -> Vec<f32> {
    let mut places: Vec<f32> = Vec::new();
    for middle in middles {
        let most = places.last().map_or(bottom, |below| below - height);
        places.push(middle.min(most));
    }
    // A pile that got too high goes back down as far as there is room.
    let mut least = 0f32;
    for place in places.iter_mut().rev() {
        least += height;
        *place = place.max(least - height / 2.);
    }
    places
}

impl RenderOnce for TimeChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let moments: Rc<[f64]> = self.moments().into();
        let axis = self.axis.clone();
        let keys = self.keys(cx.roles());
        let is_dots = self.has_dots();
        let mut height = self.frame.height;
        let is_tight = self.frame.fills && height < TIGHT;
        let legend = legend(keys, !self.names_at_end, cx);
        let legend = match moments.is_empty() {
            // As high as with numbers, so nothing below it moves when they come.
            true => {
                let lines = usize::from(legend.is_some()) + usize::from(axis.is_some());
                height += LINE * lines as f32;
                None
            }
            false => legend,
        };
        let axis = axis.filter(|_| !is_tight || legend.is_none());
        let frame = Frame {
            state: self.frame.state.clone(),
            label: self.frame.label.clone(),
            why_empty: self.frame.why_empty.clone(),
            height,
            fills: self.frame.fills,
            on_open: self.frame.on_open.clone(),
        };

        let (state, high, fills) = (frame.state.clone(), frame.high(), frame.fills);
        let chart = Rc::new(self);
        let read = {
            let (chart, moments) = (chart.clone(), moments.clone());
            Rc::new(move |index| chart.readout(&moments, index))
        };
        let points = Points {
            ids: match is_dots {
                true => chart.seen().map(|(id, _)| *id).collect(),
                false => (0..moments.len()).collect(),
            },
            xs: moments.clone(),
            nearest: match is_dots {
                true => Rc::new(dots::nearest),
                false => Rc::new(closest_point),
            },
            read,
            half: 0.,
            is_list: false,
        };
        let has_axis = axis.is_some() && !moments.is_empty();
        let can_drag = chart.on_days.is_some() && !moments.is_empty();
        let held = state.clone();
        let frame = frame.render(points, window, cx, |marked, _, _| {
            plot(state, high, move |size, ink| {
                let placed = chart.plan(size, &moments, &mut |text| ink.measure(text));
                chart.paint(&placed, &moments, marked, ink);
                if let Some(on_days) = chart.on_days.clone() {
                    chart.drag_days(&placed, on_days, ink);
                }
                placed.points
            })
        });
        let frame = match can_drag {
            false => frame,
            true => div()
                .w_full()
                .cursor_crosshair()
                .child(frame)
                .on_mouse_down(
                    MouseButton::Left,
                    move |event: &MouseDownEvent, window, cx| {
                        let scale = scale(window);
                        held.update(cx, |state, cx| {
                            let from = (event.position.x - state.bounds.left()).as_f32() / scale;
                            state.was_drag = false;
                            state.drag = Some(Drag {
                                from,
                                to: from,
                                is_real: false,
                            });
                            cx.notify();
                        });
                    },
                )
                .into_any_element(),
        };
        v_flex()
            .w_full()
            .when(fills, |it| it.h_full())
            .gap_2()
            .children(legend)
            .when(has_axis, |chart| {
                let line = h_flex().justify_between().gap_2().text_xs();
                let line = line.text_color(muted).child(div().children(axis));
                chart.child(line.when(can_drag, |line| line.child("Drag to zoom in")))
            })
            .child(frame)
    }
}
/// Points, the numbers next to the grid, and where a moment and a number are.
#[cfg(test)]
type Seen<F> = (Vec<(f32, f32)>, Vec<String>, F);

/// Where the points of a chart of this size are, what is next to the grid, and where a number is.
#[cfg(test)]
pub(super) fn placed(
    chart: &TimeChart,
    size: (f32, f32),
) -> Seen<impl Fn(f64, f64) -> (f32, f32) + use<>> {
    let measure = &mut |text: &str| text.chars().count() as f32 * 7.;
    let placed = chart.plan(size, &chart.moments(), measure);
    let points = placed.points.iter().map(|point| (point.x, point.y));
    let ticks = placed.plan.ticks.iter().map(|(_, text)| text.clone());
    let (points, ticks) = (points.collect(), ticks.collect());
    let at = move |x, y| (placed.x.at(x), placed.plan.y.at(y));
    (points, ticks, at)
}

/// The edges of the areas, in numbers.
#[cfg(test)]
pub(super) fn stacked(chart: &TimeChart) -> Vec<Vec<(f64, f64, f64)>> {
    chart.stack()
}
