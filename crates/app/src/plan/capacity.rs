//! How full each sprint or week of a team is, in a strip below the bars that has the same days.

use std::collections::HashSet;

use chrono::{Datelike, Days, NaiveDate};
use gpui_kit::{
    Anchor, AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Pixels, Render, Role, ScrollEvent, ScrollHandle, SharedString, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::plan::{Estimate, Load, Opened, Period, PeriodState, PlanTeam, loads, periods};

use super::{PlanScreen, teams::unit};
use crate::{
    board::card::{shown_key, summary},
    charts::number,
    fields::text,
    shortcuts::CHART,
    theme::{ActiveRoles, track},
    timeline::Timeline,
    ui::{Hint, name as cut_off, problem, section},
};

const ROW: Pixels = px(32.);
/// How much room the strip takes before it scrolls.
const HIGHEST: Pixels = px(176.);
/// How many work items a list in the details has.
const LISTED: usize = 20;
/// Work from before this counts as if it starts there.
const BACK: Days = Days::new(3650);
/// How far past what is in view it is worked out, so scrolling doesn't do that each time.
const AHEAD: Days = Days::new(400);

/// A team with how full its periods are.
struct Lane {
    team: PlanTeam,
    name: String,
    periods: Vec<(Period, Load)>,
}

/// The period that someone looks at.
struct Looked {
    team: String,
    period: String,
    capacity: Entity<InputState>,
    /// What it opened with. Only something else is a change.
    was: String,
    problem: Option<&'static str>,
    _typing: Subscription,
}

pub(super) struct Capacity {
    plan: WeakEntity<PlanScreen>,
    chart: Entity<Timeline>,
    estimate: Estimate,
    lanes: Vec<Lane>,
    /// Which days the lanes have.
    range: Option<(NaiveDate, NaiveDate)>,
    looked: Option<Looked>,
    /// The strip is one tab stop. The arrow keys go from period to period.
    focus: FocusHandle,
    /// The team and period that has it.
    here: Option<(String, String)>,
    scroll: ScrollHandle,
    _watching: Subscription,
}

/// Such as "4 Jan to 17 Jan".
fn days(period: &Period) -> String {
    let text = |day: NaiveDate| day.format("%-d %b").to_string();
    let year = match period.start.year() == period.end.year() {
        true => String::new(),
        false => format!(" {}", period.end.year()),
    };
    format!("{} to {}{year}", text(period.start), text(period.end))
}

fn title(period: &Period) -> String {
    match period.name.trim() {
        "" => days(period),
        name => name.into(),
    }
}

fn state(period: &Period) -> &'static str {
    match period.state {
        PeriodState::Past => "Past",
        PeriodState::Closed => "Closed",
        PeriodState::Active => "Active",
        PeriodState::Future => "Future",
        PeriodState::Projected => "Not in Jira yet",
    }
}

fn is_over(period: &Period) -> bool {
    matches!(period.state, PeriodState::Past | PeriodState::Closed)
}

/// How much too much is planned.
pub(super) fn too_many(period: &Period, load: &Load) -> Option<f64> {
    let over = load.planned - period.capacity;
    // Not a rest of rounding.
    (over >= 0.005 && !is_over(period)).then_some(over)
}

/// Such as "34 of 30, 4 too many".
pub(super) fn words(period: &Period, load: &Load) -> String {
    if is_over(period) {
        return format!("{} done", number(load.done));
    }
    let planned = format!("{} of {}", number(load.planned), number(period.capacity));
    match too_many(period, load) {
        Some(over) => format!("{planned}, {} too many", number(over)),
        None => planned,
    }
}

impl PlanScreen {
    /// Makes the strip, or takes it away, and gives it the work of now.
    pub(super) fn show_capacity(&mut self, cx: &mut Context<Self>) {
        let has_teams = self.plan.as_ref().is_some_and(|it| !it.teams.is_empty());
        if !self.view.capacity || !has_teams || self.opened.is_none() {
            self.capacity = None;
            return;
        }
        let strip = match &self.capacity {
            Some(strip) => strip.clone(),
            None => {
                let (plan, chart) = (cx.weak_entity(), self.chart.clone());
                let strip = cx.new(|cx| {
                    let watching = cx.observe(&chart, |_, _, cx| cx.notify());
                    Capacity {
                        plan,
                        chart,
                        estimate: Estimate::Points,
                        lanes: Vec::new(),
                        range: None,
                        looked: None,
                        focus: cx.focus_handle().tab_stop(true),
                        here: None,
                        scroll: ScrollHandle::new(),
                        _watching: watching,
                    }
                });
                self.capacity = Some(strip.clone());
                strip
            }
        };
        self.fill_capacity(&strip, cx);
    }

