//! What the colours of a chart mean. Colour is never the only sign.

use gpui_kit::{
    App, Div, Hsla, SharedString,
    base::TestSupportExt,
    component::{ActiveTheme, h_flex},
    div,
    prelude::*,
    px,
};

use super::scaled;
use crate::{
    theme::{ActiveRoles, band_wash, chart_wash},
    ui::name,
};

/// How something looks in the chart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Line,
    Dashes,
    /// A filled part with an edge.
    Area,
    /// The same without an edge.
    Band,
    Bar,
    Dot,
}

pub struct Key {
    pub shape: Shape,
    pub colour: Hsla,
    pub name: SharedString,
}

impl Key {
    pub fn new(shape: Shape, colour: Hsla, name: impl Into<SharedString>) -> Key {
        Key {
            shape,
            colour,
            name: name.into(),
        }
    }
}

/// The small sign next to a name.
pub fn sign(shape: Shape, colour: Hsla, cx: &App) -> Div {
    let small = cx.theme().radius_tokens().sm;
    let sign = h_flex().flex_shrink_0().w_3().justify_between();
    match shape {
        Shape::Line => sign.child(div().w_full().h(scaled(px(2.))).bg(colour)),
        Shape::Dashes => sign
            .child(div().w(scaled(px(5.))).h(scaled(px(2.))).bg(colour))
            .child(div().w(scaled(px(5.))).h(scaled(px(2.))).bg(colour)),
        Shape::Area => sign
            .h_3()
            .border_t_2()
            .border_color(colour)
            .bg(chart_wash(colour)),
        Shape::Band => sign.h_3().bg(band_wash(colour)),
        Shape::Bar => sign.h_3().rounded(small).bg(colour),
        Shape::Dot => sign
            .justify_center()
            .child(div().size_2().rounded_full().bg(colour)),
    }
}

/// Nothing for `only` one thing: the title of the chart already says what that is.
pub fn legend(keys: Vec<Key>, only: bool, cx: &App) -> Option<Div> {
    if keys.is_empty() || keys.len() == 1 && only {
        return None;
    }
    let keys = keys.into_iter().enumerate().map(|(at, key)| {
        h_flex()
            .id(("key", at))
            .test_support()
            .min_w_0()
            .gap_1p5()
            .child(sign(key.shape, key.colour, cx))
            .child(name("key-name", key.name))
    });
    let row = h_flex().flex_wrap().gap_x_4().gap_y_1().text_xs();
    Some(row.text_color(cx.roles().text_muted).children(keys))
}
