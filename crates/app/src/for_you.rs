//! "For you": what needs this person today, their work, their stars, and where they were.

#[cfg(test)]
mod tests;

use std::{
    cell::Cell,
    collections::HashSet,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, Render, Role, ScrollHandle,
    SharedString, Stateful, Subscription, WeakEntity, Window,
    assets::IconName,
    base::{ElementExt, ObservedElement, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        list::List,
        popover::Popover,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::{
    agents::Session,
    avatars::address_of,
    facts::{Fact, Facts},
    for_you::{LATELY, Talk, assigned, changed_by, due_soon, my_agents, unanswered, worked_on},
    jql::parse,
    model::Reference,
    query::{AnsweredBy, Results, ask_jira},
    store::Viewed,
};

use crate::{
    agents::agents,
    all_work::Asking,
    board::{
        BoardArea,
        card::{summary, work_type_of},
        face::{agent_sign, agent_words},
    },
    fields::choice::{Look, Pick},
    filters,
    jql_editor::Knows,
    panel::{day_text, time_text},
    reports::source::Choosing,
    screens::counted_tabs,
    shell::{LocalCopy, Shell, ago, thousands},
    shortcuts::LIST,
    theme::{ActiveRoles, ring},
    ui::{
        self, Lozenge, Note, SpaceIcon, StatusCategory, clamped, name, notes_below, person, section,
    },
    window_tabs::opens::*,
};

/// The setting with the name of the tab that was open last.
const TAB: &str = "app.for_you";
/// How many rows a part of "Recommended" has before "Show all".
const FIRST: usize = 5;
/// How many spaces are at the top.
const SPACES: usize = 4;
/// How long Jira's answer about what someone worked on is good enough.
const ASK_EVERY: TimeDelta = TimeDelta::minutes(15);
/// More than this in 30 days nobody looks through.
const MOST_WORKED_ON: usize = 1_000;
/// Wider than this, the end of a row is too far from its start.
pub(crate) const WIDEST: Pixels = px(920.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Recommended,
    Assigned,
    Agents,
    Starred,
    WorkedOn,
    Viewed,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::Recommended,
        Tab::Assigned,
        Tab::Agents,
        Tab::Starred,
        Tab::WorkedOn,
        Tab::Viewed,
    ];

    /// The ones for this site. Many have no agents.
    fn here(cx: &App) -> Vec<Tab> {
        let mut all = Tab::ALL.to_vec();
        all.retain(|it| *it != Tab::Agents || !agents(cx).is_empty());
        all
    }

    fn name(self) -> &'static str {
        match self {
            Tab::Recommended => "Recommended",
            Tab::Assigned => "Assigned to me",
            Tab::Agents => "Agents",
            Tab::Starred => "Starred",
            Tab::WorkedOn => "Worked on",
            Tab::Viewed => "Viewed",
        }
    }

    /// What it says without any rows.
    fn nothing(self) -> (&'static str, &'static str) {
        match self {
            Tab::Recommended => (
                "Nothing needs you right now",
                "Work that is due soon, mentions of you and comments on your work show up here.",
            ),
            Tab::Assigned => (
                "No open work is assigned to you",
                "Work shows up here once someone assigns it to you.",
            ),
            Tab::Agents => (
                "No agent worked for you yet",
                "Assign a work item to an agent, or mention one in a comment.",
            ),
            Tab::Starred => (
                "Nothing has a star yet",
                "Star a board, space, filter or dashboard to find it here.",
            ),
            Tab::WorkedOn => (
                "You didn't work on anything in the last 30 days",
                "What you create, change, comment on or log time on shows up here.",
            ),
            Tab::Viewed => (
                "You haven't opened anything yet",
                "Work items, boards and filters that you open in Jirst show up here.",
            ),
        }
    }
}

/// What is at the end of the row of a work item.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    Status,
    Due,
    /// Its status, and when this person had something to do with it.
    At(DateTime<Utc>),
}

/// A place that someone can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Board,
    Space,
    Filter,
    Dashboard,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Board => "Board",
            Kind::Space => "Space",
            Kind::Filter => "Filter",
            Kind::Dashboard => "Dashboard",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Kind::Board => IconName::Columns2,
            Kind::Space => IconName::Folder,
            Kind::Filter => IconName::Funnel,
            Kind::Dashboard => IconName::LayoutDashboard,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Place {
    kind: Kind,
    id: String,
    name: SharedString,
    at: Option<DateTime<Utc>>,
}

