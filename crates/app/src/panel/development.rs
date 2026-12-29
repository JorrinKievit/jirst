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
use jirst_core::development::{self, Development, PullRequest, PullRequestState};

use super::{Content, Panel, REST, part, pictures::can_pass, related::pressable};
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
    let there = panel.open.as_ref().map_or(&[][..], |it| &it.pull_requests);
    let mut lines = development::read(field).map_or_else(
        || vec![(IconName::ExternalLink, "Open in browser".into(), false)],
        |it| lines(&it, there.is_empty()),
    );
    // Each opens its own page, and the rest opens Jira.
    let mut urls: Vec<SharedString> = there.iter().map(|it| it.url.clone().into()).collect();
    lines.splice(0..0, there.iter().map(line));
    urls.resize(lines.len(), panel.url());
    if lines.is_empty() {
        return None;
    }
    let lines =
        lines
            .into_iter()
            .zip(urls)
            .enumerate()
            .map(|(at, ((icon, text, is_wrong), url))| {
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
                    .on_click(move |_, _, cx| cx.open_url(&url));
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

/// An icon and words, and whether something is wrong.
type Line = (IconName, SharedString, bool);

fn line(it: &PullRequest) -> Line {
    let (icon, state) = match it.state {
        _ if it.is_draft => (IconName::GitPullRequest, ", draft"),
        Some(PullRequestState::Open) => (IconName::GitPullRequest, ", open"),
        Some(PullRequestState::Merged) => (IconName::GitMerge, ", merged"),
        Some(PullRequestState::Declined) => (IconName::GitPullRequestClosed, ", declined"),
        None => (IconName::GitPullRequest, ""),
    };
    (icon, format!("{}{state}", it.name).into(), false)
}

impl Panel {
    /// Asks Jira where the pull requests are, once per opened work item.
    pub(super) fn ask_pull_requests(&mut self, cx: &mut Context<Self>) {
        let names = self.board_area.read(cx).names();
        let field = names
            .and_then(|it| it.development_field())
            .map(String::from);
        let Some((open, field)) = self.open.as_mut().zip(field) else {
            return;
        };
        let has_some = open.content.as_ref().is_some_and(|it| {
            it.may.see_development && development::has_some(&it.item.fields[&field])
        });
        if !has_some || std::mem::replace(&mut open.has_asked_pull_requests, true) {
            return;
        }
        let (id, questions) = (open.view.id, self.questions.clone());
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking =
                cx.update(|cx| crate::edit::ask(questions, move |it| it.pull_requests(id), cx));
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                match answer {
                    Ok(all) => {
                        open.pull_requests = all;
                        cx.notify();
                    }
                    // The way to Jira stays.
                    Err(error) => {
                        open.has_asked_pull_requests = !can_pass(&error);
                        open.is_incomplete |= can_pass(&error);
                    }
                }
            });
        });
        open.loading.push(asking);
    }
}

/// A line for each kind that there is. Without the pull requests when those have their own.
fn lines(it: &Development, with_pull_requests: bool) -> Vec<Line> {
    let builds = it.builds_failed.map(|failed| match failed {
        true => (IconName::CircleX, "A build failed".into(), true),
        false => (IconName::CircleCheck, "The builds passed".into(), false),
    });
    let requests = pull_requests(it).filter(|_| with_pull_requests);
    let counts = [requests, commits(it), branches(it)].into_iter();
    let counts = counts
        .flatten()
        .map(|(icon, text)| (icon, text.into(), false));
    counts.chain(builds).collect()
}
