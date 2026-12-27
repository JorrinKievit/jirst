//! A dot for each thing that happened, with a line and a band through them.

use gpui_kit::{IntoElement, RenderOnce};

use super::{bars::signed, *};
use crate::theme::chart_wash;

/// One thing, or several that lie so close that they are one dot.
#[derive(Clone, Debug)]
pub struct Dot {
    pub x: f64,
    pub y: f64,
    /// What it is, such as the key of a work item or "4 work items".
    pub name: SharedString,
    /// What it stands for, as the caller knows it. More gives a larger dot.
    pub items: Vec<u64>,
}

/// Where a number is in the chart, in pixels.
pub type Place<'a> = &'a dyn Fn(f64, f64) -> (f32, f32);
/// Which dots are one when they are drawn like this.
type Group = Rc<dyn Fn(Place) -> Vec<Dot>>;
type OnDot = Rc<dyn Fn(&Dot, &mut Window, &mut App)>;

impl Dot {
    pub(super) fn radius(&self) -> f32 {
        (3. + (self.items.len().max(1) as f32).sqrt()).min(12.)
    }
}

/// Which dot this place is on, or close to.
pub(super) fn nearest(at: Point<f32>, state: &ChartState) -> Option<usize> {
    const REACH: f32 = 16.;
    let first = state.points.partition_point(|dot| dot.x < at.x - REACH);
    let near = state.points[first..].iter().enumerate();
    near.take_while(|(_, dot)| dot.x <= at.x + REACH)
        .map(|(index, dot)| (first + index, (dot.x - at.x).hypot(dot.y - at.y)))
        .filter(|(_, away)| *away <= REACH)
        .min_by(|one, other| one.1.total_cmp(&other.1))
        .map(|(index, _)| index)
}

/// Dots over time. The numbers can have a cube root axis.
#[derive(IntoElement)]
pub struct DotChart {
    chart: TimeChart,
    group: Option<Group>,
    on_open: Option<OnDot>,
}

impl DotChart {
    /// `name` is what the dots are, for the legend. The rest is as in [`TimeChart::new`].
    pub fn new(
        state: &Entity<ChartState>,
        label: impl Into<SharedString>,
        why_empty: impl Into<SharedString>,
        zone: Tz,
        name: impl Into<SharedString>,
        dots: impl IntoIterator<Item = Dot>,
    ) -> DotChart {
        let mut chart = TimeChart::new(state, label, why_empty, zone);
        chart.dots = real(dots);
        chart.dots_name = name.into();
        DotChart {
            chart,
            group: None,
            on_open: None,
        }
    }

    fn with(self, change: impl FnOnce(TimeChart) -> TimeChart) -> DotChart {
        DotChart {
            chart: change(self.chart),
            ..self
        }
    }

    /// Dots that lie close together become one, again for each size of the chart. The numbers on
    /// the axis stay those of all dots.
    pub fn group(mut self, group: impl Fn(Place) -> Vec<Dot> + 'static) -> DotChart {
        self.group = Some(Rc::new(group));
        self
    }

    /// As it is drawn in this size.
    fn grouped(mut self, size: (f32, f32), measure: &mut dyn FnMut(&str) -> f32) -> TimeChart {
        let Some(group) = self.group else {
            return self.chart;
        };
        let chart = &mut self.chart;
        let placed = chart.plan(size, &chart.moments(), measure);
        let dots = group(&|x, y| (placed.x.at(x), placed.plan.y.at(y)));
        chart.highest = chart.dots.iter().map(|(_, dot)| dot.y).fold(0., f64::max);
        chart.dots = real(dots);
        self.chart
    }

