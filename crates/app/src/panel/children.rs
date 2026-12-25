//! The child items, with how many are done.

use gpui_kit::{
    AnyElement, Context, IntoElement,
    component::{h_flex, progress::Progress, v_flex},
    prelude::*,
};
use jirst_core::facts::Facts;

use super::{Open, Panel, ROWS, more, part, related::Row};
use crate::{board::card::is_done, ui::section};

pub(super) fn render(panel: &Panel, open: &Open, cx: &mut Context<Panel>) -> Option<AnyElement> {
    let (rows, done, total) = {
        let (index, names) = panel.facts(cx)?;
        let all = index.children(open.view.id).iter();
        let all: Vec<&Facts> = all.filter_map(|id| index.item(*id)).collect();
        let done = all.iter().filter(|item| is_done(item, names)).count();
        let shown = all.iter().take(open.view.children);
        let rows: Vec<Row> = shown.map(|item| Row::of(item, names)).collect();
        (rows, done, all.len())
    };
    if total == 0 {
        return None;
    }
    let count = format!("{done} of {total} done");
    let bar = Progress::new("children-done")
        .value(done as f32 / total as f32 * 100.)
        .accessibility_label(count.clone());
    let left = total - rows.len();
    let rows = rows.into_iter().map(|row| panel.row(row, true, cx));
    let rows: Vec<_> = rows.collect();
    let more = (left > 0).then(|| {
        let more = more("more-children", format!("Show {} more", left.min(ROWS)));
        h_flex().child(more.on_click(cx.listener(|this, _, _, cx| {
            if let Some(open) = &mut this.open {
                open.view.children += ROWS;
            }
            cx.notify();
        })))
    });
    let count = section(count, cx).into_any_element();
    let children = part("Child items", Some(count), cx)
        .child(bar)
        .child(v_flex().pt_1().mx_neg_2().children(rows))
        .children(more);
    Some(children.into_any_element())
}
