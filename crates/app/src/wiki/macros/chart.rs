//! Charts of a table in the page, drawn with the charts of the rest of Jirst.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Role, SharedString,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px, relative, rems,
};
use jirst_core::{
    adf::Block,
    wiki::macros::{Chart, LegendAt, Shape, Side, Table, written},
};

use super::{MacroView, Ready};
use crate::{
    charts::{
        BarChart, Bubble, BubbleChart, ChartColour, ChartState, LegendSide, Look, PieChart, Series,
        Slice, legend_of, series_colours, with_legend,
    },
    theme::{ActiveRoles, raised_shadow},
    ui::name,
};

/// More bars than this below each other push the rest of the page away, so then they stand.
const MOST_SIDEWAYS: usize = 30;
/// A pie has no more parts than this. The smallest go together.
const MOST_SLICES: usize = 8;
const EMPTY: &str = "This chart has no numbers.";

/// What came out of the macro, with everything that is only worked out once.
pub struct Drawn {
    chart: Chart,
    table: Table,
    own: Option<(Side, Rc<[Block]>)>,
}

impl Drawn {
    pub fn new(mut chart: Chart) -> Drawn {
        let own = chart.shown.take();
        Drawn {
            table: chart.table(),
            own: own.map(|(side, blocks)| (side, blocks.into())),
            chart,
        }
    }
}

/// What someone did with a chart.
pub struct ChartPart {
    state: Entity<ChartState>,
    pub as_table: bool,
    pub seen: Seen,
}

/// The keyboard gets in a tile, which then comes into view.
#[derive(Clone)]
pub struct Seen {
    focus: FocusHandle,
    /// The row with the title and the button.
    head: FocusHandle,
    was_in: Rc<Cell<bool>>,
}

impl ChartPart {
    pub fn new(cx: &mut App) -> ChartPart {
        ChartPart {
            state: cx.new(|cx| ChartState::new(cx)),
            as_table: false,
            seen: Seen {
                focus: cx.focus_handle(),
                head: cx.focus_handle(),
                was_in: Rc::default(),
            },
        }
    }
}

/// The box of a chart, with its title and a button for the same as a table.
pub(super) fn tile(
    label: SharedString,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    flip: Option<Button>,
    body: AnyElement,
    seen: Seen,
    cx: &App,
) -> AnyElement {
    let muted = cx.roles().text_muted;
    let words = v_flex()
        .flex_1()
        .min_w_0()
        .children(title.map(|title| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name("chart-title", title))
        }))
        .children(subtitle.map(|it| div().text_xs().text_color(muted).child(it)));
    v_flex()
        .id("chart-tile")
        .track_focus(&seen.focus)
        .role(Role::Group)
        .aria_label(label)
        .test_support()
        .w_full()
        .min_w_0()
        .p_3()
        .gap_2()
        .rounded(cx.theme().radius_lg)
        .bg(cx.roles().raised)
        .shadow(raised_shadow(cx))
        .child(
            h_flex()
                .track_focus(&seen.head)
                .min_h_6()
                .gap_2()
                .items_start()
                .child(words)
                .children(flip),
        )
        .child(body)
        .on_prepaint(move |bounds, window, cx| {
            let is_in = seen.focus.contains_focused(window, cx);
            // Only once, so someone can still scroll away.
            if !seen.was_in.replace(is_in) && is_in && window.last_input_was_keyboard() {
                let mut part = bounds;
                // Of one that is higher than the view, the button that has the focus.
                if seen.head.contains_focused(window, cx) {
                    let room = window.content_mask().bounds.size.height;
                    part.size.height = part.size.height.min(room);
                }
                window.request_autoscroll(part);
            }
        })
        .into_any_element()
}

pub(super) fn flip_button(as_table: bool, of: &str) -> Button {
    let label = match as_table {
        true => "Show as chart",
        false => "Show as table",
    };
    Button::new("flip-chart")
        .ghost()
        .xsmall()
        .label(label)
        .accessibility_label(format!("{label}: {of}"))
}

