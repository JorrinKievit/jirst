//! The values of a field, larger and stronger the more work items have them.

use gpui_kit::{
    AnyElement, Context, IntoElement, Pixels, Role, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme,
        button::{ButtonCustomVariant, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px, rems,
};
use jirst_core::dashboards::{Filled, Setup};

use super::{Around, GadgetView, behind, more, nothing, to_items};
use crate::{
    dashboards::gadget::GadgetFrame,
    releases::work_items,
    reports::pie::name_of,
    shell::thousands,
    theme::{ActiveRoles, heat_wash},
    ui::name,
    wallboard::layout::Fits,
};

const VALUES: usize = 60;

pub struct HeatMap {
    values: usize,
}

impl Default for HeatMap {
    fn default() -> HeatMap {
        HeatMap { values: VALUES }
    }
}

/// From 0 to 3, by how much it is of the largest.
fn step(count: usize, most: usize) -> usize {
    let share = count as f32 / most.max(1) as f32;
    [0.25, 0.5, 0.75].iter().filter(|it| share > **it).count()
}

impl GadgetView for HeatMap {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(140.)
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Slices { slices, .. } = filled else {
            return div().into_any_element();
        };
        if slices.is_empty() {
            return nothing("No work items", cx);
        }
        let field = around.setup.field.as_deref().unwrap_or_default();
        let most = slices.iter().map(|it| it.count()).max().unwrap_or(1);
        let colour = cx.roles().chart_1;
        // The first ones are used most. In here they go by name, because their size says that.
        let mut all: Vec<_> = slices.iter().take(self.values).collect();
        all.sort_by_cached_key(|it| (it.value.is_none(), name_of(it, field).to_lowercase()));
        let all = all.into_iter().enumerate().map(|(at, it)| {
            let (title, count) = (name_of(it, field), it.count());
            let step = step(count, most);
            let to = behind(around, &it.jql, &it.items);
            let words = h_flex()
                .min_w_0()
                .gap_1p5()
                .items_baseline()
                .map(|it| match step {
                    0 => it.text_xs(),
                    1 => it.text_sm(),
                    2 => it.text_base(),
                    _ => it.text_lg(),
                })
                .child(div().min_w_0().child(name("value", title.clone())))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(thousands(count as u64)),
                );
            let label = format!("{title}: {}", work_items(count));
            if around.is_wall() {
                let tile = div()
                    .id(("heat", at))
                    .role(Role::ListItem)
                    .aria_label(label)
                    .test_support()
                    .max_w(rems((around.width - px(24.)) / px(16.)))
                    .rounded(cx.theme().radius * around.scale)
                    .py_1()
                    .px_2()
                    .bg(heat_wash(colour, step, false))
                    .child(words);
                return tile.into_any_element();
            }
            let warm = heat_wash(colour, step, true);
            let under = ButtonCustomVariant::new(cx).hover(warm).active(warm);
            let tile = to_items(format!("heat-{at}"), "", to, around).with(|button| {
                button
                    .custom(under)
                    .h_auto()
                    .max_w_full()
                    .py_1()
                    .px_2()
                    .bg(heat_wash(colour, step, false))
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(words)
            });
            div().max_w_full().child(tile).into_any_element()
        });
        let all: Vec<_> = all.collect();
        let left = slices.len().saturating_sub(self.values);
        if around.is_wall() {
            let all = Fits::words(all, px(6.) * around.scale).with_more(left);
            return div().size_full().child(all).into_any_element();
        }
        v_flex()
            .w_full()
            .items_start()
            .gap_2()
            .child(
                h_flex()
                    .id("heat-map")
                    .role(Role::List)
                    .aria_label(around.title.clone())
                    .w_full()
                    .flex_wrap()
                    .gap_1p5()
                    .children(all),
            )
            .children((left > 0).then(|| more(left.min(VALUES), "value", around, cx)))
            .into_any_element()
    }

    fn go_to(&mut self, _: i32) {
        self.values += VALUES;
    }
}
