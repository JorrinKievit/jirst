//! The keys of Jirst. The key bindings, the list on screen and the palette all come from
//! [`shortcuts`]. A screen adds its own lines there, and says with `on_action` what they do.

use std::rc::Rc;

use gpui_kit::{
    Action, AnyElement, App, FontWeight, IntoElement, KeyBinding, KeyBindingContextPredicate,
    Keystroke, NoAction, Role, SharedString, Window, actions,
    base::{
        TestSupportExt,
        actions::{SelectLeft, SelectRight},
    },
    component::{h_flex, kbd::Kbd, switch::Switch, v_flex},
    div,
    prelude::*,
};

use crate::{theme::ActiveRoles, ui::section};

/// Opens the tab of the open space with this name.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = jirst, no_json)]
pub struct GoToTab(pub &'static str);

actions!(
    jirst,
    [
        StayInMenu,
        NextCard,
        PreviousCard,
        SelectNext,
        SelectPrevious,
        NextColumn,
        PreviousColumn,
        ToggleSidebar,
        ShowShortcuts,
        Close,
        RowUp,
        RowDown,
        FirstRow,
        LastRow,
        OpenRow,
        StarBoard,
        FoldRow,
        UnfoldRow,
        Assign,
        AssignToMe,
        EditDescription,
        EditLabels,
        Comment,
        LogTime,
        ToggleWatch,
        CardMenu,
        MoveToTop,
        MoveToBottom,
        OpenCard,
        Back,
        Forward,
        ShowPalette,
        Create,
        ShowFilters,
        EditCell,
        OpenTreeRow,
        CloseRow,
        TickRow,
        TickAll,
        ColumnMenu,
        CopyRows,
        ToggleEpics,
        ToggleVersions,
        Today,
        NextPage,
        PreviousPage,
        ShowToday,
        ZoomWeeks,
        ZoomMonths,
        ZoomQuarters,
        ZoomYears,
        ZoomPeriod,
        BarEarlier,
        BarLater,
        EndEarlier,
        EndLater,
        ScrollEarlier,
        ScrollLater,
        OpenBar,
        PasteFiles,
        UndoPlan,
        ToggleRead,
        PlanColumns,
        ReviewPlan,
        SearchPlan,
        TabInBacklog,
        BackInBacklog,
    ]
);

/// The key context of the main window. Menus are in it, dialogs aren't.
const MAIN: &str = "Main";
/// Next to it, while shortcuts are on.
const ON: &str = "Shortcuts";
/// Next to it, while a backlog is open.
const BACKLOG: &str = "Backlog";
/// The key context of the work item panel.
pub const PANEL: &str = "WorkItem";
/// The key context of the cards, while the keyboard is on them and not on a button there.
pub const CARDS: &str = "Cards";
/// The key context of the tabs above a screen.
pub const TABS: &str = "Tabs";
/// The key context of a list where the arrows go through the rows.
pub const LIST: &str = "RowList";
/// The key context of tiles where the arrows go every way.
pub const TILES: &str = "Tiles";
/// The key context of the line between two lists of the backlog.
pub const LINE: &str = "Line";
/// A chart, and one where the keyboard is at a point.
pub const CHART: &str = "Chart";
pub const CHART_POINT: &str = "Chart ChartPoint";
/// The key context of the list of boards.
pub const SIDEBAR: &str = "Sidebar";

/// Where GPUI Kit puts the keyboard of a table.
const TABLE: &str = "DataTable";
/// Next to it, around a table with rows that open and close.
pub const TREE: &str = "WorkTree";

/// Next to that of the main window, while a timeline is open.
pub const ON_TIMELINE: &str = "OnTimeline";
/// The same while a plan is open.
const ON_PLAN: &str = "OnPlan";
/// The key context of a timeline: its rows and its bars.
pub const TIMELINE: &str = "Timeline";
/// The key context of the bars.
pub const BARS: &str = "Bars";

/// Where a shortcut works.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the main window, but not where someone types or chooses from a menu.
    Main,
    /// There, and in a text field.
    AlsoWhileTyping,
    /// Also in a menu. Only not in rich text, where Ctrl+K makes a link. A key that types a
    /// character works as in `Main`.
    Everywhere,
    /// In the list of boards.
    Sidebar,
    /// In a table of work items, but not in a cell that someone changes.
    Table,
    /// There, when it has rows that open and close.
    Tree,
    /// While a backlog is open, but not in the work item panel, where a key can do something else.
    Backlog,
    /// Everywhere while a timeline is open, but not in the work item panel.
    OnTimeline,
    /// Everywhere while a plan is open, but not in the work item panel.
    OnPlan,
    /// On a row or bar of a timeline.
    Timeline,
    /// On a bar.
    Bars,
}