impl MacroView {
    pub(super) fn draw_chart(
        &mut self,
        ready: &Rc<Ready>,
        drawn: &Drawn,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chart = &drawn.chart;
        let as_table = self.chart.as_table;
        let body = match as_table {
            true => self.draw_table(ready, &drawn.table, cx),
            false => draw(chart, &self.chart.state, cx),
        };
        let notes = notes(chart, as_table);
        let label = SharedString::from(chart.name());
        let flip = flip_button(as_table, &label).on_click(cx.listener(|this, _, _, cx| {
            this.chart.as_table = !this.chart.as_table;
            cx.notify();
        }));
        let notes = notes.into_iter().enumerate().map(|(at, it)| {
            let id = ["chart-note", "chart-note-more", "chart-note-below"][at];
            self.note(id, it, cx)
        });
        let body = v_flex().gap_2().child(body).children(notes);
        let whole = tile(
            label,
            chart.title.clone().map(Into::into),
            chart.subtitle.clone().map(Into::into),
            Some(flip),
            body.into_any_element(),
            self.chart.seen.clone(),
            cx,
        );
        let Some((side, blocks)) = &drawn.own else {
            return whole;
        };
        let own = self.text("chart-data", blocks.clone()).into_any_element();
        let (first, second) = match side {
            Side::Above => (own, whole),
            Side::Below => (whole, own),
        };
        v_flex()
            .gap_3()
            .child(first)
            .child(second)
            .into_any_element()
    }
}

/// What a chart can't show, in words.
fn notes(chart: &Chart, as_table: bool) -> Vec<String> {
    let mut notes = Vec::new();
    match chart.unread {
        0 => {}
        1 => notes.push("1 cell isn't a number, so it isn't in the chart.".to_string()),
        count => notes.push(format!(
            "{count} cells aren't numbers, so they aren't in the chart."
        )),
    }
    // The table says it by itself.
    if chart.more && !as_table {
        notes.push(format!(
            "Only the first {} rows are here.",
            chart.places.len()
        ));
    }
    let is_below = |value: &Option<f64>| value.is_some_and(|it| it < 0.);
    if chart.shape == Shape::Pie && chart.series.iter().any(|it| it.values.iter().any(is_below)) {
        notes.push("What is below zero has no part in a pie.".into());
    }
    notes
}

/// The same box while someone writes the page. Its table is there too, so it can't be one.
pub(crate) fn chart_in_editor(chart: &Chart, part: &ChartPart, cx: &App) -> AnyElement {
    let muted = cx.roles().text_muted;
    let notes = notes(chart, false).into_iter().map(|it| {
        div()
            .id("chart-note")
            .role(Role::Note)
            .aria_label(it.clone())
            .test_support()
            .text_xs()
            .text_color(muted)
            .child(it)
    });
    let body = v_flex()
        .gap_2()
        .child(draw(chart, &part.state, cx))
        .children(notes);
    tile(
        chart.name().into(),
        chart.title.clone().map(Into::into),
        chart.subtitle.clone().map(Into::into),
        None,
        body.into_any_element(),
        part.seen.clone(),
        cx,
    )
}

fn side_of(chart: &Chart) -> LegendSide {
    match chart.legend {
        None => LegendSide::Nowhere,
        Some(LegendAt::Top) => LegendSide::Top,
        Some(LegendAt::Left) => LegendSide::Left,
        Some(LegendAt::Right) => LegendSide::Right,
        Some(LegendAt::Bottom) => LegendSide::Bottom,
    }
}

/// For a chart that doesn't draw its own legend.
fn beside_legend(chart: &Chart, colours: &[ChartColour], drawn: Div, cx: &App) -> AnyElement {
    let keys = chart.series.iter().zip(colours);
    let keys = keys.map(|(it, colour)| (it.name.clone().into(), *colour));
    let legend = legend_of(keys, chart.shape == Shape::Scatter, cx);
    with_legend(side_of(chart), legend, drawn).into_any_element()
}

fn draw(chart: &Chart, state: &Entity<ChartState>, cx: &App) -> AnyElement {
    let sign = chart.unit.clone().map(SharedString::from);
    let muted = cx.roles().text_muted;
    let label = chart.name();
    if chart.shape == Shape::Pie {
        let pie = PieChart::new(state, label, EMPTY, slices(chart));
        return pie.sign(sign).into_any_element();
    }
    let chosen: Vec<_> = chart.series.iter().map(|it| it.colour).collect();
    let colours = series_colours(&chosen);
    if chart.shape == Shape::Scatter {
        return scatter(chart, &colours, state, cx);
    }
    if can_lie(chart) {
        return sideways(chart, &colours, cx);
    }
    let look = match chart.shape {
        Shape::Line => Look::Lines {
            points: chart.has_points,
            smooth: chart.is_smooth,
        },
        Shape::Area => Look::Areas,
        _ => Look::Bars,
    };
    let mut drawn = BarChart::new(state, label, EMPTY, chart.places.clone())
        .look(look)
        .legend(side_of(chart))
        .sign(sign.clone())
        .height(px(chart.height));
    if chart.is_stacked {
        drawn = drawn.stacked();
    }
    // The numbers next to the axis have no sign of their own.
    if let Some(axis) = chart.y_label.clone().map(Into::into).or(sign) {
        drawn = drawn.axis(axis);
    }
    let is_whole = chart.is_stacked && chart.shape == Shape::Area;
    for (series, colour) in chart.series.iter().zip(colours) {
        let points = series.values.iter().enumerate().filter_map(|(at, value)| {
            // Without a number, what is on top of it would fall down.
            Some((at as f64, value.or(is_whole.then_some(0.))?))
        });
        drawn = drawn.bars(Series::new(series.name.clone(), colour, points));
    }
    v_flex()
        .gap_1()
        .child(drawn)
        .children(
            chart
                .x_label
                .clone()
                .map(|it| div().text_xs().text_center().text_color(muted).child(it)),
        )
        .into_any_element()
}

