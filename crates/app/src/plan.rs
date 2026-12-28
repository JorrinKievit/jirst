//! A plan: the work of its sources beside a timeline, with the changes of a scenario. What someone
//! changes here stays in the plan until they save it in "Review changes".
//!
//! While a plan is open it lies over the work items, see [`Over`]. Then everything that reads one
//! gets it with the changes of the scenario, and everything that would save an edit goes through
//! [`Shell::put_in_plan`].

mod calendar;
pub(crate) mod capacity;
mod card;
mod dependencies;
mod export;
mod file;
mod marks;
mod name;
mod new;
mod overview;
mod page;
mod program;
mod releases;
mod review;
mod scenarios;
mod schedule;
mod settings;
mod several;
mod sources;
pub(crate) mod teams;
#[cfg(test)]
mod tests;
mod views;
mod warnings;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use chrono::{NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Point, Render,
    Role, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    board::Sprint,
    edits::{Change, Place, Step as PlanStep},
    facts::Named,
    jql::parse,
    model::{RefKind, Reference},
    month::CalendarView,
    plan::{
        self, Opened, Plan, PlanChange, PlanError, PlanFilter, PlanState, Scenario, Source, TEAM,
        review,
    },
    query::{Choice, FieldFilter, Test, ask_jira},
    rows::{self, Column, More, Row, RowsView, Sort},
    spans::{Span, sprint_days},
    store::Store,
    sync::OpenBoard,
    timeline::{TimelineView, dependencies, linked, work},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, json};

use self::{
    capacity::Capacity,
    card::Card,
    dependencies::DependenciesPage,
    overview::Overview,
    releases::ReleasesPage,
    schedule::Scheduling,
    views::{Choosing, INCOMING, OUTGOING, built_in, cells, own_column, team_field},
};
pub use self::{
    file::{Kept, kept, lost},
    marks::{Marks, is_own},
    page::PlansPage,
    program::ProgramView,
    warnings::WarningKind,
};
use crate::{
    all_work::{
        basic::InSpaces,
        table::{WorkTable, WorkTableEvent},
        tree::{NewAt, Tree, WORK, Where, work as work_column},
    },
    board::{BoardArea, End, Step},
    create::{Start, last_type},
    edit::levels,
    fields::Help,
    filter_bar::{Adding, FilterBar, FilterChanged},
    panel::menu::{Entry, Group},
    screens::{Screen, tab_row},
    shell::{LocalCopy, Over, Shell, thousands},
    space::{
        calendar::{Calendar, InPlan, ViewChanged},
        list::{
            change::{Order, end_of, landed, why_not},
            name_groups,
            new_row::{NewRow, NewRowEvent},
            timeline::{SPLIT, WIDTH, refused_spaces, versions_on_top},
        },
        views::{Chosen, Views},
    },
    theme::ActiveRoles,
    timeline::{OnTop, State, Timeline, TimelineData, TimelineEvent},
    ui::{Note, notes_below},
};

pub(crate) const NOT_IN_A_PLAN: &str =
    "A plan can't hold this change. Open the work item outside the plan for it.";
const CLOSING: &str = "Jirst is closing";
/// The setting with how someone looks at a plan starts with this. Its id follows.
const VIEW: &str = "app.plan_view.";
/// How many changes can be undone.
const STEPS_BACK: usize = 50;

const OVERVIEW: &str = "Summary";
const TIMELINE: &str = "Timeline";
const TEAMS: &str = "Teams";
const CALENDAR: &str = "Calendar";
const DEPENDENCIES: &str = "Dependencies";
const RELEASES: &str = "Releases";

/// The tabs of a plan, and whether they are there yet. The timeline is the plan itself.
const TABS: [(&str, bool); 7] = [
    (OVERVIEW, overview::READY),
    (TIMELINE, true),
    ("Program board", program::READY),
    (CALENDAR, calendar::READY),
    (DEPENDENCIES, dependencies::READY),
    (RELEASES, releases::READY),
    (TEAMS, teams::READY),
];

/// How someone looks at a plan. The core gives new work items their real id in it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanView {
    /// Without bars.
    pub list: bool,
    /// The list has the same rows and filter.
    pub timeline: TimelineView,
    pub list_columns: Vec<Column>,
    /// The highest and lowest level that shows. Without a highest one that is all above it.
    pub levels: (Option<i8>, i8),
    /// A name for several labels or components, which are written as `labels:urgent`.
    pub groups: BTreeMap<String, Vec<String>>,
    pub narrow: PlanFilter,
    /// What is below a work item that matches shows too.
    pub full_hierarchy: bool,
    pub capacity: bool,
    pub warnings_off: Vec<WarningKind>,
    pub calendar: CalendarView,
    pub program: ProgramView,
}

impl Default for PlanView {
    fn default() -> PlanView {
        let column = |field: &str, width| Column {
            field: field.into(),
            width: Some(width),
        };
        let timeline = TimelineView {
            columns: vec![column("status", 130.)],
            ..TimelineView::default()
        };
        PlanView {
            list: false,
            timeline,
            list_columns: vec![
                column("status", 130.),
                column("assignee", 160.),
                column(INCOMING, 200.),
                column(OUTGOING, 200.),
            ],
            levels: (None, -1),
            groups: BTreeMap::new(),
            narrow: PlanFilter::default(),
            full_hierarchy: false,
            capacity: false,
            warnings_off: Vec::new(),
            calendar: CalendarView::default(),
            program: ProgramView::default(),
        }
    }
}

/// Such as "3 changes".
fn changes(count: usize) -> String {
    match count {
        0 => "no changes".into(),
        1 => "1 change".into(),
        count => format!("{} changes", thousands(count as u64)),
    }
}

fn count_of(scenario: &Scenario) -> usize {
    scenario.steps.len() + scenario.teams.len()
}

/// What to call the scenario at this place.
fn name_of(plan: &Plan, at: usize) -> String {
    match plan.scenarios.get(at).map(|it| it.name.trim()) {
        Some(name) if !name.is_empty() => name.into(),
        _ => format!("Scenario {}", at + 1),
    }
}

/// Every plan here, also those that can't be read.
fn stored(copy: &LocalCopy) -> Vec<(String, Result<Plan, PlanError>)> {
    let store = copy.store.borrow();
    let all = store.as_ref().and_then(|it| it.plans().ok());
    all.unwrap_or_default()
}

/// Puts a change in the open scenario. The core finds out itself what has to come first.
fn put(plan: &mut Plan, change: PlanChange) -> Result<(), PlanError> {
    let at = plan.open.min(plan.scenarios.len().saturating_sub(1));
    let Some(scenario) = plan.scenarios.get_mut(at) else {
        return Ok(());
    };
    for mut step in change.steps {
        step.after.clear();
        scenario.add(step)?;
    }
    for (item, team) in change.teams {
        match team {
            Some(team) => _ = scenario.teams.insert(item, team),
            None => _ = scenario.teams.remove(&item),
        }
    }
    Ok(())
}