#[derive(Clone, PartialEq)]
enum Row {
    /// With how many are below it, when that isn't clear from the rows.
    Heading(&'static str, Option<usize>),
    Item(u64, Beside),
    /// What an agent does on this work item.
    Agent(u64, Rc<Session>),
    Talk(Rc<Talk>),
    Place(Place),
    /// "Show all" of the part with this name.
    All(&'static str, usize),
}

impl Row {
    /// The same for the same thing, so a row can be found back after news.
    fn id(&self) -> SharedString {
        match self {
            Row::Heading(name, _) => format!("part-{name}"),
            Row::Item(id, _) => format!("for-you-{id}"),
            Row::Agent(_, session) => format!("agent-{}", session.id),
            Row::Talk(talk) => format!("talk-{}-{}", talk.item, talk.comment),
            Row::Place(it) => format!("for-you-{}-{}", it.kind.name(), it.id),
            Row::All(name, _) => format!("all-{name}"),
        }
        .into()
    }

    fn can_open(&self) -> bool {
        !matches!(self, Row::Heading(..))
    }

    fn is_new_to(&self, old: &HashSet<SharedString>) -> bool {
        !matches!(self, Row::Heading(..) | Row::All(..)) && !old.contains(&self.id())
    }
}

/// What the rows were made of: another one means that they are old.
type Version = (u64, NaiveDate);

pub struct ForYou {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    /// The account.
    me: String,
    tab: Tab,
    rows: Vec<Row>,
    /// Rows that came while the pointer was on the ones on screen. They would move those.
    held: Option<Vec<Row>>,
    version: Option<Version>,
    /// The parts that show all of their rows.
    unfolded: Vec<&'static str>,
    /// How much open work this person has.
    assigned: usize,
    spaces: Vec<Reference>,
    /// The row that the keyboard is on.
    cursor: Option<SharedString>,
    /// Of the whole list, because the row itself isn't drawn when it is out of view.
    focus: FocusHandle,
    has_ring: bool,
    /// `cursor`, or the first row. For drawing.
    here: Option<SharedString>,
    /// The row that was opened last.
    opened: Option<SharedString>,
    width: Rc<Cell<Pixels>>,
    list: ListState,
    /// Where the rows are.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    tabs_scroll: ScrollHandle,
    /// The list of all spaces, while it is open, and its button.
    choosing: Option<Choosing>,
    every_space: FocusHandle,
    asking: Option<Asking>,
    /// When Jira was asked last, also without an answer.
    asked: Option<DateTime<Utc>>,
    /// When Jira last gave everything that it found, as of the last rows of "Worked on".
    answered: Option<DateTime<Utc>>,
    was_offline: bool,
    /// Work items of "Worked on" whose history isn't here, and those that sync was asked for.
    unknown: Vec<u64>,
    wanted: Vec<u64>,
    _following: Subscription,
}

impl ForYou {
    pub fn new(shell: &Shell, cx: &mut Context<Shell>) -> Entity<ForYou> {
        let (this, area, copy) = (
            cx.weak_entity(),
            shell.board_area.clone(),
            shell.copy.clone(),
        );
        let me = shell.session().account.account_id.clone();
        let last = {
            let store = copy.store.borrow();
            store.as_ref().and_then(|it| it.setting(TAB).ok().flatten())
        };
        let mut all = Tab::ALL.into_iter();
        let tab = all.find(|it| Some(it.name()) == last.as_deref());
        cx.new(|cx| ForYou {
            shell: this,
            _following: cx.observe(&area, |_, _, cx| cx.notify()),
            area,
            copy,
            me,
            tab: tab.unwrap_or(Tab::Recommended),
            rows: Vec::new(),
            held: None,
            version: None,
            unfolded: Vec::new(),
            assigned: 0,
            spaces: Vec::new(),
            cursor: None,
            focus: cx.focus_handle().tab_stop(true),
            has_ring: false,
            here: None,
            opened: None,
            width: Rc::default(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            bounds: Rc::default(),
            tabs_scroll: ScrollHandle::new(),
            choosing: None,
            every_space: cx.focus_handle(),
            asking: None,
            asked: None,
            answered: None,
            was_offline: false,
            unknown: Vec::new(),
            wanted: Vec::new(),
        })
    }

    /// Something changed that isn't in the index: a star, a place someone opened, or a comment.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.version = None;
        cx.notify();
    }

    /// The work item that the keyboard is on.
    pub fn current(&self, window: &Window) -> Option<u64> {
        let row = self.focus.is_focused(window).then(|| self.at_cursor())?;
        match &self.rows[row?] {
            Row::Item(id, _) | Row::Agent(id, _) => Some(*id),
            Row::Talk(talk) => Some(talk.item),
            _ => None,
        }
    }

    // The rows.

    fn at_cursor(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref();
        let at = cursor.and_then(|id| self.rows.iter().position(|row| row.id() == *id));
        at.or_else(|| self.rows.iter().position(Row::can_open))
    }

    /// In the time zone of the account.
    fn today(&self) -> NaiveDate {
        let store = self.copy.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok().flatten());
        let now = Utc::now().with_timezone(&zone.unwrap_or(Tz::UTC));
        now.date_naive()
    }

    /// Brings the rows up to date. Those on screen stay where they are.
    fn follow(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_under_pointer =
            window.is_window_active() && self.bounds.get().contains(&window.mouse_position());
        let today = self.today();
        let version = (self.area.read(cx).version(), today);
        if self.version != Some(version)
            && let Some(rows) = self.make_rows(today, cx)
        {
            self.version = Some(version);
            let ids = |rows: &[Row]| rows.iter().map(Row::id).collect::<Vec<_>>();
            if rows == self.rows {
                self.held = None;
            } else if self.rows.is_empty() || ids(&rows) == ids(&self.rows) {
                self.put(rows);
            } else {
                self.held = Some(rows);
            }
        }
        if !is_under_pointer {
            self.show_held();
        }
    }

    fn show_held(&mut self) {
        if let Some(rows) = self.held.take() {
            self.put(rows);
        }
    }

    /// Shows these rows, with the one at the top in its place.
    fn put(&mut self, rows: Vec<Row>) {
        let top = self.list.logical_scroll_top();
        // Where the keyboard was, when its row goes.
        let was = self.at_cursor();
        let kept = self.rows.get(top.item_ix..).unwrap_or_default().iter();
        let kept = kept.enumerate().find_map(|(after, row)| {
            let at = rows.iter().position(|it| it.id() == row.id())?;
            // Of another row than the one at the top, only the start is known.
            let offset = if after == 0 {
                top.offset_in_item
            } else {
                px(0.)
            };
            Some((at, offset))
        });
        self.rows = rows;
        self.held = None;
        self.list.reset(self.rows.len());
        let is_at_start = top.item_ix == 0 && top.offset_in_item == px(0.);
        if let Some((item_ix, offset_in_item)) = kept.filter(|_| !is_at_start) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item,
            });
        }
        let is_there = |id: &SharedString| self.rows.iter().any(|row| row.id() == *id);
        if self.cursor.as_ref().is_some_and(|id| !is_there(id)) {
            let next = self.rows.iter().skip(was.unwrap_or_default());
            let mut next = next.chain(self.rows.iter().rev());
            self.cursor = next.find(|row| row.can_open()).map(Row::id);
        }
    }

    /// `None` until the work items are here.
    fn make_rows(&mut self, today: NaiveDate, cx: &App) -> Option<Vec<Row>> {
        let shell = self.shell.upgrade()?;
        let area = self.area.read(cx);
        let (index, names) = (area.index()?, area.names()?);
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let shell = shell.read(cx);
        let now = Utc::now();
        // What can't be read is only missing. The board says when the copy is broken.
        let viewed = store.viewed().unwrap_or_default();
        self.spaces = last_spaces(&viewed, shell, SPACES);
        let mine = assigned(index, names, &self.me);
        self.assigned = mine.iter().map(Vec::len).sum();

        let mut rows = Vec::new();
        match self.tab {
            Tab::Recommended => {
                let mut part = |name: &'static str, all: Vec<Row>| {
                    let (count, is_open) = (all.len(), self.unfolded.contains(&name));
                    if count == 0 {
                        return;
                    }
                    rows.push(Row::Heading(name, Some(count)));
                    let most = if is_open { count } else { FIRST };
                    rows.extend(all.into_iter().take(most));
                    if count > FIRST {
                        rows.push(Row::All(name, count));
                    }
                };
                let is_late = |id: &u64| {
                    let due = index.item(*id).and_then(|it| it.get("duedate"));
                    matches!(due, Some(Fact::Date(due)) if *due < today)
                };
                let due = due_soon(index, names, &self.me, today).into_iter();
                let (late, soon): (Vec<_>, Vec<_>) = due.partition(is_late);
                let rows = |all: Vec<u64>| all.into_iter().map(|id| Row::Item(id, Beside::Due));
                part("Overdue", rows(late).collect());
                part("Due soon", rows(soon).collect());
                let talk = unanswered(store, now - LATELY).unwrap_or_default();
                let talk = talk.into_iter().filter(|it| index.item(it.item).is_some());
                let (mentions, comments): (Vec<_>, Vec<_>) = talk.partition(|it| it.mentions_me);
                let rows = |all: Vec<Talk>| all.into_iter().map(|it| Row::Talk(Rc::new(it)));
                part("Mentions", rows(mentions).collect());
                part("Comments on your work", rows(comments).collect());
            }
            Tab::Assigned => {
                for (name, ids) in ["In progress", "To do"].into_iter().zip(mine) {
                    if !ids.is_empty() {
                        rows.push(Row::Heading(name, Some(ids.len())));
                        rows.extend(ids.into_iter().map(|id| Row::Item(id, Beside::Status)));
                    }
                }
            }
            Tab::Agents => {
                let all = my_agents(index, names, &self.me, now).into_iter();
                rows.extend(all.map(|(id, it)| Row::Agent(id, Rc::new(it))));
            }
            Tab::Starred => {
                let place = |kind, id: &str, name: &str| {
                    Row::Place(Place {
                        kind,
                        id: id.into(),
                        name: name.to_string().into(),
                        at: None,
                    })
                };
                let boards = shell.starred_boards();
                let boards = boards.map(|it| place(Kind::Board, &it.id, &it.name));
                let has_star = |it: &&Reference| it.json["favourite"] == true;
                let of = |kind| move |it: &Reference| place(kind, &it.id, &it.name);
                let is_starred = |it: &&Reference| shell.starred_spaces.contains(&it.id);
                let spaces = shell.copied_spaces().filter(is_starred);
                let filters = shell.filters.iter().filter(has_star);
                let dashboards = shell.starred_dashboards.iter();
                let dashboards = dashboards.map(|(id, name)| place(Kind::Dashboard, id, name));
                for (name, all) in [
                    ("Boards", boards.collect::<Vec<_>>()),
                    ("Spaces", spaces.map(of(Kind::Space)).collect()),
                    ("Filters", filters.map(of(Kind::Filter)).collect()),
                    ("Dashboards", dashboards.collect()),
                ] {
                    if !all.is_empty() {
                        rows.push(Row::Heading(name, None));
                        rows.extend(all);
                    }
                }
            }
            Tab::WorkedOn => {
                let answer = store.answer(&changed_by(&self.me)).ok().flatten();
                self.answered = answer.as_ref().and_then(|it| match it.by {
                    AnsweredBy::Jira { at, .. } => Some(at),
                    AnsweredBy::Jirst => None,
                });
                let ids = answer.map(|it| it.ids).unwrap_or_default();
                // Without it nobody knows when someone changed one of them.
                self.unknown = store.without_history(&ids).unwrap_or_default();
                let days = (self.answered.unwrap_or(now) - LATELY, now - LATELY);
                let all = worked_on(store, index, &self.me, &ids, days);
                let all = all.unwrap_or_default().into_iter();
                by_day(
                    all.map(|(id, at)| (at, Row::Item(id, Beside::At(at)))),
                    now,
                    &mut rows,
                );
            }
            Tab::Viewed => {
                let filter = |id: &str| shell.filters.iter().find(|it| it.id == id);
                let all = viewed.into_iter().filter_map(|(what, at)| {
                    let (kind, id, name) = match what {
                        Viewed::Item(id) => {
                            return Some((at, Row::Item(id, Beside::At(at))));
                        }
                        Viewed::Board(id) => {
                            let name = shell.board(&id)?.name.clone();
                            (Kind::Board, id, name)
                        }
                        Viewed::Space(id) => {
                            let name = shell.space(&id)?.name.clone().into();
                            (Kind::Space, id, name)
                        }
                        Viewed::Filter(id) => {
                            let name = filter(&id)?.name.clone().into();
                            (Kind::Filter, id, name)
                        }
                    };
                    let at = Some(at);
                    let place = Place { kind, id, name, at };
                    Some((at?, Row::Place(place)))
                });
                by_day(all, now, &mut rows);
            }
        }
        Some(rows)
    }

    /// Has sync fetch the histories that say when this person changed something.
    fn want_histories(&mut self, cx: &App) {
        if self.tab != Tab::WorkedOn || self.wanted == self.unknown {
            return;
        }
        if let Some(shell) = self.shell.upgrade()
            && let Some(sync) = &shell.read(cx).sync
        {
            self.wanted = self.unknown.clone();
            if !self.wanted.is_empty() {
                sync.want_history(self.wanted.clone());
            }
        }
    }

    /// Asks Jira what this person changed outside Jirst.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let is_offline = self.area.read(cx).is_offline();
        if std::mem::replace(&mut self.was_offline, is_offline) && !is_offline {
            self.asked = None;
        }
        if self.tab != Tab::WorkedOn
            || is_offline
            || self.asking.is_some()
            // The rows say when Jira answered last.
            || self.version.is_none()
        {
            return;
        }
        let now = Utc::now();
        let jql = changed_by(&self.me);
        if self.asked.is_some_and(is_recent) || self.answered.is_some_and(is_recent) {
            return;
        }
        let questions = self.area.downgrade().questions(cx);
        let (Some(questions), Ok(query)) = (questions, parse(&jql)) else {
            return;
        };
        self.asked = Some(now);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let answering = cx.background_spawn(async move {
            let more = |it: &Results| it.ids.len() < MOST_WORKED_ON && !stopped.load(Relaxed);
            // Which ones aren't here shows when the rows are made.
            ask_jira(&*questions, &query, "", |_| true, now, more)
        });
        let task = cx.spawn(async move |this, cx| {
            let answer = answering.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                // Without the last pages nobody would know that something is missing.
                let answer = answer.ok().filter(|it| !it.failed);
                if let (Some(results), Some(store)) =
                    (answer, this.copy.store.borrow_mut().as_mut())
                {
                    // Then it is asked again next time.
                    let _ = store.save_answer(&jql, &results);
                }
                this.read_again(cx);
            });
        });
        self.asking = Some(Asking::new(stop, task));
    }

    /// Whether "Worked on" can miss what this person did outside Jirst.
    fn is_partial(&self) -> bool {
        self.tab == Tab::WorkedOn && self.version.is_some() && !self.answered.is_some_and(is_recent)
    }

    // What someone does.

    fn open_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // Without it, only the next start is different.
            let _ = store.set_setting(TAB, tab.name());
        }
        (self.rows, self.held, self.cursor) = (Vec::new(), None, None);
        self.list.reset(0);
        self.read_again(cx);
    }

    fn unfold(&mut self, part: &'static str, cx: &mut Context<Self>) {
        let is_button = |row: &Row| matches!(row, Row::All(it, _) if *it == part);
        let opens = !self.unfolded.contains(&part);
        match opens {
            true => self.unfolded.push(part),
            false => self.unfolded.retain(|it| *it != part),
        }
        // Someone asked for these, so they don't wait for the pointer.
        let today = self.today();
        let Some(rows) = self.make_rows(today, cx) else {
            return;
        };
        self.version = Some((self.area.read(cx).version(), today));
        self.put(rows);
        // The first new row takes the place of the button.
        let is_part = |row: &Row| matches!(row, Row::Heading(it, _) if *it == part);
        let to = match opens {
            true => self.rows.iter().position(is_part).map(|at| at + 1 + FIRST),
            false => self.rows.iter().position(is_button),
        };
        if let Some(to) = to.filter(|at| *at < self.rows.len()) {
            self.cursor = Some(self.rows[to].id());
            self.list.scroll_to_reveal_item(to);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let Some(here) = self.at_cursor().filter(|_| !key.modifiers.modified()) else {
            return;
        };
        let can_open = |at: &usize| self.rows[*at].can_open();
        let mut places = (0..self.rows.len()).filter(can_open);
        let to = match &*key.key {
            "up" => places.rfind(|at| *at < here),
            "down" => places.find(|at| *at > here),
            "home" => places.next(),
            "end" => places.next_back(),
            // On "Reply" these press that button.
            "enter" | "space" if self.focus.is_focused(window) => {
                cx.stop_propagation();
                let row = self.rows[here].clone();
                self.open(&row, window, cx);
                return;
            }
            _ => return,
        };
        let to = to.unwrap_or(here);
        cx.stop_propagation();
        self.cursor = Some(self.rows[to].id());
        // With the first row its heading comes into view too.
        let is_first = !self.rows[..to].iter().any(Row::can_open);
        self.list
            .scroll_to_reveal_item(if is_first { 0 } else { to });
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn with_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shell = self.shell.clone();
        // It draws this page, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    fn open(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(row.id());
        if !matches!(row, Row::All(..)) {
            self.opened = Some(row.id());
        }
        match row.clone() {
            Row::Heading(..) => {}
            Row::All(part, _) => self.unfold(part, cx),
            Row::Item(id, _) | Row::Agent(id, _) => self.with_shell(
                move |shell, window, cx| shell.open_item(id, window, cx),
                window,
                cx,
            ),
            Row::Talk(talk) => self.with_shell(
                move |shell, window, cx| {
                    shell.open_comment(talk.item, &talk.comment, false, window, cx);
                },
                window,
                cx,
            ),
            Row::Place(Place { kind, id, .. }) => self.with_shell(
                move |shell, window, cx| match kind {
                    Kind::Board => shell.open_board(&id, window, cx),
                    Kind::Space => shell.open_any_space(&id, window, cx),
                    Kind::Filter => shell.open_filter(&id, window, cx),
                    Kind::Dashboard => {
                        shell.go(crate::screens::Screen::Dashboard(id), window, cx);
                    }
                },
                window,
                cx,
            ),
        }
        cx.notify();
    }

    // How it looks.

    /// Whether the panel beside this page shows it.
    fn is_open(&self, row: &Row, cx: &App) -> bool {
        let shell = self.shell.upgrade();
        let open = shell.and_then(|it| it.read(cx).panel.read(cx).item());
        match row {
            Row::Item(id, _) => open == Some(*id),
            // A work item can have several of these.
            Row::Agent(id, _) => open == Some(*id) && self.opened == Some(row.id()),
            Row::Talk(talk) => open == Some(talk.item) && self.opened == Some(row.id()),
            _ => false,
        }
    }

    /// The part of a row that opens it.
    fn pressed(
        &self,
        row: &Row,
        label: String,
        cx: &mut Context<Self>,
    ) -> ObservedElement<Stateful<Div>> {
        let has_cursor = self.has_ring && self.here == Some(row.id());
        let is_open = self.is_open(row, cx);
        let roles = cx.roles();
        let (hover, down, selected) = (roles.hover, roles.pressed, roles.selected);
        let (page, line) = (roles.page, roles.accent_text);
        let opened = row.clone();
        h_flex()
            .id(row.id())
            .role(Role::Button)
            .aria_label(label)
            .flex_1()
            .min_w_0()
            .min_h_10()
            .px_2()
            .gap_3()
            .rounded(cx.theme().radius)
            .text_sm()
            .cursor_pointer()
            .aria_selected(is_open)
            .when(!is_open, |it| {
                it.hover(move |it| it.bg(hover))
                    .active(move |it| it.bg(down))
            })
            .when(has_cursor, |it| {
                // The shadow fills what is see-through, so it needs a background.
                it.aria_active_descendant()
                    .bg(page)
                    .shadow(vec![ring(line, 2.)])
            })
            .when(is_open, |it| it.bg(selected))
            .on_open(cx.listener(move |this, _, window, cx| this.open(&opened, window, cx)))
            .test_support()
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(at).cloned() else {
            return div().into_any_element();
        };
        // Room for the ring around a row.
        let line = h_flex().w_full().max_w(WIDEST).px_2().py_px().gap_1();
        let line = match &row {
            Row::Heading(name, count) => {
                let count = count.map(|it| thousands(it as u64));
                let label = match &count {
                    Some(count) => format!("{name}, {count}"),
                    None => name.to_string(),
                };
                let heading = section(*name, cx).id(row.id()).role(Role::Heading);
                let count = count.map(|it| {
                    let count = div().text_xs().text_color(cx.roles().text_muted);
                    count.child(it)
                });
                line.px_4()
                    .pb_1()
                    .pt(if at == 0 { px(4.) } else { px(20.) })
                    .gap_2()
                    .child(heading.aria_label(label).test_support())
                    .children(count)
            }
            Row::All(name, count) => {
                let label = match self.unfolded.contains(name) {
                    true => "Show fewer".to_string(),
                    false => format!("Show all {}", thousands(*count as u64)),
                };
                let spoken = format!("{label}: {name}");
                let text = div().text_color(cx.roles().accent_text).child(label);
                line.child(self.pressed(&row, spoken, cx).min_h_8().child(text))
            }
            Row::Item(id, beside) => line.child(self.item(&row, *id, *beside, None, cx)),
            Row::Agent(id, it) => {
                let at = Beside::At(it.changed);
                line.child(self.item(&row, *id, at, Some(it), cx))
            }
            Row::Talk(talk) => return self.talk(line, &row, talk, cx),
            Row::Place(place) => {
                let when = place.at.map(|at| {
                    // As wide as in the row of a work item.
                    let end = h_flex().flex_shrink_0().w(px(80.)).justify_end();
                    end.child(self::when(at, cx))
                });
                let mut label = format!("{}, {}", place.name, place.kind.name());
                // Under "Starred" the heading says what they are.
                let kind = place.at.map(|at| {
                    label += &format!(", {}", ago(at, Utc::now()));
                    let kind = div().flex_shrink_0().text_xs();
                    let kind = kind.text_color(cx.roles().text_muted);
                    kind.child(place.kind.name())
                });
                let icon = match place.kind {
                    Kind::Space => self.space_icon(&place.id, cx),
                    kind => {
                        let icon = Icon::new(kind.icon()).small();
                        icon.text_color(cx.roles().text_muted).into_any_element()
                    }
                };
                // As wide as the icon of a space, so the names line up.
                let icon = h_flex().w_5().flex_shrink_0().justify_center().child(icon);
                let star = place
                    .at
                    .is_none()
                    .then(|| self.star(&row, place, cx))
                    .flatten();
                line.child(
                    self.pressed(&row, label, cx)
                        .child(icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(name("name", place.name.clone())),
                        )
                        .children(kind)
                        .children(when),
                )
                .children(star)
            }
        };
        line.into_any_element()
    }

    /// The star of something under "Starred". Its row can stay for a while without one, because rows
    /// wait for the pointer, and then a click gives the star back.
    fn star(&self, row: &Row, place: &Place, cx: &mut Context<Self>) -> Option<Button> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let (kind, id) = (place.kind, place.id.clone());
        let button = match kind {
            Kind::Filter => {
                let filter = shell.filters.iter().find(|it| it.id == id)?;
                filters::star("for-you-star-Filter", filter, shell.is_offline(), cx)
            }
            kind => {
                let is_starred = match kind {
                    Kind::Board => shell.has_star(&id),
                    Kind::Space => shell.starred_spaces.contains(&id),
                    _ => shell.starred_dashboards.iter().any(|it| it.0 == id),
                };
                let star_id = format!("for-you-star-{}-{id}", kind.name()).into();
                let what = kind.name().to_lowercase();
                ui::star(star_id, &what, &place.name, is_starred, cx)
            }
        };
        let row_id = row.id();
        let button = button
            .tab_stop(self.here == Some(row.id()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.cursor = Some(row_id.clone());
                let id = id.clone();
                let star =
                    move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| match kind {
                        Kind::Board => shell.star(&id, cx),
                        Kind::Space => shell.star_space(&id, cx),
                        Kind::Filter => shell.star_filter(&id, cx),
                        Kind::Dashboard => {
                            let mut all = shell.starred_dashboards.iter();
                            let on = !all.any(|it| it.0 == id);
                            shell.star_dashboard(&id, on, cx);
                        }
                    };
                this.with_shell(star, window, cx);
            }));
        Some(button)
    }

    fn space_icon(&self, id: &str, cx: &App) -> AnyElement {
        let shell = self.shell.upgrade();
        let space = shell.and_then(|it| it.read(cx).space(id).cloned());
        space.map_or_else(
            || div().into_any_element(),
            |it| icon_of(&it).into_any_element(),
        )
    }

    fn item(
        &self,
        row: &Row,
        id: u64,
        beside: Beside,
        agent: Option<&Session>,
        cx: &mut Context<Self>,
    ) -> ObservedElement<Stateful<Div>> {
        let area = self.area.clone();
        let area = area.read(cx);
        let found = area.index().and_then(|it| it.item(id)).zip(area.names());
        let Some((facts, names)) = found else {
            // It goes with the next rows.
            let gone = div().text_color(cx.roles().text_muted);
            let text = "This work item isn't here any more";
            return self.pressed(row, text.into(), cx).child(gone.child(text));
        };
        let title = summary(facts);
        let key = SharedString::from(facts.key.to_string());
        let kind = facts
            .first("issuetype")
            .map(|it| work_type_of(&it.id, names));
        let kind = kind.unwrap_or(crate::ui::WorkType::Other);
        let status = facts.first("status").map(|it| {
            let name = names.status_name(&it.id).unwrap_or(&it.name).to_string();
            (name, StatusCategory::of(names.status_category(&it.id)))
        });
        let due = (beside == Beside::Due)
            .then(|| due_text(facts, self.version?.1))
            .flatten();
        let mut label = format!("{}, {key} {title}", kind.name());
        if let Some((text, _)) = &due {
            label += &format!(", {text}");
        }
        if let Some(agent) = agent {
            label += &format!(", {}", agent_words(agent, cx));
        }
        if let Some((status, _)) = &status {
            label += &format!(", {status}");
        }
        if let Beside::At(at) = beside {
            label += &format!(", {}", ago(at, Utc::now()));
        }
        let roles = cx.roles();
        let muted = roles.text_muted;
        // The ends have the same width in each row, so they line up.
        let end = |wide: f32| {
            div()
                .flex_shrink_0()
                .w(px(wide))
                .text_xs()
                .text_color(muted)
        };
        let due = (beside == Beside::Due).then(|| {
            let (text, is_late) = due.unwrap_or_default();
            end(100.)
                .when(is_late, |it| it.text_color(roles.danger))
                .child(text)
        });
        let at = match beside {
            Beside::At(at) => Some(end(80.).flex().justify_end().child(when(at, cx))),
            _ => None,
        };
        // In a narrow page the status leaves first, then the key. Before the first frame it is 0.
        let width = self.width.get();
        let has_room = |least: f32| width == px(0.) || width >= px(least);
        self.pressed(row, label, cx)
            .child(
                h_flex()
                    .w_5()
                    .flex_shrink_0()
                    .justify_center()
                    .child(kind.icon(cx)),
            )
            .child(div().flex_1().min_w_0().child(name("title", title)))
            .when(has_room(400.), |it| {
                let key = div().flex_shrink_0().min_w(px(72.)).child(key);
                it.child(key.text_xs().text_color(muted))
            })
            .children(due)
            .children(agent.map(|it| end(100.).child(agent_sign(it, cx))))
            .when(has_room(560.), |it| {
                it.child(
                    h_flex()
                        .w(px(140.))
                        .flex_shrink_0()
                        .children(status.map(|(name, category)| Lozenge::new(name, category))),
                )
            })
            .children(at)
    }

    fn talk(&self, line: Div, row: &Row, talk: &Rc<Talk>, cx: &mut Context<Self>) -> AnyElement {
        let area = self.area.read(cx);
        let facts = area.index().and_then(|it| it.item(talk.item));
        let (key, title) = facts.map_or_else(Default::default, |it| {
            (SharedString::from(it.key.to_string()), summary(it))
        });
        let who = talk
            .by
            .as_ref()
            .map(|it| SharedString::from(it.name.clone()));
        let who_id = talk.by.as_ref().map(|it| it.id.clone());
        let who_name = who.clone().unwrap_or("Someone".into());
        let did = match talk.mentions_me {
            true => "mentioned you",
            false => "commented",
        };
        let moment = ago(talk.at, Utc::now());
        let label = format!(
            "{who_name} {did} on {key} {title}, {moment}: {}",
            talk.words
        );
        let muted = cx.roles().text_muted;
        let head = h_flex()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("who", who_name.clone())),
            )
            .child(div().flex_shrink_0().child(did))
            .child(div().flex_shrink_0().ml_1().child(when(talk.at, cx)));
        let about = h_flex()
            .gap_1p5()
            .text_xs()
            .text_color(muted)
            .child(div().flex_shrink_0().child(key.clone()))
            .child(name("about", title));
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(head)
            .child(match talk.words.trim().is_empty() {
                true => div()
                    .text_color(muted)
                    .child("Picture or file")
                    .into_any_element(),
                false => clamped("words", talk.words.clone(), 2).into_any_element(),
            })
            .child(about);
        let has_cursor = self.here == Some(row.id());
        let to_answer = talk.clone();
        let reply = Button::new(SharedString::from(format!("reply-{}", talk.comment)))
            .ghost()
            .small()
            .label("Reply")
            .tab_stop(has_cursor)
            .accessibility_label(format!("Reply to {who_name} on {key}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let talk = to_answer.clone();
                this.cursor = Some(Row::Talk(talk.clone()).id());
                this.opened = this.cursor.clone();
                this.with_shell(
                    move |shell, window, cx| {
                        shell.open_comment(talk.item, &talk.comment, true, window, cx);
                    },
                    window,
                    cx,
                );
            }));
        let open = self
            .pressed(row, label, cx)
            .items_start()
            .py_2()
            .child(div().flex_shrink_0().child(person(who, cx).of(who_id)))
            .child(text);
        line.items_start()
            .child(open)
            .child(div().flex_shrink_0().pt_1p5().child(reply))
            .into_any_element()
    }

    fn list_spaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let spaces = shell.read(cx).copied_spaces();
        let mut all: Vec<Pick> = spaces
            .map(|it| Pick {
                look: Look::Space,
                ..Pick::new(it.id.clone(), it.name.clone(), it.json.clone())
            })
            .collect();
        all.sort_by_key(|it| it.name.to_lowercase());
        self.choosing = Some(Choosing::new(all, &[], "", Self::chose_space, window, cx));
        cx.notify();
    }

    /// Closes the list, and opens what someone chose in it.
    fn chose_space(&mut self, space: Option<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        self.every_space.focus(window, cx);
        if let Some(space) = space {
            self.with_shell(
                move |shell, window, cx| shell.open_any_space(&space.id, window, cx),
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// The spaces at the top.
    fn spaces(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        shell.read(cx).copied_spaces().next()?;
        // One line, so the work stays in its place when the panel opens.
        let width = self.width.get();
        let fit = match width == px(0.) {
            true => SPACES,
            false => ((width - px(150.)) / px(110.)).max(1.) as usize,
        };
        let spaces = self.spaces.iter().take(fit).map(|space| {
            let id = space.id.clone();
            Button::new(SharedString::from(format!("last-space-{id}")))
                .flex_shrink_1()
                // Room for the icon and a few letters.
                .min_w(px(72.))
                .max_w(px(230.))
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(icon_of(space))
                        .child(name("space", space.name.clone())),
                )
                .accessibility_label(format!("Open the space {}", space.name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let id = id.clone();
                    this.with_shell(
                        move |shell, window, cx| shell.open_any_space(&id, window, cx),
                        window,
                        cx,
                    );
                }))
        });
        let spaces: Vec<_> = spaces.collect();
        let every = Button::new("all-spaces")
            .ghost()
            .track_focus(&self.every_space)
            .label("All spaces")
            .flex_shrink_0()
            .dropdown_caret(true);
        let every = Popover::new("all-spaces-list")
            .p_0()
            .open(self.choosing.is_some())
            .on_open_change(cx.listener(|this, open: &bool, window, cx| match open {
                true => this.list_spaces(window, cx),
                false => this.chose_space(None, window, cx),
            }))
            .trigger(every);
        let list = self.choosing.as_ref().map(|it| it.list.clone());
        let every = match list {
            None => every,
            Some(list) => every
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, _| {
                    let list = List::new(&list).search_placeholder("Search spaces");
                    list.w(px(320.)).max_h(px(420.)).p_1()
                }),
        };
        let row = h_flex()
            .id("last-spaces")
            .role(Role::Group)
            .aria_label("Spaces")
            .flex_shrink_0()
            .px_4()
            .pt_1()
            .pb_3()
            .gap_2()
            .text_sm()
            .children(spaces)
            .child(every);
        Some(row.into_any_element())
    }

    fn nothing(&self, cx: &App) -> AnyElement {
        let (title, text) = match self.area.read(cx).is_copying() {
            true if self.tab != Tab::Starred => (
                "Still copying",
                "Your work shows up here while Jirst copies the site.",
            ),
            _ if self.is_partial() => match self.asking.is_some() {
                true => ("Asking Jira", "What you worked on shows up here."),
                false => (
                    "Nothing here yet",
                    "Jira didn't say what you worked on lately.",
                ),
            },
            _ => self.tab.nothing(),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(title)
            .size_full()
            .child(Empty::new().header(header))
            .test_support()
            .into_any_element()
    }

    /// How many rows wait until the pointer is gone.
    fn news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let here: HashSet<SharedString> = self.rows.iter().map(Row::id).collect();
        let held = self.held.iter().flatten();
        let count = held.filter(|row| row.is_new_to(&here)).count();
        let show = Button::new("show-new")
            .link()
            .small()
            .label(format!("Show {count} new"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_held();
                cx.notify();
            }));
        (count > 0).then(|| {
            let news = div().id("news").role(Role::Status);
            let news = news.aria_label(format!("{count} new")).child(show);
            news.test_support().into_any_element()
        })
    }
}

