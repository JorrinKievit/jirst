//! Links to addresses outside the site.

use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{adf::is_safe_link, edits::WebLink};

use super::{Open, Panel, REST, part, related::pressable};
use crate::{shell::Shell, theme::ActiveRoles};

pub(super) fn render(panel: &Panel, open: &Open, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let content = open.content.as_ref()?;
    if content.web_links.is_empty() {
        return None;
    }
    let may_link = content.may.link;
    let lines = content.web_links.iter();
    let lines: Vec<_> = lines.map(|it| panel.web_link(it, may_link, cx)).collect();
    let links = part("Web links", None, cx).child(v_flex().children(lines));
    Some(links.into_any_element())
}

impl Panel {
    fn web_link(&self, link: &WebLink, may_link: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let (url, hint) = (link.url.clone(), SharedString::from(link.url.clone()));
        let label = format!("{}, opens in the browser", link.title);
        let host = link.url.split("://").nth(1).unwrap_or(&link.url);
        let host = host.split(['/', '?', '#']).next().unwrap_or(host);
        // Without a name, the address is there already.
        let host = (link.title != link.url).then(|| host.to_string());
        let line = pressable(SharedString::from(format!("web-link-{}", link.id)), cx)
            .aria_label(label)
            .test_support()
            .flex_1()
            .h_8()
            .px_2()
            .gap_2()
            .text_sm()
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_click(move |_, _, cx| {
                if is_safe_link(&url) {
                    cx.open_url(&url);
                }
            })
            .child(
                Icon::new(IconName::Globe)
                    .size_3p5()
                    .flex_shrink_0()
                    .text_color(muted),
            )
            .child(div().min_w_0().truncate().child(link.title.clone()))
            .children(host.map(|it| {
                let host = div().flex_shrink_0().text_xs().text_color(muted);
                host.child(it)
            }))
            .a11y_disabled(false);
        let tools = may_link.then(|| {
            type Act = fn(&mut Shell, u64, WebLink, &mut gpui_kit::Window, &mut Context<Shell>);
            let tool = |name: &str, icon: IconName, act: Act| {
                let (link, label) = (link.clone(), format!("{name} {}", link.title));
                Button::new(SharedString::from(format!("{name}-{}", link.id)))
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(name.to_string())
                    .accessibility_label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (shell, item, link) = (this.shell.clone(), this.item(), link.clone());
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                if let Some(item) = item {
                                    act(shell, item, link, window, cx);
                                }
                            });
                        });
                    }))
            };
            let change: Act =
                |shell, item, link, window, cx| shell.web_link(item, Some(link), window, cx);
            h_flex()
                .flex_shrink_0()
                .child(tool("Change", IconName::Pencil, change))
                .child(tool("Remove", IconName::X, Shell::ask_remove_web_link))
        });
        h_flex()
            .mx_neg_2()
            .min_w_0()
            .child(line)
            .children(tools)
            .into_any_element()
    }

    /// Asks Jira for the web links, which aren't part of a work item. Once each time it opens.
    pub(super) fn ask_web_links(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if open.content.is_none() || std::mem::replace(&mut open.has_asked_web, true) {
            return;
        }
        let (id, questions) = (open.view.id, self.questions.clone());
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asking =
                cx.update(|cx| crate::edit::ask(questions, move |it| it.web_links(id), cx));
            let answer = asking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                match answer {
                    Ok(all) => {
                        open.heard_web = Some(all);
                        this.read(cx);
                    }
                    // The stored ones stay, and sync says when to try again.
                    Err(_) => {
                        open.has_asked_web = false;
                        open.is_incomplete = true;
                    }
                }
            });
        });
        open.loading.push(asking);
    }
}
