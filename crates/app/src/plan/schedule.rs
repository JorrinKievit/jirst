//! Planning by itself: what the schedule may change, its result over the plan, and accepting that.

use std::{ops::Range, rc::Rc, sync::Arc};

use chrono::Utc;
use gpui_kit::{
    AnyElement, Context, IntoElement, Pixels, Render, Role, SharedString, Size, Task, WeakEntity,
    Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, VirtualListScrollHandle, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        radio::{Radio, RadioGroup},
        scroll::ScrollableElement,
        spinner::Spinner,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::plan::{self, Allowed, Opened, Overwrite, PlanChange, Schedule, Why, schedule};

use super::{PlanScreen, TEAMS, TIMELINE, new::label, put};
use crate::{
    board::card::{shown_key, summary},
    edit::many::{buttons, show_dialog, work_items},
    shell::thousands,
    theme::ActiveRoles,
    ui::name as cut_off,
};

const ROW: Pixels = px(28.);

/// A schedule that someone asked for and didn't accept yet.
pub(super) struct Scheduling {
    allowed: Allowed,
    /// `None` for all work.
    chosen: Option<Vec<u64>>,
    /// While it is worked out. Letting go of it means that nobody waits for the answer.
    working: Option<Task<()>>,
    result: Option<Outcome>,
}

struct Outcome {
    change: PlanChange,
    /// How many work items change.
    count: usize,
    /// Work that should have got a place, and why it didn't.
    left: Vec<(u64, Why)>,
    /// Work that is done or in an active sprint. That always stays.
    alone: usize,
    /// The plan with the change.
    opened: Arc<Opened>,
}

impl Scheduling {
    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64) {
        let chosen = self.chosen.iter_mut().flatten();
        chosen.filter(|it| **it == was).for_each(|it| *it = id);
    }

    pub fn is_working(&self) -> bool {
        self.working.is_some()
    }
}

fn is_left_alone(why: &Why) -> bool {
    matches!(why, Why::Done | Why::InActiveSprint)
}

impl PlanScreen {
    /// The plan with the schedule that nobody accepted yet, or else as it is.
    pub(super) fn drawn(&self) -> Option<&Arc<Opened>> {
        self.preview().or(self.opened.as_ref())
    }

    pub(super) fn preview(&self) -> Option<&Arc<Opened>> {
        Some(&self.scheduling.as_ref()?.result.as_ref()?.opened)
    }