/// The headings in the list on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Everywhere,
    Sidebar,
    Tabs,
    Board,
    Backlog,
    Table,
    Calendar,
    Timeline,
    Notifications,
    Plan,
}

impl Group {
    const ALL: [Group; 10] = [
        Group::Everywhere,
        Group::Sidebar,
        Group::Tabs,
        Group::Board,
        Group::Backlog,
        Group::Table,
        Group::Calendar,
        Group::Timeline,
        Group::Notifications,
        Group::Plan,
    ];

    fn name(self) -> &'static str {
        match self {
            Group::Everywhere => "Everywhere",
            Group::Sidebar => "Sidebar",
            Group::Tabs => "Tabs of a space",
            Group::Board => "Board",
            Group::Backlog => "Backlog",
            Group::Table => "Lists of work items",
            Group::Calendar => "Calendar",
            Group::Timeline => "Timeline",
            Group::Notifications => "Notifications",
            Group::Plan => "Plan",
        }
    }
}

pub struct Shortcut {
    /// What it does, for the list and the palette.
    pub name: &'static str,
    pub group: Group,
    pub place: Place,
    /// Each of them does it, as GPUI writes keys: "s t" is `S` and then `T`.
    pub keys: &'static [&'static str],
    pub action: fn() -> Box<dyn Action>,
}

