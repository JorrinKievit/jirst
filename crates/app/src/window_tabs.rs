//! The tabs of the window. Each is a place: a screen, or one work item with the whole width.
//!
//! There is one [`Shell`] with one panel. A tab that isn't in front only knows where someone was, so
//! it costs next to nothing, and a work item that is open in two tabs has one draft. Going to a tab
//! puts away what is on the screen and brings back what the other one had.

pub mod opens;
mod strip;
#[cfg(test)]
pub(crate) mod tests;

use std::cmp::Reverse;

use gpui_kit::{
    Action, App, Bounds, Context, Div, FocusHandle, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseUpEvent, Pixels, PlatformInput, Point, SharedString, WeakFocusHandle, Window, actions,
    assets::IconName,
    canvas,
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
};
use jirst_core::{edits::is_new, search::Part, wiki::find::Filters};
use serde::{Deserialize, Serialize};

pub use strip::{Strip, title_bar};

use crate::{
    all_work::{Base, Search},
    board::card::{browse_url, is_new_key, shown_key, summary, work_type_of},
    palette::Command,
    panel::Kept,
    screens::{Screen, Spot, content_of, rename_content},
    shell::Shell,
    shortcuts::{BARS, CARDS, Group, Place, SIDEBAR, Shortcut, TABLE, keys_of},
    ui::{WorkType, time_until_drawn},
    wiki::{
        links::look_of,
        page::{Goal, PageView},
        screens::WikiScreen,
        side::{Left, Side},
        side_panel::SidePanel,
    },
};

/// The setting with the tabs, for the next start.
const TABS: &str = "app.window_tabs";
/// The setting with the [`TabPlace`].
const PLACE: &str = "app.window_tabs.place";
/// How many work items someone can open in tabs in one go.
const AT_ONCE: usize = 20;
/// How often what opens something can wait for a view, after a click.
const WAITS: usize = 5;
/// How many closed tabs can come back.
const CLOSED: usize = 20;

actions!(
    jirst,
    [
        NewTab,
        CloseTab,
        ReopenTab,
        NextTab,
        PreviousTab,
        EnterInTab,
        TabEarlier,
        TabLater,
        SearchTabs
    ]
);

/// Goes to the tab at this place, from 1. The last one is at 9, however many there are.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = jirst, no_json)]
pub struct GoToOpenTab(pub usize);

const fn key(
    name: &'static str,
    keys: &'static [&'static str],
    action: fn() -> Box<dyn Action>,
) -> Shortcut {
    Shortcut {
        name,
        side: None,
        // Someone who writes a comment goes and looks something up.
        place: Place::AlsoWhileTyping,
        keys,
        action,
    }
}

pub const KEYS: Group = Group {
    name: "Tabs of the window",
    shortcuts: &[
        key("New tab", &["secondary-t"], || Box::new(NewTab)),
        key("Close tab", &["secondary-w"], || Box::new(CloseTab)),
        key(
            "Open the tab again that you closed",
            &["secondary-shift-t"],
            || Box::new(ReopenTab),
        ),
        Shortcut {
            name: "Open what the keyboard is on in a tab",
            // Confluence has its own: there it can be a link in a text.
            side: Some(Side::Jira),
            place: Place::Main,
            keys: &["secondary-enter"],
            action: || Box::new(EnterInTab),
        },
        key("Next tab", &["ctrl-tab", "ctrl-pagedown"], || {
            Box::new(NextTab)
        }),
        key("Previous tab", &["ctrl-shift-tab", "ctrl-pageup"], || {
            Box::new(PreviousTab)
        }),
        key(
            "Move the tab one place earlier",
            &["ctrl-shift-pageup"],
            || Box::new(TabEarlier),
        ),
        key(
            "Move the tab one place later",
            &["ctrl-shift-pagedown"],
            || Box::new(TabLater),
        ),
        key("Search tabs", &["secondary-shift-a"], || {
            Box::new(SearchTabs)
        }),
        key("Go to tab 1", &["secondary-1"], || Box::new(GoToOpenTab(1))),
        key("Go to tab 2", &["secondary-2"], || Box::new(GoToOpenTab(2))),
        key("Go to tab 3", &["secondary-3"], || Box::new(GoToOpenTab(3))),
        key("Go to tab 4", &["secondary-4"], || Box::new(GoToOpenTab(4))),
        key("Go to tab 5", &["secondary-5"], || Box::new(GoToOpenTab(5))),
        key("Go to tab 6", &["secondary-6"], || Box::new(GoToOpenTab(6))),
        key("Go to tab 7", &["secondary-7"], || Box::new(GoToOpenTab(7))),
        key("Go to tab 8", &["secondary-8"], || Box::new(GoToOpenTab(8))),
        key("Go to the last tab", &["secondary-9"], || {
            Box::new(GoToOpenTab(9))
        }),
    ],
};

/// What those keys do in the main window, and who hears that someone clicks with Ctrl held.
pub fn act(root: Div, cx: &mut Context<Shell>) -> Div {
    let shell = cx.weak_entity();
    let listen = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        // Before anything that is clicked, also in a menu that lies over the window.
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            let how = match event.button {
                MouseButton::Left => InTab::of(event.modifiers, cx),
                MouseButton::Middle => Some(InTab::by_middle(event)),
                _ => return,
            };
            if phase.capture() {
                let _ = shell.update(cx, |shell, cx| shell.clicks(how, cx));
            }
        });
    };
    let root = root.child(canvas(|_, _, _| (), listen).absolute().size_0());
    root.on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
        .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
            this.close_tab(this.screens.window.front, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ReopenTab, window, cx| this.reopen_tab(window, cx)))
        .capture_action(cx.listener(|this, _: &EnterInTab, _, cx| {
            this.clicks(Some(InTab::Behind), cx);
        }))
        .on_action(cx.listener(|this, _: &EnterInTab, window, cx| {
            let rows = [CARDS, SIDEBAR, TABLE, BARS];
            let stack = window.context_stack();
            if !stack
                .iter()
                .any(|it| rows.iter().any(|row| it.contains(row)))
            {
                // Others have the key for something else, such as sending a comment.
                this.clicks(None, cx);
                return cx.propagate();
            }
            let shell = cx.weak_entity();
            // What Enter does there, as a click for a tab.
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| shell.clicks(Some(InTab::Behind), cx));
                let enter = Keystroke {
                    key: "enter".into(),
                    ..Keystroke::default()
                };
                window.dispatch_keystroke(enter.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: enter }), cx);
            });
        }))
        .on_action(cx.listener(|this, _: &TabEarlier, _, cx| this.move_front_tab(-1, cx)))
        .on_action(cx.listener(|this, _: &TabLater, _, cx| this.move_front_tab(1, cx)))
        .on_action(cx.listener(|this, _: &SearchTabs, window, cx| this.search_tabs(window, cx)))
        .on_action(cx.listener(|this, _: &NextTab, window, cx| {
            let tabs = &this.screens.window;
            this.go_to_tab((tabs.front + 1) % tabs.all.len(), window, cx);
        }))
        .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
            let tabs = &this.screens.window;
            let count = tabs.all.len();
            this.go_to_tab((tabs.front + count - 1) % count, window, cx);
        }))
        .on_action(cx.listener(|this, GoToOpenTab(at), window, cx| {
            let count = this.screens.window.all.len();
            let at = if *at == 9 { count } else { *at };
            if at <= count {
                this.go_to_tab(at - 1, window, cx);
            }
        }))
}

