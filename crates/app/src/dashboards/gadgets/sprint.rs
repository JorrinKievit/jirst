//! How a sprint goes: its burndown, the days that are left, and what needs attention.

use std::collections::HashSet;

use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, Hsla, IntoElement, Pixels, Role, SharedString,
    Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    board::Sprint,
    dashboards::{Filled, Health, Left, Setup},
    reports::sprint::SprintReport,
};

use super::{Around, Follow, GadgetView, chart::Shown, fitting, link, open};
use crate::{
    charts::{ChartState, Marked, share},
    dashboards::gadget::GadgetFrame,
    releases::{date, work_items},
    reports::{Opens, burndown as report, sprint as shared},
    theme::{ActiveRoles, track},
    ui::{name, person},
};

pub fn burndown(filled: &Filled, around: &Around) -> Option<Shown> {
    let Filled::Burndown {
        sprint,
        report,
        measure,
        ..
    } = filled
    else {
        return None;
    };
    let notes = shared::notes(report, measure);
    let (content, known, unit) = (
        around.content.clone(),
        around.known.clone(),
        around.unit(measure),
    );
    // The report is large, so everything looks at the same one.
    fn seen<'a>(
        content: &'a jirst_core::dashboards::Content,
        known: &'a super::Known,
        unit: crate::charts::Unit,
    ) -> Option<shared::Seen<'a>> {
        match &content.filled {
            Filled::Burndown {
                sprint, report, by, ..
            } => Some(shared::Seen {
                sprint: Some(sprint),
                report,
                by_name: by,
                unit,
                index: &known.index,
                zone: known.names.zone(),
            }),
            _ => None,
        }
    }
    let (listed, items) = ((content.clone(), known.clone()), points(report));
    let chart = move |state: &Entity<ChartState>| match seen(&content, &known, unit) {
        Some(seen) => report::chart(false, seen, state),
        None => crate::reports::frame::Chart::Nothing,
    };
    let table = move || {
        let seen = seen(&listed.0, &listed.1, unit);
        let mut all = seen.map(report::sections).unwrap_or_default();
        let mut section = all.pop().unwrap_or_else(|| crate::reports::frame::Section {
            title: None,
            columns: Vec::new(),
            rows: Vec::new(),
        });
        // What happened last matters most, and only the first rows show.
        section.rows.reverse();
        section
    };
    let open = move |marked: Marked| {
        // Several things can happen at the same moment. They are one point.
        let here = items.iter().filter(|(x, _)| *x == marked.x);
        let mut seen = HashSet::new();
        let here = here.flat_map(|(_, items)| items.iter().copied());
        Opens::Items(here.filter(|id| seen.insert(*id)).collect())
    };
    Some(Shown {
        notes,
        sprint: Some(sprint.clone()),
        ..Shown::new(chart, table, open)
    })
}

fn points(report: &SprintReport) -> Vec<(f64, Vec<u64>)> {
    let steps = report.steps.iter();
    steps
        .map(|it| (shared::seconds(it.at), it.items.clone()))
        .collect()
}

/// The name and days of a sprint. When someone chose it, they can choose again.
pub fn about(sprint: &Sprint, around: &Around, cx: &mut Context<GadgetFrame>) -> AnyElement {
    let zone = around.known.names.zone();
    let days = [sprint.start, sprint.completed.or(sprint.end)];
    let days = days.into_iter().flatten();
    let days = days.map(|at| date(at.with_timezone(&zone).date_naive()));
    let days = days.collect::<Vec<_>>().join(" – ");
    let again = (around.chose_sprint && !around.is_wall()).then(|| {
        let again = Button::new("another-sprint")
            .link()
            .xsmall()
            .label("Another sprint")
            .on_click(cx.listener(|this, _, _, cx| this.choose_sprint(None, cx)));
        div()
            .flex_shrink_0()
            .child(Follow::new("another-sprint", again, around))
    });
    h_flex()
        .w_full()
        .gap_2()
        .text_sm()
        .child(div().min_w_0().child(name("sprint", sprint.name.clone())))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(days),
        )
        .children(again)
        .into_any_element()
}

pub struct DaysLeft;

/// Such as "4 working days left".
pub fn left_in_words(left: Left) -> String {
    match left {
        Left::Days(0) => "No working days left".into(),
        Left::Days(1) => "1 working day left".into(),
        Left::Days(days) => format!("{days} working days left"),
        Left::Ended(0) => "Ended today".into(),
        Left::Ended(1) => "Ended 1 day ago".into(),
        Left::Ended(days) => format!("Ended {days} days ago"),
    }
}

impl GadgetView for DaysLeft {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(56.)
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::DaysLeft { sprint, left } = filled else {
            return div().into_any_element();
        };
        let words = left_in_words(*left);
        v_flex()
            .gap_1()
            .child(
                div()
                    .id("days-left")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .test_support()
                    .map(|it| match around.is_wall() && around.height >= px(80.) {
                        true => it.text_3xl(),
                        false => it.text_xl(),
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(words),
            )
            .child(about(sprint, around, cx))
            .into_any_element()
    }
}

#[derive(Default)]
pub struct SprintHealth {
    has_everyone: bool,
}

/// A part of something, as a bar with its number in words.
fn part(
    id: &'static str,
    label: &'static str,
    value: f64,
    detail: Option<String>,
    colour: Hsla,
    cx: &App,
) -> AnyElement {
    let percent = share(value, 1.);
    let words = match &detail {
        Some(detail) => format!("{percent}, {detail}"),
        None => percent,
    };
    v_flex()
        .id(id)
        .role(Role::Image)
        .aria_label(format!("{label}: {words}"))
        .test_support()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .gap_2()
                .justify_between()
                .child(div().flex_shrink_0().child(label))
                .child(div().min_w_0().child(name("part", words))),
        )
        .child(
            div()
                .h_1p5()
                .w_full()
                .rounded_full()
                .overflow_hidden()
                .bg(track(cx))
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(colour)
                        .w(relative(value.clamp(0., 1.) as f32)),
                ),
        )
        .into_any_element()
}

