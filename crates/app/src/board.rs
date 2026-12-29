//! The open board: its columns and cards, and what there is to say about them.

mod agents;
mod backlog;
pub mod card;
mod cover;
pub(crate) mod create;
mod drag;
pub(crate) mod face;
mod filters;
mod lanes;
mod moves;
pub mod selection;
mod sprints;
mod standup;
#[cfg(test)]
pub(crate) mod tests;
mod view_settings;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    env,
    hash::Hash,
    iter, mem,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, DragMoveEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, IntoElement, ListAlignment, ListOffset, ListState,
    Modifiers, MouseButton, Pixels, Render, Role, ScrollHandle, SharedString, Stateful,
    Subscription, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{InputEvent, InputState},
        scroll::{ScrollableElement, Scrollbar, ScrollbarMode},
        tooltip::Tooltip,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::{
    ask::Questions,
    backlog::{Dropped, SidePanel},
    board::{self, Answers, Board, BoardSettings, BoardView, Filters, HideDone, Note, Swimlanes},
    edits::{self, Change, Person, Transition},
    facts::{Fact, Index, Named},
    jql::Names,
    query::{JqlWords, basic::Test},
    rank,
    releases::{self, Finished},
    session::{self, Secrets, Session},
    site::SiteUrl,
    store::{DbKey, Store, StoreError},
    sync::{OpenBoard, SyncEvent, is_copied},
};

use crate::{
    filter_bar::{Adding, FilterBar, FilterChanged, FilterPanel},
    insights::Looked,
    shell::{LocalCopy, ago, thousands},
    shortcuts::CARDS,
    theme::ActiveRoles,
    ui::{self, ColumnHeader, Limit, column, count_text},
    window_tabs::InTab,
};
pub use backlog::{GroupEvent, amount};
use card::{Card, CardState, InHand};
pub use cover::CoverPicker;
pub use create::NewCard;
pub(crate) use drag::hint;
pub use drag::{EdgeScroll, End, FASTEST, cannot_go, pull};
pub use face::LinkedItem;
pub use filters::{full_screen_button, full_screen_label};
pub(crate) use lanes::in_view;
pub use moves::Step;
use selection::Selection;
pub use sprints::{Offered, SprintAct, State, To, load_text};
pub use standup::standup_label;
pub(crate) use view_settings::GROUPS;

/// Changes come in bursts, and a large board takes a while to work out.
const REST: Duration = Duration::from_millis(100);
/// How many boards keep where someone was, next to the open one.
const KEPT: usize = 9;
/// Queries such as "the last 24 hours" move with the clock.
const EVERY_MINUTE: Duration = Duration::from_secs(60);
/// A card with a summary of two lines. Only the scrollbar uses it, for cards not seen yet.
pub(crate) const USUAL_HEIGHT: f32 = 100.;
pub(crate) const BEYOND_VIEW: f32 = 200.;
/// Wide enough to read the name of a collapsed column.
const COLLAPSED: f32 = 104.;
const NARROWEST: f32 = 240.;

pub enum BoardEvent {
    /// Someone chose this work item, which can be a sub-task in a card.
    Selected(u64),
    /// Someone wants this one in a tab. The board stays as it is.
    InTab(u64, InTab),
    /// More or fewer cards are selected now, and the last one can be another.
    Extended,
    /// What sync has to keep fresh from now on.
    Watch(Option<OpenBoard>),
    /// Someone wants the backlog of this board.
    Backlog,
    /// The work items on the board, in its order. Sync keeps their moves.
    Cards(Vec<u64>),
    /// Someone wants to do something with this work item.
    Menu(u64),
    /// Where can this work item go? [`BoardArea::know_moves`] takes the answer.
    AskMoves(u64),
    /// The same for the other cards in the hand.
    AskAllMoves(Vec<u64>),
    /// Someone gave a work item another status, another place or both.
    Dropped {
        item: u64,
        transition: Option<Transition>,
        place: Option<edits::Place>,
    },
    /// Someone makes a work item in a column.
    Create(NewCard),
    /// The same for several, in their order on the board. The place is for the first one, and the
    /// others that can have it come after that.
    DroppedSeveral {
        moves: Vec<(u64, Option<Transition>)>,
        /// Those that get a place.
        ranked: Vec<u64>,
        place: Option<edits::Place>,
    },
    /// Someone moved work items on the backlog. `to` is the name of the list.
    Planned { dropped: Dropped, to: String },
    /// Someone wants to change a field on a card or in a row of the backlog, that is here in the
    /// window.
    EditInRow {
        item: u64,
        field: String,
        at: Bounds<Pixels>,
    },
    /// Someone changed that field.
    Edited { item: u64, change: Change },
    /// Someone wants to take away the link with this id.
    Unlink { item: u64, link: String },
    /// Something to know about a drop.
    Say(String),
    /// The same, and the card can't stay in the hand.
    LetGo(String),
    /// Someone wants the board to fill the window, or not any more.
    FullScreen(bool),
    /// Someone wants to release this version, or the finished work without one.
    Release(Option<String>),
    /// Someone wants to delete the open board.
    Delete,
    /// Something about the epics or versions next to the backlog.
    Group(GroupEvent),
    /// Someone does something with a sprint.
    Sprint(SprintAct),
    /// The time of someone in the stand-up is up.
    Bell,
    /// Someone wants to see the insights, or not any more.
    Insights,
}

/// Where a board is on the site.
pub fn board_url(site: &SiteUrl, id: &str) -> String {
    format!("{site}/secure/RapidView.jspa?rapidView={id}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Connection {
    Fine,
    Offline,
    SignInNeeded,
}

/// The board that another screen is about.
struct Beside {
    id: String,
    /// `None` until it is known what to ask. Sync deletes the answers that nobody asks for.
    watched: Option<OpenBoard>,
    is_stale: bool,
    failed: Option<String>,
    /// The queries for Jira that only this screen has.
    more: Vec<String>,
}

/// What a button next to a message does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    TryAgain,
    OpenInBrowser,
    ShowEpics,
    ShowFinished,
    ClearFilters,
    GoToBacklog,
    /// The panel with epics or versions.
    HideSide,
}

/// Something about the board that isn't as in Jira, on one line.
#[derive(Debug, PartialEq)]
struct NoteLine {
    text: String,
    /// For the tooltip. Can be empty.
    detail: String,
    /// Whether something is wrong, and not only different.
    is_problem: bool,
    action: Option<Action>,
}

/// What to say when there are no cards at all.
#[derive(Debug, PartialEq)]
struct Nothing {
    title: &'static str,
    text: String,
    actions: &'static [Action],
}

/// The cards of one column, with how far it is scrolled.
struct Column {
    cards: Vec<board::Card>,
    list: ListState,
}

impl Column {
    fn new() -> Column {
        Column {
            cards: Vec::new(),
            // The last row is "+ Create".
            list: ListState::new(1, ListAlignment::Top, px(BEYOND_VIEW)),
        }
    }

    /// Takes over the new cards. What someone is looking at stays where it is.
    fn show(&mut self, cards: Vec<board::Card>) {
        follow(&mut self.list, &self.cards, &cards, |card| &card.id);
        self.cards = cards;
    }
}

/// Has a list take over new rows. What someone is looking at stays where it is. `id` says what a
/// row is about.
pub(crate) fn follow<T, K: Eq + Hash>(
    list: &mut ListState,
    old: &[T],
    new: &[T],
    id: impl Fn(&T) -> &K,
) {
    let stayed = stayed(old, new, id);
    if stayed.len() == old.len() && stayed.len() == new.len() {
        return;
    }
    let top = list.logical_scroll_top();
    let is_scrolled = top.item_ix > 0 || top.offset_in_item > px(0.);
    let anchor = stayed.iter().find(|(before, _)| *before >= top.item_ix);
    let anchor = anchor.filter(|_| is_scrolled).map(|&(before, now)| {
        // How far below the top of the column that card is. The list knows where a card is on
        // screen only after a frame, and this can be the second change since the last one.
        let from_top = || -list.scroll_px_offset_for_scrollbar().y;
        let was = from_top();
        list.scroll_to(ListOffset {
            item_ix: before,
            offset_in_item: px(0.),
        });
        (now, from_top() - was)
    });
    // From the bottom up, so the places above stay right. Cards that stayed keep the height
    // the list measured.
    let mut below = (old.len(), new.len());
    let ends = stayed
        .iter()
        .rev()
        .map(|(before, now)| (before + 1, now + 1));
    for end in ends.chain([(0, 0)]) {
        if end != below {
            list.splice(end.0..below.0, below.1 - end.1);
        }
        below = (end.0.saturating_sub(1), end.1.saturating_sub(1));
    }
    // Without this the scrollbar counts nothing for cards that weren't in view yet.
    *list = list.clone().with_uniform_item_height(px(USUAL_HEIGHT));
    // At the top it stays at the top, so a new first card is in view.
    let first = (!is_scrolled).then_some((0, px(0.)));
    if let Some((item_ix, below)) = anchor.or(first) {
        list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: (-below).max(px(0.)),
        });
        list.scroll_by((-below).min(px(0.)));
    }
}

/// Takes something out of a list, or adds it when it isn't in there.
fn flip<T: PartialEq>(list: &mut Vec<T>, one: T) {
    match list.iter().position(|it| *it == one) {
        Some(at) => drop(list.remove(at)),
        None => list.push(one),
    }
}

/// As wide as its column, which is the same in every lane.
fn sized(trough: Div, is_collapsed: bool) -> Div {
    match is_collapsed {
        true => trough.w(px(COLLAPSED)).flex_shrink_0(),
        false => trough.flex_1().min_w(px(NARROWEST)).max_w(px(320.)),
    }
}