/// All of them, in the order of the list on screen.
pub fn shortcuts() -> &'static [Shortcut] {
    use Group::{Backlog, Board, Calendar, Everywhere, Plan, Sidebar, Table, Tabs, Timeline};
    const ALL: &[Shortcut] = &[
        Shortcut {
            name: "Search and commands",
            group: Everywhere,
            place: Place::Everywhere,
            keys: &["/", "secondary-k"],
            action: || Box::new(ShowPalette),
        },
        Shortcut {
            name: "Create work item",
            group: Everywhere,
            place: Place::Main,
            keys: &["c"],
            action: || Box::new(Create),
        },
        Shortcut {
            name: "Show or hide the sidebar",
            group: Everywhere,
            place: Place::Main,
            keys: &["["],
            action: || Box::new(ToggleSidebar),
        },
        Shortcut {
            name: "Keyboard shortcuts",
            group: Everywhere,
            place: Place::Main,
            keys: &["?"],
            action: || Box::new(ShowShortcuts),
        },
        Shortcut {
            name: "Back",
            group: Everywhere,
            place: Place::Main,
            keys: &["alt-left"],
            action: || Box::new(Back),
        },
        Shortcut {
            name: "Forward",
            group: Everywhere,
            place: Place::Main,
            keys: &["alt-right"],
            action: || Box::new(Forward),
        },
        Shortcut {
            name: "Close what is on top",
            group: Everywhere,
            place: Place::AlsoWhileTyping,
            keys: &["escape"],
            action: || Box::new(Close),
        },
        Shortcut {
            name: "Attach what you copied",
            group: Everywhere,
            place: Place::Main,
            keys: &["secondary-v"],
            action: || Box::new(PasteFiles),
        },
        Shortcut {
            name: "Next row",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["down"],
            action: || Box::new(RowDown),
        },
        Shortcut {
            name: "Previous row",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["up"],
            action: || Box::new(RowUp),
        },
        Shortcut {
            name: "First row",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["home"],
            action: || Box::new(FirstRow),
        },
        Shortcut {
            name: "Last row",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["end"],
            action: || Box::new(LastRow),
        },
        Shortcut {
            name: "Open what the keyboard is on",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["enter"],
            action: || Box::new(OpenRow),
        },
        Shortcut {
            name: "Star the row",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["s", "space"],
            action: || Box::new(StarBoard),
        },
        Shortcut {
            name: "Hide the boards of a space",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["left"],
            action: || Box::new(FoldRow),
        },
        Shortcut {
            name: "Show the boards of a space",
            group: Sidebar,
            place: Place::Sidebar,
            keys: &["right"],
            action: || Box::new(UnfoldRow),
        },
        // The first three are Jira's own. It has none for the others.
        Shortcut {
            name: "Go to backlog",
            group: Tabs,
            place: Place::Main,
            keys: &["1"],
            action: || Box::new(GoToTab("Backlog")),
        },
        Shortcut {
            name: "Go to board",
            group: Tabs,
            place: Place::Main,
            keys: &["2"],
            action: || Box::new(GoToTab("Board")),
        },
        Shortcut {
            name: "Go to reports",
            group: Tabs,
            place: Place::Main,
            keys: &["3"],
            action: || Box::new(GoToTab("Reports")),
        },
        Shortcut {
            name: "Go to summary",
            group: Tabs,
            place: Place::Main,
            keys: &["4"],
            action: || Box::new(GoToTab("Summary")),
        },
        Shortcut {
            name: "Go to timeline",
            group: Tabs,
            place: Place::Main,
            keys: &["5"],
            action: || Box::new(GoToTab("Timeline")),
        },
        Shortcut {
            name: "Go to calendar",
            group: Tabs,
            place: Place::Main,
            keys: &["6"],
            action: || Box::new(GoToTab("Calendar")),
        },
        Shortcut {
            name: "Go to list",
            group: Tabs,
            place: Place::Main,
            keys: &["7"],
            action: || Box::new(GoToTab("List")),
        },
        Shortcut {
            name: "Go to releases",
            group: Tabs,
            place: Place::Main,
            keys: &["8"],
            action: || Box::new(GoToTab("Releases")),
        },
        Shortcut {
            name: "Go to components",
            group: Tabs,
            place: Place::Main,
            keys: &["9"],
            action: || Box::new(GoToTab("Components")),
        },
        Shortcut {
            name: "Next card",
            group: Board,
            place: Place::Main,
            keys: &["j", "down"],
            action: || Box::new(NextCard),
        },
        Shortcut {
            name: "Previous card",
            group: Board,
            place: Place::Main,
            keys: &["k", "up"],
            action: || Box::new(PreviousCard),
        },
        Shortcut {
            name: "Select the next card too",
            group: Board,
            place: Place::Main,
            keys: &["shift-j", "shift-down"],
            action: || Box::new(SelectNext),
        },
        Shortcut {
            name: "Select the previous card too",
            group: Board,
            place: Place::Main,
            keys: &["shift-k", "shift-up"],
            action: || Box::new(SelectPrevious),
        },
        Shortcut {
            name: "Open the selected work item",
            group: Board,
            place: Place::Main,
            keys: &["o", "enter"],
            action: || Box::new(OpenCard),
        },
        Shortcut {
            name: "Next column",
            group: Board,
            place: Place::Main,
            keys: &["n", "right"],
            action: || Box::new(NextColumn),
        },
        Shortcut {
            name: "Previous column",
            group: Board,
            place: Place::Main,
            keys: &["p", "left"],
            action: || Box::new(PreviousColumn),
        },
        Shortcut {
            name: "Assign",
            group: Board,
            place: Place::Main,
            keys: &["a"],
            action: || Box::new(Assign),
        },
        Shortcut {
            name: "Assign to me",
            group: Board,
            place: Place::Main,
            keys: &["i"],
            action: || Box::new(AssignToMe),
        },
        Shortcut {
            name: "Edit labels",
            group: Board,
            place: Place::Main,
            keys: &["l"],
            action: || Box::new(EditLabels),
        },
        Shortcut {
            name: "Comment",
            group: Board,
            place: Place::Main,
            keys: &["m"],
            action: || Box::new(Comment),
        },
        Shortcut {
            name: "Log time",
            group: Board,
            place: Place::Main,
            keys: &["q"],
            action: || Box::new(LogTime),
        },
        Shortcut {
            name: "Watch or stop watching",
            group: Board,
            place: Place::Main,
            keys: &["w"],
            action: || Box::new(ToggleWatch),
        },
        Shortcut {
            name: "Edit description",
            group: Board,
            place: Place::Main,
            keys: &["e"],
            action: || Box::new(EditDescription),
        },
        Shortcut {
            name: "Move to top",
            group: Board,
            place: Place::Main,
            keys: &["s t"],
            action: || Box::new(MoveToTop),
        },
        Shortcut {
            name: "Move to bottom",
            group: Board,
            place: Place::Main,
            keys: &["s b"],
            action: || Box::new(MoveToBottom),
        },
        Shortcut {
            name: "Filter on any field",
            group: Board,
            place: Place::Main,
            keys: &["shift-f"],
            action: || Box::new(ShowFilters),
        },
        Shortcut {
            name: "More actions for a card",
            group: Board,
            place: Place::Main,
            keys: &["shift-f10"],
            action: || Box::new(CardMenu),
        },
        Shortcut {
            name: "Undo a change in a plan",
            group: Plan,
            place: Place::OnPlan,
            keys: &["secondary-z"],
            action: || Box::new(UndoPlan),
        },
        Shortcut {
            name: "Search a plan",
            group: Plan,
            place: Place::OnPlan,
            keys: &["secondary-f"],
            action: || Box::new(SearchPlan),
        },
        Shortcut {
            name: "Add a column to a plan",
            group: Plan,
            place: Place::OnPlan,
            keys: &["a"],
            action: || Box::new(PlanColumns),
        },
        Shortcut {
            name: "Review the changes of a plan",
            group: Plan,
            place: Place::OnPlan,
            keys: &["r"],
            action: || Box::new(ReviewPlan),
        },
        // After "Edit description", so the backlog wins.
        Shortcut {
            name: "Show or hide epics",
            group: Backlog,
            place: Place::Backlog,
            keys: &["e"],
            action: || Box::new(ToggleEpics),
        },
        Shortcut {
            name: "Show or hide versions",
            group: Backlog,
            place: Place::Backlog,
            keys: &["v"],
            action: || Box::new(ToggleVersions),
        },
        Shortcut {
            name: "Change the cell",
            group: Table,
            place: Place::Table,
            keys: &["enter"],
            action: || Box::new(EditCell),
        },
        Shortcut {
            name: "Select the row",
            group: Table,
            place: Place::Table,
            keys: &["space"],
            action: || Box::new(TickRow),
        },
        Shortcut {
            name: "Open the row",
            group: Table,
            place: Place::Tree,
            keys: &["right"],
            action: || Box::new(OpenTreeRow),
        },
        Shortcut {
            name: "Close the row",
            group: Table,
            place: Place::Tree,
            keys: &["left"],
            action: || Box::new(CloseRow),
        },
        Shortcut {
            name: "Select everything",
            group: Table,
            place: Place::Table,
            keys: &["secondary-a"],
            action: || Box::new(TickAll),
        },
        Shortcut {
            name: "Copy the selected rows",
            group: Table,
            place: Place::Table,
            keys: &["secondary-c"],
            action: || Box::new(CopyRows),
        },
        Shortcut {
            name: "Menu of the column",
            group: Table,
            place: Place::Table,
            keys: &["alt-down"],
            action: || Box::new(ColumnMenu),
        },
        Shortcut {
            name: "Go to today",
            group: Calendar,
            place: Place::Main,
            keys: &["t"],
            action: || Box::new(Today),
        },
        Shortcut {
            name: "Next month",
            group: Calendar,
            place: Place::Main,
            keys: &["pagedown"],
            action: || Box::new(NextPage),
        },
        Shortcut {
            name: "Previous month",
            group: Calendar,
            place: Place::Main,
            keys: &["pageup"],
            action: || Box::new(PreviousPage),
        },
        Shortcut {
            name: "Go to today",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["t"],
            action: || Box::new(ShowToday),
        },
        Shortcut {
            name: "Weeks",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["w"],
            action: || Box::new(ZoomWeeks),
        },
        Shortcut {
            name: "Months",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["m"],
            action: || Box::new(ZoomMonths),
        },
        Shortcut {
            name: "Quarters",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["q"],
            action: || Box::new(ZoomQuarters),
        },
        Shortcut {
            name: "Years",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["y"],
            action: || Box::new(ZoomYears),
        },
        Shortcut {
            name: "Choose a period",
            group: Timeline,
            place: Place::OnTimeline,
            keys: &["x"],
            action: || Box::new(ZoomPeriod),
        },
        Shortcut {
            name: "Move the bar a day earlier",
            group: Timeline,
            place: Place::Timeline,
            keys: &["shift-left"],
            action: || Box::new(BarEarlier),
        },
        Shortcut {
            name: "Move the bar a day later",
            group: Timeline,
            place: Place::Timeline,
            keys: &["shift-right"],
            action: || Box::new(BarLater),
        },
        Shortcut {
            name: "End a day earlier",
            group: Timeline,
            place: Place::Timeline,
            keys: &["alt-left"],
            action: || Box::new(EndEarlier),
        },
        Shortcut {
            name: "End a day later",
            group: Timeline,
            place: Place::Timeline,
            keys: &["alt-right"],
            action: || Box::new(EndLater),
        },
        Shortcut {
            name: "Scroll to earlier days",
            group: Timeline,
            place: Place::Bars,
            keys: &["left"],
            action: || Box::new(ScrollEarlier),
        },
        Shortcut {
            name: "Scroll to later days",
            group: Timeline,
            place: Place::Bars,
            keys: &["right"],
            action: || Box::new(ScrollLater),
        },
        Shortcut {
            name: "Open the work item of the bar",
            group: Timeline,
            place: Place::Bars,
            keys: &["enter"],
            action: || Box::new(OpenBar),
        },
        Shortcut {
            name: "Mark as read or unread",
            group: Group::Notifications,
            place: Place::Main,
            keys: &["u"],
            action: || Box::new(ToggleRead),
        },
    ];
    ALL
}

