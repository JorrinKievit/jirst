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
    /// How many it stands for. More gives a larger dot.
    pub count: usize,
}

impl Dot {
    pub(super) fn radius(&self) -> f32 {
        (3. + (self.count as f32).sqrt()).min(12.)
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
pub struct DotChart(TimeChart);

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
        let is_real = |dot: &Dot| dot.x.is_finite() && dot.y.is_finite();
        let dots = dots.into_iter().enumerate();
        chart.dots = dots.filter(|(_, dot)| is_real(dot)).collect();
        chart
            .dots
            .sort_by(|(_, one), (_, other)| one.x.total_cmp(&other.x));
        chart.dots_name = name.into();
        DotChart(chart)
    }

    pub fn line(self, series: Series) -> DotChart {
        DotChart(self.0.line(series))
    }

    pub fn band(self, band: Band) -> DotChart {
        DotChart(self.0.band(band))
    }

    pub fn across(self, value: f64, name: impl Into<SharedString>) -> DotChart {
        DotChart(self.0.across(value, name))
    }

    pub fn span(self, from: f64, to: f64) -> DotChart {
        DotChart(self.0.span(from, to))
    }

    pub fn axis(self, name: impl Into<SharedString>) -> DotChart {
        DotChart(self.0.axis(name))
    }

    pub fn height(self, height: impl Into<Pixels>) -> DotChart {
        DotChart(self.0.height(height))
    }

    /// Gives large numbers less room, so a few of them don't flatten the rest.
    pub fn cube_root(mut self) -> DotChart {
        self.0.cube_root = true;
        self
    }

    pub fn on_open(self, on_open: impl Fn(Marked, &mut Window, &mut App) + 'static) -> DotChart {
        DotChart(self.0.on_open(on_open))
    }

    #[cfg(test)]
    pub(super) fn inner(&self) -> &TimeChart {
        &self.0
    }
}

impl RenderOnce for DotChart {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.0
    }
}