/// Whether Jira's answer of then is good enough.
fn is_recent(at: DateTime<Utc>) -> bool {
    Utc::now() - at < ASK_EVERY
}

/// The spaces that someone was in last, by their boards too.
pub fn last_spaces(
    viewed: &[(Viewed, DateTime<Utc>)],
    shell: &Shell,
    most: usize,
) -> Vec<Reference> {
    let mut last: Vec<Reference> = Vec::new();
    let viewed = viewed.iter().filter_map(|(what, _)| match what {
        Viewed::Board(id) => shell.board(id)?.space_id.as_deref(),
        Viewed::Space(id) => Some(&**id),
        Viewed::Item(_) | Viewed::Filter(_) => None,
    });
    for id in viewed {
        if last.len() == most {
            break;
        }
        if last.iter().any(|it| it.id == id) {
            continue;
        }
        last.extend(shell.copied_space(id).cloned());
    }
    last
}

fn icon_of(space: &Reference) -> SpaceIcon {
    SpaceIcon {
        name: space.name.clone().into(),
        address: address_of(&space.json).map(Into::into),
    }
}

/// The heading that something of then is under.
pub(crate) fn day_of(at: DateTime<Utc>, now: DateTime<Utc>) -> &'static str {
    let day = |at: DateTime<Utc>| at.with_timezone(&Local).date_naive();
    match (day(now) - day(at)).num_days() {
        ..1 => "Today",
        1 => "Yesterday",
        2..7 => "In the last week",
        7..30 => "In the last month",
        _ => "Longer ago",
    }
}

