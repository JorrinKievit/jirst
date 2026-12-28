//! The calendar of a space or a plan: work items, sprints and versions on the days of a month.

mod draw;
mod popup;
mod side;
#[cfg(test)]
mod tests;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    mem,
    ops::RangeInclusive,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{Datelike, Days, Months, NaiveDate, TimeDelta, Utc, Weekday};
use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Pixels, Point,
    Render, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    component::{
        ElementExt,
        input::{InputEvent, InputState},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::FormField,
    edits::{Change, is_new},
    facts::{Facts, Index},
    forms::Purpose,
    model::{RefKind, Reference},
    month::{
        CalendarView, Contents, Entry, OfPlan, Week, allowed, contents, contents_of_plan,
        landed_sprint, month, moved, moved_version,
    },
    plan::{Estimate, Load, Opened, Period, PlanTeam, sprint_load},
    query::{Choice, FieldFilter, Test},
    site_changes::{SiteChange, SprintForm, VersionForm},
    spans::{DateRules, From, Grip},
    timeline::{By, DragFrom, clear},
};
use serde_json::{Value, json};

use self::{draw::InHand, popup::Popup, side::Side};
use crate::{
    all_work::basic::InSpaces,
    board::{BoardArea, Step},
    edit::{self, ask},
    filter_bar::{FilterBar, FilterChanged},
    panel::menu,
    plan::Marks,
    releases::OFFLINE,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
};

/// Its tab is there once this is true.
pub const READY: bool = true;

/// How long something in the hand is at an edge before the page turns.
const TURN: Duration = Duration::from_millis(600);
/// How close to the edge that is.
const EDGE: Pixels = px(24.);
/// At the top and bottom the weeks scroll, this far every `SCROLL`.
const SCROLLS: Pixels = px(8.);
const SCROLL: Duration = Duration::from_millis(16);
/// How long to wait for the news about a move that Jira took.
const NEWS: Duration = Duration::from_secs(2);
const DUE: &str = "duedate";
/// Those that always have a button.
const ALWAYS: [&str; 3] = ["assignee", "issuetype", "status"];

const NO_START: &str = "This site has no field \"Start date\"";
const START_NOT_ON_FORM: &str = "This work type has no start date here";
const DUE_NOT_ON_FORM: &str = "This work type has no due date here";
const NOT_ALLOWED: &str = "You can't change this here";
const IS_CLOSED: &str = "This sprint is closed";
const NOT_IN_A_PLAN: &str = "The calendar of a plan only moves work";

type Dates = (Option<NaiveDate>, NaiveDate);
/// Whether someone can change a date, or why not.
type Can = Result<(), &'static str>;

#[derive(Clone, Copy)]
struct Rights {
    start: Can,
    due: Can,
}

/// What is in the hand.
#[derive(Clone)]
enum Held {
    Entry {
        entry: Entry,
        grip: Grip,
        /// The day under the pointer when it was taken.
        from: NaiveDate,
        dates: Dates,
    },
    /// From the list of unscheduled work.
    Unscheduled(u64),
    /// Days for something new, from this one on.
    New(NaiveDate),
}