    fn fill_capacity(&self, strip: &Entity<Capacity>, cx: &mut Context<Self>) {
        let (Some(plan), Some(opened)) = (&self.plan, self.drawn()) else {
            return;
        };
        let Some(names) = self.area.read(cx).shared_names() else {
            return;
        };
        let today = self.today(cx);
        let seen = self.chart.read(cx).days_in_view(cx);
        let range = range(opened, seen, today);
        let lanes = plan.teams.iter().map(|team| {
            let all = periods(team, plan.estimate, range, &names, today);
            let full = loads(team, &all, opened);
            Lane {
                team: team.clone(),
                name: self.team_name(team, cx),
                periods: all.into_iter().zip(full).collect(),
            }
        });
        let lanes = lanes.collect();
        let estimate = plan.estimate;
        strip.update(cx, |strip, cx| {
            (strip.lanes, strip.range, strip.estimate) = (lanes, Some(range), estimate);
            cx.notify();
        });
    }

    /// Someone gives a period another capacity, or with `None` that of the team.
    fn set_capacity(
        &mut self,
        team: String,
        period: String,
        capacity: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let set = move |plan: &mut super::Plan| {
            let team = plan.teams.iter_mut().find(|it| it.id == team);
            if let Some(team) = team {
                match capacity {
                    Some(capacity) => _ = team.other.insert(period, capacity),
                    None => _ = team.other.remove(&period),
                }
            }
        };
        self.set(set, cx);
    }
}

/// From the first work on, and well past what is in view.
fn range(
    opened: &Opened,
    (first, last): (NaiveDate, NaiveDate),
    today: NaiveDate,
) -> (NaiveDate, NaiveDate) {
    let starts = opened.items.iter().filter_map(|id| {
        let span = opened.spans.get(id)?;
        Some(span.start.or(span.end)?.0)
    });
    let oldest = today - BACK;
    let from = starts.fold(first.min(today), NaiveDate::min).max(oldest);
    let to = last.max(today).checked_add_days(AHEAD);
    (from.min(first), to.unwrap_or(last))
}

impl Capacity {
    fn find(&self, team: &str, period: &str) -> Option<(&Lane, &Period, &Load)> {
        let lane = self.lanes.iter().find(|it| it.team.id == team)?;
        let (period, load) = lane.periods.iter().find(|(it, _)| it.id == period)?;
        Some((lane, period, load))
    }

    #[cfg(test)]
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    #[cfg(test)]
    pub fn has_keyboard(&self, window: &Window) -> Option<String> {
        let (team, period) = self.here.as_ref()?;
        let is_here = self.focus.is_focused(window);
        is_here.then(|| format!("{team} {period}"))
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.looked = None;
        cx.notify();
    }

    fn look(
        &mut self,
        (team, period): (String, String),
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        // What someone typed at another one isn't lost.
        if !self.save(cx) {
            return;
        }
        cx.notify();
        self.here = Some((team.clone(), period.clone()));
        let Some((_, now, _)) = self.find(&team, &period) else {
            return;
        };
        let now = text::write(&serde_json::json!(now.capacity));
        let was = now.clone();
        let capacity = cx.new(|cx| InputState::new(window, cx).default_value(now));
        let listen = |this: &mut Self,
                      _: &Entity<InputState>,
                      event: &InputEvent,
                      _: &mut Window,
                      cx: &mut Context<Self>| match event {
            InputEvent::PressEnter { .. } => {
                if this.save(cx) {
                    this.close(cx);
                }
            }
            InputEvent::Change => {
                if let Some(looked) = &mut this.looked {
                    looked.problem = None;
                }
                cx.notify();
            }
            _ => {}
        };
        let typing = cx.subscribe_in(&capacity, window, listen);
        self.looked = Some(Looked {
            team,
            period,
            capacity,
            was,
            problem: None,
            _typing: typing,
        });
    }

