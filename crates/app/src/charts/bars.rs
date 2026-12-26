//! Bars per sprint, week or anything else with a name.

use gpui_kit::{Corners, IntoElement, RenderOnce};

use super::*;
use crate::theme::band_wash;

/// One or several bars per place.
#[derive(IntoElement)]
pub struct BarChart {
    frame: Frame,
    unit: Unit,
    axis: Option<SharedString>,
    places: Rc<[SharedString]>,
    series: Vec<Series>,
    is_stacked: bool,
    across: Vec<(f64, SharedString)>,
    events: Vec<(usize, SharedString)>,
    chosen: Option<usize>,
    band: Option<(f64, f64, SharedString)>,
}
/// Between two bars that touch.
const GAP: f32 = 2.;
/// The widest a bar gets.
const WIDEST: f32 = 24.;
/// The same for a bar with a number above it that needs more room.
const WIDEST_NUMBER: f32 = 48.;

/// A bar in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Bar {
    pub place: usize,
    pub series: usize,
    pub value: f64,
    pub left: f32,
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
}

impl BarChart {
    /// The x of a point in a series is which of these `places` it belongs to.
    pub fn new(
        state: &Entity<ChartState>,
        label: impl Into<SharedString>,
        why_empty: impl Into<SharedString>,
        places: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> BarChart {
        BarChart {
            frame: Frame::new(state, label.into(), why_empty.into()),
            unit: Unit::Number,
            axis: None,
            places: places.into_iter().map(Into::into).collect(),
            series: Vec::new(),
            is_stacked: false,
            across: Vec::new(),
            events: Vec::new(),
            chosen: None,
            band: None,
        }
    }

    pub fn bars(mut self, series: Series) -> BarChart {
        self.series.push(series);
        self
    }

    /// Puts the bars of one place on top of each other. The first is at the bottom.
    pub fn stacked(mut self) -> BarChart {
        self.is_stacked = true;
        self
    }

    /// One number for the whole chart, such as an average.
    pub fn across(mut self, value: f64, name: impl Into<SharedString>) -> BarChart {
        self.across.push((value, name.into()));
        self
    }

    /// What happened at a place, for the tooltip.
    pub fn events(mut self, events: impl IntoIterator<Item = (usize, SharedString)>) -> BarChart {
        self.events.extend(events);
        self
    }

    /// The place that the rest of the screen is about. The bars of the others are grey.
    pub fn chosen(mut self, place: usize) -> BarChart {
        self.chosen = Some(place);
        self
    }

    /// Between two numbers for the whole chart, such as what is usual.
    pub fn band(mut self, low: f64, high: f64, name: impl Into<SharedString>) -> BarChart {
        self.band = Some((low, high, name.into()));
        self
    }

    pub fn unit(mut self, unit: Unit) -> BarChart {
        self.unit = unit;
        self
    }

    /// What the numbers at the left are, such as "Story points".
    pub fn axis(mut self, name: impl Into<SharedString>) -> BarChart {
        self.axis = Some(name.into());
        self
    }

    pub fn height(mut self, height: impl Into<Pixels>) -> BarChart {
        self.frame.height = height.into();
        self
    }

    /// As high as what it is in, which is this much. When that is little, the chart needs it more
    /// than the name of its axis does.
    pub fn fill(mut self, height: Pixels) -> BarChart {
        self.frame.fills = true;
        self.frame.height = height;
        self
    }

    /// A click on a place, or Enter.
    pub fn on_open(
        mut self,
        on_open: impl Fn(Marked, &mut Window, &mut App) + 'static,
    ) -> BarChart {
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
                let (plan, bars) = self.plan(size, &mut |text| ink.measure(text));
                self.paint(&plan, &bars, None, ink);
            },
        )
    }

    fn values(&self, place: usize) -> impl Iterator<Item = (usize, f64)> {
        let series = self.series.iter().enumerate();
        series.filter_map(move |(index, series)| {
            let mut points = series.points.iter();
            let point = points.find(|(x, _)| *x == place as f64)?;
            Some((index, point.1))
        })
    }

    fn plan(&self, size: (f32, f32), measure: &mut dyn FnMut(&str) -> f32) -> (Plan, Vec<Bar>) {
        // What is on top of each other, in numbers: place, series, value, low and high.
        let mut parts = Vec::new();
        for place in 0..self.places.len() {
            let (mut up, mut down) = (0., 0.);
            for (series, value) in self.values(place) {
                let from = match (self.is_stacked, value < 0.) {
                    (false, _) => 0.,
                    (true, false) => up,
                    (true, true) => down,
                };
                let to = from + value;
                if value < 0. {
                    down = to
                } else {
                    up = to
                }
                parts.push((place, series, value, from.min(to), from.max(to)));
            }
        }
        let ends = parts.iter().flat_map(|part| [part.3, part.4]);
        let across = self.across.iter().map(|(value, _)| *value);
        let band = self.band.iter().flat_map(|(low, high, _)| [*low, *high]);
        let range = Range::of(ends.chain(across).chain(band), self.unit);
        // Bars next to each other have their number at their end.
        let numbers = match self.is_stacked {
            true => (0., 0.),
            false => (NUMBER, if range.low < 0. { NUMBER } else { 0. }),
        };
        let plan = Plan::new(size, range, 0., numbers, measure);

        let room = (plan.right - plan.left) / self.places.len() as f32;
        let beside = if self.is_stacked {
            1
        } else {
            self.series.len()
        };
        let beside = beside.max(1) as f32;
        let width = ((room * 0.8 - GAP * (beside - 1.)) / beside).clamp(1., self.widest(measure));
        let group = width * beside + GAP * (beside - 1.);
        let bars = parts.into_iter().map(|(place, series, value, low, high)| {
            let index = if self.is_stacked { 0. } else { series as f32 };
            let middle = plan.left + room * (place as f32 + 0.5);
            let left = middle - group / 2. + index * (width + GAP);
            let (top, mut bottom) = (plan.y.at(high), plan.y.at(low));
            // Room between two parts of a stack, except when nothing would be left.
            if self.is_stacked && low > 0. && bottom - top > GAP + 1. {
                bottom -= GAP;
            }
            Bar {
                place,
                series,
                value,
                left,
                width,
                top,
                bottom,
            }
        });
        let bars = bars.collect();
        (plan, bars)
    }

    /// How wide a bar gets when there is room for it.
    fn widest(&self, measure: &mut dyn FnMut(&str) -> f32) -> f32 {
        // One bar has the whole place for its number, and a stack has no numbers.
        if self.is_stacked || self.series.len() < 2 {
            return WIDEST;
        }
        let values = self.series.iter().flat_map(|series| &series.points);
        let widths = values.map(|(_, value)| measure(&self.unit.write(*value)) + 2. - GAP);
        widths.fold(WIDEST, f32::max).min(WIDEST_NUMBER)
    }

    /// The names below the bars: cut off when they are a bit too long, and only some of them when
    /// there are many.
    fn names(&self, plan: &Plan, ink: &mut Ink) -> Vec<(f32, String)> {
        const SHORTEST: f32 = 48.;
        let room = (plan.right - plan.left) / self.places.len() as f32;
        let widest = self
            .places
            .iter()
            .map(|name| ink.measure(name))
            .fold(0., f32::max);
        let needed = widest.min(SHORTEST) + 8.;
        let every = (needed / room).ceil().max(1.) as usize;
        let width = room * every as f32 - 8.;
        // Cut off, "Alpha Sprint 11" and "Alpha Sprint 12" would be the same.
        let shared = match widest > width {
            true => shared_start(&self.places),
            false => 0,
        };
        let places = self.places.iter().enumerate().step_by(every);
        let names = places.map(|(index, name)| {
            let text = ink.fit(&name[shared..], width);
            (plan.left + room * (index as f32 + 0.5), text.to_string())
        });
        names.collect()
    }

    fn paint(&self, plan: &Plan, bars: &[Bar], marked: Option<usize>, ink: &mut Ink) {
        let roles = ink.roles;
        let room = (plan.right - plan.left) / self.places.len() as f32;
        // The chosen one can be without a bar.
        for (place, colour) in [(self.chosen, roles.selected), (marked, roles.hover)] {
            let Some(place) = place else { continue };
            let from = (plan.left + room * place as f32, plan.top);
            ink.rect(from, (room, plan.bottom - plan.top), colour);
        }
        let names = self.names(plan, ink);
        let band = self.band.as_ref().map(|(low, high, _)| {
            let (top, bottom) = (plan.y.at(*high), plan.y.at(*low));
            // A range of one number is still there.
            (top, (bottom - top).max(2.))
        });
        let width = plan.right - plan.left;
        if let Some((top, height)) = band {
            let colour = band_wash(roles.chart_1);
            ink.rect((plan.left, top), (width, height), colour);
        }
        plan.paint(&names, ink);
        // Not under a line of the grid.
        if let Some((top, height)) = band {
            for y in [top, top + height - 1.] {
                ink.rect((plan.left, y), (width, 1.), roles.chart_1);
            }
        }
        let round = ink.cx.theme().radius_tokens().sm * ink.scale;
        for bar in bars {
            let height = bar.bottom - bar.top;
            if bar.value == 0. {
                continue;
            }
            // Something small is still there. The end that says how much is round.
            let height = height.max(1.);
            let is_end = !self.is_stacked
                || !bars.iter().any(|other| {
                    other.place == bar.place && other.value > 0. && other.top < bar.top
                });
            let corners = match (is_end && height > 4., bar.value > 0.) {
                (false, _) => Corners::default(),
                (true, true) => Corners {
                    top_left: round,
                    top_right: round,
                    ..Corners::default()
                },
                (true, false) => Corners {
                    bottom_left: round,
                    bottom_right: round,
                    ..Corners::default()
                },
            };
            let colour = match self.chosen.is_some_and(|place| place != bar.place) {
                true => ChartColour::Quiet,
                false => self.series[bar.series].colour,
            };
            let colour = colour.of(roles);
            if let Some(svg) = &mut ink.svg {
                let from = (bar.left, bar.bottom - height);
                svg.rect(from, (bar.width, height), 0., colour);
                continue;
            }
            let bounds = Bounds::new(
                ink.at(bar.left, bar.bottom - height),
                size(ink.long(bar.width), ink.long(height)),
            );
            ink.window
                .paint_quad(fill(bounds, colour).corner_radii(corners));
        }
        for (value, _) in &self.across {
            ink.across(plan, *value);
        }
        if self.is_stacked {
            return;
        }
        // The numbers, if there is room for all of them. A row of zeros would only be noise.
        let is_alone = self.series.len() == 1;
        let texts = bars.iter().map(|bar| match is_alone && bar.value == 0. {
            true => String::new(),
            false => self.unit.write(bar.value),
        });
        let texts: Vec<_> = texts.collect();
        let slot = match (self.series.len(), bars.first()) {
            (2.., Some(bar)) => bar.width + GAP,
            _ => room,
        };
        if texts.iter().any(|text| ink.measure(text) + 2. > slot) {
            return;
        }
        let lines = self.across.iter().map(|(value, _)| plan.y.at(*value));
        let lines: Vec<f32> = lines.collect();
        for (bar, text) in bars.iter().zip(texts) {
            let y = match bar.value < 0. {
                true => bar.bottom + 8.,
                false => above(bar.top - 8., &lines),
            };
            let at = (bar.left + bar.width / 2., y);
            ink.text(&text, at, TextAlign::Center, roles.text);
        }
    }
    fn keys(&self, roles: &Roles) -> Vec<Key> {
        let series = self.series.iter();
        let bars =
            series.map(|series| Key::new(Shape::Bar, series.colour.of(roles), series.name.clone()));
        let across = self.across.iter().map(|(value, name)| {
            let name = format!("{name} {}", self.unit.write(*value));
            Key::new(Shape::Dashes, roles.text, name)
        });
        let band = self.band.iter().map(|(low, high, name)| {
            let (low, high) = (self.unit.write(*low), self.unit.write(*high));
            let name = format!("{name} {low} to {high}");
            Key::new(Shape::Band, roles.chart_1, name)
        });
        bars.chain(across).chain(band).collect()
    }

    fn readout(&self, place: usize) -> Readout {
        let rows = self.values(place).map(|(series, value)| Row {
            colour: Some(self.series[series].colour),
            name: self.series[series].name.clone(),
            value: self.unit.write(value).into(),
        });
        let chosen = (self.chosen == Some(place)).then(|| Row {
            colour: None,
            name: "Chosen".into(),
            value: SharedString::default(),
        });
        let rows = rows.chain(chosen);
        let events = self.events.iter().filter(|(at, _)| *at == place);
        let events = events.map(|(_, name)| Row {
            colour: None,
            name: name.clone(),
            value: SharedString::default(),
        });
        Readout {
            title: self.places[place].clone(),
            rows: rows.chain(events).collect(),
        }
    }
}

