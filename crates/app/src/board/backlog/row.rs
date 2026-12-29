//! One row: what it shows, and what can be changed in its place.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, MouseButton, Pixels, Point, Role, SharedString, Subscription, Window, anchored,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        link::Link,
    },
    deferred, div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{RowField, SidePanel},
    facts::{Fact, Facts},
};

use super::{BoardArea, BoardEvent, drag::RowInHand};
use crate::{
    board::{
        card::{colour_of, is_done, link_to, shown_key, summary, work_type},
        create::Spot,
        face,
    },
    fields::{FieldEditor, FieldEvent},
    panel::day_text,
    theme::{ActiveRoles, left_behind},
    ui::{EpicLozenge, Lozenge, Priority, StatusCategory, WorkType, name, person},
    window_tabs::opens::*,
};

/// From these widths a row has room for more than its summary, status and assignee.
const MIDDLE: f32 = 560.;
const FOR_EPIC: f32 = 700.;
/// Beside the epics, where the one of each row says the most.
const FOR_EPIC_BESIDE: f32 = 640.;
/// With less than this only the summary, a short status and the assignee stay.
const TIGHT: f32 = 500.;
const WIDE: f32 = 800.;

/// The room beside the rows.
const EDGE: Pixels = px(16.);
/// How high a field to type in is.
const INPUT: Pixels = px(32.);

/// The editor of a field, over its place in a row.
pub struct Editing {
    pub item: u64,
    editor: Entity<FieldEditor>,
    /// Of the value of a card, in the window.
    at: Point<Pixels>,
    /// From the left of the page. How far down it is, follows from the row.
    pub(super) left: Pixels,
    /// The middle of the row, from the top of what is in view.
    middle: Cell<f32>,
    pub(super) width: Pixels,
    back: Option<FocusHandle>,
    _listening: Subscription,
}

/// Room for a value that has the same place in every row.
fn column(width: f32) -> Div {
    div()
        .min_w(px(width))
        .flex_shrink_0()
        .flex()
        .justify_center()
}