/// Puts these under headings such as "Yesterday". They come with the last one first.
fn by_day(
    all: impl Iterator<Item = (DateTime<Utc>, Row)>,
    now: DateTime<Utc>,
    rows: &mut Vec<Row>,
) {
    let mut last = None;
    for (at, row) in all {
        let heading = day_of(at, now);
        if last != Some(heading) {
            rows.push(Row::Heading(heading, None));
            last = Some(heading);
        }
        rows.push(row);
    }
}

/// How long ago something was, with the exact time in a tooltip.
pub(crate) fn when(at: DateTime<Utc>, cx: &App) -> AnyElement {
    let exact = time_text(at);
    div()
        .id("when")
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(ago(at, Utc::now()))
        .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx))
        .into_any_element()
}

/// Such as "Due tomorrow", and whether that is in the past.
fn due_text(item: &Facts, today: NaiveDate) -> Option<(String, bool)> {
    let Some(Fact::Date(due)) = item.get("duedate") else {
        return None;
    };
    Some(match (*due - today).num_days() {
        -1 => ("Due yesterday".into(), true),
        days @ ..-1 => (format!("{} days overdue", -days), true),
        0 => ("Due today".into(), false),
        1 => ("Due tomorrow".into(), false),
        _ => (format!("Due {}", day_text(*due)), false),
    })
}

