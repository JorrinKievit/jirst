//! Tables of contents.

use gpui_kit::{
    AnyElement, Context, Role,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::macros::{Bullet, Contents, Heading, Place},
};

use super::{MacroView, Part};
use crate::{panel::rich_text::marker, theme::ActiveRoles};

/// How far each level goes to the right when nobody chose that.
const INDENT: f32 = 20.;

/// What stands in front of a heading that is the how manieth of its level.
fn bullet(bullet: Bullet, count: usize, depth: usize) -> String {
    // `marker` has another kind for each level.
    let numbered = |level| marker(Some(1), count - 1, level);
    match bullet {
        Bullet::None => String::new(),
        Bullet::Mixed => marker(None, 0, depth - 1),
        Bullet::Disc => marker(None, 0, 0),
        Bullet::Circle => marker(None, 0, 1),
        Bullet::Square => marker(None, 0, 2),
        Bullet::Numbers => numbered(0),
        Bullet::Letters => numbered(1),
        Bullet::SmallRoman => numbered(2),
        Bullet::Roman => numbered(2).to_uppercase(),
    }
}

/// The how manieth each heading is among those next to it.
pub(super) fn counts(depths: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut open: Vec<usize> = Vec::new();
    let mut all = Vec::new();
    for depth in depths {
        open.resize(depth, 0);
        if let Some(count) = open.last_mut() {
            *count += 1;
            all.push(*count);
        }
    }
    all
}

impl MacroView {
    /// Goes to the heading as any link in the text does.
    fn to_heading(&self, heading: &Heading, cx: &Context<Self>) -> Inline {
        let link = self.works.read(cx).here.clone().map(|mut url| {
            url.set_fragment(Some(&heading.name.replace('%', "%25")));
            url.to_string()
        });
        let number = heading.number.as_ref();
        Inline::Text {
            text: match number {
                Some(number) => format!("{number} {}", heading.words),
                None => heading.words.clone(),
            },
            marks: Marks {
                link,
                ..Marks::default()
            },
        }
    }

    pub(super) fn draw_contents(&self, it: &Contents, cx: &mut Context<Self>) -> AnyElement {
        let is_shown = match (self.part, it.zone.as_ref().map(|it| it.0)) {
            (Part::Above, Some(place)) => place != Place::Bottom,
            (Part::Below, Some(place)) => place != Place::Top,
            _ => true,
        };
        if !is_shown {
            return div().into_any_element();
        }
        if it.headings.is_empty() {
            return self.note("nothing", "There are no headings.", cx);
        }
        let count = it.headings.len();
        let all = v_flex()
            .id("contents")
            .role(Role::List)
            .aria_label(match count {
                1 => "Table of contents, 1 item".into(),
                _ => format!("Table of contents, {count} items"),
            })
            .test_support()
            .text_sm();
        if let Some(flat) = &it.flat {
            let words = |text: &str| Inline::Text {
                text: text.into(),
                marks: Marks::default(),
            };
            let mut line = vec![words(&flat.before)];
            for (at, heading) in it.headings.iter().enumerate() {
                if at > 0 {
                    line.push(words(&flat.between));
                }
                line.push(self.to_heading(heading, cx));
            }
            line.push(words(&flat.after));
            line.retain(|it| !matches!(it, Inline::Text { text, .. } if text.is_empty()));
            let line = Block::paragraph(line);
            return all
                .child(self.text("contents-line", [line].into()))
                .into_any_element();
        }
        let muted = cx.roles().text_muted;
        let counts = counts(it.headings.iter().map(|it| it.depth));
        let step = it.indent.unwrap_or(INDENT);
        // With an own indent the first level goes to the right too.
        let first = usize::from(it.indent.is_none());
        let lines = it.headings.iter().zip(counts).enumerate();
        let lines = lines.map(|(at, (heading, count))| {
            let mark = bullet(it.bullet, count, heading.depth);
            // Deeper than this there is no room left for the words.
            let depth = (heading.depth - first).min(8);
            let link = Block::paragraph(vec![self.to_heading(heading, cx)]);
            h_flex()
                .id(("contents-item", at))
                .items_start()
                .pl(px(depth as f32 * step))
                .when(!mark.is_empty(), |line| {
                    let mark = div()
                        .min_w(px(20.))
                        .pr_1p5()
                        .flex_shrink_0()
                        .text_right()
                        .text_color(muted)
                        .child(mark);
                    line.child(mark)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.text(("heading", at), [link].into())),
                )
        });
        all.children(lines.collect::<Vec<_>>()).into_any_element()
    }
}