impl BoardArea {
    /// Shows the editor of a field where its value was: that place in the window, and what gets the
    /// keyboard back.
    pub fn edit_over(
        &mut self,
        item: u64,
        field: &str,
        editor: Entity<FieldEditor>,
        (at, back): (Bounds<Pixels>, Option<FocusHandle>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listening = cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
            if matches!(event, FieldEvent::Changed) {
                return;
            }
            let Some(done) = this.editing_row.take_if(|it| it.editor == *editor) else {
                return;
            };
            if matches!(event, FieldEvent::Save(_))
                && let Some(change) = editor.read(cx).change(cx)
            {
                cx.emit(BoardEvent::Edited {
                    item: done.item,
                    change,
                });
            }
            if editor.focus_handle(cx).contains_focused(window, cx) {
                done.back.as_ref().unwrap_or(&this.focus).focus(window, cx);
            }
            cx.notify();
        });
        let Some(open) = &self.open else { return };
        let view = open.backlog.scroll.bounds();
        // An estimate is a small number, and the values beside it stay in sight.
        let is_estimate = self.page().and_then(|it| it.estimate.as_deref()) == Some(field);
        let least = match is_estimate {
            true if field.starts_with("time") => px(88.),
            true => px(48.),
            false => px(240.),
        };
        // Over the middle of the value.
        let left = match is_estimate {
            true => at.center().x - least / 2.,
            false => at.left(),
        };
        self.editing_row = Some(Editing {
            item,
            editor,
            at: at.origin,
            left: left - view.left(),
            middle: Cell::new(f32::from(at.center().y - view.top())),
            width: match self.is_backlog {
                true => at.size.width.max(least).min(view.size.width - EDGE * 2.),
                false => least,
            },
            back,
            _listening: listening,
        });
        cx.notify();
    }

    pub(in crate::board) fn row_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (editing, open) = (self.editing_row.as_ref()?, self.open.as_ref()?);
        let editor = div()
            .id("row-editor")
            .w(editing.width)
            .occlude()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .child(editing.editor.clone())
            .test_support();
        if !self.is_backlog {
            let place = anchored().position(editing.at).snap_to_window();
            return Some(deferred(place.child(editor)).into_any_element());
        }
        let view = open.backlog.scroll.bounds();
        // Gone from the page or folded away, it stays where it was, because someone is typing in it.
        let shown = &open.backlog;
        if let Some(line) = shown.line_of(editing.item) {
            let middle = (shown.tops[line] + shown.tops[line + 1]) / 2.;
            editing.middle.set(middle - shown.scrolled());
        }
        let top = px(editing.middle.get()) - INPUT / 2.;
        let left = editing
            .left
            .min(view.size.width - EDGE - editing.width)
            .max(EDGE);
        Some(deferred(editor.absolute().left(left).top(top)).into_any_element())
    }

    /// A value that opens its editor. It is a button, and Tab stops only at those of the selected
    /// row.
    fn cell(
        &self,
        item: u64,
        field: SharedString,
        label: String,
        is_current: bool,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let drawn = place.clone();
        let id = SharedString::from(format!("edit-{field}-{item}"));
        let button = Button::new(id)
            .ghost()
            .small()
            .px_1()
            .max_w_full()
            .tab_stop(is_current)
            .tooltip(label.clone())
            .accessibility_label(label)
            .child(content)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(BoardEvent::EditInRow {
                    item,
                    field: field.to_string(),
                    at: place.get(),
                });
            }));
        div()
            .min_w_0()
            // The row would take this click too.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_prepaint(move |bounds, _, _| drawn.set(bounds))
            .child(button)
            .into_any_element()
    }

    fn click_row(&mut self, item: u64, click: &ClickEvent, cx: &mut Context<Self>) {
        self.click_card(item, click.modifiers(), cx);
    }

    /// A row of a list, or with `subtask` one of the sub-tasks below it.
    pub(in crate::board) fn backlog_row(
        &self,
        list_at: usize,
        row_at: usize,
        subtask: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let page = open.backlog.page.as_ref()?;
        let list = page.lists.get(list_at)?;
        let row = list.rows.get(row_at)?;
        let id = match subtask {
            Some(at) => *row.subtasks.get(at)?,
            None => row.id,
        };
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        // Gone from the index a moment before the page is worked out again.
        let facts: &Facts = index.item(id)?;
        let view = &open.view.backlog;
        let shows = |field: RowField| !view.hidden.contains(&field);
        let width = f32::from(open.backlog.scroll.bounds().size.width);
        // Before the first frame nobody knows it, and a wide one is most likely.
        let (is_middle, is_wide) = (width == 0. || width >= MIDDLE, width == 0. || width >= WIDE);
        let is_tight = width > 0. && width < TIGHT;
        let roles = cx.roles();
        let is_current = open.selection.last() == Some(id);
        let is_selected = open.selection.has(id);
        let has_ring = is_current && self.has_ring;
        let is_flagged = self.is_flagged(id);
        let kind = work_type(facts, names);
        let (key, summary) = (shown_key(&facts.key), summary(facts));
        let is_done = is_done(facts, names);
        let mut says = vec![kind.name().to_string(), format!("In {}", list.name)];

        let check = Checkbox::new(("select", id as usize))
            .checked(is_selected)
            .tab_stop(is_current)
            .accessibility_label(format!("Select {key}"))
            .on_change(cx.listener(move |this, _, _, cx| this.select_more(id, false, cx)));
        // Always there for who has selected one, and otherwise under the pointer.
        let check = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!is_selected && !has_ring, |it| {
                it.invisible().group_hover("row", |it| it.visible())
            })
            .child(check);
        let is_open = view.open_parents.contains(&row.id);
        let has_subtasks = subtask.is_none() && !row.subtasks.is_empty();
        let fold = has_subtasks.then(|| {
            let count = face::counted(row.subtasks.len() as u32, "sub-task", "sub-tasks");
            let (icon, label) = match is_open {
                true => (IconName::ChevronDown, format!("Hide {count}")),
                false => (IconName::ChevronRight, format!("Show {count}")),
            };
            says.push(count);
            Button::new(("subtasks", id as usize))
                .ghost()
                .xsmall()
                .icon(Icon::new(icon).text_color(roles.text_muted))
                .tab_stop(is_current)
                .tooltip(label.clone())
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_subtasks(id, cx)))
        });
        let fold = div()
            .size_5()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(fold);
        let link = Link::new("link")
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(roles.text_muted)
            .text_decoration_0()
            .when(is_done, |link| link.line_through())
            .when_some(link_to(&self.site, &facts.key), |link, href| {
                link.href(href)
            })
            .child(key.clone());
        let pencil = self.cell(
            id,
            "summary".into(),
            "Edit summary".into(),
            is_current,
            Icon::new(IconName::Pencil)
                .size_3()
                .text_color(roles.text_muted)
                .into_any_element(),
            cx,
        );
        let pencil = div().flex_shrink_0().child(pencil).when(!has_ring, |it| {
            it.invisible().group_hover("row", |it| it.visible())
        });

        let mut cells: Vec<AnyElement> = Vec::new();
        if subtask.is_none() && is_wide {
            for (at, (field, value)) in row.face.fields.iter().enumerate() {
                let text = format!("{field}: {}", face::text(value));
                says.push(text.clone());
                let text = SharedString::from(text);
                let cell = div()
                    .id(("field", at))
                    .max_w(px(160.))
                    .truncate()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(face::text(value))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                    });
                cells.push(cell.into_any_element());
            }
        }
        let versions: Vec<&str> = facts
            .items("fixVersions")
            .iter()
            .map(|it| &*it.name)
            .collect();
        if shows(RowField::Version) && !versions.is_empty() {
            let versions = versions.join(", ");
            says.push(format!("Version {versions}"));
            // Next to the versions, a drop on one has to show in the row.
            let is_beside = is_middle && view.panel == Some(SidePanel::Versions);
            if is_wide || is_beside {
                let cell = div().max_w(px(120.)).text_xs().text_color(roles.text_muted);
                cells.push(cell.child(name("version", versions)).into_any_element());
            }
        }
        let is_beside = width >= FOR_EPIC_BESIDE && view.panel == Some(SidePanel::Epics);
        let has_room = width == 0. || width >= FOR_EPIC;
        let most = px(if has_room { 140. } else { 80. });
        // The one above a sub-task is the row above it.
        if shows(RowField::Epic) && subtask.is_none() && (has_room || is_beside) {
            let parent = facts.first("parent");
            let title = parent.map(|parent| {
                let known = parent.id.parse().ok().and_then(|id| index.item(id));
                known.map_or_else(|| shown_key(&parent.name), crate::board::card::summary)
            });
            let label = match &title {
                Some(title) => format!("Parent: {title}"),
                None => "Add parent".into(),
            };
            says.extend(title.is_some().then(|| label.clone()));
            let above = parent.and_then(|it| index.item(it.id.parse().ok()?));
            let epic = above.filter(|it| work_type(it, names) == WorkType::Epic);
            let content = match title {
                Some(title) if epic.is_some() => {
                    let colour = epic.and_then(|epic| colour_of(epic, names));
                    let lozenge = EpicLozenge::new(title, colour);
                    h_flex().max_w(most).child(lozenge).into_any_element()
                }
                Some(title) => div()
                    .max_w(most)
                    .truncate()
                    .text_xs()
                    .text_color(roles.note)
                    .child(title)
                    .into_any_element(),
                None => Icon::new(IconName::Plus)
                    .size_3()
                    .text_color(roles.text_muted)
                    .into_any_element(),
            };
            let cell = self.cell(id, "parent".into(), label, is_current, content, cx);
            let is_empty = parent.is_none() && !has_ring;
            // Squeezed, a button cuts its text off in the middle of a letter.
            let cell = div().flex_shrink_0().child(cell).when(is_empty, |it| {
                it.invisible().group_hover("row", |it| it.visible())
            });
            cells.push(cell.into_any_element());
        }
        if let Some(Fact::Date(due)) = facts.get("duedate").filter(|_| shows(RowField::DueDate)) {
            let is_late = !is_done && *due < (self.clock)().date_naive();
            let text = day_text(*due);
            says.push(match is_late {
                true => format!("Due {text}, overdue"),
                false => format!("Due {text}"),
            });
            if is_wide {
                let due = h_flex().flex_shrink_0().gap_1().text_xs();
                let due = due.text_color(if is_late {
                    roles.danger
                } else {
                    roles.text_muted
                });
                let icon = is_late.then(|| Icon::new(IconName::TriangleAlert).size_3());
                cells.push(due.children(icon).child(text).into_any_element());
            }
        }
        if is_flagged {
            says.push("Flagged".into());
            let flag = Icon::new(IconName::Flag).size_4().flex_shrink_0();
            cells.push(flag.text_color(roles.warning).into_any_element());
        }
        if let Some(status) = facts.first("status").filter(|_| shows(RowField::Status)) {
            says.push(status.name.to_string());
            let category = StatusCategory::of(names.status_category(&status.id));
            let title = names
                .status_name(&status.id)
                .unwrap_or(&status.name)
                .to_string();
            let label = format!("Status: {title}");
            let most = px(if is_tight { 70. } else { 140. });
            let content = div().max_w(most).child(Lozenge::new(title, category));
            let content = content.into_any_element();
            let cell = self.cell(id, "status".into(), label, is_current, content, cx);
            cells.push(div().flex_shrink_0().child(cell).into_any_element());
        }
        if let Some(priority) = facts
            .first("priority")
            .filter(|_| shows(RowField::Priority))
            && let Some(level) = names.priority_level(&priority.id)
        {
            let label = format!("Priority: {}", priority.name);
            says.push(label.clone());
            if is_middle {
                let icon = Priority::ALL[level].icon(cx).size_4().into_any_element();
                let cell = self.cell(id, "priority".into(), label, is_current, icon, cx);
                cells.push(column(24.).child(cell).into_any_element());
            }
        } else if is_middle && shows(RowField::Priority) {
            cells.push(column(24.).into_any_element());
        }
        if let Some(field) = page
            .estimate
            .as_deref()
            .filter(|_| shows(RowField::Estimate) && !is_tight)
        {
            // The same for every row, so the values left of it are below each other.
            let width = if field.starts_with("time") { 64. } else { 36. };
            if subtask.is_some() {
                cells.push(column(width).into_any_element());
            } else {
                let estimate = match facts.get(field) {
                    Some(Fact::Number(number)) => Some(*number),
                    _ => None,
                };
                let short = match estimate {
                    Some(it) if field.starts_with("time") => super::list::amount(it, field),
                    Some(it) => it.to_string(),
                    None => "-".into(),
                };
                let label = match estimate {
                    Some(_) => format!("Estimate: {short}"),
                    None => "Add estimate".into(),
                };
                says.push(label.clone());
                let pill = div()
                    .min_w_5()
                    .px_1()
                    .rounded(cx.theme().radius_tokens().sm)
                    .when(estimate.is_some(), |pill| pill.bg(roles.sunken))
                    .text_xs()
                    .text_center()
                    .text_color(roles.text_muted)
                    .child(short);
                let field = field.to_string().into();
                let cell = self.cell(id, field, label, is_current, pill.into_any_element(), cx);
                cells.push(column(width).child(cell).into_any_element());
            }
        }
        if shows(RowField::Assignee) {
            let who = facts
                .first("assignee")
                .map(|it| SharedString::from(it.name.to_string()));
            let who_id = facts.first("assignee").map(|it| it.id.to_string());
            let label = format!("Assignee: {}", who.as_deref().unwrap_or("Unassigned"));
            says.push(label.clone());
            let icon = person(who, cx).of(who_id).into_any_element();
            cells.push(self.cell(id, "assignee".into(), label, is_current, icon, cx));
        }
        let mark = self.marks.get(&id).cloned().map(|mark| {
            says.push(mark.to_string());
            let icon = Icon::new(IconName::TriangleAlert)
                .size_4()
                .text_color(roles.warning);
            div()
                .id("mark")
                .flex_shrink_0()
                .child(icon)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(mark.clone()).build(window, cx)
                })
        });
        let has_menu = self.menu_of == Some(id);
        let more = Button::new(("row-menu", id as usize))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Ellipsis).text_color(roles.text_muted))
            .tab_stop(is_current)
            .tooltip("More actions")
            .accessibility_label(format!("More actions for {key}"))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(BoardEvent::Menu(id))));
        let more = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(
                !has_menu && !(is_current && window.last_input_was_keyboard()),
                |it| it.invisible().group_hover("row", |it| it.visible()),
            )
            .child(more);

        let area = cx.entity();
        let goes_along = subtask.is_none() && self.takes_row(list_at, row_at);
        let bounds = is_current.then(|| self.selected_bounds.clone());
        let background = match () {
            _ if is_selected || goes_along => roles.selected,
            _ if is_flagged => roles.flagged,
            _ => roles.raised,
        };
        let hovered = if is_flagged {
            roles.flagged_hover
        } else {
            roles.raised_hover
        };
        let content = h_flex()
            .id(("row", id as usize))
            .group("row")
            .role(Role::ListItem)
            .aria_label(format!("{key} {summary}"))
            .aria_description(says.join(", "))
            .aria_selected(is_selected)
            .when(is_current, |row| row.aria_active_descendant())
            .size_full()
            .px_2()
            .gap_1p5()
            .when(subtask.is_some(), |row| row.pl_8())
            .bg(background)
            .border_b_1()
            .border_color(roles.line)
            .relative()
            .when(!is_selected && !goes_along, |row| {
                row.when(has_menu, |row| row.bg(hovered))
                    .hover(|row| row.bg(hovered))
            })
            .child(check)
            .child(fold)
            .when(shows(RowField::WorkType), |row| {
                row.child(kind.icon(cx).size_4().flex_shrink_0())
            })
            .when(shows(RowField::Key) && !is_tight, |row| {
                row.child(div().id("key").flex_shrink_0().child(link))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(if is_tight { 40. } else { 80. }))
                    .gap_1()
                    .text_sm()
                    .child(div().min_w_0().child(name("summary", summary)))
                    .child(pencil),
            )
            .children(cells)
            .children(mark)
            .child(more)
            // Inside the row, because the next one covers what is outside.
            .when(has_ring, |row| {
                let ring = div().absolute().inset_0().border_2();
                row.child(ring.border_color(roles.accent_text))
            })
            .on_open(cx.listener(move |this, click, _, cx| this.click_row(id, click, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, _, _, cx| cx.emit(BoardEvent::Menu(id))),
            )
            .on_drag(RowInHand, move |_, grip, _, cx| {
                area.update(cx, |this, cx| this.lift_row(id, grip, cx))
            })
            .when(self.holds_row(id), left_behind)
            .when_some(bounds, |row, bounds| {
                row.on_prepaint(move |at, _, _| bounds.set(Some(at)))
            })
            .test_support();
        let plus = subtask
            .is_none()
            .then(|| self.plus_above(list_at, row.id, cx))
            .flatten();
        let row = div()
            .size_full()
            .relative()
            .px_4()
            .child(content)
            .children(plus);
        Some(row.into_any_element())
    }

    /// Between two rows: a "+" when the pointer rests there.
    fn plus_above(&self, list: usize, item: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = self.page()?;
        // Without an order of its own, the filter decides where the new one goes.
        if !page.is_ranked || self.creating.spaces.is_empty() || self.rows_in_hand.is_some() {
            return None;
        }
        let list = page.lists.get(list)?;
        let spot = Spot::in_list(list.kind, list.name.clone(), Some(item));
        let plus = self.plus(item, spot, true, cx)?;
        // As wide as the rows.
        let place = div().absolute().top_0().left_4().right_4().h_0();
        Some(place.child(plus).into_any_element())
    }
}