    /// The chart with this title, as an SVG.
    pub fn picture(
        self,
        title: &str,
        notes: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> String {
        let size = (picture::ROOM, self.chart.frame.height.as_f32());
        let mut measure = |text: &str| measure_text_width(&one_line(text), SMALL, window);
        let chart = self.grouped(size, &mut measure);
        chart.picture(title, notes, window, cx)
    }

    pub fn line(self, series: Series) -> DotChart {
        self.with(|it| it.line(series))
    }

    pub fn band(self, band: Band) -> DotChart {
        self.with(|it| it.band(band))
    }

    pub fn across(self, value: f64, name: impl Into<SharedString>) -> DotChart {
        self.with(|it| it.across(value, name))
    }

    pub fn span(self, from: f64, to: f64) -> DotChart {
        self.with(|it| it.span(from, to))
    }

    pub fn axis(self, name: impl Into<SharedString>) -> DotChart {
        self.with(|it| it.axis(name))
    }

    pub fn unit(self, unit: Unit) -> DotChart {
        self.with(|it| it.unit(unit))
    }

    pub fn height(self, height: impl Into<Pixels>) -> DotChart {
        self.with(|it| it.height(height))
    }

    /// Gives large numbers less room, so a few of them don't flatten the rest.
    pub fn cube_root(mut self) -> DotChart {
        self.chart.bend = Bend::CubeRoot;
        self
    }

    /// Someone drags over the chart, from the first of these days to the last.
    pub fn on_days(
        self,
        on_days: impl Fn((NaiveDate, NaiveDate), &mut Window, &mut App) + 'static,
    ) -> DotChart {
        let on_days: time::OnDays = Rc::new(on_days);
        self.with(|mut it| {
            it.on_days = Some(on_days);
            it
        })
    }

    /// A click on a dot, or Enter.
    pub fn on_open(mut self, on_open: impl Fn(&Dot, &mut Window, &mut App) + 'static) -> DotChart {
        self.on_open = Some(Rc::new(on_open));
        self
    }

    #[cfg(test)]
    pub(super) fn inner(&self) -> &TimeChart {
        &self.chart
    }
}

/// From left to right, with their place in what the caller gave.
fn real(dots: impl IntoIterator<Item = Dot>) -> Vec<(usize, Dot)> {
    let is_real = |dot: &Dot| dot.x.is_finite() && dot.y.is_finite();
    let dots = dots.into_iter().enumerate();
    let mut dots: Vec<_> = dots.filter(|(_, dot)| is_real(dot)).collect();
    dots.sort_by(|(_, one), (_, other)| one.x.total_cmp(&other.x));
    dots
}

impl RenderOnce for DotChart {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.chart.frame.state.clone();
        let width = state.read(cx).bounds.size.width.as_f32();
        let groups = self.group.is_some();
        state.update(cx, |state, _| state.groups = groups);
        let on_open = self.on_open.take();
        // The first time it isn't known how wide it gets. It is drawn again when it is.
        let size = (
            if width > 0. { width } else { picture::ROOM },
            self.chart.frame.height.as_f32(),
        );
        let mut measure = |text: &str| measure_text_width(&one_line(text), SMALL, window);
        let chart = self.grouped(size, &mut measure);
        let Some(on_open) = on_open else { return chart };
        let dots: Vec<_> = chart.dots.clone();
        chart.on_open(move |marked, window, cx| {
            if let Some((_, dot)) = dots.iter().find(|(id, _)| *id == marked.index) {
                on_open(dot, window, cx);
            }
        })
    }
}

/// One thing with three numbers.
#[derive(Clone, Debug)]
pub struct Bubble {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub name: SharedString,
}

/// Bubbles by two numbers, and a third one that says how large they are.
#[derive(IntoElement)]
pub struct BubbleChart {
    frame: Frame,
    /// What x, y and the size are.
    names: [SharedString; 3],
    bend: Bend,
    /// What the size of a bubble stands for when that isn't how large it is.
    groups: Rc<[(SharedString, ChartColour)]>,
    /// What the numbers up are of, such as euros.
    sign: Option<SharedString>,
    /// From left to right, with their place in what the caller gave.
    bubbles: Rc<[(usize, Bubble)]>,
}

/// The axis up, the numbers below, and the middle of each bubble.
type Placed = (Plan, Vec<(f32, String)>, Rc<[Point<f32>]>);

/// Room around the outermost bubbles.
const ROOM: f32 = 12.;
const SMALLEST: f32 = 5.;
const LARGEST: f32 = 20.;

impl BubbleChart {
    pub fn new(
        state: &Entity<ChartState>,
        label: impl Into<SharedString>,
        why_empty: impl Into<SharedString>,
        names: [SharedString; 3],
        bubbles: impl IntoIterator<Item = Bubble>,
    ) -> BubbleChart {
        let is_real = |it: &Bubble| it.x.is_finite() && it.y.is_finite() && it.size.is_finite();
        let bubbles = bubbles.into_iter().enumerate();
        let mut bubbles: Vec<_> = bubbles.filter(|(_, it)| is_real(it)).collect();
        bubbles.sort_by(|(_, one), (_, other)| {
            let up = one.y.total_cmp(&other.y);
            one.x.total_cmp(&other.x).then(up)
        });
        BubbleChart {
            frame: Frame::new(state, label.into(), why_empty.into()),
            names,
            bend: Bend::Straight,
            groups: Rc::new([]),
            sign: None,
            bubbles: bubbles.into(),
        }
    }

