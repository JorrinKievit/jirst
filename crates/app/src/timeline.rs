//! A timeline: the rows of a [`WorkTable`] on the left, and a bar for each of them on the right.
//! It doesn't know where the work comes from, and saves nothing itself. Whoever has it hands in
//! the dates, and gets what someone changes.

pub(crate) mod axis;
mod bars;
mod drag;
pub(crate) mod lines;
mod picture;
pub(crate) mod settings;

use std::{
    collections::{HashMap, HashSet},
    env,
    path::PathBuf,
    rc::Rc,
    time::Instant,
};

use chrono::{NaiveDate, Utc};
use gpui_kit::{
    AnyElement, AvailableSpace, Bounds, ClickEvent, Context, CursorStyle, Entity, EventEmitter,
    FocusHandle, IntoElement, KeyContext, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, Role, ScrollEvent, StyleRefinement, Subscription, WeakEntity,
    Window,
    base::TestSupportExt,
    canvas,
    component::{ElementExt, h_flex, scroll::Scrollbar, v_flex},
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    board::{CardColour, Sprint},
    edits::Step,
    facts::Named,
    files,
    spans::{DateRules, Grip, Span},
    timeline::{Dependencies, DragFrom, TimelineView, Zoom, drag as steps_of, next_sprint},
};

pub(crate) use self::bars::category;
pub use self::bars::progress;
#[cfg(test)]
pub use self::picture::{Wanted, png};
use self::{
    axis::{date, day_width, number, units},
    drag::Held,
    lines::{Joining, Looking, Net},
    settings::Period,
};
use crate::{
    all_work::table::{ROW, WorkTable},
    board::BoardArea,
    plan::Marks,
    shell::Shell,
    shortcuts::{
        BARS, BarEarlier, BarLater, EndEarlier, EndLater, NextCard, OpenBar, PreviousCard,
        ScrollEarlier, ScrollLater, TIMELINE,
    },
    theme::ActiveRoles,
};

/// The height of a line above the bars.
const LINE: Pixels = px(24.);
/// How much room the rows keep.
const NARROWEST: f32 = 200.;
/// How much room the bars keep. The tools fit in it.
const NARROWEST_BARS: f32 = 300.;
/// How much of a bar is in view when the keyboard goes there, in pixels.
const EDGE: f32 = 64.;
/// How far someone scrolls before it zooms, in pixels.
const NOTCH: f32 = 30.;
/// From near to far.
const ZOOMS: [Zoom; 4] = [Zoom::Weeks, Zoom::Months, Zoom::Quarters, Zoom::Years];

/// What a timeline shows next to its rows.
#[derive(Clone, Default)]
pub struct TimelineData {
    /// The dates of everything that could move along, also what has no row.
    pub spans: HashMap<u64, Span>,
    /// The dates of the other ends of links. Those never move along.
    pub elsewhere: HashMap<u64, Span>,
    /// `start` is empty on a site without such a field.
    pub rules: Option<DateRules>,
    /// Those of the board, and whether they are closed.
    pub sprints: Vec<(Sprint, bool)>,
    pub sprint_days: HashMap<u64, (NaiveDate, NaiveDate)>,
    pub versions: Vec<OnTop>,
    /// Everything that counts for the progress of a sprint or version.
    pub scope: Vec<u64>,
    /// The ids of the spaces in which this person can't change dates.
    pub fixed: HashSet<String>,
    /// And those in which they can't link work items.
    pub unlinkable: HashSet<String>,
    pub links: Dependencies,
    /// Only in a plan: what it changed and what is wrong there.
    pub marks: Option<Rc<Marks>>,
    /// The fields that the dates come from there.
    pub dated_by: Vec<String>,
    /// Where bars were before a schedule that nobody accepted yet.
    pub before: HashMap<u64, Span>,
    /// The sprints of boards that a plan doesn't have.
    pub outside: HashSet<u64>,
    /// Whether the capacity of teams shows, and whether there are any. `None` outside a plan.
    pub capacity: Option<(bool, bool)>,
    /// The team of each work item there, for [`TEAM`](jirst_core::plan::TEAM).
    pub teams: HashMap<u64, Named>,
}

