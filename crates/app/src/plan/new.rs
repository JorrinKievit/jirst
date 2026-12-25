//! Making a plan, by hand or from one in Jira.

use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Render, Role, SharedString, Subscription, Task,
    WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, WindowExt,
        button::Button,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{facts::Named, plan::Plan};
use serde_json::Value;

use super::sources::{self, Choices};
use crate::{
    edit::{
        ask,
        many::{buttons, show_dialog},
        why,
    },
    fields::choice::Pick,
    shell::Shell,
    theme::ActiveRoles,
    ui::{problem, wrong},
};

struct NewPlan {
    shell: WeakEntity<Shell>,
    name: Entity<InputState>,
    sources: Choices,
    /// What is wrong with the name, and with the sources.
    problems: [Option<&'static str>; 2],
    _changing: [Subscription; 2],
}

/// Opens the form for a new plan.
pub(super) fn create(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let sources = sources::picker(&[], &shell.copy, window, cx);
    let this = cx.weak_entity();
    let form = cx.new(|cx: &mut Context<NewPlan>| {
        let name = cx.new(|cx| InputState::new(window, cx));
        let typing = cx.subscribe(&name, |this: &mut NewPlan, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.problems[0] = None;
                cx.notify();
            }
        });
        let choosing = cx.subscribe(&sources, |this: &mut NewPlan, _, event, cx| {
            if matches!(event, ListEvent::Confirm(_)) {
                this.problems[1] = None;
                cx.notify();
            }
        });
        NewPlan {
            shell: this,
            name,
            sources,
            problems: [None; 2],
            _changing: [typing, choosing],
        }
    });
    let is_changed = |form: &NewPlan, cx: &App| {
        let has_name = !form.name.read(cx).value().trim().is_empty();
        has_name || !sources::ids(&form.sources, cx).is_empty()
    };
    let title = "Create plan";
    let lose = "Discard this plan?";
    show_dialog(title, lose, &form, is_changed, NewPlan::send, window, cx);
    let name = form.read(cx).name.focus_handle(cx);
    name.focus(window, cx);
}

impl NewPlan {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        let sources = sources::chosen(&self.sources, cx);
        self.problems = [
            name.is_empty().then_some("Fill this in"),
            sources.is_empty().then_some("Choose at least one"),
        ];
        cx.notify();
        match self.problems {
            [Some(_), _] => return self.name.focus_handle(cx).focus(window, cx),
            [_, Some(_)] => return self.sources.focus_handle(cx).focus(window, cx),
            _ => {}
        }
        let plan = Plan {
            name,
            sources,
            ..Plan::default()
        };
        let shell = self.shell.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.keep_plan(plan, window, cx));
        });
    }
}

/// The name of a field in one of these dialogs.
pub(super) fn label(text: &'static str) -> impl IntoElement {
    let label = div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD);
    label.child(text)
}

pub(super) fn trouble(id: &'static str, text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let line = problem(text.clone(), cx).id(id).role(Role::Alert);
    line.aria_label(text).test_support()
}

impl Render for NewPlan {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.name.focus_handle(cx).is_focused(window);
        let name = Input::new(&self.name).id("plan-name").aria_label("Name");
        let name = match self.problems[0] {
            Some(_) => wrong(name, is_focused, cx).into_any_element(),
            None => name.into_any_element(),
        };
        let [of_name, of_sources] = self.problems;
        let send = Button::new("make-plan")
            .label("Create plan")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let muted = div().text_sm().text_color(cx.roles().text_muted);
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Name"))
                    .child(name)
                    .children(of_name.map(|it| trouble("name-problem", it.into(), cx))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Work from"))
                    .child(sources::field(&self.sources, sources::SEARCH, cx))
                    .children(of_sources.map(|it| trouble("sources-problem", it.into(), cx))),
            )
            .child(muted.child("Only you see this plan. It is on this computer."))
            .child(buttons(send))
    }
}

struct FromJira {
    shell: WeakEntity<Shell>,
    plans: Choices,
    problem: Option<SharedString>,
    copying: Option<Task<()>>,
    _choosing: Subscription,
}

/// Asks which plan of Jira to copy.
pub(super) fn copy_from_jira(
    _: &mut Shell,
    plans: Vec<Named>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let first = plans.first().map(|it| it.id.to_string());
    let plans = plans.iter();
    let picks = plans.map(|it| Pick::new(&*it.id, it.name.to_string(), Value::Null));
    let plans = sources::one(picks.collect(), &first.unwrap_or_default(), window, cx);
    let shell = cx.weak_entity();
    let form = cx.new(|cx: &mut Context<FromJira>| {
        let choosing = cx.subscribe(&plans, |this: &mut FromJira, _, _: &ListEvent, cx| {
            this.problem = None;
            cx.notify();
        });
        FromJira {
            shell,
            plans,
            problem: None,
            copying: None,
            _choosing: choosing,
        }
    });
    let title = "Copy a plan from Jira";
    show_dialog(title, "", &form, |_, _| false, FromJira::send, window, cx);
    let list = form.read(cx).plans.focus_handle(cx);
    list.focus(window, cx);
}

impl FromJira {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = sources::ids(&self.plans, cx);
        let (Some(id), Some(shell)) = (ids.into_iter().next(), self.shell.upgrade()) else {
            return;
        };
        if self.copying.is_some() {
            return;
        }
        self.problem = None;
        let questions = shell.read(cx).editing.questions.clone();
        let asking = ask(questions, move |jira| jira.jira_plan(&id), cx);
        self.copying = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.copying = None;
                cx.notify();
                let taken = match answer {
                    Ok(taken) => taken,
                    Err(error) => {
                        this.problem = Some(why(&error).into());
                        return;
                    }
                };
                window.close_dialog(cx);
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        let is_kept = shell.keep_plan(taken.plan, window, cx);
                        if is_kept && !taken.left_out.is_empty() {
                            let left = taken.left_out.join(", ");
                            shell.say(format!("These didn't come along: {left}"), cx);
                        }
                    });
                });
            });
        }));
        cx.notify();
    }
}

impl Render for FromJira {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let text = "You get a copy on this computer. Its scenarios, views, program boards and \
                    changes that weren't saved don't come along: Jira doesn't give those.";
        let is_busy = self.copying.is_some();
        let send = Button::new("copy-plan")
            .label(if is_busy { "Copying…" } else { "Copy plan" })
            .disabled(is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let list = List::new(&self.plans)
            .search_placeholder("Search plans")
            .size_full()
            .p_1();
        v_flex()
            .gap_4()
            .child(
                div()
                    .id("what-stays")
                    .role(Role::Note)
                    .aria_label(text)
                    .test_support()
                    .text_sm()
                    .text_color(roles.text_muted)
                    .child(text),
            )
            .child(
                div()
                    .h(px(240.))
                    .border_1()
                    .border_color(roles.line_input)
                    .rounded_md()
                    .child(list),
            )
            .children(self.problem.clone().map(|it| trouble("problem", it, cx)))
            .child(buttons(send))
    }
}
