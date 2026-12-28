//! Which screen is open, the tabs above it, and the way back.
//!
//! A new screen gets a line in [`Screen`], says in [`Shell::board_of`] whether the tabs of a board
//! are above it, and gets its view in [`make`]. Then it gets a line in [`TABS`] or [`ENTRIES`],
//! and the palette and the sidebar follow.

#[cfg(test)]
mod tests;

use std::mem::discriminant;

use chrono::Utc;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, Focusable, Hsla, IntoElement, ScrollHandle,
    SharedString, Window,
    assets::IconName,
    base::{self, TestSupportExt},
    component::{
        ActiveTheme, ElementExt,
        kbd::Kbd,
        scroll::{Scrollbar, ScrollbarMode},
        tooltip::Tooltip,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::has_backlog,
    board::BoardSettings,
    site_changes::Features,
    store::{Store, StoreError, Viewed},
};
use serde::{Deserialize, Serialize};

use crate::{
    all_work::AllWork,
    components::{self, Components},
    dashboards::{list::Dashboards, page::DashboardPage},
    filters::FiltersPage,
    for_you::ForYou,
    notifications::Notifications,
    plan::{PlanScreen, PlansPage},
    releases::{self, Releases, page::Page},
    reports::{self, Report, Subject},
    shell::Shell,
    shortcuts::{self, GoToTab},
    space::{self, list::List},
    theme::{ActiveRoles, ring},
    ui::time_until_drawn,
    wiki::{
        self,
        blog::BlogView,
        home::HomePage,
        manage::ManageView,
        page::{PageView, Where},
        page_files::FilesPage,
        profile::ProfileView,
        screens::WikiScreen,
        side::{Left, Side},
        space::SpaceView,
        space_settings::SettingsView,
        spaces::SpacesView,
        tasks::TasksPage,
        templates::Templates,
    },
    window_tabs::{Away, WindowTabs},
};

/// The setting with the [`Spot`] that was open last.
pub(crate) const LAST: &str = "app.screen";
/// The setting with the name of the tab that was open last, per space.
const TAB: &str = "app.tab.";
/// How many screens "Back" remembers.
const STEPS: usize = 50;
/// How many screens keep their view, next to the boards, which [`BoardArea`] keeps.
///
/// [`BoardArea`]: crate::board::BoardArea
const KEPT: usize = 10;

/// Work items to show alone, with what to call them.
pub type Only = (String, Vec<u64>);

/// Spaces and boards go by their id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Screen {
    Board(String),
    /// What needs this person today.
    ForYou,
    AllWork,
    /// Every filter that this person can see.
    Filters,
    /// Every plan on this computer.
    Plans,
    Plan {
        id: String,
    },
    /// The backlog of this board.
    Backlog(String),
    /// What others did to your work.
    Notifications,
    /// The list of them.
    Dashboards,
    /// One of them, by its id.
    Dashboard(String),
    // Without a board they are about a business space, and otherwise a tab of that board.
    Summary {
        space: String,
        board: Option<String>,
    },
    Timeline {
        space: String,
        board: Option<String>,
    },
    Calendar {
        space: String,
        board: Option<String>,
    },
    SpaceList {
        space: String,
        board: Option<String>,
        only: Option<Only>,
    },
    /// The pages of the Confluence space that someone chose for this one.
    Docs {
        space: String,
        board: Option<String>,
        content: Option<String>,
    },
    /// The versions of a space, or the page of one.
    Releases {
        space: String,
        board: Option<String>,
        version: Option<String>,
    },
    Components {
        space: String,
        board: Option<String>,
    },
    /// The reports of a board, or one of them.
    Reports {
        board: String,
        report: Option<Report>,
        about: Option<Subject>,
    },
    /// All of these are the work of `wiki.rs`.
    Wiki(WikiScreen),
    #[cfg(test)]
    MadeUp(String),
}

impl Screen {
    /// The space and board of a screen that a space can have without a board.
    fn of_space(&self) -> Option<(&str, Option<&str>)> {
        match self {
            Screen::Summary { space, board }
            | Screen::Timeline { space, board }
            | Screen::Calendar { space, board }
            | Screen::SpaceList { space, board, .. }
            | Screen::Docs { space, board, .. }
            | Screen::Releases { space, board, .. }
            | Screen::Components { space, board } => Some((space, board.as_deref())),
            Screen::Board(_)
            | Screen::Backlog(_)
            | Screen::ForYou
            | Screen::AllWork
            | Screen::Filters
            | Screen::Notifications
            | Screen::Reports { .. }
            | Screen::Dashboards
            | Screen::Dashboard(_)
            | Screen::Plans
            | Screen::Plan { .. }
            | Screen::Wiki(_) => None,
            #[cfg(test)]
            Screen::MadeUp(_) => None,
        }
    }

    /// A board outside a space has no summary, calendar or list, because those show a space.
    fn is_about_nothing(&self) -> bool {
        let space = self.of_space().map(|(space, _)| space);
        space == Some("") && !matches!(self, Screen::Timeline { .. })
    }
}

/// A screen, and the board whose tabs are above it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    pub screen: Screen,
    pub board: Option<String>,
    /// Notifications can be on both.
    #[serde(default)]
    pub side: Side,
    /// The work item that has the whole width, with this screen behind it. That is what a tab of
    /// the window with one work item shows.
    #[serde(default)]
    pub item: Option<u64>,
}

impl Spot {
    /// On the side of Jira, with nothing in front of it.
    pub fn in_jira(screen: Screen, board: Option<String>) -> Spot {
        Spot {
            screen,
            board,
            side: Side::Jira,
            item: None,
        }
    }
}

/// A screen that belongs to a board or a space.
pub struct Tab {
    pub name: &'static str,
    /// Whether this board has it, by what is turned on in its space. A business space has no
    /// board.
    pub shown: fn(Option<&BoardSettings>, &Features) -> bool,
    /// Gets the id of the space too. That is empty for a board outside a space.
    pub screen: fn(Option<&BoardSettings>, &str) -> Screen,
}

