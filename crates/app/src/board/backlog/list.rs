//! The page: the lists below each other, with the name of the one you are in on top.

use gpui_kit::{
    AnyElement, Context, DragMoveEvent, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{List, ListKind},
    board::Sprint,
    duration,
};

use super::{BoardArea, Line, boundary::LineInHand, drag::RowInHand, goal};
use crate::{
    board::create::Spot,
    panel::date_text,
    shell::thousands,
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, name},
};

/// The room above the name of a list.
pub(super) const GAP: f32 = 16.;
/// The name that stays on top.
pub(super) const STUCK: f32 = 40.;
/// Below these widths a list leaves something out, so its name keeps its room: first how much is
/// on other boards, then the faces, then its dates and sums, and then its button.
const ELSEWHERE: f32 = 960.;
const FACES: f32 = 840.;
const DATES: f32 = 720.;
const NARROW: f32 = 560.;

/// Such as "8 points" or "3h 30m". `field` says which of the two.
pub fn amount(sum: f64, field: &str) -> String {
    match field.starts_with("time") {
        true => duration::write(sum as i64, &duration::WorkTime::default()),
        false if sum == 1. => "1 point".into(),
        false => format!("{} points", points(sum)),
    }
}

/// Estimates such as 0.1 don't add up exactly.
fn rounded(sum: f64) -> f64 {
    // The sum of nothing is -0, and adding 0 makes it 0.
    (sum * 100.).round() / 100. + 0.
}

/// Such as "1,149" or "0.5".
fn points(sum: f64) -> String {
    let text = rounded(sum.abs()).to_string();
    let part = text.find('.').map_or("", |at| &text[at..]);
    let sign = if rounded(sum) < 0. { "-" } else { "" };
    format!("{sign}{}{part}", thousands(rounded(sum.abs()) as u64))
}

/// Such as "8 work items", or "3 of 8" while a filter hides some.
fn count(list: &List) -> String {
    match list.shown == list.total {
        true if list.total == 1 => "1 work item".into(),
        true => format!("{} work items", thousands(list.total as u64)),
        false => format!(
            "{} of {}",
            thousands(list.shown as u64),
            thousands(list.total as u64)
        ),
    }
}

/// When a sprint is. A future one can have no dates yet.
pub(super) fn dates(sprint: &Sprint) -> Option<String> {
    match (sprint.start, sprint.end) {
        (Some(start), Some(end)) => Some(format!("{} – {}", date_text(start), date_text(end))),
        (Some(start), None) => Some(format!("From {}", date_text(start))),
        (None, Some(end)) => Some(format!("Until {}", date_text(end))),
        (None, None) => None,
    }
}

