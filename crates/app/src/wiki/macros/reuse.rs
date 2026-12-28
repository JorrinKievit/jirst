//! What a page shows of another one: an excerpt, or the whole text.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, Context, Role,
    base::TestSupportExt,
    component::{ActiveTheme, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::macros::{CUT, Reused},
};

use super::MacroView;
use crate::theme::ActiveRoles;

/// The words, as a link to that page.
fn link(it: &Reused, before: &str) -> Block {
    let title = match it.title.trim() {
        "" => "Untitled",
        title => title,
    };
    let text = |text: &str, link: Option<String>| Inline::Text {
        text: text.into(),
        marks: Marks {
            link,
            ..Marks::default()
        },
    };
    let address = Some(it.address.clone()).filter(|it| !it.is_empty());
    Block::paragraph(vec![text(before, None), text(title, address)])
}

impl MacroView {
    pub(super) fn draw_reused(
        &self,
        it: &Arc<Reused>,
        blocks: &Rc<[Block]>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        // Who took the title away doesn't want to see it. A screen reader still says it.
        let source = (it.framed || !it.is_excerpt).then(|| {
            let before = if it.is_excerpt { "" } else { "From " };
            div()
                .text_xs()
                .text_color(roles.text_muted)
                .child(self.text("reused-from", [link(it, before)].into()))
        });
        let body = match blocks.is_empty() {
            true => self.note("reused-empty", it.empty.clone(), cx),
            false => self.text("reused", blocks.clone()).into_any_element(),
        };
        v_flex()
            .id("macro-reused")
            .role(Role::Group)
            .aria_label(it.name())
            .test_support()
            .w_full()
            .min_w_0()
            .gap_1()
            .when(it.framed, |frame| {
                frame
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(roles.line)
            })
            .children(source)
            .child(body)
            .children(it.is_cut.then(|| self.note("reused-cut", CUT, cx)))
            .into_any_element()
    }
}
