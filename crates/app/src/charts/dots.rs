//! A dot for each thing that happened, with a line and a band through them.

use gpui_kit::{IntoElement, RenderOnce};

use super::*;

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
        self.chart.cube_root = true;
        self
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