/// In the order on screen. A later screen adds its line here.
const TABS: &[Tab] = &[
    space::SUMMARY,
    BOARD,
    BACKLOG,
    space::TIMELINE,
    space::CALENDAR,
    space::LIST,
    reports::REPORTS,
    releases::RELEASES,
    components::COMPONENTS,
    space::docs::DOCS,
];

const BOARD: Tab = Tab {
    name: "Board",
    shown: |board, _| board.is_some(),
    screen: |board, _| Screen::Board(board.map(|board| board.id.clone()).unwrap_or_default()),
};

const BACKLOG: Tab = Tab {
    name: "Backlog",
    shown: |board, _| board.is_some_and(has_backlog),
    screen: |board, _| Screen::Backlog(board.map(|board| board.id.clone()).unwrap_or_default()),
};

/// A screen that belongs to no board. It is at the top of the sidebar.
pub struct TopEntry {
    pub name: &'static str,
    pub icon: IconName,
    pub screen: fn() -> Screen,
}

/// In the order on screen. A later screen adds its line here, and one of Confluence in
/// `wiki/screens.rs`.
const ENTRIES: &[TopEntry] = &[
    TopEntry {
        name: "For you",
        icon: IconName::User,
        screen: || Screen::ForYou,
    },
    TopEntry {
        name: "All work",
        icon: IconName::List,
        screen: || Screen::AllWork,
    },
    TopEntry {
        name: "Filters",
        icon: IconName::Funnel,
        screen: || Screen::Filters,
    },
    TopEntry {
        name: "Dashboards",
        icon: IconName::LayoutDashboard,
        screen: || Screen::Dashboards,
    },
    TopEntry {
        name: "Plans",
        icon: IconName::ChartGantt,
        screen: || Screen::Plans,
    },
];

/// Where someone is, and where they were.
pub struct Screens {
    pub here: Option<Spot>,
    before: Vec<Spot>,
    after: Vec<Spot>,
    /// The views of screens that aren't a board. The one that was open last is at the end.
    views: Vec<(Screen, AnyView)>,
    pub tabs: &'static [Tab],
    /// Those of Jira. [`Screens::entries`] has the ones of the side that is open.
    pub in_jira: &'static [TopEntry],
    /// The place on the side that isn't open.
    pub left: Option<Left>,
    /// The tabs of the open board or space. None when it has only one.
    pub shown: Vec<(&'static str, Screen)>,
    /// Of the row of tabs, which can be wider than the board.
    scroll: ScrollHandle,
    /// The tabs of the window. The one in front is what this shows.
    pub window: WindowTabs,
}

impl Screens {
    pub fn new() -> Screens {
        Screens {
            here: None,
            before: Vec::new(),
            after: Vec::new(),
            views: Vec::new(),
            tabs: TABS,
            in_jira: ENTRIES,
            left: None,
            shown: Vec::new(),
            scroll: ScrollHandle::new(),
            window: WindowTabs::default(),
        }
    }

    /// The way back and forward, and the place on the other side, for another tab of the window.
    pub(crate) fn change_ways(
        &mut self,
        (before, after, left): (Vec<Spot>, Vec<Spot>, Option<Left>),
    ) -> (Vec<Spot>, Vec<Spot>, Option<Left>) {
        (
            std::mem::replace(&mut self.before, before),
            std::mem::replace(&mut self.after, after),
            std::mem::replace(&mut self.left, left),
        )
    }

    /// Whether one work item has the whole width.
    pub fn is_item(&self) -> bool {
        self.here.as_ref().is_some_and(|it| it.item.is_some())
    }

    pub fn side(&self) -> Side {
        self.here.as_ref().map(|it| it.side).unwrap_or_default()
    }

    /// Whose shortcuts work on this screen. The notifications have those of Jira on both sides.
    pub fn side_of_keys(&self) -> Side {
        match self.wiki() {
            Some(_) => Side::Confluence,
            None => Side::Jira,
        }
    }

    pub fn entries(&self) -> &'static [TopEntry] {
        self.entries_of(self.side())
    }

