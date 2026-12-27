//! "Related pages" below the text of a page, and the setting to turn it off.

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, SharedString, Task, Window,
    base::TestSupportExt,
    component::{button::Button, switch::Switch, v_flex},
    div,
    prelude::*,
};
use jirst_core::wiki::related::{Related, related};

use super::{
    header,
    links::look_of,
    page::PageView,
    rows::{EDGE, Rows, row_with},
};
use crate::{settings::Settings, shell::LocalCopy, theme::ActiveRoles, ui};

/// The setting that turns it off, for all of Confluence.
const OFF: &str = "app.confluence.related_off";

fn is_on(copy: &LocalCopy) -> bool {
    let store = copy.store.borrow();
    let off = store.as_ref().and_then(|it| it.setting(OFF).ok().flatten());
    off.as_deref() != Some("true")
}

/// What a page has of it.
#[derive(Default)]
pub struct Shown {
    all: Vec<Related>,
    rows: Rows,
    _finding: Option<Task<()>>,
}

#[cfg(test)]
impl Shown {
    pub fn count(&self) -> usize {
        self.all.len()
    }

    pub fn first(&self) -> Option<gpui_kit::FocusHandle> {
        self.rows.focus(0).cloned()
    }
}

impl PageView {
    /// Works it out on another thread. What shows stays until then.
    pub(super) fn find_related(&mut self, cx: &mut Context<Self>) {
        if !is_on(&self.jira) {
            return self.set_related(Vec::new(), cx);
        }
        let (id, site) = (self.id, self.site.clone());
        let finding = self
            .copy
            .read_soon(move |store| related(store, &site, id), cx);
        self.related._finding = Some(cx.spawn(async move |this, cx| {
            // Without an answer there is nothing to add to the page.
            if let Ok(Some(all)) = finding.await {
                let _ = this.update(cx, |this, cx| this.set_related(all, cx));
            }
        }));
    }

    pub(super) fn set_related(&mut self, all: Vec<Related>, cx: &mut Context<Self>) {
        self.related._finding = None;
        let gone = self
            .related
            .rows
            .fit(all.iter().map(|it| it.content.id.to_string().into()), cx);
        self.lost.extend(gone);
        self.related.all = all;
        cx.notify();
    }

    /// Nothing stays of what this person may not see any more. What is on its way can have it too.
    pub(super) fn drop_related(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        let is_finding = self.related._finding.is_some();
        if is_finding
            || self
                .related
                .all
                .iter()
                .any(|it| ids.contains(&it.content.id))
        {
            let mut all = std::mem::take(&mut self.related.all);
            all.retain(|it| !ids.contains(&it.content.id));
            self.set_related(all, cx);
            self.find_related(cx);
        }
    }
}

/// Below the text and the labels.
pub fn list(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let all = &page.related.all;
    if all.is_empty() || !page.has_words(cx) {
        return None;
    }
    let lines = all.iter().enumerate().map(|(at, it)| {
        let id = it.content.id;
        let (icon, kind) = look_of(it.content.kind, it.content.live);
        let title = SharedString::from(it.content.title.clone());
        let why = SharedString::from(it.why.to_string());
        let kind = format!("{}. {why}", kind.to_lowercase());
        let below = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(why)
            .into_any_element();
        let button = Button::new(("related", id));
        let button = row_with(button, icon, title, &kind, Some(below));
        let button = page.related.rows.button(at, button);
        header::to_content(button, id, page, cx).w_full()
    });
    let list = v_flex()
        .id("related-pages")
        .role(Role::List)
        .aria_label("Related pages")
        .test_support()
        .key_context(crate::shortcuts::LIST)
        .on_key_down(cx.listener(|page, event, window, cx| {
            if page.related.rows.press(event, window, cx) {
                cx.notify();
            }
        }))
        .pb_12()
        .gap_1()
        .child(ui::section("Related pages", cx))
        .child(v_flex().mx(-EDGE).gap_1().children(lines));
    Some(list.into_any_element())
}

impl Settings {
    pub(super) fn related_switch(
        &self,
        copy: &LocalCopy,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        Switch::new("related-pages-on")
            .label("Show related pages below a page")
            .checked(is_on(copy))
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                let off = (!is_on).to_string();
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.set(OFF, &off, cx);
                    for page in shell.wiki_pages() {
                        // It asks the main window, which is busy with this.
                        cx.defer(move |cx| page.update(cx, |page, cx| page.find_related(cx)));
                    }
                });
            }))
    }
}