/// Whether these keys start with a character that people also type. Those can be turned off.
fn is_typed(keys: &str) -> bool {
    let first = keys.split(' ').next().unwrap_or_default();
    let first = first.strip_prefix("shift-").unwrap_or(first);
    first.chars().count() == 1
}

/// The key context of the main window.
pub fn main_context(
    is_on: bool,
    is_backlog: bool,
    on_timeline: bool,
    on_plan: bool,
) -> &'static str {
    match (is_on, is_backlog, on_timeline) {
        (true, _, true) if on_plan => "Main Shortcuts OnTimeline OnPlan",
        (true, ..) if on_plan => "Main Shortcuts OnPlan",
        // Not all of its keys are letters.
        (false, ..) if on_plan => "Main OnPlan",
        (true, true, _) => "Main Shortcuts Backlog",
        (true, _, true) => "Main Shortcuts OnTimeline",
        (true, ..) => "Main Shortcuts",
        (false, true, _) => "Main Backlog",
        // The keys of a timeline are letters, so they are off too.
        (false, ..) => MAIN,
    }
}

fn context(place: Place, keys: &str) -> String {
    let window = if is_typed(keys) { ON } else { MAIN };
    let in_menu = "PopoverContent || PopupMenu";
    let typing = format!("Input || {}", crate::editor::CONTEXT);
    match place {
        // Only `S` is a key of the sidebar, and it would wait there for a second one.
        Place::Main if keys.contains(' ') => {
            format!("{window} && !({typing} || {in_menu} || {SIDEBAR})")
        }
        // Everywhere else, it presses the button that the keyboard is on.
        Place::Main if keys == "enter" => format!("{window} > {CARDS}"),
        Place::Everywhere if !is_typed(keys) => {
            format!("{window} && !{}", crate::editor::CONTEXT)
        }
        Place::Main | Place::Everywhere => format!("{window} && !({typing} || {in_menu})"),
        Place::AlsoWhileTyping => format!("{window} && !({in_menu})"),
        Place::Sidebar => format!("{window} > {SIDEBAR}"),
        Place::Backlog => {
            format!("{window} && {BACKLOG} && !({typing} || {in_menu} || {PANEL})")
        }
        Place::Table => format!("{TABLE} && !({typing} || {in_menu})"),
        Place::Tree => format!("{TREE} > {TABLE} && !({typing} || {in_menu})"),
        Place::OnTimeline => {
            format!("{window} && {ON_TIMELINE} && !({typing} || {in_menu} || {PANEL})")
        }
        Place::OnPlan => {
            format!("{window} && {ON_PLAN} && !({typing} || {in_menu} || {PANEL})")
        }
        Place::Timeline => {
            format!("{TIMELINE} > ({TABLE} || {BARS}) && !({typing} || {in_menu})")
        }
        Place::Bars => format!("{TIMELINE} > {BARS} && !({typing} || {in_menu})"),
    }
}

