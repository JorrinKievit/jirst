//! What is wrong in a plan: the number at the top, the list behind it, and the icon on a bar.

use std::collections::HashMap;

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        popover::Popover,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::plan::{Opened, Warning};
use serde::{Deserialize, Serialize};

use super::PlanScreen;
use crate::{
    board::card::shown_key,
    shell::thousands,
    theme::ActiveRoles,
    ui::{name as cut_off, section},
};

/// How many work items a kind lists. The rest are on their bars.
const LISTED: usize = 50;

/// A [`Warning`] without the work item that it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WarningKind {
    Dependency,
    PastItsEnd,
    PastTheEndOfItsChildren,
    EndsAfterDueDate,
    StartsBeforeParent,
    EndsAfterParent,
    OutsideItsSprint,
    KanbanInSprint,
}

impl WarningKind {
    const ALL: [WarningKind; 8] = [
        WarningKind::Dependency,
        WarningKind::PastItsEnd,
        WarningKind::PastTheEndOfItsChildren,
        WarningKind::EndsAfterDueDate,
        WarningKind::StartsBeforeParent,
        WarningKind::EndsAfterParent,
        WarningKind::OutsideItsSprint,
        WarningKind::KanbanInSprint,
    ];

    fn of(warning: &Warning) -> WarningKind {
        match warning {
            Warning::StartsBeforeParent => WarningKind::StartsBeforeParent,
            Warning::EndsAfterParent => WarningKind::EndsAfterParent,
            Warning::EndsAfterDueDate => WarningKind::EndsAfterDueDate,
            Warning::PastItsEnd => WarningKind::PastItsEnd,
            Warning::PastTheEndOfItsChildren => WarningKind::PastTheEndOfItsChildren,
            Warning::OutsideItsSprint => WarningKind::OutsideItsSprint,
            Warning::KanbanInSprint => WarningKind::KanbanInSprint,
            Warning::Dependency(_) => WarningKind::Dependency,
        }
    }

    fn name(self) -> &'static str {
        match self {
            WarningKind::Dependency => "Starts before what blocks it is done",
            WarningKind::PastItsEnd => "Should have been done",
            WarningKind::PastTheEndOfItsChildren => "Its child items should have been done",
            WarningKind::EndsAfterDueDate => "Ends after its due date",
            WarningKind::StartsBeforeParent => "Starts before its parent",
            WarningKind::EndsAfterParent => "Ends after its parent",
            WarningKind::OutsideItsSprint => "Starts outside its sprint",
            WarningKind::KanbanInSprint => "Is in a sprint, but its team works by the week",
        }
    }
}

/// What to say about a warning, with the other work item when there is one.
fn text(warning: &Warning, opened: &Opened) -> String {
    match warning {
        Warning::Dependency(other) => match opened.index.item(*other) {
            Some(other) => format!("Starts before {} is done", shown_key(&other.key)),
            None => WarningKind::Dependency.name().into(),
        },
        other => WarningKind::of(other).name().into(),
    }
}

/// Everything that is wrong with each work item, without the kinds that are off.
pub fn per_item(opened: &Opened, off: &[WarningKind]) -> HashMap<u64, SharedString> {
    let mut found: HashMap<u64, Vec<String>> = HashMap::new();
    for (item, warning) in &opened.warnings {
        if !off.contains(&WarningKind::of(warning)) {
            let all = found.entry(*item).or_default();
            all.push(text(warning, opened));
        }
    }
    let found = found.into_iter();
    found
        .map(|(item, all)| (item, all.join("\n").into()))
        .collect()
}