/// What came in or went since the start.
fn scope_in_words(health: &Health) -> String {
    match health.scope_change {
        None => "Nothing was planned at the start".into(),
        Some(change) if change.abs() < 1e-9 => "No change".into(),
        Some(change) if change.abs() < 0.01 => match change > 0. {
            true => "Less than 1% more".into(),
            false => "Less than 1% less".into(),
        },
        Some(change) => {
            let sign = if change > 0. { "+" } else { "−" };
            format!("{sign}{}", share(change.abs(), 1.).replace(">99%", "99%"))
        }
    }
}

impl GadgetView for SprintHealth {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(236.)
    }

    fn go_to(&mut self, _: i32) {
        self.has_everyone = true;
    }

    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        _: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        let Filled::Health { sprint, health } = filled else {
            return div().into_any_element();
        };
        let roles = cx.roles();
        let unit = around.unit(&health.measure);
        let (done, scope) = (unit.write(health.done), unit.write(health.scope));
        let by = match health.by.is_empty() {
            true => String::new(),
            false => format!(" ({})", health.by),
        };
        let time = health
            .time_gone
            .map(|gone| part("time-gone", "Time gone", gone, None, roles.line_input, cx));
        let work = match health.scope > 0. {
            true => health.done / health.scope,
            false => 0.,
        };
        let detail = Some(format!("{done} of {scope}{by}"));
        let work = part("work-done", "Work done", work, detail, roles.done, cx);
        let line = |id: &'static str, label: &'static str, value: AnyElement| {
            h_flex()
                .id(id)
                .min_h_6()
                .gap_2()
                .justify_between()
                .child(div().flex_shrink_0().child(label))
                .child(div().min_w_0().child(value))
        };
        let change = scope_in_words(health);
        let change = div()
            .id("scope-change")
            .role(Role::Note)
            .aria_label(format!("Scope change: {change}"))
            .test_support()
            .child(change)
            .into_any_element();
        let count = |id: &'static str, label: &'static str, items: &[u64]| {
            let text = work_items(items.len());
            let value = match items {
                [] => div()
                    .text_color(roles.text_muted)
                    .child("None")
                    .into_any_element(),
                _ => {
                    let (shell, opens) = (around.shell.clone(), Opens::Items(items.to_vec()));
                    let to = move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                        open(&shell, opens.clone(), window, cx);
                    };
                    let said = format!("{label}: {text}");
                    link(id, text, around, to)
                        .with(|it| it.accessibility_label(said))
                        .into_any_element()
                }
            };
            line(label, label, value)
        };
        const FACES: usize = 8;
        let shown = match self.has_everyone {
            true => health.assignees.len(),
            false => FACES,
        };
        let faces = health
            .assignees
            .iter()
            .take(shown)
            .enumerate()
            .map(|(at, who)| {
                let who_name = SharedString::from(who.name.to_string());
                let tip = who_name.clone();
                div()
                    .id(("assignee", at))
                    .role(Role::Image)
                    .aria_label(who_name.clone())
                    .test_support()
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(person(Some(who_name), cx).of(Some(who.id.to_string())))
            });
        let more = health.assignees.len().saturating_sub(shown);
        let more = (more > 0).then(|| {
            if around.is_wall() {
                return div().child(format!("+{more}")).into_any_element();
            }
            let button = Button::new("more-assignees")
                .link()
                .xsmall()
                .label(format!("+{more}"))
                .accessibility_label(format!("Show {more} more assignees"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.with_view(|view| view.go_to(1), cx);
                }));
            Follow::new("more-assignees", button, around).into_any_element()
        });
        let people = (!health.assignees.is_empty()).then(|| {
            let all = h_flex().flex_wrap().gap_1().children(faces).children(more);
            line("people", "Assignees", all.into_any_element())
        });
        let head = about(sprint, around, cx);
        if around.is_wall() {
            let facts = [
                line("scope", "Scope change", change).into_any_element(),
                count("flagged", "Flagged", &health.flagged).into_any_element(),
                count("blocked", "Blocked", &health.blocked).into_any_element(),
            ];
            let people = people.map(IntoElement::into_any_element);
            // With little room, the work that is done says most.
            let first = match around.height < px(120.) {
                true => [Some(work), time, None],
                false => [Some(head), time, Some(work)],
            };
            let rows = first.into_iter().flatten();
            let rows = rows.chain(facts).chain(people).collect();
            let rows = fitting(rows, 0, px(8.), around);
            return div().size_full().text_sm().child(rows).into_any_element();
        }
        v_flex()
            .w_full()
            .gap_3()
            .text_sm()
            .child(head)
            .children(time)
            .child(work)
            .child(
                v_flex()
                    .gap_1()
                    .child(line("scope", "Scope change", change))
                    .child(count("flagged", "Flagged", &health.flagged))
                    .child(count("blocked", "Blocked", &health.blocked))
                    .children(people),
            )
            .into_any_element()
    }
}