    /// Keeps the capacity that someone typed. `false` when it isn't one.
    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(looked) = &self.looked else {
            return true;
        };
        let Some((lane, period, _)) = self.find(&looked.team, &looked.period) else {
            return true;
        };
        if is_over(period) {
            return true;
        }
        let typed = looked.capacity.read(cx).value().trim().to_string();
        if typed == looked.was {
            return true;
        }
        let (has_other, now) = (lane.team.other.contains_key(&period.id), period.capacity);
        let capacity = match typed.is_empty() {
            true => None,
            false => match text::number(&typed).filter(|it| *it >= 0.) {
                Some(capacity) => Some(capacity),
                None => {
                    if let Some(looked) = &mut self.looked {
                        looked.problem = Some("Enter a number, such as 30");
                    }
                    cx.notify();
                    return false;
                }
            },
        };
        if capacity == Some(now) || (capacity.is_none() && !has_other) {
            return true;
        }
        let (team, period) = (looked.team.clone(), looked.period.clone());
        let plan = self.plan.clone();
        // The plan fills this one again.
        cx.defer(move |cx| {
            let _ = plan.update(cx, |plan, cx| plan.set_capacity(team, period, capacity, cx));
        });
        true
    }

    /// Work items to go to.
    fn list(
        &self,
        id: &'static str,
        heading: String,
        items: &[u64],
        opened: &Opened,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if items.is_empty() {
            return None;
        }
        let rows = items.iter().take(LISTED).map(|item| {
            let item = *item;
            let name = opened.index.item(item).map_or(String::new(), |it| {
                format!("{} {}", shown_key(&it.key), summary(it))
            });
            Button::new(SharedString::from(format!("{id}-{item}")))
                .ghost()
                .small()
                .w_full()
                .accessibility_label(name.clone())
                .child(div().w_full().min_w_0().child(cut_off("work", name)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.save(cx) {
                        return;
                    }
                    this.close(cx);
                    let plan = this.plan.clone();
                    // It draws this strip again.
                    window.defer(cx, move |window, cx| {
                        let _ = plan.update(cx, |plan, cx| {
                            plan.go_to(item, cx);
                            plan.open_card(item, false, window, cx);
                        });
                    });
                }))
        });
        let rows: Vec<_> = rows.collect();
        let more = items.len().saturating_sub(LISTED);
        let more = (more > 0).then(|| {
            let more = div().px_2().text_xs().child(format!("And {more} more"));
            more.text_color(cx.roles().text_muted)
        });
        let list = v_flex().gap_0p5().child(section(heading, cx));
        Some(list.children(rows).children(more).into_any_element())
    }

    /// What opens at a period.
    fn details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let looked = self.looked.as_ref()?;
        let (lane, period, load) = self.find(&looked.team, &looked.period)?;
        let plan = self.plan.upgrade()?;
        let plan = plan.read(cx);
        let names = plan.area.read(cx).shared_names()?;
        let opened = plan.drawn()?.clone();
        let unit = unit(self.estimate);
        let goal = period.sprint().and_then(|id| {
            let all = names.sprints().into_iter().map(|it| it.0);
            all.into_iter().find(|it| it.id == id)?.goal
        });
        // Work without an estimate is there too.
        let mut seen = HashSet::new();
        let items = load.items.iter().map(|it| it.0);
        let items = items.chain(load.finished.iter().copied());
        let items = items.chain(load.no_sprint.iter().chain(&load.no_estimate).copied());
        let mut statuses: Vec<(String, usize)> = Vec::new();
        for item in items.filter(|it| seen.insert(*it)) {
            let status = opened.index.item(item).and_then(|it| it.first("status"));
            let Some(status) = status else { continue };
            let name = names.status_name(&status.id).unwrap_or(&status.name);
            match statuses.iter_mut().find(|it| it.0 == name) {
                Some((_, count)) => *count += 1,
                None => statuses.push((name.into(), 1)),
            }
        }
        let statuses = statuses
            .iter()
            .map(|(name, count)| format!("{name}: {count}"));
        let statuses = statuses.collect::<Vec<_>>().join(", ");
        let grey = cx.roles().text_muted;
        let muted = |text: String| div().text_color(grey).child(text);
        let planned = match is_over(period) {
            true => format!("{} {unit} left open", number(load.planned)),
            false => {
                let (planned, all) = (number(load.planned), number(period.capacity));
                let over = too_many(period, load);
                let over = over.map_or(String::new(), |it| format!(", {} too many", number(it)));
                format!("{planned} of {all} {unit} planned{over}")
            }
        };
        let done = format!("{} {unit} done", number(load.done));
        let about = match period.name.trim() {
            "" => state(period).to_string(),
            _ => format!("{}, {}", state(period), days(period)),
        };
        let has_other = lane.team.other.contains_key(&period.id);
        let capacity = (!is_over(period)).then(|| {
            let input = Input::new(&looked.capacity)
                .small()
                .id("period-capacity")
                .aria_label("Capacity");
            let usual = Button::new("usual-capacity")
                .link()
                .small()
                .label("Use that of the team")
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(looked) = &this.looked {
                        let input = looked.capacity.clone();
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    this.save(cx);
                    this.close(cx);
                }));
            v_flex()
                .gap_1()
                .child(section(format!("Capacity, in {unit}"), cx))
                .child(input)
                .children(looked.problem.map(|it| problem(it, cx)))
                .when(has_other, |it| it.child(h_flex().child(usual)))
        });
        let count = load.no_sprint.len();
        let no_sprint = format!("{count} not in the sprint");
        let count = load.no_estimate.len();
        let no_estimate = format!("{count} without an estimate");
        let no_sprint = self.list("no-sprint", no_sprint, &load.no_sprint, &opened, cx);
        let no_estimate = self.list("no-estimate", no_estimate, &load.no_estimate, &opened, cx);
        let name = format!("{}, {}", lane.name, title(period));
        let details = v_flex()
            .id("period-details")
            .role(Role::Group)
            .aria_label(name)
            .test_support()
            .w(px(320.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .gap_3()
            .text_sm()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title(period)))
                    .child(muted(about))
                    .children(
                        goal.filter(|it| !it.is_empty())
                            .map(|goal| crate::ui::clamped("goal", goal, 4)),
                    )
                    .child(line("planned", planned).test_support())
                    .child(line("done", done).test_support())
                    .when(!statuses.is_empty(), |it| {
                        it.child(line("statuses", statuses).text_color(grey).test_support())
                    }),
            )
            .children(capacity)
            .children(no_sprint)
            .children(no_estimate);
        Some(details.into_any_element())
    }

    fn period(
        &self,
        lane: &Lane,
        (period, load): &(Period, Load),
        (left, right): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let width = (right - left - 2.).max(4.);
        let over = too_many(period, load);
        let full = match (is_over(period), period.capacity > 0.) {
            (true, _) => 0.,
            (_, true) => (load.planned / period.capacity).min(1.) as f32,
            (_, false) => f32::from(load.planned > 0.),
        };
        let long = words(period, load);
        // The words stay in view when the start of the period isn't.
        let hidden = (-left).max(0.);
        let room = width - hidden - 12. - if over.is_some() { 18. } else { 0. };
        let fits = |text: &str| {
            let run = window.text_style().to_run(text.len());
            let size = window.rem_size() * 0.75;
            let line = window
                .text_system()
                .shape_line(text.to_string().into(), size, &[run], None);
            line.width <= px(room)
        };
        let short = number(load.planned);
        let text = match () {
            _ if fits(&long) => long.clone(),
            _ if !is_over(period) && fits(&short) => short,
            _ => String::new(),
        };
        let label = format!(
            "{}, {}: {long} {}",
            lane.name,
            title(period),
            unit(self.estimate)
        );
        let has_icon = width - hidden > 24.;
        // Without room for the icon, a line below it says it, because colour alone doesn't.
        let mark = over.filter(|_| !has_icon).map(|_| {
            let mark = div().absolute().left_0().right_0().bottom_0().h(px(3.));
            mark.bg(roles.warning)
        });
        let icon = over.filter(|_| has_icon).map(|_| {
            let icon = Icon::new(IconName::TriangleAlert).xsmall();
            icon.flex_shrink_0().text_color(roles.warning)
        });
        let fill = div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .rounded(cx.theme().radius)
            .w(relative(full));
        let id = format!("{}-{}", lane.team.id, period.id);
        let at = (lane.team.id.clone(), period.id.clone());
        let is_here = self.here.as_ref() == Some(&at);
        let is_cut = text != long;
        let button = Button::new(SharedString::from(format!("period-{id}")))
            .tab_stop(is_here)
            .when(is_here, |it| it.track_focus(&self.focus))
            .ghost()
            .xsmall()
            .w(px(width))
            .h(px(22.))
            .p_0()
            .justify_start()
            .overflow_hidden()
            .bg(roles.sunken)
            .border_1()
            .border_color(roles.line)
            .accessibility_label(label.clone())
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(fill.bg(match over {
                        Some(_) => roles.warning_tint,
                        None => track(cx),
                    }))
                    .children(mark)
                    .child(
                        h_flex()
                            .relative()
                            .size_full()
                            .pl(px(hidden + 6.))
                            .gap_1()
                            .text_xs()
                            .whitespace_nowrap()
                            .text_color(match (over, is_over(period)) {
                                (Some(_), _) => roles.warning,
                                (_, true) => roles.text_muted,
                                _ => roles.text,
                            })
                            .children(icon)
                            .child(text),
                    ),
            );
        let looked = self.looked.as_ref();
        let looked = looked.filter(|it| it.team == at.0 && it.period == at.1);
        let this = cx.weak_entity();
        let popover = Popover::new(SharedString::from(format!("look-{id}")))
            // Below it is the end of the window.
            .anchor(Anchor::BottomLeft)
            .open(looked.is_some())
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                match is_open {
                    true => this.look(at.clone(), cx, window),
                    // Escape leaves the capacity as it was, a click next to it keeps what is typed.
                    false if window.last_input_was_keyboard() || this.save(cx) => this.close(cx),
                    false => {}
                }
            }))
            .trigger(button.hint(if is_cut { label } else { Default::default() }));
        let popover = popover.when_some(looked, |it, looked| {
            // The capacity of a period that is over isn't there to type in.
            let focus = (!is_over(period)).then(|| looked.capacity.focus_handle(cx));
            it.when_some(focus, |it, focus| it.track_focus(&focus))
                .content(move |_, _, cx| {
                    let details = this.update(cx, |this, cx| this.details(cx)).ok();
                    details
                        .flatten()
                        .unwrap_or_else(|| div().into_any_element())
                })
        });
        div()
            .absolute()
            .top(px(5.))
            .left(px(left + 1.))
            .child(popover)
            .into_any_element()
    }

    /// To another period with an arrow key, which also brings it into view.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if !self.focus.is_focused(window) || key.modifiers.modified() {
            return;
        }
        let Some((team, period)) = &self.here else {
            return;
        };
        let Some(row) = self.lanes.iter().position(|it| it.team.id == *team) else {
            return;
        };
        let periods = &self.lanes[row].periods;
        let Some(at) = periods.iter().position(|(it, _)| it.id == *period) else {
            return;
        };
        let (to, at) = match &*key.key {
            "left" => (row, at.checked_sub(1)),
            "right" => (row, Some(at + 1)),
            "up" | "down" => {
                let to = match &*key.key {
                    "up" => row.checked_sub(1),
                    _ => Some(row + 1),
                };
                let Some(lane) = to.and_then(|it| self.lanes.get(it)) else {
                    return cx.stop_propagation();
                };
                // The one at the same time.
                let start = periods[at].0.start;
                let there = lane.periods.iter().position(|(it, _)| it.end >= start);
                let last = lane.periods.len().checked_sub(1);
                (to.unwrap_or(row), there.or(last))
            }
            _ => return,
        };
        cx.stop_propagation();
        let lane = &self.lanes[to];
        let Some((period, _)) = at.and_then(|it| lane.periods.get(it)) else {
            return;
        };
        self.here = Some((lane.team.id.clone(), period.id.clone()));
        self.scroll.scroll_to_item(to);
        let (first, last) = (period.start, period.end);
        self.chart.update(cx, |chart, cx| {
            let (left, right) = chart.place_of(first, last);
            let past = right - chart.bars_width();
            if left < 0. {
                chart.scroll(left, cx);
            } else if past > 0. {
                chart.scroll(past.min(left), cx);
            }
        });
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let by = event.delta.pixel_delta(px(20.));
        let across = match event.modifiers.shift && by.x == px(0.) {
            true => by.y,
            false => by.x,
        };
        if across != px(0.) {
            cx.stop_propagation();
            self.chart
                .update(cx, |chart, cx| chart.scroll(-f32::from(across), cx));
        }
    }
}