/// Where the rows that didn't change place were and are now: the longest series of them that is in
/// the same order in both.
fn stayed<T, K: Eq + Hash>(old: &[T], new: &[T], id: impl Fn(&T) -> &K) -> Vec<(usize, usize)> {
    let places = new.iter().enumerate().map(|(at, row)| (id(row), at));
    let places: HashMap<&K, usize> = places.collect();
    let both = old.iter().enumerate();
    let both = both.filter_map(|(at, card)| Some((at, *places.get(id(card))?)));
    let both: Vec<(usize, usize)> = both.collect();
    // For every length, the last card of the row of that length that ends highest.
    let mut rows: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::new();
    for (at, (_, now)) in both.iter().enumerate() {
        let length = rows.partition_point(|last| both[*last].1 < *now);
        previous.push(length.checked_sub(1).map(|it| rows[it]));
        match rows.get_mut(length) {
            Some(last) => *last = at,
            None => rows.push(at),
        }
    }
    let row = iter::successors(rows.last().copied(), |at| previous[*at]);
    let mut row: Vec<(usize, usize)> = row.map(|at| both[at]).collect();
    row.reverse();
    row
}

/// The board on the screen.
struct Open {
    id: String,
    /// Settings, view and answers have to be read again.
    is_stale: bool,
    /// `None` while Jirst never got them.
    settings: Option<BoardSettings>,
    view: BoardView,
    answers: Answers,
    board: Option<Board>,
    /// Without swimlanes.
    columns: Vec<Column>,
    lanes: lanes::Lanes,
    /// The same board as a backlog.
    backlog: backlog::Shown,
    /// Sideways.
    scroll: ScrollHandle,
    /// What sync was told.
    watched: Option<OpenBoard>,
    /// What sync was told about the cards.
    cards: Option<Vec<u64>>,
    /// Why the last refresh failed.
    failed: Option<String>,
    selection: Selection,
    /// Cards that show their sub-tasks.
    expanded: HashSet<u64>,
    /// Cards that show their linked work items, and those.
    linked: HashMap<u64, Vec<face::LinkedItem>>,
    /// Until it is drawn, after it opened or got another view.
    opened: Option<Instant>,
    /// What someone was typing on it, while another board is open.
    adding: Option<create::Adding>,
    /// It goes on while someone looks at another screen.
    standup: Option<standup::StandUp>,
}

impl Open {
    fn is_filtered(&self) -> bool {
        self.view.filters != Filters::default()
    }

    /// What to remember. The filters of a stand-up go when it ends, or when Jirst stops.
    fn lasting_view(&self) -> BoardView {
        let mut view = self.view.clone();
        if let Some(standup) = self.standup.as_ref().filter(|it| !it.is_aside) {
            view.filters = standup.before.clone();
        }
        view
    }

    /// A stand-up is on the board, so the backlog has the filters from before it.
    fn set_aside(&mut self, is_aside: bool) {
        if let Some(standup) = self.standup.as_mut().filter(|it| it.is_aside != is_aside) {
            standup.is_aside = is_aside;
            mem::swap(&mut standup.before, &mut self.view.filters);
        }
    }

    /// Takes what is remembered. A stand-up keeps its own filters.
    fn take_view(&mut self, view: BoardView) {
        let ours = mem::replace(&mut self.view, view).filters;
        if let Some(standup) = self.standup.as_mut().filter(|it| !it.is_aside) {
            standup.before = mem::replace(&mut self.view.filters, ours);
        }
    }
}

pub struct BoardArea {
    copy: LocalCopy,
    /// Tests put it ahead.
    clock: fn() -> DateTime<Utc>,
    db_path: PathBuf,
    db_key: DbKey,
    /// To get the pictures of covers with.
    session: Session,
    covers: cover::Covers,
    site: SiteUrl,
    account_id: String,
    /// `None` until it is read.
    index: Option<Index>,
    /// The same with the changes of a plan, while that is what someone looks at.
    over: Option<Arc<Index>>,
    /// Goes up when something else lies over the index.
    laid: u64,
    /// Goes up when the index or the names have something new.
    version: u64,
    names: Option<Arc<Names>>,
    /// The fields and functions of JQL. They come with the names.
    words: JqlWords,
    names_are_stale: bool,
    /// For the queries in "View settings". `None` without sync.
    questions: Option<Arc<dyn Questions>>,
    column_agents: agents::ColumnAgents,
    /// Work items that changed since the index was last brought up to date.
    changed: Vec<String>,
    /// Why the local copy can't be read.
    unreadable: Option<String>,
    is_copying: bool,
    /// Whether sync looks after a board for another screen.
    watches_other: bool,
    connection: Connection,
    open: Option<Open>,
    /// The backlog of the open board is on the screen, and not its cards.
    is_backlog: bool,
    /// Boards that were open, the last one at the end. They are worked out again when they open.
    kept: Vec<Open>,
    /// The boards that another tab of the window shows. Those stay.
    pub in_tabs: Vec<String>,
    /// What sync keeps fresh for another screen about a board, such as a report.
    beside: Option<Beside>,
    /// Set for a short while after each refresh.
    resting: Option<Task<()>>,
    changed_meanwhile: bool,
    /// The text of the filters of the open board.
    search: Entity<InputState>,
    /// What the view had there last. When it has something else, the field follows.
    search_text: String,
    /// The list of a filter, while it is open.
    menu: Option<filters::Menu>,
    /// While the panel is open.
    panel: Option<view_settings::Panel>,
    /// The focus of the button that opens it.
    opens_panel: FocusHandle,
    opens_groups: FocusHandle,
    /// While someone chooses another field to group by.
    grouping: Option<Adding>,
    /// While "Filter" is open. Only one of the two panels is.
    filter_panel: Option<(Entity<FilterPanel>, Subscription)>,
    /// How much of the bottom something else lies over. "Filter" and "View settings" keep that free.
    pub(crate) covered: Pixels,
    opens_filters: FocusHandle,
    /// The filters on fields that the bar has no button of its own for.
    more_filters: Entity<FilterBar>,
    /// The board and filters that those two show.
    followed: Option<(String, Filters)>,
    /// The keyboard is on the board. The cards aren't tab stops of their own.
    pub focus: FocusHandle,
    /// In the last frame. GPUI also calls `on_focus` when someone comes back to the window.
    had_focus: bool,
    /// Whether to show that the keyboard is on the board.
    has_ring: bool,
    /// How many more frames the selected card is brought into view.
    revealing: usize,
    /// Only its column, because a clicked card is in view already.
    is_sideways: bool,
    /// Per work item, what someone has to look at.
    marks: HashMap<u64, SharedString>,
    /// The work item whose menu is open, or something that opened from it.
    menu_of: Option<u64>,
    /// Where the selected card was drawn last.
    selected_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    dragging: drag::Dragging,
    creating: create::Creating,
    /// Rows of the backlog that someone drags.
    rows_in_hand: Option<backlog::Hand>,
    /// The line between two lists that someone moves.
    boundary: Option<backlog::Boundary>,
    /// News that came in during one of those, which would have moved the rows.
    has_row_news: bool,
    /// When the backlog scrolled last under what is held at its edge.
    scrolled_rows: Option<Instant>,
    editing_row: Option<backlog::Editing>,
    /// The epics or versions next to the backlog.
    groups: backlog::Groups,
    /// Whether it fills the window. The main window decides.
    pub is_full: bool,
    /// Whether the insights are next to it. The main window decides that too.
    pub has_insights: bool,
    /// The space whose versions it can release, if someone may do that.
    pub releases: Option<String>,
    sprints: sprints::Sprints,
    /// It belongs to a team-managed space, as far as the list of boards says.
    pub is_team: bool,
    standup_choices: standup::Choices,
    /// Of the button "Next" of a stand-up.
    next_focus: FocusHandle,
    _looking_away: Subscription,
    _reading: Task<()>,
    _ticking: Task<()>,
    _typing: Subscription,
    _filtering: Subscription,
}

impl EventEmitter<BoardEvent> for BoardArea {}

/// Reads the facts of all work items while the window is still being made. That takes about as
/// long, and the first board needs both.
pub struct ReadAhead(JoinHandle<Option<(PathBuf, Index)>>);

impl Global for ReadAhead {}

impl ReadAhead {
    /// Start this before anything can change the local copy.
    pub fn start(dir: PathBuf, secrets: Arc<dyn Secrets>) -> ReadAhead {
        ReadAhead(thread::spawn(move || {
            let session = session::resume(&dir, &*secrets).ok()??;
            let store = Store::open(&session.db_path, &session.db_key).ok()?;
            Some((session.db_path, Index::load(&store).ok()?))
        }))
    }

    /// `None` when it was another local copy, or when it didn't work. Then reading it again says
    /// what is wrong.
    fn index_of(self, path: &Path) -> Option<Index> {
        let (read, index) = self.0.join().ok()??;
        (read == path).then_some(index)
    }
}

impl BoardArea {
    pub(crate) fn site(&self) -> &SiteUrl {
        &self.site
    }

