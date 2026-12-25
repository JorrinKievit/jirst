//! The settings of a plan: which work is in it, and where its dates and estimates come from. They
//! count at once.

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, Hsla, IntoElement, Render, Role,
    SharedString, Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        popover::Popover,
        radio::{Radio, RadioGroup},
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    model::{RefKind, Reference},
    plan::{Estimate, Outside, Plan, why_not},
};
use serde_json::Value;

use super::{
    PlanScreen,
    sources::{self, Choices},
};
use crate::{
    board::card::shown_key, fields::choice::Pick, theme::ActiveRoles, ui::name as cut_off,
};

/// How long done work can stay, in days.
const DONE_AFTER: [Option<u16>; 6] = [Some(0), Some(7), Some(14), Some(30), Some(90), None];

/// What has a list of its own behind a button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    WorkTypes,
    Statuses,
    Versions,
    Start,
    End,
}

impl Which {
    fn name(self) -> &'static str {
        match self {
            Which::WorkTypes => "Work types",
            Which::Statuses => "Statuses",
            Which::Versions => "Versions",
            Which::Start => "Start",
            Which::End => "End",
        }
    }

    fn kind(self) -> RefKind {
        match self {
            Which::WorkTypes => RefKind::WorkType,
            Which::Statuses => RefKind::Status,
            Which::Versions => RefKind::Version,
            Which::Start | Which::End => RefKind::Field,
        }
    }

    fn is_date(self) -> bool {
        matches!(self, Which::Start | Which::End)
    }

    /// What the plan has now.
    fn now(self, plan: &Plan) -> Vec<String> {
        match self {
            Which::WorkTypes => plan.leave_out.work_types.clone(),
            Which::Statuses => plan.leave_out.statuses.clone(),
            Which::Versions => plan.leave_out.versions.clone(),
            Which::Start => vec![plan.dates.start.clone()],
            Which::End => vec![plan.dates.end.clone()],
        }
    }

    fn set(self, plan: &mut Plan, ids: Vec<String>) {
        let first = |ids: Vec<String>| ids.into_iter().next().unwrap_or_default();
        match self {
            Which::WorkTypes => plan.leave_out.work_types = ids,
            Which::Statuses => plan.leave_out.statuses = ids,
            Which::Versions => plan.leave_out.versions = ids,
            Which::Start => plan.dates.start = first(ids),
            Which::End => plan.dates.end = first(ids),
        }
    }
}

struct Settings {
    plan: WeakEntity<PlanScreen>,
    sources: Choices,
    /// The key of a work item that someone misses.
    missing: Entity<InputState>,
    open: Option<(Which, Choices, Subscription)>,
    _changing: [Subscription; 3],
}

impl PlanScreen {
    pub(super) fn settings_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("plan-settings")
            .ghost()
            .small()
            .label("Plan settings")
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
    }

    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let sources = sources::picker(&plan.sources, &self.copy, window, cx);
        let screen = cx.entity();
        let form = cx.new(|cx: &mut Context<Settings>| {
            let missing = cx.new(|cx| InputState::new(window, cx).placeholder("Such as ABC-123"));
            let typing = cx.subscribe(&missing, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            let choosing = cx.subscribe(&sources, |this: &mut Settings, list, event, cx| {
                if matches!(event, ListEvent::Confirm(_)) {
                    let sources = sources::chosen(&list, cx);
                    this.set(move |plan| plan.sources = sources, cx);
                }
            });
            let watching = cx.observe(&screen, |_, _, cx| cx.notify());
            Settings {
                plan: screen.downgrade(),
                sources,
                missing,
                open: None,
                _changing: [typing, choosing, watching],
            }
        });
        let view = form.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Plan settings")
                .w(px(560.))
                .entrance(DialogEntrance::None)
                // Enter belongs to the fields.
                .on_ok(|_, _, _| false)
                .child(view.clone())
        });
    }

    /// What to say about a work item that someone misses. `None` for no key.
    fn why_missing(&self, key: &str, cx: &App) -> Option<String> {
        let key = key.trim().to_uppercase();
        // Not while someone is still typing it.
        key.split_once('-')
            .filter(|(space, number)| !space.is_empty() && number.parse::<u64>().is_ok())?;
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let area = self.area.read(cx);
        let (index, names) = (area.index_outside_plans()?, area.names()?);
        if opened.index.by_key(&key).is_none() {
            return Some(format!(
                "{key} isn't on this computer. It doesn't exist, you can't see it, or its space \
                 isn't copied."
            ));
        }
        let why = why_not(plan, opened, &key, index, names, Utc::now());
        Some(match why {
            None => format!(
                "{key} is in the plan. When you don't see it, a filter or the levels that show \
                 hide it."
            ),
            Some(Outside::NoSource) => format!("None of the boards, spaces and filters has {key}."),
            Some(Outside::Rule(rule)) => {
                format!("{key} is left out by \"{rule}\", under \"Leave out\".")
            }
            Some(Outside::ByHand) => format!("Someone took {key} out. You can put it back above."),
        })
    }
}

