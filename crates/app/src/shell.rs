//! The main window: sidebar, board area and status bar.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    mem,
    ops::Range,
    path::Path,
    rc::Rc,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use async_channel::Receiver;
use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, ClickEvent, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, IntoElement, MouseButton, NavigationDirection, Pixels,
    Point, Render, Role, ScrollStrategy, SharedString, StyleRefinement, Subscription, Task,
    WeakEntity, WeakFocusHandle, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, IconName, Sizable, VirtualListScrollHandle, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        resizable::{ResizableState, h_resizable, resizable_panel},
        scroll::ScrollableElement,
        status_bar::StatusBar,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    ask::Questions,
    avatars::address_of,
    backlog::SidePanel,
    board::Swimlanes,
    model::{RefKind, Reference},
    plan::Opened,
    search::Part,
    session::{NAME, Session},
    site_changes::Unfinished,
    store::{Store, StoreError, Viewed},
    sync::{Command, SyncEvent, SyncHandle, changes_since, chosen_spaces},
    timeline::Zoom,
    update::Version,
    wiki::WikiCommand,
};

use crate::{
    agents,
    all_work::table::{WorkTable, WorkTableEvent},
    avatars::Avatars,
    board::{BoardArea, BoardEvent, End, Step, board_url, full_screen_button},
    create::{CreateForm, dock},
    create_board,
    dashboards::waiting::Sending,
    edit::Editing,
    editor::templates,
    filters, for_you,
    insights::{Insights, InsightsEvent},
    new_files,
    notifications::Notices,
    palette,
    panel::{Kept, NARROWEST, Panel, PanelEvent, SMALL_WINDOW, WIDEST, pictures},
    releases::{OFFLINE, Versions},
    reports::Source,
    screens::{Screen, Screens},
    settings,
    shortcuts::{
        self, Assign, AssignToMe, Back, CardMenu, Close, Comment, Create, EditDescription,
        EditLabels, FirstRow, FoldRow, Forward, GoToTab, LastRow, LogTime, MoveToBottom, MoveToTop,
        NextCard, NextColumn, NextPage, OpenCard, OpenRow, PasteFiles, PlanColumns, PreviousCard,
        PreviousColumn, PreviousPage, ReviewPlan, RowDown, RowUp, SIDEBAR, SearchPlan, SelectNext,
        SelectPrevious, ShowFilters, ShowPalette, ShowShortcuts, ShowToday, StarBoard, Today,
        ToggleEpics, ToggleRead, ToggleSidebar, ToggleVersions, ToggleWatch, UndoPlan, UnfoldRow,
        ZoomMonths, ZoomPeriod, ZoomQuarters, ZoomWeeks, ZoomYears,
    },
    sidebar,
    space::list::List,
    theme::{ActiveRoles, Appearance, ring, seen, unseen},
    timeline::Timeline,
    ui::{Hint, LONG_NAME, SpaceIcon, chosen, if_long, person, section, star},
    updates,
    wallboard::Wallboard,
    wiki::{self, present::Presenter, side::Side},
    window_tabs::{self, Strip, TabPlace, opens::*},
};

// Settings the app keeps in the local copy, as JSON lists of board ids.
const STARRED: &str = "app.starred_boards";
/// Newest first.
const RECENT: &str = "app.recent_boards";
const RECENT_COUNT: usize = 5;
/// The section of the rows for screens without a board.
const ENTRY: &str = "entry";
/// How wide the button is that hides the boards of a space.
const FOLD: Pixels = px(24.);
/// The section of the starred filters.
const FILTER: &str = "filters";
/// That of the starred dashboards.
const DASHBOARD: &str = "dashboards";
/// That of the rows for spaces. "Other boards" is one too, with an empty id.
const SPACE: &str = "space";
/// These two are "true" or "false".
const SIDEBAR_HIDDEN: &str = "app.sidebar_hidden";
const INSIGHTS: &str = "app.insights";
const SHORTCUTS_OFF: &str = "app.shortcuts_off";

/// What the main window asks the app to do.
pub enum ShellEvent {
    SignOut,
    SignInAgain,
    ChooseSpaces,
    RestartToUpdate,
}

/// The local copy, shared by the parts of the main window.
#[derive(Clone)]
pub struct LocalCopy {
    /// Empty once it is closed.
    pub store: Rc<RefCell<Option<Store>>>,
    /// Filters that get a star or lose it, until Jira has that.
    pub starring: Rc<RefCell<HashMap<String, bool>>>,
    /// The plan that someone looks at.
    pub over: Rc<RefCell<Option<Over>>>,
    reader: Reader,
}

/// A plan that lies over the work items. What someone changes goes into it, and not to Jira.
pub struct Over {
    /// The id of the plan.
    pub plan: String,
    /// `None` until it is worked out.
    pub opened: Option<Arc<Opened>>,
}

/// Lets background threads read the local copy, several at once. Holds whether it is closed.
#[derive(Clone, Default)]
pub struct Reader(Arc<RwLock<bool>>);

impl LocalCopy {
    fn new(store: Store) -> LocalCopy {
        LocalCopy {
            store: Rc::new(RefCell::new(Some(store))),
            starring: Rc::default(),
            over: Rc::default(),
            reader: Reader::default(),
        }
    }

    /// Every filter that this person can see, by name. Unreadable ones are only missing.
    pub fn filters(&self) -> Vec<Reference> {
        let store = self.store.borrow();
        let all = store
            .as_ref()
            .and_then(|it| it.references(RefKind::Filter).ok());
        let mut all = all.unwrap_or_default();
        let starring = self.starring.borrow();
        for filter in all.iter_mut().filter(|_| !starring.is_empty()) {
            if let Some(on) = starring.get(&filter.id)
                && *on != (filter.json["favourite"] == true)
            {
                let count = filter.json["favouritedCount"].as_i64().unwrap_or_default();
                let count = if *on { count + 1 } else { (count - 1).max(0) };
                filter.json["favourite"] = (*on).into();
                filter.json["favouritedCount"] = count.into();
            }
        }
        all
    }

    pub fn reader(&self) -> Reader {
        self.reader.clone()
    }

    /// Windows can't delete a file that is still open, so this waits for a reader. None of them
    /// waits for Jira meanwhile, so that is short.
    fn close(&self) {
        *self
            .reader
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.store.borrow_mut().take();
    }
}

impl Reader {
    /// Gives `None` when the local copy is closed. `read` must close what it opened.
    pub fn read<R>(&self, read: impl FnOnce() -> R) -> Option<R> {
        let is_closed = self.0.read().unwrap_or_else(PoisonError::into_inner);
        (!*is_closed).then(read)
    }
}

#[derive(Clone)]
pub(crate) struct Board {
    pub(crate) id: String,
    pub(crate) name: SharedString,
    pub(crate) space_id: Option<String>,
    pub(crate) is_software: bool,
    /// It has no screen of its own here, and shows the list of its space.
    pub(crate) is_business: bool,
    /// The one of a team-managed space.
    is_team: bool,
}

impl Board {
    /// Jirst can't show the other ones.
    pub(crate) fn is_in_browser(&self) -> bool {
        !self.is_software && !self.is_business
    }
}

/// What the palette can go to and do.
pub(crate) struct Places {
    /// The ones that were open last come first.
    pub boards: Vec<Board>,
    pub spaces: Vec<Reference>,
    /// How many of `spaces` and `filters` were open lately. Those come first.
    pub recent_spaces: usize,
    pub recent_filters: usize,
    /// Of every space, also those that aren't copied.
    pub space_keys: Vec<String>,
    pub filters: Vec<Reference>,
    /// The open board, and whether it has a star.
    pub current: Option<(String, bool)>,
    /// The other tabs and entries of the sidebar, with "Go to" before their name.
    pub screens: Vec<(SharedString, Screen)>,
    /// Whether the screen fills the window. `None` when it can't.
    pub is_full: Option<bool>,
    /// Whether a stand-up goes on. `None` when there can't be one here.
    pub has_standup: Option<bool>,
    /// What the open board is grouped by. `None` when that can't be chosen here.
    pub grouping: Option<Swimlanes>,
    /// Whether the insights are open. `None` when there are none about this screen.
    pub has_insights: Option<bool>,
    pub can_sync: bool,
    /// How many rows are selected in "All work". `None` when it has nothing for a file.
    pub can_export: Option<usize>,
    /// The dashboard that is open.
    pub dashboard: Option<String>,
    pub has_dashboards: bool,
    /// Whether boards can be made now.
    pub can_create_board: bool,
    /// The same for deleting the open one.
    pub can_delete_board: bool,
    pub has_shortcuts: bool,
    /// What fits it comes first.
    pub side: Side,
    /// Whose keys work on this screen.
    pub keys_of: Side,
    /// Of Confluence.
    pub commands: Vec<palette::Command>,
}

