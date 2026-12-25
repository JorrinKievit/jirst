//! All days in small, with a handle at both ends of the ones that the chart above it shows.

use gpui_kit::{
    Context, CursorStyle, DispatchPhase, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, RenderOnce,
};

use super::*;
use crate::theme::{band_wash, chart_wash};

const HEIGHT: Pixels = px(40.);
/// The room to grab a handle.
const REACH: Pixels = px(16.);
/// A week, for the keys that go further.
const FAR: usize = 7;

/// The first and the last day, as places in the list of days.
type Days = (usize, usize);
type Choose = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Overview {
    id: &'static str,
    /// When each day is, and its number.
    days: Rc<[(f64, f64)]>,
    chosen: Days,
    zone: Tz,
    choose: Choose,
}

/// What someone drags.
#[derive(Clone, Copy)]
enum Held {
    First,
    Last,
    /// A new range from this day on.
    New(usize),
}

struct Grips {
    bounds: Bounds<Pixels>,
    held: Option<Held>,
    /// What it becomes when they let go.
    next: Option<Days>,
    /// How many days there are, and when the first is.
    all: (usize, f64),
    handles: [FocusHandle; 2],
}

impl Grips {
    /// Which day is here. Outside the chart it is the one at that end.
    fn day(&self, at: Point<Pixels>, count: usize) -> f32 {
        let share = (at.x - self.bounds.left()) / self.bounds.size.width.max(px(1.));
        share.clamp(0., 1.) * count as f32
    }

    fn drag(&mut self, at: Point<Pixels>, chosen: Days, count: usize, cx: &mut Context<Self>) {
        let (Some(held), last) = (self.held, count - 1) else {
            return;
        };
        let place = self.day(at, count);
        // A handle is between two days.
        let edge = place.round() as usize;
        let (one, other) = match held {
            Held::First if edge > chosen.1 => (chosen.1, edge - 1),
            Held::First => (edge, chosen.1),
            Held::Last if edge <= chosen.0 => (edge, chosen.0),
            Held::Last => (chosen.0, edge - 1),
            Held::New(from) => (from, place as usize),
        };
        let next = (one.min(other).min(last), one.max(other).min(last));
        if self.next != Some(next) {
            self.next = Some(next);
            cx.notify();
        }
    }
}

impl Overview {
    /// `choose` gets the places of the first and the last day.
    pub fn new(
        id: &'static str,
        days: Vec<(f64, f64)>,
        chosen: Days,
        zone: Tz,
        choose: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    ) -> Overview {
        let last = days.len().saturating_sub(1);
        Overview {
            id,
            days: days.into(),
            chosen: (chosen.0.min(last), chosen.1.min(last)),
            zone,
            choose: Rc::new(choose),
        }
    }

    fn write(&self, day: usize) -> String {
        let at = self.days.get(day).map_or(0., |day| day.0);
        moment(at, self.zone).format("%-d %b %Y").to_string()
    }
}

/// Where a key moves a handle to, which can't pass the other one.
fn moved(key: &str, day: usize, (least, most): Days) -> Option<usize> {
    let to = match key {
        "left" | "down" => day.saturating_sub(1),
        "right" | "up" => day + 1,
        "pageup" => day + FAR,
        "pagedown" => day.saturating_sub(FAR),
        "home" => least,
        "end" => most,
        _ => return None,
    };
    Some(to.clamp(least, most))
}