/// The parts, with the smallest together when there are too many to tell apart.
fn slices(chart: &Chart) -> Vec<Slice> {
    let values = chart.series.first().map_or(&[][..], |it| &it.values);
    let all = chart.places.iter().zip(values);
    let all = all.filter_map(|(name, value)| Some((name, value.filter(|it| *it > 0.)?)));
    let all: Vec<_> = all.collect();
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|one, other| all[*other].1.total_cmp(&all[*one].1));
    // A single one that is left over has its own name.
    let room = match all.len() > MOST_SLICES {
        true => MOST_SLICES - 1,
        false => MOST_SLICES,
    };
    let own: Vec<usize> = order.iter().take(room).copied().collect();
    let shown = all.iter().enumerate().filter(|(at, _)| own.contains(at));
    let colours = [
        ChartColour::One,
        ChartColour::Two,
        ChartColour::Three,
        ChartColour::Four,
        ChartColour::Five,
        ChartColour::Six,
        ChartColour::Seven,
        ChartColour::Eight,
    ];
    let shown = shown
        .zip(colours)
        .map(|((_, (name, value)), colour)| Slice {
            name: name.to_string().into(),
            colour,
            value: *value,
        });
    let mut shown: Vec<_> = shown.collect();
    let rest = &order[own.len()..];
    if !rest.is_empty() {
        shown.push(Slice {
            name: format!("Other ({})", rest.len()).into(),
            colour: ChartColour::Quiet,
            value: rest.iter().map(|at| all[*at].1).sum(),
        });
    }
    shown
}

fn scatter(
    chart: &Chart,
    colours: &[ChartColour],
    state: &Entity<ChartState>,
    cx: &App,
) -> AnyElement {
    let sign = chart.unit.clone().map(SharedString::from);
    let across = chart.x_label.clone().unwrap_or_else(|| chart.what.clone());
    let up = chart.y_label.clone();
    let up = up.unwrap_or_else(|| match &chart.series[..] {
        [only] => only.name.clone(),
        _ => String::new(),
    });
    let names = [across, up, String::new()].map(SharedString::from);
    let dots = chart.series.iter().enumerate().flat_map(|(group, series)| {
        let all = chart.xs.iter().zip(&series.values);
        all.filter_map(move |(x, y)| {
            Some(Bubble {
                x: *x,
                y: (*y)?,
                size: group as f64,
                name: series.name.clone().into(),
            })
        })
    });
    let groups = chart.series.iter().zip(colours);
    let groups = groups.map(|(it, colour)| (it.name.clone().into(), *colour));
    let drawn = BubbleChart::new(state, chart.name(), EMPTY, names, dots)
        .groups(groups.collect())
        .sign(sign)
        .height(px(chart.height));
    beside_legend(chart, colours, v_flex().child(drawn), cx)
}

/// Bars that lie down need room below each other, and a side to start from.
fn can_lie(chart: &Chart) -> bool {
    let bars = match chart.is_stacked {
        true => chart.places.len(),
        false => chart.places.len() * chart.series.len(),
    };
    let mut values = chart.series.iter().flat_map(|it| &it.values).flatten();
    chart.is_sideways
        && chart.shape == Shape::Bar
        && (1..=MOST_SIDEWAYS).contains(&bars)
        && values.clone().next().is_some()
        && values.all(|it| *it >= 0.)
}