/// Changes a plan, all or nothing. Gives how it was.
fn change_stored(
    store: &mut Store,
    id: &str,
    act: impl FnOnce(&mut Plan) -> Result<(), PlanError>,
) -> Result<Plan, String> {
    let changed = store.change_plan(id, |plan| {
        let mut new = plan.clone();
        act(&mut new)?;
        Ok::<_, PlanError>(std::mem::replace(plan, new))
    });
    match changed {
        Ok(changed) => changed.map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// The other parts of a plan, once someone opened them.
#[derive(Default)]
struct Pages {
    overview: Option<Entity<Overview>>,
    calendar: Option<Entity<Calendar>>,
    dependencies: Option<Entity<DependenciesPage>>,
    releases: Option<Entity<ReleasesPage>>,
}

pub struct PlanScreen {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    id: String,
    /// The name of the one in [`TABS`].
    tab: &'static str,
    tab_scroll: ScrollHandle,
    pages: Pages,
    /// What the calendar has to know.
    in_plan: Option<InPlan>,
    focus: FocusHandle,
    /// As it is stored.
    plan: Option<Plan>,
    /// Why it doesn't show.
    trouble: Option<SharedString>,
    opened: Option<Arc<Opened>>,
    view: PlanView,
    /// Nothing lies over it, so it lies over the work items.
    is_top: bool,
    table: Entity<WorkTable>,
    chart: Entity<Timeline>,
    program: program::Program,
    /// Whether the keyboard is on the program board.
    program_ring: bool,
    marks: Rc<Marks>,
    shown: Vec<Row>,
    scope: Vec<u64>,
    /// Those of the work in it. The one of the first work item comes first.
    pub spaces: Vec<String>,
    /// Every field of the site.
    fields: Vec<Reference>,
    offers: Rc<InSpaces>,
    choosing: Option<(Choosing, Adding)>,
    /// The list behind "In the plan" while it is open, and what its button says.
    narrowing: Option<(sources::Choices, String, Subscription)>,
    views: Entity<Views<PlanView>>,
    words: Entity<InputState>,
    bar: Entity<FilterBar>,
    typing: Task<()>,
    /// The search and the buttons don't say yet what the view does.
    is_old_filter: bool,
    /// How many work items match, and how many there are.
    counts: (usize, usize),
    /// The part of the filter that only Jira can answer.
    unanswered: Option<String>,
    /// A file that is being written.
    exporting: Option<Task<()>>,
    adding: Option<(NewAt, Entity<NewRow>)>,
    card: Option<(Entity<Card>, Subscription)>,
    /// How full the teams are. `None` while that doesn't show.
    capacity: Option<Entity<Capacity>>,
    /// The keyboard on "Add team".
    adds_team: FocusHandle,
    /// The keyboard on "In the plan".
    narrows: FocusHandle,
    scheduling: Option<Scheduling>,
    /// How the plan was before and after each change.
    undo: Vec<(Plan, Plan)>,
    /// What [`BoardArea::version`] was when it was read last.
    version: u64,
    is_stale: bool,
    /// Runs for a while after the plan was read, when that took long. News from Jira waits for it.
    resting: Option<Task<()>>,
    /// What [`BoardArea::version`] was when Jira gave a new work item its id. The item is in the
    /// next one, and has no row until then, so the plan doesn't rest before that.
    arriving: Option<u64>,
    /// What sync was told, for a source that Jira has to answer.
    watched: Option<OpenBoard>,
    /// Sources that Jira didn't answer, and why.
    failed: Vec<(Source, String)>,
    /// Filters that Jira is asked about, or was since this opened.
    asked: HashSet<String>,
    asking: Vec<Task<()>>,
    _subscriptions: [Subscription; 6],
}

impl PlanScreen {
    pub fn new(
        id: &str,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Self>,
        this: WeakEntity<Shell>,
    ) -> PlanScreen {
        let (area, copy) = (shell.board_area.clone(), shell.copy.clone());
        let table = {
            let (this, area, copy) = (this.clone(), area.clone(), copy.clone());
            cx.new(|cx| WorkTable::new("Work", this, area, copy, shell.session(), window, cx))
        };
        table.update(cx, |table, _| {
            table.plan = Some(id.into());
        });
        let (view, split) = {
            let store = copy.store.borrow();
            let setting = |name: &str| store.as_ref().and_then(|it| it.setting(name).ok()?);
            let view = setting(&format!("{VIEW}{id}"));
            let view = view.and_then(|it| serde_json::from_str::<PlanView>(&it).ok());
            let split = setting(WIDTH).and_then(|it| it.parse().ok());
            (view.unwrap_or_default(), split.unwrap_or(SPLIT))
        };
        let chart = {
            let (this, area, table) = (this.clone(), area.clone(), table.clone());
            let view = view.timeline.clone();
            cx.new(|cx| Timeline::new(this, area, table, view, split, window, cx))
        };
        let everywhere = Choice {
            name: String::new(),
            ids: Vec::new(),
        };
        let offers = Rc::new(InSpaces::one(area.downgrade(), everywhere));
        let views = cx.new(|_| Views::<PlanView>::new("plan", id, copy.clone()));
        let bar = cx.new(|cx| FilterBar::new(offers.clone(), true, cx.focus_handle()));
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search this plan"));
        let subscriptions = [
            cx.subscribe_in(&table, window, Self::on_table),
            cx.subscribe_in(&chart, window, Self::on_chart),
            // It is worked out again when it is drawn, so a hidden one does nothing.
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.subscribe_in(&views, window, |this, _, event, window, cx| {
                let Chosen(view) = event;
                this.show_view(view.clone(), window, cx);
            }),
            cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
                let FilterChanged(filter) = event;
                this.set_filter(filter.clone(), window, cx);
            }),
            cx.subscribe_in(&words, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.after_typing(window, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.take_words(cx),
                InputEvent::Focus => {}
            }),
        ];
        PlanScreen {
            shell: this,
            area,
            copy,
            id: id.into(),
            tab: TIMELINE,
            tab_scroll: ScrollHandle::new(),
            pages: Pages::default(),
            in_plan: None,
            focus: cx.focus_handle(),
            plan: None,
            trouble: None,
            opened: None,
            view,
            is_top: false,
            table,
            chart,
            program: program::Program::new(cx),
            program_ring: false,
            marks: Rc::default(),
            shown: Vec::new(),
            scope: Vec::new(),
            spaces: Vec::new(),
            fields: Vec::new(),
            offers,
            choosing: None,
            narrowing: None,
            views,
            words,
            bar,
            typing: Task::ready(()),
            is_old_filter: true,
            counts: (0, 0),
            unanswered: None,
            exporting: None,
            adding: None,
            card: None,
            capacity: None,
            adds_team: cx.focus_handle().tab_stop(true),
            narrows: cx.focus_handle().tab_stop(true),
            scheduling: None,
            undo: Vec::new(),
            version: 0,
            is_stale: true,
            resting: None,
            arriving: None,
            watched: None,
            failed: Vec::new(),
            asked: HashSet::new(),
            asking: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn table(&self) -> &Entity<WorkTable> {
        &self.table
    }

    pub fn chart(&self) -> &Entity<Timeline> {
        &self.chart
    }

    pub fn name(&self) -> Option<SharedString> {
        Some(self.plan.as_ref()?.name.clone().into())
    }

    /// `None` while it is read, or when it can't be.
    pub fn opened(&self) -> Option<&Arc<Opened>> {
        self.opened.as_ref()
    }

    /// Whether the plan is on the screen with nothing over it. Only then its changes show.
    pub fn is_on_top(&mut self, is_top: bool, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.is_top, is_top);
        if !is_top {
            self.narrowing = None;
        }
        if is_top {
            self.lay_over(cx);
        }
        if is_top && !was {
            self.ask_again(cx);
        }
    }

    /// Asks Jira again for what it didn't answer.
    fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.failed.clear();
        self.asked.clear();
        self.watched = None;
        self.area.update(cx, |area, cx| area.stop_watching(cx));
        self.news(cx);
    }

    /// Chooses the row of a work item on the timeline, and opens the rows that hide it.
    fn go_to(&mut self, item: u64, cx: &mut Context<Self>) {
        self.tab = TIMELINE;
        self.open_above(&[item], cx);
        // A level that doesn't show stays away.
        if let Some(row) = self.row_of(item) {
            self.table.update(cx, |table, cx| table.choose_row(row, cx));
        }
        cx.notify();
    }

    fn row_of(&self, item: u64) -> Option<usize> {
        let mut rows = self.shown.iter();
        rows.position(|row| matches!(row, Row::Item { id, .. } if *id == item))
    }

    /// Opens the closed rows that hide these.
    fn open_above(&mut self, items: &[u64], cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else { return };
        if self.view.timeline.rows.closed.is_empty() {
            return;
        }
        let parent = |id: u64| {
            let parent = opened.index.item(id)?.first("parent")?;
            parent.id.parse::<u64>().ok()
        };
        let shown = self.shown.iter().filter_map(|row| match row {
            Row::Item { id, .. } => Some(*id),
            _ => None,
        });
        let shown: HashSet<u64> = shown.collect();
        // As `rows::closing` names them. The first is work without a parent.
        let mut above = HashSet::from(["/".to_string()]);
        for item in items.iter().filter(|it| !shown.contains(it)) {
            let mut next = parent(*item);
            while let Some(id) = next.filter(|id| above.insert(format!("{id}/"))) {
                next = parent(id);
            }
        }
        if items.iter().all(|it| shown.contains(it)) {
            return;
        }
        // ponytail: every group opens, because which one has it isn't kept.
        let group = self.view.timeline.rows.group.as_ref();
        let group = group.map(|field| format!("{field}:"));
        let closed = &mut self.view.timeline.rows.closed;
        let was = closed.len();
        closed.retain(|it| {
            // Below a group, the name of that group comes after it.
            let start = it.split_inclusive('/').next().unwrap_or_default();
            let is_group = group.as_ref().is_some_and(|group| it.starts_with(group));
            !above.contains(start) && !is_group
        });
        if closed.len() != was {
            self.view_changed(cx);
        }
    }

    /// Opens the timeline with only these work items. "Clear filters" brings the others back.
    pub fn show_on_timeline(&mut self, items: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else { return };
        let is_here: HashSet<u64> = opened.items.iter().copied().collect();
        let (inside, outside): (Vec<u64>, Vec<u64>) =
            items.iter().partition(|it| is_here.contains(it));
        // Work of others can hold up what is in the plan.
        if !outside.is_empty() {
            let what = match (items.len(), outside.len()) {
                (1, _) => "It isn't".to_string(),
                (_, 1) => "1 of them isn't".into(),
                (_, count) => format!("{} of them aren't", thousands(count as u64)),
            };
            self.say(format!("{what} in this plan"), cx);
        }
        if inside.is_empty() {
            return;
        }
        self.tab = TIMELINE;
        self.view.list = false;
        self.view.timeline.filter = Default::default();
        self.view.narrow = PlanFilter {
            only: inside.clone(),
            ..PlanFilter::default()
        };
        self.show_controls(window, cx);
        self.view_changed(cx);
        self.open_above(&inside, cx);
        let wanted: HashSet<u64> = inside.into_iter().collect();
        let mut rows = self.shown.iter();
        let first = rows.find_map(|row| match row {
            Row::Item { id, .. } => Some(*id).filter(|it| wanted.contains(it)),
            _ => None,
        });
        let row = first.and_then(|it| self.row_of(it));
        self.table.update(cx, |table, cx| {
            table.clear_ticks(cx);
            if let Some(row) = row {
                table.choose_row(row, cx);
            }
        });
        if let Some(first) = first {
            self.chart.update(cx, |chart, cx| chart.bring(first, cx));
        }
        self.table.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn is_on_timeline(&self) -> bool {
        self.tab == TIMELINE
    }

    /// The calendar, when that is what shows.
    pub fn calendar(&self) -> Option<Entity<Calendar>> {
        self.pages.calendar.clone().filter(|_| self.tab == CALENDAR)
    }

    /// The work item that the shortcuts are about.
    pub fn current(&self, cx: &App) -> Option<u64> {
        match self.tab {
            TIMELINE => self.table.read(cx).current(cx),
            CALENDAR => self.pages.calendar.as_ref()?.read(cx).current(),
            program::TAB => self.card_now(),
            DEPENDENCIES => self.pages.dependencies.as_ref()?.read(cx).current(),
            _ => None,
        }
    }

    /// Where a menu opens that someone asked for with the keyboard.
    pub fn spot(&self, cx: &App) -> Option<Point<Pixels>> {
        let page = self.pages.dependencies.as_ref();
        let page = page.filter(|_| self.tab == DEPENDENCIES)?;
        page.read(cx).spot()
    }

    /// Where the keyboard goes when something over this part closes.
    pub fn focus_now(&self, cx: &App) -> FocusHandle {
        let pages = &self.pages;
        let focus = match self.tab {
            TIMELINE => Some(self.table.focus_handle(cx)),
            CALENDAR => pages.calendar.as_ref().map(|it| it.focus_handle(cx)),
            program::TAB => Some(self.program.focus.clone()),
            DEPENDENCIES => pages.dependencies.as_ref().map(|it| it.focus_handle(cx)),
            _ => None,
        };
        focus.unwrap_or_else(|| self.focus.clone())
    }

    /// The names of teams by their id. Jira can give only the id of one, and then work has it.
    fn team_names(&self, cx: &App) -> HashMap<String, SharedString> {
        let mut all = HashMap::new();
        let names = self.area.read(cx).names();
        let field = names.and_then(|it| it.field_of_type("atlassian-team"));
        if let Some((opened, field)) = self.opened.as_ref().zip(field) {
            let items = opened.items.iter();
            let items = items.filter_map(|id| opened.index.item(*id)?.first(field));
            all.extend(items.map(|it| (it.id.to_string(), it.name.to_string().into())));
        }
        let teams = self.plan.iter().flat_map(|it| &it.teams);
        let named = teams.filter(|it| !it.name.is_empty());
        all.extend(named.map(|it| (it.id.clone(), it.name.clone().into())));
        all
    }

    /// The part of the plan that someone chose, which is made when it shows for the first time.
    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        match self.tab {
            program::TAB => self.program_page(window, cx),
            OVERVIEW => {
                let page = self.pages.overview.take();
                let page = page.unwrap_or_else(|| Overview::new(self, this, window, cx));
                self.pages.overview.insert(page).clone().into_any_element()
            }
            DEPENDENCIES => {
                let page = self.pages.dependencies.take();
                let page = page.unwrap_or_else(|| DependenciesPage::new(self, this, window, cx));
                let page = self.pages.dependencies.insert(page);
                page.clone().into_any_element()
            }
            RELEASES => {
                let page = self.pages.releases.take();
                let page = page.unwrap_or_else(|| ReleasesPage::new(this, cx));
                self.pages.releases.insert(page).clone().into_any_element()
            }
            CALENDAR => {
                if let (None, Some(plan)) = (&self.pages.calendar, self.in_plan.clone()) {
                    let place = (self.shell.clone(), self.area.clone(), self.copy.clone());
                    let view = self.view.calendar.clone();
                    let calendar = Calendar::of_plan(place, view, plan, window, cx);
                    let changing = cx.subscribe(&calendar, |this, _, event, _| {
                        let ViewChanged(view) = event;
                        this.view.calendar = view.clone();
                        this.save_view();
                    });
                    changing.detach();
                    self.pages.calendar = Some(calendar);
                }
                let page = self.pages.calendar.clone();
                div().size_full().children(page).into_any_element()
            }
            TEAMS => self.teams_page(cx),
            _ if self.view.list => self.table.clone().into_any_element(),
            _ => v_flex()
                .size_full()
                .child(div().flex_1().min_h_0().w_full().child(self.chart.clone()))
                .children(self.capacity.clone())
                .into_any_element(),
        }
    }

    fn lay_over(&self, cx: &mut Context<Self>) {
        let opened = self.opened.clone();
        let index = opened.as_ref().map(|it| it.index.clone());
        *self.copy.over.borrow_mut() = Some(Over {
            plan: self.id.clone(),
            opened,
        });
        self.area.update(cx, |area, _| area.lay_over(index));
    }

    /// Reads the plan and puts it over the work items as they are now.
    /// With `JIRST_TIMING=1`, prints how long that took.
    fn read(&mut self, cx: &mut Context<Self>) {
        let started = std::env::var_os("JIRST_TIMING").map(|_| std::time::Instant::now());
        let area = self.area.read(cx);
        let version = area.version();
        let (Some(index), Some(names)) = (area.index_outside_plans(), area.names()) else {
            // It draws again when they are there.
            return;
        };
        (self.version, self.is_stale) = (version, false);
        self.trouble = None;
        let plan = stored(&self.copy)
            .into_iter()
            .find(|(id, _)| *id == self.id);
        let plan = match plan {
            Some((_, Ok(plan))) => plan,
            Some((_, Err(error))) => return self.nothing(error.to_string(), cx),
            None => return self.nothing("This plan is gone".into(), cx),
        };
        let opened = {
            let store = self.copy.store.borrow();
            let Some(store) = store.as_ref() else { return };
            self.fields = store.references(RefKind::Field).unwrap_or_default();
            plan::open(&plan, store, index, names, Utc::now(), names.zone())
        };
        cx.notify();
        self.plan = Some(plan);
        match opened {
            Ok(opened) => self.opened = Some(Arc::new(opened)),
            Err(error) => return self.nothing(error.to_string(), cx),
        }
        if self.is_top {
            self.lay_over(cx);
        }
        self.mark();
        self.show_columns(cx);
        self.show(cx);
        self.arrange(cx);
        self.resolve(cx);
        self.follow_card(cx);
        // Its result was about the plan as it was.
        if self.scheduling.is_some() {
            self.work_out(cx);
        }
        if let Some(started) = started {
            println!("plan: {} ms", started.elapsed().as_millis());
        }
    }

    /// Jira can answer hundreds of changes in a row, and each answer is news. This leaves most of
    /// the time to the person who is working in the plan.
    fn rest(&mut self, took: Duration, cx: &mut Context<Self>) {
        if took < SLOW || self.arriving == Some(self.version) {
            return;
        }
        self.arriving = None;
        self.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(took * 2).await;
            let _ = this.update(cx, |this, cx| {
                this.resting = None;
                cx.notify();
            });
        }));
    }

    fn nothing(&mut self, why: String, cx: &mut Context<Self>) {
        cx.notify();
        self.trouble = Some(why.into());
        self.opened = None;
        self.card = None;
        (self.capacity, self.scheduling) = (None, None);
        if self.is_top {
            self.lay_over(cx);
        }
    }

    /// Works out what is different and what is wrong.
    fn mark(&mut self) {
        let (Some(plan), Some(opened)) = (&self.plan, &self.opened) else {
            return;
        };
        let store = self.copy.store.borrow();
        let scenario = plan.scenario();
        let all = store.as_ref().and_then(|it| review(scenario, it).ok());
        let help = Help::for_texts(&self.copy);
        let all = all.unwrap_or_default();
        let mut marks = Marks::new(scenario.colour, &all, &scenario.steps, &help);
        marks.wrong = warnings::per_item(opened, &self.view.warnings_off);
        self.marks = Rc::new(marks);
    }

    fn show_columns(&mut self, cx: &mut Context<Self>) {
        let columns = self.view.columns();
        let column = |it: &Column| match own_column(&it.field) {
            Some(name) => Some(export::field(&it.field, name)),
            None => self
                .fields
                .iter()
                .find(|field| field.id == it.field)
                .cloned(),
        };
        let fields = columns.iter().filter_map(column);
        let fields: Vec<Reference> = std::iter::once(work_column()).chain(fields).collect();
        let widths = columns.iter();
        let widths = widths.filter_map(|it| Some((it.field.clone(), it.width?)));
        let mut widths: HashMap<String, f32> = widths.collect();
        // Beside the bars there is room for a status next to it.
        let of_work = if self.view.list { 340. } else { 310. };
        widths.entry(WORK.into()).or_insert(of_work);
        let names = self.area.read(cx).names();
        let can_sort =
            |it: &String| it == WORK || names.is_some_and(|names| names.can_sort(it.as_str()));
        let sortable = fields.iter().map(|it| it.id.clone());
        let sortable = sortable.filter(can_sort).collect();
        let sort = self.view.timeline.rows.sort.as_ref();
        let sort = sort.map(|it| match &*it.field {
            "summary" => (WORK.to_string(), it.down),
            field => (field.to_string(), it.down),
        });
        let is_by_rank = sort.is_none();
        let is_list = self.view.list;
        self.chart.update(cx, |chart, _| chart.is_hidden = is_list);
        self.table.update(cx, |table, cx| {
            // Beside bars there is one for both.
            table.show_scrollbar(is_list);
            table.set_widths(widths, cx);
            table.set_columns(fields, sortable, None, cx);
            table.set_sorts(sort.into_iter().collect(), is_by_rank, cx);
        });
    }

    /// Puts the rows and bars on the screen.
    fn show(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(opened)) = (&self.plan, self.opened.clone()) else {
            return;
        };
        let area = self.area.read(cx);
        let Some(names) = area.names() else { return };
        let (index, now) = (&*opened.index, Utc::now());
        let view = TimelineView {
            rows: self.view.timeline.rows.clone(),
            ..self.view.timeline.clone()
        };
        let mut items = work(&opened.items, &view, true, index, names, now).items;
        let levels = names.levels();
        let (highest, lowest) = self.view.levels;
        let only: HashSet<u64> = self.view.narrow.only.iter().copied().collect();
        items.retain(|id| {
            // Someone asked for these, whatever level they have.
            if only.contains(id) {
                return true;
            }
            let kind = index.item(*id).and_then(|it| it.first("issuetype"));
            let level = kind.and_then(|kind| levels.get(&*kind.id)).copied();
            let level = level.unwrap_or_default();
            level >= i64::from(lowest) && highest.is_none_or(|top| level <= i64::from(top))
        });
        let all_open = RowsView {
            closed: Vec::new(),
            ..view.rows.clone()
        };
        // A schedule that nobody accepted yet shows in the bars only.
        let preview = self.preview().cloned();
        let drawn = preview.clone().unwrap_or_else(|| opened.clone());
        let kinds = view.kinds(names);
        // ponytail: another end outside the plan has dates only for the usual types, so with other
        // types a link to there never says that it is late.
        let links = match kinds == TimelineView::default().kinds(names) {
            true => drawn.dependencies.clone(),
            false => dependencies(
                &opened.items,
                &kinds,
                &drawn.spans,
                plan.same_period,
                index,
                names,
            ),
        };
        let narrowed = {
            let filters = (&self.view.narrow, &view.filter);
            let is_wrong = |id| self.marks.wrong.contains_key(&id);
            plan::narrow(filters, &opened, &links, plan, names, is_wrong, now)
        };
        let (matches, unanswered) = match narrowed {
            Ok(matches) => (matches, None),
            // Everything shows, and a note says why.
            Err(part) => (None, Some(part)),
        };
        let also = matches.as_ref().filter(|_| self.view.full_hierarchy);
        let also = also.map(|it| plan::whole(it, index));
        let group = view.rows.group.as_deref();
        let groups = &self.view.groups;
        let lanes = group.and_then(|it| plan::lanes(it, groups, &opened, plan, names));
        let more = More {
            lanes: lanes.as_ref(),
            also: also.as_ref(),
        };
        let rows_of = |view: &RowsView| {
            rows::rows_with(&items, matches.as_ref(), view, true, more, index, names)
        };
        let ids_of = |rows: &[Row]| {
            let ids = rows.iter().filter_map(|row| match row {
                Row::Item { id, .. } => Some(*id),
                _ => None,
            });
            ids.collect::<Vec<u64>>()
        };
        let every = rows_of(&all_open);
        // The place in the order doesn't depend on what someone looks at.
        let in_order = match matches.is_none() && group.is_none() {
            true => ids_of(&every.rows),
            false => {
                let plain = RowsView {
                    group: None,
                    ..all_open.clone()
                };
                ids_of(&rows::rows(&items, None, &plain, true, index, names).rows)
            }
        };
        let places: HashMap<u64, usize> = in_order.into_iter().zip(1..).collect();
        // A closed row stands for the links of what would be below it.
        let below = match view.rows.closed.is_empty() {
            true => HashSet::new(),
            false => ids_of(&every.rows).into_iter().collect(),
        };
        let mut shown = match view.rows.closed.is_empty() {
            true => every,
            false => rows_of(&view.rows),
        };
        name_groups(&mut shown.rows, group, index);
        for row in &mut shown.rows {
            if let Row::Item { id, muted, .. } = row {
                *muted |= opened.outside.contains_key(id);
            }
        }

        let sprint_field = names.sprint_field().unwrap_or_default();
        let boards = plan.sources.iter().filter_map(|it| match it {
            Source::Board(id) => Some(id.clone()),
            _ => None,
        });
        let boards: HashSet<String> = boards
            .chain(opened.points.values().map(|it| it.board.clone()))
            .collect();
        let facts = || opened.items.iter().filter_map(|id| index.item(*id));
        let used = facts().flat_map(|it| it.items(sprint_field));
        let used: HashSet<&str> = used.map(|it| &*it.id).collect();
        let mut sprints = names.sprints();
        sprints.retain(|(it, _)| {
            boards.contains(&it.board.to_string()) || used.contains(&*it.id.to_string())
        });
        let open = sprints.iter().map(|(sprint, _)| sprint.clone());
        let days = sprint_days(&open.collect::<Vec<_>>(), names.zone());
        let spaces = facts().filter_map(|it| Some(it.first("project")?.id.to_string()));
        let mut in_order: Vec<String> = Vec::new();
        for space in spaces {
            if !in_order.contains(&space) {
                in_order.push(space);
            }
        }
        let spaces: HashSet<String> = in_order.iter().cloned().collect();
        let today = now.with_timezone(&names.zone()).date_naive();
        let mut versions = versions_on_top(&spaces, names, today);
        let crossed = plan.releases.iter().enumerate();
        versions.extend(crossed.filter_map(|(at, release)| {
            let last = release.dates(names).1?;
            Some(OnTop {
                id: format!("release-{at}"),
                field: "fixVersions".into(),
                values: release.versions.clone(),
                name: release.name.clone(),
                about: "Cross-space release, only in this plan".into(),
                first: None,
                last,
                state: match release.is_released(names) {
                    true => State::Released,
                    false if last < today => State::Overdue,
                    false => State::Unreleased,
                },
            })
        }));
        versions.sort_by(|a, b| (a.last, &a.id).cmp(&(b.last, &b.id)));
        let rules = plan.dates.rules(names);
        let dated_by = [&rules.start, &rules.end, sprint_field, "fixVersions"];
        let dated_by = dated_by.map(String::from).to_vec();
        let in_plan = InPlan {
            id: self.id.clone(),
            opened: opened.clone(),
            rules: rules.clone(),
            dated_by: dated_by.clone(),
            sprints: Rc::new(sprints.iter().map(|(it, _)| it.id).collect()),
            spaces: plan::spaces(plan, &opened, names).into(),
            marks: self.marks.clone(),
            teams: {
                let names = self.team_names(cx);
                let teams = plan.teams.iter();
                teams
                    .map(|it| (names.get(&it.id).cloned().unwrap_or_default(), it.clone()))
                    .collect()
            },
            estimate: plan.estimate,
        };
        let others = linked(&opened.items, &kinds, index);
        let (mut fixed, mut unlinkable) = {
            let store = self.copy.store.borrow();
            refused_spaces(&spaces, &others, index, store.as_ref())
        };
        if preview.is_some() {
            // What someone drags there would start from dates that the plan doesn't have.
            fixed.extend(spaces.iter().cloned());
            unlinkable.extend(spaces.iter().cloned());
        }
        let is_at = |all: &Opened, id: &u64| {
            let span = all.spans.get(id)?;
            Some((span.start.map(|it| it.0), span.end.map(|it| it.0)))
        };
        let before = opened
            .items
            .iter()
            .filter(|id| preview.is_some() && is_at(&opened, id) != is_at(&drawn, id));
        let before = before.filter_map(|id| Some((*id, opened.spans.get(id)?.clone())));
        let before: HashMap<u64, Span> = before.collect();
        let outside = self.sprints_outside(&sprints);
        let mut marks = (*self.marks).clone();
        marks.places = places;
        marks.cells = cells(
            self.view.columns(),
            (&opened, plan, names),
            &links,
            &marks.wrong,
        );
        marks.team_column = Some(team_field(names).unwrap_or(TEAM).into());
        self.marks = Rc::new(marks);
        // The other ends of links never move along with a parent that is here.
        let is_here: HashSet<u64> = opened.items.iter().copied().collect();
        let (spans, elsewhere) = drawn
            .spans
            .iter()
            .map(|(id, span)| (*id, span.clone()))
            .partition(|(id, _)| is_here.contains(id));
        let data = TimelineData {
            spans,
            elsewhere,
            rules: Some(rules),
            sprints,
            sprint_days: days,
            versions,
            scope: opened.items.clone(),
            fixed,
            unlinkable,
            links,
            marks: Some(self.marks.clone()),
            dated_by,
            before,
            outside,
            capacity: Some((self.view.capacity, !plan.teams.is_empty())),
            teams: opened.teams(plan, names),
        };
        let built_in = built_in(plan, names, &self.view);
        self.unanswered = unanswered;
        self.counts = (shown.total, items.len());
        self.scope = items;
        if let Some(calendar) = &self.pages.calendar {
            let plan = in_plan.clone();
            calendar.update(cx, |calendar, cx| calendar.set_plan(plan, cx));
        }
        self.in_plan = Some(in_plan);
        if self.spaces != in_order {
            // What there is to choose comes from these.
            *self.offers.spaces.borrow_mut() = Some(FieldFilter {
                field: "project".into(),
                test: Test::Any(vec![Some(Choice {
                    name: String::new(),
                    ids: in_order.clone(),
                })]),
            });
            self.spaces = in_order;
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.tell_spaces(cx));
            });
        }
        self.shown = shown.rows.clone();
        let tree = Tree {
            adding: {
                let adding = self.adding.as_ref();
                adding.map(|(at, row)| (at.clone(), row.clone().into()))
            },
            fits: Some(self.fits(cx)),
            ..self.ways_to_create()
        };
        let marks = self.marks.clone();
        self.table.update(cx, |table, cx| {
            table.set_marks(marks, cx);
            table.news(cx);
            table.show_rows(shown, tree, cx);
        });
        let now = self.view.to_save();
        self.views.update(cx, |views, cx| {
            views.set_built_in(built_in);
            views.set_now(now, cx);
        });
        self.chart.update(cx, |chart, cx| {
            chart.set_below(below, cx);
            chart.show(view, data, cx);
        });
        self.show_capacity(cx);
    }

    /// Someone wants to see something else.
    fn view_changed(&mut self, cx: &mut Context<Self>) {
        self.save_view();
        self.mark();
        self.show_columns(cx);
        self.show(cx);
        cx.notify();
    }

    fn save_view(&self) {
        if let Ok(view) = serde_json::to_string(&self.view)
            && let Some(store) = self.copy.store.borrow_mut().as_mut()
        {
            // Without it, only the next start is different.
            let _ = store.set_setting(&format!("{VIEW}{}", self.id), &view);
        }
    }

    // Changing the plan.

    /// Puts a change in the scenario, as one step to undo. A message says why it didn't work.
    pub fn change(&mut self, change: PlanChange, cx: &mut Context<Self>) {
        if let Err(why) = self.try_change(change, cx) {
            self.say(why, cx);
            // A bar that was dropped goes back.
            self.show(cx);
        }
    }

    pub fn try_change(&mut self, change: PlanChange, cx: &mut Context<Self>) -> Result<(), String> {
        self.write(|plan| put(plan, change), cx)
    }

    fn write(
        &mut self,
        act: impl FnOnce(&mut Plan) -> Result<(), PlanError>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut was = {
            let mut store = self.copy.store.borrow_mut();
            let store = store.as_mut().ok_or(CLOSING)?;
            change_stored(store, &self.id, act)?
        };
        self.read(cx);
        if let Some(now) = &self.plan {
            let before = was.clone();
            // Looking at another scenario is no step.
            was.open = now.open;
            if was != *now {
                self.undo.push((before, now.clone()));
                if self.undo.len() > STEPS_BACK {
                    self.undo.remove(0);
                }
            }
        }
        Ok(())
    }

    /// The same for what isn't in a scenario, such as a setting.
    fn set(&mut self, act: impl FnOnce(&mut Plan), cx: &mut Context<Self>) {
        let act = |plan: &mut Plan| {
            act(plan);
            Ok(())
        };
        if let Err(why) = self.write(act, cx) {
            self.say(why, cx);
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let Some((before, mut after)) = self.undo.pop() else {
            return;
        };
        let undone = {
            let mut store = self.copy.store.borrow_mut();
            let undone = store.as_mut().map(|store| {
                store.change_plan(&self.id, |plan| {
                    // Something else can have changed it since, and that stays.
                    after.open = plan.open;
                    let is_same = *plan == after;
                    if is_same {
                        *plan = before;
                    }
                    is_same
                })
            });
            undone.is_some_and(|it| it.is_ok_and(|it| it))
        };
        if !undone {
            self.undo.clear();
            self.say("The plan changed since, so this can't be undone", cx);
        }
        self.read(cx);
    }

    /// Jira gave a new work item its real id. The core did the same in the plan and its view.
    pub fn is_real(&mut self, was: u64, id: u64, cx: &mut Context<Self>) {
        // Those plans still have the old id.
        self.undo.clear();
        let saved = {
            let store = self.copy.store.borrow();
            let setting = format!("{VIEW}{}", self.id);
            store.as_ref().and_then(|it| it.setting(&setting).ok()?)
        };
        if let Some(view) = saved.and_then(|it| serde_json::from_str(&it).ok()) {
            self.view = view;
            self.is_old_filter = true;
        }
        self.views
            .update(cx, |views, cx| views.is_real(was, id, cx));
        match &mut self.adding {
            Some((NewAt::Below { parent, .. }, _)) if *parent == was => *parent = id,
            Some((NewAt::After { item, parent, .. }, _)) => {
                for it in std::iter::once(item).chain(parent).filter(|it| **it == was) {
                    *it = id;
                }
            }
            _ => {}
        }
        self.table
            .update(cx, |table, cx| table.is_real(was, id, cx));
        self.chart
            .update(cx, |chart, cx| chart.is_real(was, id, cx));
        self.program.is_real(was, id);
        if let Some((card, _)) = &self.card {
            card.update(cx, |card, _| card.is_real(was, id));
        }
        if let Some(calendar) = &self.pages.calendar {
            calendar.update(cx, |calendar, cx| calendar.is_real(was, id, cx));
        }
        if let Some(page) = &self.pages.dependencies {
            page.update(cx, |page, _| page.is_real(was, id));
        }
        if let Some(scheduling) = &mut self.scheduling {
            scheduling.is_real(was, id);
        }
        // The rows have the new id already, and only a read brings what is in it.
        self.arriving = Some(self.area.read(cx).version());
        self.news(cx);
    }

    /// The plan can be another one now, by something that someone did here. That doesn't wait.
    pub fn news(&mut self, cx: &mut Context<Self>) {
        self.resting = None;
        self.is_stale = true;
        cx.notify();
    }

    /// Something in it was saved to Jira.
    fn is_saved(&mut self, cx: &mut Context<Self>) {
        self.undo.clear();
        self.read(cx);
    }

    fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let (shell, text) = (self.shell.clone(), text.into());
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.say(text, cx));
        });
    }

    // Sources that Jira has to answer.

    /// Sync has other settings or answers for this board, or didn't get them.
    pub fn board_news(&mut self, board: &str, failed: Option<&str>, cx: &mut Context<Self>) {
        let source = Source::Board(board.into());
        let is_ours = self.plan.as_ref().is_some_and(|plan| {
            let of_teams = plan.teams.iter().filter_map(|it| it.source.as_ref());
            plan.sources.iter().chain(of_teams).any(|it| *it == source)
        });
        if !is_ours {
            return;
        }
        if let Some(why) = failed {
            self.failed.push((source, why.into()));
        }
        self.is_stale = true;
        cx.notify();
    }

    /// Asks Jira for what the plan waits for. Boards go one by one, because sync looks after one.
    fn resolve(&mut self, cx: &mut Context<Self>) {
        let Some(opened) = self.opened.clone().filter(|_| self.is_top) else {
            return;
        };
        let has_failed = |source: &Source| self.failed.iter().any(|(it, _)| it == source);
        let mut boards = opened.waits.iter().filter_map(|source| match source {
            Source::Board(id) if !has_failed(source) => Some(id),
            _ => None,
        });
        let board = boards.next().map(|id| {
            let store = self.copy.store.borrow();
            let store = store.as_ref();
            let settings = store.and_then(|it| it.board_settings(id).ok()?);
            let answers = store.and_then(|it| it.board_answers(id).ok());
            // Its filter can only be asked once its settings are here.
            let mut asks: Vec<String> = answers
                .iter()
                .flat_map(|it| it.queries())
                .cloned()
                .collect();
            asks.extend(settings.map(|_| String::new()));
            asks.sort();
            asks.dedup();
            OpenBoard {
                id: id.clone(),
                asks,
                spaces: Vec::new(),
            }
        });
        if board != self.watched {
            self.watched = board.clone();
            self.area.update(cx, |area, cx| match board {
                Some(board) => area.watch(board, cx),
                None => area.stop_watching(cx),
            });
        }
        let filters = opened.waits.iter().filter_map(|source| match source {
            Source::Filter(id) => Some(id.clone()),
            _ => None,
        });
        for id in filters.collect::<Vec<_>>() {
            if self.asked.insert(id.clone()) {
                self.ask(id, cx);
            }
        }
    }

    /// Asks Jira what a filter finds.
    fn ask(&mut self, id: String, cx: &mut Context<Self>) {
        let filters = self.copy.filters();
        let jql = filters.iter().find(|it| it.id == id);
        let jql = jql
            .and_then(|it| it.json["jql"].as_str())
            .unwrap_or_default();
        let jql = jql.to_string();
        let shell = self.shell.upgrade();
        let questions = shell.and_then(|shell| shell.read(cx).editing.questions.clone());
        let source = Source::Filter(id);
        let (Some(questions), Ok(query)) = (questions, parse(&jql)) else {
            let why = "Jirst can't ask Jira now".into();
            return self.failed.push((source, why));
        };
        let stop = Arc::new(AtomicBool::new(false));
        let answering = cx.background_spawn(async move {
            let go_on = |_: &_| !stop.load(std::sync::atomic::Ordering::Relaxed);
            ask_jira(&*questions, &query, "", |_| true, Utc::now(), go_on)
        });
        self.asking.push(cx.spawn(async move |this, cx| {
            let answer = answering.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(results) => {
                        if let Some(store) = this.copy.store.borrow_mut().as_mut() {
                            // Then the plan goes on waiting for it.
                            let _ = store.save_answer(&jql, &results);
                        }
                    }
                    Err(error) => {
                        let why = crate::edit::why(&error);
                        this.failed.push((source, why));
                    }
                }
                this.is_stale = true;
                cx.notify();
            });
        }));
    }

    /// The day it is for the person who is signed in.
    fn today(&self, cx: &App) -> NaiveDate {
        let names = self.area.read(cx).names();
        let now = Utc::now();
        names.map_or(now.date_naive(), |it| {
            now.with_timezone(&it.zone()).date_naive()
        })
    }

    /// The sprints of boards that aren't in the plan. Only for a plan with teams, because then
    /// it matters that they have no capacity.
    fn sprints_outside(&self, sprints: &[(Sprint, bool)]) -> HashSet<u64> {
        let Some(plan) = self.plan.as_ref().filter(|it| !it.teams.is_empty()) else {
            return HashSet::new();
        };
        let store = self.copy.store.borrow();
        let boards = store
            .as_ref()
            .and_then(|it| it.references(RefKind::Board).ok());
        let boards = boards.unwrap_or_default();
        let of_teams = plan.teams.iter().filter_map(|it| it.source.as_ref());
        let sources: Vec<&Source> = plan.sources.iter().chain(of_teams).collect();
        let is_here = |board: &str| {
            let place = boards.iter().find(|it| it.id == board);
            let place = place.map(|it| it.json["location"]["projectId"].to_string());
            let place = place.unwrap_or_default();
            sources.iter().any(|source| match source {
                Source::Board(id) => id == board,
                Source::Space(id) => *id == place.trim_matches('"'),
                Source::Filter(_) => false,
            })
        };
        let outside = sprints.iter();
        let outside = outside.filter(|(it, _)| it.board != 0 && !is_here(&it.board.to_string()));
        outside.map(|(it, _)| it.id).collect()
    }

    /// What to call a source.
    fn name_of(&self, source: &Source) -> String {
        sources::name(&self.copy, source)
    }

    // What someone does in the rows and bars.

    fn on_chart(
        &mut self,
        _: &Entity<Timeline>,
        event: &TimelineEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TimelineEvent::View(view) => {
                self.view.timeline = TimelineView {
                    columns: std::mem::take(&mut self.view.timeline.columns),
                    ..(**view).clone()
                };
                self.view_changed(cx);
            }
            TimelineEvent::Split(width) => {
                if let Some(store) = self.copy.store.borrow_mut().as_mut() {
                    let _ = store.set_setting(WIDTH, &width.round().to_string());
                }
            }
            TimelineEvent::Change { steps, .. } => {
                let change = PlanChange {
                    steps: steps.clone(),
                    teams: Vec::new(),
                };
                self.change(change, cx);
            }
            TimelineEvent::Link(step) => {
                let change = PlanChange {
                    steps: vec![(**step).clone()],
                    teams: Vec::new(),
                };
                self.change(change, cx);
            }
            TimelineEvent::Unlink { item, link } => {
                let (item, link) = (*item, link.clone());
                let ask = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.ask_unlink(item, &link, window, cx);
                };
                page::with_shell(&self.shell, ask, window, cx);
            }
            TimelineEvent::Capacity(is_on) => {
                self.view.capacity = *is_on;
                self.view_changed(cx);
            }
        }
    }

    fn on_table(
        &mut self,
        table: &Entity<WorkTable>,
        event: &WorkTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkTableEvent::Opened(id) => {
                let in_tab = self.shell.update(cx, |shell, cx| {
                    let in_tab = shell.wants_tab();
                    if in_tab {
                        shell.open_item(*id, window, cx);
                    }
                    in_tab
                });
                if !in_tab.unwrap_or_default() {
                    self.open_card(*id, false, window, cx);
                }
            }
            WorkTableEvent::Moved(id) => {
                if self.card.is_some() {
                    self.open_card(*id, false, window, cx);
                }
            }
            WorkTableEvent::Ticked => {
                let shell = self.shell.clone();
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |_, cx| cx.notify());
                });
            }
            WorkTableEvent::Sorted => {
                let sort = table.read(cx).sorts(cx).last().cloned();
                self.view.timeline.rows.sort = sort.map(|(field, down)| Sort {
                    field: match &*field {
                        WORK => "summary".into(),
                        _ => field,
                    },
                    down,
                });
                self.view_changed(cx);
            }
            WorkTableEvent::ColumnsChanged | WorkTableEvent::WidthsChanged => {
                let table = table.read(cx);
                let columns = table.fields(cx).iter().map(|it| Column {
                    field: it.id.clone(),
                    width: table.widths(cx).get(&it.id).copied(),
                });
                *self.view.columns_mut() = columns.collect();
                self.save_view();
                let now = self.view.to_save();
                let names = self.area.read(cx).names();
                let known = self.plan.as_ref().zip(names);
                // Those of Jirst keep the columns of the list.
                let built_in = known.map(|(plan, names)| built_in(plan, names, &self.view));
                self.views.update(cx, |views, cx| {
                    if let Some(built_in) = built_in {
                        views.set_built_in(built_in);
                    }
                    views.set_now(now, cx);
                });
                cx.notify();
            }
            WorkTableEvent::Scrolled => {}
            WorkTableEvent::Toggled(row, open) => {
                let closed = &mut self.view.timeline.rows.closed;
                closed.retain(|it| it != row);
                if !open {
                    closed.push(row.clone());
                }
                self.view_changed(cx);
            }
            WorkTableEvent::Create(at) => self.start_new(at.clone(), window, cx),
            WorkTableEvent::Dropped {
                items,
                target,
                place,
                under,
            } => self.dropped(items, (*target, *place, *under), cx),
            WorkTableEvent::Ranked(item, end) => self.rank(*item, *end, cx),
        }
    }

    /// Moves a work item to one end of those beside it.
    pub fn rank(&mut self, item: u64, to: End, cx: &mut Context<Self>) {
        if !self.is_by_rank() {
            return self.say(BY_RANK, cx);
        }
        if let Some(place) = end_of(&self.shown, item, to) {
            self.send(Vec::new(), Some((vec![item], place)), cx);
        }
    }

    fn is_by_rank(&self) -> bool {
        self.view.timeline.rows.sort.is_none()
    }

    /// Gives work items another parent or another place.
    fn dropped(&mut self, items: &[u64], at: (u64, Where, Option<u64>), cx: &mut Context<Self>) {
        let order = Order {
            is_nested: self.view.timeline.rows.nested,
            is_grouped: self.view.timeline.rows.group.is_some(),
        };
        let landed = {
            let store = self.copy.store.borrow();
            let (Some(opened), Some(store)) = (&self.opened, store.as_ref()) else {
                return;
            };
            let scope = self.scope.iter().copied().collect();
            landed(items, at, &order, &scope, &opened.index, store)
        };
        let (moves, items) = match landed {
            Ok(landed) => landed,
            Err(why) => return self.say(why, cx),
        };
        let (target, place, _) = at;
        let ranks = place != Where::On && self.is_by_rank();
        if place != Where::On && !ranks {
            self.say(BY_RANK, cx);
        }
        let place = match place {
            Where::Above => Place::Before(target),
            _ => Place::After(target),
        };
        self.send(moves, ranks.then_some((items, place)), cx);
    }

    fn send(
        &self,
        moves: Vec<(u64, Option<u64>)>,
        ranks: Option<(Vec<u64>, Place)>,
        cx: &mut Context<Self>,
    ) {
        if moves.is_empty() && ranks.is_none() {
            return;
        }
        let shell = self.shell.clone();
        // It comes back here.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.put_rows(&moves, ranks, cx));
        });
    }

    /// Tells the table which row can be the parent of the ones in the hand.
    fn fits(&self, cx: &Context<Self>) -> crate::all_work::tree::Fits {
        let this = cx.weak_entity();
        Rc::new(move |items, to, cx| {
            let Some(this) = this.upgrade() else {
                return true;
            };
            let this = this.read(cx);
            let store = this.copy.store.borrow();
            let (Some(opened), Some(store)) = (&this.opened, store.as_ref()) else {
                return true;
            };
            let levels = levels(&store.references(RefKind::WorkType).unwrap_or_default());
            let mut items = items.iter();
            items.all(|id| why_not(*id, Some(to), &levels, &opened.index, store).is_none())
        })
    }

    // Making work.

    fn ways_to_create(&self) -> Tree {
        let store = self.copy.store.borrow();
        let kinds = store
            .as_ref()
            .and_then(|it| it.references(RefKind::WorkType).ok());
        let levels = levels(&kinds.unwrap_or_default());
        let above = levels.iter().filter(|(_, level)| **level >= 0);
        Tree {
            creates: true,
            // In a group, it would have to get the value of that group.
            between: self.is_by_rank() && self.view.timeline.rows.group.is_none(),
            progress: self.view.timeline.progress,
            parents: above.map(|(id, _)| id.clone()).collect(),
            ..Tree::default()
        }
    }

    /// The types that a new row can have there, the one that was used last, and the space.
    fn types_at(&self, at: &NewAt, cx: &App) -> Option<(Vec<Named>, String, String)> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let space = |item: u64| {
            let item = shell.item(item)?;
            Some(item.fields["project"]["id"].as_str()?.to_string())
        };
        match at {
            NewAt::Below { parent, .. }
            | NewAt::After {
                parent: Some(parent),
                ..
            } => {
                let (types, last) = shell.types_below(&shell.item(*parent)?)?;
                Some((types, last, space(*parent)?))
            }
            NewAt::After {
                item, parent: None, ..
            } => {
                let (levels, space) = (shell.levels(), space(*item)?);
                let level = shell.level_of(&shell.item(*item)?);
                let store = self.copy.store.borrow();
                let store = store.as_ref()?;
                let mut types = store.create_types(&space).ok()??;
                types.retain(|it| levels.get(&*it.id) == Some(&level));
                let last = store.setting(&last_type(&space)).ok().flatten();
                let last = last.filter(|last| types.iter().any(|it| *it.id == **last));
                let first = last.or_else(|| Some(types.first()?.id.to_string()))?;
                Some((types, first, space))
            }
            // There can be several spaces, so that is for the dialog.
            NewAt::End | NewAt::Group(_) => None,
        }
    }

    /// Opens a row to type a summary in, or the dialog.
    fn start_new(&mut self, at: NewAt, window: &mut Window, cx: &mut Context<Self>) {
        let Some((types, last, space)) = self.types_at(&at, cx) else {
            return self.make(&at, None, String::new(), window, cx);
        };
        if let NewAt::Below { parent, .. } = &at {
            // It is below that one, so that has to be open.
            let of = format!("{parent}/");
            self.view.timeline.rows.closed.retain(|it| *it != of);
        }
        let area = self.area.clone();
        let row = cx.new(|cx| NewRow::new(area, types, last, window, cx));
        let place = at.clone();
        let made = move |this: &mut Self,
                         _: &Entity<NewRow>,
                         event: &NewRowEvent,
                         window: &mut Window,
                         cx: &mut Context<Self>| match event {
            NewRowEvent::Create(kind, summary) => {
                // It can have its real id by now.
                let at = this.adding.as_ref().map_or(&place, |(at, _)| at).clone();
                let kind = Some((kind.clone(), space.clone()));
                this.make(&at, kind, summary.clone(), window, cx);
            }
            NewRowEvent::Close => {
                this.adding = None;
                this.show(cx);
                this.table.focus_handle(cx).focus(window, cx);
            }
        };
        cx.subscribe_in(&row, window, made).detach();
        self.adding = Some((at, row));
        self.show(cx);
        cx.notify();
    }

    /// Makes a work item in the scenario. The row stays open for the next one.
    fn make(
        &mut self,
        at: &NewAt,
        kind: Option<(Named, String)>,
        summary: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (shell, at) = (self.shell.clone(), at.clone());
        let this = cx.weak_entity();
        // What it makes comes back here.
        window.defer(cx, move |window, cx| {
            let made = shell.update(cx, |shell, cx| {
                let (kind, space) = kind.unzip();
                match (&at, space) {
                    (
                        NewAt::Below { parent, .. }
                        | NewAt::After {
                            parent: Some(parent),
                            ..
                        },
                        _,
                    ) => shell.add_child(*parent, kind, &summary, window, cx),
                    (_, Some(space)) => {
                        let mut fields = Map::new();
                        fields.insert("summary".into(), json!(summary));
                        shell.make(space, kind, fields, None, window, cx)
                    }
                    _ => {
                        shell.create_or_say(Start::default(), window, cx);
                        None
                    }
                }
            });
            let made = made.unwrap_or(None);
            if let (Some(Some(new)), NewAt::After { item, .. }) = (made, &at) {
                let place = Some((vec![new], Place::After(*item)));
                let _ = shell.update(cx, |shell, cx| shell.put_rows(&[], place, cx));
            }
            let _ = this.update(cx, |this, cx| {
                // The next one comes below this one.
                if let (Some(Some(new)), Some((NewAt::After { item, .. }, _))) =
                    (made, &mut this.adding)
                {
                    *item = new;
                    this.show(cx);
                }
                if let Some((_, row)) = this.adding.as_ref().filter(|_| made.is_some()) {
                    row.update(cx, |row, cx| row.next(window, cx));
                }
            });
        });
    }

    // On the screen.

    fn toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = self.plan.as_ref()?;
        let undo = Button::new("undo-plan")
            .ghost()
            .small()
            .icon(IconName::Undo2)
            .tooltip_with_action("Undo", &crate::shortcuts::UndoPlan, None)
            .accessibility_label("Undo the last change of the plan")
            .disabled(self.undo.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.undo(cx)));
        let count = count_of(plan.scenario());
        let review = Button::new("review-changes")
            .small()
            .label(match count {
                0 => "Review changes".into(),
                count => format!("Review changes ({})", thousands(count as u64)),
            })
            .on_click(cx.listener(|this, _, window, cx| this.review(window, cx)));
        let of_timeline = self.is_on_timeline().then(|| {
            let settings = self.chart.update(cx, |chart, cx| {
                chart.settings_button(false, true, cx).into_any_element()
            });
            let levels = self.levels_button(cx).into_any_element();
            [
                settings,
                levels,
                self.group_button(cx).into_any_element(),
                self.columns_button(cx),
                self.views.clone().into_any_element(),
                self.export_button(cx).into_any_element(),
            ]
        });
        let left = h_flex()
            .gap_1()
            // What follows is about the scenario.
            .children(
                self.is_on_timeline()
                    .then(|| div().mr_2().child(self.ways_to_look(cx))),
            )
            .child(self.scenario_button(plan, cx))
            .child(undo)
            .children(self.warnings_button(cx));
        let right = h_flex()
            .ml_auto()
            .justify_end()
            .gap_1()
            .flex_wrap()
            .children(of_timeline.into_iter().flatten())
            .children(Shell::full_screen_button(&self.shell, cx))
            .child(page::more_button(
                plan,
                self.shell.clone(),
                Some(cx.weak_entity()),
            ))
            .child(self.schedule_button(cx))
            .child(review);
        Some(
            h_flex()
                .id("plan-tools")
                .role(Role::Toolbar)
                .aria_label("Plan")
                .flex_shrink_0()
                .flex_wrap()
                .px_4()
                .pb_2()
                .gap_2()
                .child(left)
                .child(right)
                .test_support()
                .into_any_element(),
        )
    }

    pub(crate) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_program() {
            self.step_card(step, window, cx);
        }
    }

    /// Only when there is something to choose.
    fn tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ready = TABS.into_iter().filter(|(_, is_ready)| *is_ready);
        let names: Vec<&'static str> = ready.map(|(name, _)| name).collect();
        if names.len() < 2 {
            return None;
        }
        let on = names.iter().position(|name| *name == self.tab);
        let (this, all) = (cx.weak_entity(), names.clone());
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.tab = all[at];
                this.close_card(cx);
                this.arrange(cx);
                cx.notify();
            });
        };
        let (scroll, page) = (&self.tab_scroll, cx.roles().page);
        let names = names.into_iter();
        Some(tab_row(
            "Parts of the plan",
            names,
            on,
            open,
            scroll,
            page,
            cx,
        ))
    }

    /// Every level with the names of its work types, from high to low.
    fn level_names(&self, cx: &App) -> Vec<(i8, String)> {
        let names = self.area.read(cx).names();
        let mut levels: BTreeMap<i8, Vec<String>> = BTreeMap::new();
        for (id, level) in names.map(|it| it.levels()).unwrap_or_default() {
            let name = names.and_then(|it| Some(it.work_type(id)?.name.to_string()));
            if let Some((level, name)) = i8::try_from(level).ok().zip(name) {
                let all = levels.entry(level).or_default();
                if !all.contains(&name) {
                    all.push(name);
                }
            }
        }
        let levels = levels.into_iter().rev().map(|(level, mut all)| {
            all.sort();
            (level, all.join(", "))
        });
        levels.collect()
    }

    /// Which levels show.
    fn levels_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let levels = self.level_names(cx);
        let (now, this) = (self.view.levels, cx.weak_entity());
        let button = Button::new("plan-levels")
            .ghost()
            .small()
            .dropdown_caret(true)
            .label("Levels");
        button.dropdown_menu(move |menu: PopupMenu, window, cx| {
            let highest = levels.first().map(|it| it.0);
            [("From", true), ("To", false)]
                .into_iter()
                .fold(menu, |menu, (label, is_highest)| {
                    let (levels, this) = (levels.clone(), this.clone());
                    menu.submenu(label, window, cx, move |menu, _, _| {
                        levels.iter().fold(menu, |menu, (level, name)| {
                            let (this, level) = (this.clone(), *level);
                            let is_on = match is_highest {
                                true => now.0.or(highest) == Some(level),
                                false => now.1 == level,
                            };
                            let line = PopupMenuItem::new(name.clone()).checked(is_on);
                            menu.item(line.on_click(move |_, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    let (top, low) = &mut this.view.levels;
                                    match is_highest {
                                        true => {
                                            *top = (Some(level) != highest).then_some(level);
                                            *low = level.min(*low);
                                        }
                                        false => {
                                            *low = level;
                                            *top = top.map(|it| it.max(level));
                                        }
                                    }
                                    this.view_changed(cx);
                                });
                            }))
                        })
                    })
                })
        })
    }

    /// What someone has to know about the sources and filters.
    fn notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let (Some(plan), Some(opened)) = (&self.plan, &self.opened) else {
            return Vec::new();
        };
        // Others only say which work is of a team.
        let is_in = |source: &Source| plan.sources.contains(source);
        let mut notes = Vec::new();
        if let Some(part) = &self.unanswered {
            notes.push(Note {
                text: "This filter is off, because only Jira can answer it".into(),
                detail: part.clone().into(),
                is_problem: true,
                button: None,
            });
        }
        for (at, source) in opened.waits.iter().enumerate() {
            let name = self.name_of(source);
            let why = self.failed.iter().find(|(it, _)| it == source);
            notes.push(Note {
                text: match why {
                    Some((_, why)) if is_in(source) => {
                        format!("{name} isn't in the plan now. {why}").into()
                    }
                    Some((_, why)) => {
                        format!("Jirst doesn't know which work {name} gives to its team. {why}")
                            .into()
                    }
                    None => format!("Waiting for Jira to answer {name}").into(),
                },
                detail: match why {
                    Some(_) => SharedString::default(),
                    None if is_in(source) => "Its work shows up here by itself".into(),
                    None => "It is the source of a team".into(),
                },
                is_problem: why.is_some(),
                button: why.map(|_| {
                    let button = Button::new(("ask-again", at)).link().xsmall();
                    button
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ask_again(cx);
                        }))
                }),
            });
        }
        for (at, source) in opened.gone.iter().enumerate() {
            let name = self.name_of(source);
            let gone = source.clone();
            let remove = Button::new(("remove-source", at))
                .link()
                .xsmall()
                .label("Remove from the plan");
            notes.push(Note {
                text: format!("{name} is gone, or you can't see it any more").into(),
                detail: SharedString::default(),
                is_problem: true,
                button: Some(remove.on_click(cx.listener(move |this, _, _, cx| {
                    let gone = gone.clone();
                    let remove = move |plan: &mut Plan| {
                        plan.sources.retain(|it| *it != gone);
                        let teams = plan.teams.iter_mut();
                        let its = teams.filter(|it| it.source.as_ref() == Some(&gone));
                        its.for_each(|it| it.source = None);
                    };
                    this.set(remove, cx);
                }))),
            });
        }
        notes
    }

    /// Instead of the rows.
    fn empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The source of a team adds no work.
        let is_in = |source: &Source| {
            let plan = self.plan.as_ref();
            plan.is_some_and(|it| it.sources.contains(source))
        };
        let mut more = None;
        let (title, text): (_, SharedString) = match (&self.trouble, &self.opened) {
            (Some(why), _) => ("This plan can't be shown", why.clone()),
            (None, None) => return Some(div().into_any_element()),
            (None, Some(opened)) if !opened.items.is_empty() => {
                more = self.no_match(cx).filter(|_| self.is_on_timeline());
                match more {
                    Some(_) => ("No work items match", self.why_nothing().into()),
                    None => return None,
                }
            }
            // What someone left out has to come back somewhere.
            (None, Some(_)) if self.tab == RELEASES => return None,
            (None, Some(opened)) if opened.waits.iter().any(is_in) => {
                match self.failed.is_empty() {
                    true => ("Waiting for Jira", "This takes a moment.".into()),
                    false => (
                        "Jira didn't answer",
                        "What it said is above. The work shows up here when it does.".into(),
                    ),
                }
            }
            (None, Some(_)) => (
                "No work in this plan",
                "Its boards, spaces and filters have no work, or its rules leave it all out."
                    .into(),
            ),
        };
        let settings = Button::new("open-plan-settings").label("Plan settings");
        let settings =
            settings.on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)));
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        let empty = Empty::new().header(header);
        let empty = empty.when(self.plan.is_some(), |empty| {
            let buttons = h_flex().justify_center().child(more.unwrap_or(settings));
            empty.content(EmptyContent::new().child(buttons))
        });
        let empty = div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .size_full()
            .child(empty);
        Some(empty.test_support().into_any_element())
    }
}