    pub(super) fn schedule_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("schedule")
            .small()
            .label("Schedule")
            .disabled(self.opened.is_none())
            .on_click(cx.listener(|this, _, window, cx| this.ask_schedule(window, cx)))
    }

    fn ask_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let form = ScheduleForm {
            plan: cx.weak_entity(),
            has_teams: !plan.teams.is_empty(),
            chosen: self.table.read(cx).selected(cx),
            sprint: Overwrite::WhenEmpty,
            team: Overwrite::WhenEmpty,
            version: Overwrite::WhenEmpty,
        };
        let form = cx.new(|_| form);
        let send = ScheduleForm::send;
        show_dialog("Schedule", "", &form, |_, _| false, send, window, cx);
    }

    pub(super) fn start_schedule(
        &mut self,
        allowed: Allowed,
        chosen: Option<Vec<u64>>,
        cx: &mut Context<Self>,
    ) {
        self.tab = TIMELINE;
        self.scheduling = Some(Scheduling {
            allowed,
            chosen,
            working: None,
            result: None,
        });
        self.work_out(cx);
        self.show(cx);
    }

    /// Starts again with the plan as it is now. An earlier result stays until the new one is there.
    pub(super) fn work_out(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let names = self.area.read(cx).shared_names();
        let today = self.today(cx);
        let Some(scheduling) = &mut self.scheduling else {
            return;
        };
        let (Some(plan), Some(opened), Some(names)) = (&self.plan, &self.opened, names) else {
            self.scheduling = None;
            return;
        };
        let (plan, opened) = (plan.clone(), opened.clone());
        let (allowed, chosen) = (scheduling.allowed, scheduling.chosen.clone());
        let working = cx.background_spawn(async move {
            schedule(&plan, &opened, chosen.as_deref(), &allowed, &names, today)
        });
        scheduling.working = Some(cx.spawn(async move |this, cx| {
            let found = working.await;
            let _ = this.update(cx, |this, cx| this.is_worked_out(found, cx));
        }));
    }

    fn is_worked_out(&mut self, found: Schedule, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let (Some(plan), Some(index), Some(names)) =
            (&self.plan, area.index_outside_plans(), area.names())
        else {
            return;
        };
        let change = found.change;
        let mut with_it = plan.clone();
        let opened = {
            let store = self.copy.store.borrow();
            let Some(store) = store.as_ref() else { return };
            put(&mut with_it, change.clone())
                .and_then(|()| plan::open(&with_it, store, index, names, Utc::now(), names.zone()))
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                self.scheduling = None;
                self.say(error.to_string(), cx);
                return self.show(cx);
            }
        };
        let Some(scheduling) = &mut self.scheduling else {
            return;
        };
        let steps = change.steps.iter().map(|it| it.item);
        let mut items: Vec<u64> = steps.chain(change.teams.iter().map(|it| it.0)).collect();
        items.sort_unstable();
        items.dedup();
        let (alone, left): (Vec<_>, Vec<_>) =
            found.left.into_iter().partition(|it| is_left_alone(&it.1));
        scheduling.working = None;
        scheduling.result = Some(Outcome {
            change,
            count: items.len(),
            left,
            alone: alone.len(),
            opened: Arc::new(opened),
        });
        self.show(cx);
        cx.notify();
    }

    pub(super) fn stop_schedule(&mut self, cx: &mut Context<Self>) {
        self.scheduling = None;
        self.show(cx);
        cx.notify();
    }

    /// The bar goes away with the button that has the keyboard.
    fn leave_bar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.tab {
            TEAMS => self.adds_team.clone(),
            _ => self.focus_now(cx),
        };
        focus.focus(window, cx);
    }

    fn accept_schedule(&mut self, cx: &mut Context<Self>) {
        let is_working = |it: &Scheduling| it.is_working() || it.result.is_none();
        // Then this result is about a plan that isn't there any more.
        if self.scheduling.as_ref().is_none_or(is_working) {
            return;
        }
        let result = self.scheduling.take().and_then(|it| it.result);
        if let Some(result) = result {
            self.change(result.change, cx);
        }
    }

    /// On both tabs, from the question until someone accepts the result or not.
    pub(super) fn schedule_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scheduling = self.scheduling.as_ref()?;
        let is_working = scheduling.is_working();
        let text = match &scheduling.result {
            Some(_) if is_working => "Working out the schedule again…".to_string(),
            None => "Working out a schedule…".to_string(),
            Some(it) => {
                let changes = match it.count {
                    0 => "Nothing has to move".into(),
                    1 => "1 work item changes".to_string(),
                    count => format!("{} change", work_items(count)),
                };
                match it.left.len() {
                    0 => changes,
                    left => format!("{changes}, {} got no place", thousands(left as u64)),
                }
            }
        };
        let roles = cx.roles();
        let result = scheduling.result.as_ref();
        let has_rows = result.is_some_and(|it| it.count + it.left.len() + it.alone > 0);
        let look = has_rows.then(|| {
            let look = Button::new("schedule-details").ghost().small();
            look.label("What changes")
                .on_click(cx.listener(|this, _, window, cx| this.look_at_schedule(window, cx)))
        });
        let stop = Button::new("stop-schedule").small().ghost();
        let stop = stop
            .label(
                match (result.is_some(), result.is_some_and(|it| it.count == 0)) {
                    (false, _) => "Stop",
                    (_, true) => "Close",
                    _ => "Cancel",
                },
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.stop_schedule(cx);
                this.leave_bar(window, cx);
            }));
        let accept = result.filter(|it| it.count > 0).map(|_| {
            let accept = Button::new("accept-schedule").small().label("Accept");
            accept
                .disabled(is_working)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.accept_schedule(cx);
                    this.leave_bar(window, cx);
                }))
        });
        let bar = h_flex()
            .id("schedule-bar")
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .flex_shrink_0()
            .flex_wrap()
            .mx_4()
            .mb_2()
            .px_3()
            .py_1p5()
            .gap_2()
            .rounded_md()
            .bg(roles.selected)
            .text_sm()
            .when(is_working, |it| it.child(Spinner::new().small()))
            .child(div().min_w_0().child(text))
            .child(div().flex_1())
            .children(look)
            .child(stop)
            .children(accept);
        Some(bar.into_any_element())
    }

    fn look_at_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.scheduling.as_ref().and_then(|it| it.result.as_ref());
        let (Some(result), Some(opened)) = (result, &self.opened) else {
            return;
        };
        let title = |item: u64| {
            let facts = opened.index.item(item);
            facts.map_or("A work item that is gone".to_string(), |it| {
                format!("{} {}", shown_key(&it.key), summary(it))
            })
        };
        let mut rows = Vec::new();
        if !result.left.is_empty() {
            rows.push(Row::Part(format!("Got no place ({})", result.left.len())));
            for (item, why) in &result.left {
                let name = title(*item);
                rows.push(Row::Item(name.into()));
                rows.push(Row::Line(said(why, &title).into()));
            }
        }
        let changes = plan::Scenario {
            steps: result.change.steps.clone(),
            teams: result
                .change
                .teams
                .iter()
                .filter_map(|(item, team)| Some((*item, team.clone()?)))
                .collect(),
            ..plan::Scenario::default()
        };
        let groups = self.groups(&changes, cx).unwrap_or_default();
        if !groups.is_empty() {
            rows.push(Row::Part(format!("Changes ({})", groups.len())));
        }
        for group in groups {
            rows.push(Row::Item(group.title.clone()));
            let lines = group.lines.iter();
            rows.extend(
                lines
                    .map(|it| Row::Line(format!("{}: {} → {}", it.name, it.was, it.wanted).into())),
            );
        }
        if result.alone > 0 {
            let text = format!(
                "{} done or in an active sprint, so {}.",
                match result.alone {
                    1 => "1 work item is".to_string(),
                    count => format!("{} are", work_items(count)),
                },
                if result.alone == 1 {
                    "it stays"
                } else {
                    "they stay"
                },
            );
            rows.push(Row::Line(text.into()));
        }
        let list = cx.new(|_| Changes {
            rows,
            scroll: VirtualListScrollHandle::new(),
        });
        let nothing = |_: &mut Changes, window: &mut Window, cx: &mut Context<Changes>| {
            window.close_dialog(cx);
        };
        let title = "What the schedule changes";
        show_dialog(title, "", &list, |_, _| false, nothing, window, cx);
    }
}