/// Where something of one space is, for the second part of a line.
fn space_of(it: &Reference, spaces: &[Reference]) -> Option<SharedString> {
    let id = match &it.json["projectId"] {
        Value::Null => &it.json["scope"]["project"]["id"],
        id => id,
    };
    let id = id
        .as_str()
        .map(String::from)
        .or(id.as_u64().map(|id| id.to_string()))?;
    let space = spaces.iter().find(|space| space.id == id)?;
    Some(space.name.clone().into())
}

impl Settings {
    fn set(&self, act: impl FnOnce(&mut Plan) + 'static, cx: &mut Context<Self>) {
        let _ = self.plan.update(cx, |plan, cx| plan.set(act, cx));
    }

    /// Everything there is to choose from.
    fn picks(&self, which: Which, cx: &App) -> Vec<Pick> {
        let Some(plan) = self.plan.upgrade() else {
            return Vec::new();
        };
        let store = plan.read(cx).copy.store.borrow();
        let list = |kind| {
            let all = store.as_ref().and_then(|it| it.references(kind).ok());
            all.unwrap_or_default()
        };
        let (mut all, spaces) = (list(which.kind()), list(RefKind::Space));
        if which.is_date() {
            all.retain(|it| {
                let kind = it.json["schema"]["type"].as_str();
                let custom = it.json["schema"]["custom"].as_str().unwrap_or_default();
                let is_custom = custom.ends_with(":datepicker") || custom.ends_with(":datetime");
                it.id == "duedate" || is_custom || matches!(kind, Some("date"))
            });
        }
        let pick = |it: Reference| {
            let detail = space_of(&it, &spaces);
            let mut pick = Pick::new(it.id, it.name, Value::Null);
            pick.detail = detail;
            pick
        };
        all.into_iter().map(pick).collect()
    }

    fn open(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.plan.upgrade() else {
            return;
        };
        let known = self.picks(which, cx);
        let now = {
            let screen = screen.read(cx);
            let Some(plan) = &screen.plan else { return };
            let mut now = which.now(plan);
            // An empty one stands for the field that Jira has for it.
            if let Some(names) = screen
                .area
                .read(cx)
                .names()
                .filter(|_| which == Which::Start)
            {
                now = vec![plan.dates.rules(names).start];
            }
            now
        };
        let list = match which.is_date() {
            true => sources::one(known, now.first().map_or("", |it| it), window, cx),
            false => sources::several(known, &now, window, cx),
        };
        let choosing = cx.subscribe(&list, move |this, list, event, cx| {
            if matches!(event, ListEvent::Confirm(_)) {
                let ids = sources::ids(&list, cx);
                this.set(move |plan| which.set(plan, ids), cx);
                if which.is_date() {
                    this.open = None;
                }
                cx.notify();
            }
        });
        list.focus_handle(cx).focus(window, cx);
        self.open = Some((which, list, choosing));
        cx.notify();
    }

