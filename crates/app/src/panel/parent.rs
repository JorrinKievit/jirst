//! What a work item is part of, at the top of the panel, and choosing its parent.

use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
    },
    div,
    prelude::*,
};

use super::{Panel, below, related::pressable};
use crate::{
    board::card::{shown_key, summary, work_type, work_type_of},
    shell::Shell,
    ui::WorkType,
    window_tabs::opens::*,
};

/// A work item above the open one.
struct Above {
    key: String,
    title: SharedString,
    kind: WorkType,
}

/// Everything above the open work item, in front of its own key. The highest comes first.
pub(super) fn render(panel: &Panel, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let content = panel.content()?;
    let mut above = branch(panel, cx);
    if panel.is_narrow {
        above.truncate(1);
    }
    let nearest = above.first().map(|it| it.key.clone());
    above.reverse();
    let steps: Vec<_> = above
        .into_iter()
        .map(|it| {
            let is_nearest = Some(&it.key) == nearest.as_ref();
            let id = match is_nearest {
                true => "parent".to_string(),
                false => format!("parent-{}", it.key),
            };
            let Above { key, title, kind } = it;
            let label = SharedString::from(format!("Parent {} {title}", shown_key(&key)));
            let hint = SharedString::from(format!("{} {title}", shown_key(&key)));
            let line = pressable(SharedString::from(id), cx)
                .aria_label(label)
                .test_support()
                .min_w_0()
                .ml_neg_1()
                .px_1()
                .h_6()
                .gap_1p5()
                .font_weight(FontWeight::SEMIBOLD)
                .child(kind.icon(cx).flex_shrink_0())
                .child(div().min_w_0().truncate().child(shown_key(&key)))
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .on_open(cx.listener(move |this, _, window, cx| this.open_by_key(&key, window, cx)))
                .a11y_disabled(false);
            let slash = Icon::new(IconName::ChevronRight).size_3().flex_shrink_0();
            let change = (is_nearest && content.can_move).then(|| choose(panel, true, cx));
            let mut step = h_flex().min_w_0().gap_1().child(line);
            // The nearest one counts most, so it gives way last.
            step.style().flex_shrink = Some(if is_nearest { 1. } else { 100. });
            step.children(change).child(slash).into_any_element()
        })
        .collect();
    if steps.is_empty() {
        return content.can_move.then(|| choose(panel, false, cx));
    }
    Some(
        h_flex()
            .min_w_0()
            .gap_1()
            .children(steps)
            .into_any_element(),
    )
}

/// The nearest one first.
fn branch(panel: &Panel, cx: &Context<Panel>) -> Vec<Above> {
    let Some(content) = panel.content() else {
        return Vec::new();
    };
    let parent = &content.item.fields["parent"];
    let mut next = parent["key"].as_str().map(String::from);
    let facts = panel.facts(cx);
    let mut all: Vec<Above> = Vec::new();
    while let Some(key) = next.take() {
        // Two that have each other as parent would go on forever.
        if key == content.item.key || all.iter().any(|it| it.key == key) {
            break;
        }
        let here = facts.and_then(|(index, names)| Some((index.by_key(&key)?, names)));
        let (kind, title) = match here {
            Some((item, names)) => {
                let above = item.first("parent").and_then(|it| it.id.parse().ok());
                let above = above.and_then(|id| facts?.0.item(id));
                next = above.map(|it| it.key.to_string());
                (work_type(item, names), summary(item))
            }
            // Only the nearest is in the work item itself.
            None => {
                let kind = parent["fields"]["issuetype"]["id"].as_str().zip(facts);
                let kind = kind.map_or(WorkType::Other, |(id, (_, names))| work_type_of(id, names));
                let title = parent["fields"]["summary"].as_str().unwrap_or(&key);
                (kind, title.to_string().into())
            }
        };
        all.push(Above { key, title, kind });
    }
    all
}

/// The button that opens the list of parents.
fn choose(panel: &Panel, has_one: bool, cx: &mut Context<Panel>) -> AnyElement {
    let (at, place) = (panel.parent_at.clone(), panel.parent_at.clone());
    let button = match has_one {
        true => Button::new("other-parent")
            .icon(IconName::ChevronDown)
            .tooltip("Change parent")
            .accessibility_label("Change parent"),
        false => Button::new("add-parent").label("Add parent"),
    };
    let button = button.ghost().xsmall();
    let button = button.on_click(cx.listener(move |this, _, window, cx| {
        let (shell, item, at) = (this.shell.clone(), this.item(), below(&at));
        // The shell reads the panel again.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some(item) = item {
                    shell.choose_at(at, Shell::choose_parent, item, window, cx);
                }
            });
        });
    }));
    let button = div().flex_shrink_0().child(button);
    button
        .on_prepaint(move |bounds, _, _| place.set(bounds))
        .into_any_element()
}