/// The least room for the rows and bars. With less than that, the card is in their place.
const BESIDE: Pixels = px(500.);
/// Reading a plan that takes longer than this is felt when it happens again and again.
const SLOW: Duration = Duration::from_millis(50);
const BY_RANK: &str = "Sort by rank to change the order";

impl Render for PlanScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // News would move the cards under the pointer. It comes after the drop.
        let is_held = self.program.drag_is_held();
        let can_read = !is_held && self.resting.is_none();
        if can_read && (self.is_stale || self.area.read(cx).version() != self.version) {
            cx.defer_in(window, |this, _, cx| {
                // Something else can have read it by now.
                if this.is_stale || this.area.read(cx).version() != this.version {
                    let started = cx.background_executor().now();
                    this.read(cx);
                    this.rest(cx.background_executor().now() - started, cx);
                }
            });
        }
        if self.is_old_filter {
            cx.defer_in(window, Self::show_controls);
        }
        let content = match self.empty(cx) {
            _ if self.tab == TEAMS && self.opened.is_some() => self.page(window, cx),
            Some(nothing) => nothing,
            None => self.page(window, cx),
        };
        let content = v_flex()
            .size_full()
            .children(self.schedule_bar(cx))
            .child(div().flex_1().min_h_0().w_full().child(content));
        let notes = notes_below(self.notes(cx), cx);
        let card = self.card.as_ref().map(|(card, _)| card.clone());
        let sidebar = self.shell.upgrade();
        let sidebar = sidebar.map_or(px(0.), |shell| shell.read(cx).sidebar_width(cx));
        let left = window.viewport_size().width - sidebar - card::WIDTH;
        let covers = card.is_some() && left < BESIDE;
        v_flex()
            .id("plan")
            .aria_label("Plan")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.roles().page)
            .children(self.tabs(cx))
            .children(self.toolbar(cx))
            .children(
                self.is_on_timeline()
                    .then(|| self.filter_line(cx))
                    .flatten(),
            )
            .children(notes)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .when(!covers, |it| {
                        it.child(div().flex_1().min_w_0().h_full().child(content))
                    })
                    .children(card.map(|card| {
                        div()
                            .h_full()
                            .map(|it| match covers {
                                true => it.w_full(),
                                false => it.flex_shrink_0().w(card::WIDTH),
                            })
                            .child(card)
                    })),
            )
            .test_support()
    }
}