/// Where the tabs are in the window. Everyone chooses that on their own computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabPlace {
    #[default]
    TitleBar,
    /// In the place of the name of the screen, next to "Search".
    NameRow,
    OwnRow,
    Sidebar,
}

impl TabPlace {
    pub const ALL: [TabPlace; 4] = [
        TabPlace::TitleBar,
        TabPlace::NameRow,
        TabPlace::OwnRow,
        TabPlace::Sidebar,
    ];

    /// In "Personal settings".
    pub fn name(self) -> &'static str {
        match self {
            TabPlace::TitleBar => "In the title bar",
            TabPlace::NameRow => "In the row with Search",
            TabPlace::OwnRow => "In a row of their own",
            TabPlace::Sidebar => "In the sidebar",
        }
    }

    /// In the setting.
    pub fn word(self) -> &'static str {
        match self {
            TabPlace::TitleBar => "title-bar",
            TabPlace::NameRow => "name-row",
            TabPlace::OwnRow => "own-row",
            TabPlace::Sidebar => "sidebar",
        }
    }
}

/// How something opens in a new tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InTab {
    /// Someone goes on where they are.
    Behind,
    Front,
}

impl InTab {
    /// A middle click is one with Ctrl.
    pub fn by_middle(event: &MouseUpEvent) -> InTab {
        match event.modifiers.shift {
            true => InTab::Front,
            false => InTab::Behind,
        }
    }

    /// With these keys held, as in a browser.
    pub fn of(keys: Modifiers, cx: &App) -> Option<InTab> {
        (keys.secondary(cx) && !keys.alt).then_some(match keys.shift {
            true => InTab::Front,
            false => InTab::Behind,
        })
    }
}

/// A place that isn't on the screen now.
#[derive(Default)]
pub struct Away {
    here: Option<Spot>,
    before: Vec<Spot>,
    after: Vec<Spot>,
    left: Option<Left>,
    panel: Option<Kept>,
    under_insights: Option<Kept>,
    before_panel: Option<FocusHandle>,
    side: SidePanel,
    /// What "All work" looked for. Another tab can have it look for something else.
    search: Option<Search>,
    /// The query of its filter when someone opened that, to know what they changed.
    filter_jql: Option<String>,
    /// What the page "Search" of Confluence looks for, the first time.
    wiki_search: Option<Filters>,
    focus: Option<WeakFocusHandle>,
    /// How far the sidebar was scrolled.
    sidebar: Point<gpui_kit::Pixels>,
    /// The keyboard was in the field for a new comment.
    is_writing: bool,
    /// Where it opens, the first time.
    part: Option<Part>,
    goal: Option<Goal>,
}

impl Away {
    pub fn at(spot: Spot) -> Away {
        Away {
            here: Some(spot),
            ..Away::default()
        }
    }

    pub fn with_search(self, search: Search) -> Away {
        let search = Some(search);
        Away { search, ..self }
    }

    pub fn with_wiki_search(self, wiki_search: Option<Filters>) -> Away {
        Away {
            wiki_search,
            ..self
        }
    }

    pub fn with_goal(self, goal: Option<Goal>) -> Away {
        Away { goal, ..self }
    }

    fn screens(&self) -> impl Iterator<Item = &Screen> {
        let here = self.here.iter().map(|it| &it.screen);
        here.chain(self.left.iter().map(Left::screen))
    }
}

struct OpenTab {
    id: u64,
    /// The tab that it was opened from, so the next one from there comes after it.
    opener: Option<u64>,
    /// `None` for the one in front.
    away: Option<Away>,
    /// It stays at the start, and "Close other tabs" leaves it.
    is_pinned: bool,
    /// A higher one was in front later.
    seen: u64,
}

/// A tab that someone closed.
struct Closed {
    /// The one that it had.
    id: u64,
    /// The place that it had.
    at: usize,
    is_pinned: bool,
    away: Away,
}

pub struct WindowTabs {
    /// Never empty.
    all: Vec<OpenTab>,
    front: usize,
    last_id: u64,
    /// What opens now goes in a new tab, whatever keys are held.
    next: Option<InTab>,
    /// What the click that goes on now asks for. The keys that are down don't say it: a shortcut has
    /// Ctrl for itself, and an answer of Jira can come at any time.
    clicked: Option<InTab>,
    /// How many clicks there were, because the end of one can come after the start of the next.
    clicks: u64,
    /// The last one was closed last.
    closed: Vec<Closed>,
    /// What the setting has.
    stored: String,
    /// What someone chose.
    place: TabPlace,
}

impl Default for WindowTabs {
    fn default() -> WindowTabs {
        WindowTabs {
            all: vec![OpenTab {
                id: 0,
                opener: None,
                away: None,
                is_pinned: false,
                seen: 1,
            }],
            front: 0,
            last_id: 0,
            next: None,
            clicked: None,
            clicks: 0,
            closed: Vec::new(),
            stored: String::new(),
            place: TabPlace::default(),
        }
    }
}

impl WindowTabs {
    pub fn count(&self) -> usize {
        self.all.len()
    }

    pub fn front(&self) -> usize {
        self.front
    }

    /// Those that aren't in front.
    fn away(&self) -> impl Iterator<Item = &Away> {
        self.all.iter().filter_map(|it| it.away.as_ref())
    }

    /// What the tabs that aren't in front show.
    pub fn screens(&self) -> impl Iterator<Item = &Screen> {
        self.away().flat_map(Away::screens)
    }

    /// The boards of those.
    pub fn boards(&self) -> impl Iterator<Item = &str> {
        let here = self.away().filter_map(|it| it.here.as_ref());
        here.filter_map(|it| it.board.as_deref())
    }

    /// The pages of Confluence that are at the side in them.
    pub fn side_pages(&self) -> impl Iterator<Item = gpui_kit::Entity<PageView>> {
        self.away().flat_map(|it| it.side.pages())
    }

    /// The content that waits behind those.
    pub fn waiting(&self) -> impl Iterator<Item = u64> {
        self.away().flat_map(|it| it.side.waiting())
    }

