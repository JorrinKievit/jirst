//! How many work items have each value of a field.

use gpui_kit::{
    AnyElement, Context, IntoElement, Pixels, Role, SharedString, Window,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    px, relative,
};
use jirst_core::dashboards::{Filled, Setup};

use super::{Around, GadgetSize, GadgetView, at_most, behind, fitting, more, nothing, to_items};
use crate::{
    charts::share,
    dashboards::gadget::GadgetFrame,
    releases::work_items,
    reports::pie::{name_of, several},
    shell::thousands,
    theme::ActiveRoles,
};

const ROWS: usize = 20;

pub struct Statistics {
    rows: usize,
    notes: Vec<String>,
}

impl Default for Statistics {
    fn default() -> Statistics {
        Statistics {
            rows: ROWS,
            notes: Vec::new(),
        }
    }
}

impl GadgetView for Statistics {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(260.)
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Slices { slices, total } = filled else {
            return div().into_any_element();
        };
        self.notes.clear();
        if slices.is_empty() {
            return nothing("No work items", cx);
        }
        let field = around.setup.field.as_deref().unwrap_or_default();
        let all: usize = slices.iter().map(|it| it.count()).sum();
        let field_name = around.known.names.field_name(field);
        self.notes
            .extend(several(all as f64, *total as f64, field_name));
        let most = slices.iter().map(|it| it.count()).max().unwrap_or(1).max(1);
        let roles = cx.roles();
        let (colour, line, muted) = (roles.chart_1, roles.line, roles.text_muted);
        let name_width = match around.size {
            GadgetSize::Narrow => relative(0.45),
            GadgetSize::Wide | GadgetSize::Wallboard => relative(0.35),
        };
        let row = |id: String, label: String| {
            h_flex()
                .id(SharedString::from(id))
                .role(Role::ListItem)
                .aria_label(label)
                .test_support()
                .min_h_8()
                .gap_3()
                .border_b_1()
                .border_color(line)
        };
        let shown = at_most(self.rows, around);
        let rows = slices.iter().take(shown).enumerate().map(|(at, it)| {
            let (title, count) = (name_of(it, field), it.count());
            let percent = share(count as f64, *total as f64);
            let label = format!("{title}: {}, {percent}", work_items(count));
            let to = behind(around, &it.jql, &it.items);
            let link = to_items(format!("statistic-{at}"), title, to, around);
            // As long as the largest, because the shares of many values are all small.
            let bar = div().h_2().rounded_full().bg(colour);
            let bar = bar.w(relative(count as f32 / most as f32));
            row(format!("row-statistic-{at}"), label)
                .child(h_flex().flex_shrink_0().w(name_width).child(link))
                .child(number(thousands(count as u64)))
                .child(div().flex_1().min_w_0().child(bar))
                .child(number(percent).text_color(muted))
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        let left = slices.len().saturating_sub(shown);
        let everything = around.everything(slices.iter().map(|it| &it.items[..]));
        let whole = to_items("statistic-total", work_items(*total), everything, around);
        let list = v_flex()
            .id("statistics")
            .role(Role::List)
            .aria_label(around.title.clone());
        let is_wall = around.is_wall();
        let list = match is_wall {
            true => list
                .flex_1()
                .min_h_0()
                .child(fitting(rows, left, px(0.), around)),
            false => list.children(rows),
        };
        let left = if is_wall { 0 } else { left };
        v_flex()
            .w_full()
            .when(is_wall, |it| it.h_full())
            .gap_1()
            .text_sm()
            .child(list)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(whole)
                    .children((left > 0).then(|| more(left.min(ROWS), "value", around, cx))),
            )
            .into_any_element()
    }

    fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }

    fn go_to(&mut self, _: i32) {
        self.rows += ROWS;
    }
}

/// Below each other, so they line up at the right.
fn number(text: String) -> gpui_kit::Div {
    div().flex_shrink_0().w_16().text_right().child(text)
}