/// Why something got no place.
fn said(why: &Why, title: &impl Fn(u64) -> String) -> String {
    match why {
        Why::Done => "It is done".into(),
        Why::InActiveSprint => "It is in an active sprint".into(),
        Why::Circle(with) => {
            let with: Vec<String> = with.iter().map(|it| title(*it)).collect();
            match with.is_empty() {
                true => "It waits for itself".into(),
                false => format!("They wait for each other: {}", with.join(", ")),
            }
        }
        Why::WaitsFor(other) => format!("It waits for {}, which got no place", title(*other)),
        Why::NoTeam => "It has no team that is in this plan".into(),
        Why::NoEstimate => "It has no estimate and no dates".into(),
        Why::NoCapacity => "Its team has no capacity".into(),
        Why::TooFar => "It would end more than 104 sprints or weeks from now".into(),
    }
}

enum Row {
    Part(String),
    Item(SharedString),
    Line(SharedString),
}

struct Changes {
    rows: Vec<Row>,
    scroll: VirtualListScrollHandle,
}

impl Render for Changes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sizes: Vec<Size<Pixels>> = self.rows.iter().map(|_| size(px(0.), ROW)).collect();
        let most = (window.viewport_size().height - px(260.)).max(px(120.));
        let height = (ROW * self.rows.len() as f32).min(most);
        let rows = v_virtual_list(
            cx.entity(),
            "schedule-rows",
            Rc::new(sizes),
            |this, range: Range<usize>, _, cx| {
                let muted = cx.roles().text_muted;
                let rows = this.rows.get(range.clone()).unwrap_or_default();
                let rows = range.zip(rows).map(|(at, row)| {
                    let line = h_flex().id(("scheduled", at)).h(ROW).w_full().text_sm();
                    let (text, line) = match row {
                        Row::Part(text) => {
                            let line = line.text_color(muted);
                            let line = line.font_weight(gpui_kit::FontWeight::SEMIBOLD);
                            (SharedString::from(text.clone()), line)
                        }
                        Row::Item(text) => (text.clone(), line),
                        Row::Line(text) => (text.clone(), line.pl_4().text_color(muted)),
                    };
                    line.role(Role::ListItem)
                        .aria_label(text.clone())
                        .test_support()
                        .child(div().min_w_0().child(cut_off("scheduled", text)))
                });
                rows.collect::<Vec<_>>()
            },
        );
        let close = Button::new("close-schedule")
            .label("Close")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_4()
            .child(
                div()
                    .h(height)
                    .child(rows.size_full().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll),
            )
            .child(h_flex().justify_end().child(close))
    }
}

