//! The introduction: a text that someone wrote.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, IntoElement, Window,
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    adf::{self, Block},
    dashboards::Filled,
};

use super::{Around, Follow, GadgetView, press};
use crate::{
    dashboards::gadget::GadgetFrame,
    panel::rich_text::{self, RichText},
    theme::ActiveRoles,
};

#[derive(Default)]
pub struct Text {
    /// Read once per version.
    blocks: Option<(u64, Rc<[Block]>)>,
}

impl GadgetView for Text {
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Text { document, left_out } = filled else {
            return div().into_any_element();
        };
        let blocks = match &self.blocks {
            Some((version, blocks)) if *version == around.version => blocks.clone(),
            _ => {
                let blocks: Rc<[Block]> = adf::read(document).into();
                self.blocks = Some((around.version, blocks.clone()));
                blocks
            }
        };
        let shell = around.shell.clone();
        let open = rich_text::Around {
            open: Rc::new(move |to, window, cx| {
                if let rich_text::Open::Link(url) = to {
                    let _ = shell.update(cx, |shell, cx| shell.follow_link(url, window, cx));
                }
            }),
            ..rich_text::Around::default()
        };
        let left_out = left_out.then(|| {
            let to = press(around, |shell, _, cx| shell.dashboard_in_browser(cx));
            let show = Button::new("show-in-jira")
                .link()
                .xsmall()
                .label("Show it in Jira")
                .on_click(to);
            h_flex()
                .gap_1p5()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(Icon::new(IconName::Info).size_3().flex_shrink_0())
                .child("Part of this can't be shown here.")
                .child(Follow::new("show-in-jira", show, around))
        });
        let text =
            (!blocks.is_empty()).then(|| RichText::new("introduction", blocks, Rc::new(open)));
        v_flex()
            .gap_3()
            .children(text)
            .children(left_out)
            .into_any_element()
    }
}