impl BoardArea {
    /// The sums of the estimates, by what kind of status the work is in.
    fn sums(&self, list: &List, field: &str, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let sums = &list.sums;
        let all = [
            ("To do", sums.to_do, StatusCategory::ToDo),
            ("In progress", sums.in_progress, StatusCategory::InProgress),
            ("Done", sums.done, StatusCategory::Done),
        ];
        let mut says = all
            .map(|(what, sum, _)| format!("{what}: {}", amount(sum, field)))
            .to_vec();
        says.extend(
            (sums.without > 0)
                .then(|| format!("Without an estimate: {}", thousands(sums.without as u64))),
        );
        let says = SharedString::from(says.join("\n"));
        let pills = all.map(|(_, sum, category)| {
            // A 0 keeps its place, and leaves the colour to the others.
            let (text, tint) = match sum == 0. {
                true => (roles.text_muted, roles.page),
                false => category.colors(roles),
            };
            let short = match field.starts_with("time") {
                true => amount(sum, field),
                false => points(sum),
            };
            div()
                .min_w_5()
                .px_1p5()
                .rounded(cx.theme().radius_tokens().sm)
                .bg(tint)
                .text_color(text)
                .text_center()
                .child(short)
        });
        h_flex()
            .id("sums")
            .role(Role::Note)
            .aria_label(says.replace('\n', ", "))
            .flex_shrink_0()
            .gap_1()
            .text_xs()
            .children(pills)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(says.clone()).build(window, cx)
            })
            .test_support()
            .into_any_element()
    }

    /// The name of a list and what is in it. `is_stuck` for the copy that stays on top.
    fn list_head(&self, at: usize, is_stuck: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let page = open.backlog.page.as_ref()?;
        let (list, roles) = (page.lists.get(at)?, cx.roles());
        let kind = list.kind;
        let is_folded = open.view.backlog.collapsed.contains(&kind);
        let width = open.backlog.scroll.bounds().size.width;
        let has_room = |for_it: f32| width >= px(for_it);
        let sprint = open.sprint(kind);
        let title = SharedString::from(list.name.clone());
        let (icon, does) = match is_folded {
            true => (IconName::ChevronRight, "Expand"),
            false => (IconName::ChevronDown, "Collapse"),
        };
        let fold = Button::new(("fold", at))
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(roles.text_muted))
            .tooltip(does)
            .tab_stop(!is_stuck)
            .accessibility_label(format!("{does} {title}"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_list(kind, cx)));
        let muted = |text: String| {
            div()
                .flex_shrink_0()
                .text_color(roles.text_muted)
                .child(text)
        };
        let elsewhere = (list.elsewhere > 0 && has_room(ELSEWHERE)).then(|| {
            let count = thousands(list.elsewhere as u64);
            muted(format!("{count} more on other boards"))
        });
        let dates = sprint.filter(|_| has_room(DATES)).and_then(dates);
        let add_dates = sprint.filter(|it| has_room(DATES) && !it.active);
        let add_dates = add_dates.and_then(|it| self.add_dates(it, cx));
        let add_dates = add_dates.map(|it| it.tab_stop(!is_stuck));
        let faces = match has_room(FACES) {
            true => self.faces(list, page.estimate.as_deref(), cx),
            false => None,
        };
        // In a narrow list the menu has it.
        let button = match (kind, sprint) {
            (ListKind::Backlog, _) => self.create_sprint_button(cx),
            (_, Some(sprint)) if has_room(NARROW) => self.sprint_button(sprint, cx),
            _ => None,
        };
        let menu = sprint.map(|it| self.sprint_menu(it, !is_stuck, cx));
        let goal = sprint.filter(|_| !is_stuck).and_then(goal);
        let has_goal = goal.is_some();
        let line = h_flex()
            .w_full()
            // With a goal below it, that belongs to the name and not to the rows.
            .h(px(if has_goal { 30. } else { STUCK }))
            .gap_2()
            .text_xs()
            .child(fold)
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("name", title.clone())),
            )
            .children(
                sprint
                    .is_some_and(|it| it.active)
                    .then(|| Lozenge::new("Active", StatusCategory::InProgress))
                    .map(|it| div().flex_shrink_0().child(it)),
            )
            .children(dates.map(muted))
            .children(add_dates)
            .child(muted(count(list)))
            .children(elsewhere)
            .child(div().flex_1().min_w_0())
            .children(faces)
            .children(
                page.estimate
                    .as_deref()
                    .filter(|_| has_room(DATES))
                    .map(|field| self.sums(list, field, cx)),
            )
            .children(button.map(|it| it.tab_stop(!is_stuck)))
            .children(menu);
        let goal = goal.map(|goal| {
            let goal = div().h_5().pl_8().text_xs().child(name("goal", goal));
            goal.text_color(roles.text_muted)
        });
        let head = v_flex()
            .id((if is_stuck { "stuck" } else { "list" }, at))
            .role(Role::Heading)
            .aria_label(format!("{title}, {}", count(list)))
            .w_full()
            .px_4()
            .child(line)
            .children(goal);
        if is_stuck {
            let head = head.absolute().top_0().left_0().right_0().bg(roles.page);
            let head = head.border_b_1().border_color(roles.line);
            // It takes clicks, and leaves a drop to the page.
            let is_dragging = self.rows_in_hand.is_some() || self.boundary.is_some();
            let head = head.when(!is_dragging, |head| head.occlude());
            return Some(head.test_support().into_any_element());
        }
        let boundary = self.boundary(at, cx);
        let head = head.relative().h_full().pt(px(GAP));
        Some(head.children(boundary).test_support().into_any_element())
    }

    fn nothing_in(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.page()?.lists.get(at)?;
        let text = match list.kind {
            // The others are in the count above it.
            _ if list.total > 0 => "No work items match your filters",
            ListKind::Sprint(_) => "Plan a sprint by dragging work items here",
            ListKind::Backlog => "Your backlog is empty",
            ListKind::Column | ListKind::Board => "Drag work items here to start on them",
        };
        let roles = cx.roles();
        let line = h_flex()
            .id(("nothing", at))
            .role(Role::Note)
            .aria_label(text)
            .size_full()
            .justify_center()
            .rounded(cx.theme().radius)
            .border_1()
            .border_dashed()
            .border_color(roles.line)
            .text_sm()
            .text_color(roles.text_muted)
            .child(text)
            .test_support();
        Some(
            div()
                .size_full()
                .px_4()
                .pb_1()
                .child(line)
                .into_any_element(),
        )
    }

    fn new_line(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.page()?.lists.get(at)?;
        if self.creating.spaces.is_empty() {
            return None;
        }
        let (kind, name) = (list.kind, list.name.clone());
        let button = Button::new(("new-in", at))
            .ghost()
            .h_8()
            .px_2()
            .accessibility_label(format!("Create a work item in {name}"))
            .child(
                h_flex()
                    .gap_1p5()
                    .text_color(cx.roles().text_muted)
                    .child(Icon::new(IconName::Plus).size_3p5())
                    .child("Create"),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_new(Spot::in_list(kind, name.clone(), None), window, cx);
            }));
        Some(h_flex().px_4().child(button).into_any_element())
    }

    fn line(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let line = self
            .open
            .as_ref()
            .and_then(|open| open.backlog.lines.get(at));
        let line = line.and_then(|line| match *line {
            Line::Head(list) => self.list_head(list, false, cx),
            Line::Row(list, row) => self.backlog_row(list, row, None, window, cx),
            Line::Subtask(list, row, it) => self.backlog_row(list, row, Some(it), window, cx),
            Line::Nothing(list) => self.nothing_in(list, cx),
            Line::Form(_) => {
                let form = self.new_form(cx);
                form.map(|form| div().px_4().py_1().child(form).into_any_element())
            }
            Line::New(list) => self.new_line(list, cx),
        });
        let next = self.open.as_ref().and_then(|it| it.backlog.next.as_ref());
        let next = next.filter(|next| next.line == at);
        if next.is_some() {
            self.go_on_from(window, cx);
        }
        div()
            .size_full()
            .when_some(next, |line, next| line.track_focus(&next.handle))
            .children(line)
            .into_any_element()
    }

    /// Everything below the filters.
    pub(in crate::board) fn backlog_body(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = &self.open.as_ref()?.backlog;
        shown.page.as_ref()?;
        let rows = v_virtual_list(
            cx.entity(),
            "backlog-lines",
            shown.sizes.clone(),
            |this, range, window, cx| {
                if let Some(open) = &this.open {
                    open.backlog.drawn.set((range.start, range.end));
                }
                let lines = range.map(|at| this.line(at, window, cx));
                lines.collect::<Vec<_>>()
            },
        );
        let stuck = shown.stuck();
        let stuck = stuck.and_then(|list| self.list_head(list, true, cx));
        let page = div()
            .id("backlog")
            .role(Role::List)
            .aria_label("Backlog")
            .size_full()
            .relative()
            .on_drag_move(cx.listener(|_, _: &DragMoveEvent<RowInHand>, _, cx| cx.notify()))
            .on_drop(cx.listener(|this, _: &RowInHand, window, cx| this.drop_rows(window, cx)))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<LineInHand>, window, cx| {
                    let below = event.drag(cx).0;
                    this.drag_line(below, window, cx);
                }),
            )
            .on_drop(cx.listener(|this, _: &LineInHand, _, cx| this.drop_line(cx)))
            .child(rows.size_full().track_scroll(&shown.scroll))
            .vertical_scrollbar(&shown.scroll)
            .children(stuck)
            .children(self.line_layer(cx))
            .test_support();
        Some(page.into_any_element())
    }
}