struct Hand {
    held: Held,
    at: Option<Point<Pixels>>,
    /// The day it is over.
    over: Option<NaiveDate>,
    chip: Entity<InHand>,
    /// Escape lets go.
    _keys: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// A sprint or version that Jira is moving.
struct Moving {
    entry: Entry,
    to: Dates,
    /// Jira has it, and the local copy is about to.
    is_done: bool,
}

/// What the work items gave, until something changes.
struct Known {
    /// Of the index, and the minute, because a filter can be about the last hour.
    version: (u64, i64),
    contents: Contents,
    today: NaiveDate,
    first_day: Weekday,
    /// All of the site, when the calendar shows some.
    sprints: Vec<Reference>,
    versions: Vec<Reference>,
    /// The spaces that have some, for a business space to choose from.
    with_versions: HashSet<String>,
    /// How full the sprint is that someone looks at, for each team that has it.
    loads: Option<(u64, Loads)>,
}

type Loads = Rc<[(SharedString, Period, Load)]>;

/// The plan that a calendar is about.
#[derive(Clone)]
pub struct InPlan {
    pub id: String,
    pub opened: Arc<Opened>,
    pub rules: DateRules,
    /// The fields that a date can come from.
    pub dated_by: Vec<String>,
    /// The sprints and the spaces that belong to it.
    pub sprints: Rc<HashSet<u64>>,
    pub spaces: Rc<[String]>,
    /// What the scenario changes.
    pub marks: Rc<Marks>,
    /// With what to call them.
    pub teams: Rc<[(SharedString, PlanTeam)]>,
    pub estimate: Estimate,
}

/// Someone wants to see the calendar of a plan in another way. The plan keeps that.
pub struct ViewChanged(pub CalendarView);

impl EventEmitter<ViewChanged> for Calendar {}

/// The id of a space and of a work type.
type Kind = (Arc<str>, Arc<str>);

pub struct Calendar {
    this: WeakEntity<Calendar>,
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    /// Empty in a plan, which can have several.
    space: String,
    plan: Option<InPlan>,
    board: Option<String>,
    is_business: bool,
    view: CalendarView,
    /// The first day of the month on the screen.
    month: NaiveDate,
    /// The day that the keyboard is on.
    cursor: NaiveDate,
    /// The entry that the shortcuts are about.
    selected: Option<Entry>,
    known: Option<Known>,
    /// Of the month on the screen.
    weeks: Option<Rc<[Week]>>,
    rights: HashMap<Kind, Rights>,
    /// The forms of work types that weren't in the local copy. `None` while Jira is asked.
    forms: HashMap<Kind, Option<Vec<FormField>>>,
    /// A work item of each work type to ask about.
    to_ask: Vec<(Kind, u64)>,
    /// The sprints and versions that were looked at.
    movable: HashMap<Entry, Can>,
    search: Entity<InputState>,
    bar: Entity<FilterBar>,
    side: Option<Side>,
    unscheduled: side::Unscheduled,
    popup: Option<Popup>,
    /// What someone was typing when something else opened. The next day they choose has it.
    draft: Option<popup::Adding>,
    /// Where someone pressed next to a popup, which only closes that.
    closed_at: Option<Point<Pixels>>,
    /// The row of the list of a day that the keyboard is on.
    row: usize,
    rows: ScrollHandle,
    /// The last thing someone used was the keyboard, so it shows where that is.
    by_key: bool,
    /// Whether someone may create here.
    creates: Option<bool>,
    /// The width of the days and the panel together.
    room: Rc<Cell<Pixels>>,
    popup_focus: FocusHandle,
    hand: Option<Hand>,
    /// The edge where the hand is, and what happens there.
    turning: Option<(Edge, Task<()>)>,
    /// The days where it would land.
    target: Option<RangeInclusive<NaiveDate>>,
    moving: Option<Moving>,
    focus: FocusHandle,
    /// Where the days are, without what is scrolled out of view.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    _listening: Vec<Subscription>,
}

/// With `days` at the end of a range left out, such as "14 Jan" and "12 – 14 Jan 2027".
fn range(start: Option<NaiveDate>, end: NaiveDate, with_year: bool) -> String {
    let format = if with_year { "%-d %b %Y" } else { "%-d %b" };
    let last = end.format(format).to_string();
    match start.filter(|start| *start < end) {
        None => last,
        Some(start) if (start.year(), start.month()) == (end.year(), end.month()) => {
            format!("{} – {last}", start.day())
        }
        Some(start) if start.year() == end.year() => format!("{} – {last}", start.format("%-d %b")),
        Some(start) => format!("{} – {last}", start.format("%-d %b %Y")),
    }
}

fn first_of(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

impl Shell {
    /// The calendar, when that is open.
    pub(crate) fn calendar(&self, cx: &App) -> Option<Entity<Calendar>> {
        if let Some(plan) = self.screens.plan() {
            return plan.read(cx).calendar();
        }
        self.screens.view()?.downcast().ok()
    }
}

impl Calendar {
    pub fn new(
        shell: &Shell,
        (space, board): (String, Option<String>),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Calendar> {
        let (this, area, copy) = (
            cx.weak_entity(),
            shell.board_area.clone(),
            shell.copy.clone(),
        );
        let known = shell.space(&space);
        let is_business = known.is_some_and(|it| it.json["projectTypeKey"] == "business");
        let name = known.map_or(String::new(), |it| it.name.clone());
        let saved = copy.store.borrow().as_ref().and_then(|store| {
            let saved = store.setting(&format!("app.calendar.{space}")).ok()??;
            serde_json::from_str(&saved).ok()
        });
        let about = Choice {
            name,
            ids: vec![space.clone()],
        };
        cx.new(|cx| {
            let place = (this, area, copy);
            let mut calendar = Calendar::make(place, saved.unwrap_or_default(), about, window, cx);
            (calendar.space, calendar.board) = (space, board);
            calendar.is_business = is_business;
            calendar.start(window, cx);
            calendar
        })
    }

    /// The calendar of a plan. [`Calendar::set_plan`] gives it what changes.
    pub fn of_plan(
        place: (WeakEntity<Shell>, Entity<BoardArea>, LocalCopy),
        view: CalendarView,
        plan: InPlan,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Calendar> {
        let everywhere = Choice {
            name: String::new(),
            ids: Vec::new(),
        };
        cx.new(|cx| {
            let mut calendar = Calendar::make(place, view, everywhere, window, cx);
            calendar.plan = Some(plan);
            calendar.start(window, cx);
            calendar
        })
    }

    pub fn set_plan(&mut self, plan: InPlan, cx: &mut Context<Self>) {
        self.plan = Some(plan);
        self.known = None;
        self.rights.clear();
        cx.notify();
    }

    /// Without what it is about. [`Calendar::start`] follows.
    fn make(
        (this, area, copy): (WeakEntity<Shell>, Entity<BoardArea>, LocalCopy),
        view: CalendarView,
        about: Choice,
        window: &mut Window,
        cx: &mut Context<Calendar>,
    ) -> Calendar {
        {
            let of_space = FieldFilter {
                field: "project".into(),
                test: Test::Any(vec![Some(about)]),
            };
            let bar = |adds: bool, cx: &mut Context<Self>| {
                let offers = InSpaces {
                    area: area.downgrade(),
                    spaces: Rc::new(Some(of_space.clone()).into()),
                };
                cx.new(|cx| FilterBar::new(Rc::new(offers), adds, cx.focus_handle()))
            };
            let (own, of_list) = (bar(true, cx), bar(false, cx));
            let text = view.filter.text.clone();
            let search = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Search this calendar")
                    .default_value(text)
            });
            let listening = vec![
                cx.subscribe_in(&own, window, |this, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    let filter = filter.clone();
                    this.change_view(|view| set_filter(&mut view.filter.fields, filter), cx);
                    this.show_filters(window, cx);
                }),
                cx.subscribe(&search, |this, search, event, cx| {
                    if let InputEvent::Change = event {
                        let text = search.read(cx).value().to_string();
                        this.change_view(|view| view.filter.text = text, cx);
                    }
                }),
                // It works out what changed when it is drawn, so a hidden one does nothing.
                cx.observe(&area, |this, _, cx| {
                    this.creates = None;
                    this.rights.clear();
                    this.movable.clear();
                    cx.notify();
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if this.hand.is_some() && !window.is_window_active() {
                        this.put_down(window, cx);
                    }
                }),
            ];
            let unscheduled = side::Unscheduled::new(of_list, window, cx);
            let today = Utc::now().date_naive();
            Calendar {
                this: cx.weak_entity(),
                shell: this,
                area,
                copy,
                space: String::new(),
                plan: None,
                board: None,
                is_business: false,
                view,
                month: first_of(today),
                cursor: today,
                selected: None,
                known: None,
                weeks: None,
                rights: HashMap::new(),
                forms: HashMap::new(),
                to_ask: Vec::new(),
                movable: HashMap::new(),
                search,
                bar: own,
                side: None,
                unscheduled,
                popup: None,
                draft: None,
                closed_at: None,
                row: 0,
                rows: ScrollHandle::new(),
                by_key: false,
                creates: None,
                room: Rc::default(),
                popup_focus: cx.focus_handle(),
                hand: None,
                turning: None,
                target: None,
                moving: None,
                focus: cx.focus_handle(),
                bounds: Rc::new(Cell::new(Bounds {
                    origin: gpui_kit::point(px(260.), px(120.)),
                    size: window.viewport_size() - gpui_kit::size(px(260.), px(160.)),
                })),
                scroll: ScrollHandle::new(),
                _listening: listening,
            }
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        // Today is only known in the time zone of the account.
        let today = self.today();
        (self.month, self.cursor) = (first_of(today), today);
        self.weeks = None;
        self.show_filters(window, cx);
    }

    /// The work items that it shows. Those of a plan have its changes, also while something else
    /// is open over the plan.
    fn index<'a>(&'a self, cx: &'a App) -> Option<&'a Index> {
        match &self.plan {
            Some(plan) => Some(&plan.opened.index),
            None => self.area.read(cx).index(),
        }
    }

    /// The field with the last day. A plan can take another one.
    fn due_field(&self) -> &str {
        self.plan.as_ref().map_or(DUE, |plan| &plan.rules.end)
    }

    /// How full a sprint is, for each team of the plan that has it.
    fn loads(&mut self, sprint: u64, cx: &App) -> Option<Loads> {
        let plan = self.plan.as_ref()?;
        let known = self.known.as_mut()?;
        if let Some((of, loads)) = &known.loads
            && *of == sprint
        {
            return Some(loads.clone());
        }
        let names = self.area.read(cx).names()?;
        let loads = plan.teams.iter().filter_map(|(name, team)| {
            let of = (plan.estimate, &plan.opened);
            let (period, load) = sprint_load(sprint, team, of.0, of.1, names, known.today)?;
            Some((name.clone(), period, load))
        });
        let loads: Loads = loads.collect();
        known.loads = Some((sprint, loads.clone()));
        Some(loads)
    }

    /// Shows sprints, and opens this one.
    #[cfg(test)]
    pub(crate) fn look_at_sprint(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.change_view(|view| view.sprints = true, cx);
        self.refresh(cx);
        self.open_entry(&Entry::Sprint(id), Point::default(), window, cx);
    }

    fn today(&self) -> NaiveDate {
        let known = self.known.as_ref();
        known.map_or_else(|| Utc::now().date_naive(), |known| known.today)
    }

    /// Brings what is on the calendar up to date with the work items and the choices.
    /// With `JIRST_TIMING=1`, prints how long working out a month took.
    fn refresh(&mut self, cx: &App) {
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (self.index(cx), area.names()) else {
            return;
        };
        let now = Utc::now();
        let started = std::env::var_os("JIRST_TIMING").map(|_| std::time::Instant::now());
        let version = (area.version(), now.timestamp() / 60);
        if self.known.as_ref().is_none_or(|it| it.version != version) {
            let is_news = self
                .known
                .as_ref()
                .is_none_or(|it| it.version.0 != version.0);
            let store = self.copy.store.borrow();
            let list = |kind, shows: bool| {
                let store = store.as_ref().filter(|_| shows);
                store.and_then(|it| it.references(kind).ok())
            };
            let shows_versions =
                self.is_business || self.view.versions || !self.view.spaces.is_empty();
            let sprints = list(RefKind::Sprint, self.view.sprints).unwrap_or_default();
            let versions = list(RefKind::Version, shows_versions).unwrap_or_default();
            drop(store);
            let of = versions.iter().map(|it| id_of(&it.json["projectId"]));
            let with_versions = of.collect();
            let passes = {
                let store = self.copy.store.borrow();
                let filter = &self.view.filter;
                filter.passes(index, store.as_ref(), names, now)
            };
            let known = Known {
                loads: None,
                with_versions,
                sprints,
                versions,
                version,
                contents: match &self.plan {
                    None => contents(&self.space, &self.view, index, names, passes),
                    Some(plan) => {
                        let of = OfPlan {
                            items: &plan.opened.items,
                            rules: &plan.rules,
                            spans: &plan.opened.spans,
                            sprints: &plan.sprints,
                            spaces: &plan.spaces,
                        };
                        contents_of_plan(&of, &self.view, index, names, passes)
                    }
                },
                today: now.with_timezone(&names.zone()).date_naive(),
                first_day: self.view.first_day.unwrap_or(names.week_start()),
            };
            self.known = Some(known);
            self.weeks = None;
            if is_news {
                self.end_move();
            }
            self.unscheduled.forget();
        }
        if let (None, Some(known)) = (&self.weeks, &self.known) {
            let mut entries = known.contents.entries.clone();
            // It shows where it goes, before Jira has it.
            if let Some(moving) = &self.moving
                && let Some(it) = entries.iter_mut().find(|it| it.0 == moving.entry)
            {
                it.2 = moving.to.1;
                it.1 = moving.to.0.filter(|it| *it <= moving.to.1).unwrap_or(it.2);
            }
            self.weeks = Some(month(&entries, self.month, known.first_day).into());
            if let Some(started) = started {
                println!("calendar: {} ms", started.elapsed().as_millis());
            }
        }
    }

    /// Shows what the local copy has again, when that is where it went.
    fn end_move(&mut self) {
        let has_come = |it: &Moving| it.is_done && self.dates(&it.entry) == Some(it.to);
        if self.moving.as_ref().is_some_and(has_come) {
            self.moving = None;
            self.weeks = None;
        }
    }

    fn change_view(&mut self, change: impl FnOnce(&mut CalendarView), cx: &mut Context<Self>) {
        change(&mut self.view);
        self.known = None;
        if self.plan.is_some() {
            cx.emit(ViewChanged(self.view.clone()));
        } else if let Ok(view) = serde_json::to_string(&self.view) {
            // Without it, only the next start is different.
            let setting = format!("app.calendar.{}", self.space);
            let _ = self
                .shell
                .update(cx, |shell, cx| shell.set(&setting, &view, cx));
        }
        self.cursor = self.shown_day(self.cursor);
        cx.notify();
    }

    fn show_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (always, fields) = (ALWAYS.map(String::from).to_vec(), &self.view.filter.fields);
        let fields = fields.clone();
        self.bar
            .update(cx, |bar, cx| bar.show(always, fields, window, cx));
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.change_view(|view| view.filter = Default::default(), cx);
        self.show_filters(window, cx);
    }

    /// Shows another month.
    fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let month = match forward {
            true => self.month.checked_add_months(Months::new(1)),
            false => self.month.checked_sub_months(Months::new(1)),
        };
        if let Some(month) = month {
            self.show_month(month, cx);
            self.point_at(self.cursor, cx);
        }
    }