    /// The button that opens the list, with what is chosen.
    fn choice(&self, which: Which, plan: &Plan, cx: &mut Context<Self>) -> AnyElement {
        let known = self.picks(which, cx);
        let mut now = which.now(plan);
        now.retain(|it| !it.is_empty());
        let named = |id: &String| {
            known
                .iter()
                .find(|it| it.id == *id)
                .map(|it| it.name.clone())
        };
        let text = match &now[..] {
            [] if which == Which::Start => "Start date".into(),
            [] => "None".into(),
            [one] => named(one).unwrap_or("Gone".into()),
            all => SharedString::from(format!("{} chosen", all.len())),
        };
        let button = Button::new(which.name())
            .small()
            .dropdown_caret(true)
            .accessibility_label(format!("{}: {text}", which.name()))
            .label(text);
        let open = self.open.as_ref().filter(|it| it.0 == which);
        let popover = Popover::new(SharedString::from(format!("choose-{}", which.name())))
            .p_0()
            .open(open.is_some())
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                match is_open {
                    true => this.open(which, window, cx),
                    false => this.open = None,
                }
                cx.notify();
            }))
            .trigger(button);
        let control = match open.map(|it| it.1.clone()) {
            None => popover.into_any_element(),
            Some(list) => popover
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, _| {
                    List::new(&list)
                        .search_placeholder("Search")
                        .w(px(300.))
                        .max_h(px(300.))
                        .p_1()
                })
                .into_any_element(),
        };
        line(which.name(), control)
    }

    fn done_after(&self, plan: &Plan, cx: &mut Context<Self>) -> AnyElement {
        let name = |days: Option<u16>| match days {
            None => "Never".to_string(),
            Some(0) => "At once".into(),
            Some(days) => format!("After {days} days"),
        };
        let (now, this) = (plan.leave_out.done_after, cx.weak_entity());
        let button = Button::new("done-after")
            .small()
            .dropdown_caret(true)
            .accessibility_label(format!("Done work: {}", name(now)))
            .label(name(now));
        let menu = button.dropdown_menu(move |menu: PopupMenu, _, _| {
            DONE_AFTER.into_iter().fold(menu, |menu, days| {
                let this = this.clone();
                let line = PopupMenuItem::new(name(days)).checked(days == now);
                menu.item(line.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.set(move |plan| plan.leave_out.done_after = days, cx);
                    });
                }))
            })
        });
        line("Done work", menu.into_any_element())
    }

    fn switch(
        &self,
        id: &'static str,
        text: &'static str,
        is_on: bool,
        set: fn(&mut Plan, bool),
        cx: &mut Context<Self>,
    ) -> Switch {
        Switch::new(id)
            .label(text)
            .checked(is_on)
            .on_change(cx.listener(move |this, is_on: &bool, _, cx| {
                let is_on = *is_on;
                this.set(move |plan| set(plan, is_on), cx);
            }))
    }

    /// What someone took out, to put it back.
    fn taken_out(
        &self,
        screen: &Entity<PlanScreen>,
        plan: &Plan,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if plan.leave_out.items.is_empty() {
            return None;
        }
        let index = screen.read(cx).area.read(cx).index_outside_plans();
        let rows = plan.leave_out.items.iter().map(|id| {
            let facts = index.and_then(|index| index.item(*id));
            let name = facts.map_or("A work item that is gone".to_string(), |it| {
                format!("{} {}", shown_key(&it.key), crate::board::card::summary(it))
            });
            (*id, name)
        });
        let rows: Vec<(u64, String)> = rows.collect();
        let rows = rows.into_iter().map(|(id, name)| {
            let back = Button::new(("put-back", id))
                .link()
                .small()
                .label("Put back")
                .accessibility_label(format!("Put back {name}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(move |plan| plan.leave_out.items.retain(|it| *it != id), cx);
                }));
            let name = div().flex_1().min_w_0().child(cut_off("name", name));
            h_flex().gap_3().text_sm().child(name).child(back)
        });
        let rows: Vec<_> = rows.collect();
        let group = part("Taken out by hand", cx.roles().text_muted);
        let list = v_flex().id("taken-out").max_h(px(140.)).overflow_y_scroll();
        Some(group.child(list.children(rows)).into_any_element())
    }
}