/// The middle of a number at `y`, or above a line across the chart that would go through it.
pub(super) fn above(y: f32, lines: &[f32]) -> f32 {
    let through = lines.iter().filter(|line| (y - **line).abs() < 8.);
    through.fold(y, |y, line| y.min(line - 8.))
}

/// How long the words are that all these names start with. Every name keeps its last word.
pub(super) fn shared_start(names: &[SharedString]) -> usize {
    let Some((first, others)) = names.split_first().filter(|(_, it)| !it.is_empty()) else {
        return 0;
    };
    let ends = first.match_indices(' ').map(|(at, _)| at + 1);
    let is_shared = |end: &usize| {
        let start = &first[..*end];
        names.iter().all(|it| it.len() > *end) && others.iter().all(|it| it.starts_with(start))
    };
    ends.take_while(is_shared).last().unwrap_or(0)
}

impl RenderOnce for BarChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let is_empty = self.series.iter().all(|series| series.points.is_empty());
        let count = if is_empty { 0 } else { self.places.len() };
        let mut height = self.frame.height;
        let mut legend = legend(self.keys(cx.roles()), true, cx);
        let is_tight = self.frame.fills && height < TIGHT;
        let mut axis = self.axis.clone();
        axis.take_if(|_| is_tight && legend.is_some());
        if count == 0 {
            // As high as with numbers, so nothing below it moves when they come.
            let lines = [legend.take().is_some(), axis.take().is_some()];
            height += LINE * lines.iter().filter(|it| **it).count() as f32;
        }

        let frame = Frame {
            state: self.frame.state.clone(),
            label: self.frame.label.clone(),
            why_empty: self.frame.why_empty.clone(),
            height,
            fills: self.frame.fills,
            on_open: self.frame.on_open.clone(),
        };
        let (state, high, fills) = (frame.state.clone(), frame.high(), frame.fills);
        let beside = if self.is_stacked {
            1
        } else {
            self.series.len()
        };
        let half =
            (beside as f32 * (self.widest(&mut |text| text.len() as f32 * 7.) + GAP) - GAP) / 2.;

        let chart = Rc::new(self);
        let reader = chart.clone();
        let points = Points {
            xs: (0..count).map(|place| place as f64).collect(),
            nearest: Rc::new(closest_point),
            read: Rc::new(move |place| reader.readout(place)),
            half,
            is_list: false,
            ids: (0..count).collect(),
        };
        let frame = frame.render(points, window, cx, |marked, _, _| {
            plot(state, high, move |size, ink| {
                let (plan, bars) = chart.plan(size, &mut |text| ink.measure(text));
                chart.paint(&plan, &bars, marked, ink);
                let room = (plan.right - plan.left) / count as f32;
                let middle = |place| plan.left + room * (place as f32 + 0.5);
                (0..count)
                    .map(|place| point(middle(place), plan.top))
                    .collect()
            })
        });
        v_flex()
            .w_full()
            .when(fills, |it| it.h_full())
            .gap_2()
            .children(legend)
            .children(axis.map(|axis| div().text_xs().text_color(muted).child(axis)))
            .child(frame)
    }
}

#[cfg(test)]
pub(super) fn placed(chart: &BarChart, size: (f32, f32)) -> Vec<Bar> {
    chart
        .plan(size, &mut |text| text.chars().count() as f32 * 7.)
        .1
}