    fn show_month(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.month = first_of(day);
        // The keyboard comes along, to the same day or the last one.
        if first_of(self.cursor) != self.month {
            let days = u32::from(self.month.num_days_in_month());
            let day = self.cursor.day().min(days);
            let day = self.month.with_day(day).unwrap_or(self.month);
            self.cursor = self.shown_day(day);
        }
        self.weeks = None;
        self.leave_popup();
        cx.notify();
    }

    /// Closes what is open. What someone types stays, for the next day they choose.
    fn leave_popup(&mut self) {
        if let Some(Popup::New(adding)) = self.popup.take() {
            self.draft = Some(adding);
        }
    }

    /// This day, or the closest one in its month that shows.
    fn shown_day(&self, day: NaiveDate) -> NaiveDate {
        if self.view.weekends || !is_weekend(day) {
            return day;
        }
        let to_monday = 7 - u64::from(day.weekday().num_days_from_monday());
        let monday = day.checked_add_days(Days::new(to_monday));
        let monday = monday.filter(|it| first_of(*it) == first_of(day));
        let friday = || day.checked_sub_days(Days::new(3 - to_monday));
        monday.or_else(friday).unwrap_or(day)
    }

    pub(crate) fn turn_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.turn(forward, cx);
    }

    pub(crate) fn go_to_today(&mut self, cx: &mut Context<Self>) {
        let today = self.today();
        self.show_month(today, cx);
        self.point_at(today, cx);
    }

    /// Puts the keyboard on a day. The first work item there is the one that shortcuts are about.
    fn point_at(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        let day = self.shown_day(day);
        self.cursor = day;
        if first_of(day) != self.month {
            self.show_month(day, cx);
        }
        self.refresh(cx);
        let first = self.on_day(day).into_iter();
        let mut items = first.filter(|it| matches!(it, Entry::Item(_)));
        self.selected = items.next();
        self.scroll_to(day);
        cx.notify();
    }

    /// Goes a day or a week further with the arrow keys.
    pub(crate) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let is_down = match step {
            Step::Next => Some(true),
            Step::Previous => Some(false),
            _ => None,
        };
        if let Some(Popup::Day(day)) = self.popup {
            let last = self.on_day(day).len().saturating_sub(1);
            return is_down.map_or((), |down| {
                self.point_at_row(day, next_row(self.row, down, last), cx);
            });
        }
        if self.unscheduled.focus.is_focused(window) {
            return is_down.map_or((), |down| self.step_unscheduled(down, cx));
        }
        if self.is_covered() {
            return;
        }
        let (days, forward) = match step {
            Step::Next => (7, true),
            Step::Previous => (7, false),
            Step::NextColumn => (1, true),
            Step::PreviousColumn => (1, false),
        };
        let mut day = self.cursor;
        loop {
            let next = match forward {
                true => day.checked_add_days(Days::new(days)),
                false => day.checked_sub_days(Days::new(days)),
            };
            let Some(next) = next else { return };
            day = next;
            // A week further is the same day of the week, so that one shows too.
            if self.view.weekends || !is_weekend(day) || days == 7 {
                break;
            }
        }
        self.focus.focus(window, cx);
        self.point_at(day, cx);
    }

    /// What is on a day, in the order on the screen.
    fn on_day(&self, day: NaiveDate) -> Vec<Entry> {
        let mut weeks = self.weeks.iter().flat_map(|weeks| weeks.iter());
        let week = weeks.find(|week| (week.day(0)..=week.day(6)).contains(&day));
        let mut pieces: Vec<_> = week
            .iter()
            .flat_map(|week| {
                let at = (day - week.day(0)).num_days() as usize;
                let pieces = week.pieces.iter();
                pieces.filter(move |it| (it.first..=it.last).contains(&at))
            })
            .collect();
        pieces.sort_by_key(|it| it.line);
        pieces.into_iter().map(|it| it.entry.clone()).collect()
    }

    /// The work item that shortcuts are about.
    pub(crate) fn current(&self) -> Option<u64> {
        let Some(Entry::Item(id)) = self.selected else {
            return None;
        };
        self.is_visible(id).then_some(id)
    }

    /// Whether it is in this month and passes the filters, or is in the list beside it.
    fn is_visible(&self, id: u64) -> bool {
        if self.side == Some(Side::Unscheduled) && self.unscheduled.has(id) {
            return true;
        }
        if self.is_covered() {
            return false;
        }
        let shows = |week: &Week| {
            let pieces = week.pieces.iter().filter(|it| it.entry == Entry::Item(id));
            let mut days = pieces.flat_map(|it| it.first..=it.last);
            days.any(|day| self.view.weekends || !is_weekend(week.day(day)))
        };
        self.weeks.as_ref().is_some_and(|it| it.iter().any(shows))
    }

    /// Opens the sprint or version that the keyboard is on, which has no menu.
    pub(crate) fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry @ (Entry::Sprint(_) | Entry::Version(_))) = self.selected.clone() {
            let at = self.below(self.cursor);
            self.open_entry(&entry, at, window, cx);
        }
    }

    /// Jira gave a new work item its real id.
    pub(crate) fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        if self.selected == Some(Entry::Item(was)) {
            self.selected = Some(Entry::Item(id));
        }
        self.unscheduled.is_real(was, id);
        if let Some(hand) = &mut self.hand {
            match &mut hand.held {
                Held::Entry { entry, .. } if *entry == Entry::Item(was) => *entry = Entry::Item(id),
                Held::Unscheduled(item) if *item == was => *item = id,
                _ => {}
            }
        }
        cx.notify();
    }

    fn open_item(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(Entry::Item(item));
        self.leave_popup();
        cx.notify();
        let shell = self.shell.clone();
        // It can be the one that asks for this.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                let in_tab = shell.wants_tab();
                shell.open_item(item, window, cx);
                // Someone who opens it with a key wants to read it.
                if !in_tab && window.last_input_was_keyboard() {
                    shell.panel.read(cx).focus.clone().focus(window, cx);
                }
            });
        });
    }

    fn item<'a>(&'a self, id: u64, cx: &'a App) -> Option<&'a Facts> {
        self.index(cx)?.item(id)
    }

    /// A sprint or version as Jira gives it.
    fn reference(&self, entry: &Entry) -> Option<&Reference> {
        let known = self.known.as_ref()?;
        match entry {
            Entry::Item(_) => None,
            Entry::Sprint(id) => {
                let id = id.to_string();
                known.sprints.iter().find(|it| it.id == id)
            }
            Entry::Version(id) => known.versions.iter().find(|it| it.id == *id),
        }
    }

    /// Which dates of a work item someone can change.
    fn rights(&mut self, item: u64, cx: &App) -> Rights {
        let kind = self.kind_of(item, cx);
        if let Some(rights) = self.rights.get(&kind) {
            return *rights;
        }
        let rights = self.rights_of(&kind, Purpose::Edit);
        self.to_ask.push((kind.clone(), item));
        self.rights.insert(kind, rights);
        rights
    }

    fn kind_of(&self, item: u64, cx: &App) -> Kind {
        let item = self.item(item, cx);
        let id = |field: &str| Some(item?.first(field)?.id.clone());
        let [space, kind] = ["project", "issuetype"].map(|it| id(it).unwrap_or_default());
        (space, kind)
    }

    /// Asks Jira for the forms that aren't in the local copy, each one once.
    fn ask_forms(&mut self, cx: &mut Context<Self>) {
        for (kind, item) in mem::take(&mut self.to_ask) {
            let is_known = {
                let store = self.copy.store.borrow();
                let form = store.as_ref();
                form.and_then(|it| it.form(&kind.0, &kind.1, Purpose::Edit).ok()?)
                    .is_some()
            };
            if is_known || is_new(item) || self.forms.contains_key(&kind) {
                continue;
            }
            let Some(shell) = self.shell.upgrade() else {
                return;
            };
            let questions = shell.read(cx).editing.questions.clone();
            let asking = ask(questions, move |jira| jira.edit_form(item), cx);
            self.forms.insert(kind.clone(), None);
            cx.spawn(async move |this, cx| {
                // Without an answer, Jira refuses a date that isn't on the form.
                let Ok(form) = asking.await else { return };
                let _ = this.update(cx, |this, cx| {
                    this.forms.insert(kind, Some(form));
                    this.rights.clear();
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Until the form is known, Jira refuses what isn't on it.
    fn rights_of(&self, kind: &Kind, purpose: Purpose) -> Rights {
        let store = self.copy.store.borrow();
        let store = store.as_ref();
        let may = store.and_then(|it| it.may(&kind.0).ok()?);
        let form = store.and_then(|it| it.form(&kind.0, &kind.1, purpose).ok()?);
        let heard = || self.forms.get(kind)?.as_deref();
        let form = form.as_ref().map(|it| &it.fields[..]).or_else(heard);
        let has = |field: &str| form.is_none_or(|form| form.iter().any(|it| it.id == field));
        let can = |on: bool, why| if on { Ok(()) } else { Err(why) };
        let may_edit = may.as_ref().is_none_or(|may| may.edit);
        let may_schedule = may.as_ref().is_none_or(|may| may.edit && may.schedule);
        let field = self.known.as_ref();
        let field = field.and_then(|it| it.contents.start_field.as_deref());
        Rights {
            start: match field {
                None => Err(NO_START),
                Some(field) => can(may_edit, NOT_ALLOWED).and(can(has(field), START_NOT_ON_FORM)),
            },
            due: can(may_schedule, NOT_ALLOWED).and(can(has(self.due_field()), DUE_NOT_ON_FORM)),
        }
    }

    /// The same for anything on the calendar.
    fn can_move(&mut self, entry: &Entry, cx: &App) -> Rights {
        if let Entry::Item(id) = entry {
            return self.rights(*id, cx);
        }
        let shell = self.shell.upgrade();
        let can = match self.movable.get(entry) {
            Some(can) => *can,
            None => {
                let can = shell.as_ref().map_or(Err(NOT_ALLOWED), |shell| {
                    self.may_move(entry, shell.read(cx))
                });
                self.movable.insert(entry.clone(), can);
                can
            }
        };
        let is_offline = shell.is_none_or(|shell| shell.read(cx).is_offline());
        let can = can.and(match (is_offline, &self.moving) {
            (true, _) => Err(OFFLINE),
            // One at a time, because the next one goes by what Jira then has.
            (_, Some(_)) => Err("Saving…"),
            _ => Ok(()),
        });
        Rights {
            start: can,
            due: can,
        }
    }

    fn may_move(&self, entry: &Entry, shell: &Shell) -> Can {
        match entry {
            // As in Jira. Its own screens change them, and that goes to Jira at once.
            Entry::Sprint(_) | Entry::Version(_) if self.plan.is_some() => Err(NOT_IN_A_PLAN),
            Entry::Sprint(_) if !shell.may_in(&self.space).sprints => Err(NOT_ALLOWED),
            Entry::Sprint(_) => match self.reference(entry) {
                Some(it) if it.json["state"] != "closed" => Ok(()),
                _ => Err(IS_CLOSED),
            },
            Entry::Version(_) => {
                let version = self.reference(entry);
                let space = version.map(|it| id_of(&it.json["projectId"]));
                match space.is_some_and(|space| shell.may_in(&space).versions) {
                    true => Ok(()),
                    false => Err(NOT_ALLOWED),
                }
            }
            Entry::Item(_) => Ok(()),
        }
    }

    fn dates(&self, entry: &Entry) -> Option<Dates> {
        let known = self.known.as_ref()?;
        known.contents.dates.get(entry).copied()
    }

    /// The dates after moving something. A start that can't change stays, and Jira takes a due
    /// date before it.
    fn after(&self, entry: &Entry, dates: Dates, grip: Grip, days: i64, cx: &App) -> Dates {
        if let (Entry::Item(id), Grip::Whole, (Some(start), end)) = (entry, grip, dates) {
            let kind = self.kind_of(*id, cx);
            let rights = self.rights.get(&kind).copied();
            let rights = rights.unwrap_or_else(|| self.rights_of(&kind, Purpose::Edit));
            if rights.start.is_err() {
                let days = TimeDelta::try_days(days).unwrap_or_default();
                return (Some(start), end.checked_add_signed(days).unwrap_or(end));
            }
        }
        if let Entry::Sprint(_) = entry
            && let Some((_, to)) = self.land(entry, dates, grip, days, cx)
        {
            return to;
        }
        moved(dates, grip, days)
    }

    /// What Jira gets for a sprint, and the days it then shows on.
    fn land(
        &self,
        entry: &Entry,
        dates: Dates,
        grip: Grip,
        days: i64,
        cx: &App,
    ) -> Option<((SprintForm, SprintForm), Dates)> {
        let Entry::Sprint(id) = entry else {
            return None;
        };
        let from = SprintForm::of(&self.reference(entry)?.json);
        // The days on the screen decide, because a sprint can end a day after those.
        let days = allowed(dates, grip, days);
        let last = moved(dates, grip, days).1;
        let names = self.area.read(cx).names()?;
        let (to, (first, last)) = match landed_sprint(*id, &from, grip, days, last, names) {
            (to, Some(shown)) => (to, shown),
            _ => return None,
        };
        Some(((from, to), (Some(first), last)))
    }

    /// Where something in the hand would go.
    fn lands(&self, held: &Held, over: NaiveDate, cx: &App) -> Dates {
        match held {
            Held::Entry {
                entry,
                grip,
                from,
                dates,
            } => self.after(entry, *dates, *grip, (over - *from).num_days(), cx),
            Held::Unscheduled(item) => {
                let starts = self.known.as_ref().map(|it| &it.contents.starts);
                (starts.and_then(|it| it.get(item).copied()), over)
            }
            Held::New(from) => (Some(*from.min(&over)), *from.max(&over)),
        }
    }

    /// Moves something this many days, or one of its edges.
    fn move_by(&mut self, entry: &Entry, grip: Grip, days: i64, cx: &mut Context<Self>) {
        let (Some(dates), rights) = (self.dates(entry), self.can_move(entry, cx)) else {
            return;
        };
        let (start, end) = dates;
        match entry {
            Entry::Item(id) => {
                let can = if grip == Grip::Start {
                    rights.start
                } else {
                    rights.due
                };
                if can.is_err() {
                    return;
                }
                let (to_start, to_end) = self.after(entry, dates, grip, days, cx);
                let due = self.due_field().to_string();
                let known = self.known.as_ref();
                let field = known.and_then(|it| it.contents.start_field.clone());
                if self.plan.is_some() {
                    // Both together, so that one "Undo" puts it back.
                    let due = (to_end != end).then_some((due, Some(to_end)));
                    let start = field.filter(|_| to_start != start);
                    let start = start.map(|field| (field, to_start));
                    let to: Vec<_> = due.into_iter().chain(start).collect();
                    return self.set_in_plan(*id, &to, cx);
                }
                if to_end != end {
                    self.set_date(*id, &due, Some(end), Some(to_end), cx);
                }
                if let Some(field) = field.filter(|_| to_start != start) {
                    self.set_date(*id, &field, start, to_start, cx);
                }
            }
            _ if rights.due.is_err() => {}
            Entry::Sprint(id) => {
                let Some(sprint) = self.reference(entry).cloned() else {
                    return;
                };
                let Some(((from, to), lands)) = self.land(entry, dates, grip, days, cx) else {
                    return;
                };
                let change = SiteChange::EditSprint { id: *id, from, to };
                self.change_site(entry, sprint.name, change, lands, cx);
            }
            Entry::Version(id) => {
                let Some(version) = self.reference(entry).cloned() else {
                    return;
                };
                let from = VersionForm::of(&version.json);
                let to = moved_version(&from, grip, days);
                let change = SiteChange::EditVersion {
                    id: id.clone(),
                    from,
                    to,
                };
                self.change_site(entry, version.name, change, moved(dates, grip, days), cx);
            }
        }
    }

    /// It shows its new dates at once, and keeps them only when Jira takes them.
    fn change_site(
        &mut self,
        entry: &Entry,
        name: String,
        change: SiteChange,
        to: Dates,
        cx: &mut Context<Self>,
    ) {
        if self.dates(entry) == Some(to) {
            return;
        }
        let title = format!("Move {name}");
        let asking = self
            .shell
            .update(cx, |shell, cx| shell.change_site(title, change, cx));
        let Ok(asking) = asking else { return };
        self.moving = Some(Moving {
            entry: entry.clone(),
            to,
            is_done: false,
        });
        self.weeks = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let is_done = asking.await;
            let answered = this.update(cx, |this, cx| {
                match &mut this.moving {
                    // Until the news is here, or it would jump back for a moment.
                    Some(moving) if is_done => moving.is_done = true,
                    _ => this.moving = None,
                }
                this.end_move();
                this.weeks = None;
                cx.notify();
                this.moving.is_some()
            });
            if !answered.unwrap_or(false) {
                return;
            }
            // Someone else can have moved it too, so it doesn't wait for exactly these dates.
            cx.background_executor().timer(NEWS).await;
            let _ = this.update(cx, |this, cx| {
                if this.moving.as_ref().is_some_and(|it| it.is_done) {
                    this.moving = None;
                    this.weeks = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_date(
        &mut self,
        item: u64,
        field: &str,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        cx: &mut Context<Self>,
    ) {
        if self.plan.is_some() {
            return self.set_in_plan(item, &[(field.into(), to)], cx);
        }
        let names = self.area.read(cx).names();
        let name = names.map_or(field, |names| names.field_name(field));
        let change = Change::Field {
            field: field.into(),
            name: name.into(),
            from: json!(from),
            to: json!(to),
        };
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.edit(item, change, cx));
        cx.notify();
    }

    /// The date that shows can come from a sprint or version, so this goes by what the field has.
    fn set_in_plan(
        &mut self,
        item: u64,
        dates: &[(String, Option<NaiveDate>)],
        cx: &mut Context<Self>,
    ) {
        let (Some(plan), Some(names)) = (&self.plan, self.area.read(cx).names()) else {
            return;
        };
        let steps = dates.iter().filter_map(|(field, to)| {
            let index = &*plan.opened.index;
            let from = DragFrom {
                spans: &plan.opened.spans,
                rules: &plan.rules,
                index,
                names,
                sprints: &HashMap::new(),
                by: By::Dates,
            };
            match to {
                Some(day) => from.to_day(index.item(item)?, field, *day),
                None => clear(
                    item,
                    *field == plan.rules.start,
                    *field == plan.rules.end,
                    &from,
                )
                .into_iter()
                .next(),
            }
        });
        let steps: Vec<_> = steps.collect();
        if steps.is_empty() {
            return;
        }
        let (plan, shell) = (plan.id.clone(), self.shell.clone());
        // The plan tells this calendar what it is then, and this is busy now.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                if let Err(why) = shell.steps_to(&plan, steps, cx) {
                    shell.say(why, cx);
                }
            });
        });
        cx.notify();
    }

    /// Takes the due date away.
    fn unschedule(&mut self, item: u64, cx: &mut Context<Self>) {
        let span = self.plan.as_ref().and_then(|it| it.opened.spans.get(&item));
        let of = match span.and_then(|it| it.end) {
            Some((_, From::Sprint)) => Some("its sprint"),
            Some((_, From::Version)) => Some("its version"),
            Some((_, From::Children)) => Some("the work below it"),
            _ => None,
        };
        if let Some(of) = of {
            let why = format!("This date comes from {of}, so it can't be removed here");
            // The menu that asked is still busy with the shell.
            let shell = self.shell.clone();
            return cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.say(why, cx));
            });
        }
        let dates = self.dates(&Entry::Item(item));
        if let (Some((_, due)), Ok(())) = (dates, self.rights(item, cx).due) {
            let field = self.due_field().to_string();
            self.set_date(item, &field, Some(due), None, cx);
        }
    }

    /// What the menu of a work item has on a calendar, before the rest.
    pub(crate) fn actions(&self, item: u64, cx: &Context<Shell>) -> Vec<(menu::Entry, edit::Act)> {
        let is_here = self.item(item, cx);
        let is_here = match &self.plan {
            Some(plan) => plan.opened.items.contains(&item),
            None => is_here.is_some_and(|it| it.has("project", &self.space)),
        };
        let can = self.rights_of(&self.kind_of(item, cx), Purpose::Edit).due;
        if !is_here || can.is_err() {
            return Vec::new();
        }
        let entry = |name, icon| menu::Entry {
            name,
            group: menu::Group::Change,
            icon,
            key: None,
            shown: |_, _| true,
            run: |_, _, _, _| {},
            several: None,
        };
        let Some(this) = self.this.upgrade() else {
            return Vec::new();
        };
        let mut all: Vec<(menu::Entry, edit::Act)> = Vec::new();
        let calendar = this.clone();
        let ask: edit::Act = Rc::new(move |_, window, cx| {
            let calendar = calendar.clone();
            window.defer(cx, move |window, cx| {
                let act = |it: &mut Calendar, cx: &mut Context<Calendar>| {
                    it.ask_date(Entry::Item(item), window, cx);
                };
                calendar.update(cx, act);
            });
        });
        all.push((entry("Move to a date", IconName::Calendar), ask));
        if self.dates(&Entry::Item(item)).is_some() {
            let clear: edit::Act = Rc::new(move |_, window, cx| {
                let calendar = this.clone();
                window.defer(cx, move |_, cx| {
                    calendar.update(cx, |it, cx| it.unschedule(item, cx));
                });
            });
            all.push((entry("Remove due date", IconName::X), clear));
        }
        all
    }

    // From here on it is about what is in the hand.

    /// Takes something in the hand. What it gives follows the pointer.
    fn pick_up(
        &mut self,
        held: Held,
        name: SharedString,
        cx: &mut Context<Self>,
    ) -> Entity<InHand> {
        let chip = cx.new(|_| InHand::new(name));
        let keys = cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        });
        self.leave_popup();
        self.hand = Some(Hand {
            held,
            at: None,
            over: None,
            chip: chip.clone(),
            _keys: keys,
        });
        cx.notify();
        chip
    }

    /// Everything stays as it was.
    fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        self.let_go(cx);
    }

    fn let_go(&mut self, cx: &mut Context<Self>) -> Option<Hand> {
        self.turning = None;
        cx.notify();
        self.hand.take()
    }

    /// The pointer moved with something in the hand.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let over = self.day_at(at);
        let Some(hand) = &mut self.hand else { return };
        hand.at = Some(at);
        if hand.over != over {
            hand.over = over;
            let (held, chip) = (hand.held.clone(), hand.chip.clone());
            let text = over.map(|over| {
                let (start, end) = self.lands(&held, over, cx);
                range(start.filter(|it| *it <= end), end, false)
            });
            chip.update(cx, |chip, cx| chip.say(text, cx));
            cx.notify();
        }
        let (bounds, room) = (self.bounds.get(), self.scroll.max_offset().y);
        let to = match at {
            _ if !bounds.contains(&at) => None,
            at if at.x < bounds.left() + EDGE => Some(Edge::Left),
            at if at.x > bounds.right() - EDGE => Some(Edge::Right),
            at if room > px(0.) && at.y < bounds.top() + EDGE => Some(Edge::Top),
            at if room > px(0.) && at.y > bounds.bottom() - EDGE => Some(Edge::Bottom),
            _ => None,
        };
        if to == self.turning.as_ref().map(|it| it.0) {
            return;
        }
        cx.notify();
        self.turning = to.map(|edge| {
            let wait = match edge {
                Edge::Left | Edge::Right => TURN,
                Edge::Top | Edge::Bottom => SCROLL,
            };
            let turning = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(wait).await;
                    let went = this.update(cx, |this, cx| this.go_past(edge, cx));
                    if !went.unwrap_or(false) {
                        return;
                    }
                }
            });
            (edge, turning)
        });
    }

    /// Shows what is beyond an edge where the hand is.
    fn go_past(&mut self, edge: Edge, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.hand.as_ref().and_then(|hand| hand.at) else {
            return false;
        };
        let scroll = |by: Pixels| {
            let (now, most) = (self.scroll.offset(), self.scroll.max_offset().y);
            let mut to = now;
            to.y = (to.y + by).clamp(-most, px(0.));
            self.scroll.set_offset(to);
            to != now
        };
        let went = match edge {
            Edge::Left => {
                self.show_month(self.month - Months::new(1), cx);
                true
            }
            Edge::Right => {
                self.show_month(self.month + Months::new(1), cx);
                true
            }
            Edge::Top => scroll(SCROLLS),
            Edge::Bottom => scroll(-SCROLLS),
        };
        if !went {
            return false;
        }
        self.refresh(cx);
        cx.notify();
        // The same place is another day now.
        self.drag_to(at, cx);
        true
    }

    /// Scrolls the week of this day into view.
    fn scroll_to(&self, day: NaiveDate) {
        let (view, height) = (self.bounds.get().size.height, px(self.layout().height));
        let mut weeks = self.weeks.iter().flat_map(|weeks| weeks.iter());
        let row = weeks.position(|week| (week.day(0)..=week.day(6)).contains(&day));
        let Some(top) = row.map(|row| height * row as f32) else {
            return;
        };
        let mut to = self.scroll.offset();
        to.y = to.y.min(view - top - height).max(-top).min(px(0.));
        self.scroll.set_offset(to);
    }

    fn drop_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hand) = self.let_go(cx) else { return };
        let Some(over) = hand.over else { return };
        match hand.held {
            Held::Entry {
                ref entry, grip, ..
            } => {
                let entry = entry.clone();
                // To where it was shown, also when sync changed the dates meanwhile.
                let ((start, end), now) = (self.lands(&hand.held, over, cx), self.dates(&entry));
                let days = now.map_or(0, |now| match (grip, start) {
                    (Grip::Start, Some(start)) => {
                        let shown = now.0.filter(|it| *it <= now.1).unwrap_or(now.1);
                        (start - shown).num_days()
                    }
                    _ => (end - now.1).num_days(),
                });
                self.move_by(&entry, grip, days, cx);
                self.cursor = over;
                self.selected = Some(entry);
            }
            Held::Unscheduled(item) => {
                let due = self.due_field().to_string();
                self.set_date(item, &due, None, Some(over), cx);
                self.cursor = over;
                self.selected = Some(Entry::Item(item));
            }
            Held::New(from) => {
                let (start, end) = (from.min(over), from.max(over));
                self.start_new(Some(start).filter(|it| *it < end), end, window, cx);
            }
        }
    }

    /// On the list of unscheduled work.
    fn drop_on_list(&mut self, cx: &mut Context<Self>) {
        let hand = self.let_go(cx);
        if let Some(Held::Entry {
            entry: Entry::Item(item),
            grip: Grip::Whole,
            ..
        }) = hand.map(|it| it.held)
        {
            self.unschedule(item, cx);
        }
    }
}