    /// Dots of the same size, where the size of each says which of these it belongs to. The numbers
    /// across start close to the lowest. Whoever draws it adds the legend.
    pub fn groups(mut self, groups: Vec<(SharedString, ChartColour)>) -> BubbleChart {
        self.groups = groups.into();
        self
    }

    pub fn sign(mut self, sign: Option<SharedString>) -> BubbleChart {
        self.sign = sign;
        self
    }

    /// A number of the axis below. Years have no thousands.
    fn across(&self, value: f64) -> String {
        let mut xs = self.bubbles.iter().map(|(_, it)| it.x);
        let are_years = xs.all(|x| x.fract() == 0. && (1900. ..2200.).contains(&x));
        match are_years && !self.groups.is_empty() {
            true => format!("{value:.0}"),
            false => Unit::Number.write(value),
        }
    }

    fn group(&self, bubble: &Bubble) -> Option<&(SharedString, ChartColour)> {
        self.groups.get(bubble.size as usize)
    }

    /// Of both axes.
    pub fn bend(mut self, bend: Bend) -> BubbleChart {
        self.bend = bend;
        self
    }

    pub fn height(mut self, height: impl Into<Pixels>) -> BubbleChart {
        self.frame.height = height.into();
        self
    }

    /// As high as what it is in, with its names.
    pub fn fill(mut self) -> BubbleChart {
        self.frame.fills = true;
        self
    }

    pub fn on_open(
        mut self,
        on_open: impl Fn(Marked, &mut Window, &mut App) + 'static,
    ) -> BubbleChart {
        self.frame.on_open = Some(Rc::new(on_open));
        self
    }

    /// Twice as much is twice the surface.
    fn radii(&self) -> Rc<[f32]> {
        if !self.groups.is_empty() {
            return self.bubbles.iter().map(|_| SMALLEST).collect();
        }
        let sizes = self.bubbles.iter().map(|(_, it)| it.size.max(0.));
        let most = sizes.clone().fold(0., f64::max).max(1.);
        let radius = |size: f64| SMALLEST + (LARGEST - SMALLEST) * (size / most).sqrt() as f32;
        sizes.map(radius).collect()
    }

    fn plan(&self, size: (f32, f32), measure: &mut dyn FnMut(&str) -> f32) -> Placed {
        let range = |value: fn(&Bubble) -> f64| Range {
            bend: self.bend,
            ..Range::of(self.bubbles.iter().map(|(_, it)| value(it)), Unit::Number)
        };
        let plan = Plan::new(size, range(|it| it.y), 0., (ROOM, 0.), measure);
        let (left, right) = (
            plan.left + ROOM,
            (plan.right - ROOM).max(plan.left + ROOM + 1.),
        );
        let high = range(|it| it.x).high;
        // Numbers next to each other need more room than below each other.
        const WIDE: f32 = 56.;
        let ticks = match self.bend {
            Bend::Straight if !self.groups.is_empty() => {
                let xs = self.bubbles.iter().map(|(_, it)| it.x);
                let ends = xs.fold((f64::MAX, f64::MIN), |ends, x| {
                    (ends.0.min(x), ends.1.max(x))
                });
                let is_whole = self.bubbles.iter().all(|(_, it)| it.x.fract() == 0.);
                steps_between(
                    ends,
                    ((right - left) / WIDE).floor().max(2.).into(),
                    is_whole,
                )
            }
            Bend::Straight => ticks(0., high, Unit::Number, true, (right - left) * GRID / WIDE),
            bend => bent_ticks(high, Unit::Number, bend, right - left, WIDE),
        };
        let x = Scale {
            ends: (ticks[0], ticks[ticks.len() - 1]),
            pixels: (left, right),
            bend: self.bend,
        };
        let below = ticks.iter().map(|it| (x.at(*it), self.across(*it)));
        let points = self.bubbles.iter();
        let points = points.map(|(_, it)| point(x.at(it.x), plan.y.at(it.y)));
        let (below, points) = (below.collect(), points.collect());
        (plan, below, points)
    }