    fn entries_of(&self, side: Side) -> &'static [TopEntry] {
        match side {
            Side::Jira => self.in_jira,
            Side::Confluence => wiki::screens::ENTRIES,
        }
    }

    /// The screen of Confluence that is open.
    pub fn wiki(&self) -> Option<&WikiScreen> {
        match &self.here.as_ref()?.screen {
            Screen::Wiki(screen) => Some(screen),
            _ => None,
        }
    }

    /// The board whose tabs show, which isn't always the screen itself.
    pub fn board(&self) -> Option<&str> {
        self.here.as_ref()?.board.as_deref()
    }

    pub fn is_board(&self) -> bool {
        let here = self.here.as_ref();
        here.is_some_and(|it| matches!(it.screen, Screen::Board(_)))
    }

    pub fn is_report(&self) -> bool {
        let here = self.here.as_ref();
        here.is_some_and(|it| matches!(it.screen, Screen::Reports { .. }))
    }

    pub fn is_backlog(&self) -> bool {
        let here = self.here.as_ref();
        here.is_some_and(|it| matches!(it.screen, Screen::Backlog(_)))
    }

    /// The view of the open screen, unless that is a board.
    pub fn view(&self) -> Option<AnyView> {
        let here = &self.here.as_ref()?.screen;
        let mut views = self.views.iter();
        views
            .find(|(it, _)| it == here)
            .map(|(_, view)| view.clone())
    }

    /// "All work", when that is open.
    pub fn all_work(&self) -> Option<Entity<AllWork>> {
        self.view()?.downcast().ok()
    }

    /// The same, also when another screen is open.
    pub fn hidden_all_work(&self) -> Option<Entity<AllWork>> {
        let mut views = self.views.iter();
        let (_, view) = views.find(|(it, _)| *it == Screen::AllWork)?;
        view.clone().downcast().ok()
    }

    /// The page "Filters", also when another screen is open.
    pub fn filters_page(&self) -> Option<Entity<FiltersPage>> {
        let mut views = self.views.iter();
        let (_, view) = views.find(|(it, _)| *it == Screen::Filters)?;
        view.clone().downcast().ok()
    }

    /// The page "For you", also when another screen is open.
    pub fn for_you(&self) -> Option<Entity<ForYou>> {
        let mut views = self.views.iter();
        let (_, view) = views.find(|(it, _)| *it == Screen::ForYou)?;
        view.clone().downcast().ok()
    }

    /// Every list that has a view, also those that aren't open.
    pub fn lists(&self) -> Vec<Entity<List>> {
        let views = self.views.iter();
        views
            .filter_map(|(_, it)| it.clone().downcast().ok())
            .collect()
    }

    /// The list of a space, when that is open. A timeline is one too.
    pub fn list(&self) -> Option<Entity<List>> {
        self.view()?.downcast().ok()
    }

    /// The notifications, when those are open.
    pub fn notifications(&self) -> Option<Entity<Notifications>> {
        self.view()?.downcast().ok()
    }

    /// The id of the dashboard that is open.
    pub fn dashboard(&self) -> Option<&str> {
        match &self.here.as_ref()?.screen {
            Screen::Dashboard(id) => Some(id),
            _ => None,
        }
    }

    /// Every page of Confluence that has a view, also those that aren't open.
    pub fn pages(&self) -> impl Iterator<Item = Entity<PageView>> {
        let views = self.views.iter();
        views.filter_map(|(_, view)| view.clone().downcast().ok())
    }

    /// Every view of this kind, also those that aren't open.
    pub fn all<V: Render>(&self) -> Vec<Entity<V>> {
        let views = self.views.iter();
        views
            .filter_map(|(_, view)| view.clone().downcast().ok())
            .collect()
    }

    /// The pages of dashboards that were opened. The one that was open last is at the end.
    pub fn dashboard_pages(&self) -> impl Iterator<Item = Entity<DashboardPage>> {
        let pages = self.views.iter();
        pages.filter_map(|(_, view)| view.clone().downcast().ok())
    }

    /// The page of Confluence that is on the main screen, also when that lists its files.
    pub fn shown_content(&self) -> Option<u64> {
        content_of(&self.here.as_ref()?.screen)
    }

    /// The pages of Confluence that wait on the other side and in other tabs of the window.
    pub fn waiting_content(&self) -> impl Iterator<Item = u64> {
        let left = self.left.iter().map(Left::screen);
        left.chain(self.window.screens()).filter_map(content_of)
    }

    /// Confluence has this content now, by another id than it had here. Whether that is on the main
    /// screen.
    pub fn content_is_made(&mut self, was: u64, now: u64) -> bool {
        let rename = |screen: &mut Screen| rename_content(screen, was, now);
        let ways = self.before.iter_mut().chain(&mut self.after);
        ways.for_each(|it| _ = rename(&mut it.screen));
        self.views.iter_mut().for_each(|it| _ = rename(&mut it.0));
        if let Some(left) = &mut self.left {
            rename(left.screen_mut());
        }
        self.window.content_is_made(was, now);
        self.here.as_mut().is_some_and(|it| rename(&mut it.screen))
    }

    /// "Back" and "Forward" don't go to this content any more, because it is gone.
    pub fn forget_way_to(&mut self, id: u64) {
        let is_other = |spot: &Spot| content_of(&spot.screen) != Some(id);
        self.before.retain(is_other);
        self.after.retain(is_other);
        self.left.take_if(|it| content_of(it.screen()) == Some(id));
        self.window.forget_content(id);
    }

    pub fn forget_view_of(&mut self, id: u64) {
        self.views.retain(|(it, _)| content_of(it) != Some(id));
    }

    /// The list of dashboards, also when another screen is open.
    pub fn dashboard_list(&self) -> Option<Entity<Dashboards>> {
        let mut views = self.views.iter();
        let (_, view) = views.find(|(it, _)| *it == Screen::Dashboards)?;
        view.clone().downcast().ok()
    }

    /// The plan that is open.
    pub fn plan(&self) -> Option<Entity<PlanScreen>> {
        self.view()?.downcast().ok()
    }

    /// Every plan that has a view, also those that aren't open.
    pub fn plans(&self) -> Vec<Entity<PlanScreen>> {
        let views = self.views.iter();
        views
            .filter_map(|(_, it)| it.clone().downcast().ok())
            .collect()
    }

    /// The page "Plans", also when another screen is open.
    pub fn plans_page(&self) -> Option<Entity<PlansPage>> {
        let mut views = self.views.iter();
        let (_, view) = views.find(|(it, _)| *it == Screen::Plans)?;
        view.clone().downcast().ok()
    }

    /// Forgets the view of a plan that is gone.
    pub fn forget_plan(&mut self, id: &str) {
        self.views
            .retain(|(it, _)| !matches!(it, Screen::Plan { id: plan } if plan == id));
    }

    /// The entry of the sidebar that is open. A dashboard is in "Dashboards", and a plan in
    /// "Plans".
    pub fn entry(&self) -> Option<&'static TopEntry> {
        let here = match &self.here.as_ref()?.screen {
            Screen::Dashboard(_) => &Screen::Dashboards,
            Screen::Plan { .. } => &Screen::Plans,
            here => here,
        };
        self.entries().iter().find(|it| (it.screen)() == *here)
    }

    /// The tab that is open. Something in a tab, such as one release, is in that tab too.
    fn on(&self) -> Option<usize> {
        let here = discriminant(&self.here.as_ref()?.screen);
        let mut shown = self.shown.iter();
        shown.position(|(_, screen)| discriminant(screen) == here)
    }

    /// Where the palette can go: the tabs and entries, without the one that is open. Those of the
    /// other side come last.
    pub fn others(&self, has_confluence: bool) -> Vec<(SharedString, Screen)> {
        let on = self.on();
        let tabs = self.shown.iter().enumerate();
        let tabs = tabs.filter(|(at, _)| Some(*at) != on);
        let tabs = tabs.map(|(_, (name, screen))| {
            let label = format!("Go to {}", name.to_lowercase());
            (label.into(), screen.clone())
        });
        let here = self.here.as_ref().map(|it| &it.screen);
        let entries = self.entries().iter().map(|it| (it.name, (it.screen)()));
        let entries = entries.filter(|(_, screen)| Some(screen) != here);
        let entries = entries.map(|(name, screen)| (format!("Go to {name}").into(), screen));
        let side = self.side().other();
        let there = self.entries_of(side).iter().filter(|_| has_confluence);
        let there = there.map(|it| {
            let label = format!("Go to {} in {}", it.name, side.name());
            (label.into(), (it.screen)())
        });
        tabs.chain(entries).chain(there).collect()
    }
}

