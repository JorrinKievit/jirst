//! The keys of Jirst. The key bindings, the list on screen and the palette all come from
//! [`shortcuts`]. Each heading of that list has a file here, with its keys. A screen adds its lines
//! there and says with `on_action` what they do. Those of Confluence are in `wiki/keys.rs`.

mod backlog;
mod board;
mod calendar;
mod everywhere;
mod notifications;
mod plan;
mod sidebar;
mod table;
mod tabs;
mod timeline;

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

use crate::{
    theme::ActiveRoles,
    ui::section,
    wiki::{self, side::Side},
    window_tabs,
};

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
/// The key context of the details of a page: a list that Escape closes.
pub const DETAILS: &str = "RowList PageDetails";
/// The key context of a page with a caret in it. Escape takes that away.
pub const CARET: &str = "RowList PageCaret";
/// The key context of the versions of a page. Escape closes them.
pub const HISTORY: &str = "PageHistory";
/// The key context of tiles where the arrows go every way.
pub const TILES: &str = "Tiles";
/// The key context of the line between two lists of the backlog.
pub const LINE: &str = "Line";
/// A chart, and one where the keyboard is at a point.
pub const CHART: &str = "Chart";
pub const CHART_POINT: &str = "Chart ChartPoint";
/// The key context of the list of boards.
pub const SIDEBAR: &str = "Sidebar";

/// The key context of the content tree, next to [`LIST`]. Letters go to a title there.
pub const CONTENT_TREE: &str = "ContentTree";

/// Next to it, while several rows are selected.
pub const SELECTED: &str = "SelectedRows";

/// Where GPUI Kit puts the keyboard of a table.
pub const TABLE: &str = "DataTable";
/// Next to it, around a table with rows that open and close.
pub const TREE: &str = "WorkTree";

/// Next to that of the main window, while a timeline is open.
pub const ON_TIMELINE: &str = "OnTimeline";
/// The same while a plan is open.
const ON_PLAN: &str = "OnPlan";
/// The key context of a page while someone edits it.
pub const PAGE_EDITOR: &str = "PageEditor";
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
    /// While a page is edited, also in its text and its buttons.
    PageEditor,
    /// On a row of the content tree.
    ContentTree,
}

/// Shortcuts below one heading in the list on screen.
pub struct Group {
    pub name: &'static str,
    pub shortcuts: &'static [Shortcut],
}

pub struct Shortcut {
    /// What it does, for the list and the palette.
    pub name: &'static str,
    /// `None` when it works on both. A table and a timeline have their keys wherever they are, so
    /// for those it only says where the list has them.
    pub side: Option<Side>,
    pub place: Place,
    /// Each of them does it, as GPUI writes keys: "s t" is `S` and then `T`.
    pub keys: &'static [&'static str],
    pub action: fn() -> Box<dyn Action>,
}

/// In the order of the list on screen. Those of Confluence are in [`wiki::keys::KEYS`]. In the same
/// place a later one wins, so the backlog and a plan come after the board.
const GROUPS: &[Group] = &[
    everywhere::KEYS,
    window_tabs::KEYS,
    sidebar::KEYS,
    tabs::KEYS,
    board::KEYS,
    backlog::KEYS,
    table::KEYS,
    calendar::KEYS,
    timeline::KEYS,
    notifications::KEYS,
    plan::KEYS,
];

fn groups() -> impl Iterator<Item = &'static Group> {
    let wiki = wiki::keys::KEYS.iter().map(|it| &it.group);
    GROUPS.iter().chain(wiki)
}

/// All of them.
pub fn shortcuts() -> impl Iterator<Item = &'static Shortcut> {
    groups().flat_map(|it| it.shortcuts)
}

/// Whether these keys start with a character that people also type. Those can be turned off.
fn is_typed(keys: &str) -> bool {
    let first = keys.split(' ').next().unwrap_or_default();
    let first = first.strip_prefix("shift-").unwrap_or(first);
    first.chars().count() == 1
}

/// The key context of the main window.
pub fn main_context(
    side: Side,
    is_on: bool,
    is_backlog: bool,
    on_timeline: bool,
    on_plan: bool,
) -> String {
    let here = match (is_on, is_backlog, on_timeline) {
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
    };
    format!("{here} {}", side.name())
}

fn context(side: Option<Side>, place: Place, keys: &str) -> String {
    let window = if is_typed(keys) { ON } else { MAIN };
    let window = match side {
        Some(side) => format!("{window} && {}", side.name()),
        None => window.into(),
    };
    let in_menu = "PopoverContent || PopupMenu";
    let mut typing = format!("Input || {}", crate::editor::CONTEXT);
    if is_typed(keys) && !keys.starts_with(|c: char| c.is_ascii_punctuation()) {
        typing += &format!(" || {CONTENT_TREE}");
    }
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
        Place::ContentTree => {
            format!("({window}) > {CONTENT_TREE} && !({typing} || {in_menu})")
        }
        Place::PageEditor => format!("({window}) > {PAGE_EDITOR} && !({in_menu})"),
    }
}

