//! Shares of a whole, with the numbers next to it.

use gpui_kit::{IntoElement, RenderOnce, component::chart};

use super::{bars::signed, *};
use crate::{ui::name, wallboard::layout::Fits};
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
    /// Such as "€", with every number.
    sign: Option<SharedString>,
    /// What the shares are of. Otherwise all slices together.
    whole: Option<f64>,
    slices: Rc<[Slice]>,
    /// The place of each slice in what the caller gave.
    ids: Rc<[usize]>,
    /// What there is on a wallboard.
    room: Option<Size<Pixels>>,
}

/// How large the pie is, and how high its names are, when they have to fit in this.
fn fitted(room: Size<Pixels>, count: usize) -> (f32, f32) {
    let (width, height) = (room.width.as_f32(), room.height.as_f32());
    // A little more, because a row can end up part of a pixel lower.
    let names = count as f32 * ROW + 2.;
    let beside = width - NAMES - 16.;
    if beside >= SIDE / 2. {
        return (beside.min(height), names.min(height));
    }
    let side = (height - names - 16.).clamp(height.min(SIDE / 2.), SIDE.max(height / 2.));
    let side = side.min(width);
    (side, names.min(height - side - 16.).max(0.))
}

/// What the names have at least.
const NAMES: f32 = 240.;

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
            sign: None,
            whole: None,
            slices: slices.into(),
            ids: ids.into(),
            room: None,
        }
    }

    /// As large as fits in this, with its names.
    pub fn fill(mut self, room: Size<Pixels>) -> PieChart {
        self.room = Some(room);
        self.frame.fills = true;
        self
    }

    pub fn unit(mut self, unit: Unit) -> PieChart {
        self.unit = unit;
        self
    }

    pub fn sign(mut self, sign: Option<SharedString>) -> PieChart {
        self.sign = sign;
        self
    }

    /// The shares are of this, because something can be in several slices.
    pub fn of(mut self, whole: f64) -> PieChart {
        self.whole = Some(whole);
        self
    }

    fn whole(&self) -> f64 {
        let all = self.slices.iter().map(|slice| slice.value).sum();
        self.whole.filter(|whole| *whole > 0.).unwrap_or(all)
    }

    /// The chart with this title, as an SVG. The names are always next to it there.
    pub fn picture(
        &self,
        title: &str,
        notes: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> String {
        let rows = self.slices.len() as f32 * ROW;
        let height = px(rows.max(SIDE));
        picture::draw(
            (title, notes),
            Vec::new(),
            None,
            height,
            window,
            cx,
            |size, ink| {
                let middle = (SIDE / 2., SIDE / 2.);
                let (all, whole) = (
                    self.slices.iter().map(|it| it.value).sum::<f64>(),
                    self.whole(),
                );
                let roles = ink.roles;
                let mut from = 0.;
                for (at, slice) in self.slices.iter().enumerate() {
                    let to = from + slice.value / all;
                    let edge = |turn: f64| {
                        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
                        let (x, y) = (sin as f32 * RADIUS, cos as f32 * RADIUS);
                        (middle.0 + x, middle.1 - y)
                    };
                    // A corner every degree looks round.
                    let corners = ((to - from) * 360.).ceil().max(1.) as usize;
                    let arc = (0..=corners)
                        .map(|at| edge(from + (to - from) * at as f64 / corners as f64));
                    let arc: Vec<_> = arc.collect();
                    let colour = slice.colour.of(roles);
                    ink.between(&arc, &[middle], colour);
                    if self.slices.len() > 1 {
                        ink.line(&[middle, edge(from)], 1.5, false, roles.raised);
                    }
                    from = to;

                    let (left, y) = (SIDE + 24., (at as f32 + 0.5) * ROW);
                    ink.rect((left, y - 5.), (12., 10.), colour);
                    let right = (left + 440.).min(size.0);
                    let name = ink.fit(&slice.name, right - left - 160.);
                    ink.text(&name, (left + 20., y), TextAlign::Left, roles.text);
                    let value = signed(self.unit, self.sign.as_ref(), slice.value);
                    ink.text(&value, (right - 48., y), TextAlign::Right, roles.text);
                    let share = share(slice.value, whole);
                    ink.text(&share, (right, y), TextAlign::Right, roles.text_muted);
                }
            },
        )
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

/// Such as "34%". What is there is never "0%", and not everything is never "100%".
pub fn share(value: f64, total: f64) -> String {
    if value <= 0. {
        return "0%".into();
    }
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
        let whole = self.whole();
        let PieChart {
            frame,
            unit,
            sign: mark,
            slices,
            ids,
            room,
            ..
        } = self;
        let fitted = room.map(|room| fitted(room, slices.len()));
        let side = fitted.map_or(SIDE, |it| it.0);
        let total: f64 = slices.iter().map(|slice| slice.value).sum();
        let marks = mark.clone();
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
                        name: share(slice.value, whole).into(),
                        value: signed(unit, mark.as_ref(), slice.value).into(),
                    }],
                }
            }),
            half: 0.,
            is_list: true,
        };
        let state = frame.state.clone();
        let mark = marks;
        frame.render_with(points, false, window, cx, |marked, window, cx| {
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
            // The names stay as large, so only the pie itself is smaller or larger.
            let radius = RADIUS / SIDE * side * scale(window);
            let pie = chart::PieChart::new(slices.to_vec())
                .id(("pie", state.entity_id()))
                .value(|slice| slice.value as f32)
                .color(|slice| slice.colour.of(roles))
                .outer_radius(radius)
                .outer_radius_fn(move |arc| {
                    radius + if marked == Some(arc.index) { 6. } else { 0. }
                })
                .pad_angle(gap)
                .appear(false)
                .interactive(false);
            // Shares of shares would say the same twice.
            let has_share = mark.as_deref() != Some("%");
            let rows = slices.iter().enumerate().map(|(index, slice)| {
                h_flex()
                    .id(index)
                    .h(scaled(px(ROW)))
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
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(signed(unit, mark.as_ref(), slice.value)),
                    )
                    .children(has_share.then(|| {
                        div()
                            .flex_shrink_0()
                            .w_10()
                            .text_right()
                            .text_color(roles.text_muted)
                            .child(share(slice.value, whole))
                    }))
            });
            let place = plot(state.clone(), relative(1.).into(), |_, _| Rc::new([]));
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
                        .size(scaled(px(side)))
                        .child(div().absolute().size_full().child(place))
                        .child(pie),
                )
                .child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_w(scaled(px(NAMES)))
                        .max_w(scaled(px(440.)))
                        .child(names.absolute().size_full())
                        .map(|it| match fitted {
                            Some((_, high)) => {
                                let rows = rows.map(IntoElement::into_any_element).collect();
                                it.h(scaled(px(high))).child(Fits::rows(rows, px(0.)))
                            }
                            None => it.children(rows),
                        }),
                )
                .into_any_element()
        })
    }
}

/// The height of a name.
const ROW: f32 = 28.;
