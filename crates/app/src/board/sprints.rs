//! What someone can do with a sprint, above the board and in the backlog. The main window does it,
//! in [`sprints`](crate::sprints).

use chrono::Local;
use gpui_kit::{
    Anchor, AnyElement, App, Context, FontWeight, IntoElement, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{self, List, ListKind, Load},
    board::{BoardSettings, BoardView, Filters, Sprint},
    sprints::{Completing, completing, last_column},
};

use super::{BoardArea, BoardEvent, backlog::amount, days_left};
use crate::{
    releases::{OFFLINE, work_items},
    theme::ActiveRoles,
    ui::{self, Hint, name},
};

/// More people than this are a number.
const FACES: usize = 4;
const NO_WORK: &str = "Add work items to this sprint first";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Top,
    Up,
    Down,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SprintAct {
    Create,
    Start(u64),
    Complete(u64),
    Edit(u64),
    /// The same, starting at the dates.
    AddDates(u64),
    Move(u64, To),
    Workload(u64),
    Burndown(u64),
    Report(u64),
    /// In the browser, because Jira has no API for it.
    Reopen(u64),
    Delete(u64),
}

impl SprintAct {
    /// Whether it changes something in Jira.
    pub fn needs_jira(self) -> bool {
        !matches!(
            self,
            SprintAct::Workload(_)
                | SprintAct::Burndown(_)
                | SprintAct::Report(_)
                | SprintAct::Reopen(_)
        )
    }

    pub fn icon(self) -> IconName {
        match self {
            SprintAct::Create => IconName::Plus,
            SprintAct::Start(_) => IconName::Play,
            SprintAct::Complete(_) => IconName::Check,
            SprintAct::Edit(_) | SprintAct::AddDates(_) => IconName::Pencil,
            SprintAct::Move(_, To::Top | To::Up) => IconName::ArrowUp,
            SprintAct::Move(..) => IconName::ArrowDown,
            SprintAct::Workload(_) => IconName::User,
            SprintAct::Burndown(_) => IconName::TrendingDown,
            SprintAct::Report(_) => IconName::List,
            SprintAct::Reopen(_) => IconName::ExternalLink,
            SprintAct::Delete(_) => IconName::Trash,
        }
    }
}

pub enum State {
    Active,
    Future,
    Closed,
}

/// Something to do, and whether that can be done now.
pub struct Offered {
    pub act: SprintAct,
    pub label: &'static str,
    pub can: bool,
}

/// Below this width the line above the board leaves its button to the menu.
const NARROW: f32 = 480.;

/// What the board and the backlog have to know about sprints. The main window says it.
#[derive(Default)]
pub(super) struct Sprints {
    /// The space of the board, for when it has no work items that say so.
    pub space: Option<String>,
    /// Whether this person may change them.
    pub may: bool,
    /// The one that is being made or moved, so doing that again has to wait.
    pub busy: Option<SprintAct>,
}

/// Such as "Kim: 4 work items, 13 points".
pub fn load_text(load: &Load, field: Option<&str>) -> String {
    let who = load.person.as_ref().map_or("Unassigned", |it| &it.name);
    let estimate = field.map(|field| format!(", {}", amount(load.estimate, field)));
    let items = work_items(load.items);
    format!("{who}: {items}{}", estimate.unwrap_or_default())
}

impl BoardArea {
    pub fn set_board_space(&mut self, space: Option<String>) {
        self.sprints.space = space;
    }

    /// While one is being made or moved.
    pub fn set_sprints_busy(&mut self, busy: Option<SprintAct>, cx: &mut Context<Self>) {
        self.sprints.busy = busy;
        cx.notify();
    }

    pub fn are_sprints_busy(&self) -> bool {
        self.sprints.busy.is_some()
    }

    /// The settings of the open board, when it does sprints.
    pub fn sprint_settings(&self) -> Option<&BoardSettings> {
        let settings = self.open.as_ref()?.settings.as_ref()?;
        settings.kind.has_sprints().then_some(settings)
    }

    pub fn may_sprints(&self) -> bool {
        self.sprints.may && self.sprint_settings().is_some()
    }

    /// Everything in a sprint of this board, whatever is filtered, and the field of its estimates.
    pub fn list_of_sprint(&self, id: u64) -> Option<(List, Option<String>)> {
        let settings = self.sprint_settings()?;
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let open = self.open.as_ref()?;
        let view = BoardView {
            filters: Filters {
                // Otherwise one that is only on the page because of its filter isn't in here.
                sprints: vec![id],
                ..Filters::default()
            },
            ..open.lasting_view()
        };
        let now = (self.clock)();
        let page = backlog::build(settings, &view, index, names, &open.answers, now);
        let mut lists = page.lists.into_iter();
        let list = lists.find(|it| it.kind == ListKind::Sprint(id))?;
        Some((list, page.estimate))
    }

    /// What completing a sprint does, and how much work of other boards is in it.
    pub fn completing(&self, id: u64) -> Option<(Completing, usize)> {
        let (list, _) = self.list_of_sprint(id)?;
        let last = last_column(&self.sprint_settings()?.columns);
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        Some((completing(&list, last, index, names), list.elsewhere))
    }