fn line(id: &'static str, text: String) -> gpui_kit::Stateful<gpui_kit::Div> {
    div().id(id).aria_label(text.clone()).child(text)
}

impl Render for Capacity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chart = self.chart.read(cx);
        let (split, width) = (chart.rows_width(), chart.bars_width());
        let seen = chart.days_in_view(cx);
        let places = self.lanes.iter().map(|lane| {
            let places = lane.periods.iter().enumerate().filter_map(|(at, (it, _))| {
                let (left, right) = chart.place_of(it.start, it.end);
                (right > 0. && left < width).then_some((at, (left, right)))
            });
            places.collect::<Vec<_>>()
        });
        let places: Vec<_> = places.collect();
        let in_view = || {
            let lanes = self.lanes.iter().zip(&places);
            lanes.flat_map(|(lane, places)| {
                places.iter().map(move |it| (lane, &lane.periods[it.0].0))
            })
        };
        let is_at = |it: &(String, String)| {
            in_view().any(|(lane, period)| lane.team.id == it.0 && period.id == it.1)
        };
        // Tab always gets to one that is in view.
        if !self.here.as_ref().is_some_and(is_at) {
            let now = in_view().find(|it| it.1.state == PeriodState::Active);
            let now = now.or_else(|| in_view().next());
            self.here = now.map(|(lane, period)| (lane.team.id.clone(), period.id.clone()));
        }
        if self.range.is_some_and(|it| seen.0 < it.0 || seen.1 > it.1) {
            let (plan, this) = (self.plan.clone(), cx.entity());
            cx.defer(move |cx| {
                let _ = plan.update(cx, |plan, cx| plan.fill_capacity(&this, cx));
            });
        }
        let roles = cx.roles();
        let (line, page) = (roles.line, roles.page);
        let lanes = self.lanes.iter().zip(places).map(|(lane, places)| {
            let mut periods: Vec<AnyElement> = Vec::new();
            for (at, place) in places {
                periods.push(self.period(lane, &lane.periods[at], place, window, cx));
            }
            h_flex()
                .id(SharedString::from(format!("lane-{}", lane.team.id)))
                .role(Role::Row)
                .aria_label(lane.name.clone())
                .test_support()
                .h(ROW)
                .flex_shrink_0()
                .child(
                    div()
                        .w(px(split))
                        .flex_shrink_0()
                        .px_4()
                        .text_sm()
                        .child(cut_off("lane", lane.name.clone())),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h_full()
                        .overflow_hidden()
                        .border_l_1()
                        .border_color(line)
                        .children(periods),
                )
        });
        let lanes: Vec<_> = lanes.collect();
        let about = format!("Capacity, in {}", unit(self.estimate));
        let about = div().px_4().pt_1().text_xs().child(about);
        v_flex()
            .id("capacity")
            .role(Role::Group)
            .aria_label("Capacity")
            .test_support()
            .flex_shrink_0()
            .key_context(CHART)
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_wheel))
            .border_t_1()
            .border_color(line)
            .bg(page)
            .child(about.text_color(roles.text_muted))
            .child(
                v_flex()
                    .id("lanes")
                    .max_h(HIGHEST)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(lanes),
            )
    }
}

/// What nobody can see in a test that only looks at labels.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_is_too_much() {
        let day = |text: &str| text.parse().unwrap();
        let mut period = Period {
            id: "sprint:1".into(),
            name: String::new(),
            state: PeriodState::Future,
            start: day("2027-01-04"),
            end: day("2027-01-17"),
            capacity: 30.,
        };
        let mut load = Load {
            planned: 34.,
            done: 5.,
            ..Load::default()
        };
        assert_eq!(words(&period, &load), "34 of 30, 4 too many");
        load.planned = 30.;
        assert_eq!(words(&period, &load), "30 of 30");
        period.state = PeriodState::Closed;
        assert_eq!(words(&period, &load), "5 done");
        assert_eq!(title(&period), "4 Jan to 17 Jan");
    }
}
