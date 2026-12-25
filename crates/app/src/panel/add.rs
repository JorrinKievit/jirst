//! The buttons below the status that add something to the work item.

use std::cell::Cell;

use gpui_kit::{
    AnyElement, Bounds, Context, IntoElement, Pixels, Window,
    assets::IconName,
    component::{ElementExt, Sizable, button::Button, h_flex},
    prelude::*,
};

use super::{Content, Panel, below};
use crate::shell::Shell;

pub(super) fn render(panel: &Panel, content: &Content, cx: &mut Context<Panel>) -> AnyElement {
    let add = |id: &'static str, icon: IconName, label: &'static str| {
        Button::new(id).small().outline().icon(icon).label(label)
    };
    let may = &content.may;
    let child = (may.create && content.level >= 0).then(|| {
        add("add-child", IconName::Plus, "Child item")
            .on_click(cx.listener(|this, _, window, cx| this.start_child(window, cx)))
    });
    let link = may.link.then(|| {
        add("add-link", IconName::Link, "Link").on_click(cx.listener(|this, _, window, cx| {
            this.menu_here(&this.add_at.clone(), Shell::choose_link, window, cx);
        }))
    });
    let web = may.link.then(|| {
        add("add-web-link", IconName::Globe, "Web link").on_click(cx.listener(
            |this, _, window, cx| {
                let open =
                    |shell: &mut Shell, item, window: &mut Window, cx: &mut Context<Shell>| {
                        shell.web_link(item, None, window, cx);
                    };
                this.menu_here(&this.add_at.clone(), open, window, cx);
            },
        ))
    });
    let page = (may.link && content.has_pages).then(|| {
        Button::new("add-page")
            .small()
            .outline()
            .icon(IconName::BookOpen)
            .tooltip("Link Confluence page")
            .accessibility_label("Link Confluence page")
            .on_click(cx.listener(|this, _, window, cx| {
                this.menu_here(&this.add_at.clone(), Shell::choose_page, window, cx);
            }))
    });
    // Without a word, because all of them fit on one line then.
    let file = may.attach.then(|| {
        Button::new("add-attachment")
            .small()
            .outline()
            .icon(IconName::Paperclip)
            .tooltip("Add attachment")
            .accessibility_label("Add attachment")
            .on_click(cx.listener(|this, _, _, cx| this.choose_files(cx)))
    });
    let place = panel.add_at.clone();
    h_flex()
        .flex_wrap()
        .gap_2()
        .on_prepaint(move |bounds, _, _| place.set(bounds))
        .children(child)
        .children(link)
        .children(web)
        .children(page)
        .children(file)
        .into_any_element()
}

impl Panel {
    /// Has the shell do something about the open work item. What opens is below this place.
    pub(super) fn menu_here(
        &self,
        place: &Cell<Bounds<Pixels>>,
        act: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.item() else { return };
        let (shell, at) = (self.shell.clone(), below(place));
        // The shell reads the panel again.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.choose_at(at, act, item, window, cx));
        });
    }
}
