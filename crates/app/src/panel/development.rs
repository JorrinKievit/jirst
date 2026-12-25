//! The branches, commits and pull requests of the work item, as far as it holds them itself. Jira
//! has the rest.

use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::development::{self, Development};

use super::{Content, Panel, part, related::pressable};
use crate::{
    board::face::{branches, commits, pull_requests},
    theme::ActiveRoles,
};

/// Nothing when there is nothing. What Jirst can't read is a link to Jira.
pub(super) fn render(
    panel: &Panel,
    content: &Content,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    let names = panel.board_area.read(cx).names();
    let field = names.and_then(|names| names.development_field())?;
    let field = &content.item.fields[field];
    if !content.may.see_development || !development::has_some(field) {
        return None;
    }
    let lines = development::read(field).map_or_else(
        || vec![(IconName::ExternalLink, "Open in browser".into(), false)],
        |it| lines(&it),
    );
    if lines.is_empty() {
        return None;
    }
    let lines = lines
        .into_iter()
        .enumerate()
        .map(|(at, (icon, text, is_wrong))| {
            let roles = cx.roles();
            let colour = match is_wrong {
                true => roles.danger,
                false => roles.text_muted,
            };
            let label = match icon {
                IconName::ExternalLink => text.clone(),
                _ => format!("{text}, opens in the browser").into(),
            };
            let line = pressable(("development", at), cx)
                .aria_label(label)
                .test_support()
                .h_8()
                .mx_neg_2()
                .px_2()
                .gap_2()
                .text_sm()
                .on_click(cx.listener(|this, _, _, cx| cx.open_url(&this.url())));
            let leaves = (icon != IconName::ExternalLink).then(|| {
                let icon = Icon::new(IconName::ExternalLink).size_3().flex_shrink_0();
                icon.text_color(roles.text_muted)
            });
            let icon = Icon::new(icon).size_3p5().flex_shrink_0();
            line.child(icon.text_color(colour))
                .child(div().min_w_0().truncate().child(text))
                .children(leaves)
                .a11y_disabled(false)
                .into_any_element()
        });
    let lines: Vec<_> = lines.collect();
    let command = Button::new("copy-git-command")
        .ghost()
        .small()
        .icon(IconName::GitBranch)
        .label("Copy git command")
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(item) = this.item() {
                let shell = &this.shell;
                let _ = shell.update(cx, |shell, cx| shell.copy_git_command(item, cx));
            }
        }));
    let command = h_flex().flex_shrink_0().child(command).into_any_element();
    let section = part("Development", Some(command), cx).child(v_flex().children(lines));
    Some(section.into_any_element())
}

/// An icon and words for each kind that there is, and whether something is wrong.
fn lines(it: &Development) -> Vec<(IconName, SharedString, bool)> {
    let builds = it.builds_failed.map(|failed| match failed {
        true => (IconName::CircleX, "A build failed".into(), true),
        false => (IconName::CircleCheck, "The builds passed".into(), false),
    });
    let counts = [pull_requests(it), commits(it), branches(it)].into_iter();
    let counts = counts
        .flatten()
        .map(|(icon, text)| (icon, text.into(), false));
    counts.chain(builds).collect()
}