    pub fn new(
        session: &Session,
        copy: LocalCopy,
        questions: Option<Arc<dyn Questions>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BoardArea {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search this board"));
        let typing = cx.subscribe(&search, |this, search, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = search.read(cx).value().to_string();
                this.search_text = text.clone();
                this.change_view(|view| view.filters.text = text, cx);
            }
        });
        let ticking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY_MINUTE).await;
                if this.update(cx, |this, cx| this.refresh_soon(cx)).is_err() {
                    return;
                }
            }
        });
        let looking_away = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                return;
            }
            if this.is_dragging() {
                this.put_down(window, cx);
            }
            if this.rows_in_hand.is_some() || this.boundary.is_some() {
                this.put_rows_back(window, cx);
            }
        });
        let offers = Rc::new(cx.weak_entity());
        let opens_filters = cx.focus_handle();
        let more_filters = cx.new(|_| FilterBar::new(offers, false, opens_filters.clone()));
        let filtering = cx.subscribe(&more_filters, |this, _, FilterChanged(filter), cx| {
            this.filter(filter.clone(), cx);
        });
        let focus = cx.focus_handle();
        let standup_choices = standup::Choices::load(&copy);
        let copied = copy.store.borrow().as_ref().map(is_copied);
        let mut area = BoardArea {
            copy,
            clock: Utc::now,
            db_path: session.db_path.clone(),
            db_key: session.db_key.clone(),
            session: session.clone(),
            covers: cover::Covers::default(),
            site: session.credentials.site.clone(),
            account_id: session.account.account_id.clone(),
            index: None,
            over: None,
            laid: 0,
            version: 0,
            names: None,
            words: JqlWords::default(),
            names_are_stale: true,
            questions,
            column_agents: HashMap::new(),
            changed: Vec::new(),
            unreadable: None,
            is_copying: !matches!(copied, Some(Ok(true))),
            watches_other: false,
            connection: Connection::Fine,
            open: None,
            is_backlog: false,
            kept: Vec::new(),
            in_tabs: Vec::new(),
            beside: None,
            resting: None,
            changed_meanwhile: false,
            search,
            search_text: String::new(),
            menu: None,
            panel: None,
            opens_panel: cx.focus_handle(),
            opens_groups: cx.focus_handle(),
            grouping: None,
            filter_panel: None,
            covered: px(0.),
            opens_filters,
            more_filters,
            followed: None,
            focus,
            had_focus: false,
            has_ring: false,
            revealing: 0,
            is_sideways: false,
            marks: HashMap::new(),
            menu_of: None,
            selected_bounds: Rc::default(),
            dragging: drag::Dragging::default(),
            creating: create::Creating::default(),
            rows_in_hand: None,
            boundary: None,
            has_row_news: false,
            scrolled_rows: None,
            editing_row: None,
            groups: backlog::Groups::new(cx),
            is_full: false,
            has_insights: false,
            releases: None,
            sprints: sprints::Sprints::default(),
            is_team: false,
            standup_choices,
            next_focus: cx.focus_handle(),
            _looking_away: looking_away,
            _reading: Task::ready(()),
            _ticking: ticking,
            _typing: typing,
            _filtering: filtering,
        };
        area.read_index(cx);
        area
    }

    /// Reads the facts of all work items, away from the screen. What changes in the meantime is
    /// read again afterwards.
    fn read_index(&mut self, cx: &mut Context<Self>) {
        let (path, key) = (self.db_path.clone(), self.db_key.clone());
        let copy = self.copy.reader();
        let ahead = cx.has_global::<ReadAhead>();
        let ahead = ahead.then(|| cx.remove_global::<ReadAhead>());
        let reading = cx.background_spawn(async move {
            // Inside `read`, so the local copy doesn't close before the thread is done with it.
            copy.read(|| match ahead.and_then(|ahead| ahead.index_of(&path)) {
                Some(index) => Ok(index),
                None => Index::load(&Store::open(&path, &key)?),
            })
            .transpose()
        });
        self._reading = cx.spawn(async move |this, cx| {
            let index = reading.await;
            let _ = this.update(cx, |this, cx| this.index_is_read(index, cx));
        });
    }

    fn index_is_read(&mut self, index: Result<Option<Index>, StoreError>, cx: &mut Context<Self>) {
        match index {
            Ok(Some(index)) => {
                self.index = Some(index);
                self.version += 1;
                self.refresh(cx);
            }
            // The local copy was closed.
            Ok(None) => {}
            Err(error) => self.unreadable = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Shows this board or its backlog from the local copy, and has sync keep it fresh.
    pub fn open(&mut self, board_id: &str, is_backlog: bool, cx: &mut Context<Self>) {
        let was_backlog = self.is_backlog;
        let is_same = self.open.as_ref().is_some_and(|open| open.id == board_id);
        if is_same && was_backlog != is_backlog {
            self.end_typing(cx);
        }
        self.is_backlog = is_backlog;
        if let Some(open) = self.open.as_mut().filter(|open| open.id == board_id) {
            if was_backlog != is_backlog {
                open.opened = Some(Instant::now());
                open.set_aside(is_backlog);
                self.menu = None;
                self.let_go();
                // What is typed is for a place that isn't on the screen any more.
                self.creating.adding = None;
                self.groups.naming = None;
                self.followed = None;
                self.refresh(cx);
            }
            return;
        }
        self.put_away(cx);
        self.beside = None;
        self.watches_other = false;
        let kept = self.kept.iter().position(|open| open.id == board_id);
        self.open = Some(match kept.map(|at| self.kept.remove(at)) {
            Some(open) => Open {
                is_stale: true,
                watched: None,
                cards: None,
                failed: None,
                opened: Some(Instant::now()),
                ..open
            },
            None => Open {
                id: board_id.into(),
                is_stale: true,
                settings: None,
                view: BoardView::default(),
                answers: Answers::default(),
                board: None,
                columns: Vec::new(),
                lanes: lanes::Lanes::new(),
                backlog: backlog::Shown::new(),
                scroll: ScrollHandle::new(),
                watched: None,
                cards: None,
                failed: None,
                selection: Selection::default(),
                expanded: HashSet::new(),
                linked: HashMap::new(),
                opened: Some(Instant::now()),
                adding: None,
                standup: None,
            },
        });
        if let Some(open) = &mut self.open {
            open.set_aside(is_backlog);
            self.creating.adding = open.adding.take();
        }
        self.refresh(cx);
    }

    /// For when another screen is open, or there is no board to show any more. `beside` is the
    /// board that this screen is about, when it needs that fresh.
    pub fn close(&mut self, beside: Option<&str>, cx: &mut Context<Self>) {
        let was_open = self.put_away(cx);
        let is_other = self.beside.as_ref().map(|it| &*it.id) != beside;
        if !was_open && !is_other {
            return;
        }
        self.beside = beside.map(|id| Beside {
            id: id.into(),
            watched: None,
            is_stale: true,
            // Sync doesn't say it again for a while.
            failed: self
                .kept
                .iter()
                .find(|open| open.id == id)
                .and_then(|open| open.failed.clone()),
            more: Vec::new(),
        });
        match beside {
            None => cx.emit(BoardEvent::Watch(None)),
            Some(_) => self.refresh(cx),
        }
        cx.notify();
    }

    /// Has Jira answer these queries too, for a screen about this board that narrows its work.
    pub fn ask_too(&mut self, board: &str, more: Vec<String>, cx: &mut Context<Self>) {
        let beside = self.beside.as_mut().filter(|it| it.id == board);
        if let Some(beside) = beside.filter(|it| it.more != more) {
            (beside.more, beside.is_stale) = (more, true);
            self.refresh(cx);
        }
    }

    /// Why Jira didn't give the board that the open screen is about.
    pub fn failure(&self) -> Option<&str> {
        self.beside.as_ref()?.failed.as_deref()
    }

    /// Asks Jira again for the board that the open screen is about.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        self.connection = Connection::Fine;
        if let Some(beside) = &mut self.beside {
            beside.failed = None;
            cx.emit(BoardEvent::Watch(beside.watched.clone()));
        }
        cx.notify();
    }

    /// Has sync keep the board fresh that the open screen is about, with the same questions as
    /// when that board itself is open.
    fn watch_beside(
        &self,
        beside: &mut Beside,
        store: &Store,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        let id = &beside.id;
        let (asks, spaces) = match (store.board_settings(id)?, &self.index, &self.names) {
            (None, ..) => (Vec::new(), Vec::new()),
            (Some(settings), Some(index), Some(names)) => {
                let (view, answers) = (store.board_view(id)?, store.board_answers(id)?);
                let now = (self.clock)();
                let mut board = board::build(&settings, &view, index, names, &answers, now);
                let more = beside.more.iter().filter(|it| !board.asks.contains(it));
                let more: Vec<_> = more.cloned().collect();
                board.asks.extend(more);
                (board.asks, board.spaces)
            }
            _ => return Ok(()),
        };
        beside.is_stale = false;
        let id = id.clone();
        let watch = OpenBoard { id, asks, spaces };
        if beside.watched.as_ref() != Some(&watch) {
            beside.watched = Some(watch.clone());
            cx.emit(BoardEvent::Watch(Some(watch)));
        }
        Ok(())
    }

    /// Has sync keep a board fresh that another screen shows.
    pub fn watch(&mut self, board: OpenBoard, cx: &mut Context<Self>) {
        self.watches_other = true;
        cx.emit(BoardEvent::Watch(Some(board)));
    }

    /// For when that screen isn't open any more.
    pub fn stop_watching(&mut self, cx: &mut Context<Self>) {
        if mem::take(&mut self.watches_other) {
            cx.emit(BoardEvent::Watch(None));
        }
    }

    /// What someone was typing in a filter is for this screen, and not for the next one.
    fn end_typing(&mut self, cx: &mut Context<Self>) {
        self.end_filters(cx);
        let typed = self.more_filters.update(cx, |bar, cx| bar.close(cx));
        if let Some(filter) = typed {
            self.filter(filter, cx);
        }
    }

    /// Keeps where someone is on the open board. Tells whether there was one.
    fn put_away(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_queries(cx);
        self.menu = None;
        self.end_typing(cx);
        self.let_go();
        let creating = mem::take(&mut self.creating);
        let Some(mut open) = self.open.take() else {
            return false;
        };
        open.adding = creating.adding;
        if self.kept.len() >= KEPT {
            let is_free = |open: &Open| !self.in_tabs.contains(&open.id);
            let mut all = self.kept.iter();
            // One with a stand-up stays as long as it can.
            let oldest = all.position(|open| open.standup.is_none() && is_free(open));
            if let Some(oldest) = oldest.or_else(|| self.kept.iter().position(is_free)) {
                self.kept.remove(oldest);
            }
        }
        self.kept.push(open);
        true
    }

    /// The facts of all work items. `None` until they are read. In a plan they have its changes.
    pub fn index(&self) -> Option<&Index> {
        self.over.as_deref().or(self.index.as_ref())
    }

    /// The same without the changes of a plan.
    pub fn index_outside_plans(&self) -> Option<&Index> {
        self.index.as_ref()
    }

    /// There is no index, and waiting doesn't bring one.
    pub fn has_no_index(&self) -> bool {
        self.index.is_none() && self.unreadable.is_some()
    }

    #[cfg(test)]
    pub fn lose_index(&mut self, cx: &mut Context<Self>) {
        (self.index, self.unreadable) = (None, Some("Damaged".into()));
        cx.notify();
    }

    /// Lays the work items of a plan over the others, or takes them away.
    pub fn lay_over(&mut self, over: Option<Arc<Index>>) {
        if self.over.as_ref().map(Arc::as_ptr) != over.as_ref().map(Arc::as_ptr) {
            self.laid += 1;
        }
        self.over = over;
    }

    /// What the site calls things. `None` until the first refresh.
    pub fn names(&self) -> Option<&Names> {
        self.names.as_deref()
    }

    /// The same, for work on another thread.
    pub fn shared_names(&self) -> Option<Arc<Names>> {
        self.names.clone()
    }

    /// A number that changes when [`index`](Self::index) or [`names`](Self::names) does.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The same, also when a plan is laid over the index or taken away.
    pub fn version_with_plans(&self) -> (u64, u64) {
        (self.version, self.laid)
    }

    /// Whether Jira can't be asked now.
    pub fn is_offline(&self) -> bool {
        self.questions.is_none() || self.connection != Connection::Fine
    }

    #[cfg(test)]
    pub fn set_questions(&mut self, questions: Option<Arc<dyn Questions>>) {
        self.questions = questions;
    }

    #[cfg(test)]
    pub fn search_field(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Whether the first copy of the site is still coming in.
    pub fn is_copying(&self) -> bool {
        self.is_copying
    }

    /// The cards, while those are on the screen.
    pub fn board(&self) -> Option<&Board> {
        let open = self.open.as_ref().filter(|_| !self.is_backlog)?;
        open.board.as_ref()
    }

    /// What there is to filter on, on the board or its backlog.
    fn options(&self) -> Option<&board::FilterOptions> {
        let backlog = self.page().map(|page| &page.options);
        backlog.or_else(|| Some(&self.board()?.options))
    }

    /// Ids of the spaces with work items here.
    fn spaces_here(&self) -> &[String] {
        let backlog = self.page().map(|page| &page.spaces);
        let spaces = backlog.or_else(|| Some(&self.board()?.spaces));
        spaces.map_or(&[], Vec::as_slice)
    }

    /// Whether there are insights about what is on the screen: about every board, and about a
    /// backlog with sprints.
    pub fn can_have_insights(&self) -> bool {
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        settings.is_some_and(|it| !self.is_backlog || it.kind.has_sprints())
    }

    /// What the insights are about.
    pub fn looked(&self) -> Option<Looked> {
        let open = self.open.as_ref()?;
        let settings = open.settings.as_ref();
        let has_sprints = settings.is_some_and(|it| it.kind.has_sprints());
        let cards = open.cards.as_ref().filter(|_| !has_sprints);
        Some(Looked {
            board: open.id.clone(),
            is_backlog: self.is_backlog,
            view: BoardView {
                filters: open.view.filters.clone(),
                subtasks: open.view.subtasks,
                ..BoardView::default()
            },
            cards: cards.cloned().unwrap_or_default(),
        })
    }

    /// What Jira said about the queries of the open board.
    pub fn answers(&self) -> Answers {
        let open = self.open.as_ref();
        open.map(|open| open.answers.clone()).unwrap_or_default()
    }

    fn notes_here(&self) -> Option<&[Note]> {
        let backlog = self.page().map(|page| &page.notes);
        let notes = backlog.or_else(|| Some(&self.board()?.notes))?;
        Some(notes)
    }

    /// What this board can release. `None` when it doesn't do that.
    pub fn finished(&self) -> Option<Finished> {
        let (open, space) = (self.open.as_ref()?, self.releases.as_ref()?);
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let settings = open.settings.as_ref()?;
        // A sprint is what finishes work on the others.
        if settings.kind.has_sprints() {
            return None;
        }
        let view = BoardView {
            filters: Filters::default(),
            ..open.lasting_view()
        };
        let now = (self.clock)();
        let board = board::build(settings, &view, index, names, &open.answers, now);
        Some(releases::finished(&board, settings, index, names, space))
    }

    /// Changes how this person looks at the open board, and remembers it.
    pub fn change_view(&mut self, change: impl FnOnce(&mut BoardView), cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let on_cards = |view: &BoardView| {
            let on = [view.estimate, view.links, view.covers, view.development];
            (view.fields.clone(), view.hidden.clone(), view.days, on)
        };
        let before = on_cards(&open.view);
        open.opened = Some(Instant::now());
        change(&mut open.view);
        if on_cards(&open.view) != before {
            // Cards outside the view get another height too.
            let columns = open.columns.iter().map(|column| &column.list);
            columns
                .chain([&open.lanes.list])
                .for_each(ListState::remeasure);
        }
        if !open.view.links {
            // The button that closes them is gone.
            open.linked.clear();
        }
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.set_board_view(&open.id, &open.lasting_view()),
            None => Ok(()),
        };
        match saved {
            Ok(()) => self.refresh(cx),
            Err(error) => {
                self.unreadable = Some(error.to_string());
                cx.notify();
            }
        }
    }

    /// Marks a card, or a sub-task in one.
    pub fn select(&mut self, card: Option<u64>, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        open.selection.only(card);
        if let Some(id) = card {
            cx.emit(BoardEvent::Selected(id));
        }
        cx.notify();
    }

    /// Adds a card to what is selected or takes it out, or selects everything up to it.
    pub(crate) fn select_more(&mut self, card: u64, up_to: bool, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let fits = match up_to {
            true => {
                let order = match self.is_backlog {
                    true => open.backlog.items(false),
                    false => open.order_around(card),
                };
                open.selection.extend(&order, card)
            }
            false => open.selection.flip(card),
        };
        if !fits {
            cx.emit(BoardEvent::Say(selection::TOO_MANY.into()));
        }
        cx.emit(BoardEvent::Extended);
        cx.notify();
    }

    /// A click on a card, or on a sub-task in one.
    fn click_card(&mut self, card: u64, with: Modifiers, cx: &mut Context<Self>) {
        if let Some(how) = InTab::of(with, cx) {
            return cx.emit(BoardEvent::InTab(card, how));
        }
        match with.shift || with.alt {
            true => self.select_more(card, with.shift, cx),
            false => {
                self.select(Some(card), cx);
                // The panel takes room that this card can be in.
                if !self.is_backlog {
                    self.reveal_column_of_selected(cx);
                }
            }
        }
    }

    /// With `JIRST_TIMING=1`, prints how long after this moment the board is drawn.
    pub fn time_since(&mut self, start: Instant) {
        if let Some(open) = &mut self.open {
            open.opened = Some(start);
        }
    }

    /// Everything that is selected. The last one is where someone is.
    pub fn selected(&self) -> &[u64] {
        self.open.as_ref().map_or(&[], |open| open.selection.ids())
    }

    /// Where someone is: the last one that they selected.
    pub fn current(&self) -> Option<u64> {
        self.open.as_ref()?.selection.last()
    }

    /// Whether this work item has the flag that everyone sees.
    pub fn is_flagged(&self, item: u64) -> bool {
        let field = self.names.as_deref().and_then(Names::flag_field);
        let item = self.index.as_ref().and_then(|index| index.item(item));
        let flag = item.zip(field).and_then(|(item, field)| item.get(field));
        matches!(flag, Some(Fact::Items(_)))
    }

    /// Where the selected card is. `None` when it isn't on the screen.
    pub fn selected_bounds(&self) -> Option<Bounds<Pixels>> {
        self.shows_selected().then(|| self.selected_bounds.get())?
    }

    pub fn mark(&self, item: u64) -> Option<&SharedString> {
        self.marks.get(&item)
    }

    #[cfg(test)]
    pub fn menu_of(&self) -> Option<u64> {
        self.menu_of
    }

    /// The menu of a card, a sub-task or a row opened.
    pub fn menu_opened(&mut self, item: u64, cx: &mut Context<Self>) {
        self.menu_of = Some(item);
        cx.notify();
    }

    /// That menu closed.
    pub fn menu_closed(&mut self, cx: &mut Context<Self>) {
        if self.menu_of.take().is_some() {
            cx.notify();
        }
    }

    pub fn set_marks(&mut self, marks: HashMap<u64, SharedString>, cx: &mut Context<Self>) {
        if self.marks != marks {
            self.marks = marks;
            cx.notify();
        }
    }

    /// Shows what this person changed, without the rest that news from sync gets. A newer choice
    /// also changes what a dropped card waits for.
    pub fn show_changes(
        &mut self,
        item: u64,
        key: Option<String>,
        change: Option<&Change>,
        cx: &mut Context<Self>,
    ) {
        self.show_all_changes(change.map(|change| (item, change)), key, cx);
    }

    /// The same for several, with the keys of all of them.
    pub fn show_all_changes<'a>(
        &mut self,
        changes: impl IntoIterator<Item = (u64, &'a Change)>,
        keys: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        for (item, change) in changes {
            match change {
                Change::Status { .. } => _ = self.moved(item),
                Change::Rank { .. } => self.ranked(item),
                Change::OnBoard { board, .. } => {
                    if let Some(open) = self.open.as_mut().filter(|open| open.id == *board) {
                        open.is_stale = true;
                    }
                }
                _ => {}
            }
        }
        self.changed.extend(keys);
        self.refresh(cx);
        // Sync says at once that it sends the first one.
        self.rest(cx);
    }

    /// Whether a work item is on the board, as a card or in one.
    pub fn has_card(&self, item: u64) -> bool {
        let cards = self.open.as_ref().and_then(|open| open.cards.as_ref());
        cards.is_some_and(|cards| cards.contains(&item))
    }

    /// Whether the cards of a board are on the screen.
    pub fn has_cards(&self) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|open| open.cards.is_some())
    }

    /// Whether the filters of this person are on.
    pub fn is_filtered(&self) -> bool {
        self.open.as_ref().is_some_and(Open::is_filtered)
    }

    /// The name of the column that has a status.
    pub fn column_of(&self, status: &str) -> Option<SharedString> {
        let settings = self.open.as_ref()?.settings.as_ref()?;
        let mut columns = settings.columns.iter();
        let column = columns.find(|it| it.statuses.iter().any(|it| it == status))?;
        Some(column.name.clone().into())
    }

    /// Jira gave a new work item its real id and key, and what someone does with it goes on.
    pub fn is_real(&mut self, was: u64, id: u64, key: &str, cx: &mut Context<Self>) {
        for open in self.open.iter_mut().chain(&mut self.kept) {
            open.selection.is_real(was, id);
            if open.expanded.remove(&was) {
                open.expanded.insert(id);
            }
            if let Some(links) = open.linked.remove(&was) {
                open.linked.insert(id, links);
            }
            if let Some(adding) = &mut open.adding {
                adding.is_real(was, id);
            }
            // Someone can filter on an epic that Jira doesn't have yet.
            let (old, new) = (Some(was.to_string()), Some(id.to_string()));
            let before = open.standup.as_mut().map(|it| &mut it.before);
            let mut has_it = false;
            for filters in [&mut open.view.filters].into_iter().chain(before) {
                for parent in filters.parents.iter_mut().filter(|it| **it == old) {
                    parent.clone_from(&new);
                    has_it = true;
                }
                // Such as "Parent is not".
                for filter in &mut filters.more {
                    let (Test::Any(all) | Test::NoneOf(all)) = &mut filter.test else {
                        continue;
                    };
                    let ids = all.iter_mut().flatten().flat_map(|it| &mut it.ids);
                    for it in ids.filter(|it| Some(&**it) == old.as_ref()) {
                        *it = id.to_string();
                        has_it = true;
                    }
                }
            }
            if has_it
                && let Some(store) = self.copy.store.borrow_mut().as_mut()
                && let Err(error) = store.set_board_view(&open.id, &open.lasting_view())
            {
                self.unreadable = Some(error.to_string());
            }
        }
        self.groups.is_real(was, id);
        if let Some(adding) = &mut self.creating.adding {
            adding.is_real(was, id);
        }
        self.dragging.is_real(was, id, key);
        self.changed.extend([edits::new_key(was), key.to_string()]);
        self.refresh_soon(cx);
    }

    /// The people that work in a space is assigned to, by name.
    pub fn people_in(&self, space: &str) -> Vec<Person> {
        let items = self.index.iter().flat_map(Index::iter);
        let items = items.filter(|it| it.key.rsplit_once('-').is_some_and(|(at, _)| at == space));
        let people: HashMap<&str, &Named> = items
            .filter_map(|it| it.first("assignee"))
            .map(|it| (&*it.id, it))
            .collect();
        let mut people: Vec<Person> = people
            .into_values()
            .map(|it| Person {
                id: it.id.to_string(),
                name: it.name.to_string(),
                email: None,
            })
            .collect();
        people.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
        people
    }

    /// The open board and the field of its estimate, when this work item is a card on it. Only
    /// scrum boards have one.
    pub fn estimate_of(&self, item: u64) -> Option<(String, String)> {
        let open = self.open.as_ref()?;
        let settings = open.settings.as_ref()?;
        let field = settings.estimate.clone()?;
        let mut cards = open.cards.iter().flatten();
        let is_here = settings.kind == board::BoardKind::Scrum && cards.any(|card| *card == item);
        is_here.then(|| (open.id.clone(), field))
    }

    /// The changes that give work items a place in the order of the board, one after the other.
    pub fn rank_changes(&self, items: &[u64], place: edits::Place) -> Vec<(u64, Change)> {
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        let field = settings.map(|it| &*it.rank_field);
        // A list can be open without a board.
        let field = field.or_else(|| self.names.as_ref()?.rank_field());
        let changes = field
            .zip(self.index())
            .and_then(|(field, index)| rank::changes(field, items, place, index));
        changes.unwrap_or_default()
    }

    pub fn on_sync(&mut self, event: &SyncEvent, cx: &mut Context<Self>) {
        let was = (self.is_copying, self.connection);
        // The same moments as in the status bar.
        match event {
            SyncEvent::ReferencesChanged
            | SyncEvent::WorkItemsChanged { .. }
            | SyncEvent::HistoryChanged { .. }
            | SyncEvent::Created { .. }
            | SyncEvent::BoardChanged { .. }
            | SyncEvent::BoardFailed { .. }
            | SyncEvent::DashboardChanged { .. }
            | SyncEvent::NoteShows { .. }
            | SyncEvent::ChooseSpaces => {}
            SyncEvent::Offline => self.connection = Connection::Offline,
            SyncEvent::SignInNeeded => self.connection = Connection::SignInNeeded,
            _ => self.connection = Connection::Fine,
        }
        let open = self.open.as_mut();
        match event {
            SyncEvent::ReferencesChanged => {
                self.names_are_stale = true;
                self.refresh_soon(cx);
            }
            SyncEvent::WorkItemsChanged { keys } => {
                self.changed.extend_from_slice(keys);
                self.refresh_soon(cx);
            }
            SyncEvent::HistoryChanged { items, .. } => {
                // Cards say how long they are in their column.
                let index = self.index.as_ref();
                let items = items.iter().filter_map(|id| index?.item(*id));
                self.changed.extend(items.map(|item| item.key.to_string()));
                self.refresh_soon(cx);
            }
            SyncEvent::BoardChanged { id }
                if self.beside.as_ref().is_some_and(|beside| beside.id == *id) =>
            {
                if let Some(beside) = &mut self.beside {
                    beside.failed = None;
                    beside.is_stale = true;
                }
                self.names_are_stale = true;
                self.refresh_soon(cx);
            }
            SyncEvent::BoardChanged { id } => {
                if let Some(open) = open.filter(|open| open.id == *id) {
                    open.failed = None;
                    open.is_stale = true;
                    self.names_are_stale = true;
                    self.refresh_soon(cx);
                }
            }
            SyncEvent::BoardFailed { id, reason } => {
                if let Some(open) = open.filter(|open| open.id == *id) {
                    open.failed = Some(reason.clone());
                    cx.notify();
                }
                if let Some(beside) = self.beside.as_mut().filter(|it| it.id == *id) {
                    beside.failed = Some(reason.clone());
                    cx.notify();
                }
            }
            SyncEvent::Progress { .. } => self.is_copying = true,
            SyncEvent::Synced { .. } => self.is_copying = false,
            _ => {}
        }
        if was != (self.is_copying, self.connection) {
            self.covers.try_again();
            cx.notify();
        }
    }

    /// Refreshes now, or in a moment if that just happened.
    fn refresh_soon(&mut self, cx: &mut Context<Self>) {
        if self.resting.is_some() {
            self.changed_meanwhile = true;
            return;
        }
        self.refresh(cx);
        self.rest(cx);
    }

    /// What comes from sync shows a moment later, so this is drawn first.
    fn rest(&mut self, cx: &mut Context<Self>) {
        self.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| {
                this.resting = None;
                if mem::take(&mut this.changed_meanwhile) {
                    this.refresh_soon(cx);
                }
            });
        }));
    }

    /// Brings the index and the open board up to date with the local copy.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.holds_back(cx) {
            return;
        }
        match self.try_refresh(cx) {
            Err(error) => self.unreadable = Some(error.to_string()),
            // Without the index there is nothing to show, so its error stays.
            Ok(()) if self.index.is_none() => {}
            Ok(()) => self.unreadable = None,
        }
        self.ask_column_agents(cx);
        cx.notify();
    }

    fn try_refresh(&mut self, cx: &mut Context<Self>) -> Result<(), StoreError> {
        let copy = self.copy.store.borrow();
        let Some(store) = copy.as_ref() else {
            return Ok(());
        };
        if let Some(open) = &mut self.open
            && open.is_stale
        {
            open.settings = store.board_settings(&open.id)?;
            open.take_view(store.board_view(&open.id)?);
            open.answers = store.board_answers(&open.id)?;
            open.is_stale = false;
        }
        if let Some(index) = &mut self.index {
            if !self.changed.is_empty() || self.names_are_stale {
                self.version += 1;
                // What Jira has to be asked depends on what is here.
                if let Some(beside) = &mut self.beside {
                    beside.is_stale = true;
                }
            }
            index.reload(store, &self.changed)?;
            self.changed.clear();
            if self.names_are_stale {
                self.names = Some(Arc::new(Names::load(store, &self.account_id)?));
                self.words = store.jql_words()?;
                self.followed = None;
                self.names_are_stale = false;
            }
        }
        if let Some(mut beside) = self.beside.take() {
            let watched = match beside.is_stale {
                true => self.watch_beside(&mut beside, store, cx),
                false => Ok(()),
            };
            self.beside = Some(beside);
            watched?;
        }
        let Some(mut open) = self.open.take() else {
            return Ok(());
        };
        self.show_board(&mut open, cx);
        if !self.is_backlog {
            self.refresh_links(&mut open);
        }
        self.open = Some(open);
        self.creating.spaces = create::spaces_to_create(store, self.spaces_here())?;
        let spaces = match self.spaces_here() {
            // Nothing is on it yet.
            [] => self.sprints.space.as_slice(),
            spaces => spaces,
        };
        self.sprints.may = store.may_sprints(spaces)?;
        Ok(())
    }

    fn show_board(&self, open: &mut Open, cx: &mut Context<Self>) {
        let (mut asks, mut spaces) = (Vec::new(), Vec::new());
        if self.is_backlog {
            let Some(tell) = self.show_backlog(open, cx) else {
                return;
            };
            (asks, spaces) = tell;
        } else if let Some(settings) = &open.settings {
            let (Some(index), Some(names)) = (&self.index, &self.names) else {
                // Not telling sync yet: it deletes the answers to queries that nobody asks.
                return;
            };
            let now = (self.clock)();
            let mut board = board::build(settings, &open.view, index, names, &open.answers, now);
            self.put_waiting(&open.id, &mut board);
            (asks, spaces) = (board.asks.clone(), board.spaces.clone());
            // Without swimlanes there is one lane, or none.
            let columns = match (open.view.swimlanes, board.lanes.as_slice()) {
                (Swimlanes::None, [lane]) => lane.cells.clone(),
                _ => vec![Vec::new(); board.columns.len()],
            };
            let names = |board: &Board| -> Vec<String> {
                board.columns.iter().map(|it| it.name.clone()).collect()
            };
            if open.board.as_ref().map(names) != Some(names(&board)) {
                open.columns = columns.iter().map(|_| Column::new()).collect();
            }
            for (column, cards) in open.columns.iter_mut().zip(columns) {
                column.show(cards);
            }
            open.lanes.show(open.board.as_ref(), &board, &open.view);
            let cells = board
                .lanes
                .iter()
                .flat_map(|lane| lane.cells.iter().flatten());
            let subtasks = cells.clone().flat_map(|card| card.subtasks.iter().copied());
            let cards: Vec<u64> = cells.clone().map(|card| card.id).chain(subtasks).collect();
            open.follow_selection(&board, &cards);
            if open.cards.as_ref() != Some(&cards) {
                cx.emit(BoardEvent::Cards(cards.clone()));
                open.cards = Some(cards);
            }
            if let Some(standup) = &mut open.standup {
                standup.meet(&board.people);
            }
            open.board = Some(board);
        }
        let watch = OpenBoard {
            id: open.id.clone(),
            asks,
            spaces,
        };
        if open.watched.as_ref() != Some(&watch) {
            open.watched = Some(watch.clone());
            cx.emit(BoardEvent::Watch(Some(watch)));
        }
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::TryAgain if self.unreadable.is_some() => {
                self.unreadable = None;
                match self.index {
                    None => self.read_index(cx),
                    Some(_) => self.refresh(cx),
                }
            }
            Action::TryAgain => {
                self.connection = Connection::Fine;
                if let Some(open) = &mut self.open {
                    open.failed = None;
                    // The same again is a new try for sync.
                    cx.emit(BoardEvent::Watch(open.watched.clone()));
                }
            }
            Action::OpenInBrowser => {
                if let Some(open) = &self.open {
                    cx.open_url(&board_url(&self.site, &open.id));
                }
            }
            Action::ShowEpics => self.change_view(|view| view.epics = Some(true), cx),
            Action::HideSide => self.change_view(|view| view.backlog.panel = None, cx),
            Action::ShowFinished => {
                self.change_view(|view| view.hide_done_after = HideDone::Never, cx)
            }
            Action::ClearFilters => self.change_view(|view| view.filters = Filters::default(), cx),
            Action::GoToBacklog => cx.emit(BoardEvent::Backlog),
        }
        cx.notify();
    }

    /// Why there are no cards. `None` when there are, and while the index is being read.
    fn nothing(&self) -> Option<Nothing> {
        const TRY: &[Action] = &[Action::TryAgain];
        const BOTH: &[Action] = &[Action::TryAgain, Action::OpenInBrowser];
        let nothing = |title, text: &str, actions| {
            Some(Nothing {
                title,
                text: text.into(),
                actions,
            })
        };
        let open = self.open.as_ref()?;
        if let Some(reason) = &self.unreadable {
            return nothing("Jirst can't read this board", reason, TRY);
        }
        let Some(settings) = &open.settings else {
            let first = "Jirst hasn't opened this board before";
            return match (self.connection, &open.failed) {
                (Connection::Offline, _) => nothing(first, "It needs a connection once.", TRY),
                (Connection::SignInNeeded, _) => {
                    nothing(first, "Sign in again to get it from Jira.", &[])
                }
                (_, Some(reason)) => nothing("Jira can't open this board", reason, BOTH),
                _ => nothing("Getting this board from Jira", "This takes a moment.", &[]),
            };
        };
        // The filter of the board itself is the query "".
        for note in self.notes_here()? {
            match note {
                Note::NeedsJira { jql, part } if jql.is_empty() => {
                    let text = match part.is_empty() {
                        true => "Jirst can't read this filter itself.".into(),
                        false => format!("Jirst can't answer {part} itself."),
                    };
                    return match self.connection {
                        Connection::Fine => {
                            let title = "Waiting for Jira to answer this board's filter";
                            nothing(title, &text, &[])
                        }
                        Connection::SignInNeeded => {
                            let title = "Jira has to answer this board's filter";
                            nothing(title, "Sign in again to get the cards.", &[])
                        }
                        Connection::Offline => {
                            let title = "Jira has to answer this board's filter, and there is no connection";
                            nothing(title, &text, TRY)
                        }
                    };
                }
                Note::Refused { jql, message } if jql.is_empty() => {
                    let title = "Jira doesn't accept this board's filter";
                    return nothing(title, message, BOTH);
                }
                _ => {}
            }
        }
        if let Some(page) = self.page() {
            return self.no_backlog(page);
        }
        let board = self.board()?;
        let sum = |count: fn(&board::ColumnHead) -> usize| -> usize {
            board.columns.iter().map(count).sum()
        };
        let total = sum(|column| column.total);
        if total > 0 && sum(|column| column.shown) == 0 {
            let text = match total {
                1 => "There is 1 card without them.".into(),
                total => format!("There are {} cards without them.", thousands(total as u64)),
            };
            return nothing(
                "No cards match your filters",
                &text,
                &[Action::ClearFilters],
            );
        }
        if total > 0 || board.hidden_done > 0 {
            return None;
        }
        if self.is_copying {
            let text = "The cards of this board show up here by themselves.";
            return nothing("Still copying work items", text, &[]);
        }
        if settings.kind.has_sprints() && settings.active_sprints().next().is_none() {
            let text = "Cards show up here when someone starts a sprint.";
            return nothing("No active sprint", text, &[Action::GoToBacklog]);
        }
        let text = "Work items that match the filter of this board show up here by themselves.";
        nothing("No work items on this board", text, &[])
    }

    /// What differs from Jira, and what is wrong.
    fn notes(&self, now: DateTime<Utc>) -> Vec<NoteLine> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let mut lines: Vec<NoteLine> = Vec::new();
        // Several queries can give the same line. Then it comes once, about all of them.
        let mut add = |text: String, detail: &str, is_problem, action| match lines
            .iter_mut()
            .find(|line| line.text == text)
        {
            Some(line) => line.detail = format!("{}\n{detail}", line.detail),
            None => lines.push(NoteLine {
                text,
                detail: detail.into(),
                is_problem,
                action,
            }),
        };
        if let (Some(_), Some(reason)) = (&open.settings, &open.failed) {
            let text = "Jirst couldn't refresh this board. It may be out of date.";
            add(text.into(), reason, true, Some(Action::TryAgain));
        }
        let Some(notes) = self.notes_here() else {
            return lines;
        };
        if self.is_side_waiting() {
            let what = match self.side() {
                Some(SidePanel::Versions) => "versions",
                _ => "epics",
            };
            let text =
                format!("No room for the {what}. Close another panel or make the window wider.");
            add(text, "", false, Some(Action::HideSide));
        }
        if self.is_copying {
            let text = "Still copying work items. Some cards may be missing.";
            add(text.into(), "", false, None);
        }
        let answered = notes.iter().filter_map(|note| match note {
            Note::AnsweredByJira { part, at } => Some((part.as_str(), *at)),
            _ => None,
        });
        let answered: Vec<_> = answered.collect();
        if let Some(oldest) = answered.iter().map(|(_, at)| *at).min() {
            let text = format!("Jira answered part of this board {}", ago(oldest, now));
            for (part, _) in &answered {
                let part = if part.is_empty() {
                    "A whole filter"
                } else {
                    part
                };
                add(text.clone(), part, false, None);
            }
        }
        // Otherwise the last column or the end of the swimlanes says this.
        let last = self.board().and_then(|board| board.columns.last());
        let hidden_done = self.board().map_or(0, |board| board.hidden_done);
        if hidden_done > 0
            && open.view.swimlanes == Swimlanes::None
            && last.is_some_and(|it| open.view.collapsed_columns.contains(&it.name))
        {
            let text = hidden_text(hidden_done);
            add(text, "", false, Some(Action::ShowFinished));
        }
        for note in notes {
            match note {
                Note::AnsweredByJira { .. } => {}
                // Instead of the cards.
                Note::NeedsJira { jql, .. } | Note::Refused { jql, .. } if jql.is_empty() => {}
                Note::NeedsJira { jql, .. } => {
                    let text = "Waiting for Jira to answer a filter";
                    add(text.into(), jql, false, None);
                }
                Note::Refused { jql, message } => {
                    let detail = format!("{jql}\n{message}");
                    add("Jira doesn't accept a filter".into(), &detail, true, None);
                }
                // Instead of the lists.
                Note::BacklogUnknown if self.is_backlog => {}
                Note::BacklogUnknown => {
                    let text = "Jira doesn't share which cards are in the backlog, so they are \
                                all here";
                    add(text.into(), "", false, None);
                }
                Note::EpicsLeftOut { count } => {
                    let text = match count {
                        1 => "1 epic isn't shown".into(),
                        count => format!("{count} epics aren't shown"),
                    };
                    let detail = "Jira doesn't share whether this board shows its epics as cards.";
                    add(text, detail, false, Some(Action::ShowEpics));
                }
                Note::OnlyCopiedSpaces => {
                    let text = "Only the spaces you copied are here";
                    add(text.into(), "", false, None);
                }
                Note::NotCopied { count } => {
                    let text = match count {
                        1 => "1 work item isn't copied yet".into(),
                        count => format!("{count} work items aren't copied yet"),
                    };
                    add(text, "", false, None);
                }
                Note::HiddenValues { field } => {
                    let detail = "Jira can find an old value of a field that a work item doesn't \
                                  show any more. Jirst can't see those.";
                    let text = format!("A filter looks at {field}. A few cards can differ.");
                    add(text, detail, false, None);
                }
            }
        }
        lines
    }

    fn toggle_column(&mut self, name: &str, cx: &mut Context<Self>) {
        self.change_view(|view| flip(&mut view.collapsed_columns, name.into()), cx);
    }

    /// A collapsed column opens wherever you click it.
    fn opens_column(
        &self,
        part: Stateful<Div>,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let head = self.board().and_then(|board| board.columns.get(at));
        let name = head.map(|head| head.name.clone()).unwrap_or_default();
        part.hover(|part| part.bg(cx.roles().hover))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_column(&name, cx)))
    }

    fn button(&self, action: Action, cx: &mut Context<Self>) -> Button {
        // The last one is for screen readers, where a button stands on its own.
        let (id, label, name) = match action {
            Action::TryAgain => ("try-again", "Try again", "Try again"),
            Action::OpenInBrowser => ("open-in-browser", "Open in browser", "Open in browser"),
            Action::ShowEpics => ("show-epics", "Show them", "Show epics"),
            Action::ShowFinished => ("show-finished", "Show", "Show finished work items"),
            Action::ClearFilters => ("clear-filters", "Clear filters", "Clear filters"),
            Action::GoToBacklog => ("go-to-backlog", "Go to backlog", "Go to backlog"),
            Action::HideSide => match self.side() {
                Some(SidePanel::Versions) => ("hide-side", "Hide versions", "Hide versions"),
                _ => ("hide-side", "Hide epics", "Hide epics"),
            },
        };
        let act = cx.listener(move |this, _, window: &mut Window, cx| {
            this.act(action, cx);
            // The button is gone, and Tab would start again at the top of the window.
            if action == Action::ClearFilters && window.last_input_was_keyboard() {
                this.search.focus_handle(cx).focus(window, cx);
            }
        });
        let button = Button::new(id).label(label);
        button.accessibility_label(name).on_click(act)
    }

    /// In a line of small text.
    fn small_button(&self, action: Action, cx: &mut Context<Self>) -> Button {
        self.button(action, cx).link().xsmall()
    }

    fn empty(&self, nothing: Nothing, cx: &mut Context<Self>) -> AnyElement {
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(nothing.title))
            .description(EmptyDescription::new().child(nothing.text));
        let buttons = nothing.actions.iter().map(|action| match action {
            Action::OpenInBrowser => self.button(*action, cx).link(),
            _ => self.button(*action, cx),
        });
        let buttons: Vec<_> = buttons.collect();
        Empty::new()
            .header(header)
            .when(!buttons.is_empty(), |empty| {
                let buttons = h_flex().justify_center().gap_2().children(buttons);
                empty.content(EmptyContent::new().child(buttons))
            })
            .into_any_element()
    }

    /// Below the cards, because lines come and go, and a card must not move under the pointer.
    fn note_lines(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notes = self.notes((self.clock)()).into_iter().map(|note| ui::Note {
            text: note.text.into(),
            detail: note.detail.into(),
            is_problem: note.is_problem,
            button: note.action.map(|action| self.small_button(action, cx)),
        });
        ui::notes_below(notes.collect(), cx)
    }

    fn columns(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let has_lanes = open.view.swimlanes != Swimlanes::None;
        let columns = &open.board.as_ref()?.columns;
        let content = if has_lanes {
            self.swimlanes(cx)?
        } else {
            let columns = (0..columns.len()).filter_map(|at| self.column(at, cx));
            let columns: Vec<_> = columns.collect();
            let row = h_flex().size_full().items_stretch().gap_2();
            row.children(columns).into_any_element()
        };
        let widths = columns.iter().map(|column| {
            let is_collapsed = open.view.collapsed_columns.contains(&column.name);
            if is_collapsed { COLLAPSED } else { NARROWEST }
        });
        let gaps = 8. * columns.len().saturating_sub(1) as f32;
        let narrowest = px(widths.sum::<f32>() + gaps);
        let row = h_flex()
            .id("columns")
            .size_full()
            .items_stretch()
            .overflow_x_scroll()
            // The wheel belongs to what is under the pointer. Shift turns it sideways.
            .restrict_scroll_to_axis()
            .track_scroll(&open.scroll)
            .px_4()
            .pb_4()
            .child(div().flex_1().min_w(narrowest).h_full().child(content));
        // Always there, because at rest nothing else shows that there are more columns.
        let scrollbar = Scrollbar::horizontal(&open.scroll)
            .id("sideways")
            .mode(ScrollbarMode::Always)
            .viewport_from_layout();
        let area = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .child(row)
            .child(div().absolute().inset_0().child(scrollbar));
        Some(match has_lanes {
            true => area.vertical_scrollbar(&open.lanes.list).into_any_element(),
            false => area.into_any_element(),
        })
    }

    /// The top of a column, and whether it is collapsed.
    fn column_header(&self, at: usize, cx: &mut Context<Self>) -> Option<(bool, AnyElement)> {
        let open = self.open.as_ref()?;
        let board = open.board.as_ref()?;
        let (head, settings) = (&board.columns[at], open.settings.as_ref()?.columns.get(at)?);
        let is_filtered = head.shown != head.total;
        let broken = match head.limit {
            board::Limit::Fine => None,
            _ => {
                let limit = Limit {
                    min: settings.min.map(|min| min as usize),
                    max: settings.max.map(|max| max as usize),
                };
                limit.broken_by(head.counted)
            }
        };
        // A limit can count sub-tasks too, which are in the cards of their parents.
        let count = match &broken {
            Some(_) if !is_filtered => head.counted,
            _ => head.shown,
        };
        let total = is_filtered.then_some(head.total);
        let is_collapsed = open.view.collapsed_columns.contains(&head.name);
        let (icon, label) = match is_collapsed {
            true => (IconName::ChevronsLeftRight, "Expand"),
            false => (IconName::ChevronsRightLeft, "Collapse"),
        };
        let title = SharedString::from(head.name.clone());
        let sign = face::column_sign(self.agents_of(&head.name), cx);
        let to_toggle = head.name.clone();
        let toggle = Button::new("collapse")
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(cx.roles().text_muted))
            .tooltip(label)
            .accessibility_label(format!("{label} {title}"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_column(&to_toggle, cx)));
        if is_collapsed {
            let count = count_text(count, total, broken.as_deref());
            let header = v_flex()
                .id("header")
                .role(Role::Heading)
                .aria_label(format!("{title}: {count}"))
                .px_2()
                .gap_1()
                .text_xs()
                .child(
                    h_flex().h_8().justify_end().mr_neg_1().child(
                        div()
                            // The column would take this click too.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(toggle),
                    ),
                )
                .child(
                    div()
                        .id("name")
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(4)
                        .text_ellipsis()
                        .child(title.clone())
                        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .text_color(cx.roles().text_muted)
                        .when(broken.is_some(), |line| {
                            let icon = Icon::new(IconName::TriangleAlert);
                            line.text_color(cx.roles().warning)
                                .child(icon.size_3().flex_shrink_0())
                        })
                        .child(div().min_w_0().child(count))
                        .children(sign),
                )
                .test_support();
            return Some((true, header.into_any_element()));
        }
        let header = ColumnHeader::new(title.clone(), count)
            .total(total)
            .broken(broken)
            .sign(sign)
            .action(toggle);
        Some((false, header.into_any_element()))
    }

    fn column(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let (is_collapsed, header) = self.column_header(at, cx)?;
        let trough = sized(column(cx), is_collapsed).id(("column", at));
        let drew = self.drew_trough(0, at);
        let trough = trough.on_prepaint(move |bounds, _, _| drew(bounds));
        let trough = trough.h_full().child(header);
        if is_collapsed {
            let trough = self.opens_column(trough, at, cx);
            return Some(trough.test_support().into_any_element());
        }
        let state = open.columns.get(at)?.list.clone();
        let cards = list(
            state.clone(),
            cx.processor(move |this, card: usize, _, cx| {
                let open = this.open.as_ref();
                let row = card;
                let card = open.and_then(|open| open.columns.get(at)?.cards.get(row));
                match card {
                    Some(card) => div()
                        .relative()
                        .child(this.card(card, None, cx))
                        .children(this.new_between(0, at, row, cx))
                        .into_any_element(),
                    None => this.new_row(0, at, None, cx),
                }
            }),
        );
        let is_last = at + 1 == open.columns.len();
        let trough = trough
            .child(
                div()
                    .id("cards")
                    .role(Role::List)
                    .aria_label(open.board.as_ref()?.columns[at].name.clone())
                    .flex_1()
                    .min_h_0()
                    .child(cards.size_full().p_0p5())
                    .vertical_scrollbar(&state),
            )
            .children(is_last.then(|| self.hidden_line(cx)).flatten())
            .test_support();
        Some(trough.into_any_element())
    }

    /// How many cards aren't here because they were finished a while ago.
    fn hidden_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = match self.board()?.hidden_done {
            0 => return None,
            1 => "1 finished work item hidden".into(),
            count => format!("{} finished work items hidden", thousands(count as u64)),
        };
        let line = h_flex()
            .flex_shrink_0()
            .px_2p5()
            .py_1()
            .gap_1p5()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(
                div()
                    .id("hidden")
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .child(text)
                    .test_support(),
            )
            .child(self.small_button(Action::ShowFinished, cx));
        Some(line.into_any_element())
    }

    /// `lane` is the work item that the lane of this card is about.
    fn card(&self, card: &board::Card, lane: Option<u64>, cx: &mut Context<Self>) -> AnyElement {
        let found = self.open.as_ref().and_then(|open| {
            let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
            let mut content = card::content(card, index, names, &self.site)?;
            let parent = index.item(card.id)?.first("parent");
            // The title of the lane says it already.
            if lane.is_some() && parent.and_then(|parent| parent.id.parse().ok()) == lane {
                content.parent = None;
            }
            content.linked = open.linked.get(&card.id).cloned();
            content.picture = self.picture_of(content.face.cover.as_ref(), cx);
            Some((open, content))
        });
        // Gone from the index a moment before the board is worked out again.
        let Some((open, mut content)) = found else {
            return div().into_any_element();
        };
        let id = card.id;
        let current = open.selection.last();
        let is_selected =
            current == Some(id) || current.is_some_and(|it| card.subtasks.contains(&it));
        let state = match open.selection.has(id) {
            _ if current == Some(id) => CardState::Open,
            true => CardState::Chosen,
            false => CardState::Rest,
        };
        let chosen = card.subtasks.iter().filter(|it| open.selection.has(**it));
        let chosen: Vec<u64> = chosen.copied().collect();
        let is_expanded = open.expanded.contains(&id);
        for subtask in content.subtasks.iter_mut().filter(|_| is_expanded) {
            subtask.mark = self.marks.get(&subtask.id).cloned();
            subtask.has_menu = self.menu_of == Some(subtask.id);
        }
        // In view, a sub-task has its own.
        let hidden = card.subtasks.iter().filter(|_| !is_expanded);
        let mut in_card = iter::once(&id).chain(hidden);
        let mark = in_card.find_map(|it| Some((*it, self.marks.get(it)?.clone())));
        // One of a hidden sub-task shows here, and says whose it is.
        let mark = mark.map(|(of, text)| {
            let subtask = content.subtasks.iter().find(|it| it.id == of);
            subtask.map_or(text.clone(), |it| {
                format!("{}: {text}", card::shown_key(&it.key)).into()
            })
        });
        let development = card.face.development;
        let pull_requests = development.map_or(0, |it| it.pull_requests);
        let card = Card::new(content)
            .state(state)
            .mark(mark)
            .on_links(self.on_links(id, cx))
            .on_development(cx.listener(move |this, (), _, cx| {
                this.open_development(id, pull_requests, cx);
            }))
            .on_edit(cx.listener(move |_, (field, at): &card::Place, _, cx| {
                cx.emit(BoardEvent::EditInRow {
                    item: id,
                    field: field.to_string(),
                    at: *at,
                });
            }))
            // Every card is drawn again for each step of a drag, and then nobody opens a menu.
            .when(self.in_hand().is_none(), |card| {
                card.on_menu(cx.listener(move |_, subtask: &Option<u64>, _, cx| {
                    cx.emit(BoardEvent::Menu(subtask.unwrap_or(id)));
                }))
            })
            .grip(self.grip(id, cx), id)
            .focused(is_selected && self.has_ring)
            .colour(card.colour)
            .expanded(is_expanded)
            .has_menu(self.menu_of == Some(id))
            .selected_subtask(current)
            .chosen_subtasks(chosen)
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                this.click_card(id, click.modifiers(), cx);
            }))
            .on_expand(cx.listener(move |this, _, _, cx| {
                if let Some(open) = &mut this.open
                    && !open.expanded.remove(&id)
                {
                    open.expanded.insert(id);
                }
                cx.notify();
            }))
            .on_subtask(cx.listener(|this, id, window, cx| {
                this.click_card(*id, window.modifiers(), cx);
                this.focus.focus(window, cx);
            }));
        let bounds = is_selected.then(|| self.selected_bounds.clone());
        let drew = self.drew_card(id);
        let card = crate::theme::faded(self.strength(id)).child(card);
        let card = card.on_prepaint(move |at, _, _| {
            drew(at);
            if let Some(bounds) = &bounds {
                bounds.set(Some(at));
            }
        });
        div().pb_1p5().child(card).into_any_element()
    }
}

