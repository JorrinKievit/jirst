//! The parent, at the top of the panel.

use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{Icon, h_flex, tooltip::Tooltip},
    div,
    prelude::*,
};

use super::{Panel, related::pressable};
use crate::{
    board::card::{shown_key, summary, work_type, work_type_of},
    ui::WorkType,
};

/// The key of the parent at the top, in front of the key of the work item.
pub(super) fn render(panel: &Panel, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let parent = &panel.content()?.item.fields["parent"];
    let key = parent["key"].as_str()?.to_string();
    let facts = panel.facts(cx);
    let here = facts.and_then(|(index, names)| Some((index.by_key(&key)?, names)));
    let (kind, title) = match here {
        Some((item, names)) => (work_type(item, names), summary(item)),
        None => {
            let kind = parent["fields"]["issuetype"]["id"].as_str().zip(facts);
            let kind = kind.map_or(WorkType::Other, |(id, (_, names))| work_type_of(id, names));
            let title = parent["fields"]["summary"].as_str().unwrap_or(&key);
            (kind, title.to_string().into())
        }
    };
    let label = SharedString::from(format!("Parent {} {title}", shown_key(&key)));
    let hint = title.clone();
    let line = pressable("parent", cx)
        .aria_label(label)
        .test_support()
        .ml_neg_1()
        .px_1()
        .h_6()
        .gap_1p5()
        .font_weight(FontWeight::SEMIBOLD)
        .child(kind.icon(cx).flex_shrink_0())
        .child(div().min_w_0().truncate().child(shown_key(&key)))
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, _, cx| this.open_by_key(&key, cx)))
        .a11y_disabled(false);
    let slash = Icon::new(IconName::ChevronRight).size_3().flex_shrink_0();
    let both = h_flex().min_w_0().gap_1p5().child(line).child(slash);
    Some(both.into_any_element())
}
