//! A smart link as a card. As an embed, a page is drawn by `reuse.rs`.

use gpui_kit::{
    AnyElement, Context, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::{
        Life,
        macros::{LinkTo, Linked},
    },
};

use super::MacroView;
use crate::{
    panel::date_text, shell::LocalCopy, theme::ActiveRoles, wiki::drafts::untitled,
    wiki::links::look_of,
};

/// What a work item is and who does it: "Task, Kim". `None` when it isn't in the copy.
pub fn about_item(copy: &LocalCopy, key: &str) -> Option<SharedString> {
    let store = copy.store.borrow();
    let item = store.as_ref()?.work_item(key).ok()??;
    let kind = item.fields["issuetype"]["name"].as_str();
    let who = item.fields["assignee"]["displayName"].as_str();
    let kind = kind.unwrap_or("Work item");
    Some(format!("{kind}, {}", who.unwrap_or("unassigned")).into())
}

impl MacroView {
    pub(super) fn draw_link(
        &self,
        it: &Linked,
        item: Option<&SharedString>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let titled = |title: &str| Inline::Text {
            text: title.into(),
            marks: Marks {
                link: Some(it.url.clone()),
                ..Marks::default()
            },
        };
        let mut start = None;
        let (icon, title, about) = match &it.to {
            LinkTo::Content {
                kind,
                live,
                status,
                title,
                space,
                by,
                at,
                start: words,
            } => {
                let (icon, name) = look_of(*kind, *live);
                start = Some(words.clone()).filter(|it| !it.is_empty());
                let status = match status {
                    Life::Current => None,
                    Life::Archived => Some("archived".to_string()),
                    Life::Trashed => Some("in the trash".into()),
                    Life::Draft => Some("draft".into()),
                };
                let by = by.as_ref().and_then(|it| it.name.as_ref());
                let changed = at.map(|at| match by {
                    Some(by) => format!("changed on {} by {by}", date_text(at)),
                    None => format!("changed on {}", date_text(at)),
                });
                let parts = [Some(name.to_string()), status, space.clone(), changed];
                let about = parts.into_iter().flatten().collect::<Vec<_>>().join(", ");
                (icon, titled(&untitled(title)), about)
            }
            LinkTo::Space(name) => (IconName::Folder, titled(name), "Space".into()),
            LinkTo::Blog(name) => (
                IconName::Newspaper,
                titled(&format!("Blog of {name}")),
                "Blog".into(),
            ),
            LinkTo::Person(name) => (IconName::CircleUser, titled(name), "Person".into()),
            // The text shows its key, name and status in the place of the address.
            LinkTo::Item(_) => (
                IconName::SquareCheck,
                Inline::Link {
                    url: it.url.clone(),
                },
                item.map_or(LinkTo::MISSING.into(), |it| it.to_string()),
            ),
            LinkTo::Missing => (
                IconName::Link,
                titled("Open this link"),
                LinkTo::MISSING.into(),
            ),
        };
        let label = match &it.to {
            LinkTo::Content { title, .. } => format!("{}, {about}", untitled(title)),
            LinkTo::Space(name) => format!("{name}, {about}"),
            LinkTo::Blog(name) => format!("Blog of {name}"),
            LinkTo::Person(name) => format!("{name}, {about}"),
            LinkTo::Item(key) => format!("{key}, {about}"),
            LinkTo::Missing => about.clone(),
        };
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(self.text("card-title", [Block::paragraph(vec![title])].into()))
            .child(div().text_xs().text_color(roles.text_muted).child(about))
            .children(start.map(|it| div().text_sm().line_clamp(2).child(it)));
        h_flex()
            .id("macro-link")
            .role(Role::Group)
            .aria_label(label)
            .test_support()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .child(
                Icon::new(icon)
                    .size_4()
                    .mt_0p5()
                    .flex_shrink_0()
                    .text_color(roles.text_muted),
            )
            .child(words)
            .into_any_element()
    }
}