// What the main window does with a plan.

/// What a plan does more with a work item. The palette and the menus show these too.
pub(crate) const REMOVE: &str = "Remove from plan";
const SHOW: &str = "Show on the timeline";
/// Only for a card on a program board.
const MOVE_TO: &str = "Move to";
pub(crate) const CHANGE_SPRINT: &str = "Change sprint";
const OPEN_OUTSIDE: &str = "Open outside the plan";
/// Those of every work item that a plan can keep.
const IN_A_PLAN: [&str; 10] = [
    crate::panel::menu::TO_TAB,
    crate::panel::menu::STATUS,
    crate::panel::menu::EDIT_FIELDS,
    crate::panel::menu::ASSIGN,
    crate::panel::menu::TO_ME,
    crate::panel::menu::LINK,
    crate::panel::menu::CREATE_CHILD,
    crate::panel::menu::TO_TOP,
    crate::panel::menu::TO_BOTTOM,
    crate::panel::menu::PARENT,
];

/// The entries that only a plan has.
fn own_entries() -> Vec<Entry> {
    vec![
        Entry {
            name: MOVE_TO,
            group: Group::Change,
            icon: IconName::Calendar,
            key: None,
            shown: |_, may| may.edit,
            run: Shell::move_to_column,
            several: None,
        },
        Entry {
            name: "Change estimate",
            group: Group::Change,
            icon: IconName::Hash,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.open_estimate(item, window, cx),
            several: None,
        },
        Entry {
            name: "Set dates",
            group: Group::Change,
            icon: IconName::CalendarRange,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.set_dates_in_plan(vec![item], window, cx),
            several: Some(Shell::set_dates_in_plan),
        },
        Entry {
            name: CHANGE_SPRINT,
            group: Group::Change,
            icon: IconName::Repeat,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.choose_sprint_in_plan(vec![item], window, cx),
            several: Some(Shell::choose_sprint_in_plan),
        },
        Entry {
            name: "Change team",
            group: Group::Change,
            icon: IconName::Users,
            key: None,
            shown: |_, may| may.edit,
            run: |shell, item, window, cx| shell.choose_team(vec![item], window, cx),
            several: Some(Shell::choose_team),
        },
        Entry {
            name: SHOW,
            group: Group::Whole,
            icon: IconName::ChartGantt,
            key: None,
            shown: |_, _| true,
            run: |shell, item, window, cx| shell.show_on_timeline(vec![item], window, cx),
            several: Some(Shell::show_on_timeline),
        },
        Entry {
            name: REMOVE,
            group: Group::Whole,
            icon: IconName::CircleMinus,
            key: None,
            shown: |_, _| true,
            run: |shell, item, _, cx| shell.leave_out(vec![item], cx),
            several: Some(|shell, items, _, cx| shell.leave_out(items, cx)),
        },
        Entry {
            name: OPEN_OUTSIDE,
            group: Group::Whole,
            icon: IconName::PanelRight,
            key: None,
            shown: |_, _| true,
            run: Shell::open_outside,
            several: None,
        },
    ]
}