    /// Confluence has this content now, by another id than it had here.
    pub fn content_is_made(&mut self, was: u64, now: u64) {
        let closed = self.closed.iter_mut().map(|it| &mut it.away);
        let all = self.all.iter_mut().filter_map(|it| it.away.as_mut());
        for away in all.chain(closed) {
            away.side.content_is_made(was, now);
            if let Some(left) = &mut away.left {
                rename_content(left.screen_mut(), was, now);
            }
            let ways = away.before.iter_mut().chain(&mut away.after);
            for spot in ways.chain(&mut away.here) {
                rename_content(&mut spot.screen, was, now);
            }
        }
    }

    /// Closes the tabs of content that is gone. "Back" and "Forward" don't go there in the others.
    pub fn forget_content(&mut self, id: u64) {
        let closed = self.closed.iter_mut().map(|it| &mut it.away);
        let all = self.all.iter_mut().filter_map(|it| it.away.as_mut());
        for away in all.chain(closed) {
            let is_other = |spot: &Spot| content_of(&spot.screen) != Some(id);
            away.before.retain(is_other);
            away.after.retain(is_other);
            away.left.take_if(|it| content_of(it.screen()) == Some(id));
        }
        self.keep(|away| {
            let here = away.here.as_ref();
            here.is_none_or(|it| it.item.is_some() || content_of(&it.screen) != Some(id))
        });
    }

    /// The same for work items.
    fn forget_items(&mut self, is_gone: impl Fn(u64) -> bool) {
        self.keep(|away| {
            let item = away.here.as_ref().and_then(|it| it.item);
            !item.is_some_and(&is_gone)
        });
    }

    /// Nobody can open it any more.
    pub fn leave_confluence(&mut self) {
        self.keep(|away| {
            let here = away.here.as_ref();
            here.is_none_or(|it| it.side == Side::Jira || it.item.is_some())
        });
    }

    fn keep(&mut self, is_kept: impl Fn(&Away) -> bool) {
        let front = self.all[self.front].id;
        self.all.retain(|it| it.away.as_ref().is_none_or(&is_kept));
        self.closed.retain(|it| is_kept(&it.away));
        self.front = self.place_of(front).unwrap_or_default();
    }

    fn place_of(&self, id: u64) -> Option<usize> {
        self.all.iter().position(|it| it.id == id)
    }

    fn insert(&mut self, at: usize, opener: Option<u64>, away: Away) {
        self.last_id += 1;
        let tab = OpenTab {
            id: self.last_id,
            opener,
            away: Some(away),
            is_pinned: false,
            seen: 0,
        };
        self.all.insert(at, tab);
        self.front += usize::from(at <= self.front);
    }

    /// Where a tab goes that someone opens from the one in front: after the others from there.
    fn next_place(&self) -> usize {
        let front = Some(self.all[self.front].id);
        // Those that are pinned come before it.
        let first = self.pinned().max(self.front + 1);
        let after = self.all[first..].iter();
        first + after.take_while(|it| it.opener == front).count()
    }

    /// How many are pinned. They are the first ones.
    pub fn pinned(&self) -> usize {
        self.all.iter().take_while(|it| it.is_pinned).count()
    }

    /// Those that are pinned stay together.
    fn move_to(&mut self, from: usize, to: usize) {
        let front = self.all[self.front].id;
        let tab = self.all.remove(from);
        let pinned = self.pinned();
        let to = match tab.is_pinned {
            true => to.min(pinned),
            false => to.clamp(pinned, self.all.len()),
        };
        self.all.insert(to, tab);
        self.front = self.place_of(front).unwrap_or_default();
    }

    /// It goes to the end of those that are pinned, or to the start of the others.
    fn pin(&mut self, at: usize, is_pinned: bool) {
        self.all[at].is_pinned = is_pinned;
        let front = self.all[self.front].id;
        let tab = self.all.remove(at);
        let to = self.pinned();
        self.all.insert(to, tab);
        self.front = self.place_of(front).unwrap_or_default();
    }
}

/// What the next start has to know of a tab.
#[derive(Serialize, Deserialize)]
struct StoredTab {
    spot: Spot,
    search: Option<Search>,
    #[serde(default)]
    filter_jql: Option<String>,
    #[serde(default)]
    is_pinned: bool,
    /// Of a tab that wasn't in front yet.
    #[serde(default)]
    wiki_search: Option<Filters>,
}

#[derive(Serialize, Deserialize)]
struct StoredTabs {
    front: usize,
    all: Vec<StoredTab>,
}

/// A tab as it is drawn.
pub struct ShownTab {
    pub id: u64,
    /// Of a work item.
    pub key: Option<SharedString>,
    pub name: SharedString,
    pub look: TabLook,
    /// Someone started a comment there that they didn't send.
    pub has_draft: bool,
    pub is_pinned: bool,
}

pub enum TabLook {
    Item(WorkType),
    Icon(IconName),
}

/// What the palette can do with the tab in front.
pub fn commands(shell: &Shell) -> Vec<Command> {
    let tabs = &shell.screens.window;
    let pin = match tabs.all[tabs.front].is_pinned {
        true => "Unpin tab",
        false => "Pin tab",
    };
    let command = |name: &'static str, icon, keys, run| Command {
        name: name.into(),
        icon,
        keys,
        run,
    };
    let mut all = vec![
        command(
            "Duplicate tab",
            IconName::Copy,
            None,
            |shell, window, cx| {
                shell.duplicate_tab(shell.front_tab(), window, cx);
            },
        ),
        command(
            "Search tabs",
            IconName::Search,
            keys_of(&SearchTabs, true),
            Shell::search_tabs,
        ),
    ];
    if tabs.count() > 1 {
        all.push(command(pin, IconName::Pin, None, |shell, window, cx| {
            shell.pin_tab(shell.front_tab(), window, cx);
        }));
        all.push(command(
            "Close other tabs",
            IconName::X,
            None,
            |shell, window, cx| {
                shell.close_other_tabs(shell.front_tab(), window, cx);
            },
        ));
        all.push(command(
            "Close all tabs",
            IconName::X,
            None,
            Shell::close_all_tabs,
        ));
    }
    all
}

impl ShownTab {
    /// Everything at once.
    pub fn title(&self) -> SharedString {
        match &self.key {
            Some(key) => format!("{key} {}", self.name).into(),
            None => self.name.clone(),
        }
    }
}

impl Shell {
    /// Whether what opens now goes in a tab.
    pub(crate) fn wants_tab(&self) -> bool {
        let tabs = &self.screens.window;
        tabs.next.or(tabs.clicked).is_some()
    }

    /// The same for what opens it. It is asked once per thing.
    pub(crate) fn asks_for_tab(&mut self) -> Option<InTab> {
        let tabs = &mut self.screens.window;
        let clicked = tabs.clicked.take();
        tabs.next.take().or(clicked)
    }