struct ScheduleForm {
    plan: WeakEntity<PlanScreen>,
    has_teams: bool,
    /// Those with a tick. Empty for all work.
    chosen: Vec<u64>,
    sprint: Overwrite,
    team: Overwrite,
    version: Overwrite,
}

impl ScheduleForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (plan, has_teams) = (self.plan.clone(), self.has_teams);
        let allowed = Allowed {
            sprint: self.sprint,
            team: self.team,
            version: self.version,
        };
        let chosen = (!self.chosen.is_empty()).then(|| self.chosen.clone());
        window.close_dialog(cx);
        window.defer(cx, move |_, cx| {
            let _ = plan.update(cx, |plan, cx| match has_teams {
                true => plan.start_schedule(allowed, chosen, cx),
                false => {
                    plan.tab = TEAMS;
                    cx.notify();
                }
            });
        });
    }

    fn choice(
        &self,
        id: &'static str,
        name: &'static str,
        now: Overwrite,
        ways: &'static [(Overwrite, &'static str)],
        set: fn(&mut Self, Overwrite),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = ways.iter().position(|it| it.0 == now);
        let radios = ways.iter().enumerate();
        let radios = radios.map(|(at, it)| {
            let radio = Radio::new(SharedString::from(format!("{id}-{at}")));
            radio.label(it.1)
        });
        let group = RadioGroup::horizontal(id)
            .children(radios)
            .selected_index(on)
            .on_change(cx.listener(move |this, at: &usize, _, cx| {
                set(this, ways[*at].0);
                cx.notify();
            }));
        let field = v_flex().id(name).role(Role::Group).aria_label(name);
        let field = field.gap_1().child(label(name)).child(group);
        field.into_any_element()
    }
}

const WAYS: [(Overwrite, &str); 3] = [
    (Overwrite::Never, "Never"),
    (Overwrite::WhenEmpty, "When it is empty"),
    (Overwrite::Always, "Always"),
];

impl Render for ScheduleForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let note = |id: &'static str, text: String| {
            let note = div().id(id).role(Role::Note).aria_label(text.clone());
            note.test_support().text_sm().child(text)
        };
        if !self.has_teams {
            let text = "This plan has no teams yet. The schedule has to know how much a team can \
                        do in a sprint or week.";
            let go = Button::new("go-to-teams").label("Go to Teams");
            let go = go.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
            return v_flex()
                .gap_4()
                .child(note("no-teams", text.into()))
                .child(buttons(go));
        }
        let about = match self.chosen.len() {
            0 => "All work in this plan".to_string(),
            1 => "1 selected work item".into(),
            count => format!("{count} selected work items"),
        };
        let does = "Each work item with an estimate gets the first place where its team has room, \
                    by rank and after what blocks it. That changes its dates. You see the result \
                    before anything changes.";
        let start = Button::new("start-schedule")
            .label("Make a schedule")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let set_sprint = |this: &mut Self, to| this.sprint = to;
        let set_team = |this: &mut Self, to| this.team = to;
        let set_version = |this: &mut Self, to| this.version = to;
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(note("schedule-what", about).font_weight(gpui_kit::FontWeight::SEMIBOLD))
                    .child(note("schedule-does", does.into()).text_color(muted)),
            )
            .child(self.choice(
                "may-sprint",
                "Change the sprint",
                self.sprint,
                &WAYS,
                set_sprint,
                cx,
            ))
            // Work that has a team keeps it.
            .child(self.choice(
                "may-team",
                "Change the team",
                self.team,
                &WAYS[..2],
                set_team,
                cx,
            ))
            .child(self.choice(
                "may-version",
                "Change the version",
                self.version,
                &WAYS,
                set_version,
                cx,
            ))
            .child(buttons(start))
    }
}