impl Shell {
    /// Whether what someone changes now goes into a plan.
    pub(crate) fn in_plan(&self) -> bool {
        self.copy.over.borrow().is_some()
    }

    /// The id of that plan.
    pub(crate) fn plan_now(&self) -> Option<String> {
        Some(self.copy.over.borrow().as_ref()?.plan.clone())
    }

    /// Lays the open plan over the work items, or takes away what lay there.
    pub(crate) fn follow_plan(&mut self, cx: &mut Context<Self>) {
        let has_panel = self.panel.read(cx).item().is_some();
        let top = self.screens.plan().filter(|_| !has_panel);
        if top.is_none() {
            *self.copy.over.borrow_mut() = None;
            self.board_area.update(cx, |area, _| area.lay_over(None));
        }
        for plan in self.screens.plans() {
            let is_top = top.as_ref() == Some(&plan);
            plan.update(cx, |plan, cx| plan.is_on_top(is_top, cx));
        }
    }

    /// Does something that is meant for Jira, also when a plan is on the screen by now.
    pub(crate) fn outside_plan<R>(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> R {
        if !self.in_plan() {
            return act(self, cx);
        }
        *self.copy.over.borrow_mut() = None;
        self.board_area.update(cx, |area, _| area.lay_over(None));
        let done = act(self, cx);
        self.follow_plan(cx);
        done
    }

    /// Saves a change where someone made it: in this plan, or in Jira. By now another screen can
    /// be open.
    pub(crate) fn edit_in(
        &mut self,
        plan: Option<&str>,
        item: u64,
        change: Change,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = plan else {
            self.outside_plan(cx, |shell, cx| shell.edit(item, change, cx));
            return;
        };
        let (item, after) = (self.id_now(item), Vec::new());
        let step = PlanStep {
            item,
            change,
            after,
        };
        if let Err(why) = self.steps_to(plan, vec![step], cx) {
            self.say_not_saved(why, cx);
        }
    }

    /// Puts changes in the open plan instead of saving them as edits.
    pub(crate) fn put_in_plan(
        &mut self,
        steps: Vec<PlanStep>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let plan = self.plan_now().ok_or(CLOSING)?;
        self.steps_to(&plan, steps, cx)
    }

    /// The same for a plan that doesn't have to be open.
    pub(crate) fn change_plan(
        &mut self,
        id: &str,
        change: PlanChange,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut views = self.screens.plans().into_iter();
        if let Some(plan) = views.find(|it| it.read(cx).id() == id) {
            let done = plan.update(cx, |plan, cx| plan.try_change(change, cx));
            cx.notify();
            return done;
        }
        let mut store = self.copy.store.borrow_mut();
        let store = store.as_mut().ok_or(CLOSING)?;
        change_stored(store, id, |plan| put(plan, change)).map(|_| ())
    }

    /// The same for steps only.
    pub(crate) fn steps_to(
        &mut self,
        plan: &str,
        steps: Vec<PlanStep>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let teams = Vec::new();
        self.change_plan(plan, PlanChange { steps, teams }, cx)
    }

    /// Opens the card of a work item, when a plan is open that has it.
    pub(crate) fn open_card(
        &mut self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.in_plan() {
            return false;
        }
        let Some(plan) = self.screens.plan() else {
            return false;
        };
        let has_it = |it: &Arc<Opened>| it.items.contains(&item);
        if !plan.read(cx).opened().is_some_and(has_it) {
            return false;
        }
        plan.update(cx, |plan, cx| plan.open_card(item, false, window, cx));
        true
    }

    fn show_on_timeline(&mut self, items: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(plan) = self.screens.plan() {
            plan.update(cx, |plan, cx| plan.show_on_timeline(&items, window, cx));
        }
    }

    fn open_estimate(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(plan) = self.screens.plan() {
            plan.update(cx, |plan, cx| plan.open_card(item, true, window, cx));
        }
    }

    /// Shows a work item as everywhere else. From there, changes go to Jira.
    pub(crate) fn open_outside(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_in_panel(item, window, cx);
    }

    /// The entries of a menu that a plan can keep, with its own.
    pub(crate) fn entries_in_plan(&self, mut all: Vec<Entry>, cx: &App) -> Vec<Entry> {
        all.retain(|entry| IN_A_PLAN.contains(&entry.name));
        for entry in &mut all {
            // `A` adds a column in a plan.
            if entry.name == crate::panel::menu::ASSIGN {
                entry.key = None;
            }
            // A board does these for one at a time.
            entry.several = match entry.name {
                crate::panel::menu::PARENT => Some(Shell::choose_parent_of),
                crate::panel::menu::TO_TOP => {
                    Some(|shell, items, _, cx| shell.rank_in_plan(&items, End::Top, cx))
                }
                crate::panel::menu::TO_BOTTOM => {
                    Some(|shell, items, _, cx| shell.rank_in_plan(&items, End::Bottom, cx))
                }
                _ => entry.several,
            };
        }
        let mut own = own_entries();
        let on_board = self.on_program_board(cx);
        own.retain(|it| match it.name {
            "Change team" => on_board || !self.teams_to_choose(cx).is_empty(),
            MOVE_TO => on_board,
            _ => true,
        });
        let at = all.iter().position(|it| it.group != Group::Change);
        let of_change = own.extract_if(.., |it| it.group == Group::Change);
        let of_change: Vec<Entry> = of_change.collect();
        let at = at.unwrap_or(all.len());
        all.splice(at..at, of_change);
        all.extend(own);
        all
    }

    /// The teams of the plan.
    fn teams_to_choose(&self, cx: &App) -> Vec<(String, String)> {
        let plan = self.screens.plan();
        plan.map_or(Vec::new(), |it| it.read(cx).teams_here(cx))
    }

    pub(crate) fn choose_team_of_one(
        &mut self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_team(vec![item], window, cx);
    }

    /// Does something with the plan that is open, once the main window isn't busy.
    pub(crate) fn on_plan(
        &mut self,
        act: impl FnOnce(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(plan) = self.screens.plan() {
            plan.update(cx, |_, cx| cx.defer_in(window, act));
        }
    }

    pub(crate) fn choose_team(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (teams, plan) = (self.teams_to_choose(cx), self.screens.plan());
        let Some(plan) = plan else { return };
        // On a program board, work goes to the lane of that team.
        if let [item] = items[..]
            && plan.read(cx).is_on_board(item)
        {
            return plan.update(cx, |plan, cx| plan.choose_team_on_board(item, cx));
        }
        let plan = plan.downgrade();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label("Change team");
            let teams = teams.into_iter().map(|(id, name)| (Some(id), name));
            let all = teams.chain([(None, "No team".into())]);
            all.fold(menu, |menu, (id, name)| {
                let (plan, items) = (plan.clone(), items.clone());
                let line = PopupMenuItem::new(name);
                menu.item(line.on_click(move |_, _, cx| {
                    let _ = plan.update(cx, |plan, cx| {
                        let change = plan.give_team(&items, id.as_deref(), cx);
                        plan.change(change, cx);
                    });
                }))
            })
        });
        self.float_menu(menu, window, cx);
    }