/// Has a screen show the same content by another id. Whether it was about that.
pub(crate) fn rename_content(screen: &mut Screen, was: u64, now: u64) -> bool {
    let is_it = content_of(screen) == Some(was);
    if let Screen::Wiki(WikiScreen::Content { id, .. } | WikiScreen::PageFiles { id })
    | Screen::Docs {
        content: Some(id), ..
    } = screen
        && is_it
    {
        *id = now.to_string();
    }
    is_it
}

/// The page or other content of Confluence that a screen is about.
pub(crate) fn content_of(screen: &Screen) -> Option<u64> {
    match screen {
        Screen::Wiki(WikiScreen::Content { id, .. } | WikiScreen::PageFiles { id })
        | Screen::Docs {
            content: Some(id), ..
        } => id.parse().ok(),
        _ => None,
    }
}

/// `None` for a board and its backlog, because [`BoardArea`](crate::board::BoardArea) shows those.
fn make(
    screen: &Screen,
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Option<AnyView> {
    match screen {
        Screen::Board(_) | Screen::Backlog(_) => None,
        Screen::ForYou => Some(ForYou::new(shell, cx).into()),
        Screen::AllWork => {
            let (this, area) = (cx.weak_entity(), shell.board_area.clone());
            let (copy, session) = (shell.copy.clone(), shell.session());
            let view = cx.new(|cx| AllWork::new(this, area, copy, session, window, cx));
            Some(view.into())
        }
        Screen::Filters => {
            let (this, copy) = (cx.weak_entity(), shell.copy.clone());
            let site = shell.session().credentials.site.clone();
            let view = cx.new(|cx| FiltersPage::new(this, copy, &site, window, cx));
            Some(view.into())
        }
        Screen::Notifications => Some(Notifications::new(shell, window, cx).into()),
        Screen::Dashboards => Some(Dashboards::new(shell, window, cx).into()),
        Screen::Dashboard(id) => Some(DashboardPage::new(shell, id.clone(), window, cx).into()),
        Screen::Plans => {
            let this = cx.weak_entity();
            let view = cx.new(|cx| PlansPage::new(shell, this, cx));
            Some(view.into())
        }
        Screen::Plan { id } => {
            let this = cx.weak_entity();
            let view = cx.new(|cx| PlanScreen::new(id, shell, window, cx, this));
            Some(view.into())
        }
        Screen::Summary { space, board } => {
            let of = (&**space, board.as_deref());
            Some(space::summary::Summary::new(shell, of, window, cx).into())
        }
        Screen::Timeline { space, board } => {
            let (this, of) = (cx.weak_entity(), (&**space, board.as_deref(), None));
            let list = cx.new(|cx| List::new(of, true, shell, window, cx, this));
            Some(list.into())
        }
        Screen::Calendar { space, board } => {
            let place = (space.clone(), board.clone());
            Some(space::calendar::Calendar::new(shell, place, window, cx).into())
        }
        Screen::SpaceList { space, board, only } => {
            let (this, of) = (
                cx.weak_entity(),
                (&**space, board.as_deref(), only.as_ref()),
            );
            let list = cx.new(|cx| List::new(of, false, shell, window, cx, this));
            Some(list.into())
        }
        Screen::Docs { space, content, .. } => {
            Some(match content.as_ref().and_then(|it| it.parse().ok()) {
                Some(id) => PageView::new(id, Where::Main, shell, cx).into(),
                None => space::docs::Start::new(space, shell, window, cx).into(),
            })
        }
        Screen::Releases {
            space,
            board,
            version,
        } => {
            let place = (space.clone(), board.clone());
            Some(match version {
                None => Releases::new(shell, place, window, cx).into(),
                Some(version) => Page::new(shell, place, version.clone(), window, cx).into(),
            })
        }
        Screen::Components { space, board: _ } => {
            Some(Components::new(shell, space.clone(), window, cx).into())
        }
        Screen::Reports {
            board,
            report,
            about,
        } => {
            let about = about.as_ref();
            Some(reports::view(shell, board, *report, about, window, cx))
        }
        Screen::Wiki(screen) => Some(wiki::screens::make(screen, shell, window, cx)),
        #[cfg(test)]
        Screen::MadeUp(name) => Some(cx.new(|_| tests::MadeUp::new(name)).into()),
    }
}

/// Without an answer from the local copy, a board has no tabs.
fn shown(
    store: &Store,
    tabs: &[Tab],
    board: Option<&str>,
    space: Option<&str>,
) -> Result<Vec<(&'static str, Screen)>, StoreError> {
    let settings = match board {
        Some(board) => match store.board_settings(board)? {
            Some(settings) => Some(settings),
            None => return Ok(Vec::new()),
        },
        None => None,
    };
    let settings = settings.as_ref();
    let features = match space {
        Some(space) => store.features(space)?,
        None => Features::default(),
    };
    let has_docs = store.has_confluence()?;
    let tabs = tabs.iter().filter(|tab| {
        let is_there = has_docs || tab.name != space::docs::DOCS.name;
        is_there && (tab.shown)(settings, &features)
    });
    let screen = |tab: &Tab| (tab.screen)(settings, space.unwrap_or_default());
    let tabs = tabs.map(|tab| (tab.name, screen(tab)));
    let tabs: Vec<_> = tabs.filter(|(_, it)| !it.is_about_nothing()).collect();
    Ok(if tabs.len() > 1 { tabs } else { Vec::new() })
}

impl Shell {
    /// Opens a screen. "Back" returns to the one that is open now. With Ctrl held it opens in a tab
    /// of the window.
    pub fn go(&mut self, to: Screen, window: &mut Window, cx: &mut Context<Self>) {
        let (to, is_docs) = self.spot_of(to);
        if let Some(how) = self.asks_for_tab() {
            return self.open_tab(Away::at(to), how, window, cx);
        }
        self.go_to_spot(to, window, cx);
        if is_docs {
            self.show_docs_page(window, cx);
        }
    }

    /// Where a screen that someone opens now goes, and whether that is next to the tree of a space in
    /// Jira.
    pub(crate) fn spot_of(&self, to: Screen) -> (Spot, bool) {
        if let Some(to) = self.within_docs(&to) {
            return (Spot::in_jira(to.clone(), self.board_of(&to)), true);
        }
        let side = match &to {
            Screen::Wiki(_) => Side::Confluence,
            // The bell is on both.
            Screen::Notifications => self.screens.side(),
            _ => Side::Jira,
        };
        let to = Spot::in_jira(to.clone(), self.board_of(&to));
        (Spot { side, ..to }, false)
    }

    pub(crate) fn go_to_spot(&mut self, to: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.go_back_to_spot(to, window, cx);
        self.uncover_page(window, cx);
    }

    /// Goes to what was left there, with what was in front of it.
    pub(crate) fn go_back_to_spot(
        &mut self,
        to: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if to.side == Side::Confluence && !self.has_confluence() {
            return self.say(wiki::side::NOT_HERE.into(), cx);
        }
        let to = self.settled(to);
        if self.screens.here.as_ref() == Some(&to) {
            return;
        }
        time_until_drawn("screen", window);
        if let Some(here) = self.screens.here.clone() {
            self.screens.before.push(here);
            let extra = self.screens.before.len().saturating_sub(STEPS);
            self.screens.before.drain(..extra);
        }
        self.screens.after.clear();
        // The one that is kept can still show the sprint that it was opened with.
        if let Screen::Reports {
            report: Some(_), ..
        } = &to.screen
        {
            self.screens
                .views
                .retain(|(screen, _)| *screen != to.screen);
        }
        self.show(to, window, cx);
    }

    /// The board whose tabs are above a screen that someone opens now.
    fn board_of(&self, screen: &Screen) -> Option<String> {
        match screen {
            Screen::Board(id) | Screen::Backlog(id) | Screen::Reports { board: id, .. } => {
                Some(id.clone())
            }
            Screen::ForYou
            | Screen::AllWork
            | Screen::Filters
            | Screen::Dashboards
            | Screen::Dashboard(_)
            | Screen::Plans
            | Screen::Plan { .. }
            | Screen::Wiki(_)
            | Screen::Notifications => None,
            Screen::Summary { board, .. }
            | Screen::Timeline { board, .. }
            | Screen::Calendar { board, .. }
            | Screen::SpaceList { board, .. }
            | Screen::Docs { board, .. }
            | Screen::Releases { board, .. }
            | Screen::Components { board, .. } => board.clone(),
            #[cfg(test)]
            Screen::MadeUp(name) if name == "Alone" => None,
            #[cfg(test)]
            Screen::MadeUp(_) => self.current_board().map(String::from),
        }
    }

    /// Goes back in the work item panel, and otherwise to the screen before this one.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.read(cx).can_go_back() {
            return self.panel.update(cx, |panel, cx| panel.back(cx));
        }
        if self.goes_back_in_side(window, cx) {
            return;
        }
        if let Some(to) = self.next_spot(|screens| &mut screens.before) {
            self.screens.after.extend(self.screens.here.clone());
            self.show(to, window, cx);
            self.uncover_page(window, cx);
        }
    }

    /// What the open screen of Confluence was about is gone. Goes to the one before it, and with
    /// nothing there to this.
    pub(crate) fn leave_screen(
        &mut self,
        or: Option<Screen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut to) = self.screens.here.clone()
            && let Screen::Docs { space, content, .. } = &mut to.screen
        {
            // Its overview, next to the same tree.
            *content = None;
            self.forget_docs_page(space, cx);
            let to = self.settled(to);
            return self.show(to, window, cx);
        }
        let side = Side::Confluence;
        let is_near = self.screens.before.last().is_some_and(|it| it.side == side);
        let before = is_near.then(|| self.next_spot(|screens| &mut screens.before));
        let to = before.flatten().unwrap_or(Spot {
            screen: or.unwrap_or(Screen::Wiki(WikiScreen::Home)),
            board: None,
            side,
            item: None,
        });
        let to = self.settled(to);
        self.show(to, window, cx);
        self.uncover_page(window, cx);
    }

    pub fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.next_spot(|screens| &mut screens.after) {
            self.screens.before.extend(self.screens.here.clone());
            self.show(to, window, cx);
            self.uncover_page(window, cx);
        }
    }

    /// Takes the last one that is still there. A board can be gone by now.
    fn next_spot(&mut self, list: fn(&mut Screens) -> &mut Vec<Spot>) -> Option<Spot> {
        while let Some(to) = list(&mut self.screens).pop() {
            let to = self.settled(to);
            if self.is_there(&to) && self.screens.here.as_ref() != Some(&to) {
                return Some(to);
            }
        }
        None
    }

    pub(crate) fn is_there(&self, spot: &Spot) -> bool {
        let needs_confluence =
            spot.side == Side::Confluence || matches!(spot.screen, Screen::Docs { .. });
        if needs_confluence && !self.has_confluence() {
            return false;
        }
        if let Screen::Plan { id } = &spot.screen {
            return self.has_plan(id);
        }
        match (&spot.board, spot.screen.of_space()) {
            (Some(id), _) => self.board(id).is_some_and(|board| board.is_software),
            (None, Some((space, _))) => self.space(space).is_some(),
            (None, None) => true,
        }
    }

    /// The tab of a board that someone used last in its space, or the board itself.
    pub(crate) fn last_tab(&self, board: &str) -> Screen {
        let space = self.board(board).and_then(|it| it.space_id.as_deref());
        let last = space.and_then(|space| self.last_tab_in(Some(board), space));
        last.unwrap_or_else(|| Screen::Board(board.into()))
    }

    fn last_tab_in(&self, board: Option<&str>, space: &str) -> Option<Screen> {
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let last = store.setting(&format!("{TAB}{space}")).ok()??;
        let tabs = shown(store, self.screens.tabs, board, Some(space)).ok()?;
        let last = tabs.into_iter().find(|(name, _)| *name == last);
        last.map(|(_, screen)| screen)
    }

    /// Opens a space without a board, on the tab that was used last in it.
    pub(crate) fn open_space(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.last_tab_in(None, space);
        self.go(
            last.unwrap_or_else(|| (space::LIST.screen)(None, space)),
            window,
            cx,
        );
    }

    /// Opens the first board of a space, or its own screens when it has none.
    pub(crate) fn open_any_space(
        &mut self,
        space: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.first_board_of(space) {
            Some(board) => self.open_board(&board, window, cx),
            None => self.open_space(space, window, cx),
        }
    }

    /// The space of the open screen.
    pub(crate) fn current_space(&self) -> Option<&str> {
        match self.current_board() {
            Some(board) => self.board(board)?.space_id.as_deref(),
            None => Some(self.screens.here.as_ref()?.screen.of_space()?.0),
        }
    }

    /// Remembers that someone opened this.
    pub(crate) fn viewed(&self, what: &Viewed) {
        if let Some(store) = self.copy.store.borrow_mut().as_mut() {
            // Without it, only a list of recent things misses one.
            let _ = store.view(what, Utc::now());
        }
    }

    fn remember_tab(&mut self, cx: &mut Context<Self>) {
        let on = self.screens.on().map(|at| self.screens.shown[at].0);
        if let Some((tab, space)) = on.zip(self.current_space()) {
            self.set(&format!("{TAB}{space}"), tab, cx);
        }
    }

    pub(crate) fn show(&mut self, to: Spot, window: &mut Window, cx: &mut Context<Self>) {
        // It would be behind that, such as after a press on a person in the page.
        self.end_presenting(window, cx);
        let crossing = (self.screens.side() != to.side).then(|| self.leave_side(&to, window, cx));
        let is_other = self.current_board() != to.board.as_deref();
        // It is about a card of that board, or it would hide the new screen.
        // Another one takes its place below, and that saves what someone typed.
        let has_next = to.item.is_some() && to.item == self.panel.read(cx).item();
        if self.panel.read(cx).item().is_some()
            && !has_next
            && (is_other || self.panel_covers(window, cx))
        {
            let had_keyboard = self.panel.read(cx).focus.contains_focused(window, cx);
            self.panel.update(cx, |panel, cx| panel.close(cx));
            if had_keyboard {
                self.focus_of(&to.screen, cx).focus(window, cx);
            }
        }
        self.uncover(&to.screen, window, cx);
        let item = to.item;
        let before = window.focused(cx);
        let was_in_view = self.view_focus.contains_focused(window, cx);
        self.enter(to, window, cx);
        // What had the keyboard is gone, and Tab would start above the screen.
        if was_in_view && window.focused(cx) == before {
            let page = self.wiki_focus(cx);
            let page = page.or_else(|| self.back_in_results(cx));
            // Back on the row that they opened.
            let page = page.or_else(|| Some(self.home_page()?.focus_handle(cx)));
            let to = page.or_else(|| self.screens.view().map(|_| self.view_focus.clone()));
            to.unwrap_or_else(|| self.board_area.read(cx).focus.clone())
                .focus(window, cx);
        }
        if let Some(crossing) = crossing {
            self.arrive(crossing, window, cx);
        }
        if let Some(item) = item {
            self.show_alone(item, window, cx);
        }
        self.remember_tab(cx);
        self.remember_window(cx);
    }

    /// Makes this the open screen. What was in front of the last one is gone by now.
    pub(crate) fn enter(&mut self, mut to: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let is_other = self.current_board() != to.board.as_deref();
        self.wiki.going = None;
        if is_other {
            self.under_insights = None;
        }
        if let Some(board) = to.board.clone().filter(|_| is_other) {
            self.viewed(&Viewed::Board(board.clone()));
            self.used(board, cx);
        }
        if let (None, Some((space, _))) = (&to.board, to.screen.of_space()) {
            self.viewed(&Viewed::Space(space.into()));
        }
        // Only for now: later the report shows what someone chose in it.
        let about = match &mut to.screen {
            Screen::Reports { about, .. } => about.take(),
            _ => None,
        };
        self.remember_spot(&to, cx);
        if let (Some(about), Screen::Reports { board, report, .. }) = (about, &to.screen) {
            let view = reports::view(self, board, *report, Some(&about), window, cx);
            let views = &mut self.screens.views;
            views.retain(|(screen, _)| *screen != to.screen);
            views.push((to.screen.clone(), view));
        }
        self.screens.here = Some(to);
        self.show_screen(window, cx);
    }

    /// The next start opens this.
    pub(crate) fn remember_spot(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        // Without it, only the next start is different.
        if let Ok(spot) = serde_json::to_string(spot) {
            self.set(LAST, &spot, cx);
        }
    }

    /// Makes the view of the open screen when it has none yet.
    pub(crate) fn show_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_in_plan = self.plan_now();
        if let Some(spot) = &self.screens.here {
            let screen = spot.screen.clone();
            if let Screen::Reports { board, .. } = &screen {
                let reports = self.reports.clone();
                reports.update(cx, |source, cx| source.follow_lanes(board, cx));
            }
            let views = &mut self.screens.views;
            if let Screen::Docs { content: None, .. } = screen {
                // Its list of spaces and what is chosen in it can be old.
                views.retain(|(it, _)| *it != screen);
            }
            let old = views.iter().position(|(it, _)| *it == screen);
            let view = match old.map(|at| views.remove(at)) {
                Some((_, view)) => {
                    if let Ok(list) = view.clone().downcast::<List>() {
                        list.update(cx, |list, cx| list.read_again(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<PlansPage>() {
                        page.update(cx, |page, cx| page.read(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<ForYou>() {
                        // Someone was elsewhere in the meantime.
                        page.update(cx, |page, cx| page.read_again(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<PageView>() {
                        page.update(cx, |page, cx| page.show(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<HomePage>() {
                        page.update(cx, |page, cx| page.show(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<TasksPage>() {
                        page.update(cx, |page, cx| page.show(cx));
                    }
                    if let Ok(profile) = view.clone().downcast::<ProfileView>() {
                        profile.update(cx, |profile, cx| profile.show(cx));
                    }
                    if let Ok(list) = view.clone().downcast::<SpacesView>() {
                        list.update(cx, |list, cx| list.show(cx));
                    }
                    if let Ok(blog) = view.clone().downcast::<BlogView>() {
                        blog.update(cx, |blog, cx| blog.show(cx));
                    }
                    if let Ok(space) = view.clone().downcast::<SpaceView>() {
                        space.update(cx, |space, cx| space.read(cx));
                    }
                    if let Ok(settings) = view.clone().downcast::<SettingsView>() {
                        settings.update(cx, |it, cx| it.show(cx));
                    }
                    if let Ok(templates) = view.clone().downcast::<Templates>() {
                        templates.update(cx, |it, cx| it.read(cx));
                    }
                    if let Ok(page) = view.clone().downcast::<FilesPage>() {
                        page.update(cx, |page, cx| page.show(cx));
                    }
                    if let Ok(list) = view.clone().downcast::<ManageView>() {
                        list.update(cx, |list, cx| list.show(cx));
                    }
                    if let Ok(list) = view.clone().downcast::<Notifications>() {
                        list.update(cx, |list, cx| list.read(cx));
                    }
                    Some(view)
                }
                None => make(&screen, self, window, cx),
            };
            if let Some(view) = view {
                let views = &mut self.screens.views;
                if views.len() >= KEPT {
                    // The one that waits on the other side stays, however many pages someone opens,
                    // and so does what is in another tab of the window.
                    let waits = self.screens.left.iter().map(Left::screen);
                    let waits: Vec<_> = waits.chain(self.screens.window.screens()).collect();
                    let oldest = views.iter().position(|(it, _)| !waits.contains(&it));
                    if let Some(oldest) = oldest {
                        views.remove(oldest);
                    }
                }
                views.push((screen, view));
            }
        }
        self.dashboard_opened(cx);
        self.screen_changed(cx);
        self.follow_in_tree(window, cx);
        self.show_board(cx);
        self.follow_plan(cx);
        if was_in_plan != self.plan_now() {
            // What it asks is about that plan, or about Jira.
            self.close_asking(window, cx);
        }
        self.tell_spaces(cx);
        if !self.can_be_full(cx) {
            self.full_screen(false, window, cx);
        }
        if let Some(on) = self.screens.on() {
            self.screens.scroll.scroll_to_item(on);
        }
        cx.notify();
    }

    /// Has sync fetch what someone can make in the spaces on the screen.
    pub(crate) fn tell_spaces(&self, cx: &App) {
        let Some(sync) = &self.sync else { return };
        let mut spaces: Vec<String> = match self.screens.plan() {
            Some(plan) => plan.read(cx).spaces.clone(),
            None => {
                let space = self.current_space();
                let space = space.filter(|_| self.current_board().is_none());
                space.map(String::from).into_iter().collect()
            }
        };
        // What someone may do with the one in the panel, also when its space isn't on the screen.
        let open = self.panel.read(cx).item().and_then(|id| self.item(id));
        let space = open.and_then(|it| Some(it.fields["project"]["id"].as_str()?.to_string()));
        let store = self.copy.store.borrow();
        let is_due = |space: &String| {
            let due = store.as_ref().map(|it| it.is_space_due(space, Utc::now()));
            matches!(due, Some(Ok(true)))
        };
        spaces.extend(space.filter(|it| !spaces.contains(it) && is_due(it)));
        sync.open_spaces(spaces);
    }

    /// The one in this setting, also when it is gone.
    pub(crate) fn stored_spot(&self, setting: &str) -> Option<Spot> {
        let store = self.copy.store.borrow();
        let spot = store.as_ref()?.setting(setting).ok().flatten()?;
        // Another version of Jirst can have screens that this one doesn't know.
        serde_json::from_str(&spot).ok()
    }

    /// The screen that was open last, for the start. When its board is gone, that is "All work".
    pub(crate) fn last_spot(&self, setting: &str) -> Option<Spot> {
        let spot = self.stored_spot(setting);
        let of = |id: String| Spot::in_jira(Screen::Board(id.clone()), Some(id));
        let spot: Spot = spot.or_else(|| self.last_board().map(of))?;
        Some(self.or_all_work(spot))
    }

    /// This place, or "All work" when it is gone. A work item that has the whole width stays.
    pub(crate) fn or_all_work(&self, spot: Spot) -> Spot {
        match self.is_there(&spot) {
            true => spot,
            false => Spot {
                item: spot.item,
                ..Spot::in_jira(Screen::AllWork, None)
            },
        }
    }

    /// Reads which tabs the open board or space has.
    pub(crate) fn read_tabs(&mut self) {
        let (board, space) = (self.current_board(), self.current_space());
        let store = self.copy.store.borrow();
        let store = store.as_ref().filter(|_| board.or(space).is_some());
        // An unreadable copy says so on the board.
        let tabs = store.and_then(|it| shown(it, self.screens.tabs, board, space).ok());
        self.screens.shown = tabs.unwrap_or_default();
    }

    /// The tabs of the open board or space. `None` when there is nothing to choose.
    pub(crate) fn tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.screens.shown.is_empty() {
            return None;
        }
        let names = self.screens.shown.iter().map(|(name, _)| (*name, None));
        let shell = cx.weak_entity();
        let open = move |at: usize, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some((_, screen)) = shell.screens.shown.get(at).cloned() {
                    shell.go(screen, window, cx);
                }
            });
        };
        let on = self.screens.on();
        let (scroll, has_keys) = (&self.screens.scroll, self.has_shortcuts);
        let row = Tabs {
            on,
            scroll,
            has_keys,
            surface: cx.roles().page,
        };
        Some(row.draw("Screens", names, open, cx))
    }
}

/// A row of tabs, with what they are about. It is one tab stop: the arrow keys go along it, and Enter opens one.
pub fn tab_row(
    label: &'static str,
    names: impl Iterator<Item = &'static str>,
    on: Option<usize>,
    open: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    scroll: &ScrollHandle,
    // What the row lies on.
    surface: Hsla,
    cx: &App,
) -> AnyElement {
    let names = names.map(|name| (name, None));
    counted_tabs(label, names, on, open, scroll, surface, cx)
}

/// The same with how many things are on a tab.
pub fn counted_tabs(
    label: &'static str,
    names: impl Iterator<Item = (&'static str, Option<usize>)>,
    on: Option<usize>,
    open: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    scroll: &ScrollHandle,
    surface: Hsla,
    cx: &App,
) -> AnyElement {
    let row = Tabs {
        on,
        scroll,
        has_keys: false,
        surface,
    };
    row.draw(label, names, open, cx)
}

struct Tabs<'a> {
    on: Option<usize>,
    scroll: &'a ScrollHandle,
    /// Whether a tooltip says the key of each tab.
    has_keys: bool,
    surface: Hsla,
}

impl Tabs<'_> {
    fn draw(
        self,
        label: &'static str,
        names: impl Iterator<Item = (&'static str, Option<usize>)>,
        open: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
        cx: &App,
    ) -> AnyElement {
        let Tabs {
            on,
            scroll,
            has_keys,
            surface,
        } = self;
        let roles = cx.roles();
        let names: Vec<_> = names.collect();
        let count = names.len();
        let tabs = names.into_iter().enumerate().map(|(at, (name, count_on))| {
            let text = match count_on {
                Some(count) => format!("{name} {}", crate::shell::thousands(count as u64)).into(),
                None => SharedString::from(name),
            };
            let (is_on, open) = (on == Some(at), open.clone());
            let scroll = scroll.clone();
            let line = div().absolute().left_2().right_2().bottom_0().h(px(2.));
            let keys = shortcuts::keys_of(&GoToTab(name), has_keys);
            base::Tab::new(SharedString::from(format!("tab-{}", name.to_lowercase())))
                // Their keys don't follow the order of the tabs, so nobody can guess them.
                .when_some(keys, |tab, keys| {
                    tab.tooltip(move |window, cx| {
                        let keys = Kbd::label(shortcuts::spoken(keys));
                        Tooltip::new(name).key_binding(Some(keys)).build(window, cx)
                    })
                })
                .accessibility_label(text.clone())
                .selected(is_on)
                .set_position(at + 1, count)
                .on_click(move |_, window, cx| open(at, window, cx))
                // An arrow key brought the keyboard here, and this tab can be out of view.
                .on_key_up(move |_, window, _| {
                    scroll.scroll_to_item(at);
                    window.refresh();
                })
                .relative()
                .flex_shrink_0()
                .h_8()
                .px_2()
                .rounded(cx.theme().radius)
                .text_color(if is_on {
                    roles.accent_text
                } else {
                    roles.text_muted
                })
                .when(!is_on, |tab| {
                    tab.hover(|tab| tab.bg(roles.hover).text_color(roles.text))
                        .active(|tab| tab.bg(roles.pressed))
                })
                // The shadow fills what is see-through, so it needs a background.
                .focus_visible(|tab| tab.bg(surface).shadow(vec![ring(roles.accent_text, 2.)]))
                .child(text)
                .when(is_on, |tab| tab.child(line.bg(roles.accent_text)))
        });
        let row = base::Tabs::new("tabs")
            .aria_label(label)
            .flex()
            .gap_1()
            // Room for the ring, which would be cut off.
            .p_0p5()
            // Room for the scrollbar, below the line of the open tab.
            .pb(px(10.))
            .overflow_x_scroll()
            .track_scroll(scroll)
            .children(tabs);
        // Without it, nothing says that there are more tabs.
        // It stays in the room below the tabs, or it would take the clicks on their lower edge.
        let scrollbar = Scrollbar::horizontal(scroll)
            .mode(ScrollbarMode::Always)
            .styles(|styles| {
                styles
                    .track(|track| track.width(px(8.)))
                    .track_hover(|track| track.width(px(8.)))
                    .track_active(|track| track.width(px(8.)))
                    .thumb(|thumb| thumb.width(px(6.)).inset(px(1.)))
                    .thumb_hover(|thumb| thumb.width(px(6.)).inset(px(1.)))
                    .thumb_active(|thumb| thumb.width(px(6.)).inset(px(1.)))
            });
        let scroll = scroll.clone();
        div()
            .id("tab-row")
            // The open tab can be out of view when it opens or when the window gets smaller.
            .on_prepaint(move |bounds, window, cx| {
                let now = (on, bounds.size.width);
                let seen = window.use_keyed_state("open-tab", cx, |_, _| (None, px(0.)));
                if let Some(at) = on
                    && seen.update(cx, |seen, _| std::mem::replace(seen, now) != now)
                {
                    scroll.scroll_to_item(at);
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .relative()
            .flex_shrink_0()
            // The names line up with the filters below.
            .px_1p5()
            .text_sm()
            .key_context(shortcuts::TABS)
            .child(row)
            .child(div().absolute().inset_0().child(scrollbar))
            .test_support()
            .into_any_element()
    }
}