/// Binds all keys. Call it once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let bind = |keys: &str, it: &Shortcut, cx: &App| {
        let place = KeyBindingContextPredicate::parse(&context(it.side, it.place, keys));
        let place = Rc::new(place.expect("a key context of ours"));
        let binding = KeyBinding::load(keys, (it.action)(), Some(place), false, None, cx);
        binding.expect("a key of ours")
    };
    let mut bindings = Vec::new();
    for shortcut in shortcuts() {
        let keys = shortcut.keys.iter();
        bindings.extend(keys.map(|keys| bind(keys, shortcut, cx)));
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
    bindings.push(KeyBinding::new("escape", NoAction, Some("PageDetails")));
    bindings.push(KeyBinding::new("escape", NoAction, Some(HISTORY)));
    // On a Mac, the arrows with Option go by word there.
    for key in ["escape", "alt-left", "alt-right"] {
        let is_here = key == "escape" || cfg!(target_os = "macos");
        bindings.extend(is_here.then(|| KeyBinding::new(key, NoAction, Some("PageCaret"))));
    }
    // There it takes the selection away.
    bindings.push(KeyBinding::new("escape", NoAction, Some(SELECTED)));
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
    // On a German keyboard Ctrl+Alt+8 types a `[`, and the last one wins.
    let sidebar = everywhere::KEYS.shortcuts.iter();
    let sidebar = sidebar.filter(|it| (it.action)().partial_eq(&ToggleSidebar));
    bindings.extend(sidebar.map(|it| bind("[", it, cx)));
    cx.bind_keys(bindings);
}

/// The keys that someone can press for an action now, the first ones when there are several.
pub fn keys_of(action: &dyn Action, is_on: bool) -> Option<&'static str> {
    let shortcut = shortcuts().find(|it| (it.action)().partial_eq(action))?;
    let mut keys = shortcut.keys.iter().copied();
    keys.find(|keys| is_on || !is_typed(keys))
}

/// The same for the action with this name in the list.
pub fn keys_named(name: &str, is_on: bool) -> Option<&'static str> {
    let shortcut = shortcuts().find(|it| it.name == name)?;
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

/// The list of all shortcuts, with the switch to turn them off. What works on this side comes first.
/// Without a Confluence, nothing about it is in there.
pub fn list(
    is_on: bool,
    side: Side,
    has_confluence: bool,
    set: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let muted = cx.roles().text_muted;
    let word = |word: &'static str| div().text_xs().text_color(muted).child(word);
    let lines_of = |group: &Group, is_shown: &dyn Fn(Option<Side>) -> bool| {
        let lines = group.shortcuts.iter().filter(|it| is_shown(it.side));
        let lines = lines.map(|it| (it.name, it.keys.to_vec()));
        lines.collect::<Vec<_>>()
    };
    let all = || {
        groups().take(if has_confluence {
            usize::MAX
        } else {
            GROUPS.len()
        })
    };
    let ours = all().map(|group| {
        let lines = lines_of(group, &|it| it.is_none_or(|it| it == side));
        (SharedString::from(group.name), lines)
    });
    let others = all().map(|group| {
        let name = format!("{}, in {}", group.name, side.other().name());
        (name.into(), lines_of(group, &|it| it == Some(side.other())))
    });
    // The editor binds its own.
    let editor = crate::editor::SHORTCUTS.map(|(name, keys, _)| (name, vec![keys]));
    let editor = (SharedString::from("While you write"), editor.to_vec());
    let of_page = crate::editor::PAGE_SHORTCUTS.map(|(name, keys, _)| (name, vec![keys]));
    let of_page = (
        SharedString::from("While you write a page"),
        of_page.to_vec(),
    );
    let groups = ours.chain([editor, of_page]).chain(others);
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
        let title = section(group.clone(), cx).pb_1();
        (!lines.is_empty()).then(|| {
            v_flex()
                .id(group.clone())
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
            let ours = shortcuts().flat_map(|it| it.keys);
            let ours = ours.filter(|keys| **keys == types);
            let mut ours = ours.map(|keys| KeyBinding::new(keys, Close, None));
            assert_eq!(ours.next().unwrap().match_keystrokes(&[typed]), Some(false));
        }
    }

    /// Two shortcuts with the same key would fight.
    #[test]
    fn every_key_does_one_thing() {
        let mut seen = Vec::new();
        let all = groups().flat_map(|group| group.shortcuts.iter().map(move |it| (group, it)));
        for (group, shortcut) in all {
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
                    | Place::Bars
                    | Place::PageEditor
                    | Place::ContentTree => Some(group.name),
                    _ => None,
                };
                let sides = shortcut.side.map_or(Side::ALL.to_vec(), |it| vec![it]);
                for one in sides.into_iter().map(|side| (*keys, place, side)) {
                    assert!(!seen.contains(&one), "{keys}");
                    seen.push(one);
                }
            }
        }
    }
}