    /// Takes work out of the plan. It stays in Jira. New work of the scenario goes for good.
    fn leave_out(&mut self, items: Vec<u64>, cx: &mut Context<Self>) {
        let Some(plan) = self.screens.plan() else {
            return;
        };
        let act = move |plan: &mut Plan| {
            let at = plan.open.min(plan.scenarios.len().saturating_sub(1));
            if let Some(scenario) = plan.scenarios.get_mut(at) {
                let steps = scenario.steps.iter().enumerate();
                let made = steps.filter(|(_, step)| {
                    matches!(step.change, Change::Create(_)) && items.contains(&step.item)
                });
                let made: Vec<usize> = made.map(|it| it.0).collect();
                let gone: Vec<u64> = made.iter().map(|at| scenario.steps[*at].item).collect();
                scenario.remove(&made);
                let left = items.iter().filter(|it| !gone.contains(it));
                plan.leave_out.items.extend(left);
            }
            Ok(())
        };
        let done = plan.update(cx, |plan, cx| {
            let done = plan.write(act, cx);
            plan.close_card(cx);
            done
        });
        if let Err(why) = done {
            self.say(why, cx);
        }
    }

    pub(crate) fn undo_in_plan(&mut self, cx: &mut Context<Self>) {
        if self.in_plan()
            && let Some(plan) = self.screens.plan()
        {
            plan.update(cx, |plan, cx| plan.undo(cx));
        }
    }