    /// The future sprints that this one can change places with, and where it is among them.
    pub fn future_order(&self, id: u64) -> Option<(Vec<u64>, usize)> {
        let sprints = self.sprint_settings()?.sprints.iter();
        let order: Vec<u64> = sprints.filter(|it| !it.active).map(|it| it.id).collect();
        let at = order.iter().position(|it| *it == id)?;
        Some((order, at))
    }

    /// What someone can do with a sprint, in the order of the menu. What they may not isn't there.
    pub fn offered(&self, id: u64, state: &State) -> Vec<Offered> {
        let may = self.may_sprints();
        let online = !self.is_offline();
        let mut all = Vec::new();
        let mut add = |act: SprintAct, label, can: bool| {
            if may || !act.needs_jira() && !matches!(act, SprintAct::Reopen(_)) {
                let can = can && (online || !act.needs_jira());
                all.push(Offered { act, label, can });
            }
        };
        match state {
            State::Active => add(SprintAct::Complete(id), "Complete sprint…", true),
            State::Future => add(SprintAct::Start(id), "Start sprint…", self.has_work(id)),
            State::Closed => add(SprintAct::Reopen(id), "Reopen in browser", true),
        }
        add(SprintAct::Edit(id), "Edit sprint…", true);
        if let (State::Future, Some((order, at))) = (state, self.future_order(id)) {
            let can = !self.are_sprints_busy();
            if at > 0 {
                add(SprintAct::Move(id, To::Up), "Move sprint up", can);
                add(SprintAct::Move(id, To::Top), "Move sprint to top", can);
            }
            if at + 1 < order.len() {
                add(SprintAct::Move(id, To::Down), "Move sprint down", can);
                add(
                    SprintAct::Move(id, To::Bottom),
                    "Move sprint to bottom",
                    can,
                );
            }
        }
        if !matches!(state, State::Closed) {
            add(SprintAct::Workload(id), "Workload", true);
        }
        if !matches!(state, State::Future) {
            add(SprintAct::Burndown(id), "Burndown chart", true);
        }
        if matches!(state, State::Closed) {
            add(SprintAct::Report(id), "Sprint report", true);
        }
        add(SprintAct::Delete(id), "Delete sprint…", true);
        all
    }

    /// Whether there is something in it, also from other boards. Jira wants that before it starts.
    fn has_work(&self, id: u64) -> bool {
        let lists = self.page().map(|page| &page.lists);
        let list = lists.and_then(|it| it.iter().find(|it| it.kind == ListKind::Sprint(id)));
        match list {
            Some(list) => list.count() > 0,
            None => self.list_of_sprint(id).is_some_and(|it| it.0.count() > 0),
        }
    }