fn next_row(row: usize, down: bool, last: usize) -> usize {
    match down {
        true => (row + 1).min(last),
        false => row.saturating_sub(1),
    }
}

fn is_weekend(day: NaiveDate) -> bool {
    matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
}

/// Jira gives some ids as a number and others as a text.
fn id_of(value: &Value) -> String {
    match value {
        Value::String(id) => id.clone(),
        id => id.to_string(),
    }
}

/// Puts a filter in the place of the one on the same field.
fn set_filter(fields: &mut Vec<FieldFilter>, filter: FieldFilter) {
    match fields.iter_mut().find(|it| it.field == filter.field) {
        Some(old) => *old = filter,
        None => fields.push(filter),
    }
    fields.retain(|it| !it.test.is_empty());
}

impl Focusable for Calendar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Dropped somewhere else.
        if self.hand.is_some() && !cx.has_active_drag() {
            self.let_go(cx);
        }
        self.refresh(cx);
        if self.creates.is_none() {
            self.creates = Some(self.may_create());
        }
        self.by_key = window.last_input_was_keyboard();
        let hand = self.hand.as_ref();
        let target = hand.and_then(|hand| Some(self.lands(&hand.held, hand.over?, cx)));
        self.target = target.map(|(start, end)| {
            let start = start.filter(|it| *it <= end).unwrap_or(end);
            start..=end
        });
        let roles = cx.roles();
        let bar = self.top(cx);
        // There is no room for both, so the panel goes over the days.
        let is_covered = self.is_covered();
        let grid = (!is_covered).then(|| self.grid(window, cx));
        let side = self.side_panel(is_covered, window, cx);
        let (room, this) = (self.room.clone(), cx.weak_entity());
        let popup = self.popup(window, cx);
        self.ask_forms(cx);
        div()
            .id("calendar")
            .aria_label("Calendar")
            .size_full()
            .flex()
            .flex_col()
            .text_color(roles.text)
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .on_prepaint(move |bounds, _, cx| {
                        let now = bounds.size.width;
                        if room.replace(now) != now {
                            let this = this.clone();
                            cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                        }
                    })
                    .children(grid)
                    .children(side),
            )
            .children(popup)
    }
}