/// One line of the sidebar.
#[derive(Clone)]
pub(crate) enum Row {
    /// Its place in `Screens::entries`.
    Entry(usize),
    Section(&'static str),
    /// Room above a screen that comes after a section.
    Gap,
    Space {
        /// Empty for "Other boards".
        id: String,
        name: SharedString,
        /// `None` for what isn't a space.
        icon: Option<SpaceIcon>,
        takes_boards: bool,
        /// Whether its boards are hidden. `None` when it has none.
        is_folded: Option<bool>,
    },
    Board {
        /// Keeps ids apart when a board is listed twice.
        section: &'static str,
        /// Its place in `Shell::boards`.
        index: usize,
    },
    /// A starred filter. Its place in `Shell::filters`.
    Filter(usize),
    /// The same in `Shell::starred_dashboards`.
    Dashboard(usize),
}

impl Row {
    /// Headings are taller. The extra room is above them, so they belong to what follows.
    fn height(&self) -> Pixels {
        match self {
            Row::Section(_) => px(40.),
            Row::Space { .. } => px(38.),
            Row::Gap => px(12.),
            Row::Entry(_) | Row::Board { .. } | Row::Filter(_) | Row::Dashboard(_) => px(28.),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Status {
    Starting,
    Copying {
        done: u64,
        total: u64,
    },
    /// After an update of Jirst.
    PreparingSearch,
    /// Someone asked for it, and there is no answer yet.
    Syncing,
    Synced {
        at: DateTime<Utc>,
    },
    Offline,
    Waiting {
        until: DateTime<Utc>,
    },
    SignInNeeded,
    Failed {
        reason: String,
    },
    /// Reading or writing the local copy didn't work. That says nothing about Jira.
    CopyFailed {
        reason: String,
    },
}

impl Status {
    /// `copied` is when the local copy was up to date last.
    fn text(&self, now: DateTime<Utc>, copied: Option<DateTime<Utc>>) -> String {
        match self {
            Status::Starting => "Connecting to Jira".into(),
            Status::Copying { done, total } => {
                let (done, total) = (thousands(*done), thousands(*total));
                format!("Copying {done} of {total} work items")
            }
            Status::PreparingSearch => "Preparing search".into(),
            Status::Syncing => "Syncing…".into(),
            Status::Synced { at } => format!("Synced {}", ago(*at, now)),
            Status::Offline => match copied {
                Some(at) => format!("Offline. Showing what's stored, from {}.", ago(at, now)),
                None => "Offline. Showing what's stored.".into(),
            },
            Status::Waiting { until } => {
                let seconds = (*until - now).as_seconds_f32().ceil().max(0.0);
                format!("Jira asked us to wait {seconds} s")
            }
            Status::SignInNeeded => "Sign in again to keep syncing".into(),
            Status::Failed { reason } => format!("Sync failed: {reason}"),
            Status::CopyFailed { reason } => {
                let reason = reason.trim_end_matches('.');
                format!("{reason}. Restart Jirst to try again.")
            }
        }
    }
}

/// Such as "just now" or "4 min ago".
pub fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - at).num_minutes() {
        ..1 => "just now".into(),
        minutes @ 1..60 => format!("{minutes} min ago"),
        minutes => match minutes / 60 {
            hours @ ..24 => format!("{hours} h ago"),
            24..48 => "1 day ago".into(),
            hours => format!("{} days ago", hours / 24),
        },
    }
}

/// `1200` as `1,200`.
pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub struct Shell {
    session: Session,
    pub(crate) copy: LocalCopy,
    pub(crate) wiki: wiki::Wiki,
    /// Changes to dashboards on their way to Jira.
    pub(crate) sending: Sending,
    pub(crate) board_area: Entity<BoardArea>,
    /// What the reports of a board need from the local copy.
    pub(crate) reports: Entity<Source>,
    pub(crate) panel: Entity<Panel>,
    pub(crate) insights: Entity<Insights>,
    /// Someone opened them. They stay open, also on other boards and after a restart.
    wants_insights: bool,
    /// They can be in the place of the board, because someone asked for them just now.
    asked_for_insights: bool,
    /// The work item that was in the panel before them. It comes back when they close.
    pub(crate) under_insights: Option<Kept>,
    /// The widths of the sidebar and what is next to it.
    widths: Entity<ResizableState>,
    pub(crate) sync: Option<SyncHandle>,
    pub(crate) window: AnyWindowHandle,
    pub(crate) editing: Editing,
    pub(crate) notices: Notices,
    /// A new work item that isn't created yet, in its dialog or in the bar.
    pub(crate) creating: Option<Entity<CreateForm>>,
    spaces: Vec<Reference>,
    pub(crate) boards: Vec<Board>,
    pub(crate) filters: Vec<Reference>,
    /// The stars of filters on their way to Jira, one after the other.
    pub(crate) sending_stars: Task<()>,
    /// How often someone pressed the star of a filter.
    pub(crate) star_presses: usize,
    starred: Vec<String>,
    /// Ids of the spaces with a star.
    pub(crate) starred_spaces: Vec<String>,
    /// The ids and names, in the order of Jira.
    pub(crate) starred_dashboards: Vec<(String, SharedString)>,
    /// Ids of the spaces whose boards are hidden.
    pub(crate) folded: Vec<String>,
    /// As stored: newest first.
    recent: Vec<String>,
    /// The same boards in the order on screen. Opening one of them again doesn't move it.
    shown_recent: Vec<String>,
    pub(crate) screens: Screens,
    /// Whether this person can open the Confluence of the site. `None` when it couldn't be read.
    pub(crate) confluence: Option<bool>,
    pub(crate) rows: Vec<Row>,
    /// Ids of the spaces the local copy is limited to, if it is.
    chosen_spaces: Option<Vec<String>>,
    pub(crate) status: Status,
    /// When everything was up to date last, since the start.
    pub(crate) synced_at: Option<DateTime<Utc>>,
    /// The same before that, for a start without a connection.
    copied_at: Option<DateTime<Utc>>,
    /// It takes the place of everything else in the window.
    pub(crate) wallboard: Option<Entity<Wallboard>>,
    /// The same for a page.
    pub(crate) presenting: Option<Entity<Presenter>>,
    /// What the status bar shows now, to redraw only when it changes.
    status_text: String,
    /// Draws the tabs of the window.
    pub(crate) strip: Entity<Strip>,
    /// Draws the sidebar, and keeps that until the shell changes.
    sidebar: Entity<Sidebar>,
    /// The filter that was open when the sidebar was drawn. "All work" knows that, not the shell.
    sidebar_filter: Option<String>,
    scroll: VirtualListScrollHandle,
    /// Anywhere in the window. It has the keyboard when nothing else does, because otherwise no
    /// shortcut works.
    pub(crate) focus: FocusHandle,
    /// The list of boards, which is one tab stop.
    list_focus: FocusHandle,
    account_focus: FocusHandle,
    /// Of the button that brings the sidebar back.
    toggle_focus: FocusHandle,
    /// Around the open screen, without what is above it.
    pub(crate) view_focus: FocusHandle,
    /// The section and id of the board that the keyboard is on in that list.
    cursor: Option<(&'static str, String)>,
    is_sidebar_hidden: bool,
    /// Where the keyboard was when the panel opened.
    pub(crate) before_panel: Option<FocusHandle>,
    /// Where the keyboard was in this window, the last one at the end. Not what lies over it.
    places: Vec<WeakFocusHandle>,
    /// The screen fills the window. Only for this session.
    is_full: bool,
    pub(crate) has_shortcuts: bool,
    /// Releases of finished kanban work, and sprints to complete, that aren't done yet.
    pub(crate) releasing: Vec<Unfinished>,
    /// The one of those that someone has Jirst go on with.
    pub(crate) going_on: Option<i64>,
    /// The versions of the site, once something asked for them.
    pub(crate) versions: RefCell<Versions>,
    _tasks: [Task<()>; 2],
    _panel: [Subscription; 3],
    _subscriptions: [Subscription; 5],
}

impl EventEmitter<ShellEvent> for Shell {}

impl Shell {
    /// A wallboard or a page that someone presents fills the window. It is for everyone in the room.
    pub(crate) fn is_covered(&self) -> bool {
        self.wallboard.is_some() || self.presenting.is_some()
    }

    pub fn new(
        session: Session,
        store: Store,
        sync: Option<SyncHandle>,
        events: Receiver<SyncEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Shell {
        let listening = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.on_sync(event, cx)).is_err() {
                    return;
                }
            }
        });
        let ticking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.refresh_status(cx)).is_err() {
                    return;
                }
            }
        });
        let active = cx.observe_window_activation(window, |this, window, cx| {
            this.window_active(window.is_window_active(), cx);
            if let Some(sync) = &this.sync {
                let is_seen = window.is_window_active() || this.is_covered();
                sync.send(Command::Focused(is_seen));
            }
        });
        if let Some(updater) = updates::of(cx) {
            cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        }
        let (starred, recent) = (ids(&store, STARRED), ids(&store, RECENT));
        let folded = ids(&store, sidebar::FOLDED);
        let is_on = |setting| store.setting(setting).ok().flatten().as_deref() == Some("true");
        let (is_sidebar_hidden, shortcuts_off) = (is_on(SIDEBAR_HIDDEN), is_on(SHORTCUTS_OFF));
        let wants_insights = is_on(INSIGHTS);
        let appearance = store.setting(settings::APPEARANCE).ok().flatten();
        Appearance::read(appearance.as_deref()).choose(window, cx);
        let (focus, list_focus) = (cx.focus_handle(), cx.focus_handle().tab_stop(true));
        focus.focus(window, cx);
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            if let Some(wallboard) = &this.wallboard {
                return wallboard.read(cx).focus.clone().focus(window, cx);
            }
            // What is above it in the window, such as a picture, gives it back by itself.
            if let Some(presenter) = &this.presenting
                && !window.has_active_dialog(cx)
            {
                return presenter.read(cx).focus(cx).focus(window, cx);
            }
            // GPUI Kit keeps it in there, or gives it back once the one above it is gone.
            if window.has_active_dialog(cx) {
                return;
            }
            let nearest = window.focus_lost_restore_target(cx);
            let was_here = nearest
                .as_ref()
                .is_some_and(|it| *it == this.focus || this.focus.contains(it, window));
            // A dialog gives the keyboard back to what had it before, but that can be gone: the
            // menu that opened it, or a row that it deleted.
            if !was_here && let Some(place) = this.last_place(window).filter(|it| *it != this.focus)
            {
                return place.focus(window, cx);
            }
            // Those two are around everything, so they say nothing about where it was. What is
            // outside them is a dialog on its way out.
            let nearest =
                nearest.filter(|it| was_here && *it != this.focus && *it != this.view_focus);
            // Enter does something on the days.
            let days = this.calendar(cx).map(|it| it.read(cx));
            let days = days.filter(|it| !it.is_covered());
            let days = days.map(|it| it.focus_handle(cx));
            let to = nearest.or(days);
            to.as_ref().unwrap_or(&this.focus).focus(window, cx);
        });
        let entering = cx.on_focus(&list_focus, window, |this, window, cx| {
            if window.last_input_was_keyboard() {
                this.scroll_to_cursor(cx);
            }
        });
        let copy = LocalCopy::new(store);
        let questions = sync.as_ref().map(|sync| {
            let questions: Arc<dyn Questions> = Arc::new(sync.ask());
            questions
        });
        let pictures = pictures::Source {
            reader: copy.reader(),
            session: session.clone(),
            questions: questions.clone(),
        };
        Avatars::start(copy.clone(), pictures, cx);
        agents::load(&copy, cx);
        new_files::init(copy.clone(), session.clone(), questions.clone(), cx);
        templates::init(copy.clone(), cx);
        let copied_at = copy.store.borrow().as_ref().and_then(changes_since);
        let board_area =
            cx.new(|cx| BoardArea::new(&session, copy.clone(), questions.clone(), window, cx));
        let watching = cx.subscribe_in(&board_area, window, |this, _, event, window, cx| {
            // It can answer late to what someone did before a plan was open.
            this.outside_plan(cx, |this, cx| match event {
                BoardEvent::Watch(board) => {
                    if let Some(sync) = &this.sync {
                        sync.open_board(board.clone());
                    }
                }
                BoardEvent::Cards(cards) => {
                    if let Some(sync) = &this.sync {
                        sync.open_cards(cards.clone());
                    }
                }
                BoardEvent::Backlog => {
                    if let Some(id) = this.current_board().map(String::from) {
                        this.go(Screen::Backlog(id), window, cx);
                    }
                }
                BoardEvent::Menu(item) => {
                    this.open_card_menu(*item, window, cx);
                    if this.has_floating() {
                        let area = this.board_area.clone();
                        area.update(cx, |area, cx| area.menu_opened(*item, cx));
                    }
                }
                BoardEvent::AskMoves(item) => this.ask_moves(*item, cx),
                BoardEvent::AskAllMoves(items) => this.ask_all_moves(items, cx),
                BoardEvent::Dropped {
                    item,
                    transition,
                    place,
                } => this.drop_item(*item, transition.clone(), *place, window, cx),
                BoardEvent::Create(new) => this.create_on_board(new.clone(), window, cx),
                BoardEvent::DroppedSeveral {
                    moves,
                    ranked,
                    place,
                } => this.drop_several(moves.clone(), ranked, *place, window, cx),
                BoardEvent::Extended => {
                    // The panel shows the last one, but nobody asked to open it.
                    if this.panel.read(cx).item().is_some() {
                        this.open_selected(window, cx);
                    }
                }
                BoardEvent::Planned { dropped, to } => {
                    this.plan_items(dropped.clone(), to.clone(), window, cx)
                }
                BoardEvent::EditInRow { item, field, at } => {
                    this.edit_in_row(*item, field.clone(), *at, window, cx)
                }
                BoardEvent::Edited { item, change } => {
                    this.edit(*item, change.clone(), cx);
                }
                BoardEvent::Unlink { item, link } => this.ask_unlink(*item, link, window, cx),
                BoardEvent::Say(text) => this.say(text.clone(), cx),
                BoardEvent::LetGo(text) => {
                    cx.stop_active_drag(window);
                    this.say(text.clone(), cx);
                }
                BoardEvent::Selected(item) => this.open_item(*item, window, cx),
                BoardEvent::InTab(item, how) => {
                    this.open_item_tab(*item, None, *how, window, cx);
                }
                BoardEvent::FullScreen(on) => this.full_screen(*on, window, cx),
                BoardEvent::Delete => {
                    if let Some(id) = this.current_board().map(String::from) {
                        this.delete_board(&id, window, cx);
                    }
                }
                BoardEvent::Group(event) => this.act_on_group(event.clone(), window, cx),
                BoardEvent::Sprint(act) => this.act_on_sprint(*act, window, cx),
                BoardEvent::Insights => this.toggle_insights(window, cx),
                BoardEvent::Bell => window.play_system_bell(),
                BoardEvent::Release(version) => {
                    this.release_on_board(version.as_deref(), window, cx)
                }
            })
        });
        let reports = cx.new(|_| Source::new(&session, &copy, board_area.clone()));
        let shell = cx.weak_entity();
        let shell_of_insights = shell.clone();
        let whole = cx.entity();
        let sidebar = cx.new(|cx| Sidebar {
            shell: shell.clone(),
            _following: cx.observe(&whole, |_, _, cx| cx.notify()),
        });
        let strip = cx.new(|cx| Strip::new(&whole, cx));
        let wiki_sync = sync.as_ref().and_then(|it| it.wiki());
        let wiki = wiki::Wiki::new(&session, &copy, wiki_sync, cx);
        let panel = cx.new(|cx| {
            let (session, copy) = (session.clone(), copy.clone());
            Panel::new(
                session,
                copy,
                shell,
                board_area.clone(),
                questions.clone(),
                wiki.copy.clone(),
                cx,
            )
        });
        // It can be open in another size, or closed.
        let following = cx.observe(&panel, |this, _, cx| {
            this.follow_item(cx);
            cx.notify();
        });
        let closing = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            PanelEvent::Close => this.close_panel(window, cx),
        });
        let insights =
            cx.new(|cx| Insights::new(shell_of_insights, board_area.clone(), reports.clone(), cx));
        let closing_insights =
            cx.subscribe_in(
                &insights,
                window,
                |this, _, event, window, cx| match event {
                    InsightsEvent::Close => this.toggle_insights(window, cx),
                },
            );
        // Closing the window drops everything in it, with what someone was still typing.
        let quitting = cx.on_release(|shell, cx| shell.save_typed(cx));
        let mut shell = Shell {
            session,
            wiki,
            window: window.window_handle(),
            sending: Sending::default(),
            editing: Editing::new(questions),
            notices: Notices::new(window),
            creating: None,
            starred,
            starred_spaces: Vec::new(),
            starred_dashboards: Vec::new(),
            folded,
            shown_recent: recent.clone(),
            recent,
            copy,
            board_area,
            reports,
            panel,
            insights,
            wants_insights,
            asked_for_insights: false,
            under_insights: None,
            widths: cx.new(|_| ResizableState::default()),
            sync,
            spaces: Vec::new(),
            boards: Vec::new(),
            filters: Vec::new(),
            sending_stars: Task::ready(()),
            star_presses: 0,
            screens: Screens::new(),
            confluence: None,
            rows: Vec::new(),
            chosen_spaces: None,
            status: Status::Starting,
            status_text: Status::Starting.text(Utc::now(), None),
            strip,
            sidebar,
            sidebar_filter: None,
            scroll: VirtualListScrollHandle::new(),
            focus,
            list_focus,
            account_focus: cx.focus_handle(),
            toggle_focus: cx.focus_handle(),
            view_focus: cx.focus_handle(),
            cursor: None,
            is_sidebar_hidden,
            before_panel: None,
            places: Vec::new(),
            is_full: false,
            has_shortcuts: !shortcuts_off,
            releasing: Vec::new(),
            synced_at: None,
            copied_at,
            wallboard: None,
            presenting: None,
            going_on: None,
            versions: RefCell::default(),
            _tasks: [listening, ticking],
            _panel: [following, closing, closing_insights],
            _subscriptions: [active, watching, quitting, lost, entering],
        };
        shell.load();
        if let Some(store) = shell.copy.store.borrow_mut().as_mut() {
            // The next start tries again.
            let _ = store.empty_trash(Utc::now());
        }
        let (spot, was_in_confluence) = shell.first_spot();
        shell.screens.here = spot.map(|it| shell.settled(it));
        shell.restore_window();
        shell.rows = shell.make_rows();
        if was_in_confluence {
            shell.forget_confluence(cx);
        }
        shell.show_screen(window, cx);
        if let Some(item) = shell.screens.here.as_ref().and_then(|it| it.item) {
            shell.show_alone(item, window, cx);
        }
        shell.read_edits(cx);
        shell.tell_stopped_files(cx);
        shell.read_wiki_edits(cx);
        shell.link_made_items(cx);
        shell.read_waiting(cx);
        shell.send_waiting(cx);
        shell.read_releasing(cx);
        shell.restore_create(cx);
        shell.notices_changed(cx);
        shell.page_notices_changed(cx);
        let (this, window) = (cx.weak_entity(), shell.window);
        cx.on_system_notification_response(move |answer, cx| {
            let action = answer.action_id.as_deref();
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |shell, cx| {
                    shell.on_desktop_click(&answer.tag, action, window, cx);
                })
            });
        });
        shell
    }

    /// Closes the local copy and gives back sync, so the caller can wait until it stops.
    pub fn close(&mut self, cx: &mut App) -> Option<SyncHandle> {
        self.save_typed(cx);
        self.panel.update(cx, |panel, cx| panel.save_drafts(cx));
        self.copy.close();
        self.wiki.copy.close();
        let sync = self.sync.take();
        if let Some(sync) = &sync {
            sync.send(Command::Stop);
        }
        sync
    }

    /// What someone was still typing.
    fn save_typed(&self, cx: &mut App) {
        let change = self.panel.update(cx, |panel, cx| panel.take_change(cx));
        if let Some((item, Ok(change))) = change
            && let Some(store) = self.copy.store.borrow_mut().as_mut()
        {
            // There is no window left to say that it failed, or that something else was wrong.
            let _ = store.add_edit(self.id_now(item), change, Utc::now());
        }
        let all_work = self.screens.hidden_all_work();
        let all_work = all_work.map(|it| it.read(cx).table().clone());
        let lists = self.screens.lists().into_iter();
        let lists: Vec<_> = lists.map(|it| it.read(cx).table().clone()).collect();
        for table in all_work.into_iter().chain(lists) {
            let change = table.update(cx, |table, cx| table.take_change(cx));
            if let Some((item, change)) = change
                && let Some(store) = self.copy.store.borrow_mut().as_mut()
            {
                let _ = store.add_edit(self.id_now(item), change, Utc::now());
            }
        }
        for plan in self.screens.plans() {
            plan.update(cx, |plan, cx| plan.save_typed(cx));
        }
        self.save_create(cx);
        self.save_open_pages(cx);
        self.board_area
            .update(cx, |board_area, cx| board_area.save_queries(cx));
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn spaces(&self) -> &[Reference] {
        &self.spaces
    }

    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    #[cfg(test)]
    pub fn panel(&self) -> &Entity<Panel> {
        &self.panel
    }

    #[cfg(test)]
    pub fn board_area(&self) -> &Entity<BoardArea> {
        &self.board_area
    }

    /// Remembers where the keyboard is, for when a dialog can't give it back.
    fn keep_place(&mut self, window: &Window, cx: &App) {
        // A menu is one too, and goes by itself when it closes.
        const ENOUGH: usize = 8;
        let Some(now) = window.focused(cx) else {
            return;
        };
        let is_here = now == self.focus || self.focus.contains(&now, window);
        let now = now.downgrade();
        if !is_here || self.places.last() == Some(&now) {
            return;
        }
        self.places.retain(|it| *it != now);
        self.places.push(now);
        let from = self.places.len().saturating_sub(ENOUGH);
        self.places.drain(..from);
    }

    /// The last of those that is still on the screen.
    fn last_place(&self, window: &Window) -> Option<FocusHandle> {
        let mut all = self.places.iter().rev().filter_map(|it| it.upgrade());
        all.find(|it| it.is_rendered(window))
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Has the board area show the open board, and reads its tabs.
    pub(crate) fn show_board(&mut self, cx: &mut Context<Self>) {
        self.read_tabs();
        let releases = self.space_to_release();
        let space = self.space_of_board();
        let is_backlog = self.screens.is_backlog();
        let is_here = is_backlog || self.screens.is_board();
        let beside = self.current_board().filter(|_| self.screens.is_report());
        let board = self.current_board().filter(|_| is_here);
        let is_team = board
            .and_then(|id| self.board(id))
            .is_some_and(|it| it.is_team);
        let on_timeline = self.chart(cx).is_some();
        let in_tabs = self.screens.window.boards().map(String::from).collect();
        self.board_area.update(cx, |area, cx| {
            area.in_tabs = in_tabs;
            area.releases = releases;
            area.set_board_space(space);
            area.is_team = is_team;
            // A timeline says itself what it needs. This comes first, because a report asks for its
            // own board below.
            if board.is_none() && !on_timeline {
                area.stop_watching(cx);
            }
            match board {
                Some(id) => area.open(id, is_backlog, cx),
                None => area.close(beside, cx),
            }
        });
    }

    /// The board that is open, or whose tabs are above the open screen.
    pub fn current_board(&self) -> Option<&str> {
        self.screens.board()
    }

    pub(crate) fn last_board(&self) -> Option<String> {
        self.recent.first().cloned()
    }

    #[cfg(test)]
    pub fn chosen_spaces(&self) -> Option<&[String]> {
        self.chosen_spaces.as_deref()
    }

    /// Opens a board here on the tab that was used last in its space, or in the browser when Jirst
    /// can't show it.
    pub fn open_board(&mut self, board_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board(board_id) else {
            return;
        };
        if let Some(space) = board.space_id.clone().filter(|_| board.is_business) {
            return self.open_space(&space, window, cx);
        }
        if !board.is_software {
            cx.open_url(&board_url(&self.session.credentials.site, board_id));
            return;
        }
        self.go(self.last_tab(board_id), window, cx);
    }

    /// Puts a board in front of the recent ones.
    pub(crate) fn used(&mut self, board_id: String, cx: &mut Context<Self>) {
        self.recent.retain(|id| *id != board_id);
        self.recent.insert(0, board_id.clone());
        self.recent.truncate(RECENT_COUNT);
        if !self.shown_recent.contains(&board_id) {
            self.shown_recent.insert(0, board_id);
            self.shown_recent.retain(|id| self.recent.contains(id));
        }
        self.save(RECENT, cx);
    }

    pub(crate) fn star(&mut self, board_id: &str, cx: &mut Context<Self>) {
        if self.board(board_id).is_none() {
            return;
        }
        match self.starred.iter().position(|id| id == board_id) {
            Some(index) => drop(self.starred.remove(index)),
            None => self.starred.push(board_id.into()),
        }
        self.save(STARRED, cx);
        self.tell_for_you(cx);
    }

    /// In the order of the sidebar.
    pub(crate) fn starred_boards(&self) -> impl Iterator<Item = &Board> {
        let boards = self.boards.iter();
        boards.filter(|it| self.starred.contains(&it.id))
    }

    /// Has the page "For you" look at stars and comments again.
    pub(crate) fn tell_for_you(&self, cx: &mut Context<Self>) {
        if let Some(page) = self.screens.for_you() {
            // It can be what asked for this, and then it is busy.
            cx.defer(move |cx| page.update(cx, |page, cx| page.read_again(cx)));
        }
    }

    /// Does something that can add or remove rows, and keeps the clicked row in its place.
    /// Otherwise the next click lands on another board.
    fn keep_in_place(&mut self, section: &str, board_id: &str, act: impl FnOnce(&mut Self)) {
        let top = |shell: &Self| {
            let is_it = |row: &usize| {
                let it = shell.board_in(*row);
                it.is_some_and(|(at, id)| at == section && id == board_id)
            };
            let index = (0..shell.rows.len()).find(is_it)?;
            Some(shell.rows[..index].iter().map(Row::height).sum::<Pixels>())
        };
        let before = top(self);
        act(self);
        if let (Some(before), Some(after)) = (before, top(self)) {
            let mut offset = self.scroll.offset();
            offset.y -= after - before;
            self.scroll.set_offset(offset);
        }
    }

    /// The other spaces hold no work items here, so their boards would be empty.
    fn is_copied(&self, space_id: &str) -> bool {
        let chosen = self.chosen_spaces.as_ref();
        chosen.is_none_or(|chosen| chosen.iter().any(|id| id == space_id))
    }

    pub(crate) fn copied_spaces(&self) -> impl Iterator<Item = &Reference> {
        self.spaces.iter().filter(|it| self.is_copied(&it.id))
    }

    pub(crate) fn copied_space(&self, id: &str) -> Option<&Reference> {
        let space = self.spaces.iter().find(|it| it.id == id)?;
        self.is_copied(id).then_some(space)
    }

    /// Where the open board is.
    pub(crate) fn space_of_board(&self) -> Option<String> {
        self.board(self.current_board()?)?.space_id.clone()
    }

    pub(crate) fn places(&self, cx: &App) -> Places {
        let mut boards = self.boards.clone();
        let is_copied = |id: &str| {
            let is_known = self.spaces.iter().any(|space| space.id == id);
            !is_known || self.is_copied(id)
        };
        boards.retain(|board| board.space_id.as_deref().is_none_or(is_copied));
        let spaces = self.spaces.iter().filter(|space| self.is_copied(&space.id));
        let keys = self.spaces.iter().filter_map(|it| it.json["key"].as_str());
        let last = |board: &Board| self.recent.iter().position(|id| *id == board.id);
        boards.sort_by_key(|board| last(board).unwrap_or(usize::MAX));
        let current = self.current_board().map(String::from);
        let store = self.copy.store.borrow();
        let viewed = store.as_ref().and_then(|it| it.viewed().ok());
        let viewed = viewed.unwrap_or_default();
        drop(store);
        let mut spaces: Vec<Reference> = spaces.cloned().collect();
        let last = for_you::last_spaces(&viewed, self, usize::MAX);
        let last: Vec<&str> = last.iter().map(|it| &*it.id).collect();
        let recent_spaces = recent_first(&mut spaces, &last);
        let mut filters = self.filters.clone();
        let last = viewed.iter().filter_map(|(what, _)| match what {
            Viewed::Filter(id) => Some(&**id),
            _ => None,
        });
        let recent_filters = recent_first(&mut filters, &last.collect::<Vec<_>>());
        Places {
            boards,
            spaces,
            recent_spaces,
            recent_filters,
            space_keys: keys.map(String::from).collect(),
            filters,
            current: current.map(|id| (id.clone(), self.starred.contains(&id))),
            screens: self
                .screens
                .others(self.has_confluence())
                .into_iter()
                .chain(self.reports_here())
                .chain(self.other_plans())
                .chain(
                    self.screens
                        .notifications()
                        .is_none()
                        .then(|| ("Go to Notifications".into(), Screen::Notifications)),
                )
                .collect(),
            is_full: self.can_be_full(cx).then_some(self.is_full),
            has_standup: match self.screens.is_board() {
                true => cx.read_entity(&self.board_area, |area, _| area.has_standup()),
                false => None,
            },
            grouping: match self.screens.is_board() {
                true => self.board_area.read(cx).grouping(),
                false => None,
            },
            has_insights: self
                .can_have_insights(cx)
                .then(|| self.board_area.read(cx).has_insights),
            can_sync: self.can_sync(),
            can_export: self.screens.all_work().and_then(|it| {
                let it = it.read(cx);
                it.why_not_exported(cx)
                    .is_none()
                    .then(|| it.ticked(cx).len())
            }),
            dashboard: self.screens.dashboard().map(String::from),
            has_dashboards: self.has_dashboards(),
            can_create_board: !self.is_offline(),
            can_delete_board: !self.is_offline()
                && cx.read_entity(&self.board_area, |area, _| area.can_delete()),
            has_shortcuts: self.has_shortcuts,
            side: self.screens.side(),
            keys_of: self.screens.side_of_keys(),
            commands: wiki::commands::COMMANDS
                .iter()
                .filter(|_| self.has_confluence())
                .flat_map(|commands| commands(self, cx))
                .chain(window_tabs::commands(self))
                .collect(),
        }
    }

    /// In these states sync ignores the question.
    pub(crate) fn can_sync(&self) -> bool {
        !matches!(self.status, Status::Waiting { .. } | Status::SignInNeeded)
    }

    pub(crate) fn sync_now(&mut self, cx: &mut Context<Self>) {
        if !self.can_sync() {
            return;
        }
        if let Some(sync) = &self.sync {
            sync.send(Command::Now);
            if let Some(wiki) = sync.wiki() {
                wiki.look(WikiCommand::Now);
            }
        }
        self.status = Status::Syncing;
        self.refresh_status(cx);
    }

    fn save(&mut self, setting: &str, cx: &mut Context<Self>) {
        let ids = if setting == STARRED {
            &self.starred
        } else {
            &self.recent
        };
        let ids = serde_json::json!(ids).to_string();
        self.set(setting, &ids, cx);
        self.rows = self.make_rows();
    }

    pub(crate) fn set(&mut self, setting: &str, value: &str, cx: &mut Context<Self>) {
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.set_setting(setting, value),
            None => Ok(()),
        };
        if let Err(error) = saved {
            self.status = Status::CopyFailed {
                reason: error.to_string(),
            };
        }
        cx.notify();
    }

    /// Whether [`Shell::close`] can save everything now, or why not. What is open stays open.
    pub(crate) fn can_save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.panel.update(cx, |panel, cx| panel.check_open(cx))?;
        let all_work = self.screens.hidden_all_work();
        let all_work = all_work.map(|it| it.read(cx).table().clone());
        let lists = self.screens.lists().into_iter();
        let lists: Vec<_> = lists.map(|it| it.read(cx).table().clone()).collect();
        for table in all_work.into_iter().chain(lists) {
            table.update(cx, |table, cx| table.check_open(cx))?;
        }
        let folder = self.session.db_path.parent().unwrap_or(Path::new("."));
        has_room(folder).map_err(|_| "There isn't enough room on the disk to save.")?;
        self.set("app.can_save", "true", cx);
        match &self.status {
            Status::CopyFailed { reason } => Err(reason.clone()),
            _ => Ok(()),
        }
    }

    /// Whether the open screen can fill the window.
    pub(crate) fn can_be_full(&self, cx: &App) -> bool {
        let has_bars = |list: Entity<List>| list.read(cx).chart().is_some();
        self.screens.is_board()
            || self.screens.is_backlog()
            || self.screens.plan().is_some()
            || self.screens.list().is_some_and(has_bars)
    }

    /// The button for that, for a screen that isn't a board.
    pub(crate) fn full_screen_button(this: &WeakEntity<Shell>, cx: &App) -> Option<Button> {
        let is_full = this.upgrade()?.read(cx).is_full;
        let this = this.clone();
        let button = full_screen_button(is_full).small();
        Some(button.on_click(move |_, window, cx| {
            let _ = this.update(cx, |this, cx| this.full_screen(!is_full, window, cx));
        }))
    }

    /// Takes away everything around the screen, or brings it back.
    pub fn full_screen(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let on = on && self.can_be_full(cx);
        if self.is_full == on {
            return;
        }
        self.is_full = on;
        let gone = [&self.list_focus, &self.account_focus, &self.toggle_focus];
        let had_keyboard = gone.iter().any(|it| it.is_focused(window));
        self.board_area.update(cx, |area, cx| {
            area.is_full = on;
            cx.notify();
        });
        if on && had_keyboard {
            let focus = match (self.screens.plan(), self.work_table(cx)) {
                (Some(plan), _) => plan.read(cx).focus_now(cx),
                (None, Some(table)) => table.focus_handle(cx),
                (None, None) => self.board_area.read(cx).focus.clone(),
            };
            focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.full_screen(!self.is_full, window, cx);
    }

    pub(crate) fn shows_sidebar(&self) -> bool {
        !self.is_sidebar_hidden && !self.is_full
    }

    pub(crate) fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_full {
            // Someone who wants the sidebar now gets it.
            self.full_screen(false, window, cx);
            if !self.is_sidebar_hidden {
                return;
            }
        }
        self.is_sidebar_hidden = !self.is_sidebar_hidden;
        let gone = [&self.list_focus, &self.account_focus];
        let tree = self.wiki.tree.as_ref();
        // The docs of a space in Jira have it on the main screen.
        let tree = tree.filter(|_| self.open_docs().is_none());
        let in_tree = tree.is_some_and(|it| it.read(cx).has_keyboard(window, cx));
        if self.is_sidebar_hidden && (in_tree || gone.iter().any(|it| it.is_focused(window))) {
            self.toggle_focus.focus(window, cx);
        }
        if let Some(tree) = &self.wiki.tree {
            tree.update(cx, |tree, _| tree.leave());
        }
        self.set(SIDEBAR_HIDDEN, &self.is_sidebar_hidden.to_string(), cx);
    }

    pub(crate) fn use_shortcuts(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.has_shortcuts = is_on;
        self.set(SHORTCUTS_OFF, &(!is_on).to_string(), cx);
    }

    pub(crate) fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (side, has_confluence) = (self.side_of_keys(window, cx), self.has_confluence());
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let is_on = this.upgrade().is_some_and(|it| it.read(cx).has_shortcuts);
            let this = this.clone();
            let set = move |is_on: &bool, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.use_shortcuts(*is_on, cx));
                window.refresh();
            };
            dialog
                .bg(cx.roles().menu)
                .title("Keyboard shortcuts")
                .entrance(DialogEntrance::None)
                .w(px(440.))
                .child(shortcuts::list(is_on, side, has_confluence, set, cx))
        });
    }

    /// Closes one thing: first the field someone types in, then the panel, then full screen, then
    /// the selection.
    /// Menus and dialogs close by themselves.
    pub(crate) fn close_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A bar in the hand goes back first.
        let chart = self.chart(cx);
        if chart.is_some_and(|chart| chart.update(cx, |chart, cx| chart.let_go(cx))) {
            return;
        }
        let contexts = window.context_stack();
        let is_in = |name| contexts.iter().any(|context| context.contains(name));
        let close_formats = |shell: &Self, window: &mut Window, cx: &mut Context<Self>| {
            let list = shell.screens.list();
            list.is_some_and(|list| list.update(cx, |list, cx| list.close_formats(window, cx)))
        };
        if is_in("ViewSettings") && close_formats(self, window, cx) {
            return;
        }
        // Someone who types in the panel is done with the panel, not only with the field.
        let is_typing = is_in("Input") && !is_in("ViewSettings");
        let in_panel = self.panel.read(cx).focus.contains_focused(window, cx);
        if self.screens.is_item() {
            // It has the tab for itself, and Escape doesn't close a tab.
            return self.panel.read(cx).focus.clone().focus(window, cx);
        }
        let table = self.work_table(cx);
        if let Some(table) = table.as_ref().filter(|_| !is_typing && !in_panel)
            && !table.read(cx).selected(cx).is_empty()
        {
            return table.update(cx, |table, cx| table.clear_ticks(cx));
        }
        // The board under a plan keeps what is selected there.
        let has_board = self.screens.plan().is_none();
        let is_several = has_board && self.board_area.read(cx).selected().len() > 1;
        if is_several && !is_typing && !in_panel && !is_in("ViewSettings") {
            let has_panel = self.panel.read(cx).item().is_some();
            return self
                .board_area
                .update(cx, |area, cx| area.select_less(has_panel, cx));
        }
        // They stay open while someone works on the board.
        if self.insights.read(cx).focus.contains_focused(window, cx) {
            return self.toggle_insights(window, cx);
        }
        // It is in the page, so it goes before what is beside that.
        let page = self.read_page(window, cx).filter(|_| !in_panel);
        let database = page.and_then(|it| it.read(cx).database.clone());
        if database.is_some_and(|it| it.update(cx, |it, cx| it.close_open(window, cx))) {
            return;
        }
        if !is_typing && self.shows_side() {
            return self.close_side(window, cx);
        }
        if !is_typing && !is_in("ViewSettings") && self.panel.read(cx).item().is_some() {
            return self.close_panel(window, cx);
        }
        if !is_typing && close_formats(self, window, cx) {
            return;
        }
        if !is_typing
            && let Some(plan) = self.screens.plan()
            && plan.update(cx, |plan, cx| plan.close_card(cx))
        {
            return plan.read(cx).focus_now(cx).focus(window, cx);
        }
        // The board keeps its panel under another screen.
        let is_board = self.screens.is_board() || self.screens.is_backlog();
        let has_settings = is_board && self.board_area.read(cx).has_panel();
        if self.is_full && !is_typing && !has_settings {
            return self.full_screen(false, window, cx);
        }
        if let Some(table) = table {
            return match is_typing {
                true => table.focus_handle(cx).focus(window, cx),
                false => _ = table.update(cx, |table, cx| table.leave_cell(cx)),
            };
        }
        if let Some(plan) = self.screens.plan() {
            return plan.read(cx).focus_now(cx).focus(window, cx);
        }
        self.board_area.update(cx, |area, cx| match is_typing {
            true => area.leave_field(window, cx),
            false => area.close_top(window, cx),
        });
    }

    /// The timeline that is open.
    pub(crate) fn chart(&self, cx: &App) -> Option<Entity<Timeline>> {
        if let Some(plan) = self.screens.plan() {
            let plan = plan.read(cx);
            return plan.is_on_timeline().then(|| plan.chart().clone());
        }
        self.screens.list()?.read(cx).chart().cloned()
    }

    fn on_chart(
        &self,
        act: impl FnOnce(&mut Timeline, &mut Context<Timeline>),
        cx: &mut Context<Self>,
    ) {
        // The rows alone have no days.
        if let Some(chart) = self.chart(cx).filter(|it| !it.read(cx).is_hidden) {
            chart.update(cx, act);
        }
    }

    /// The table of the open screen, if it has one.
    pub(crate) fn work_table(&self, cx: &App) -> Option<Entity<WorkTable>> {
        if let Some(plan) = self.screens.plan() {
            let plan = plan.read(cx);
            return plan.is_on_timeline().then(|| plan.table().clone());
        }
        if let Some(list) = self.screens.list() {
            return Some(list.read(cx).table().clone());
        }
        Some(self.screens.all_work()?.read(cx).table().clone())
    }

    /// What someone did in a table that is the same on every screen.
    pub(crate) fn on_work_table(
        &mut self,
        event: &WorkTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkTableEvent::Opened(id) => self.open_item(*id, window, cx),
            // The panel goes along.
            WorkTableEvent::Moved(id) => {
                if self.panel.read(cx).item().is_some_and(|open| open != *id) {
                    self.open_here(*id, window, cx);
                }
            }
            _ => cx.notify(),
        }
    }

    /// The work item that a key is about: the one in the panel when the keyboard is there.
    pub(crate) fn selected_item(&self, window: &Window, cx: &App) -> Option<u64> {
        let panel = self.panel.read(cx);
        if panel.focus.contains_focused(window, cx) || self.screens.is_item() {
            return panel.item();
        }
        if self
            .screens
            .here
            .as_ref()
            .is_some_and(|it| it.screen == Screen::ForYou)
        {
            return self.screens.for_you()?.read(cx).current(window);
        }
        self.current(cx)
    }

    /// The work item that is chosen on the screen.
    fn current(&self, cx: &App) -> Option<u64> {
        if let Some(plan) = self.screens.plan() {
            return plan.read(cx).current(cx);
        }
        match self.work_table(cx) {
            Some(table) => table.read(cx).current(cx),
            None => match self.calendar(cx) {
                Some(calendar) => calendar.read(cx).current(),
                None if let Some(list) = self.screens.notifications() => list.read(cx).current(),
                None => self.board_area.read(cx).current(),
            },
        }
    }

    /// Everything that a key is about: what is selected, or the work item in the panel when the
    /// keyboard is there.
    pub(crate) fn selected_items(&self, window: &Window, cx: &App) -> Vec<u64> {
        let in_panel = self.panel.read(cx).focus.contains_focused(window, cx);
        let several = match in_panel || self.screens.is_item() {
            true => Vec::new(),
            false => self.several(cx),
        };
        match several.is_empty() {
            true => self.selected_item(window, cx).into_iter().collect(),
            false => several,
        }
    }

    /// What someone selected to change at once, in the order on screen: more than one card, or any
    /// row with a tick.
    pub(crate) fn several(&self, cx: &App) -> Vec<u64> {
        let area = self.board_area.read(cx);
        match self.work_table(cx) {
            Some(table) => table.read(cx).selected(cx),
            None if self.has_board(cx) && area.selected().len() > 1 => area.selected_in_order(),
            None => Vec::new(),
        }
    }

    /// Whether the keys for cards are about the board.
    fn has_board(&self, cx: &App) -> bool {
        self.calendar(cx).is_none()
            && self.screens.plan().is_none()
            && self.screens.notifications().is_none()
    }

    /// Does something with what is selected, however much that is.
    fn with_selected(
        &mut self,
        one: impl FnOnce(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        several: impl FnOnce(&mut Shell, Vec<u64>, &mut Window, &mut Context<Shell>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.selected_items(window, cx)[..] {
            [] => {}
            [item] => one(self, item, window, cx),
            ref items => several(self, items.to_vec(), window, cx),
        }
    }

    /// Moves the selected card to one end of its column.
    fn rank(&mut self, to: End, cx: &mut Context<Self>) {
        if let Some(table) = self.work_table(cx) {
            return table.update(cx, |table, cx| table.rank(to, cx));
        }
        if !self.has_board(cx) {
            return;
        }
        self.board_area.update(cx, |area, cx| {
            if area.selected().len() > 1 && area.page().is_some() {
                return area.rank_selected(to, cx);
            }
            if area.selected().len() > 1 {
                let text = "Select one card to move it to the top or bottom";
                return cx.emit(BoardEvent::Say(text.into()));
            }
            if let Some(item) = area.current() {
                area.rank(item, to, cx);
            }
        });
    }

    fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        // Nobody sees what is behind it.
        if self.screens.is_item() {
            return;
        }
        if self.step_row(step, false, window, cx) {
            return;
        }
        if let Some(calendar) = self.calendar(cx) {
            return calendar.update(cx, |calendar, cx| calendar.step(step, window, cx));
        }
        if let Some(plan) = self.screens.plan() {
            return plan.update(cx, |plan, cx| plan.step(step, window, cx));
        }
        if let Some(list) = self.screens.notifications() {
            list.update(cx, |list, cx| list.step(step, window, cx));
            // Reading comes with looking at it for a while, so going past one doesn't count.
            let item = list.read(cx).current();
            if let Some(item) = item.filter(|_| self.panel.read(cx).item().is_some()) {
                self.open_item(item, window, cx);
            }
            return;
        }
        if !self.has_board(cx) {
            return;
        }
        self.board_area
            .update(cx, |area, cx| area.step(step, window, cx));
        if self.panel.read(cx).item().is_some() {
            self.open_selected(window, cx);
        }
    }

    /// The same in a table. `false` when there is none.
    fn step_row(
        &mut self,
        step: Step,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(table) = self.work_table(cx) else {
            return false;
        };
        table.update(cx, |table, cx| match step {
            Step::Next => table.step(true, more, window, cx),
            Step::Previous => table.step(false, more, window, cx),
            Step::NextColumn | Step::PreviousColumn => {}
        });
        true
    }

    fn turn_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        match self.calendar(cx) {
            Some(calendar) => {
                calendar.update(cx, |calendar, cx| calendar.turn_page(forward, cx));
            }
            // Elsewhere these keys scroll.
            None => cx.propagate(),
        }
    }

    fn step_more(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.screens.is_item() || self.step_row(step, true, window, cx) || !self.has_board(cx) {
            return;
        }
        self.board_area
            .update(cx, |area, cx| area.step_more(step, window, cx));
    }

    /// Shows the selected card in the panel.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_on_calendar(window, cx) {
            return;
        }
        if let Some(list) = self.screens.notifications() {
            return list.update(cx, |list, cx| list.open_current(window, cx));
        }
        if let Some(item) = self.current(cx) {
            self.open_item(item, window, cx);
        }
    }

    /// Shows a work item in the panel, or with Ctrl held in a tab of its own.
    pub fn open_item(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        match self.asks_for_tab() {
            Some(how) => self.open_item_tab(item, None, how, window, cx),
            None => self.open_here(item, window, cx),
        }
    }

    /// Shows a work item in the panel. The keyboard stays on the board while that is there.
    pub(crate) fn open_here(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.id_now(item);
        if !self.open_card(item, window, cx) {
            self.show_in_panel(item, window, cx);
        }
    }

    pub(crate) fn show_in_panel(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.read(cx).item().is_none() {
            self.before_panel = window.focused(cx);
        }
        let from_side = self.put_side_away(window, cx);
        let insights = self.insights.read(cx).focus.clone();
        let from_insights = insights.contains_focused(window, cx);
        self.insights.update(cx, |it, _| it.forget_row());
        self.under_insights = None;
        self.panel.update(cx, |panel, cx| panel.open(item, cx));
        self.follow_plan(cx);
        self.tell_spaces(cx);
        // What had the keyboard in the insights is gone.
        if from_insights || from_side || self.panel_covers(window, cx) {
            self.panel.read(cx).focus.clone().focus(window, cx);
        }
    }

    /// Opens a work item, ready to write a comment on it.
    pub(crate) fn comment(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuses_in_plan(cx) {
            return;
        }
        // "Back" stays when it is open already.
        if self.panel.read(cx).item() != Some(item) {
            self.open_here(item, window, cx);
        }
        // It asks this one what kind of space it is in.
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            panel.update(cx, |panel, cx| panel.write_comment(window, cx));
        });
    }

    /// Opens a work item, ready to write to the agent that works on it.
    pub(crate) fn talk_to_agent(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.comment(item, window, cx);
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            panel.update(cx, |panel, cx| panel.talk_to_agent(window, cx));
        });
    }

    /// Opens a work item at one of its comments, and with `reply` also the field to answer it.
    pub(crate) fn open_comment(
        &mut self,
        item: u64,
        comment: &str,
        reply: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let part = Part::Comment(comment.into());
        if let Some(how) = self.asks_for_tab().filter(|_| !reply) {
            return self.open_item_tab(item, Some(part), how, window, cx);
        }
        if self.panel.read(cx).item() != Some(item) {
            self.open_here(item, window, cx);
        }
        self.panel
            .update(cx, |panel, cx| panel.go_to_part(part, cx));
        if reply {
            // It asks this one what kind of space it is in.
            let (panel, comment) = (self.panel.clone(), comment.to_string());
            window.defer(cx, move |window, cx| {
                panel.update(cx, |panel, cx| panel.reply_to(&comment, window, cx));
            });
        }
    }

    pub(crate) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screens.is_item() && self.screens.window.count() > 1 {
            return self.close_tab(self.screens.window.front(), window, cx);
        }
        self.panel.update(cx, |panel, cx| panel.close(cx));
        self.follow_plan(cx);
        if self.next_beside(window, cx) {
            return;
        }
        if let Some(plan) = self.screens.plan() {
            return plan.read(cx).focus_now(cx).focus(window, cx);
        }
        let from_insights = self.insights.read(cx).opened_one();
        let focus = match (self.work_table(cx), self.calendar(cx)) {
            (Some(table), _) => table.focus_handle(cx),
            (_, Some(calendar)) => calendar.focus_handle(cx),
            // They are in the place of the board again, or someone opened it from there.
            _ if self.shows_insights(window, cx)
                && (from_insights || self.widest_panel(window, cx).is_none()) =>
            {
                self.insights.read(cx).back_to_row()
            }
            _ if let Some(list) = self.screens.notifications() => list.focus_handle(cx),
            _ if self.screens.is_board() => self.board_area.read(cx).focus.clone(),
            // Only when it is still there.
            _ => {
                let before = self.before_panel.take();
                let before = before.filter(|it| self.focus.contains(it, window));
                before.unwrap_or_else(|| self.focus.clone())
            }
        };
        focus.focus(window, cx);
    }

    /// Whether there are insights about the open screen.
    fn can_have_insights(&self, cx: &App) -> bool {
        (self.screens.is_board() || self.screens.is_backlog())
            && self.current_board().is_some()
            && self.board_area.read(cx).can_have_insights()
    }

    /// Whether the insights are on the screen. Without room next to the board, only someone who
    /// asks for them gets them in its place.
    fn shows_insights(&self, window: &Window, cx: &App) -> bool {
        self.wants_insights
            && self.can_have_insights(cx)
            && self.panel.read(cx).item().is_none()
            && (self.asked_for_insights || self.widest_panel(window, cx).is_some())
    }

    /// Opens the insights instead of the work item that is open, or closes them. A work item that
    /// opens later is over them.
    pub(crate) fn toggle_insights(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_have_insights(cx) {
            return;
        }
        let on = !self.shows_insights(window, cx);
        let gone = match on {
            true => self.panel.read(cx).focus.clone(),
            false => self.insights.read(cx).focus.clone(),
        };
        let had_keyboard = gone.contains_focused(window, cx);
        (self.wants_insights, self.asked_for_insights) = (on, on);
        self.set(INSIGHTS, &on.to_string(), cx);
        // Closed and not only hidden, or a pasted file would go to something nobody sees.
        if on {
            self.under_insights = self.panel.update(cx, |panel, cx| panel.put_away(cx));
        } else if let Some(kept) = self.under_insights.take() {
            let panel = self.panel.clone();
            let id_now = |item| self.item(item).map(|_| self.id_now(item));
            panel.update(cx, |panel, cx| panel.take_back(kept, id_now, cx));
        }
        // It can be back in the place of the board.
        if self.panel_covers(window, cx) {
            return self.panel.read(cx).focus.clone().focus(window, cx);
        }
        // In the place of the board, its button is gone too.
        if on && self.widest_panel(window, cx).is_none() {
            self.insights.read(cx).focus.clone().focus(window, cx);
        } else if had_keyboard {
            self.board_area.read(cx).focus.clone().focus(window, cx);
        }
    }

    /// Insights in the place of the board would hide the screen that someone goes to.
    pub(crate) fn uncover(&mut self, to: &Screen, window: &mut Window, cx: &mut Context<Self>) {
        let insights = self.insights.read(cx).focus.clone();
        let asked = mem::take(&mut self.asked_for_insights);
        if asked && insights.contains_focused(window, cx) {
            self.focus_of(to, cx).focus(window, cx);
        }
    }

    /// Where the keyboard goes on this screen.
    pub(crate) fn focus_of(&self, screen: &Screen, cx: &App) -> FocusHandle {
        match screen {
            Screen::Board(_) | Screen::Backlog(_) => self.board_area.read(cx).focus.clone(),
            _ => self.focus.clone(),
        }
    }

    /// Whether the panel is in the place of the board.
    pub(crate) fn panel_covers(&self, window: &Window, cx: &App) -> bool {
        let panel = self.panel.read(cx);
        self.panel.read(cx).item().is_some()
            && (panel.is_full()
                || self.screens.is_item()
                || self.widest_panel(window, cx).is_none())
    }

    pub(crate) fn sidebar_width(&self, cx: &App) -> Pixels {
        match self.widths.read(cx).sizes().first() {
            _ if !self.shows_sidebar() => px(0.),
            Some(width) => *width,
            None => px(260.),
        }
    }

    /// How wide the panel can be with a column of the board next to it, if there is room for both.
    pub(crate) fn widest_panel(&self, window: &Window, cx: &App) -> Option<Pixels> {
        const BOARD: Pixels = px(280.);
        // Beside a plan, it wouldn't be clear which changes go to Jira.
        if self.screens.plan().is_some() {
            return None;
        }
        let window = window.viewport_size().width;
        let beside = self.board_area.read(cx).beside();
        let left = window - self.sidebar_width(cx) - beside - BOARD;
        (window >= SMALL_WINDOW && left >= NARROWEST).then(|| left.min(WIDEST))
    }

    /// The places in `rows` that the keyboard goes to.
    fn board_rows(&self) -> Vec<usize> {
        let rows = self.rows.iter().enumerate();
        let boards = rows.filter(|(_, row)| !matches!(row, Row::Section(_) | Row::Gap));
        boards.map(|(at, _)| at).collect()
    }

    /// The section and id of the board or filter in this row, or [`ENTRY`] and the name of the
    /// entry.
    fn board_in(&self, row: usize) -> Option<(&'static str, String)> {
        match self.rows.get(row)? {
            Row::Entry(at) => Some((ENTRY, self.screens.entries()[*at].name.into())),
            Row::Board { section, index } => Some((section, self.boards[*index].id.clone())),
            Row::Filter(index) => Some((FILTER, self.filters[*index].id.clone())),
            Row::Dashboard(at) => Some((DASHBOARD, self.starred_dashboards[*at].0.clone())),
            Row::Space { id, .. } => Some((SPACE, id.clone())),
            Row::Section(_) | Row::Gap => None,
        }
    }

    /// Whether the open filter or dashboard has a row. Then that one is chosen, and not "All work"
    /// or "Dashboards" too.
    fn has_open_below(&self, cx: &App) -> bool {
        let is_open = |row: &Row| match row {
            Row::Filter(at) => self.is_filter_open(&self.filters[*at].id, cx),
            Row::Dashboard(at) => self.is_dashboard_open(&self.starred_dashboards[*at].0),
            _ => false,
        };
        self.rows.iter().any(is_open)
    }

    fn is_dashboard_open(&self, id: &str) -> bool {
        self.screens.dashboard() == Some(id)
    }

    /// Whether the open screen is one of the space itself, or of a board that is folded away.
    fn is_space_open(&self, id: &str) -> bool {
        let has_no_row = self.current_board().is_none() || self.is_folded(id);
        if !id.is_empty() {
            return has_no_row && self.current_space() == Some(id);
        }
        // "Other boards" has those of the spaces without a row.
        let current = self.current_space();
        let is_here = |row: &Row| matches!(row, Row::Space { id, .. } if Some(&**id) == current);
        has_no_row && self.current_board().is_some() && !self.rows.iter().any(is_here)
    }

    /// The row that the keyboard is on. At first that is the open board.
    fn cursor_row(&self, cx: &App) -> Option<usize> {
        let boards = self.board_rows();
        let find = |is_it: &dyn Fn(&str, &str) -> bool| {
            let mut boards = boards.iter().copied();
            boards.find(|row| {
                let board = self.board_in(*row);
                board.is_some_and(|(section, id)| is_it(section, &id))
            })
        };
        let cursor = self.cursor.as_ref();
        let cursor = cursor.and_then(|(at, it)| find(&|section, id| section == *at && id == it));
        let entry = self.screens.entry().map(|it| it.name);
        let open = || {
            find(&|section, id| match section {
                ENTRY => entry == Some(id) && !self.has_open_below(cx),
                FILTER => self.is_filter_open(id, cx),
                DASHBOARD => self.is_dashboard_open(id),
                SPACE => self.is_space_open(id),
                _ => self.current_board() == Some(id),
            })
        };
        cursor.or_else(open).or_else(|| boards.first().copied())
    }

    pub(crate) fn sidebar_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    /// After going to the other side.
    pub(crate) fn show_other_sidebar(&mut self, offset: Point<Pixels>) {
        self.rows = self.make_rows();
        self.cursor = None;
        self.scroll.set_offset(offset);
    }

    fn scroll_to_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row(cx) else {
            return;
        };
        self.cursor = self.board_in(row);
        // With the first board its headings come into view too.
        let is_first = self.board_rows().first() == Some(&row);
        let row = if is_first { 0 } else { row };
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Moves the keyboard in the list of boards. `to` gets the place it has among the boards, and
    /// the last place.
    fn move_cursor(&mut self, to: fn(usize, usize) -> usize, cx: &mut Context<Self>) {
        let boards = self.board_rows();
        let row = self.cursor_row(cx);
        let Some(at) = boards.iter().position(|it| Some(*it) == row) else {
            return;
        };
        self.cursor = self.board_in(boards[to(at, boards.len() - 1)]);
        self.scroll_to_cursor(cx);
    }

    /// Does something with the board that the keyboard is on.
    fn with_cursor(
        &mut self,
        act: impl FnOnce(&mut Self, (&str, &str), &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.cursor_row(cx) else {
            return;
        };
        let Some((section, id)) = self.board_in(row) else {
            return;
        };
        self.cursor = Some((section, id.clone()));
        self.keep_in_place(section, &id, |this| act(this, (section, &id), cx));
        let boards = self.board_rows();
        let is_there = |it: &usize| self.board_in(*it) == self.cursor;
        if !boards.iter().any(is_there) {
            // A star less took its row away. The next one is in that place now.
            let next = boards.iter().find(|it| **it >= row).or(boards.last());
            self.cursor = next.and_then(|row| self.board_in(*row));
        }
        self.scroll_to_cursor(cx);
    }

    /// Opens what the keyboard is on in the sidebar.
    fn open_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.cursor_row(cx).and_then(|row| self.rows.get(row));
        match row {
            Some(Row::Entry(at)) => {
                self.go(self.screen_of(&self.screens.entries()[*at]), window, cx)
            }
            Some(Row::Filter(at)) => self.open_filter(&self.filters[*at].id.clone(), window, cx),
            Some(Row::Dashboard(at)) => {
                let id = self.starred_dashboards[*at].0.clone();
                self.go(Screen::Dashboard(id), window, cx);
            }
            Some(Row::Space { id, .. }) => {
                let id = id.clone();
                self.press_space(&id, window, cx);
            }
            _ => self.with_cursor(|this, (_, id), cx| this.open_board(id, window, cx), cx),
        }
    }

    /// Opens a space. "Other boards" is none, so that folds.
    fn press_space(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id.is_empty() {
            true => self.fold_in_place(id, !self.is_folded(id), cx),
            false => self.open_any_space(id, window, cx),
        }
    }

    fn fold_in_place(&mut self, space: &str, is_folded: bool, cx: &mut Context<Self>) {
        self.keep_in_place(SPACE, space, |this| this.fold(space, is_folded, cx));
    }

    /// Hides or shows the boards of the space that the keyboard is on. From a board, the way to
    /// hide it goes to its space first.
    fn fold_row(&mut self, is_folded: bool, cx: &mut Context<Self>) {
        let Some(at) = self.cursor_row(cx) else {
            return;
        };
        match &self.rows[at] {
            Row::Space {
                id,
                is_folded: Some(_),
                ..
            } => {
                let id = id.clone();
                self.cursor = Some((SPACE, id.clone()));
                self.fold_in_place(&id, is_folded, cx);
            }
            Row::Board {
                section: "spaces", ..
            } if is_folded => {
                let above = self.rows[..at].iter();
                let is_space = |row: &&Row| matches!(row, Row::Space { .. });
                if let Some(Row::Space { id, .. }) = above.rev().find(is_space) {
                    self.cursor = Some((SPACE, id.clone()));
                }
            }
            _ => return,
        }
        self.scroll_to_cursor(cx);
    }

    /// Whether a board has a star.
    pub(crate) fn has_star(&self, board: &str) -> bool {
        self.starred.iter().any(|id| id == board)
    }

    pub(crate) fn board(&self, id: &str) -> Option<&Board> {
        self.boards.iter().find(|board| board.id == id)
    }

    /// The first board of a space that Jirst can show.
    pub(crate) fn first_board_of(&self, space: &str) -> Option<String> {
        let mut boards = self.boards.iter().filter(|it| it.is_software);
        let board = boards.find(|it| it.space_id.as_deref() == Some(space))?;
        Some(board.id.clone())
    }

    /// A space that is in the local copy.
    pub(crate) fn space(&self, id: &str) -> Option<&Reference> {
        let mut spaces = self.spaces.iter();
        spaces.find(|space| space.id == id && self.is_copied(id))
    }

    /// Reads spaces and boards from the local copy.
    fn load(&mut self) {
        if let Err(error) = self.try_load() {
            self.status = Status::CopyFailed {
                reason: error.to_string(),
            };
        }
    }

    /// Reads the lists again, for everything that shows them.
    pub(crate) fn lists_changed(&mut self, cx: &mut Context<Self>) {
        agents::load(&self.copy, cx);
        let had_screen = self.screens.here.is_some();
        let side = self.screens.side();
        let docs = match self.screens.here.as_ref().map(|it| &it.screen) {
            Some(Screen::Docs { space, board, .. }) => Some((space.clone(), board.clone())),
            _ => None,
        };
        self.load();
        if !self.has_confluence() {
            self.screens.window.leave_confluence();
            if side == Side::Confluence {
                self.leave_confluence(cx);
            }
        }
        if let Some(docs) = docs.filter(|_| !self.has_confluence()) {
            self.leave_docs(docs, cx);
        }
        if had_screen && self.screens.here.is_none() {
            // It is deleted. Nothing is left to fill the window, or to show a card of.
            self.is_full = false;
            self.board_area.update(cx, |area, _| area.is_full = false);
            self.panel.update(cx, |panel, cx| panel.close(cx));
        }
        self.filters_changed(cx);
        self.show_board(cx);
        cx.notify();
    }

    /// Takes away what is only here about a board that is deleted.
    pub(crate) fn forget_board(&mut self, id: &str, cx: &mut Context<Self>) {
        for list in [&mut self.starred, &mut self.recent, &mut self.shown_recent] {
            list.retain(|it| it != id);
        }
        self.save(STARRED, cx);
        self.save(RECENT, cx);
        self.lists_changed(cx);
        // Last, because the screens of the board save how they look.
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // Without it, some settings that nobody uses stay.
            let _ = store.forget_board(id);
        }
    }

    fn try_load(&mut self) -> Result<(), StoreError> {
        let copy = self.copy.clone();
        let store = copy.store.borrow();
        let Some(store) = store.as_ref() else {
            return Ok(());
        };
        self.read_has_confluence(store)?;
        self.chosen_spaces = chosen_spaces(store)?;
        self.spaces = store.references(RefKind::Space)?;
        let boards = store.references(RefKind::Board)?;
        let types: HashMap<&str, &str> = self
            .spaces
            .iter()
            .filter_map(|space| Some((&*space.id, space.json["projectTypeKey"].as_str()?)))
            .collect();
        self.boards = boards
            .into_iter()
            .map(|board| {
                let location = &board.json["location"];
                let space_id = location["projectId"].as_u64().map(|id| id.to_string());
                let space_type = location["projectTypeKey"].as_str().or_else(|| {
                    let space_id = space_id.as_deref()?;
                    types.get(space_id).copied()
                });
                let here = space_id.as_deref();
                let is_here = here.is_some_and(|id| types.contains_key(id) && self.is_copied(id));
                Board {
                    is_business: is_here && space_type == Some("business"),
                    // Boards outside a space are always software boards.
                    is_software: space_type.is_none_or(|kind| kind == "software"),
                    is_team: board.json["type"] == "simple",
                    id: board.id,
                    name: board.name.into(),
                    space_id,
                }
            })
            .collect();
        let here = self.screens.here.as_ref();
        if here.is_some_and(|here| !self.is_there(here)) {
            let here = self.screens.here.take();
            // A work item in its own tab doesn't need the screen behind it.
            let here = here.filter(|it| it.item.is_some());
            self.screens.here = here.map(|it| self.or_all_work(it));
        }
        self.filters = self.copy.filters();
        self.read_stars();
        Ok(())
    }

    pub(crate) fn make_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let is_jira = self.screens.side() == Side::Jira;
        for (name, _) in self.parts().into_iter().filter(|(_, is_shown)| *is_shown) {
            match &*name {
                // Confluence has screens with these names.
                _ if !is_jira => {
                    let mut entries = self.screens.entries().iter();
                    rows.extend(entries.position(|it| it.name == name).map(Row::Entry));
                }
                sidebar::STARRED => {
                    let mut starred = self.places_of(&self.starred);
                    starred.sort();
                    add_boards(&mut rows, sidebar::STARRED, "starred", starred);
                }
                sidebar::RECENT => {
                    let recent = self.places_of(&self.shown_recent);
                    add_boards(&mut rows, sidebar::RECENT, "recent", recent);
                }
                sidebar::SPACES => self.add_spaces(&mut rows),
                _ => {
                    let mut entries = self.screens.entries().iter();
                    if let Some(at) = entries.position(|it| it.name == name) {
                        self.add_entry(&mut rows, at);
                    }
                }
            }
        }
        rows
    }

    /// The places of these boards in `boards`, without those that are gone.
    fn places_of(&self, ids: &[String]) -> Vec<usize> {
        let boards = self.boards.iter().enumerate();
        let places: HashMap<&str, usize> = boards.map(|(at, it)| (&*it.id, at)).collect();
        let places = ids.iter().filter_map(|id| places.get(&**id).copied());
        places.collect()
    }

    /// A screen, with what has a star in it below.
    fn add_entry(&self, rows: &mut Vec<Row>, at: usize) {
        let is_after_section = rows.last().is_some_and(|row| {
            matches!(row, Row::Section(_) | Row::Board { .. } | Row::Space { .. })
        });
        if is_after_section {
            rows.push(Row::Gap);
        }
        rows.push(Row::Entry(at));
        match (self.screens.entries()[at].screen)() {
            Screen::Filters => {
                let filters = self.filters.iter().enumerate();
                let starred = filters.filter(|(_, it)| it.json["favourite"] == true);
                rows.extend(starred.map(|(at, _)| Row::Filter(at)));
            }
            Screen::Dashboards => {
                rows.extend((0..self.starred_dashboards.len()).map(Row::Dashboard));
            }
            _ => {}
        }
    }

    /// The spaces with their boards, the starred ones first.
    fn add_spaces(&self, rows: &mut Vec<Row>) {
        let mut per_space: HashMap<Option<&str>, Vec<Row>> = HashMap::new();
        let known: HashSet<&str> = self.spaces.iter().map(|space| &*space.id).collect();
        for (index, board) in self.boards.iter().enumerate() {
            let space = board.space_id.as_deref().filter(|id| known.contains(id));
            let row = Row::Board {
                section: "spaces",
                index,
            };
            per_space.entry(space).or_default().push(row);
        }
        rows.push(Row::Section(sidebar::SPACES));
        let mut add = |space: Row, id: &str, boards: Vec<Row>| {
            rows.push(space);
            if !self.is_folded(id) {
                rows.extend(boards);
            }
        };
        let folded = |id: &str, boards: &[Row]| (!boards.is_empty()).then(|| self.is_folded(id));
        let mut spaces: Vec<&Reference> = self.copied_spaces().collect();
        // The others keep their order.
        spaces.sort_by_key(|it| !self.starred_spaces.contains(&it.id));
        for space in spaces {
            let boards = per_space.remove(&Some(&*space.id)).unwrap_or_default();
            let row = Row::Space {
                id: space.id.clone(),
                name: space.name.clone().into(),
                icon: Some(SpaceIcon {
                    name: space.name.clone().into(),
                    address: address_of(&space.json).map(Into::into),
                }),
                takes_boards: space.json["projectTypeKey"] == "software",
                is_folded: folded(&space.id, &boards),
            };
            add(row, &space.id, boards);
        }
        if let Some(others) = per_space.remove(&None) {
            let row = Row::Space {
                id: String::new(),
                name: "Other boards".into(),
                icon: None,
                takes_boards: false,
                is_folded: folded("", &others),
            };
            add(row, "", others);
        }
    }

    fn on_sync(&mut self, event: SyncEvent, cx: &mut Context<Self>) {
        if let SyncEvent::Wiki(event) = event {
            return self.on_wiki(event, cx);
        }
        let is_news = !matches!(event, SyncEvent::Progress { .. });
        self.take_in(event, cx);
        if is_news {
            self.read_releasing(cx);
        }
        if let Some(palette) = self.palette().filter(|_| is_news).cloned() {
            let places = self.places(cx);
            palette.update(cx, |palette, cx| palette.news(places, cx));
        }
    }

    fn take_in(&mut self, event: SyncEvent, cx: &mut Context<Self>) {
        if let SyncEvent::ReferencesChanged = event {
            self.forget_versions();
        }
        let of_board = match &event {
            SyncEvent::BoardChanged { id } => Some((id, None)),
            SyncEvent::BoardFailed { id, reason } => Some((id, Some(&**reason))),
            _ => None,
        };
        if let Some((id, failed)) = of_board {
            for list in self.screens.lists() {
                list.update(cx, |list, cx| list.board_news(id, failed, cx));
            }
            for plan in self.screens.plans() {
                plan.update(cx, |plan, cx| plan.board_news(id, failed, cx));
            }
        }
        self.board_area
            .update(cx, |area, cx| area.on_sync(&event, cx));
        self.panel.update(cx, |panel, cx| panel.on_sync(&event, cx));
        self.tell_dashboards(&event, cx);
        let was_synced = matches!(self.status, Status::Synced { .. });
        let was_offline = self.is_offline();
        self.status = match event {
            SyncEvent::ReferencesChanged => {
                self.lists_changed(cx);
                return self.refresh_status(cx);
            }
            // It has no event of its own when an edit goes on.
            SyncEvent::WorkItemsChanged { .. } => {
                Avatars::news(cx);
                for page in self.shown_pages().into_iter().flatten() {
                    page.update(cx, |page, cx| page.forget_titles(cx));
                }
                // Those of a work item that is gone went too.
                self.notices_changed(cx);
                return self.read_edits(cx);
            }
            SyncEvent::Created { was, id, key } => return self.is_real(was, id, key, cx),
            SyncEvent::Uploading { edit, percent } => return self.is_uploading(edit, percent, cx),
            SyncEvent::Notices { new, is_first } => return self.take_notices(&new, is_first, cx),
            SyncEvent::NoteShows { key } => return self.say_note_shows(&key, cx),
            // It says when this person worked on something.
            SyncEvent::HistoryChanged { .. } => return self.tell_for_you(cx),
            // The board area shows the first, and `on_wiki` gets the other.
            SyncEvent::BoardFailed { .. } | SyncEvent::Wiki(_) => return,
            // A dialog can have made a waiting change old.
            SyncEvent::DashboardChanged { id } => {
                // One dashboard with an id has other gadgets, and the same name and star.
                if id.is_none() {
                    let before = self.starred_dashboards.clone();
                    self.read_stars();
                    if self.starred_dashboards != before {
                        cx.notify();
                    }
                }
                self.read_waiting(cx);
                return;
            }
            // A tab can depend on the settings.
            SyncEvent::BoardChanged { .. } => {
                self.read_tabs();
                return cx.notify();
            }
            SyncEvent::ChooseSpaces => return cx.emit(ShellEvent::ChooseSpaces),
            SyncEvent::Progress { done, total } => Status::Copying { done, total },
            SyncEvent::PreparingSearch => Status::PreparingSearch,
            // Sync does it before it connects.
            SyncEvent::SearchReady => {
                // Comments of an older copy were looked at too.
                self.tell_for_you(cx);
                Status::Starting
            }
            SyncEvent::Synced { at } => {
                self.synced_at = Some(at);
                // Such as after someone discarded one that the others waited for.
                self.link_made_items(cx);
                Status::Synced { at }
            }
            SyncEvent::Waiting { until } => Status::Waiting { until },
            SyncEvent::Offline => Status::Offline,
            SyncEvent::SignInNeeded => Status::SignInNeeded,
            SyncEvent::Failed { reason } => Status::Failed { reason },
        };
        self.refresh_status(cx);
        // Sync can fail for a reason that these don't have.
        let is_back = was_offline && !self.is_offline();
        if is_back || !was_synced && matches!(self.status, Status::Synced { .. }) {
            self.send_waiting_now(cx);
        }
    }

    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let text = self
            .status
            .text(Utc::now(), self.synced_at.or(self.copied_at));
        if self.refresh_pending() || text != self.status_text {
            self.status_text = text;
            cx.notify();
        }
    }

    fn row(&self, row: Row, has_cursor: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let line = h_flex().w_full().h(row.height()).px_2();
        match row {
            Row::Entry(at) => {
                let entry = &self.screens.entries()[at];
                let is_open = self.screens.entry().is_some_and(|it| it.name == entry.name);
                let is_open = is_open && !self.has_open_below(cx);
                let open = Button::new(SharedString::from(format!("entry-{}", entry.name)))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .tab_stop(false)
                    .accessibility_label(entry.name)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Icon::new(entry.icon).small())
                            .child(entry.name),
                    )
                    .on_open(cx.listener(move |this, _, window, cx| {
                        let entry = &this.screens.entries()[at];
                        this.point_at(ENTRY, entry.name, window, cx);
                        this.go(this.screen_of(entry), window, cx);
                    }));
                line.id(SharedString::from(format!("row-{ENTRY}-{}", entry.name)))
                    .role(Role::ListBoxOption)
                    .aria_label(entry.name)
                    .aria_selected(is_open)
                    .when(has_cursor, |line| line.aria_active_descendant())
                    .child(
                        div()
                            .w_full()
                            .rounded(cx.theme().radius)
                            .when(has_cursor, |row| {
                                row.shadow(vec![ring(roles.accent_text, 2.)])
                                    .bg(roles.chrome)
                            })
                            .child(chosen(open, is_open, cx)),
                    )
                    .test_support()
                    .into_any_element()
            }
            Row::Filter(at) => {
                let filter = &self.filters[at];
                let star = filters::star("star-filter", filter, self.is_offline(), cx);
                let (id, name) = (filter.id.clone(), SharedString::from(filter.name.clone()));
                let is_open = self.is_filter_open(&id, cx);
                let what = (FILTER, "filter", id, name);
                self.below_entry(line, what, star, is_open, has_cursor, cx)
            }
            Row::Dashboard(at) => {
                let (id, name) = self.starred_dashboards[at].clone();
                let star_id = format!("star-dashboard-{id}").into();
                let star = star(star_id, "dashboard", &name, true, cx);
                let is_open = self.is_dashboard_open(&id);
                let what = (DASHBOARD, "dashboard", id, name);
                self.below_entry(line, what, star, is_open, has_cursor, cx)
            }
            Row::Gap => line.into_any_element(),
            Row::Section(name) => line
                .items_end()
                .pb_1()
                .px_4()
                .child(section(name, cx))
                .into_any_element(),
            Row::Space {
                id,
                name,
                icon,
                takes_boards,
                is_folded,
            } => {
                let is_open = self.is_space_open(&id);
                let is_starred = self.starred_spaces.contains(&id);
                let is_space = !id.is_empty();
                let (to_open, to_fold, to_star) = (id.clone(), id.clone(), id.clone());
                let fold = is_folded.map(|is_folded| {
                    let (icon, label) = match is_folded {
                        true => (IconName::ChevronRight, "Show boards"),
                        false => (IconName::ChevronDown, "Hide boards"),
                    };
                    Button::new(SharedString::from(format!("hide-boards-{id}")))
                        .ghost()
                        .small()
                        .w(FOLD)
                        .px_0()
                        .icon(Icon::new(icon).xsmall().text_color(roles.text_muted))
                        .tab_stop(false)
                        .tooltip(label)
                        .accessibility_label(format!("{label}: {name}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.point_at(SPACE, &to_fold, window, cx);
                            this.fold_in_place(&to_fold, !is_folded, cx);
                        }))
                });
                let open = Button::new(SharedString::from(format!("sidebar-space-{id}")))
                    .ghost()
                    .small()
                    .px_1()
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .tab_stop(false)
                    .accessibility_label(name.clone())
                    .when(name.len() >= LONG_NAME, |open| open.tooltip(name.clone()))
                    .child(
                        h_flex().w_full().gap_2().children(icon).child(
                            div()
                                .min_w_0()
                                .truncate()
                                .line_height(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        ),
                    )
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        this.point_at(SPACE, &to_open, window, cx);
                        if click.click_count() == 1 {
                            this.press_space(&to_open, window, cx);
                        }
                    }));
                let star = is_space.then(|| {
                    let star_id = format!("star-space-{id}").into();
                    star(star_id, "space", &name, is_starred, cx)
                        .tab_stop(false)
                        .on_open(cx.listener(move |this, click: &ClickEvent, window, cx| {
                            this.point_at(SPACE, &to_star, window, cx);
                            if click.click_count() == 1 {
                                this.keep_in_place(SPACE, &to_star, |this| {
                                    this.star_space(&to_star, cx);
                                });
                            }
                        }))
                });
                let label = match is_starred {
                    true => format!("{name}, starred"),
                    false => name.to_string(),
                };
                let create = takes_boards.then(|| self.new_board_button(id.clone(), &name, cx));
                line.id(SharedString::from(format!("row-{SPACE}-{id}")))
                    .role(Role::ListBoxOption)
                    .aria_label(label)
                    .aria_selected(is_open)
                    .when_some(is_folded, |line, is_folded| line.aria_expanded(!is_folded))
                    .when(has_cursor, |line| line.aria_active_descendant())
                    .items_end()
                    .pb_0p5()
                    .pl_1()
                    .group("space-row")
                    .child(
                        h_flex()
                            .w_full()
                            .rounded(cx.theme().radius)
                            .when(has_cursor, |row| {
                                row.shadow(vec![ring(roles.accent_text, 2.)])
                                    .bg(roles.chrome)
                            })
                            .child(div().w(FOLD).flex_shrink_0().children(fold))
                            .child(chosen(open, is_open, cx))
                            .children(create)
                            .children(star),
                    )
                    .test_support()
                    .into_any_element()
            }
            Row::Board { section, index } => {
                let board = &self.boards[index];
                let id = &board.id;
                let has_space = board.space_id.as_ref();
                let has_space = has_space.is_some_and(|id| self.space(id).is_some());
                let starred = self.starred.contains(id);
                let (to_open, to_star) = (id.clone(), id.clone());
                let row_id = SharedString::from(format!("row-{section}-{id}"));
                let is_open = self.current_board() == Some(id);
                let open = Button::new(SharedString::from(format!("board-{section}-{id}")))
                    .ghost()
                    .small()
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .tab_stop(false)
                    .accessibility_label(board.name.clone())
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .line_height(px(20.))
                                    .child(board.name.clone()),
                            )
                            .when(board.is_in_browser(), |name| {
                                name.child(Icon::new(IconName::ExternalLink).xsmall())
                            }),
                    )
                    .map(|open| match board.is_in_browser() {
                        false if board.name.len() < LONG_NAME => open,
                        false => open.tooltip(board.name.clone()),
                        true => open.tooltip(format!("{}, opens in the browser", board.name)),
                    })
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        this.point_at(section, &to_open, window, cx);
                        // The second click of a double-click belongs to the first.
                        if click.click_count() == 1 {
                            this.keep_in_place(section, &to_open, |this| {
                                this.open_board(&to_open, window, cx)
                            });
                        }
                    }));
                let star_id = format!("star-{section}-{id}").into();
                let star = star(star_id, "board", &board.name, starred, cx)
                    .tab_stop(false)
                    .on_open(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        this.point_at(section, &to_star, window, cx);
                        if click.click_count() == 1 {
                            this.keep_in_place(section, &to_star, |this| this.star(&to_star, cx));
                        }
                    }));
                let mut label = board.name.to_string();
                if starred {
                    label += ", starred";
                }
                if board.is_in_browser() {
                    label += ", opens in the browser";
                }
                line.id(row_id)
                    .role(Role::ListBoxOption)
                    .aria_label(label)
                    .aria_selected(is_open)
                    .when(has_cursor, |line| line.aria_active_descendant())
                    // Below the name of the space, which has a picture. "Other boards" has none.
                    .when(section == "spaces", |line| match has_space {
                        true => line.pl(FOLD + px(28.)),
                        false => line.pl(FOLD + px(8.)),
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .rounded(cx.theme().radius)
                            .when(has_cursor, |row| {
                                row.shadow(vec![ring(roles.accent_text, 2.)])
                                    .bg(roles.chrome)
                            })
                            .child(chosen(open, is_open, cx))
                            .child(star),
                    )
                    .test_support()
                    .into_any_element()
            }
        }
    }

    /// A starred filter or dashboard, below the name of their screen.
    fn below_entry(
        &self,
        line: Div,
        (section, what, id, name): (&'static str, &'static str, String, SharedString),
        star: Button,
        is_open: bool,
        has_cursor: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let (to_open, to_star) = (id.clone(), id.clone());
        let open = Button::new(SharedString::from(format!("sidebar-{what}-{id}")))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .justify_start()
            .tab_stop(false)
            .accessibility_label(name.clone())
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .line_height(px(20.))
                    .child(name.clone()),
            )
            .when(name.len() >= LONG_NAME, |open| open.tooltip(name.clone()))
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.point_at(section, &to_open, window, cx);
                if click.click_count() == 1 {
                    match section {
                        FILTER => this.open_filter(&to_open, window, cx),
                        _ => this.go(Screen::Dashboard(to_open.clone()), window, cx),
                    }
                }
            }));
        let star = star.tab_stop(false).on_open(cx.listener(
            move |this, click: &ClickEvent, window, cx| {
                this.point_at(section, &to_star, window, cx);
                if click.click_count() == 1 {
                    this.keep_in_place(section, &to_star, |this| {
                        this.star_row(section, &to_star, cx);
                    });
                }
            },
        ));
        let kind = match section {
            FILTER => "Filter",
            _ => "Dashboard",
        };
        line.id(SharedString::from(format!("row-{section}-{id}")))
            .role(Role::ListBoxOption)
            .aria_label(format!("{kind} {name}, starred"))
            .aria_selected(is_open)
            .when(has_cursor, |line| line.aria_active_descendant())
            // Below the name of the screen, which has an icon.
            .pl(px(30.))
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .rounded(cx.theme().radius)
                    .when(has_cursor, |row| {
                        row.shadow(vec![ring(roles.accent_text, 2.)])
                            .bg(roles.chrome)
                    })
                    .child(chosen(open, is_open, cx))
                    .child(star),
            )
            .test_support()
            .into_any_element()
    }

    /// Gives what is in a row a star, or takes it away.
    fn star_row(&mut self, section: &str, id: &str, cx: &mut Context<Self>) {
        match section {
            FILTER => self.star_filter(id, cx),
            // Only starred ones have a row.
            DASHBOARD => self.star_dashboard(id, false, cx),
            SPACE => self.star_space(id, cx),
            _ => self.star(id, cx),
        }
    }

    /// Shows only under the pointer, because most of the time it is in the way. The palette has it
    /// for who uses the keyboard.
    fn new_board_button(
        &self,
        space: String,
        name: &SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_offline = self.is_offline();
        let create = Button::new(SharedString::from(format!("create-board-{space}")))
            .ghost()
            .small()
            .icon(IconName::Plus)
            .tab_stop(false)
            .disabled(is_offline)
            .tooltip(if is_offline { OFFLINE } else { "Create board" })
            .accessibility_label(format!("Create board in {name}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.create_board(create_board::Start::Space(space.clone()), window, cx);
            }));
        unseen(div().flex_shrink_0().child(create)).group_hover("space-row", seen)
    }

    /// After a click the keys go on from there.
    fn point_at(
        &mut self,
        section: &'static str,
        board_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some((section, board_id.into()));
        self.list_focus.focus(window, cx);
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let shell = cx.weak_entity();
        let name = SharedString::from(self.session.account.display_name.clone());
        let me = self.session.account.account_id.clone();
        let can_sync = self.can_sync();
        let has_profile = self.has_confluence();
        let account = Button::new("account")
            .track_focus(&self.account_focus)
            .ghost()
            .w_full()
            .px_2()
            .accessibility_label(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(person(Some(name.clone()), cx).of(Some(me)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .line_height(px(20.))
                            .child(name.clone()),
                    )
                    .child(Icon::new(IconName::ChevronDown).xsmall().flex_shrink_0()),
            )
            .hint(if_long(&name))
            .dropdown_menu(move |menu, _, _| {
                let (this, that, news) = (shell.clone(), shell.clone(), shell.clone());
                let about = shell.clone();
                let profile = has_profile.then(|| shell.clone());
                let (settings, arrange, shell) = (shell.clone(), shell.clone(), shell.clone());
                let sync_now = PopupMenuItem::new("Sync now").disabled(!can_sync);
                menu.item(sync_now.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.sync_now(cx));
                }))
                .when_some(profile, |menu, shell| {
                    let profile = PopupMenuItem::new("Profile");
                    menu.item(profile.on_click(move |_, window, cx| {
                        let _ = shell.update(cx, |this, cx| this.open_own_profile(window, cx));
                    }))
                })
                .item(
                    PopupMenuItem::new("Personal settings").on_click(move |_, window, cx| {
                        let _ = settings.update(cx, |this, cx| this.open_settings(window, cx));
                    }),
                )
                .item(
                    PopupMenuItem::new("Customize sidebar").on_click(move |_, window, cx| {
                        let _ = arrange.update(cx, |this, cx| this.customize_sidebar(window, cx));
                    }),
                )
                .item(
                    PopupMenuItem::new("Keyboard shortcuts").on_click(move |_, window, cx| {
                        let _ = shell.update(cx, |this, cx| this.show_shortcuts(window, cx));
                    }),
                )
                .item(
                    PopupMenuItem::new("What's new")
                        .on_click(move |_, window, cx| updates::open(news.clone(), window, cx)),
                )
                .item(
                    PopupMenuItem::new("About Jirst").on_click(move |_, window, cx| {
                        updates::open_about(about.clone(), false, window, cx);
                    }),
                )
                .separator()
                .item(PopupMenuItem::new("Sign out").on_click(move |_, _, cx| {
                    let _ = that.update(cx, |_, cx| cx.emit(ShellEvent::SignOut));
                }))
            });
        let sizes = self.rows.iter().map(|row| size(px(0.), row.height()));
        let list = v_virtual_list(
            cx.entity(),
            "sidebar",
            Rc::new(sizes.collect()),
            |this, range: Range<usize>, window, cx| {
                let has_keyboard =
                    this.list_focus.is_focused(window) && window.last_input_was_keyboard();
                let cursor = this.cursor_row(cx).filter(|_| has_keyboard);
                let rows = this.rows[range.clone()].to_vec();
                rows.into_iter()
                    .zip(range)
                    .map(|(row, at)| this.row(row, cursor == Some(at), cx))
                    .collect::<Vec<_>>()
            },
        );
        let is_jira = self.screens.side() == Side::Jira;
        let below = (!is_jira).then(|| self.wiki_sidebar(cx)).flatten();
        let height: Pixels = self.rows.iter().map(Row::height).sum();
        v_flex()
            .size_full()
            .bg(roles.chrome)
            .children(self.side_switch(cx))
            // Not a flex box: in one, the menu button would grow with a long name.
            .child(div().py_2().px_2().child(account))
            .child(
                div()
                    .id("boards")
                    .role(Role::ListBox)
                    .aria_label(if is_jira {
                        "Screens and boards"
                    } else {
                        "Screens"
                    })
                    .key_context(SIDEBAR)
                    .test_support()
                    .track_focus(&self.list_focus)
                    .on_action(cx.listener(|this, _: &RowUp, _, cx| {
                        this.move_cursor(|at, _| at.saturating_sub(1), cx)
                    }))
                    .on_action(cx.listener(|this, _: &RowDown, _, cx| {
                        this.move_cursor(|at, last| (at + 1).min(last), cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &FirstRow, _, cx| this.move_cursor(|_, _| 0, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &LastRow, _, cx| {
                            this.move_cursor(|_, last| last, cx)
                        }),
                    )
                    .on_action(
                        cx.listener(|this, _: &OpenRow, window, cx| this.open_row(window, cx)),
                    )
                    .on_action(cx.listener(|this, _: &StarBoard, _, cx| {
                        this.with_cursor(
                            |this, (section, id), cx| this.star_row(section, id, cx),
                            cx,
                        )
                    }))
                    .on_action(cx.listener(|this, _: &FoldRow, _, cx| this.fold_row(true, cx)))
                    .on_action(cx.listener(|this, _: &UnfoldRow, _, cx| this.fold_row(false, cx)))
                    .min_h_0()
                    .map(|rows| match below.is_some() {
                        true => rows.h(height),
                        false => rows.flex_1(),
                    })
                    .child(list.size_full().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll),
            )
            .children(below.map(|below| div().flex_1().min_h_0().child(below)))
            .children(self.strip_in(TabPlace::Sidebar))
            .children(updates::button(cx.weak_entity(), cx))
    }

    /// The top of the area next to the sidebar, with the name of the board or screen.
    fn header(
        &self,
        title: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (icon, label) = match self.is_sidebar_hidden {
            true => (IconName::PanelLeftOpen, "Show sidebar"),
            false => (IconName::PanelLeftClose, "Hide sidebar"),
        };
        let toggle = Button::new("toggle-sidebar")
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(cx.roles().text_muted))
            .accessibility_label(label)
            .map(|toggle| match self.has_shortcuts {
                true => toggle.tooltip_with_action(label, &ToggleSidebar, None),
                false => toggle.tooltip(label),
            })
            .track_focus(&self.toggle_focus)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)));
        let strip = self.strip_in(TabPlace::NameRow);
        // The tab in front has the name too.
        let title = title.filter(|_| strip.is_none()).map(|name| {
            div()
                .id("board-title")
                .role(Role::Heading)
                .aria_label(name.clone())
                .truncate()
                .child(name.clone())
                .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                .test_support()
        });
        let search = Button::new("search")
            .small()
            .font_weight(FontWeight::NORMAL)
            .icon(IconName::Search)
            .label("Search")
            .tooltip_with_action("Search and commands", &ShowPalette, None)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)));
        let create = || {
            Button::new("create")
                .primary()
                .small()
                .icon(IconName::Plus)
                .label("Create")
                .map(|create| match self.has_shortcuts {
                    true => create.tooltip_with_action("Create work item", &Create, None),
                    false => create.tooltip("Create work item"),
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.create_here(window, cx);
                }))
        };
        let last = match self.screens.wiki() {
            Some(_) => self.wiki_buttons(cx),
            None => vec![create().into_any_element()],
        };
        h_flex()
            .flex_shrink_0()
            .h(px(48.))
            .pl_2p5()
            .pr_4()
            .gap_1p5()
            .font_weight(FontWeight::SEMIBOLD)
            .child(toggle)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::NORMAL)
                    .children(title.map(|it| it.font_weight(FontWeight::SEMIBOLD)))
                    .children(strip),
            )
            .child(self.bell(cx))
            .child(search)
            .children(last)
    }

    /// The tabs of the window, when this is where they are.
    pub(crate) fn strip_in(&self, place: TabPlace) -> Option<AnyElement> {
        let is_here = self.shown_place() == Some(place) && !self.is_covered();
        is_here.then(|| self.strip.clone().into_any_element())
    }

    fn main_area(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let board = self.current_board().and_then(|id| self.board(id));
        let area = v_flex().size_full().bg(roles.page);
        let entry = self.screens.entry().map(|it| it.name.into());
        let space = self.current_space().and_then(|id| self.space(id));
        let space = space.map(|it| it.name.clone().into());
        let title = self.wiki_title(cx).or_else(|| self.plan_title(cx));
        let title = title.or(board.map(|it| it.name.clone()));
        let title = title.or_else(|| self.dashboard_name(cx));
        let bell = self.screens.notifications().map(|_| "Notifications".into());
        let title = title.or(entry).or(space).or(bell);
        let area = area.when(!self.is_full, |area| {
            area.child(self.header(title, cx)).children(self.tabs(cx))
        });
        let area = area.children(self.releasing(cx));
        let view = self.screens.view();
        let view = view.or_else(|| board.map(|_| self.board_area.clone().into()));
        match view {
            Some(view) => {
                let view = div()
                    .track_focus(&self.view_focus)
                    .flex_1()
                    .min_h_0()
                    .child(view);
                area.child(self.beside_docs_tree(view.into_any_element(), cx))
                    .children(self.several_bar(cx))
            }
            None => {
                let (title, text) = self.nothing_open();
                let header = EmptyHeader::new()
                    .title(EmptyTitle::new().child(title))
                    .description(EmptyDescription::new().child(text));
                area.child(Empty::new().header(header))
            }
        }
    }

    /// Title and text for when no board is open.
    fn nothing_open(&self) -> (&'static str, &'static str) {
        if !self.boards.is_empty() {
            return (
                "No board open",
                "Choose one on the left. Jirst opens it again next time.",
            );
        }
        match self.status {
            Status::Starting
            | Status::Copying { .. }
            | Status::PreparingSearch
            | Status::Syncing => (
                "Getting your boards from Jira",
                "They show up on the left in a moment.",
            ),
            Status::Synced { .. } => (
                "No boards on this site",
                "Boards that you can see in Jira show up here by themselves.",
            ),
            _ => (
                "No boards yet",
                "They show up here as soon as Jirst can sync.",
            ),
        }
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let again = Button::new("sign-in-again")
            .link()
            .xsmall()
            .label(self.status_text.clone())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShellEvent::SignInAgain)));
        let retry = Button::new("sync-again")
            .link()
            .xsmall()
            .label("Try again")
            .on_click(cx.listener(|this, _, _, cx| this.sync_now(cx)));
        let about = cx.weak_entity();
        let version = Button::new("about-version")
            .link()
            .xsmall()
            .label(format!("{NAME} {}", Version::this()))
            .tooltip("About Jirst, and updates")
            .on_click(move |_, window, cx| {
                updates::open_about(about.clone(), false, window, cx);
            });
        let limited = self.chosen_spaces.as_ref().map(|ids| match ids.len() {
            1 => "Only 1 space is copied".to_string(),
            count => format!("Only {count} spaces are copied"),
        });
        let problem = !matches!(
            self.status,
            Status::Starting
                | Status::Copying { .. }
                | Status::PreparingSearch
                | Status::Syncing
                | Status::Synced { .. }
        );
        let warning = Icon::new(IconName::TriangleAlert)
            .xsmall()
            .text_color(cx.roles().warning);
        StatusBar::new()
            .px_4()
            .when(problem, |bar| bar.left(warning))
            .map(|bar| match self.status {
                Status::SignInNeeded => bar.left(again),
                Status::Offline | Status::Failed { .. } => {
                    bar.left(div().child(self.status_text.clone())).left(retry)
                }
                _ => bar.left(div().child(self.status_text.clone())),
            })
            .when_some(self.pending_button(cx), |bar, pending| bar.right(pending))
            .when_some(limited, |bar, limited| bar.right(div().child(limited)))
            .right(version)
    }
}

