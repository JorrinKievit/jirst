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
    px,
};
use jirst_core::{
    adf::{self, Block},
    dashboards::Filled,
};

use super::{Around, Follow, GadgetSize, GadgetView, nothing, press, rows_that_fit};
use crate::{
    dashboards::gadget::GadgetFrame,
    panel::rich_text::{self, RichText},
    theme::ActiveRoles,
    wiki::{
        links::{How, Link, with_shell},
        page::Where,
    },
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
                if let Some(link) = Link::of(to, Where::Main) {
                    with_shell(
                        &shell,
                        move |shell, window, cx| shell.follow_link(&link, How::Here, window, cx),
                        window,
                        cx,
                    );
                }
            }),
            ..rich_text::Around::default()
        };
        const LEFT_OUT: &str = "Part of this can't be shown here.";
        let has_all = !*left_out;
        let left_out = left_out.then(|| {
            let to = press(around, |shell, _, cx| shell.dashboard_in_browser(cx));
            let show = Button::new("show-in-jira")
                .link()
                .xsmall()
                .label("Open in browser")
                .on_click(to);
            h_flex()
                .gap_1p5()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(Icon::new(IconName::Info).size_3().flex_shrink_0())
                .child(LEFT_OUT)
                .child(Follow::new("show-in-jira", show, around))
        });
        let open = Rc::new(open);
        if around.size == GadgetSize::Wallboard {
            // Block by block, so what doesn't fit is left out as a whole.
            let each = blocks.iter().enumerate().map(|(at, block)| {
                let one: Rc<[Block]> = vec![block.clone()].into();
                let id = ("introduction", at);
                RichText::new(id, one, open.clone()).into_any_element()
            });
            let rows = rows_that_fit(each.collect(), px(8.), around);
            let rows = div().flex_1().min_h_0().child(rows);
            // Apart, or it would be the first to go when there is little room.
            let left_out = (!has_all).then(|| nothing(LEFT_OUT, cx));
            let all = v_flex().size_full().child(rows).children(left_out);
            return all.into_any_element();
        }
        let text = (!blocks.is_empty()).then(|| RichText::new("introduction", blocks, open));
        v_flex()
            .gap_3()
            .children(text)
            .children(left_out)
            .into_any_element()
    }
}