fn hidden_text(count: usize) -> String {
    match count {
        1 => "1 finished work item hidden".into(),
        count => format!("{} finished work items hidden", thousands(count as u64)),
    }
}

/// How long a sprint still takes, in the days of this computer's calendar.
pub(crate) fn days_left(end: NaiveDate, today: NaiveDate) -> String {
    match (end - today).num_days() {
        1 => "1 day left".into(),
        0 => "Ends today".into(),
        -1 => "Should have ended yesterday".into(),
        days @ 2.. => format!("{days} days left"),
        days => format!("Should have ended {} days ago", -days),
    }
}

impl Render for BoardArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_backlog = self.is_backlog;
        if let Some(open) = &mut self.open
            && (open.board.is_some() || open.backlog.page.is_some())
            && let Some(opened) = open.opened.take()
            && env::var_os("JIRST_TIMING").is_some()
        {
            window.on_next_frame(move |_, _| {
                let what = if is_backlog { "backlog" } else { "board" };
                let since = crate::since_start().as_millis();
                let took = opened.elapsed().as_millis();
                println!("{what} drawn after {took} ms, {since} ms after the start");
            });
        }
        self.follow_view(window, cx);
        self.follow_filters(window, cx);
        let nothing = self.nothing();
        let is_filtered = self.is_filtered();
        let has_bar = nothing.is_none() || is_filtered;
        let bar = has_bar.then(|| self.filter_bar(cx)).flatten();
        // The way back stays there, also without a board to filter.
        let bar = bar.or_else(|| {
            let line = h_flex().flex_shrink_0().justify_end().px_4().py_2();
            let full = self.is_full.then(|| self.full_screen_button(cx));
            // A board without work can be deleted too.
            let can_delete = !self.is_backlog && self.can_delete();
            let more = can_delete.then(|| self.more_actions(cx));
            let has_any = full.is_some() || more.is_some();
            has_any.then(|| line.children(full).children(more).into_any_element())
        });
        let has_focus = self.focus.is_focused(window);
        self.has_ring = has_focus && window.last_input_was_keyboard();
        // Someone can have scrolled the selected card away.
        if self.has_ring && !self.had_focus {
            self.revealing = moves::TRIES;
            self.is_sideways = false;
        }
        self.had_focus = has_focus;
        self.creating.by_key =
            self.focus.contains_focused(window, cx) && window.last_input_was_keyboard();
        let has_cards = nothing.is_none();
        // With what the last frame drew, so before the columns are drawn again.
        let mut drag_layer = self.drag_layer(window, cx);
        if is_backlog {
            drag_layer.extend(self.row_drag_layer(window, cx));
        }
        drag_layer.extend(self.row_editor(cx));
        let drew_body = self.drew_body();
        let body = match nothing {
            Some(nothing) => Some(self.empty(nothing, cx)),
            None if is_backlog => self.backlog_body(cx),
            None => self.columns(cx),
        };
        // Around everything, until a card is selected.
        let ring = (self.has_ring && has_cards && !self.shows_selected()).then(|| {
            let ring = div().absolute().inset_0().mx_2().mt_neg_1().border_2();
            ring.rounded(cx.theme().radius_lg)
                .border_color(cx.roles().accent_text)
        });
        let check = (self.revealing > 0).then(|| {
            let area = cx.weak_entity();
            let check = move |_, window: &mut Window, cx: &mut App| {
                window.defer(cx, move |_, cx| {
                    let _ = area.update(cx, |area, cx| area.reveal_again(cx));
                });
            };
            canvas(check, |_, _, _, _| {}).absolute().size_0()
        });
        let body = v_flex()
            .id("board")
            .role(Role::Group)
            .aria_label(if is_backlog { "Backlog" } else { "Board" })
            .test_support()
            .track_focus(&self.focus.clone().tab_stop(has_cards))
            .when(has_focus, |body| body.key_context(CARDS))
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_prepaint(move |bounds, _, _| drew_body(bounds))
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<InHand>, window, cx| {
                this.drag_moves(window, cx);
            }))
            .on_drop(cx.listener(|this, _: &InHand, window, cx| this.drop_card(window, cx)))
            .children(body)
            .children(drag_layer)
            .children(ring)
            .children(check);
        let filters = self.filter_panel.as_ref().map(|(panel, _)| panel.clone());
        let (covered, roles) = (self.covered, cx.roles());
        let beside = |panel: AnyElement| {
            let room = div().h(covered).flex_shrink_0().bg(roles.raised);
            let room = room.border_l_1().border_color(roles.line);
            let panel = div().flex_1().min_h_0().child(panel);
            v_flex().h_full().flex_shrink_0().child(panel).child(room)
        };
        v_flex()
            .size_full()
            .when(is_backlog, |area| {
                area.on_action(cx.listener(Self::tab_in_backlog))
                    .on_action(cx.listener(Self::back_in_backlog))
            })
            // Otherwise the header above it gives this room.
            .when(self.is_full, |area| area.pt_2())
            .children((!is_backlog).then(|| self.active_sprints(cx)).flatten())
            .children(bar)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .on_prepaint(self.measure_beside(cx))
                    .children(match is_backlog {
                        true => self.side_panel(window, cx),
                        false => self.standup(cx),
                    })
                    .child(body)
                    .children(self.view_settings(cx).map(beside))
                    .children(filters.map(|panel| beside(panel.into_any_element()))),
            )
            .children(self.note_lines(cx))
    }
}