/// Puts what was open last in front, and says how many those are.
fn recent_first(all: &mut [Reference], last: &[&str]) -> usize {
    let place = |it: &Reference| last.iter().position(|id| *id == it.id);
    all.sort_by_key(|it| place(it).unwrap_or(usize::MAX));
    all.iter().filter(|it| place(it).is_some()).count()
}

/// Without boards, the section has no heading either.
fn add_boards(rows: &mut Vec<Row>, title: &'static str, section: &'static str, all: Vec<usize>) {
    if !all.is_empty() {
        rows.push(Row::Section(title));
        rows.extend(all.into_iter().map(|index| Row::Board { section, index }));
    }
}

/// Stars and recent boards are a convenience, so a damaged list counts as empty.
fn ids(store: &Store, setting: &str) -> Vec<String> {
    let ids = store.setting(setting).ok().flatten();
    ids.and_then(|ids| serde_json::from_str(&ids).ok())
        .unwrap_or_default()
}

struct Sidebar {
    shell: WeakEntity<Shell>,
    _following: Subscription,
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self
            .shell
            .update(cx, |shell, cx| shell.sidebar(cx).into_any_element());
        div().size_full().children(list.ok())
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_place(window, cx);
        if !self.boards.is_empty() {
            window.on_next_frame(|_, _| crate::print_start_time());
        }
        if let Some(wallboard) = &self.wallboard {
            // Without its shortcuts, because what they do can't be seen.
            return div()
                .size_full()
                .child(wallboard.clone())
                .into_any_element();
        }
        if let Some(presenter) = &self.presenting {
            return div()
                .size_full()
                .child(presenter.clone())
                .into_any_element();
        }
        let sidebar = resizable_panel()
            .size(px(260.))
            .size_range(px(180.)..px(480.))
            .fixed()
            .visible(self.shows_sidebar());
        // It has a row for each board, and stays the same while someone scrolls or drags elsewhere.
        let filter = self.screens.all_work();
        let filter = filter.and_then(|it| it.read(cx).open_filter().map(String::from));
        let list = match filter == self.sidebar_filter {
            true => {
                let list = self.sidebar.clone();
                let list = list.cached(StyleRefinement::default().size_full());
                list.into_any_element()
            }
            false => self.sidebar.clone().into_any_element(),
        };
        self.sidebar_filter = filter;
        let covers = self.panel_covers(window, cx);
        let has_insights = self.shows_insights(window, cx);
        self.board_area
            .update(cx, |area, _| area.has_insights = has_insights);
        let has_room = self.widest_panel(window, cx).is_some();
        // When that room goes, the board stays.
        self.asked_for_insights &= !has_room;
        let has_side = self.shows_side();
        let covers = covers || (has_insights || has_side) && !has_room;
        let has_item = self.panel.read(cx).item().is_some();
        let is_beside = !covers && (has_insights || has_side || has_item);
        let widths = self.widths.read(cx).sizes();
        let widest = self.widest_panel(window, cx);
        let most = widest.unwrap_or(WIDEST);
        let chosen = self.panel.read(cx).width().min(most);
        let panel_width = match (is_beside, widths.get(2)) {
            (true, Some(width)) if *width >= NARROWEST => (*width).min(most),
            (true, _) => chosen,
            _ => window.viewport_size().width - self.sidebar_width(cx),
        };
        let is_item = self.screens.is_item();
        let covered = match self.has_dock(cx) {
            true => dock::ROOM,
            false => px(0.),
        };
        self.panel.update(cx, |panel, _| {
            // In a tab of its own, it always has the whole width.
            let has_room = widest.is_some() && !is_item;
            panel.fits(panel_width, has_room, covered)
        });
        self.board_area.update(cx, |area, _| {
            area.covered = if is_beside { px(0.) } else { covered };
        });
        let right: AnyView = match self.side_page() {
            Some(page) => page.into(),
            None if has_insights => self.insights.clone().into(),
            None => self.panel.clone().into(),
        };
        let panel = resizable_panel()
            .size(chosen)
            .size_range(NARROWEST..most)
            .fixed()
            .child(right.clone());
        let main = match covers {
            // The row with the name isn't there, so the tabs have one of their own.
            true => v_flex()
                .size_full()
                .bg(cx.roles().page)
                .children(self.strip_in(TabPlace::NameRow).map(strip_row))
                .child(div().flex_1().min_h_0().child(right))
                .into_any_element(),
            false => self.main_area(cx).into_any_element(),
        };
        let this = cx.weak_entity();
        let panels = h_resizable("shell")
            .with_state(&self.widths)
            .on_resize(move |widths, _, cx| {
                let width = widths.read(cx).sizes().get(2).copied();
                let _ = this.update(cx, |this, cx| {
                    let has_insights = this.board_area.read(cx).has_insights;
                    let is_there =
                        has_insights || this.shows_side() || this.panel.read(cx).item().is_some();
                    // A small window can make it narrower than someone chose. That isn't a choice.
                    let is_chosen = |width: &Pixels| {
                        *width >= NARROWEST && (*width < most || this.panel.read(cx).width() < most)
                    };
                    if let Some(width) = width.filter(|width| is_there && is_chosen(width)) {
                        this.panel
                            .update(cx, |panel, cx| panel.set_width(width, cx));
                    }
                });
            })
            .child(sidebar.child(list))
            .child(resizable_panel().child(main))
            // One that is only hidden would come back at its narrowest.
            .when(is_beside, |panels| panels.child(panel));
        let context = {
            let side = self.side_of_keys(window, cx);
            let is_backlog = self.board_area.read(cx).page().is_some();
            let on_timeline = self.chart(cx).is_some();
            let on_plan = self.screens.plan().is_some();
            let is_on = self.has_shortcuts;
            shortcuts::main_context(side, is_on, is_backlog, on_timeline, on_plan)
        };
        let root = v_flex()
            .size_full()
            .key_context(&*context)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &NextCard, window, cx| this.step(Step::Next, window, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousCard, window, cx| {
                this.step(Step::Previous, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectNext, window, cx| {
                this.step_more(Step::Next, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPrevious, window, cx| {
                this.step_more(Step::Previous, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextColumn, window, cx| {
                this.step(Step::NextColumn, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousColumn, window, cx| {
                this.step(Step::PreviousColumn, window, cx)
            }))
            .on_action(cx.listener(|this, _: &UndoPlan, _, cx| this.undo_in_plan(cx)))
            .on_action(cx.listener(|this, _: &PlanColumns, window, cx| {
                if this.chart(cx).is_none() {
                    // Another part of the plan has no columns, so `A` is something else there.
                    return cx.propagate();
                }
                this.on_plan(|plan, window, cx| plan.add_a_column(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ReviewPlan, window, cx| {
                this.on_plan(|plan, window, cx| plan.review(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SearchPlan, window, cx| {
                if this.chart(cx).is_none() {
                    return cx.propagate();
                }
                this.on_plan(|plan, window, cx| plan.search(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowToday, _, cx| {
                this.on_chart(|chart, cx| chart.go_to_today(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomWeeks, _, cx| {
                this.on_chart(|chart, cx| chart.zoom(Zoom::Weeks, cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomMonths, _, cx| {
                this.on_chart(|chart, cx| chart.zoom(Zoom::Months, cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomQuarters, _, cx| {
                this.on_chart(|chart, cx| chart.zoom(Zoom::Quarters, cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomYears, _, cx| {
                this.on_chart(|chart, cx| chart.zoom(Zoom::Years, cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomPeriod, window, cx| {
                this.on_chart(|chart, cx| chart.ask_period(true, window, cx), cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowShortcuts, window, cx| this.show_shortcuts(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowPalette, window, cx| this.toggle_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Create, window, cx| {
                this.create_here(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PasteFiles, _, cx| this.paste_files(cx)))
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close_top(window, cx)))
            .on_action(cx.listener(|this, _: &Assign, window, cx| {
                let several = Shell::choose_assignee_of;
                this.with_selected(Shell::choose_assignee, several, window, cx);
            }))
            .on_action(cx.listener(|this, _: &AssignToMe, window, cx| {
                let one = |shell: &mut Shell, item, _: &mut Window, cx: &mut Context<Shell>| {
                    shell.assign_to_me(item, cx)
                };
                let several =
                    |shell: &mut Shell, items, _: &mut Window, cx: &mut Context<Shell>| {
                        shell.assign_all(items, Some(shell.me()), cx)
                    };
                this.with_selected(one, several, window, cx);
            }))
            .on_action(cx.listener(|this, _: &EditLabels, window, cx| {
                if this.refuses_in_plan(cx) {
                    return;
                }
                this.with_selected(Shell::edit_labels, Shell::edit_labels_of, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Comment, window, cx| {
                if this.refuses_in_plan(cx) {
                    return;
                }
                this.with_selected(Shell::comment, Shell::comment_on, window, cx);
            }))
            .on_action(cx.listener(|this, _: &LogTime, window, cx| {
                if this.refuses_in_plan(cx) {
                    return;
                }
                if let Some(item) = this.selected_item(window, cx) {
                    this.log_time(item, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleWatch, window, cx| {
                let items = this.selected_items(window, cx);
                if !items.is_empty() {
                    this.toggle_watch(items, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleRead, window, cx| {
                if let Some(list) = this.screens.notifications() {
                    list.update(cx, |list, cx| list.toggle_read(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &EditDescription, window, cx| {
                if this.refuses_in_plan(cx) {
                    return;
                }
                if let Some(item) = this.selected_item(window, cx) {
                    this.edit_description(item, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleEpics, window, cx| {
                this.board_area.update(cx, |area, cx| {
                    area.toggle_side(SidePanel::Epics, window, cx)
                });
            }))
            .on_action(cx.listener(|this, _: &ToggleVersions, window, cx| {
                this.board_area.update(cx, |area, cx| {
                    area.toggle_side(SidePanel::Versions, window, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &CardMenu, window, cx| {
                if let Some(item) = this.selected_item(window, cx) {
                    this.open_card_menu(item, window, cx);
                } else if let Some(list) = this.screens.notifications() {
                    list.update(cx, |list, cx| list.open_menu_of_page(window, cx));
                } else if let Some(calendar) = this.calendar(cx) {
                    calendar.update(cx, |it, cx| it.open_about(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ShowFilters, window, cx| {
                // Their filters are always in view.
                if this.calendar(cx).is_some() || this.screens.plan().is_some() {
                    return;
                }
                this.board_area
                    .update(cx, |area, cx| area.toggle_filters(window, cx));
            }))
            .on_action(cx.listener(|this, _: &MoveToTop, _, cx| this.rank(End::Top, cx)))
            .on_action(cx.listener(|this, _: &MoveToBottom, _, cx| this.rank(End::Bottom, cx)))
            .on_action(cx.listener(|this, _: &OpenCard, window, cx| {
                if this.panel.read(cx).focus.contains_focused(window, cx) {
                    // It is open, and "Back" has to keep where it goes.
                    return;
                }
                // It can open more than work items, and moves the keyboard itself.
                if this.open_on_calendar(window, cx) {
                    return;
                }
                let in_tab = this.wants_tab();
                this.open_selected(window, cx);
                // There the keyboard goes on to the next one.
                if in_tab || this.screens.notifications().is_some() {
                    return;
                }
                // Someone who opens it with a key wants to read it.
                if this.panel.read(cx).item().is_some() {
                    this.panel.read(cx).focus.clone().focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Today, _, cx| {
                if let Some(calendar) = this.calendar(cx) {
                    calendar.update(cx, |calendar, cx| calendar.go_to_today(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| this.turn_page(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousPage, _, cx| this.turn_page(false, cx)))
            .on_action(cx.listener(|this, GoToTab(name), window, cx| {
                let mut tabs = this.screens.shown.iter();
                if let Some((_, screen)) = tabs.find(|(it, _)| it == name) {
                    this.go(screen.clone(), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.forward(window, cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.forward(window, cx)),
            );
        let wiki = wiki::keys::KEYS.iter();
        let root = wiki.fold(root, |root, keys| (keys.act)(root, cx));
        let own_row = self.strip_in(TabPlace::OwnRow);
        let own_row = own_row.filter(|_| !self.is_full);
        window_tabs::act(root, cx)
            .children(own_row.map(strip_row))
            .child(div().flex_1().min_h_0().child(panels))
            .child(self.status_bar(cx))
            .children(self.dock(cx))
            .children(self.floating(window, cx))
            .into_any_element()
    }
}

/// The tabs of the window in a row of their own.
fn strip_row(strip: AnyElement) -> gpui_kit::Div {
    h_flex().flex_shrink_0().h(px(37.)).px_2p5().child(strip)
}

/// Whether far more fits on the disk than someone can have typed. What [`Shell::close`] writes goes
/// to several places, and none of them can still say that it failed.
fn has_room(folder: &Path) -> io::Result<()> {
    let probe = folder.join("room");
    let done = File::create(&probe).and_then(|mut file| {
        let part = vec![1; 1024 * 1024];
        (0..32).try_for_each(|_| file.write_all(&part))
    });
    let _ = fs::remove_file(&probe);
    done
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Duration, Utc};
    use gpui_kit::{Entity, TestAppContext, test::TestWindowExt};
    use jirst_core::{model::Reference, sync::SyncEvent};

    use super::*;
    use crate::testing::{TestApp, board, space};

    fn site() -> Vec<Reference> {
        vec![
            space("1", "AB", "Alpha"),
            space("2", "CD", "Beta"),
            board("10", "Alpha board", Some(1), "software"),
            board("11", "Bugs", Some(1), "software"),
            board("20", "Beta board", Some(2), "software"),
            board("30", "Someone's board", None, ""),
            board("40", "Help desk", Some(2), "service_desk"),
        ]
    }

    /// The sidebar as text: sections and spaces, with their boards indented. Without the screens
    /// above them, which are always there.
    fn sidebar(app: &mut TestApp) -> Vec<String> {
        let shell = app.shell();
        app.cx.read(|cx| {
            let rows = shell.read(cx).rows().iter();
            let rows = rows.filter_map(|row| match row {
                Row::Entry(_) | Row::Filter(_) | Row::Dashboard(_) | Row::Gap => None,
                Row::Section(name) => Some(name.to_uppercase()),
                Row::Space { name, .. } => Some(name.to_string()),
                Row::Board { index, .. } => {
                    Some(format!("  {}", shell.read(cx).boards[*index].name))
                }
            });
            rows.collect()
        })
    }

    fn current(app: &mut TestApp) -> Option<String> {
        let shell = app.shell();
        app.cx
            .read(|cx| shell.read(cx).current_board().map(String::from))
    }

    fn open(app: &mut TestApp, ids: &[&str]) {
        let shell: Entity<Shell> = app.shell();
        app.window(|window, cx| {
            for id in ids {
                shell.update(cx, |shell, cx| shell.open_board(id, window, cx));
            }
        });
        app.settle();
    }

    #[gpui_kit::test]
    fn boards_are_listed_under_their_space(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let expected = [
            "SPACES",
            "Alpha",
            "  Alpha board",
            "  Bugs",
            "Beta",
            "  Beta board",
            "  Help desk",
            "Other boards",
            "  Someone's board",
        ];
        assert_eq!(sidebar(&mut app), expected);
    }

    #[gpui_kit::test]
    fn starred_boards_come_first_and_stay(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.click("star-spaces-11");
        for _ in 0..2 {
            let sidebar = sidebar(&mut app);
            let expected = [
                "STARRED",
                "  Bugs",
                "SPACES",
                "Alpha",
                "  Alpha board",
                "  Bugs",
            ];
            assert_eq!(sidebar[..6], expected);
            app.restart();
        }
        app.click("star-starred-11");
        assert_eq!(sidebar(&mut app)[0], "SPACES");
    }

    #[gpui_kit::test]
    fn opens_on_the_last_board(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        assert_eq!(current(&mut app), None);
        app.click("board-spaces-10");
        app.click("board-spaces-20");
        assert_eq!(current(&mut app).as_deref(), Some("20"));
        app.restart();
        assert_eq!(current(&mut app).as_deref(), Some("20"));
    }

    #[gpui_kit::test]
    fn last_board_was_deleted(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        open(&mut app, &["10", "20"]);
        let shell = app.shell();
        shell.update(app.cx, |shell, _| {
            let mut store = shell.copy.store.borrow_mut();
            let store = store.as_mut().unwrap();
            let boards = site()
                .into_iter()
                .filter(|r| r.kind == RefKind::Board && r.id != "20");
            let boards: Vec<_> = boards.collect();
            store.replace_references(RefKind::Board, &boards).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(current(&mut app), None);
        assert_eq!(
            sidebar(&mut app)[..3],
            ["RECENT", "  Alpha board", "SPACES"]
        );
        app.restart();
        // "All work" has no board.
        assert_eq!(current(&mut app), None);
        app.window(|window, _| assert!(window.try_find("toggle-filters").is_some()));
    }

    #[gpui_kit::test]
    fn recent_shows_the_last_five(cx: &mut TestAppContext) {
        let mut all = vec![space("1", "AB", "Alpha")];
        all.extend(
            (1..=7).map(|id| board(&id.to_string(), &format!("B{id}"), Some(1), "software")),
        );
        let mut app = TestApp::signed_in(cx, all);
        open(&mut app, &["1", "2", "3", "4", "5", "6", "3", "3"]);
        // B3 was listed already. It moves up at the next start, not under the pointer.
        let expected = ["RECENT", "  B6", "  B5", "  B4", "  B3", "  B2", "SPACES"];
        assert_eq!(sidebar(&mut app)[..7], expected);
        app.restart();
        let expected = ["RECENT", "  B3", "  B6", "  B5", "  B4", "  B2", "SPACES"];
        assert_eq!(sidebar(&mut app)[..7], expected);
    }

    #[gpui_kit::test]
    fn clicked_row_stays_under_the_pointer(cx: &mut TestAppContext) {
        let mut all = vec![space("1", "AB", "Alpha")];
        all.extend(
            (1..=99).map(|id| board(&id.to_string(), &format!("B{id:02}"), Some(1), "software")),
        );
        let mut app = TestApp::signed_in(cx, all);
        let top = |app: &mut TestApp, id: &'static str| {
            app.window(|window, _| window.find(id).bounds().origin.y)
        };
        let before = top(&mut app, "board-spaces-9");
        app.click("board-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);
        app.click("star-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);
        app.click("star-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);

        // The second click of a double-click must not undo the first.
        app.window(|window, cx| window.double_click("star-spaces-9", cx));
        app.settle();
        assert_eq!(sidebar(&mut app)[..2], ["STARRED", "  B09"]);
    }

    #[gpui_kit::test]
    fn only_chosen_spaces_are_listed(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let shell = app.shell();
        shell.update(app.cx, |shell, _| {
            let mut store = shell.copy.store.borrow_mut();
            let store = store.as_mut().unwrap();
            jirst_core::sync::choose_spaces(store, &["AB".into()]).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        let expected = [
            "SPACES",
            "Alpha",
            "  Alpha board",
            "  Bugs",
            "Other boards",
            "  Someone's board",
        ];
        assert_eq!(sidebar(&mut app), expected);
    }

    #[gpui_kit::test]
    fn other_board_opens_the_browser(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.click("board-spaces-40");
        let expected = "https://example.atlassian.net/secure/RapidView.jspa?rapidView=40";
        assert_eq!(app.cx.opened_url().as_deref(), Some(expected));
        assert_eq!(current(&mut app), None);
        assert_eq!(sidebar(&mut app)[0], "SPACES");
    }

    /// What a screen reader hears for the row that the keyboard is on.
    fn cursor(app: &mut TestApp) -> (String, bool) {
        let shell = app.shell();
        let row = app.cx.read(|cx| {
            let shell = shell.read(cx);
            let (section, id) = shell.board_in(shell.cursor_row(cx).unwrap()).unwrap();
            format!("row-{section}-{id}")
        });
        app.window(|window, _| {
            let row = window.find(row);
            assert!(row.visible());
            (row.label().unwrap().into(), row.selected().unwrap())
        })
    }

    fn press(app: &mut TestApp, key: &str) {
        app.window(|window, cx| window.press(key, cx));
        app.settle();
    }

    /// The menu that opened the dialog is gone by then, so it goes to the button of that menu.
    #[gpui_kit::test]
    fn a_dialog_from_a_menu_gives_the_keyboard_back(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let is_focused = |app: &mut TestApp, id: &'static str| {
            app.window(|window, _| window.find(id).focused() == Some(true))
        };
        let wait = std::time::Duration::from_secs(1);
        // The mouse leaves the keyboard where it is, so then it goes back to the list.
        for (tabs, with_mouse, back) in [(1, false, "account"), (2, true, "boards")] {
            app.window(|window, cx| window.blur(cx));
            app.settle();
            for _ in 0..tabs {
                press(&mut app, "tab");
            }
            assert!(is_focused(&mut app, back));
            match with_mouse {
                true => app.click("account"),
                false => press(&mut app, "enter"),
            }
            assert!(!is_focused(&mut app, back), "the menu has it");
            press(&mut app, "down");
            press(&mut app, "down");
            press(&mut app, "enter");
            app.wait(wait);
            assert!(app.window(|window, cx| window.has_active_dialog(cx)));
            press(&mut app, "escape");
            app.wait(wait);
            assert!(!app.window(|window, cx| window.has_active_dialog(cx)));
            assert!(is_focused(&mut app, back), "with the mouse: {with_mouse}");
        }
    }

    /// Also for a shell that came after the window, as after signing in: then it hears about lost
    /// focus after GPUI Kit does.
    #[gpui_kit::test]
    fn the_keyboard_stays_in_an_open_dialog(cx: &mut TestAppContext) {
        let mut app = TestApp::with_sync(cx, std::sync::Arc::new(|_, _| Ok(None)));
        let first = app.shell();
        first.update(app.cx, |_, cx| cx.emit(ShellEvent::SignInAgain));
        app.settle();
        app.window(|window, cx| {
            window.input("another token", cx);
            window.press("enter", cx);
        });
        app.settle();
        assert!(app.shell() != first);
        let wait = std::time::Duration::from_secs(1);
        press(&mut app, "tab");
        press(&mut app, "tab");

        // What has the keyboard in a dialog goes away.
        let is_gone = Rc::new(std::cell::Cell::new(false));
        let handle = app.window(|_, cx| cx.focus_handle());
        let (gone, button) = (is_gone.clone(), handle.clone());
        app.window(|window, cx| {
            window.open_dialog(cx, move |dialog, _, _| {
                let inside = Button::new("inside").label("Inside").track_focus(&button);
                dialog
                    .title("Lower")
                    .children((!gone.get()).then_some(inside))
            });
        });
        app.wait(wait);
        app.window(|window, cx| handle.focus(window, cx));
        app.settle();

        // One above it closes, and that takes a moment.
        app.window(|window, cx| {
            window.open_dialog(cx, |dialog, _, _| dialog.title("Upper"));
        });
        app.wait(wait);
        press(&mut app, "escape");
        app.wait(wait);
        assert!(app.window(|window, cx| window.has_active_dialog(cx)));
        assert!(app.window(|window, _| handle.is_focused(window)));

        is_gone.set(true);
        app.window(|window, _| window.refresh());
        app.wait(wait);
        press(&mut app, "escape");
        app.wait(wait);
        assert!(!app.window(|window, cx| window.has_active_dialog(cx)));
    }

    #[gpui_kit::test]
    fn sidebar_is_one_tab_stop(cx: &mut TestAppContext) {
        let mut all = site();
        all.extend((50..99).map(|id| {
            let name = format!("Zoo {id}");
            board(&id.to_string(), &name, None, "")
        }));
        let mut app = TestApp::signed_in(cx, all);
        let is_focused = |app: &mut TestApp, id: &'static str| {
            app.window(|window, _| window.find(id).focused() == Some(true))
        };
        press(&mut app, "tab");
        assert!(is_focused(&mut app, "account"));
        press(&mut app, "tab");
        assert!(is_focused(&mut app, "boards"));
        let row = |name: &str, is_open| (name.to_string(), is_open);
        assert_eq!(cursor(&mut app), row("For you", false));

        // The arrows skip headings, and stop at the ends.
        press(&mut app, "up");
        assert_eq!(cursor(&mut app), row("For you", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("All work", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Filters", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Dashboards", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Plans", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Alpha", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Alpha board", false));
        press(&mut app, "down");
        press(&mut app, "down");
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Beta board", false));
        press(&mut app, "end");
        assert_eq!(cursor(&mut app), row("Zoo 98", false));
        press(&mut app, "down");
        assert_eq!(cursor(&mut app), row("Zoo 98", false));
        press(&mut app, "home");
        for _ in 0..6 {
            press(&mut app, "down");
        }
        assert_eq!(cursor(&mut app), row("Alpha board", false));

        // It opens and stars where it is, and rows that come in above it don't move it.
        press(&mut app, "enter");
        assert_eq!(current(&mut app).as_deref(), Some("10"));
        assert_eq!(cursor(&mut app), row("Alpha board", true));
        press(&mut app, "down");
        press(&mut app, "s");
        assert_eq!(cursor(&mut app), row("Bugs, starred", false));
        assert_eq!(sidebar(&mut app)[..2], ["STARRED", "  Bugs"]);
        press(&mut app, "home");
        press(&mut app, "down");
        press(&mut app, "down");
        press(&mut app, "down");
        press(&mut app, "down");
        press(&mut app, "down");
        press(&mut app, "space");
        // Its row went, so the keyboard is on the one that took its place.
        assert_eq!(cursor(&mut app), row("Alpha board", true));
        assert_eq!(sidebar(&mut app)[0], "RECENT");
        press(&mut app, "end");

        press(&mut app, "tab");
        assert!(is_focused(&mut app, "toggle-sidebar"));
        press(&mut app, "shift-tab");
        assert!(is_focused(&mut app, "boards"));
        assert_eq!(cursor(&mut app), row("Zoo 98", false));

        // After a click the keys go on from there.
        press(&mut app, "home");
        app.click("board-spaces-20");
        press(&mut app, "down");
        let help_desk = row("Help desk, opens in the browser", false);
        assert_eq!(cursor(&mut app), help_desk);
        press(&mut app, "enter");
        assert!(app.cx.opened_url().unwrap().ends_with("rapidView=40"));
        assert_eq!(current(&mut app).as_deref(), Some("20"));
    }

    #[gpui_kit::test]
    fn hidden_sidebar_stays_hidden(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let has_sidebar =
            |app: &mut TestApp| app.window(|window, _| window.try_find("boards").is_some());
        // Also without a board.
        press(&mut app, "[");
        for _ in 0..2 {
            assert!(!has_sidebar(&mut app));
            app.restart();
        }
        app.click("toggle-sidebar");
        assert!(has_sidebar(&mut app));

        // From in the sidebar the keyboard goes to the button that brings it back.
        for id in ["account", "boards"] {
            let is_on = |app: &mut TestApp, id: &'static str| {
                app.window(|window, _| window.find(id).focused() == Some(true))
            };
            for _ in 0..9 {
                if !is_on(&mut app, id) {
                    press(&mut app, "tab");
                }
            }
            press(&mut app, "[");
            assert!(!has_sidebar(&mut app));
            assert!(is_on(&mut app, "toggle-sidebar"), "{id}");
            press(&mut app, "enter");
            assert!(has_sidebar(&mut app));
        }
        app.restart();
        assert!(has_sidebar(&mut app));
    }

    #[test]
    fn status_bar_texts() {
        let now: DateTime<Utc> = "2026-01-05T10:00:00Z".parse().unwrap();
        let ago = |minutes| Status::Synced {
            at: now - Duration::minutes(minutes),
        };
        let waiting = Status::Waiting {
            until: now + Duration::seconds(30),
        };
        let failed = Status::Failed {
            reason: "Jira refused this (400)".into(),
        };
        for (status, text) in [
            (
                Status::Copying {
                    done: 1200,
                    total: 8393,
                },
                "Copying 1,200 of 8,393 work items",
            ),
            (Status::PreparingSearch, "Preparing search"),
            (ago(0), "Synced just now"),
            (ago(4), "Synced 4 min ago"),
            (ago(180), "Synced 3 h ago"),
            (ago(24 * 60), "Synced 1 day ago"),
            (ago(72 * 60), "Synced 3 days ago"),
            (Status::Offline, "Offline. Showing what's stored."),
            (waiting, "Jira asked us to wait 30 s"),
            (Status::SignInNeeded, "Sign in again to keep syncing"),
            (failed, "Sync failed: Jira refused this (400)"),
        ] {
            assert_eq!(status.text(now, None), text);
        }
        assert_eq!(
            Status::Offline.text(now, Some(now - Duration::hours(3))),
            "Offline. Showing what's stored, from 3 h ago."
        );
    }

    #[gpui_kit::test]
    fn empty_board_area_says_what_to_do(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        let title = |app: &mut TestApp| {
            let shell = app.shell();
            app.cx.read(|cx| shell.read(cx).nothing_open().0)
        };
        assert_eq!(title(&mut app), "Getting your boards from Jira");
        app.sync_says(SyncEvent::Offline);
        assert_eq!(title(&mut app), "No boards yet");
        app.sync_says(SyncEvent::Synced { at: Utc::now() });
        assert_eq!(title(&mut app), "No boards on this site");
        let mut app = TestApp::signed_in(app.cx, site());
        assert_eq!(title(&mut app), "No board open");
    }

    #[gpui_kit::test]
    fn long_account_name_stays_in_the_sidebar(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.window(|window, _| {
            let account = window.find("account").bounds();
            let star = window.find("star-spaces-10").bounds();
            assert!(account.right() <= star.right(), "{account:?} {star:?}");
        });
    }

    #[gpui_kit::test]
    fn sync_events_show_in_the_status_bar(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        for (event, status) in [
            (SyncEvent::PreparingSearch, Status::PreparingSearch),
            (SyncEvent::SearchReady, Status::Starting),
        ] {
            app.sync_says(event);
            let shell = app.shell();
            app.cx.read(|cx| assert_eq!(shell.read(cx).status, status));
        }
        app.sync_says(SyncEvent::Progress { done: 5, total: 10 });
        let shell = app.shell();
        app.cx.read(|cx| {
            assert_eq!(
                shell.read(cx).status,
                Status::Copying { done: 5, total: 10 }
            )
        });
        for event in [
            SyncEvent::Offline,
            SyncEvent::Failed {
                reason: "Jira refused this (400)".into(),
            },
        ] {
            app.sync_says(event);
            app.click("sync-again");
            app.cx
                .read(|cx| assert_eq!(shell.read(cx).status_text, "Syncing…"));
        }
        app.sync_says(SyncEvent::SignInNeeded);
        // The menu may have been open already, with "Sync now" still in it.
        shell.update(app.cx, |shell, cx| shell.sync_now(cx));
        app.click("sign-in-again");
        app.window(|window, _| {
            assert!(window.try_find("token").is_some());
            assert!(window.try_find("site").is_none());
        });
        // A wrong token must not close the dialog, or its message is never seen.
        app.window(|window, cx| {
            window.click("token", cx);
            window.input("wrong", cx);
            window.press("enter", cx);
        });
        app.settle();
        app.window(|window, cx| {
            // Coming back from the browser starts with a click next to the dialog.
            window.click("board-spaces-20", cx);
        });
        // Longer than it takes to close.
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        app.settle();
        app.window(|window, _| assert!(window.try_find("token").is_some()));
    }
}