impl Render for ForYou {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(window, cx);
        self.ask(cx);
        self.want_histories(cx);
        self.has_ring = self.focus.is_focused(window) && window.last_input_was_keyboard();
        self.here = self.at_cursor().map(|at| self.rows[at].id());
        let here = Tab::here(cx);
        let on = here.iter().position(|it| *it == self.tab);
        let tabs = here.clone().into_iter().map(|tab| {
            let count = (tab == Tab::Assigned && self.assigned > 0).then_some(self.assigned);
            (tab.name(), count)
        });
        let page = cx.weak_entity();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.open_tab(here[at], cx));
        };
        let tabs = counted_tabs(
            "For you",
            tabs,
            on,
            open,
            &self.tabs_scroll,
            cx.roles().page,
            cx,
        );
        let news = self.news(cx);
        let bounds = self.bounds.clone();
        let body = match self.rows.is_empty() {
            // Nothing is known before the work items are here.
            true if self.version.is_none() => {
                bounds.take();
                div().into_any_element()
            }
            true => {
                bounds.take();
                self.nothing(cx)
            }
            false => {
                let rows = list(
                    self.list.clone(),
                    cx.processor(|this, at: usize, _, cx| this.row(at, cx)),
                );
                div()
                    .id("for-you-rows")
                    .role(Role::List)
                    .aria_label(self.tab.name())
                    .key_context(LIST)
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    // What was held back can come once the pointer is gone.
                    .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_prepaint(move |place, _, _| bounds.set(place))
                    .size_full()
                    .child(rows.size_full())
                    .vertical_scrollbar(&self.list)
                    .test_support()
                    .into_any_element()
            }
        };
        let notes = self.is_partial().then(|| {
            let is_offline = self.area.read(cx).is_offline();
            let (text, detail) = match (is_offline, self.asking.is_some()) {
                (true, _) => (
                    "Work outside Jirst can be missing",
                    "The rest comes when the connection is back.",
                ),
                (_, true) => ("Asking Jira for the rest", ""),
                _ => ("Work outside Jirst can be missing", "Jira didn't answer."),
            };
            let has_failed = !is_offline && self.asking.is_none();
            let again = Button::new("ask-again").link().xsmall().label("Try again");
            let again = again.on_click(cx.listener(|this, _, _, cx| {
                this.asked = None;
                cx.notify();
            }));
            Note {
                text: text.into(),
                detail: detail.into(),
                is_problem: has_failed,
                button: has_failed.then_some(again),
            }
        });
        let (this, width) = (cx.weak_entity(), self.width.clone());
        v_flex()
            .id("for-you")
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .children(self.spaces(cx))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .max_w(WIDEST)
                    .child(div().flex_1().min_w_0().child(tabs))
                    .children(news.map(|it| div().flex_shrink_0().pr_4().child(it))),
            )
            .child(div().flex_1().min_h_0().child(body))
            .children(notes_below(notes.into_iter().collect(), cx))
    }
}
