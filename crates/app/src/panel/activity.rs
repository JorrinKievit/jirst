//! What happened on the work item. Only its comments for now.

use gpui_kit::{AnyElement, Context};

use super::{Content, Open, Panel};

pub(super) fn render(
    panel: &Panel,
    open: &Open,
    content: &Content,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    panel.comments(open, content, cx)
}
