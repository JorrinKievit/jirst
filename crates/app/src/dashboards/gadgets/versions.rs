//! The road map: versions that are due, with how far they are.

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, Window,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{dashboards::Filled, model::RefKind};

use super::{Around, GadgetView, link, nothing, press, rows_that_fit, to_all_work};
use crate::{
    dashboards::gadget::GadgetFrame,
    releases::{bar, date},
    theme::ActiveRoles,
};

pub struct RoadMap;

impl GadgetView for RoadMap {
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Versions(all) = filled else {
            return div().into_any_element();
        };
        if all.is_empty() {
            return nothing("No versions are due soon", cx);
        }
        let muted = cx.roles().text_muted;
        let rows = all.iter().map(|it| {
            let (space, version) = (it.space.clone(), it.id.clone());
            let open = press(around, move |shell, window, cx| {
                shell.open_version(&space, &version, window, cx);
            });
            let title = link(format!("version-{}", it.id), it.name.clone(), around, open);
            let space = around.known.name(RefKind::Space, &it.space);
            let words = match it.all {
                0 => "No work items".to_string(),
                all => format!("{} of {all} resolved", it.resolved),
            };
            let counts = [it.all - it.resolved, 0, it.resolved];
            let progress = bar(
                format!("resolved-{}", it.id).into(),
                words.clone().into(),
                counts,
                cx,
            );
            let jql = format!("fixVersion = {}", it.id);
            let id = format!("work-of-{}", it.id);
            let count = match it.all {
                0 => div()
                    .text_color(muted)
                    .child(words.clone())
                    .into_any_element(),
                _ => to_all_work(id, words.clone(), jql, None, around).into_any_element(),
            };
            let day = date(it.day);
            v_flex()
                .id(gpui_kit::SharedString::from(format!(
                    "row-version-{}",
                    it.id
                )))
                .role(Role::ListItem)
                .aria_label(format!("{}, {day}, {words}", it.name))
                .test_support()
                .gap_1()
                .text_sm()
                .child(
                    h_flex()
                        .gap_2()
                        // The name of the space gives way first.
                        .child(div().flex_shrink_0().max_w(relative(0.6)).child(title))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .children(space),
                        )
                        .child(div().flex_shrink_0().child(day)),
                )
                .child(progress)
                .child(h_flex().child(count))
        });
        let rows = rows.map(IntoElement::into_any_element).collect();
        let list = v_flex().id("versions").role(Role::List).size_full();
        list.aria_label(around.title.clone())
            .child(rows_that_fit(rows, px(12.), around))
            .into_any_element()
    }
}