/// A sprint or version above the bars.
#[derive(Clone)]
pub struct OnTop {
    /// Different for each.
    pub id: String,
    /// The field that says whether a work item is in it, and the ids there. A release over several
    /// spaces has one for each.
    pub field: String,
    pub values: Vec<String>,
    pub name: String,
    pub about: String,
    pub first: Option<NaiveDate>,
    pub last: NaiveDate,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Active,
    Future,
    Closed,
    Released,
    Unreleased,
    /// It should have been out.
    Overdue,
}

pub enum TimelineEvent {
    /// Someone moved this one, and these are the edits, also those of its children. The bar stays
    /// where it was dropped until the next [`Timeline::show`].
    Change { item: u64, steps: Vec<Step> },
    /// Someone drew this link.
    Link(Box<Step>),
    /// Someone wants to take away the link with this id. `item` is at one of its ends.
    Unlink { item: u64, link: String },
    /// Someone wants to see it in another way.
    View(Box<TimelineView>),
    /// The line between the rows and the bars is somewhere else.
    Split(f32),
    /// Someone wants to see how full the teams are, or not any more.
    Capacity(bool),
}

pub struct Timeline {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    table: Entity<WorkTable>,
    view: TimelineView,
    data: Rc<TimelineData>,
    /// The values that have a colour, when bars are coloured by a field.
    values: Vec<(Named, CardColour)>,
    /// Of the bars.
    focus: FocusHandle,
    /// The day at the left edge of the bars. `None` until someone sees them.
    left: Option<f64>,
    /// Where the bars were drawn.
    bounds: Bounds<Pixels>,
    /// How wide the rows and bars are together, and the rows alone.
    total: f32,
    split: f32,
    /// Where the line between them was taken.
    splitting: Option<f32>,
    held: Option<Held>,
    is_pulling: bool,
    /// The last press closed a menu or a field, so it isn't for what lies below that.
    closed_menu: bool,
    /// Whether it was a key that brought the focus to the bars.
    has_keyboard: bool,
    /// What the keyboard moved. It stays in view.
    follow: Option<(u64, Grip)>,
    /// What was scrolled since it zoomed.
    wheel: f32,
    period: Option<Period>,
    /// Which rows the links are between. `None` when that has to be worked out again.
    net: Option<Net>,
    /// What shows when every row is open. Empty while they all are.
    below: HashSet<u64>,
    /// The first link of the line under the pointer.
    over_link: Option<usize>,
    looking: Option<Looking>,
    joining: Option<Joining>,
    /// Only the rows of its plan show.
    pub is_hidden: bool,
    /// Where a picture goes.
    pub(crate) downloads: Option<PathBuf>,
    _listening: Subscription,
}

impl EventEmitter<TimelineEvent> for Timeline {}