    fn readout(&self, at: usize) -> Readout {
        let (_, bubble) = &self.bubbles[at];
        if let Some((_, colour)) = self.group(bubble) {
            let values = [
                self.across(bubble.x),
                signed(Unit::Number, self.sign.as_ref(), bubble.y),
            ];
            let rows = self.names.iter().zip(values).map(|(name, value)| Row {
                colour: None,
                name: name.clone(),
                value: value.into(),
            });
            let mut rows: Vec<_> = rows.collect();
            rows[1].colour = Some(*colour);
            return Readout {
                title: bubble.name.clone(),
                rows,
            };
        }
        let values = [(bubble.x * 10.).round() / 10., bubble.y, bubble.size];
        let rows = self.names.iter().zip(values).map(|(name, value)| Row {
            colour: None,
            name: name.clone(),
            value: Unit::Number.write(value).into(),
        });
        Readout {
            title: bubble.name.clone(),
            rows: rows.collect(),
        }
    }

    #[cfg(test)]
    pub(super) fn placed(&self, size: (f32, f32)) -> (Vec<(f32, f32)>, Vec<f32>, Vec<String>) {
        let (_, below, points) = self.plan(size, &mut |text| text.len() as f32 * 7.);
        let points = points.iter().map(|it| (it.x, it.y)).collect();
        let below = below.into_iter().map(|(_, text)| text).collect();
        (points, self.radii().to_vec(), below)
    }
}

/// The bubble under this place whose middle is closest, or else the nearest one.
fn nearest_bubble(at: Point<f32>, points: &[Point<f32>], radii: &[f32]) -> Option<usize> {
    let away = |point: &Point<f32>| (point.x - at.x).hypot(point.y - at.y);
    let near = points.iter().zip(radii).enumerate();
    near.map(|(index, (point, radius))| (index, away(point), *radius))
        .filter(|(_, away, radius)| *away <= radius.max(16.))
        .min_by(|one, other| one.1.total_cmp(&other.1))
        .map(|(index, ..)| index)
}

impl RenderOnce for BubbleChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let [across, up, size] = self.names.clone();
        let is_empty = self.bubbles.is_empty();
        let mut frame = self.frame;
        let (high, fills) = (frame.high(), frame.fills);
        if is_empty {
            // As high as with numbers, so nothing below it moves when they come.
            frame.height += LINE * 2.;
        }
        let chart = Rc::new(BubbleChart {
            frame: Frame::new(
                &frame.state,
                SharedString::default(),
                SharedString::default(),
            ),
            names: self.names,
            bend: self.bend,
            groups: self.groups,
            sign: self.sign,
            bubbles: self.bubbles,
        });
        let is_grouped = !chart.groups.is_empty();
        let state = frame.state.clone();
        let radii = chart.radii();
        let (reader, reach) = (chart.clone(), radii.clone());
        let points = Points {
            ids: chart.bubbles.iter().map(|(id, _)| *id).collect(),
            xs: chart.bubbles.iter().map(|(_, it)| it.x).collect(),
            nearest: Rc::new(move |at, state| nearest_bubble(at, &state.points, &reach)),
            read: Rc::new(move |at| reader.readout(at)),
            half: 0.,
            is_list: false,
        };
        let frame = frame.render(points, window, cx, |marked, _, _| {
            plot(state, high, move |size, ink| {
                let (plan, below, points) = chart.plan(size, &mut |text| ink.measure(text));
                plan.paint(&below, ink);
                // The small ones on top, or a large one would hide them.
                let mut order: Vec<_> = (0..points.len()).collect();
                order.sort_by(|one, other| radii[*other].total_cmp(&radii[*one]));
                let (colour, text) = (ink.roles.chart_1, ink.roles.text);
                for at in order {
                    let place = (points[at].x, points[at].y);
                    let group = chart.group(&chart.bubbles[at].1);
                    let colour = group.map_or(colour, |it| it.1.of(ink.roles));
                    ink.bubble(place, radii[at], chart_wash(colour), colour, 1.5);
                }
                if let Some(at) = marked {
                    let place = (points[at].x, points[at].y);
                    ink.bubble(place, radii[at] + 1., colour, text, 2.);
                }
                points
            })
        });
        let name = |text: SharedString| div().text_xs().text_color(muted).child(text);
        v_flex()
            .w_full()
            .when(fills, |it| it.h_full())
            .gap_2()
            .when(!is_empty && !(is_grouped && up.is_empty()), |it| {
                let size = (!is_grouped).then_some(size);
                let size = size.map(|size| name(format!("Size: {size}").into()));
                it.child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(name(up))
                        .children(size),
                )
            })
            .child(frame)
            .when(!is_empty, |it| it.child(name(across).w_full().text_right()))
    }
}