impl PlanScreen {
    /// `None` when there is nothing to warn about, also when a kind is off that has some.
    pub(super) fn warnings_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opened = self.opened.as_ref()?;
        if opened.warnings.is_empty() {
            return None;
        }
        let off = &self.view.warnings_off;
        let kinds = opened.warnings.iter().map(|it| WarningKind::of(&it.1));
        let count = kinds.filter(|it| !off.contains(it)).count();
        let label = match count {
            1 => "1 warning".to_string(),
            count => format!("{} warnings", thousands(count as u64)),
        };
        let colour = match count {
            0 => cx.roles().text_muted,
            _ => cx.roles().warning,
        };
        let icon = Icon::new(IconName::TriangleAlert).text_color(colour);
        let button = Button::new("warnings").ghost().small().icon(icon);
        let this = cx.weak_entity();
        let popover = Popover::new("warnings-list")
            .p_0()
            .trigger(button.label(label))
            .content(move |_, _, cx| {
                let list = this.update(cx, |this, cx| this.warnings_list(cx)).ok();
                list.flatten().unwrap_or_else(|| div().into_any_element())
            });
        Some(popover.into_any_element())
    }

    fn warnings_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opened = self.opened.as_ref()?;
        let groups = WarningKind::ALL.into_iter().filter_map(|kind| {
            let all = opened.warnings.iter();
            let all: Vec<_> = all.filter(|it| WarningKind::of(&it.1) == kind).collect();
            if all.is_empty() {
                return None;
            }
            let is_on = !self.view.warnings_off.contains(&kind);
            let title = format!("{} ({})", kind.name(), thousands(all.len() as u64));
            let switch = Switch::new(SharedString::from(format!("{kind:?}")))
                .checked(is_on)
                .small()
                .accessibility_label(kind.name())
                .on_change(cx.listener(move |this, is_on: &bool, _, cx| {
                    let off = &mut this.view.warnings_off;
                    off.retain(|it| *it != kind);
                    if !is_on {
                        off.push(kind);
                    }
                    this.view_changed(cx);
                }));
            let head = h_flex()
                .gap_3()
                .justify_between()
                .child(section(title, cx).flex_1())
                .child(switch);
            let rows = all.iter().take(LISTED).enumerate();
            let rows = rows.map(|(at, (item, warning))| {
                let facts = opened.index.item(*item);
                let key = facts.map(|it| shown_key(&it.key).to_string());
                let summary = facts.map(|it| crate::board::card::summary(it).to_string());
                let (key, summary) = (key.unwrap_or_default(), summary.unwrap_or_default());
                let more = matches!(warning, Warning::Dependency(_));
                let more = more.then(|| text(warning, opened));
                let id = format!("{kind:?}-{at}");
                let item = *item;
                let label = [Some(key.clone()), Some(summary.clone()), more.clone()];
                let label: Vec<String> = label.into_iter().flatten().collect();
                let line = h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(div().flex_shrink_0().child(key))
                    .child(div().flex_1().min_w_0().child(cut_off("summary", summary)))
                    .children(more.map(|more| {
                        let more = div().flex_shrink_0().text_xs().child(more);
                        more.text_color(cx.roles().text_muted)
                    }));
                Button::new(SharedString::from(id))
                    .ghost()
                    .small()
                    .w_full()
                    .accessibility_label(label.join(", "))
                    .child(line)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go_to(item, cx);
                        this.open_card(item, false, window, cx);
                    }))
            });
            let rows: Vec<_> = rows.collect();
            let left = all.len().saturating_sub(LISTED);
            let left = (left > 0).then(|| {
                let left = format!("And {} more", thousands(left as u64));
                let line = div().px_2().text_xs().child(left);
                line.text_color(cx.roles().text_muted)
            });
            let group = v_flex().gap_1().child(head);
            Some(group.when(is_on, |it| it.children(rows).children(left)))
        });
        let groups: Vec<_> = groups.collect();
        let list = v_flex()
            .id("warnings-open")
            .role(Role::Group)
            .aria_label("Warnings")
            .test_support()
            .w(px(440.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p_3()
            .gap_4()
            .text_sm()
            .children(groups);
        Some(list.into_any_element())
    }
}