    /// Someone clicks or presses Enter. Whatever opens because of that hears how.
    fn clicks(&mut self, how: Option<InTab>, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        tabs.clicked = how;
        tabs.clicks += 1;
        if how.is_some() {
            Self::forget_click(tabs.clicks, WAITS, cx);
        }
    }

    /// What opens something often waits until a view is done, so the click ends after some of those.
    fn forget_click(click: u64, waits: usize, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                if waits > 0 {
                    return Self::forget_click(click, waits - 1, cx);
                }
                let tabs = &mut shell.screens.window;
                tabs.clicked.take_if(|_| tabs.clicks == click);
            });
        });
    }

    /// Has whatever this opens go in a new tab.
    pub(crate) fn in_tab(
        &mut self,
        how: InTab,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        self.screens.window.next = Some(how);
        open(self, window, cx);
        self.screens.window.next = None;
    }

    /// Opens a place in a new tab, or goes to the tab that has it. That happens after this event,
    /// because the screen that someone clicks in is busy now, and this asks it what it shows.
    pub(crate) fn open_tab(
        &mut self,
        to: Away,
        how: InTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.defer_in(window, move |this, window, cx| {
            this.open_tab_now(to, how, window, cx);
        });
    }

    fn open_tab_now(
        &mut self,
        mut to: Away,
        how: InTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        to.here = to.here.map(|it| self.settled(it));
        if let Some(at) = self.tab_with(&to, cx) {
            let tab = &mut self.screens.window.all[at];
            let id = tab.id;
            if let Some(away) = &mut tab.away {
                away.part = to.part.or(away.part.take());
                away.goal = to.goal.or(away.goal.take());
                away.wiki_search = to.wiki_search.or(away.wiki_search.take());
            }
            match how {
                InTab::Front => self.go_to_tab(at, window, cx),
                InTab::Behind => self.strip.update(cx, |strip, cx| strip.flash(id, cx)),
            }
            return;
        }
        let tabs = &mut self.screens.window;
        let (at, opener) = (tabs.next_place(), tabs.all[tabs.front].id);
        tabs.insert(at, Some(opener), to);
        match how {
            InTab::Front => self.go_to_tab(at, window, cx),
            InTab::Behind => self.remember_window(cx),
        }
        cx.notify();
    }

    /// Opens one work item in a tab, with the whole width.
    pub(crate) fn open_item_tab(
        &mut self,
        item: u64,
        part: Option<Part>,
        how: InTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.item_in_jira(item).is_none() {
            let text = "Only this plan has that work item, so it can't open in a tab";
            return self.say(text.into(), cx);
        }
        let to = Away {
            part,
            ..Away::at(self.alone(item))
        };
        self.open_tab(to, how, window, cx);
    }

    /// A work item gets a tab. When it is the one in the panel, it leaves that with its way back.
    pub(crate) fn item_to_tab(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.read(cx).item() != Some(self.id_now(item)) {
            return self.open_item_tabs(vec![item], window, cx);
        }
        let how = InTab::Front;
        let to = Away {
            panel: self.panel.update(cx, |panel, cx| panel.put_away(cx)),
            ..Away::at(self.alone(item))
        };
        self.open_tab(to, how, window, cx);
    }

    /// Opens these behind the tab in front.
    pub(crate) fn open_item_tabs(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for item in items.iter().take(AT_ONCE) {
            self.open_item_tab(*item, None, InTab::Behind, window, cx);
        }
        if items.len() > AT_ONCE {
            self.say(format!("Opened the first {AT_ONCE} in tabs"), cx);
        }
    }

    /// Where one work item with the whole width is, when someone opens it from here.
    fn alone(&self, item: u64) -> Spot {
        // In a tab a work item is as in Jira, without the changes of a plan.
        let here = self.screens.here.clone();
        let here = here.filter(|_| self.screens.plan().is_none());
        let here = here.unwrap_or_else(|| Spot::in_jira(Screen::AllWork, None));
        Spot {
            item: Some(self.id_now(item)),
            ..here
        }
    }

    /// The tab that shows the same as this would.
    fn tab_with(&self, to: &Away, cx: &App) -> Option<usize> {
        let wanted = to.here.as_ref()?;
        let same = |here: &Spot, search: Option<&Search>| {
            if here.item.is_some() || wanted.item.is_some() {
                return here.item.map(|it| self.id_now(it)) == wanted.item;
            }
            if wanted.screen == Screen::AllWork {
                // The row in the sidebar doesn't say what to look for.
                let is_same = to.search.is_none() || to.search.as_ref() == search;
                return here.screen == wanted.screen && is_same;
            }
            let content = content_of(&wanted.screen);
            here.side == wanted.side && content.is_some() && content == content_of(&here.screen)
                || here.screen == wanted.screen
        };
        let mut all = self.screens.window.all.iter();
        all.position(|tab| match &tab.away {
            Some(away) => {
                let here = away.here.as_ref();
                here.is_some_and(|it| same(it, away.search.as_ref()))
            }
            None => {
                let search = self.search_now(cx);
                let here = self.screens.here.as_ref();
                here.is_some_and(|it| same(it, search.as_ref()))
            }
        })
    }

    fn filter_jql_now(&self, cx: &App) -> Option<String> {
        let all_work = self.screens.all_work()?;
        all_work.read(cx).filter_jql().map(String::from)
    }

    fn search_now(&self, cx: &App) -> Option<Search> {
        let all_work = self.screens.all_work()?;
        Some(all_work.read(cx).searched().clone())
    }

    /// Brings a tab in front.
    pub(crate) fn go_to_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.screens.window.front;
        if at == front || at >= self.screens.window.all.len() {
            return;
        }
        time_until_drawn("tab", window);
        let away = self.put_tab_away(window, cx);
        self.screens.window.all[front].away = Some(away);
        self.bring_to_front(at, window, cx);
    }

    /// Takes everything of the front tab off the screen.
    fn put_tab_away(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Away {
        // It gives the keyboard back to what had it before.
        self.close_floating(window, cx);
        self.end_presenting(window, cx);
        let panel = self.panel.read(cx);
        let in_panel = panel.focus.contains_focused(window, cx);
        let is_writing = in_panel && panel.is_writing(window, cx);
        let focus = match in_panel {
            true => Some(panel.focus.clone()),
            false => window.focused(cx),
        };
        // Not one that stays, such as the tab that someone went to with a key.
        let in_strip = self.strip.read(cx).focus.contains_focused(window, cx);
        let focus = focus.filter(|it| !in_strip && self.focus().contains(it, window));
        let search = self.search_now(cx);
        let panel = self.panel.update(cx, |panel, cx| panel.put_away(cx));
        let ways = (Vec::new(), Vec::new(), None);
        let (before, after, left) = self.screens.change_ways(ways);
        Away {
            here: self.screens.here.clone(),
            before,
            after,
            left,
            panel,
            under_insights: self.under_insights.take(),
            before_panel: self.before_panel.take(),
            side: std::mem::take(&mut self.wiki.side),
            search,
            filter_jql: self.filter_jql_now(cx),
            wiki_search: None,
            focus: focus.map(|it| it.downgrade()),
            sidebar: self.sidebar_offset(),
            is_writing,
            part: None,
            goal: None,
        }
    }

    /// Shows this tab, after the last one was put away.
    fn bring_to_front(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        tabs.front = at;
        let seen = tabs.all.iter().map(|it| it.seen).max().unwrap_or_default();
        tabs.all[at].seen = seen + 1;
        let away = tabs.all[at].away.take().unwrap_or_default();
        self.screens
            .change_ways((away.before, away.after, away.left));
        self.wiki.side = away.side;
        let had_item = away.here.as_ref().is_some_and(|it| it.item.is_some());
        let to = away.here.map(|it| self.or_all_work(self.settled(it)));
        let to = to.unwrap_or_else(|| Spot::in_jira(Screen::AllWork, None));
        if had_item && to.item.is_none() {
            self.say("This work item isn't here any more".into(), cx);
        }
        let was_side = self.screens.side();
        let screen = to.screen.clone();
        let item = to.item;
        self.uncover(&screen, window, cx);
        let here = self.screens.here.as_ref();
        if here.is_some_and(|it| it.screen == screen && it.board == to.board && it.side == to.side)
        {
            // Such as a work item that someone opened from this board: that is still there.
            self.remember_spot(&to, cx);
            self.screens.here = Some(to);
            self.screen_changed(cx);
        } else {
            self.enter(to, window, cx);
        }
        self.under_insights = away.under_insights;
        self.before_panel = away.before_panel;
        if self.screens.side() != was_side {
            self.show_other_sidebar(away.sidebar);
        }
        if let Some(page) = self.side_page() {
            // It heard no news meanwhile.
            page.update(cx, |page, cx| page.show(cx));
        }
        let panel = self.panel.clone();
        if let Some(kept) = away.panel {
            let id_now = |item| self.item(item).map(|_| self.id_now(item));
            panel.update(cx, |panel, cx| panel.take_back(kept, id_now, cx));
        }
        if let Some(item) = item.filter(|it| panel.read(cx).item() != Some(*it)) {
            panel.update(cx, |panel, cx| panel.open(item, cx));
        }
        self.follow_plan(cx);
        self.tell_spaces(cx);
        if let Some(part) = away.part {
            panel.update(cx, |panel, cx| panel.go_to_part(part, cx));
        }
        if let Some(goal) = away.goal
            && let Some(page) = self.open_page()
        {
            page.update(cx, |page, cx| page.start_at(Some(goal), cx));
        }
        if let Some(search) = away.search
            && let Some(all_work) = self.screens.all_work()
            && *all_work.read(cx).searched() != search
        {
            // It asks the shell things while it opens.
            window.defer(cx, move |window, cx| {
                all_work.update(cx, |it, cx| {
                    it.come_back(search, away.filter_jql, window, cx)
                });
            });
        }
        if away.wiki_search.is_some() {
            self.show_wiki_search(away.wiki_search, window, cx);
        }
        let focus = away.focus.and_then(|it| it.upgrade());
        // The work item can be gone by now.
        let has_panel = panel.read(cx).item().is_some();
        let of_panel = panel.read(cx).focus.clone();
        let focus = focus.filter(|it| *it != of_panel || has_panel);
        let focus = match self.panel_covers(window, cx) {
            true => of_panel,
            false => focus
                .or_else(|| self.wiki_focus(cx))
                .unwrap_or_else(|| self.focus_of(&screen, cx)),
        };
        focus.focus(window, cx);
        if away.is_writing && has_panel {
            // It asks this one what kind of space it is in.
            window.defer(cx, move |window, cx| {
                panel.update(cx, |panel, cx| panel.write_comment(window, cx));
            });
        }
        self.remember_window(cx);
        cx.notify();
    }

    /// Closes a tab. The one after it takes its place, or the one before it at the end. The last tab
    /// only loses its work item.
    pub(crate) fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.screens.window.all.len();
        if at >= count {
            return;
        }
        if count == 1 {
            if self.screens.is_item() {
                self.close_panel(window, cx);
            }
            return;
        }
        let OpenTab { id, is_pinned, .. } = self.screens.window.all[at];
        let away = if at == self.screens.window.front {
            let away = self.put_tab_away(window, cx);
            self.screens.window.all.remove(at);
            self.bring_to_front(at.min(count - 2), window, cx);
            Some(away)
        } else {
            let tabs = &mut self.screens.window;
            tabs.front -= usize::from(at < tabs.front);
            tabs.all.remove(at).away
        };
        if let Some(mut away) = away {
            away.side.close(cx);
            away.focus = None;
            let closed = &mut self.screens.window.closed;
            closed.push(Closed {
                id,
                at,
                is_pinned,
                away,
            });
            let extra = closed.len().saturating_sub(CLOSED);
            closed.drain(..extra);
        }
        // A draft in it is one that someone left.
        self.screen_changed(cx);
        self.remember_window(cx);
        cx.notify();
    }

    /// Closes every tab that this says it of. The one that is left goes in front.
    fn close_tabs(
        &mut self,
        stays: u64,
        closes: impl Fn(usize, usize) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.screens.window.place_of(stays) else {
            return;
        };
        self.go_to_tab(at, window, cx);
        for other in (0..self.screens.window.all.len()).rev() {
            let is_pinned = self.screens.window.all[other].is_pinned;
            if other != at && !is_pinned && closes(other, at) {
                self.close_tab(other, window, cx);
            }
        }
    }

    /// All but this one and those that are pinned.
    fn close_other_tabs(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs(id, |_, _| true, window, cx);
    }

    /// Those that are pinned stay. Without any, the page "For you" is what is left.
    pub(crate) fn close_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        if !tabs.all[tabs.front].is_pinned {
            // Something has to be in front while the others go.
            let to = match tabs.pinned() {
                0 => {
                    let spot = Spot::in_jira(Screen::ForYou, None);
                    let at = tabs.all.len();
                    tabs.insert(at, None, Away::at(spot));
                    at
                }
                pinned => pinned - 1,
            };
            self.go_to_tab(to, window, cx);
        }
        let stays = self.front_tab();
        self.close_other_tabs(stays, window, cx);
    }

    pub(crate) fn close_tab_with(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.screens.window.place_of(id) {
            self.close_tab(at, window, cx);
        }
    }

    pub(crate) fn go_to_tab_with(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.screens.window.place_of(id) {
            self.go_to_tab(at, window, cx);
        }
    }

    pub(crate) fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screens.window.closed.len() {
            0 => self.say("There is no closed tab to open again".into(), cx),
            count => self.reopen(count - 1, window, cx),
        }
    }

    /// Brings back one of the closed tabs, when it can still come back.
    pub(crate) fn reopen_with(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut closed = self.screens.window.closed.iter();
        if let Some(which) = closed.position(|it| it.id == id) {
            self.reopen(which, window, cx);
        }
    }

    fn reopen(&mut self, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        let closed = tabs.closed.remove(which);
        let pinned = tabs.pinned();
        let at = match closed.is_pinned {
            true => closed.at.min(pinned),
            false => closed.at.clamp(pinned, tabs.all.len()),
        };
        tabs.insert(at, None, closed.away);
        tabs.all[at].is_pinned = closed.is_pinned;
        self.go_to_tab(at, window, cx);
    }

    /// The same place once more, in front.
    pub(crate) fn duplicate_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.screens.window.place_of(id) else {
            return;
        };
        let copy = match &self.screens.window.all[at].away {
            Some(away) => Away {
                here: away.here.clone(),
                before: away.before.clone(),
                after: away.after.clone(),
                search: away.search.clone(),
                filter_jql: away.filter_jql.clone(),
                wiki_search: away.wiki_search.clone(),
                part: away.part.clone(),
                goal: away.goal.clone(),
                ..Away::default()
            },
            None => {
                let (before, after, left) = self.screens.change_ways(Default::default());
                let ways = (before.clone(), after.clone(), left);
                self.screens.change_ways(ways);
                Away {
                    here: self.screens.here.clone(),
                    before,
                    after,
                    search: self.search_now(cx),
                    filter_jql: self.filter_jql_now(cx),
                    ..Away::default()
                }
            }
        };
        let tabs = &mut self.screens.window;
        let to = tabs.pinned().max(at + 1);
        tabs.insert(to, Some(id), copy);
        self.go_to_tab(to, window, cx);
    }

    fn front_tab(&self) -> u64 {
        self.screens.window.all[self.screens.window.front].id
    }

    /// Pins a tab, or lets it go.
    pub(crate) fn pin_tab(&mut self, id: u64, _: &mut Window, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        if let Some(at) = tabs.place_of(id) {
            tabs.pin(at, !tabs.all[at].is_pinned);
            self.remember_window(cx);
            cx.notify();
        }
    }

    fn move_front_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let tabs = &mut self.screens.window;
        let front = tabs.front;
        tabs.move_to(front, front.saturating_add_signed(by));
        self.remember_window(cx);
        cx.notify();
    }

    /// Where the site has what this tab shows. `None` for what is only in Jirst.
    fn address_of_tab(&self, id: u64, cx: &App) -> Option<String> {
        let tabs = &self.screens.window;
        let tab = &tabs.all[tabs.place_of(id)?];
        let (spot, search) = match &tab.away {
            Some(away) => (away.here.as_ref()?, away.search.clone()),
            None => (self.screens.here.as_ref()?, self.search_now(cx)),
        };
        let site = self.session().credentials.site.clone();
        if let Some(item) = spot.item {
            let key = self.item_in_jira(self.id_now(item))?.key;
            return (!is_new_key(&key)).then(|| browse_url(&site, &key).to_string());
        }
        if let Some(id) = content_of(&spot.screen) {
            // One that was made here has no id of Confluence yet.
            let is_there = !is_new(id);
            let path = format!("{site}/wiki/pages/viewpage.action?pageId={id}");
            return is_there.then_some(path);
        }
        match &spot.screen {
            Screen::Board(id) => Some(format!("{site}/secure/RapidView.jspa?rapidView={id}")),
            Screen::AllWork => {
                let search = search?;
                Some(crate::all_work::export::address(&site, &search.jql))
            }
            _ => None,
        }
    }

    /// Finds an open tab or one that was closed. The one that was in front before this one is first,
    /// so this and Enter goes back and forth.
    pub(crate) fn search_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette().is_some() {
            self.close_floating(window, cx);
        }
        let tabs = &self.screens.window;
        let mut open: Vec<_> = tabs.all.iter().zip(self.shown_tabs(cx)).collect();
        open.sort_by_key(|(tab, _)| Reverse(tab.seen));
        let open = open.into_iter().filter(|(tab, _)| tab.away.is_some());
        let open = open.map(|(_, shown)| shown).collect();
        let closed = tabs.closed.iter().rev();
        let closed = closed.map(|it| self.shown_tab(it.id, Some(&it.away), it.is_pinned, cx));
        let closed = closed.collect();
        self.toggle_palette(window, cx);
        if let Some(palette) = self.palette().cloned() {
            palette.update(cx, |palette, cx| palette.shows_tabs(open, closed, cx));
        }
    }

    /// Asks what to open. There is no empty tab, so Escape leaves everything as it was.
    pub(crate) fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette().is_some() {
            self.close_floating(window, cx);
        }
        self.toggle_palette(window, cx);
        if let Some(palette) = self.palette().cloned() {
            palette.update(cx, |palette, cx| palette.opens_tab(cx));
        }
    }

    pub(crate) fn move_tab(&mut self, id: u64, to: usize, cx: &mut Context<Self>) {
        // A key can close it while it is in the hand.
        if let Some(from) = self.screens.window.place_of(id) {
            self.screens.window.move_to(from, to);
            cx.notify();
        }
    }

    /// Someone deleted these.
    pub(crate) fn forget_item_tabs(&mut self, is_gone: impl Fn(u64) -> bool) {
        self.screens.window.forget_items(is_gone);
    }

    /// Shows one work item with the whole width.
    pub(crate) fn show_alone(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.read(cx).item() != Some(item) {
            self.panel.update(cx, |panel, cx| panel.open(item, cx));
        }
        self.follow_plan(cx);
        self.tell_spaces(cx);
        self.panel.read(cx).focus.clone().focus(window, cx);
    }

    /// The work item of this tab follows a link in it, and leaves with its panel.
    pub(crate) fn follow_item(&mut self, cx: &mut Context<Self>) {
        let now = self.panel.read(cx).item();
        if let Some(here) = &mut self.screens.here
            && here.item.is_some()
            && here.item != now
        {
            here.item = now;
            let here = here.clone();
            self.remember_spot(&here, cx);
            self.remember_window(cx);
        }
    }

    pub(crate) fn tab_place(&self) -> TabPlace {
        self.screens.window.place
    }

    fn stored_place(&self) -> TabPlace {
        let store = self.copy.store.borrow();
        let word = store.as_ref().and_then(|it| it.setting(PLACE).ok()?);
        let mut all = TabPlace::ALL.into_iter();
        let chosen = all.find(|it| Some(it.word()) == word.as_deref());
        chosen.unwrap_or_default()
    }

    pub(crate) fn put_tabs(&mut self, place: TabPlace, cx: &mut Context<Self>) {
        self.screens.window.place = place;
        self.set(PLACE, place.word(), cx);
        cx.notify();
    }

    /// Where the tabs are drawn now. `None` with one tab.
    pub(crate) fn shown_place(&self) -> Option<TabPlace> {
        if self.screens.window.count() < 2 {
            return None;
        }
        Some(match self.tab_place() {
            TabPlace::Sidebar if !self.shows_sidebar() => TabPlace::TitleBar,
            place => place,
        })
    }

    /// Stores the tabs for the next start, when they are others.
    pub(crate) fn remember_window(&mut self, cx: &mut Context<Self>) {
        let search = self.search_now(cx);
        let filter_jql = self.filter_jql_now(cx);
        let tabs = &self.screens.window;
        let stored = |tab: &OpenTab| {
            let is_pinned = tab.is_pinned;
            let (spot, search, filter_jql) = match &tab.away {
                Some(away) => (
                    away.here.clone(),
                    away.search.clone(),
                    away.filter_jql.clone(),
                ),
                None => (
                    self.screens.here.clone(),
                    search.clone(),
                    filter_jql.clone(),
                ),
            };
            let spot = spot.map(|it| Spot {
                item: it.item.map(|id| self.id_now(id)),
                ..it
            });
            Some(StoredTab {
                spot: spot?,
                search,
                filter_jql,
                is_pinned,
                wiki_search: tab.away.as_ref().and_then(|it| it.wiki_search.clone()),
            })
        };
        let all = tabs.all.iter().filter_map(stored).collect();
        let front = tabs.front;
        let now = serde_json::to_string(&StoredTabs { front, all }).unwrap_or_default();
        if now != tabs.stored {
            self.set(TABS, &now, cx);
            self.screens.window.stored = now;
        }
    }

    /// Brings back the tabs of the last time, around the screen that opens now.
    pub(crate) fn restore_window(&mut self) {
        self.screens.window.place = self.stored_place();
        let stored = {
            let store = self.copy.store.borrow();
            let stored = store.as_ref().and_then(|it| it.setting(TABS).ok()?);
            // Another version of Jirst can have screens that this one doesn't know.
            stored.and_then(|it| serde_json::from_str::<StoredTabs>(&it).ok())
        };
        let Some(stored) = stored else { return };
        let mut tabs = WindowTabs {
            place: self.screens.window.place,
            ..WindowTabs::default()
        };
        for (at, tab) in stored.all.into_iter().enumerate() {
            if at == stored.front {
                tabs.front = tabs.all.len() - 1;
                tabs.all[tabs.front].is_pinned = tab.is_pinned;
                continue;
            }
            let had_item = tab.spot.item.is_some();
            let spot = self.settled(tab.spot);
            // Of a work item, only the screen behind it can be gone.
            let is_there = match had_item {
                true => spot.item.is_some(),
                false => self.is_there(&spot),
            };
            if !is_there {
                continue;
            }
            let spot = self.or_all_work(spot);
            let away = Away {
                search: tab.search,
                filter_jql: tab.filter_jql,
                wiki_search: tab.wiki_search,
                ..Away::at(spot)
            };
            // The one in front is in there already, at the end until its turn comes.
            let is_before = at < stored.front;
            let place = if is_before {
                tabs.front
            } else {
                tabs.all.len()
            };
            tabs.insert(place, None, away);
            tabs.all[place].is_pinned = tab.is_pinned;
        }
        self.screens.window = tabs;
    }

    /// The tabs in their order.
    pub(crate) fn shown_tabs(&self, cx: &App) -> Vec<ShownTab> {
        let all = self.screens.window.all.iter();
        let shown = all.map(|tab| self.shown_tab(tab.id, tab.away.as_ref(), tab.is_pinned, cx));
        shown.collect()
    }

    /// `away` is `None` for the one in front.
    fn shown_tab(&self, id: u64, away: Option<&Away>, is_pinned: bool, cx: &App) -> ShownTab {
        let (spot, search) = match away {
            Some(away) => (away.here.as_ref(), away.search.clone()),
            None => (self.screens.here.as_ref(), self.search_now(cx)),
        };
        let item = spot.and_then(|it| it.item);
        let open = away.and_then(|it| it.panel.as_ref()?.item());
        let has_draft = away.is_some() && item.or(open).is_some_and(|it| self.has_draft(it));
        let (key, name, look) = match (item, spot) {
            (Some(item), _) => self.look_of_item(item, cx),
            (_, Some(spot)) => {
                let (name, icon) = self.look_of_screen(&spot.screen, search.as_ref());
                (None, name, TabLook::Icon(icon))
            }
            _ => (None, "Jirst".into(), TabLook::Icon(IconName::Kanban)),
        };
        ShownTab {
            id,
            key,
            name,
            look,
            has_draft,
            is_pinned,
        }
    }

    /// Whether something waits on a work item that someone started to write.
    fn has_draft(&self, item: u64) -> bool {
        let store = self.copy.store.borrow();
        let places = store.as_ref().map(|it| it.draft_places(self.id_now(item)));
        matches!(places, Some(Ok(places)) if !places.is_empty())
    }

    fn look_of_item(&self, item: u64, cx: &App) -> (Option<SharedString>, SharedString, TabLook) {
        let item = self.id_now(item);
        let area = self.board_area.read(cx);
        let kind = |id: &str| {
            let names = area.names();
            names.map_or(WorkType::Other, |names| work_type_of(id, names))
        };
        let facts = area.index_outside_plans().and_then(|it| it.item(item));
        if let Some(facts) = facts {
            let kind = facts.first("issuetype").map(|it| kind(&it.id));
            return (
                Some(shown_key(&facts.key)),
                summary(facts),
                TabLook::Item(kind.unwrap_or(WorkType::Other)),
            );
        }
        // Right after the start, or when it was just made.
        let Some(item) = self.item_in_jira(item) else {
            return (None, "Work item".into(), TabLook::Item(WorkType::Other));
        };
        let fields = &item.fields;
        let name = fields["summary"].as_str().unwrap_or_default().to_string();
        let kind = kind(fields["issuetype"]["id"].as_str().unwrap_or_default());
        (Some(shown_key(&item.key)), name.into(), TabLook::Item(kind))
    }

    fn look_of_screen(&self, screen: &Screen, search: Option<&Search>) -> (SharedString, IconName) {
        let of = |tab: &str, space: &str, board: Option<&str>| {
            let board = board
                .and_then(|id| self.board(id))
                .map(|it| it.name.clone());
            let space = || self.space(space).map(|it| it.name.clone().into());
            match board.or_else(space) {
                Some(name) => format!("{tab}: {name}").into(),
                None => SharedString::from(tab.to_string()),
            }
        };
        let content = |id: u64| {
            let found = self.wiki.copy.read(|store| store.content(id));
            let found = found.ok().flatten().flatten()?;
            let title = match found.title.trim() {
                "" => "Untitled".into(),
                title => SharedString::from(title.to_string()),
            };
            Some((title, look_of(found.kind, found.live).0))
        };
        match screen {
            Screen::Board(id) => {
                let name = self.board(id).map_or("Board".into(), |it| it.name.clone());
                (name, IconName::Kanban)
            }
            Screen::Backlog(id) => (of("Backlog", "", Some(id)), IconName::ListOrdered),
            Screen::Reports { board, .. } => {
                (of("Reports", "", Some(board)), IconName::ChartColumn)
            }
            Screen::Summary { space, board } => {
                let name = of("Summary", space, board.as_deref());
                (name, IconName::LayoutGrid)
            }
            Screen::Timeline { space, board } => {
                let name = of("Timeline", space, board.as_deref());
                (name, IconName::ChartGantt)
            }
            Screen::Calendar { space, board } => {
                let name = of("Calendar", space, board.as_deref());
                (name, IconName::CalendarRange)
            }
            Screen::SpaceList { space, board, only } => match only {
                Some((name, _)) => (name.clone().into(), IconName::List),
                None => (of("List", space, board.as_deref()), IconName::List),
            },
            Screen::Docs {
                space,
                board,
                content: id,
            } => {
                let page = id.as_ref().and_then(|id| content(id.parse().ok()?));
                let docs = || (of("Docs", space, board.as_deref()), IconName::FileText);
                page.unwrap_or_else(docs)
            }
            Screen::Releases { space, board, .. } => {
                let name = of("Releases", space, board.as_deref());
                (name, IconName::Milestone)
            }
            Screen::Components { space, board } => {
                let name = of("Components", space, board.as_deref());
                (name, IconName::Puzzle)
            }
            Screen::ForYou => ("For you".into(), IconName::User),
            Screen::AllWork => {
                let filter = search.and_then(|it| match it.base.as_ref()? {
                    Base::Filter(id) => self.filters.iter().find(|it| it.id == *id),
                    Base::System(_) => None,
                });
                match filter {
                    Some(filter) => (filter.name.clone().into(), IconName::Funnel),
                    None => ("All work".into(), IconName::List),
                }
            }
            Screen::Filters => ("Filters".into(), IconName::Funnel),
            Screen::Notifications => ("Notifications".into(), IconName::Bell),
            Screen::Dashboards => ("Dashboards".into(), IconName::LayoutDashboard),
            Screen::Dashboard(id) => {
                let store = self.copy.store.borrow();
                let all = store.as_ref().and_then(|it| it.dashboards().ok());
                let found = all.into_iter().flatten().find(|it| it.id == *id);
                let name = found.map_or("Dashboard".into(), |it| it.name.into());
                (name, IconName::LayoutDashboard)
            }
            Screen::Plans => ("Plans".into(), IconName::ChartGantt),
            Screen::Plan { id } => {
                let name = self.name_of_plan(id);
                (name.unwrap_or("Plan".into()), IconName::ChartGantt)
            }
            Screen::Wiki(WikiScreen::Content { id, .. }) => {
                let page = id.parse().ok().and_then(content);
                page.unwrap_or(("Page".into(), IconName::FileText))
            }
            Screen::Wiki(screen) => {
                let entries = crate::wiki::screens::ENTRIES.iter();
                let name = screen.name();
                let icon = entries.clone().find(|it| it.name == name);
                let icon = icon.map_or(IconName::FileText, |it| it.icon);
                (name.into(), icon)
            }
            #[cfg(test)]
            Screen::MadeUp(name) => (name.clone().into(), IconName::List),
        }
    }

    /// What someone can do with a tab.
    pub(crate) fn tab_menu(
        &mut self,
        id: u64,
        at: Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        type Act = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);
        let tabs = &self.screens.window;
        let Some(place) = tabs.place_of(id) else {
            return;
        };
        let is_pinned = tabs.all[place].is_pinned;
        // Whether there is one to close, of these.
        let closes = |others: &[OpenTab]| others.iter().any(|it| !it.is_pinned);
        let (before, after) = (closes(&tabs.all[..place]), closes(&tabs.all[place + 1..]));
        let url = self.address_of_tab(id, cx);
        let has_url = url.is_some();
        let pin = if is_pinned { "Unpin" } else { "Pin" };
        let lines: [Option<(&str, bool, Act)>; 14] = [
            Some(("Duplicate", true, Shell::duplicate_tab)),
            Some((pin, true, Shell::pin_tab)),
            None,
            Some(("Copy link", has_url, |shell, id, _, cx| {
                if let Some(url) = shell.address_of_tab(id, cx) {
                    shell.copy_text(url, "Copied the link".into(), cx);
                }
            })),
            Some(("Open in browser", has_url, |shell, id, _, cx| {
                if let Some(url) = shell.address_of_tab(id, cx) {
                    cx.open_url(&url);
                }
            })),
            None,
            Some(("Close", true, Shell::close_tab_with)),
            Some(("Close other tabs", before || after, Shell::close_other_tabs)),
            Some((
                "Close tabs before this one",
                before,
                |shell, id, window, cx| {
                    shell.close_tabs(id, |other, at| other < at, window, cx);
                },
            )),
            Some((
                "Close tabs after this one",
                after,
                |shell, id, window, cx| {
                    shell.close_tabs(id, |other, at| other > at, window, cx);
                },
            )),
            Some((
                "Close all tabs",
                before || after || !is_pinned,
                |shell, _, window, cx| {
                    shell.close_all_tabs(window, cx);
                },
            )),
            None,
            Some((
                "Open the last closed tab again",
                !tabs.closed.is_empty(),
                |shell, _, window, cx| shell.reopen_tab(window, cx),
            )),
            Some(("Search tabs", true, |shell, _, window, cx| {
                shell.search_tabs(window, cx);
            })),
        ];
        let shell = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let menu = menu.accessibility_label("Tab");
            lines.into_iter().fold(menu, |menu, line| {
                let Some((name, can, act)) = line else {
                    return menu.separator();
                };
                let shell = shell.clone();
                let line = PopupMenuItem::new(name).disabled(!can);
                menu.item(line.on_click(move |_, window, cx| {
                    let shell = shell.clone();
                    // The menu gives the keyboard back first.
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| act(shell, id, window, cx));
                    });
                }))
            })
        });
        self.open_menu_at(at, menu, window, cx);
    }
}