/// Binds all keys. Call it once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let bind = |keys: &str, action: Box<dyn Action>, place, cx: &App| {
        let place = KeyBindingContextPredicate::parse(&context(place, keys));
        let place = Rc::new(place.expect("a key context of ours"));
        let binding = KeyBinding::load(keys, action, Some(place), false, None, cx);
        binding.expect("a key of ours")
    };
    let mut bindings = Vec::new();
    for shortcut in shortcuts() {
        let keys = shortcut.keys.iter();
        bindings.extend(keys.map(|keys| bind(keys, (shortcut.action)(), shortcut.place, cx)));
    }
    // There, these scroll what is under the keyboard.
    for key in ["up", "down", "left", "right"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(PANEL)));
    }
    // The tabs and the rows of a list do these themselves.
    for key in ["left", "right"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(TABS)));
    }
    for key in ["up", "down"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(LIST)));
    }
    // And so does the line between two lists.
    for key in ["up", "down", "enter", "escape"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(LINE)));
    }
    for key in ["up", "down", "left", "right"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(TILES)));
    }
    // A chart goes to another point with these, and Escape leaves the point.
    for key in ["up", "down", "left", "right"] {
        bindings.push(KeyBinding::new(key, NoAction, Some(CHART)));
    }
    bindings.push(KeyBinding::new("escape", NoAction, Some("ChartPoint")));
    // A menu doesn't know these. They would move the keyboard to the list behind it, and then
    // Escape no longer closes the menu.
    for key in ["home", "end", "pageup", "pagedown"] {
        bindings.push(KeyBinding::new(key, StayInMenu, Some("PopupMenu")));
    }
    cx.on_action(|_: &StayInMenu, _| {});
    // These open and close a submenu, and without one the menu passes them on.
    cx.on_action(|_: &SelectLeft, _| {});
    cx.on_action(|_: &SelectRight, _| {});
    // Only what is in view is drawn there, and Tab has to go on to what is below it.
    bindings.push(KeyBinding::new("tab", TabInBacklog, Some(BACKLOG)));
    bindings.push(KeyBinding::new("shift-tab", BackInBacklog, Some(BACKLOG)));
    cx.bind_keys(bindings);
}