    /// The menu of a sprint that isn't closed.
    pub(super) fn sprint_menu(
        &self,
        sprint: &Sprint,
        tab_stop: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (area, id, active) = (cx.entity().downgrade(), sprint.id, sprint.active);
        Button::new(("sprint-menu", id))
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .loading(matches!(self.sprints.busy, Some(SprintAct::Move(moved, _)) if moved == id))
            .tab_stop(tab_stop)
            .accessibility_label(format!("More actions for {}", sprint.name))
            .hint("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                let Some(this) = area.upgrade() else {
                    return menu;
                };
                let state = if active { State::Active } else { State::Future };
                let offered = this.read(cx).offered(id, &state);
                let is_offline = this.read(cx).is_offline();
                let is_empty = !active && !this.read(cx).has_work(id);
                let may = this.read(cx).may_sprints();
                let has_changes = offered.iter().any(|it| it.act.needs_jira());
                let menu = menu.when(is_offline && has_changes, |menu| menu.label(OFFLINE));
                let menu = menu.when(is_empty && may && !is_offline, |menu| menu.label(NO_WORK));
                let mut was = None;
                offered.into_iter().fold(menu, |menu, it| {
                    let part = part_of(it.act);
                    let is_other = was.replace(part).is_some_and(|was| was != part);
                    let menu = menu.when(is_other, PopupMenu::separator);
                    let is_first_move = is_other && part == 1;
                    let menu = menu.when(is_first_move, |menu| {
                        menu.label("Moves on every board that has it")
                    });
                    let (area, act) = (area.clone(), it.act);
                    let item = PopupMenuItem::new(it.label).disabled(!it.can);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = area.update(cx, |_, cx| cx.emit(BoardEvent::Sprint(act)));
                    }))
                })
            })
    }

    /// "Start sprint" or "Complete sprint", for who may do that.
    pub(super) fn sprint_button(&self, sprint: &Sprint, cx: &mut Context<Self>) -> Option<Button> {
        if !self.may_sprints() {
            return None;
        }
        let (act, label) = match sprint.active {
            true => (SprintAct::Complete(sprint.id), "Complete sprint"),
            false => (SprintAct::Start(sprint.id), "Start sprint"),
        };
        let why = match () {
            _ if self.is_offline() => Some(OFFLINE),
            _ if !sprint.active && !self.has_work(sprint.id) => Some(NO_WORK),
            _ => None,
        };
        let button = Button::new(("sprint-button", sprint.id))
            .small()
            .label(label)
            .accessibility_label(match why {
                Some(why) => format!("{label} {}. {why}", sprint.name),
                None => format!("{label} {}", sprint.name),
            })
            .disabled(why.is_some())
            .when_some(why, |button, why| button.tooltip(why))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(BoardEvent::Sprint(act))));
        Some(button)
    }

    /// Opens the dates of a sprint that has none.
    pub(super) fn add_dates(&self, sprint: &Sprint, cx: &mut Context<Self>) -> Option<Button> {
        let has_none = sprint.start.is_none() && sprint.end.is_none();
        if !has_none || !self.may_sprints() {
            return None;
        }
        let (id, is_offline) = (sprint.id, self.is_offline());
        let button = Button::new(("add-dates", id))
            .link()
            .xsmall()
            .label("Add dates")
            .accessibility_label(format!("Add dates to {}", sprint.name))
            .disabled(is_offline)
            .when(is_offline, |button| button.tooltip(OFFLINE))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(BoardEvent::Sprint(SprintAct::AddDates(id)));
            }));
        Some(button)
    }

    /// "Create sprint" next to the name of the backlog.
    pub(super) fn create_sprint_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if !self.may_sprints() {
            return None;
        }
        let is_offline = self.is_offline();
        let button = Button::new("create-sprint")
            .small()
            // Turns while it is made, without making the button wider.
            .icon(IconName::Plus)
            .label("Create sprint")
            .loading(self.sprints.busy == Some(SprintAct::Create))
            .disabled(is_offline)
            .when(is_offline, |button| button.tooltip(OFFLINE))
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(BoardEvent::Sprint(SprintAct::Create));
            }));
        Some(button)
    }

    /// Who has work in a sprint, the most first.
    pub(super) fn faces(&self, list: &List, field: Option<&str>, cx: &App) -> Option<AnyElement> {
        if list.people.is_empty() {
            return None;
        }
        let face = |at: usize, load: &Load| {
            let text = SharedString::from(load_text(load, field));
            let who = load.person.as_ref().map(|it| it.name.to_string().into());
            div()
                .id(("face", at))
                .role(Role::Image)
                .aria_label(text.clone())
                .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
                .child(ui::person(who, cx))
                .test_support()
        };
        // One more is as wide as the number.
        let shown = match list.people.len() {
            count if count <= FACES + 1 => count,
            _ => FACES,
        };
        let (first, rest) = list.people.split_at(shown);
        let faces: Vec<_> = first
            .iter()
            .enumerate()
            .map(|(at, it)| face(at, it))
            .collect();
        let rest = (!rest.is_empty()).then(|| {
            let all: Vec<_> = rest.iter().map(|it| load_text(it, field)).collect();
            let text = SharedString::from(all.join("\n"));
            div()
                .id("other-faces")
                .role(Role::Note)
                .aria_label(text.replace('\n', ", "))
                .px_1()
                .text_color(cx.roles().text_muted)
                .child(format!("+{}", rest.len()))
                .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
                .test_support()
        });
        let faces = h_flex().flex_shrink_0().gap_0p5().children(faces);
        Some(faces.children(rest).into_any_element())
    }

    /// Name, end and goal of the active sprints, above the cards.
    pub(super) fn active_sprints(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.sprint_settings()?;
        settings.active_sprints().next()?;
        let muted = cx.roles().text_muted;
        let today = Local::now().date_naive();
        // Before the first frame nobody knows. When it is narrow, the menu has it.
        let room = self.groups.room.get();
        let has_button = room == px(0.) || room >= px(NARROW);
        let lines = settings.active_sprints().map(|sprint| {
            let end = sprint.end.map(|end| end.with_timezone(&Local).date_naive());
            let goal = sprint.goal.as_deref().unwrap_or_default().trim();
            let goal = (!goal.is_empty()).then(|| name("goal", goal.replace('\n', " ")));
            h_flex()
                .id(("sprint", sprint.id))
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .min_w(px(80.))
                        .max_w(px(320.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name("name", sprint.name.clone())),
                )
                .children(end.map(|end| {
                    div()
                        .min_w_0()
                        .text_color(muted)
                        .child(name("days-left", days_left(end, today)))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml_2()
                        .text_color(muted)
                        .children(goal),
                )
                .children(has_button.then(|| self.sprint_button(sprint, cx)).flatten())
                .child(self.sprint_menu(sprint, true, cx))
                .test_support()
        });
        let lines: Vec<_> = lines.collect();
        let lines = v_flex()
            .flex_shrink_0()
            .px_4()
            .pb_2()
            .gap_1()
            .children(lines);
        Some(lines.into_any_element())
    }
}

/// The parts of the menu, which have a line between them.
fn part_of(act: SprintAct) -> usize {
    match act {
        SprintAct::Move(..) => 1,
        SprintAct::Workload(_) | SprintAct::Burndown(_) | SprintAct::Report(_) => 2,
        SprintAct::Delete(_) => 3,
        _ => 0,
    }
}
