//! What stands below the columns of the table: how many there are, and what they add up to.

use gpui_kit::{
    AnyElement, Context, IntoElement, Role, SharedString, WeakEntity,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::databases::{Field, SumKind};

use super::{DatabaseView, table::FIXED};
use crate::{
    theme::{ActiveRoles, seen, unseen},
    ui::Hint,
};

/// The words of Confluence.
pub fn called(kind: SumKind) -> &'static str {
    match kind {
        SumKind::Count => "Count values",
        SumKind::Unique => "Count unique values",
        SumKind::Empty => "Count empty",
        SumKind::PercentEmpty => "Percent empty",
        SumKind::Sum => "Sum",
        SumKind::Average => "Average",
        SumKind::Smallest => "Min",
        SumKind::Largest => "Max",
    }
}

/// The same below a column, where there is little room and the number matters more.
fn in_short(kind: SumKind) -> &'static str {
    match kind {
        SumKind::Count => "Count",
        SumKind::Unique => "Unique",
        SumKind::Empty | SumKind::PercentEmpty => "Empty",
        kind => called(kind),
    }
}

/// The choices for one field.
pub fn menu(
    menu: PopupMenu,
    owner: &WeakEntity<DatabaseView>,
    field: &Field,
    now: Option<SumKind>,
) -> PopupMenu {
    let all = SumKind::all(&field.kind).iter().copied().map(Some);
    let line = |kind: Option<SumKind>| {
        let (owner, id) = (owner.clone(), field.id.clone());
        PopupMenuItem::new(kind.map_or("None", called))
            .checked(kind == now)
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |it, cx| {
                    it.change_view(
                        |view| match kind {
                            Some(kind) => _ = view.sums.insert(id.clone(), kind),
                            None => _ = view.sums.remove(&id),
                        },
                        cx,
                    );
                });
            })
    };
    match SumKind::all(&field.kind).is_empty() {
        true => menu.label("Confluence doesn't give what is in this field"),
        false => all.chain([None]).fold(menu, |menu, it| menu.item(line(it))),
    }
}

impl DatabaseView {
    /// What stands below a column. `None` when nothing is chosen for it.
    pub(super) fn sum_text(&self, field: &Field) -> Option<(SumKind, String)> {
        let kind = *self.view.sums.get(&field.id)?;
        let total = self.data.shown.sums.get(&field.id)?;
        // Of nothing there is no average.
        let text = total.text(kind, field).unwrap_or_else(|| "None".into());
        Some((kind, text.to_string()))
    }

    /// Follows the columns, also when someone scrolls them.
    pub(super) fn sums_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let table = self.table.read(cx);
        let across = table.horizontal_scroll_handle.offset().x;
        let fields = &self.data.shown.fields;
        let cell = |at: usize, field: &Field| {
            let width = table.col_width(at + 1).unwrap_or(px(0.));
            let sum = self.sum_text(field);
            let has_sum = sum.is_some();
            let whole = sum
                .as_ref()
                .map(|(kind, text)| format!("{} {text}", called(*kind)));
            let label = sum.map(|(kind, text)| format!("{} {text}", in_short(kind)));
            let label = SharedString::from(label.unwrap_or_else(|| "Calculate".into()));
            let said = match &whole {
                Some(whole) => format!("{}: {whole}", field.name),
                None => format!("Calculate {}", field.name),
            };
            let (owner, of) = (cx.weak_entity(), field.clone());
            let now = self.view.sums.get(&field.id).copied();
            let button = Button::new(SharedString::from(format!("sum-{}", field.id)))
                .ghost()
                .xsmall()
                .max_w_full()
                // The menu of the column has it for the keyboard.
                .tab_stop(false)
                .accessibility_label(said)
                .child(div().min_w_0().truncate().child(label))
                .hint(whole.unwrap_or_default())
                .dropdown_menu(move |it, _, _| menu(it, &owner, &of, now));
            div()
                .flex_shrink_0()
                .w(width)
                .px_1()
                .when(!has_sum, |it| unseen(it).group_hover("sums", seen))
                .child(button)
        };
        let cells = fields.iter().enumerate().map(|(at, it)| cell(at, it));
        let mut cells = cells.collect::<Vec<_>>().into_iter();
        let first: Vec<_> = cells.by_ref().take(FIXED - 1).collect();
        let numbers = table.col_width(0).unwrap_or(px(0.));
        let rest = h_flex().absolute().left(across).top_0().bottom_0();
        h_flex()
            .id("sums")
            .group("sums")
            .role(Role::Row)
            .aria_label("Calculations")
            .test_support()
            .flex_shrink_0()
            .h_8()
            .w_full()
            .border_t_1()
            .border_color(cx.roles().line)
            .text_xs()
            .child(div().flex_shrink_0().w(numbers))
            .children(first)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(rest.children(cells)),
            )
            .into_any_element()
    }
}