/// Every bar has its number next to it, so there is nothing to point at.
fn sideways(chart: &Chart, colours: &[ChartColour], cx: &App) -> AnyElement {
    let (roles, unit) = (cx.roles(), chart.unit.as_deref());
    let at =
        |series: usize, place: usize| chart.series[series].values.get(place).copied().flatten();
    let all = 0..chart.series.len();
    let whole = |place: usize| all.clone().filter_map(|it| at(it, place)).sum::<f64>();
    let most = (0..chart.places.len()).map(|place| match chart.is_stacked {
        true => whole(place),
        false => all
            .clone()
            .filter_map(|it| at(it, place))
            .fold(0., f64::max),
    });
    let most = most.fold(0., f64::max);
    let long = |value: f64| relative(if most > 0. { (value / most) as f32 } else { 0. });
    let bar = |series: usize, value: f64| {
        div()
            .h_4()
            .w(long(value))
            .when(value > 0., |it| it.min_w(px(1.)))
            .flex_shrink_0()
            .bg(colours[series].of(roles))
    };
    let numbers = (0..chart.places.len()).flat_map(|place| match chart.is_stacked {
        true => vec![whole(place)],
        false => all.clone().filter_map(|it| at(it, place)).collect(),
    });
    let longest = numbers.map(|it| written(it, unit).chars().count()).max();
    // Wide enough for the longest number, so all bars have the same room.
    let wide = rems((longest.unwrap_or(0) as f32 * 0.5).max(4.));
    let number = move |series: usize, text: String| {
        div()
            .id(("lying-number", series))
            .test_support()
            .flex_shrink_0()
            .w(wide)
            .whitespace_nowrap()
            .text_xs()
            .child(text)
    };
    let rows = chart.places.iter().enumerate().map(|(place, title)| {
        let values = all.clone().filter_map(|it| Some((it, at(it, place)?)));
        let said = values
            .clone()
            .map(|(it, value)| format!("{}: {}", chart.series[it].name, written(value, unit)));
        let said: Vec<_> = said.collect();
        let bars = match chart.is_stacked {
            true => vec![
                h_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .children(values.map(|(series, value)| bar(series, value))),
                    )
                    .child(number(0, written(whole(place), unit))),
            ],
            false => {
                let bars = values.map(|(series, value)| {
                    let bar = bar(series, value).rounded_r(cx.theme().radius_tokens().sm);
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(bar))
                        .child(number(series, written(value, unit)))
                });
                bars.collect()
            }
        };
        h_flex()
            .id(("lying", place))
            .role(Role::ListItem)
            .aria_label(format!("{title}. {}", said.join(", ")))
            .test_support()
            .gap_3()
            .child(
                div()
                    .w(relative(0.25))
                    .flex_shrink_0()
                    .text_right()
                    .text_xs()
                    .child(name("lying-name", title.clone())),
            )
            .child(v_flex().flex_1().min_w_0().gap_0p5().children(bars))
    });
    let rows: Vec<_> = rows.collect();
    let axis = |text: &Option<String>| text.clone().unwrap_or_default();
    let has_axes = chart.x_label.is_some() || chart.y_label.is_some();
    let heads = has_axes.then(|| {
        h_flex()
            .gap_3()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                div()
                    .w(relative(0.25))
                    .flex_shrink_0()
                    .text_right()
                    .child(axis(&chart.x_label)),
            )
            .child(div().flex_1().min_w_0().child(axis(&chart.y_label)))
    });
    let drawn = v_flex().gap_2().children(heads).child(
        v_flex()
            .id("lying-bars")
            .role(Role::List)
            .aria_label(chart.name())
            .test_support()
            .gap_2()
            .children(rows),
    );
    beside_legend(chart, colours, drawn, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(values: &[f64]) -> Chart {
        Chart {
            shape: Shape::Pie,
            title: None,
            subtitle: None,
            x_label: None,
            y_label: None,
            places: (0..values.len()).map(|at| format!("P{at}")).collect(),
            what: String::new(),
            xs: Vec::new(),
            series: vec![jirst_core::wiki::macros::Series {
                name: "Sales".into(),
                colour: None,
                values: values.iter().map(|it| Some(*it)).collect(),
            }],
            legend: None,
            is_stacked: false,
            is_sideways: true,
            has_points: false,
            is_smooth: false,
            height: 300.,
            unit: None,
            unread: 0,
            more: false,
            shown: None,
        }
    }

    #[test]
    fn small_parts_go_together() {
        let names = |values: &[f64]| -> Vec<String> {
            let all = slices(&chart(values)).into_iter();
            all.map(|it| format!("{} {}", it.name, it.value)).collect()
        };
        assert_eq!(names(&[2., -1., 0., 3.]), ["P0 2", "P3 3"]);
        assert_eq!(names(&[1.; 8]).len(), 8);
        let many = names(&[1., 9., 9., 9., 9., 2., 9., 9., 9.]);
        assert_eq!((many.len(), &*many[0]), (8, "P1 9"));
        assert_eq!(many[7], "Other (2) 3");
    }

    #[test]
    fn what_lies_down() {
        let bars = |values: &[f64]| Chart {
            shape: Shape::Bar,
            ..chart(values)
        };
        assert!(can_lie(&bars(&[1., 2.])));
        assert!(!can_lie(&bars(&[1., -2.])));
        assert!(!can_lie(&bars(&[])));
        assert!(!can_lie(&bars(&[1.; 31])));
        assert!(!can_lie(&chart(&[1.])));
    }
}