/// The keys that someone can press for an action now, the first ones when there are several.
pub fn keys_of(action: &dyn Action, is_on: bool) -> Option<&'static str> {
    let mut all = shortcuts().iter();
    let shortcut = all.find(|it| (it.action)().partial_eq(action))?;
    let mut keys = shortcut.keys.iter().copied();
    keys.find(|keys| is_on || !is_typed(keys))
}

/// The same for the action with this name in the list.
pub fn keys_named(name: &str, is_on: bool) -> Option<&'static str> {
    let shortcut = shortcuts().iter().find(|it| it.name == name)?;
    keys_of(&*(shortcut.action)(), is_on)
}

/// How to say these keys, such as "S then T".
pub fn spoken(keys: &str) -> String {
    // `secondary` is Cmd on a Mac and Ctrl elsewhere.
    let os = match cfg!(target_os = "macos") {
        true => gpui_kit::OperatingSystem::Mac,
        false => gpui_kit::OperatingSystem::Windows,
    };
    let keys = keys
        .split(' ')
        .map(|key| match Keystroke::parse_with_os(key, os) {
            Ok(key) => Kbd::format(&key),
            Err(_) => key.into(),
        });
    keys.collect::<Vec<_>>().join(" then ")
}

/// The list of all shortcuts, with the switch to turn them off.
pub fn list(
    is_on: bool,
    set: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let muted = cx.roles().text_muted;
    let word = |word: &'static str| div().text_xs().text_color(muted).child(word);
    let ours = Group::ALL.map(|group| {
        let lines = shortcuts().iter().filter(|it| it.group == group);
        let lines = lines.map(|it| (it.name, it.keys.to_vec()));
        (group.name(), lines.collect::<Vec<_>>())
    });
    // The editor binds its own.
    let editor = crate::editor::SHORTCUTS.map(|(name, keys, _)| (name, vec![keys]));
    let editor = ("While you write", editor.to_vec());
    let groups = ours.into_iter().chain([editor]);
    let groups = groups.filter_map(|(group, lines)| {
        let lines = lines.into_iter().filter_map(|(name, mut keys)| {
            keys.retain(|keys| is_on || !is_typed(keys));
            if keys.is_empty() {
                return None;
            }
            let label = keys.iter().map(|keys| spoken(keys)).collect::<Vec<_>>();
            let label = format!("{name}: {}", label.join(" or "));
            let mut hints = h_flex().flex_shrink_0().gap_1p5();
            for (at, keys) in keys.into_iter().enumerate() {
                hints = hints.when(at > 0, |hints| hints.child(word("or")));
                for (at, key) in keys.split(' ').enumerate() {
                    hints = hints
                        .when(at > 0, |hints| hints.child(word("then")))
                        .child(Kbd::label(spoken(key)));
                }
            }
            let line = h_flex()
                .id(SharedString::from(name))
                .role(Role::ListItem)
                .aria_label(label)
                .min_h_7()
                .gap_4()
                .justify_between()
                .child(name)
                .child(hints);
            Some(line.test_support())
        });
        let lines: Vec<_> = lines.collect();
        let title = section(group, cx).pb_1();
        (!lines.is_empty()).then(|| {
            v_flex()
                .id(group)
                .role(Role::List)
                .aria_label(group)
                .child(title)
                .children(lines)
        })
    });
    let groups: Vec<_> = groups.collect();
    let hint = "When this is off, the arrow keys, Enter and Escape still work.";
    v_flex()
        .pt_2()
        .gap_5()
        .text_sm()
        .child(
            v_flex()
                .gap_1()
                .child(
                    div().font_weight(FontWeight::NORMAL).child(
                        Switch::new("use-shortcuts")
                            .label("Use keyboard shortcuts")
                            .checked(is_on)
                            .on_change(set),
                    ),
                )
                .child(div().text_xs().text_color(muted).child(hint)),
        )
        .children(groups)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn keys_are_said_as_on_a_mac() {
        assert_eq!(spoken("secondary-k"), "⌘K");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn keys_are_said_as_people_say_them() {
        assert_eq!(spoken("s t"), "S then T");
        assert_eq!(spoken("?"), "?");
        assert_eq!(spoken("secondary-k"), "Ctrl+K");
        assert_eq!(spoken("down"), "Down");
    }

    /// What Windows reports for these keys on a German keyboard, where they are typed with Shift or
    /// Alt Gr.
    #[cfg(target_os = "windows")]
    #[test]
    fn keys_work_on_other_keyboards() {
        use gpui_kit::Modifiers;
        let alt_gr = Modifiers {
            control: true,
            alt: true,
            ..Modifiers::none()
        };
        for (key, modifiers, types) in [("?", Modifiers::none(), "?"), ("8", alt_gr, "[")] {
            let typed = Keystroke {
                modifiers,
                key: key.into(),
                key_char: Some(types.into()),
            };
            let ours = shortcuts().iter().flat_map(|it| it.keys);
            let ours = ours.filter(|keys| **keys == types);
            let mut ours = ours.map(|keys| KeyBinding::new(keys, Close, None));
            assert_eq!(ours.next().unwrap().match_keystrokes(&[typed]), Some(false));
        }
    }

    /// Two shortcuts with the same key would fight.
    #[test]
    fn every_key_does_one_thing() {
        let mut seen = Vec::new();
        for shortcut in shortcuts() {
            for keys in shortcut.keys {
                let place = match shortcut.place {
                    Place::Sidebar
                    | Place::Table
                    | Place::Tree
                    | Place::Backlog
                    // There they come before the ones that work everywhere.
                    | Place::OnTimeline
                    | Place::OnPlan
                    | Place::Timeline
                    | Place::Bars => Some(shortcut.group),
                    _ => None,
                };
                let one = (*keys, place);
                assert!(!seen.contains(&one), "{keys}");
                seen.push(one);
            }
        }
    }
}