impl RenderOnce for Overview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.days.len();
        if count < 2 {
            return div().into_any_element();
        }
        let grips = window.use_keyed_state(self.id, cx, |_, cx| Grips {
            bounds: Bounds::default(),
            held: None,
            next: None,
            all: (count, self.days[0].0),
            handles: [(); 2].map(|()| cx.focus_handle().tab_stop(true)),
        });
        // Sync can bring other days during a drag, and then its places are of the old ones.
        let all = (count, self.days[0].0);
        if grips.read(cx).all != all {
            grips.update(cx, |grips, _| {
                (grips.held, grips.next, grips.all) = (None, None, all);
            });
        }
        let roles = cx.roles();
        let chosen = self.chosen;
        let (first, last) = grips.read(cx).next.unwrap_or(chosen);
        let is_held = grips.read(cx).held.is_some();
        let share = move |day: usize| day as f32 / count as f32;

        let handle = |at: usize| {
            let (name, day, left) = match at {
                0 => ("First day", first, share(first)),
                _ => ("Last day", last, share(last + 1)),
            };
            let limits = if at == 0 {
                (0, last)
            } else {
                (first, count - 1)
            };
            let (grips_now, choose) = (grips.clone(), self.choose.clone());
            let group = SharedString::from(format!("{}-{at}", self.id));
            div()
                .id((self.id, at))
                .role(Role::Slider)
                .aria_label(name)
                .aria_value(self.write(day))
                .aria_numeric_value(day as f64)
                .aria_min_numeric_value(limits.0 as f64)
                .aria_max_numeric_value(limits.1 as f64)
                .track_focus(&grips.read(cx).handles[at])
                .key_context(shortcuts::CHART)
                .group(group.clone())
                .absolute()
                .top_0()
                .h_full()
                .w(REACH)
                .left(relative(left))
                .ml(-REACH / 2.)
                .flex()
                .items_center()
                .justify_center()
                .rounded(cx.theme().radius)
                .cursor_col_resize()
                .focus_visible(|grip| grip.shadow(vec![ring(roles.accent_text, 2.)]))
                .child(
                    div()
                        .w(px(6.))
                        .h(px(20.))
                        .rounded_full()
                        .bg(roles.text_muted)
                        .group_hover(group, |mark| mark.bg(roles.text)),
                )
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    if key == "escape" {
                        // Only a drag that goes on: otherwise the key is for something else.
                        let stopped = grips_now.update(cx, |grips, cx| {
                            grips.next = None;
                            cx.notify();
                            grips.held.take().is_some()
                        });
                        if stopped {
                            cx.stop_propagation();
                        }
                        return;
                    }
                    let Some(to) = moved(key, day, limits) else {
                        return;
                    };
                    cx.stop_propagation();
                    if to != day {
                        let (from, to) = if at == 0 { (to, last) } else { (first, to) };
                        choose(from, to, window, cx);
                    }
                })
                .test_support()
        };
        let handles = [handle(0), handle(1)];

        let press = {
            let grips = grips.clone();
            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                let handle = grips.update(cx, |grips, cx| {
                    let place = grips.day(event.position, count);
                    let day = grips.bounds.size.width / count as f32;
                    let away = |edge: usize| day * (place - edge as f32).abs();
                    let (to_first, to_last) = (away(chosen.0), away(chosen.1 + 1));
                    let held = match to_first.min(to_last) <= REACH / 2. {
                        false => Held::New((place as usize).min(count - 1)),
                        true if to_first <= to_last => Held::First,
                        true => Held::Last,
                    };
                    grips.held = Some(held);
                    cx.notify();
                    grips.handles[usize::from(!matches!(held, Held::First))].clone()
                });
                handle.focus(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
        };

        let (state, days, choose) = (grips.clone(), self.days.clone(), self.choose.clone());
        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                state.update(cx, |grips, _| grips.bounds = bounds);
                let roles = cx.roles();
                let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                let highest = days.iter().map(|day| day.1).fold(1., f64::max);
                let y = |value: f64| height - (height - 4.) * (value / highest) as f32;
                let middle = |day: usize| width * (day as f32 + 0.5) / count as f32;
                let line = days
                    .iter()
                    .enumerate()
                    .map(|(day, at)| (middle(day), y(at.1)));
                let mut line = thin(line);
                // Up to both edges, where the handles can be.
                line.insert(0, (0., line[0].1));
                line.push((width, line[line.len() - 1].1));
                let mut ink = Ink {
                    origin: bounds.origin,
                    scale: 1.,
                    width,
                    roles,
                    window,
                    cx,
                    svg: None,
                };
                let colour = ChartColour::Quiet.of(roles);
                ink.between(&line, &[(0., height), (width, height)], chart_wash(colour));
                ink.line(&line, 1.5, false, colour);
                let (from, to) = (width * share(first), width * share(last + 1));
                ink.rect(
                    (from, 0.),
                    (to - from, height),
                    band_wash(roles.accent_text),
                );
                ink.rect((0., height - 1.), (width, 1.), roles.line_input);
                for edge in [from, to] {
                    ink.rect((edge - 0.5, 0.), (1., height), roles.text_muted);
                }
                if !is_held {
                    return;
                }
                window.set_window_cursor_style(CursorStyle::ResizeLeftRight);
                // Also outside the chart.
                let moving = state.downgrade();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = moving.update(cx, |it, cx| {
                            // They let go outside the window.
                            if !event.dragging() {
                                (it.held, it.next) = (None, None);
                                return cx.notify();
                            }
                            it.drag(event.position, chosen, count, cx);
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    let next = state.update(cx, |grips, cx| {
                        grips.held = None;
                        cx.notify();
                        grips.next.take()
                    });
                    if let Some((from, to)) = next.filter(|next| *next != chosen) {
                        choose(from, to, window, cx);
                    }
                });
            },
        );
        let dates = format!("{} – {}", self.write(first), self.write(last));
        v_flex()
            .w_full()
            .gap_1()
            .child(
                div()
                    .id(self.id)
                    .role(Role::Group)
                    .aria_label("Overview of all days")
                    .test_support()
                    .relative()
                    .w_full()
                    .h(HEIGHT)
                    .cursor_crosshair()
                    .child(paint.absolute().inset_0().size_full())
                    .children(handles)
                    .on_mouse_down(MouseButton::Left, press),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .text_center()
                    .child(dates),
            )
            .into_any_element()
    }
}