    /// Says that a plan can't hold something. `true` when a plan is open.
    pub(crate) fn refuses_in_plan(&self, cx: &mut Context<Self>) -> bool {
        let is_in = self.in_plan();
        if is_in {
            self.say(NOT_IN_A_PLAN.into(), cx);
        }
        is_in
    }

    pub(crate) fn plan_title(&self, cx: &App) -> Option<SharedString> {
        self.screens.plan()?.read(cx).name()
    }

    /// Whether there is a plan with this id that can be opened.
    pub(crate) fn has_plan(&self, id: &str) -> bool {
        let is_open = |plan: &Plan| plan.state == PlanState::Active;
        let mut all = stored(&self.copy).into_iter();
        all.any(|(it, plan)| it == id && plan.is_ok_and(|it| is_open(&it)))
    }

    pub(crate) fn name_of_plan(&self, id: &str) -> Option<SharedString> {
        let mut all = stored(&self.copy).into_iter();
        let (_, plan) = all.find(|(it, _)| it == id)?;
        Some(plan.ok()?.name.into())
    }

    /// The plans to go to, for the palette. Not the open one, and not those that are put away.
    pub(crate) fn other_plans(&self) -> Vec<(SharedString, Screen)> {
        let on = self.screens.here.as_ref().and_then(|it| match &it.screen {
            Screen::Plan { id } => Some(id),
            _ => None,
        });
        let all = stored(&self.copy).into_iter();
        let all = all.filter_map(|(id, plan)| Some((id, plan.ok()?)));
        let all = all.filter(|(id, plan)| plan.state == PlanState::Active && on != Some(id));
        all.map(|(id, plan)| (format!("Go to {}", plan.name).into(), Screen::Plan { id }))
            .collect()
    }

    pub(crate) fn open_plan(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Screen::Plan { id: id.into() }, window, cx);
    }

    /// Closes what is open above the screen.
    pub(crate) fn close_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_floating(window, cx);
        // The form of a move is always for Jira, and can come when the plan is open already.
        if self.editing.has_form {
            return;
        }
        // One of those can be what brought someone here, and it is busy.
        window.defer(cx, |window, cx| window.close_all_dialogs(cx));
    }
}