impl Timeline {
    pub fn new(
        shell: WeakEntity<Shell>,
        area: Entity<BoardArea>,
        table: Entity<WorkTable>,
        view: TimelineView,
        split: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Timeline {
        // Someone went to another window with a bar in the hand.
        let listening = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.let_go(cx);
            }
        });
        Timeline {
            shell,
            area,
            table,
            view,
            data: Rc::default(),
            values: Vec::new(),
            focus: cx.focus_handle().tab_stop(true),
            left: None,
            bounds: Bounds::default(),
            total: 0.,
            split,
            splitting: None,
            held: None,
            is_pulling: false,
            closed_menu: false,
            has_keyboard: false,
            follow: None,
            wheel: 0.,
            period: None,
            net: None,
            below: HashSet::new(),
            over_link: None,
            looking: None,
            joining: None,
            is_hidden: false,
            downloads: files::downloads(),
            _listening: listening,
        }
    }

    /// Shows these dates beside the rows that the table has now. A bar in the hand stays there.
    pub fn show(&mut self, view: TimelineView, data: TimelineData, cx: &mut Context<Self>) {
        if self.view.zoom != view.zoom {
            self.keep_place(None, view.zoom, cx);
        }
        (self.view, self.data) = (view, Rc::new(data));
        (self.net, self.over_link) = (None, None);
        self.values = self.values_of(cx);
        self.follow_data(cx);
        if let Some((item, grip)) = self.follow.take() {
            self.show_bar(item, grip, cx);
        }
        cx.notify();
    }

    /// Says what would have a row when nothing is closed.
    pub fn set_below(&mut self, below: HashSet<u64>, cx: &mut Context<Self>) {
        if self.below != below {
            (self.below, self.net) = (below, None);
            cx.notify();
        }
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        if let Some(held) = &mut self.held {
            held.is_real(was, id);
        }
        if let Some(joining) = self.joining.as_mut().filter(|it| it.item == was) {
            joining.item = id;
        }
        cx.notify();
    }

    fn today(&self, cx: &gpui_kit::App) -> NaiveDate {
        let names = self.area.read(cx).names();
        let now = Utc::now();
        names.map_or(now.date_naive(), |names| {
            now.with_timezone(&names.zone()).date_naive()
        })
    }

    fn day_width(&self) -> f64 {
        day_width(self.view.zoom, self.width())
    }

    fn width(&self) -> f32 {
        self.bounds.size.width.into()
    }

    /// How far from the left edge of the bars a day starts.
    fn x(&self, day: i64) -> f32 {
        ((day as f64 - self.left.unwrap_or_default()) * self.day_width()) as f32
    }

    /// The day at this place in the window, with a part of it.
    fn day_at(&self, x: Pixels) -> f64 {
        let from_left = f64::from(f32::from(x - self.bounds.left()));
        self.left.unwrap_or_default() + from_left / self.day_width()
    }

    /// Goes to a zoom with the day at `x` where it is, counted from the left edge of the bars.
    /// Without one that is the middle.
    fn keep_place(&mut self, x: Option<f32>, zoom: Zoom, _: &mut Context<Self>) {
        let x = f64::from(x.unwrap_or(self.width() / 2.));
        let day = self.left.map(|left| left + x / self.day_width());
        self.left = match zoom {
            Zoom::Range(first, _) => Some(number(first) as f64),
            _ => day.map(|day| day - x / day_width(zoom, self.width())),
        };
        self.view.zoom = zoom;
    }

    pub fn zoom(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.zoom_at(None, zoom, cx);
    }

    fn zoom_at(&mut self, x: Option<f32>, zoom: Zoom, cx: &mut Context<Self>) {
        if self.view.zoom != zoom {
            self.keep_place(x, zoom, cx);
            self.change_view(|_| {}, cx);
        }
    }

    fn change_view(&mut self, change: impl FnOnce(&mut TimelineView), cx: &mut Context<Self>) {
        change(&mut self.view);
        cx.emit(TimelineEvent::View(Box::new(self.view.clone())));
        cx.notify();
    }

    /// Puts today a third from the left.
    pub fn go_to_today(&mut self, cx: &mut Context<Self>) {
        self.go_to(self.today(cx), cx);
    }

    #[cfg(test)]
    pub fn versions_now(&self) -> Vec<(String, NaiveDate)> {
        let all = self.data.versions.iter();
        all.map(|it| (it.name.clone(), it.last)).collect()
    }

    /// Scrolls to the bar of a work item.
    pub fn bring(&mut self, item: u64, cx: &mut Context<Self>) {
        self.show_bar(item, Grip::Whole, cx);
    }

    fn go_to(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        let third = f64::from(self.width()) / 3. / self.day_width();
        self.left = Some(number(day) as f64 - third);
        cx.notify();
    }

    /// Where these days are, from the left edge of the bars.
    pub fn place_of(&self, first: NaiveDate, last: NaiveDate) -> (f32, f32) {
        (self.x(number(first)), self.x(number(last) + 1))
    }

    pub fn bars_width(&self) -> f32 {
        self.width()
    }

    /// How wide the rows beside the bars are.
    pub fn rows_width(&self) -> f32 {
        match self.total > 0. {
            true => self.fitting(self.split),
            false => self.split,
        }
    }

    pub fn scroll(&mut self, pixels: f32, cx: &mut Context<Self>) {
        if let Some(left) = &mut self.left {
            *left += f64::from(pixels) / day_width(self.view.zoom, self.bounds.size.width.into());
            // Beyond this no calendar has a day.
            *left = left.clamp(0., 3_000_000.);
            self.stop_looking();
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let by = event.delta.pixel_delta(px(20.));
        let (mut x, mut y) = (f32::from(by.x), f32::from(by.y));
        if event.modifiers.secondary(cx) {
            self.wheel += y;
            if self.wheel.abs() < NOTCH {
                return;
            }
            let closer = std::mem::take(&mut self.wheel) > 0.;
            let now = self.day_width();
            let widths = ZOOMS.map(|zoom| (zoom, day_width(zoom, 0.)));
            let next = match closer {
                true => widths.iter().rev().find(|(_, width)| *width > now),
                false => widths.iter().find(|(_, width)| *width < now),
            };
            if let Some((zoom, _)) = next {
                let x = f32::from(event.position.x - self.bounds.left());
                self.zoom_at(Some(x), *zoom, cx);
            }
            return;
        }
        if event.modifiers.shift && x == 0. {
            (x, y) = (y, 0.);
        }
        if x.abs() > y.abs() {
            self.scroll(-x, cx);
        } else {
            self.stop_looking();
            self.table.update(cx, |table, cx| table.scroll_by(y, cx));
        }
    }

    fn drag_from<'a>(
        &'a self,
        spans: &'a HashMap<u64, Span>,
        cx: &'a gpui_kit::App,
    ) -> Option<DragFrom<'a>> {
        let area = self.area.read(cx);
        Some(DragFrom {
            spans,
            rules: self.data.rules.as_ref()?,
            index: area.index()?,
            names: area.names()?,
            sprints: &self.data.sprint_days,
            by: self.view.by,
        })
    }

    fn is_fixed(&self, item: u64, cx: &gpui_kit::App) -> bool {
        let index = self.area.read(cx).index();
        let space = index.and_then(|index| index.item(item)?.first("project"));
        space.is_some_and(|space| self.data.fixed.contains(&*space.id))
    }

    /// Whether this person can give a work item other dates here.
    fn can_change(&self, item: u64, cx: &gpui_kit::App) -> bool {
        let Some(from) = self.drag_from(&self.data.spans, cx) else {
            return false;
        };
        let Some(facts) = from.index.item(item) else {
            return false;
        };
        // Jira keeps a sub-task in the sprint of its parent.
        !self.is_fixed(item, cx) && !(from.goes_by_sprint(facts) && from.level(facts) < 0)
    }

    /// The lines above the bars, without the days: one for each row of sprints or versions.
    fn on_top(
        &self,
        day_width: f64,
        cx: &gpui_kit::App,
    ) -> Vec<(&'static str, Vec<OnTop>, Vec<usize>)> {
        let lanes = |all: &[OnTop], width: f64| {
            let places = all.iter().map(|it| {
                let last = number(it.last) as f64;
                match it.first {
                    Some(first) => (number(first) as f64, last + 1.),
                    // A dot with its name beside it.
                    None => (
                        last,
                        last + (30. + 7. * it.name.chars().count() as f64) / width,
                    ),
                }
            });
            axis::lanes(&places.collect::<Vec<_>>())
        };
        let mut lines = Vec::new();
        let sprints = self.sprints_on_top(cx);
        for (name, shows, all) in [
            ("Sprints", self.view.sprints, sprints),
            ("Releases", self.view.versions, self.data.versions.clone()),
        ] {
            if shows && !all.is_empty() {
                let lanes = lanes(&all, day_width);
                lines.push((name, all, lanes));
            }
        }
        lines
    }

    fn sprints_on_top(&self, cx: &gpui_kit::App) -> Vec<OnTop> {
        let names = self.area.read(cx).names();
        let Some(field) = names.and_then(|names| names.sprint_field()) else {
            return Vec::new();
        };
        let all = self.data.sprints.iter().filter_map(|(sprint, is_closed)| {
            let (first, last) = self.data.sprint_days.get(&sprint.id)?;
            Some(OnTop {
                id: format!("sprint-{}", sprint.id),
                field: field.into(),
                values: vec![sprint.id.to_string()],
                name: sprint.name.clone(),
                about: sprint.goal.clone().unwrap_or_default(),
                first: Some(*first),
                last: *last,
                state: match (is_closed, sprint.active) {
                    (true, _) => State::Closed,
                    (_, true) => State::Active,
                    _ => State::Future,
                },
            })
        });
        all.collect()
    }

    /// The bars, once it is known where they go.
    fn place_bars(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let started = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        if self.bounds != bounds {
            let was = self.width();
            self.bounds = bounds;
            // What is above the bars was drawn for another width.
            if was != self.width() {
                cx.notify();
            }
        }
        if self.left.is_none() {
            match self.view.zoom {
                Zoom::Range(first, _) => self.left = Some(number(first) as f64),
                _ => self.go_to_today(cx),
            }
        }
        self.follow_links(cx);
        let mut all = self.draw(cx);
        let room = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        all.prepaint_as_root(bounds.origin, room, window, cx);
        if let Some(started) = started {
            println!(
                "timeline: {:.1} ms",
                started.elapsed().as_secs_f32() * 1000.
            );
        }
        all
    }

    /// Listens to the pointer everywhere in the window, mostly while something is in the hand.
    fn listen(this: &Entity<Self>, window: &mut Window, cx: &mut gpui_kit::App) {
        let pressing = this.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
            if phase.capture() {
                // A menu has the keyboard while it is open, and so has the field of a calendar.
                let places = window.context_stack();
                let is_open = |it: &KeyContext| {
                    ["PopoverContent", "PopupMenu", "FieldEditor"]
                        .iter()
                        .any(|name| it.contains(name))
                };
                let has_menu = places.iter().any(is_open);
                pressing.update(cx, |this, _| this.closed_menu = has_menu);
            }
        });
        let it = this.read(cx);
        let cursor = match (&it.splitting, &it.held) {
            (Some(_), _) => Some(CursorStyle::ResizeLeftRight),
            (_, Some(held)) => held.cursor(),
            _ if it.joining.is_some() => Some(CursorStyle::Crosshair),
            _ if it.over_link.is_some() => {
                return window.set_window_cursor_style(CursorStyle::PointingHand);
            }
            _ => return,
        };
        if let Some(cursor) = cursor {
            window.set_window_cursor_style(cursor);
        }
        let moving = this.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() {
                moving.update(cx, |this, cx| this.move_to(event.position, window, cx));
            }
        });
        let ending = this.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                ending.update(cx, |this, cx| {
                    if this.splitting.take().is_some() {
                        cx.emit(TimelineEvent::Split(this.split));
                        return cx.notify();
                    }
                    if this.joining.is_some() {
                        return this.drop_link(event.position, window, cx);
                    }
                    this.drop_bar(event.position, window, cx);
                });
            }
        });
    }

    fn move_to(
        &mut self,
        at: gpui_kit::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = self.splitting {
            self.split = self.fitting(f32::from(at.x) - from);
            return cx.notify();
        }
        if self.joining.is_some() {
            self.move_link(at, cx);
            return self.pull(at, window, cx);
        }
        self.move_bar(at, window, cx);
    }

    /// The width of the rows, with room left for both sides.
    fn fitting(&self, split: f32) -> f32 {
        let most = (self.total - NARROWEST_BARS).max(NARROWEST.min(self.total / 2.));
        split.clamp(NARROWEST.min(most), most)
    }

    /// Moves the bar of the row that the keyboard is at, or its end.
    fn push(&mut self, grip: Grip, days: i64, cx: &mut Context<Self>) {
        let item = self.table.read(cx).current(cx);
        if item.is_none() {
            // Then Alt+left is "Back".
            return cx.propagate();
        }
        let Some(item) = item.filter(|item| self.held.is_none() && self.can_change(*item, cx))
        else {
            return;
        };
        let Some(from) = self.drag_from(&self.data.spans, cx) else {
            return;
        };
        if from
            .index
            .item(item)
            .is_some_and(|it| from.goes_by_sprint(it))
        {
            if grip != Grip::Whole {
                return self.say("Its dates come from its sprint".into(), cx);
            }
            let Some((name, step)) = next_sprint(item, days > 0, &from) else {
                return self.say("There is no other open sprint that way".into(), cx);
            };
            self.say(format!("Moved to {name}"), cx);
            self.follow = Some((item, grip));
            let steps = vec![step];
            return cx.emit(TimelineEvent::Change { item, steps });
        }
        let steps = steps_of(item, grip, days, &from);
        if !steps.is_empty() {
            self.follow = Some((item, grip));
            cx.emit(TimelineEvent::Change { item, steps });
        }
    }

    /// Scrolls no further than it takes to see this bar, or that end of it.
    fn show_bar(&mut self, item: u64, grip: Grip, cx: &mut Context<Self>) {
        let Some(span) = self.span(item) else { return };
        let (start, end) = (span.start.or(span.end), span.end.or(span.start));
        let (Some(start), Some(end)) = (start, end) else {
            return;
        };
        let (first, last) = match grip {
            Grip::Start => (start.0, start.0),
            Grip::End => (end.0, end.0),
            Grip::Whole => (start.0.min(end.0), end.0.max(start.0)),
        };
        let (left, right) = (self.x(number(first)), self.x(number(last) + 1));
        // Beside the bar there is room for its date.
        if right < EDGE {
            self.scroll(right - EDGE, cx);
        } else if left > self.width() - EDGE {
            self.scroll(left - self.width() + EDGE, cx);
        }
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let item = self.table.update(cx, |table, cx| {
            let last = table.row_count(cx).saturating_sub(1);
            let row = match table.chosen_row(cx) {
                None => 0,
                Some(row) if down => (row + 1).min(last),
                Some(row) => row.saturating_sub(1),
            };
            table.choose_row(row, cx);
            table.id_at(row, cx)
        });
        if let Some(item) = item {
            self.show_bar(item, Grip::Whole, cx);
        }
        cx.notify();
    }

    /// The first day in view, and how wide a day is.
    #[cfg(test)]
    pub fn seen(&self) -> (NaiveDate, f64) {
        let left = self.left.unwrap_or_default();
        (date(left.round() as i64), self.day_width())
    }

    #[cfg(test)]
    pub fn x_of_today(&self, cx: &gpui_kit::App) -> f32 {
        self.x(number(self.today(cx))) + self.day_width() as f32 / 2.
    }

    #[cfg(test)]
    pub fn take_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The list of links is drawn before the bars.
        self.follow_links(cx);
        let roles = cx.roles();
        let on_top = self.on_top(self.day_width(), cx);
        let count = |lanes: &[usize]| lanes.iter().max().map_or(0, |last| last + 1);
        let split = self.rows_width();
        // The heading of the table is lower than the two lines with days and the one below them.
        let gap = LINE * 2. + px(1.) - ROW;
        let names = on_top.iter().map(|(name, _, lanes)| {
            h_flex()
                .h(LINE * count(lanes) as f32)
                .items_start()
                .px_4()
                .pt_1()
                .text_xs()
                .text_color(roles.text_muted)
                .child(*name)
        });
        let left = v_flex()
            .h_full()
            .w(px(split))
            .flex_shrink_0()
            .children(names)
            .child(div().h(gap).flex_shrink_0())
            .child(
                // A bar in the hand draws often, and the rows stay as they are then.
                self.table
                    .clone()
                    .cached(StyleRefinement::default().flex_1().min_h_0().w_full()),
            );

        let line = div()
            .id("split")
            .relative()
            .h_full()
            .w(px(1.))
            .flex_shrink_0()
            .bg(roles.line)
            .child(
                // Easier to take than one pixel.
                div()
                    .id("split-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-4.))
                    .w(px(9.))
                    .cursor_col_resize()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.split = this.fitting(this.split);
                            this.splitting = Some(f32::from(event.position.x) - this.split);
                            cx.notify();
                        }),
                    )
                    .test_support(),
            );

        let (this, painting) = (cx.entity(), cx.entity());
        let bars = canvas(
            move |bounds, window, cx| {
                this.update(cx, |this, cx| this.place_bars(bounds, window, cx))
            },
            move |_, mut bars, window, cx| {
                bars.paint(window, cx);
                Self::listen(&painting, window, cx);
            },
        );
        let has_ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        self.has_keyboard = has_ring;
        let scroll = self.table.read(cx).scroll_handle(cx);
        let bars = div()
            .id("bars")
            .role(Role::Group)
            .aria_label("Bars")
            .key_context(BARS)
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(Self::on_wheel))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.hover_link(Some(event.position), cx);
            }))
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over {
                    this.hover_link(None, cx);
                }
            }))
            .on_click(cx.listener(|this, click: &ClickEvent, _, cx| {
                // Space on the bars is a click too, but at no line.
                if matches!(click, ClickEvent::Mouse(_)) {
                    this.click_link(click.position(), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextCard, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousCard, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &ScrollEarlier, _, cx| this.scroll(-80., cx)))
            .on_action(cx.listener(|this, _: &ScrollLater, _, cx| this.scroll(80., cx)))
            .on_action(cx.listener(|this, _: &OpenBar, window, cx| {
                if let Some(item) = this.table.read(cx).current(cx) {
                    this.open(item, window, cx);
                }
            }))
            .child(bars.size_full())
            .when(has_ring, |it| {
                let ring = div().absolute().inset_0().border_2();
                it.child(ring.border_color(roles.accent_text))
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(Scrollbar::width())
                    .child(Scrollbar::vertical(&scroll)),
            )
            .child(
                div()
                    .absolute()
                    .bottom_3()
                    .right_4()
                    .child(self.tools(window, cx)),
            )
            .children(self.looked_at(cx))
            .test_support();
        let right = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.header(&on_top, cx))
            .child(bars);

        let this = cx.weak_entity();
        h_flex()
            .id("timeline-area")
            .key_context(TIMELINE)
            .size_full()
            .items_start()
            .on_prepaint(move |bounds, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    let total = f32::from(bounds.size.width);
                    if this.total != total {
                        this.total = total;
                        cx.notify();
                    }
                });
            })
            .on_action(cx.listener(|this, _: &BarEarlier, _, cx| this.push(Grip::Whole, -1, cx)))
            .on_action(cx.listener(|this, _: &BarLater, _, cx| this.push(Grip::Whole, 1, cx)))
            .on_action(cx.listener(|this, _: &EndEarlier, _, cx| this.push(Grip::End, -1, cx)))
            .on_action(cx.listener(|this, _: &EndLater, _, cx| this.push(Grip::End, 1, cx)))
            .child(left)
            .child(line)
            .child(right)
    }
}