/// Settings that belong together.
fn part(title: &'static str, grey: Hsla) -> Div {
    let title = div().text_xs().text_color(grey).child(title);
    v_flex()
        .gap_2()
        .child(title.font_weight(FontWeight::SEMIBOLD))
}

fn line(name: &'static str, control: AnyElement) -> AnyElement {
    let name = div().text_sm().child(name);
    let line = h_flex().gap_4().justify_between().child(name);
    line.child(control).into_any_element()
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.plan.upgrade();
        let plan = screen.as_ref().and_then(|it| it.read(cx).plan.clone());
        let Some((screen, plan)) = screen.zip(plan) else {
            return v_flex().into_any_element();
        };
        let key = self.missing.read(cx).value().to_string();
        let why = screen.read(cx).why_missing(&key, cx).map(|why| {
            div()
                .id("why-missing")
                .role(Role::Status)
                .aria_label(why.clone())
                .test_support()
                .text_sm()
                .child(why)
        });
        let missing = Input::new(&self.missing)
            .id("missing")
            .aria_label("Key of the work item")
            .cleanable(true);
        let out = [Which::WorkTypes, Which::Statuses, Which::Versions];
        let out = out.map(|it| self.choice(it, &plan, cx));
        let days = [Which::Start, Which::End].map(|it| self.choice(it, &plan, cx));
        let units = [Estimate::Points, Estimate::Days, Estimate::Hours];
        let names = ["Story points", "Days", "Hours"];
        let on = units.iter().position(|it| *it == plan.estimate);
        let unit = RadioGroup::horizontal("estimate")
            .children(names.map(|name| Radio::new(name).label(name)))
            .selected_index(on)
            .on_change(cx.listener(move |this, at: &usize, _, cx| {
                let unit = units[*at];
                this.set(move |plan| plan.estimate = unit, cx);
            }));
        let sprints = self.switch(
            "sprint-dates",
            "The dates of its sprint",
            plan.dates.sprints,
            |plan, is_on| plan.dates.sprints = is_on,
            cx,
        );
        let versions = self.switch(
            "version-dates",
            "The dates of its version",
            plan.dates.versions,
            |plan, is_on| plan.dates.versions = is_on,
            cx,
        );
        let children = self.switch(
            "child-dates",
            "The dates of its child items",
            plan.dates.children,
            |plan, is_on| plan.dates.children = is_on,
            cx,
        );
        let same = self.switch(
            "same-period",
            "Blocked work can be in the same sprint",
            plan.same_period,
            |plan, is_on| plan.same_period = is_on,
            cx,
        );
        let grey = cx.roles().text_muted;
        let muted = |text: &'static str| div().text_sm().text_color(grey).child(text);
        let part = |title: &'static str| part(title, grey);
        let work = part("Work from");
        let work = work.child(sources::field(&self.sources, sources::SEARCH, cx));
        let missed = part("Can't find a work item?");
        let without = muted("Work without dates of its own uses, in this order:");
        let content = v_flex()
            .id("settings-body")
            .max_h((window.viewport_size().height - px(220.)).max(px(200.)))
            .overflow_y_scroll()
            .pr_3()
            .gap_6()
            .child(work)
            .child(
                part("Leave out")
                    .children(out)
                    .child(self.done_after(&plan, cx)),
            )
            .children(self.taken_out(&screen, &plan, cx))
            .child(missed.child(missing).children(why))
            .child(
                part("Dates")
                    .children(days)
                    .child(without)
                    .child(sprints)
                    .child(versions)
                    .child(children),
            )
            .child(part("Estimate in").child(unit))
            .child(part("Dependencies").child(same));
        let close = Button::new("close-settings")
            .label("Close")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_4()
            .child(content)
            .child(h_flex().justify_end().child(close))
            .into_any_element()
    }
}
