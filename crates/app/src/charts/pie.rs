//! Shares of a whole, with the numbers next to it.

use gpui_kit::{IntoElement, RenderOnce, component::chart};

use super::*;
use crate::ui::name;
use legend::sign;

#[derive(Clone, Debug)]
pub struct Slice {
    pub name: SharedString,
    pub colour: ChartColour,
    pub value: f64,
}

/// A pie, with a legend that has the numbers. Put more than eight slices together as "Other".
#[derive(IntoElement)]
pub struct PieChart {
    frame: Frame,
    unit: Unit,
    slices: Rc<[Slice]>,
    /// The place of each slice in what the caller gave.
    ids: Rc<[usize]>,
}

/// From the middle of the pie to its edge.
const RADIUS: f32 = 92.;
/// Room for the slice someone is at, which sticks out.
const SIDE: f32 = 200.;

impl PieChart {
    pub fn new(
        state: &Entity<ChartState>,
        label: impl Into<SharedString>,
        why_empty: impl Into<SharedString>,
        slices: impl IntoIterator<Item = Slice>,
    ) -> PieChart {
        let real = |slice: &Slice| slice.value.is_finite() && slice.value > 0.;
        let mut frame = Frame::new(state, label.into(), why_empty.into());
        frame.height = px(SIDE);
        let slices = slices.into_iter().enumerate();
        let (ids, slices): (Vec<_>, Vec<_>) = slices.filter(|(_, slice)| real(slice)).unzip();
        PieChart {
            frame,
            unit: Unit::Number,
            slices: slices.into(),
            ids: ids.into(),
        }
    }

    pub fn unit(mut self, unit: Unit) -> PieChart {
        self.unit = unit;
        self
    }

    /// A click on a slice or its name, or Enter.
    pub fn on_open(
        mut self,
        on_open: impl Fn(Marked, &mut Window, &mut App) + 'static,
    ) -> PieChart {
        self.frame.on_open = Some(Rc::new(on_open));
        self
    }
}

/// Such as "34%". Something is never "0%", and not everything is never "100%".
pub(crate) fn share(value: f64, total: f64) -> String {
    let percent = value / total * 100.;
    match percent {
        ..1. => "<1%".into(),
        99.0..100. => ">99%".into(),
        _ => format!("{}%", percent.round()),
    }
}

/// Which slice is at this place, from the middle of the pie.
pub(super) fn slice_at(slices: &[Slice], (x, y): (f32, f32)) -> Option<usize> {
    if x.hypot(y) > RADIUS + 4. {
        return None;
    }
    let turn = f64::from(x.atan2(-y)).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
    let total: f64 = slices.iter().map(|slice| slice.value).sum();
    let mut end = 0.;
    slices.iter().position(|slice| {
        end += slice.value / total;
        turn < end
    })
}

impl RenderOnce for PieChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let PieChart {
            frame,
            unit,
            slices,
            ids,
        } = self;
        let total: f64 = slices.iter().map(|slice| slice.value).sum();
        let (pointed, reader) = (slices.clone(), slices.clone());
        let points = Points {
            xs: ids.iter().map(|id| *id as f64).collect(),
            ids,
            nearest: Rc::new(move |at, state| {
                let on_pie = slice_at(&pointed, (at.x - SIDE / 2., at.y - SIDE / 2.));
                on_pie.or_else(|| {
                    let at = state.bounds.origin + point(px(at.x), px(at.y));
                    let down = at.y - state.names.top();
                    let row = (down.as_f32() / ROW) as usize;
                    (state.names.contains(&at) && row < pointed.len()).then_some(row)
                })
            }),

            read: Rc::new(move |index| {
                let slice = &reader[index];
                Readout {
                    title: slice.name.clone(),
                    rows: vec![Row {
                        colour: Some(slice.colour),
                        name: share(slice.value, total).into(),
                        value: unit.write(slice.value).into(),
                    }],
                }
            }),
            half: 0.,
            is_list: true,
        };
        let state = frame.state.clone();
        frame.render_with(points, false, window, cx, |marked, _, cx| {
            let roles = cx.roles();
            // The room between two slices is never more than half of the smallest.
            let smallest = slices
                .iter()
                .map(|slice| slice.value)
                .fold(f64::MAX, f64::min);
            let half = smallest / total * std::f64::consts::PI;
            let gap = if slices.len() > 1 {
                half.min(0.02) as f32
            } else {
                0.
            };
            let pie = chart::PieChart::new(slices.to_vec())
                .id(("pie", state.entity_id()))
                .value(|slice| slice.value as f32)
                .color(|slice| slice.colour.of(roles))
                .outer_radius(RADIUS)
                .outer_radius_fn(move |arc| {
                    RADIUS + if marked == Some(arc.index) { 6. } else { 0. }
                })
                .pad_angle(gap)
                .appear(false)
                .interactive(false);
            let rows = slices.iter().enumerate().map(|(index, slice)| {
                h_flex()
                    .id(index)
                    .h(px(ROW))
                    .px_2()
                    .gap_2()
                    .rounded(cx.theme().radius)
                    .when(marked == Some(index), |row| row.bg(roles.hover))
                    .child(sign(Shape::Bar, slice.colour.of(roles), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name("slice", slice.name.clone())),
                    )
                    .child(div().flex_shrink_0().child(unit.write(slice.value)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w_10()
                            .text_right()
                            .text_color(roles.text_muted)
                            .child(share(slice.value, total)),
                    )
            });
            let place = plot(state.clone(), px(SIDE), |_, _| Rc::new([]));
            let names = canvas(
                |_, _, _| (),
                move |bounds, _, _, cx| state.update(cx, |state, _| state.names = bounds),
            );
            // The names go below the pie when there is no room next to it.
            h_flex()
                .flex_wrap()
                .gap_4()
                .text_sm()
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .size(px(SIDE))
                        .child(div().absolute().size_full().child(place))
                        .child(pie),
                )
                .child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_w(px(240.))
                        .max_w(px(440.))
                        .child(names.absolute().size_full())
                        .children(rows),
                )
                .into_any_element()
        })
    }
}

/// The height of a name.
const ROW: f32 = 28.;
