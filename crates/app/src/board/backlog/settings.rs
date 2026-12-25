//! "View settings" of the backlog. The board keeps its own.

use gpui_kit::{
    AnyElement, Context, IntoElement,
    component::{Icon, IconName, Sizable, button::Button, checkbox::Checkbox, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    backlog::{RowField, SidePanel},
    board::{BoardView, MOST_FIELDS},
};

use super::BoardArea;
use crate::{
    board::{filters::Field, flip},
    theme::ActiveRoles,
    ui::section,
};

/// What a row shows until someone hides it, with a name for a test to find it.
const FIELDS: [(&str, &str, RowField); 9] = [
    ("show-type", "Work type", RowField::WorkType),
    ("show-key", "Key", RowField::Key),
    ("show-version", "Version", RowField::Version),
    ("show-epic", "Parent", RowField::Epic),
    ("show-status", "Status", RowField::Status),
    ("show-priority", "Priority", RowField::Priority),
    ("show-assignee", "Assignee", RowField::Assignee),
    ("show-row-estimate", "Estimate", RowField::Estimate),
    ("show-due", "Due date", RowField::DueDate),
];

impl BoardArea {
    pub(in crate::board) fn backlog_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let (view, page, names) = (
            &open.view,
            open.backlog.page.as_ref()?,
            self.names.as_ref()?,
        );
        let first = self.panel.as_ref().map(|panel| panel.first.clone());
        let compact = Checkbox::new("compact")
            .label("Compact")
            .checked(view.backlog.compact)
            .when_some(first, |it, first| it.track_focus(&first))
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                this.change_view(|view| view.backlog.compact = on, cx);
            }));
        let sides = [
            ("show-epics", "Show epics", SidePanel::Epics),
            ("show-versions", "Show versions", SidePanel::Versions),
        ];
        let sides = sides.map(|(id, label, side)| {
            Checkbox::new(id)
                .label(label)
                .checked(view.backlog.panel == Some(side))
                .on_change(cx.listener(move |this, _: &bool, window, cx| {
                    this.toggle_side(side, window, cx);
                }))
        });
        let fields = FIELDS.into_iter().map(|(id, label, field)| {
            let is_on = !view.backlog.hidden.contains(&field);
            Checkbox::new(id)
                .label(label)
                .checked(is_on)
                .on_change(cx.listener(move |this, _: &bool, _, cx| {
                    this.change_view(|view| flip(&mut view.backlog.hidden, field), cx);
                }))
        });
        let fields: Vec<_> = fields.collect();
        let chosen: Vec<_> = view
            .backlog
            .fields
            .iter()
            .map(|id| names.field_name(id))
            .collect();
        let text = match chosen.is_empty() {
            true => "None".to_string(),
            false => chosen.join(", "),
        };
        let button = Button::new("show-fields")
            .w_full()
            .accessibility_label(format!("Show more fields: {text}"))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall());
        let hint = format!("Up to {MOST_FIELDS}, from what these work items have.");
        let hint = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(hint);
        let more = v_flex()
            .gap_1()
            .child(section("Show more fields", cx))
            .child(hint)
            .child(self.menu(Field::OnRows, button, cx));
        let queries = open.settings.iter().flat_map(|it| &it.custom_filters);
        let queries = queries.map(|filter| {
            let id = filter.id;
            Checkbox::new(("custom-filter", id))
                .label(filter.name.clone())
                .checked(view.filters.custom.contains(&id))
                .on_change(cx.listener(move |this, _: &bool, _, cx| {
                    this.change_view(|view| flip(&mut view.filters.custom, id), cx);
                }))
        });
        let queries: Vec<_> = queries.collect();
        let rows = page.lists.iter().flat_map(|list| &list.rows);
        let parents: Vec<u64> = rows
            .filter(|it| !it.subtasks.is_empty())
            .map(|it| it.id)
            .collect();
        let subtasks = (!parents.is_empty()).then(|| {
            let expand = Button::new("expand-subtasks")
                .small()
                .label("Expand all")
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Also those that a filter hides now stay open.
                    let open = |view: &mut BoardView| {
                        let all = &mut view.backlog.open_parents;
                        all.extend(&parents);
                        all.sort_unstable();
                        all.dedup();
                    };
                    this.change_view(open, cx);
                }));
            let collapse = Button::new("collapse-subtasks")
                .small()
                .label("Collapse all")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_view(|view| view.backlog.open_parents.clear(), cx);
                }));
            v_flex()
                .gap_1p5()
                .child(section("Sub-tasks", cx))
                .child(h_flex().gap_2().child(expand).child(collapse))
        });
        let content = v_flex()
            .px_4()
            .pb_4()
            .gap_4()
            .child(compact)
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section("Next to the backlog", cx))
                    .child(v_flex().gap_2().children(sides)),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(section("Show on rows", cx))
                    .child(v_flex().gap_2().children(fields)),
            )
            .child(more)
            .children(subtasks)
            .when(!queries.is_empty(), |it| {
                it.child(
                    v_flex()
                        .gap_1p5()
                        .child(section("Custom filters", cx))
                        .child(v_flex().gap_2().children(queries)),
                )
            });
        Some(content.into_any_element())
    }
}
