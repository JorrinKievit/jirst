//! The command palette: finds work items, boards, spaces and filters, and does things with the
//! work item someone is at. What asks for more happens on a page of its own in here.

mod confluence;
#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, OnceCell},
    env,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, Pixels, Render, RenderOnce, Role, SharedString,
    Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        Icon, IndexPath, Sizable, ThemeStyled,
        button::{Button, ButtonVariants},
        command::{Command as CommandList, CommandGroup, CommandItem, CommandState},
        h_flex,
        kbd::Kbd,
        list::{ListDelegate, ListState},
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    ask::Questions,
    board::Swimlanes,
    facts::Index,
    model::{RefKind, WorkItem},
    permalink::{self, SiteLink},
    search::{self, FoundIn, Part, Typed, around, fit},
    site::SiteUrl,
    store::{Store, Viewed},
    wiki::find::{Of, Quick},
};

use crate::{
    all_work::export::only,
    board::{
        BoardArea, GROUPS, Offered, SprintAct, State, board_url,
        card::{browse_url, shown_key, summary, work_type},
        full_screen_label, standup_label,
    },
    create_board,
    edit::{Moves, People, ask, assignee, many::work_items, note, status},
    panel::menu::{self, Entry},
    screens::Screen,
    shell::{Board, LocalCopy, Places, Shell},
    shortcuts::{self, Create, ShowShortcuts, ToggleSidebar},
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, WorkType, enter_bar, name},
    wiki::{
        links::{How, Link},
        side::Side,
    },
    window_tabs::{InTab, ShownTab, TabLook},
};

const WIDTH: Pixels = px(640.);
/// How many rows a group has, next to the others.
const FEW: usize = 5;
/// How many rows a page has. Someone who doesn't find it in these types some more.
const MANY: usize = 200;

/// The fit of something that isn't found by its name. Lower is better.
const IN_TEXT: i64 = 5;
/// Worse than every name, and better than a text.
const MAYBE_A_KEY: i64 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Items,
    Actions,
    Boards,
    Spaces,
    Filters,
    // Those of Confluence.
    Content,
    WikiSpaces,
    People,
    Files,
}

impl Kind {
    const JIRA: [Kind; 4] = [Kind::Items, Kind::Boards, Kind::Spaces, Kind::Filters];
    const CONFLUENCE: [Kind; 4] = [Kind::Content, Kind::WikiSpaces, Kind::People, Kind::Files];

    /// In the order on screen. What fits the side that is open comes first.
    fn all(side: Side) -> Vec<Kind> {
        let (here, there) = match side {
            Side::Jira => (Kind::JIRA, Kind::CONFLUENCE),
            Side::Confluence => (Kind::CONFLUENCE, Kind::JIRA),
        };
        let mut all = [here, there].concat();
        all.insert(1, Kind::Actions);
        all
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Items => "Work items",
            Kind::Actions => "Actions",
            Kind::Boards => "Boards",
            Kind::Spaces => "Spaces",
            Kind::Filters => "Filters",
            Kind::Content => "Content",
            Kind::WikiSpaces => "Confluence spaces",
            Kind::People => "People",
            Kind::Files => "Files",
        }
    }

    /// In a sentence.
    fn in_words(self) -> String {
        match self {
            Kind::WikiSpaces => self.name().into(),
            _ => self.name().to_lowercase(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Create,
    Star,
    Sync,
    Shortcuts,
    Settings,
    Sidebar,
    ArrangeSidebar,
    StandUp,
    Insights,
    FullScreen,
    ExportThese,
    ExportAll,
    CreateBoard,
    DeleteBoard,
    Wallboard,
    SlideShow,
    WhatsNew,
    CheckForUpdates,
    About,
}

impl Act {
    const ALL: [Act; 19] = [
        Act::Create,
        Act::Star,
        Act::Sync,
        Act::Shortcuts,
        Act::Settings,
        Act::Sidebar,
        Act::ArrangeSidebar,
        Act::StandUp,
        Act::Insights,
        Act::FullScreen,
        Act::ExportThese,
        Act::ExportAll,
        Act::CreateBoard,
        Act::DeleteBoard,
        Act::Wallboard,
        Act::SlideShow,
        Act::WhatsNew,
        Act::CheckForUpdates,
        Act::About,
    ];

    fn icon(self) -> IconName {
        match self {
            Act::Create => IconName::Plus,
            Act::Star => IconName::Star,
            Act::Sync => IconName::RefreshCw,
            Act::Shortcuts => IconName::Info,
            Act::Settings => IconName::Settings,
            Act::WhatsNew => IconName::Newspaper,
            Act::CheckForUpdates => IconName::RefreshCw,
            Act::About => IconName::Info,
            Act::Sidebar => IconName::PanelLeft,
            Act::ArrangeSidebar => IconName::SlidersHorizontal,
            Act::StandUp => IconName::Play,
            Act::Insights => IconName::Lightbulb,
            Act::FullScreen => IconName::Maximize2,
            Act::ExportThese | Act::ExportAll => IconName::Download,
            Act::CreateBoard => IconName::Columns2,
            Act::DeleteBoard => IconName::Trash,
            Act::Wallboard | Act::SlideShow => IconName::Presentation,
        }
    }

    fn keys(self, is_on: bool, side: Side) -> Option<&'static str> {
        match self {
            // There the key makes something else.
            Act::Create if side == Side::Confluence => None,
            Act::Create => shortcuts::keys_of(&Create, is_on),
            Act::Shortcuts => shortcuts::keys_of(&ShowShortcuts, is_on),
            Act::Sidebar => shortcuts::keys_of(&ToggleSidebar, is_on),
            _ => None,
        }
    }
}

/// Something that a part of Jirst adds to the palette, see [`COMMANDS`].
///
/// [`COMMANDS`]: crate::wiki::commands::COMMANDS
#[derive(Clone)]
pub struct Command {
    pub name: SharedString,
    pub icon: IconName,
    pub keys: Option<&'static str>,
    pub run: fn(&mut Shell, &mut Window, &mut Context<Shell>),
}

/// The actions that fit a text.
struct Source {
    /// `None` when they fit both sides.
    side: Option<Side>,
    lines: fn(&Palette, &str, &App) -> Vec<Line>,
}

/// Where the actions come from. A new kind gets a line.
const SOURCES: &[Source] = &[
    Source {
        side: Some(Side::Jira),
        lines: Palette::about_item,
    },
    Source {
        side: Some(Side::Jira),
        lines: Palette::acts,
    },
    Source {
        side: Some(Side::Jira),
        lines: Palette::sprint_actions,
    },
    Source {
        side: Some(Side::Jira),
        lines: Palette::groupings,
    },
    Source {
        side: None,
        lines: Palette::other_screens,
    },
    Source {
        side: Some(Side::Confluence),
        lines: Palette::commands,
    },
];

/// What a row does, which is also how it is recognised after the list changed.
#[derive(Clone, PartialEq)]
enum Row {
    Item(u64),
    /// A work item that isn't in the local copy, as far as we know.
    Key(String),
    Act(Act),
    /// A [`Command`], by its name.
    Command(SharedString),
    /// Something to do with the work item, by its name.
    Entry(&'static str),
    /// Another tab, or an entry of the sidebar.
    Go(Screen),
    Board(String),
    Space(String),
    Filter(String),
    /// Something to do with a sprint of the open board.
    Sprint(SprintAct),
    /// Another grouping of the open board.
    Group(Swimlanes),
    /// The page of all sprints, or of the one with this id.
    Sprints(Option<u64>),
    /// Shows everything of this kind.
    All(Kind),
    Browser(String),
    /// An address in Confluence.
    Link(String),
    /// Something in Confluence, with its address when that is needed to open it.
    Found(Of, Option<String>),
    /// The page "Search" of Confluence, with these words.
    Search(String),
    /// An open tab, by its id.
    Tab(u64),
    /// A closed one, by the id that it had.
    Closed(u64),
}

/// A row on the screen.
#[derive(Clone)]
struct Line {
    row: Row,
    title: SharedString,
    /// For a screen reader.
    label: SharedString,
    fit: i64,
    look: Look,
}

#[derive(Clone)]
enum Look {
    Plain {
        icon: Option<IconName>,
        /// Next to the name, such as the space of a board.
        about: Option<SharedString>,
        keys: Option<&'static str>,
        /// Whether it asks something more, and the palette stays open.
        has_more: bool,
        /// The text around what someone typed.
        piece: Option<Rc<Piece>>,
    },
    Item {
        kind: WorkType,
        key: SharedString,
        status: Option<(SharedString, StatusCategory)>,
        /// The text around what someone typed, read when it is drawn.
        piece: Option<Rc<Piece>>,
    },
}

struct Piece {
    read: Box<dyn Fn() -> Option<[String; 3]>>,
    text: OnceCell<Option<[String; 3]>>,
}

impl Piece {
    fn text(&self) -> Option<&[String; 3]> {
        self.text.get_or_init(|| (self.read)()).as_ref()
    }
}

/// The text around `typed` in a work item.
fn in_item(copy: &LocalCopy, key: &str, typed: &str, found_in: FoundIn) -> Option<[String; 3]> {
    let copy = copy.store.borrow();
    let item = copy.as_ref()?.work_item(key).ok()??;
    if found_in == FoundIn::Description {
        return around(typed, &adf::plain(&item.fields["description"]));
    }
    let comments = item.fields["comment"]["comments"].as_array()?;
    let mut texts = comments.iter().map(|it| adf::plain(&it["body"]));
    texts.find_map(|text| around(typed, &text))
}

struct Group {
    /// Empty on a page, which has a title of its own.
    title: SharedString,
    lines: Vec<Line>,
}

enum Page {
    Everything,
    /// All of one kind.
    Only(Kind),
    /// The boards of a space.
    Space(String),
    /// The sprints of the open board, or one of them.
    Sprints(Option<u64>),
    Status(Entity<ListState<Moves>>),
    Assignee(Entity<ListState<People>>),
    /// The tabs that are open, and the closed ones that can come back.
    Tabs(Vec<ShownTab>, Vec<ShownTab>),
}

/// A key that isn't in the local copy.
struct Asked {
    key: String,
    /// `None` until Jira answers.
    answer: Option<Option<u64>>,
    /// Someone already pressed Enter.
    is_wanted: bool,
    _asking: Task<()>,
}

/// Where Escape goes back to.
struct Before {
    page: Page,
    query: String,
    selected: Option<Row>,
}

pub struct Palette {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    board_area: Entity<BoardArea>,
    questions: Option<Arc<dyn Questions>>,
    site: SiteUrl,
    places: Places,
    /// The work item that actions are about, with its key.
    item: Option<(u64, String)>,
    entries: Vec<Entry>,
    /// What is selected on the board, when that is more than one. Then the entries are about these.
    several: Vec<u64>,
    command: Entity<CommandState>,
    page: Page,
    before: Vec<Before>,
    query: String,
    groups: Vec<Group>,
    /// Whether the page has more than it shows.
    is_cut: bool,
    /// The selected row, for the rows to look at while they are drawn.
    on: Rc<Cell<Option<IndexPath>>>,
    /// Has to be selected in the next frame.
    select: Option<Row>,
    /// What someone chooses opens in a new tab.
    is_for_tab: bool,
    /// Nothing has to be selected in the next frame.
    select_nothing: bool,
    asked: Option<Asked>,
    /// With `JIRST_TIMING=1`, when the last key came in.
    typed: Option<Instant>,
    /// `None` without a Confluence.
    wiki: Option<confluence::Wiki>,
    _following: Subscription,
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.page {
            Page::Status(list) => list.focus_handle(cx),
            Page::Assignee(list) => list.focus_handle(cx),
            _ => self.command.focus_handle(cx),
        }
    }
}

impl Palette {
    pub fn new(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<Palette> {
        let item = shell.selected_item(window, cx);
        let item = item.or_else(|| shell.panel.read(cx).item());
        let item = item.and_then(|id| Some((id, shell.item(id)?.key)));
        let entries = item.as_ref().map(|(id, _)| shell.actions(*id, cx));
        let mut several = shell.selected_items(window, cx);
        if several.len() < 2 {
            several.clear();
        }
        let entries = match several.is_empty() {
            true => entries.unwrap_or_default(),
            false => shell.actions_of_several(&several, cx),
        };
        let (copy, board_area) = (shell.copy.clone(), shell.board_area.clone());
        // The keyboard is still in the page that the commands are about.
        let read = shell.read_page(window, cx).map(|it| it.read(cx).id);
        shell.wiki.palette_page.set(read);
        let (site, places) = (shell.session().credentials.site.clone(), shell.places(cx));
        let places = Places {
            // The keyboard is still where someone was. In a work item, the keys are those of Jira.
            keys_of: shell.side_of_keys(window, cx),
            ..places
        };
        let questions = shell.editing.questions.clone();
        let finder = shell.has_confluence().then(|| shell.wiki.finder.clone());
        let open_page = shell.open_page().map(|it| it.read(cx).id);
        let shell = cx.weak_entity();
        cx.new(|cx| {
            let following = cx.observe(&board_area, |this: &mut Palette, _, cx| {
                this.refresh(cx);
            });
            if let Some(finder) = &finder {
                Palette::follow_finder(finder, cx);
            }
            let mut palette = Palette {
                shell,
                copy,
                board_area,
                questions,
                site,
                places,
                item,
                entries,
                several,
                command: cx.new(|cx| CommandState::new(window, cx)),
                page: Page::Everything,
                before: Vec::new(),
                query: String::new(),
                groups: Vec::new(),
                is_cut: false,
                on: Rc::default(),
                select: None,
                is_for_tab: false,
                select_nothing: false,
                asked: None,
                typed: None,
                wiki: finder.map(|finder| confluence::Wiki {
                    finder,
                    open: open_page,
                    found: Quick::default(),
                }),
                _following: following,
            };
            palette.build(None, cx);
            palette
        })
    }

    /// Something came in from sync.
    pub fn news(&mut self, mut places: Places, cx: &mut Context<Self>) {
        // Someone can have come from a work item, which only the start knows.
        if self.places.keys_of == Side::Jira {
            places.keys_of = Side::Jira;
        }
        self.places = places;
        self.refresh(cx);
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64, key: &str, cx: &mut Context<Self>) {
        if self.item.as_ref().is_some_and(|(it, _)| *it == was) {
            self.item = Some((id, key.into()));
        }
        let lines = self.groups.iter_mut().flat_map(|it| &mut it.lines);
        let rows = lines.map(|line| &mut line.row).chain(&mut self.select);
        for row in rows.filter(|row| **row == Row::Item(was)) {
            *row = Row::Item(id);
        }
        self.refresh(cx);
    }

    /// Makes the list again. The same row stays selected.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected(cx);
        self.build(selected, cx);
    }

    fn typed(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.typed = env::var_os("JIRST_TIMING").map(|_| Instant::now());
        self.query = query.into();
        self.look_up(window, cx);
        self.build(None, cx);
    }

    /// The row that the keyboard is on.
    fn selected(&self, cx: &App) -> Option<Row> {
        self.select.clone().or_else(|| {
            let at = self.command.read(cx).selected_index()?;
            Some(self.groups.get(at.section)?.lines.get(at.row)?.row.clone())
        })
    }

    /// What someone looks for, and whether actions are left out.
    fn text(&self) -> (&str, bool) {
        let text = self.query.trim();
        match text.strip_prefix('/') {
            Some(text) => (text.trim(), true),
            None => (text, false),
        }
    }

    // What is in the list.

    fn build(&mut self, selected: Option<Row>, cx: &mut Context<Self>) {
        let most = if matches!(self.page, Page::Everything) {
            FEW
        } else {
            MANY
        };
        let typed = self.text().0.to_string();
        self.look_in_confluence(&typed, most + 1, cx);
        let (text, without_actions) = self.text();
        let has_text = !text.is_empty();
        let mut is_cut = false;
        let mut cut = |mut lines: Vec<Line>| {
            is_cut = lines.len() > MANY;
            lines.truncate(MANY);
            lines
        };
        self.groups = match &self.page {
            Page::Everything => {
                let mut groups = Vec::new();
                for kind in Kind::all(self.places.side) {
                    if kind == Kind::Actions && without_actions {
                        continue;
                    }
                    // Without a text, only those that someone was at.
                    let few = match kind {
                        Kind::Spaces if text.is_empty() => self.places.recent_spaces.min(FEW),
                        Kind::Filters if text.is_empty() => self.places.recent_filters.min(FEW),
                        _ => FEW,
                    };
                    if few == 0 {
                        continue;
                    }
                    let mut lines = self.lines(kind, text, few + 1, cx);
                    if kind == Kind::Content {
                        // The page "Search" has the others.
                        lines.truncate(few);
                    } else if lines.len() > few {
                        lines.truncate(few);
                        let label = format!("Show all {}", kind.in_words());
                        let icon = Some(IconName::Ellipsis);
                        let mut line = plain(Row::All(kind), label, icon, i64::MAX);
                        line.asks_more();
                        lines.push(line);
                    }
                    if kind == Kind::Content {
                        lines.extend(self.search_line(text));
                    }
                    let title = match kind {
                        Kind::Items if text.is_empty() => "Recently viewed",
                        Kind::Actions if self.is_for_tab => "Screens",
                        Kind::Spaces if text.is_empty() => "Recent spaces",
                        Kind::Filters if text.is_empty() => "Recent filters",
                        Kind::Content if text.is_empty() => "Recently opened in Confluence",
                        kind => kind.name(),
                    };
                    groups.push(Group {
                        title: title.into(),
                        lines,
                    });
                }
                groups
            }
            Page::Only(kind) => vec![Group {
                title: SharedString::default(),
                lines: cut(self.lines(*kind, text, MANY + 1, cx)),
            }],
            Page::Space(id) => {
                let mut lines = self.boards(text, MANY, Some(id));
                let space = self.places.spaces.iter().find(|it| it.id == *id);
                let key = space.and_then(|it| it.json["key"].as_str());
                // Its boards are in there. Others open from a board.
                let is_business = space.is_some_and(|it| it.json["projectTypeKey"] == "business");
                let label = "Open list";
                if let Some(fit) = fit_any(text, &[label]).filter(|_| is_business) {
                    let list = Screen::SpaceList {
                        space: id.clone(),
                        board: None,
                        only: None,
                    };
                    lines.insert(0, plain(Row::Go(list), label, Some(IconName::List), fit));
                }
                let label = "Open space in browser";
                if let Some(key) = key.filter(|_| fit_any(text, &[label]).is_some()) {
                    let url = browse_url(&self.site, key).to_string();
                    lines.push(in_browser(label.into(), url));
                }
                vec![Group {
                    title: SharedString::default(),
                    lines,
                }]
            }
            Page::Sprints(None) => vec![Group {
                title: SharedString::default(),
                lines: cut(self.sprint_lines(text, cx)),
            }],
            Page::Sprints(Some(id)) => vec![Group {
                title: SharedString::default(),
                lines: self.acts_of_sprint(*id, text, cx),
            }],
            Page::Tabs(open, closed) => {
                let group = |title: &str, tabs: &[ShownTab], row: fn(u64) -> Row| {
                    let lines = tabs.iter().filter_map(|it| {
                        let fit = fit_any(text, &[&it.title()])?;
                        let mut line = plain(row(it.id), it.title(), None, fit);
                        match (&it.look, &it.key) {
                            (TabLook::Item(kind), Some(key)) => {
                                line.title = it.name.clone();
                                line.look = Look::Item {
                                    kind: *kind,
                                    key: key.clone(),
                                    status: None,
                                    piece: None,
                                };
                            }
                            (TabLook::Item(_), None) => {}
                            (TabLook::Icon(name), _) => {
                                line = plain(row(it.id), it.title(), Some(*name), fit);
                            }
                        }
                        Some(line)
                    });
                    Group {
                        title: title.to_string().into(),
                        lines: sorted(lines.collect(), MANY),
                    }
                };
                vec![
                    group("Open", open, Row::Tab),
                    group("Recently closed", closed, Row::Closed),
                ]
            }
            Page::Status(..) | Page::Assignee(..) => Vec::new(),
        };
        self.is_cut = is_cut;
        self.groups.retain(|group| !group.lines.is_empty());
        let is_first = matches!(self.page, Page::Everything)
            || has_text
            || matches!(&selected, Some(Row::Browser(_)));
        let has = |row: &Row| {
            let mut lines = self.groups.iter().flat_map(|group| &group.lines);
            lines.any(|line| line.row == *row)
        };
        // On a page, what is first is what someone wants.
        let firsts = self.groups.iter().filter_map(|group| group.lines.first());
        let best = || firsts.min_by_key(|line| line.fit).map(|it| it.row.clone());
        self.select = selected.filter(has).or_else(best);
        // Enter twice on an empty filter would open the browser.
        self.select_nothing = !is_first && matches!(self.select, Some(Row::Browser(_)));
        if self.select_nothing {
            self.select = None;
        }
        cx.notify();
    }

    /// The best of one kind. Without a text, the ones that were used last.
    fn lines(&self, kind: Kind, text: &str, max: usize, cx: &App) -> Vec<Line> {
        match kind {
            Kind::Items => self.items(text, max, cx),
            Kind::Actions => self.actions(text, max, cx),
            Kind::Boards => self.boards(text, max, None),
            Kind::Spaces => {
                let all = self.places.spaces.iter().filter_map(|space| {
                    let key = space.json["key"].as_str().unwrap_or_default();
                    let fit = fit_any(text, &[&space.name, key])?;
                    let row = Row::Space(space.id.clone());
                    let mut line = plain(row, &space.name, Some(IconName::Folder), fit);
                    line.about(key.to_string()).asks_more();
                    Some(line)
                });
                sorted(all.collect(), max)
            }
            Kind::Filters => {
                let all = self.places.filters.iter().filter_map(|filter| {
                    let fit = fit_any(text, &[&filter.name])?;
                    let row = Row::Filter(filter.id.clone());
                    Some(plain(row, &filter.name, Some(IconName::Funnel), fit))
                });
                sorted(all.collect(), max)
            }
            Kind::Content | Kind::WikiSpaces | Kind::People | Kind::Files => {
                self.in_confluence(kind, text, cx)
            }
        }
    }

    fn boards(&self, text: &str, max: usize, space: Option<&str>) -> Vec<Line> {
        let boards = self.places.boards.iter();
        let boards = boards.filter(|it| space.is_none() || it.space_id.as_deref() == space);
        let current = self.places.current.as_ref().map(|(id, _)| id);
        // Before typing, going to where someone is already is no use.
        let is_shown = |it: &&Board| space.is_some() || !text.is_empty() || Some(&it.id) != current;
        let boards = boards.filter(is_shown);
        let lines = boards.filter_map(|board| {
            let fit = fit_any(text, &[&board.name])?;
            let icon = match board.is_in_browser() {
                false => IconName::Columns2,
                true => IconName::ExternalLink,
            };
            let row = Row::Board(board.id.clone());
            let mut line = plain(row, board.name.clone(), Some(icon), fit);
            let of = self
                .places
                .spaces
                .iter()
                .find(|space| Some(&space.id) == board.space_id.as_ref());
            if let Some(of) = of.filter(|_| space.is_none()) {
                line.about(of.name.clone());
            }
            if board.is_in_browser() {
                line.label = format!("{}, opens in the browser", board.name).into();
            }
            Some(line)
        });
        sorted(lines.collect(), max)
    }

    /// The sprints of the open board: the open ones in its order, and then the closed ones, the last
    /// one first.
    fn sprints(&self, cx: &App) -> Vec<(u64, String, State)> {
        let area = self.board_area.read(cx);
        let Some(settings) = area.sprint_settings() else {
            return Vec::new();
        };
        let open = settings.sprints.iter().map(|it| {
            let state = if it.active {
                State::Active
            } else {
                State::Future
            };
            (it.id, it.name.clone(), state)
        });
        let copy = self.copy.store.borrow();
        let closed = copy.as_ref().map(|it| it.closed_sprints(&settings.id));
        // Without them, the open ones are still of use.
        let closed = closed.and_then(Result::ok).unwrap_or_default();
        let closed = closed.into_iter().rev();
        open.chain(closed.map(|it| (it.id, it.name, State::Closed)))
            .collect()
    }

    fn sprint_lines(&self, text: &str, cx: &App) -> Vec<Line> {
        let all = self
            .sprints(cx)
            .into_iter()
            .filter_map(|(id, name, state)| {
                let fit = fit_any(text, &[&name])?;
                let mut line = plain(Row::Sprints(Some(id)), name, Some(IconName::Folder), fit);
                let about = match state {
                    State::Active => "Active",
                    State::Future => "Future",
                    State::Closed => "Closed",
                };
                line.about(about).asks_more();
                Some(line)
            });
        sorted(all.collect(), usize::MAX)
    }

    fn acts_of_sprint(&self, id: u64, text: &str, cx: &App) -> Vec<Line> {
        let mut all = self.sprints(cx).into_iter();
        let Some((.., state)) = all.find(|it| it.0 == id) else {
            return Vec::new();
        };
        let all = self.board_area.read(cx).offered(id, &state).into_iter();
        let lines = all
            .filter(|it| it.can)
            .filter_map(|Offered { act, label, .. }| {
                let fit = fit_any(text, &[label])?;
                Some(plain(Row::Sprint(act), label, Some(act.icon()), fit))
            });
        sorted(lines.collect(), usize::MAX)
    }

    /// What someone does most with the sprints of the open board, and the way to the rest.
    fn sprint_actions(&self, text: &str, cx: &App) -> Vec<Line> {
        let area = self.board_area.read(cx);
        let Some(settings) = area.sprint_settings() else {
            return Vec::new();
        };
        let mut all = Vec::new();
        if area.may_sprints() && !area.is_offline() {
            let active = settings.active_sprints();
            all.extend(
                active.map(|it| (SprintAct::Complete(it.id), format!("Complete {}", it.name))),
            );
            // A next one that is empty can't start yet.
            let next = settings.sprints.iter().find(|it| !it.active);
            let next = next.filter(|it| {
                let all = area.offered(it.id, &State::Future);
                all.iter()
                    .any(|it| it.can && matches!(it.act, SprintAct::Start(_)))
            });
            all.extend(next.map(|it| (SprintAct::Start(it.id), format!("Start {}", it.name))));
            all.push((SprintAct::Create, "Create sprint".into()));
        }
        let lines = all.into_iter().filter_map(|(act, label)| {
            // Also by what the button says.
            let general = match act {
                SprintAct::Complete(_) => "Complete sprint",
                SprintAct::Start(_) => "Start sprint",
                _ => &label,
            };
            let fit = fit_any(text, &[&label, general])?;
            Some(plain(Row::Sprint(act), label, Some(act.icon()), fit))
        });
        let mut lines: Vec<_> = lines.collect();
        let label = "Sprints of this board";
        if let Some(fit) = fit_any(text, &[label]) {
            let mut line = plain(Row::Sprints(None), label, Some(IconName::List), fit);
            line.asks_more();
            lines.push(line);
        }
        lines
    }

    /// The choices of "Group" above the open board.
    fn groupings(&self, text: &str, _: &App) -> Vec<Line> {
        let Some(now) = self.places.grouping else {
            return Vec::new();
        };
        // Of those there are more to choose from.
        let all = GROUPS.iter();
        let all = all.filter(|(_, by)| *by != now || *by == Swimlanes::Field);
        let lines = all.filter_map(|(name, by)| {
            let label = match by {
                Swimlanes::None => "Stop grouping".into(),
                _ => format!("Group by {}", name.to_lowercase()),
            };
            // Also by what a group is called on a board.
            let lanes = match by {
                // Below the others, or Enter after "swimlane" would take them away.
                Swimlanes::None => "No swimlanes".into(),
                _ => format!("Swimlanes by {}", name.to_lowercase()),
            };
            let fit = fit_any(text, &[&label, &lanes])?;
            Some(plain(Row::Group(*by), label, Some(IconName::ListTree), fit))
        });
        lines.collect()
    }

    fn actions(&self, text: &str, max: usize, cx: &App) -> Vec<Line> {
        let here = self.places.side;
        let mut sources: Vec<&Source> = SOURCES.iter().collect();
        // What fits this side comes first, and otherwise their order stays.
        sources.sort_by_key(|it| match it.side {
            Some(side) if side == here => 0,
            None => 1,
            Some(_) => 2,
        });
        let lines = sources
            .into_iter()
            .flat_map(|it| (it.lines)(self, text, cx))
            // An action has nothing to show in a tab.
            .filter(|it| !self.is_for_tab || it.row.opens());
        sorted(lines.collect(), max)
    }

    fn about_item(&self, text: &str, _: &App) -> Vec<Line> {
        let mut lines = Vec::new();
        let has_shortcuts = self.places.has_shortcuts;
        for entry in &self.entries {
            let Some(fit) = fit_any(text, &[entry.name]) else {
                continue;
            };
            let mut line = plain(Row::Entry(entry.name), entry.name, Some(entry.icon), fit);
            let about = match self.several.len() {
                0 => self.item.as_ref().map(|(_, key)| shown_key(key)),
                count => Some(work_items(count).into()),
            };
            if let Some(about) = about {
                line.about(about);
            }
            if self.several.is_empty() && [menu::STATUS, menu::ASSIGN].contains(&entry.name) {
                line.asks_more();
            }
            let key = entry.key.map(|key| key());
            line.has_keys(key.and_then(|key| shortcuts::keys_of(&*key, has_shortcuts)));
            lines.push(line);
        }
        lines
    }

    fn acts(&self, text: &str, _: &App) -> Vec<Line> {
        let mut lines = Vec::new();
        for act in Act::ALL {
            let can = match act {
                Act::Star => self.places.current.is_some(),
                Act::Sync => self.places.can_sync,
                Act::CreateBoard => self.places.can_create_board,
                Act::DeleteBoard => self.places.can_delete_board,
                Act::Wallboard => self.places.dashboard.is_some(),
                Act::SlideShow => self.places.has_dashboards,
                Act::Create
                | Act::Shortcuts
                | Act::Settings
                | Act::WhatsNew
                | Act::CheckForUpdates
                | Act::About
                | Act::Sidebar
                | Act::ArrangeSidebar => true,
                Act::StandUp => self.places.has_standup.is_some(),
                Act::Insights => self.places.has_insights.is_some(),
                Act::FullScreen => self.places.is_full.is_some(),
                Act::ExportThese | Act::ExportAll => self.places.can_export.is_some(),
            };
            let label = match act {
                Act::Create => "Create work item",
                Act::CreateBoard => "Create board",
                Act::DeleteBoard => "Delete board",
                Act::Wallboard => "View as wallboard",
                Act::SlideShow => "Slide show of dashboards",
                Act::Star if self.places.current.as_ref().is_some_and(|it| it.1) => {
                    "Remove star from board"
                }
                Act::Star => "Star board",
                Act::Sync => "Sync now",
                Act::Shortcuts => "Keyboard shortcuts",
                Act::Settings => "Personal settings",
                Act::WhatsNew => "What's new in Jirst",
                Act::CheckForUpdates => "Check for updates",
                Act::About => "About Jirst",
                Act::Sidebar => "Show or hide the sidebar",
                Act::ArrangeSidebar => "Customize sidebar",
                Act::StandUp => standup_label(self.places.has_standup == Some(true)),
                Act::Insights if self.places.has_insights == Some(true) => "Hide insights",
                Act::Insights => "Show insights",
                Act::FullScreen => full_screen_label(self.places.is_full == Some(true)),
                Act::ExportThese => "Export to CSV, these columns",
                Act::ExportAll => "Export to CSV, all fields",
            };
            if let Some(fit) = fit_any(text, &[label]).filter(|_| can) {
                let mut line = plain(Row::Act(act), label, Some(act.icon()), fit);
                line.has_keys(act.keys(self.places.has_shortcuts, self.places.keys_of));
                if matches!(act, Act::ExportThese | Act::ExportAll)
                    && let Some(selected @ 1..) = self.places.can_export
                {
                    line.about(only(selected));
                }
                lines.push(line);
            }
        }
        lines
    }

    fn other_screens(&self, text: &str, _: &App) -> Vec<Line> {
        let mut lines = Vec::new();
        for (label, screen) in &self.places.screens {
            if let Some(fit) = fit_any(text, &[label]) {
                let icon = Some(IconName::ArrowRight);
                let mut line = plain(Row::Go(screen.clone()), label.clone(), icon, fit);
                // Someone can give a plan the name of a tab.
                if !matches!(screen, Screen::Plan { .. }) {
                    line.has_keys(shortcuts::keys_named(label, self.places.has_shortcuts));
                }
                lines.push(line);
            }
        }
        lines
    }

    fn commands(&self, text: &str, _: &App) -> Vec<Line> {
        let lines = self.places.commands.iter().filter_map(|it| {
            let fit = fit_any(text, &[&it.name])?;
            let row = Row::Command(it.name.clone());
            let mut line = plain(row, it.name.clone(), Some(it.icon), fit);
            line.has_keys(it.keys);
            Some(line)
        });
        lines.collect()
    }

    fn items(&self, text: &str, max: usize, cx: &App) -> Vec<Line> {
        let copy = self.copy.store.borrow();
        let (Some(index), Some(store)) = (
            self.board_area.read(cx).index_outside_plans(),
            copy.as_ref(),
        ) else {
            return Vec::new();
        };
        if text.is_empty() {
            // The one that is open is no use here.
            let open = self.item.as_ref().map(|(id, _)| *id);
            let viewed = store.viewed().unwrap_or_default().into_iter();
            let ids = viewed.filter_map(|(what, _)| match what {
                Viewed::Item(id) if Some(id) != open => Some(id),
                _ => None,
            });
            let lines = ids.filter_map(|id| self.item_line(id, None, 0, cx));
            return lines.take(max).collect();
        }
        if let SiteLink::Content { .. }
        | SiteLink::ByTitle { .. }
        | SiteLink::WikiSpace { .. }
        | SiteLink::WikiBlog { .. }
        | SiteLink::Person(_) = permalink::read(text.trim(), &self.site)
        {
            let row = Row::Link(text.trim().into());
            return vec![plain(row, "Open this link", Some(IconName::ArrowRight), 0)];
        }
        let mut lines = Vec::new();
        let mut words = text;
        match search::read(text, &self.site) {
            Typed::Key(key, _) => {
                let is_typed = text.eq_ignore_ascii_case(&key);
                match index
                    .by_key(&key)
                    .map(|it| it.id)
                    .or(self.moved_to(&key, index))
                {
                    Some(id) => lines.extend(self.item_line(id, None, 0, cx)),
                    None if let Some(item) = archived(store, &key) => {
                        let summary = item.fields["summary"].as_str().unwrap_or_default();
                        let label = format!("{key} {summary}, archived");
                        lines.push(plain(Row::Item(item.id), label, Some(IconName::Archive), 0));
                    }
                    None => lines.push(self.key_line(key, is_typed)),
                }
                if !is_typed {
                    return lines;
                }
            }
            Typed::Board(id) => {
                let board = self.places.boards.iter().find(|board| board.id == id);
                let line = match board {
                    Some(board) => {
                        let icon = Some(IconName::Columns2);
                        plain(Row::Board(id), board.name.clone(), icon, 0)
                    }
                    None => in_browser("Open board in browser".into(), board_url(&self.site, &id)),
                };
                return vec![line];
            }
            Typed::OtherSite(url) => return vec![in_browser("Open in browser".into(), url)],
            Typed::Words(_) => words = text,
        }
        // An unreadable copy says so elsewhere.
        let hits = search::find(words, index, store, max).unwrap_or_default();
        for hit in hits {
            if lines.iter().any(|line| line.row == Row::Item(hit.id)) {
                continue;
            }
            let name = index.item(hit.id).map(summary).unwrap_or_default();
            let (piece, fit) = match hit.found_in {
                FoundIn::Key => (None, 0),
                FoundIn::Summary => (None, fit(words, &name).unwrap_or(IN_TEXT)),
                found_in => (Some((words, found_in)), IN_TEXT),
            };
            lines.extend(self.item_line(hit.id, piece, fit, cx));
        }
        sorted(lines, max)
    }

    fn item_line(
        &self,
        id: u64,
        piece: Option<(&str, FoundIn)>,
        fit: i64,
        cx: &App,
    ) -> Option<Line> {
        let area = self.board_area.read(cx);
        let (index, names) = (area.index_outside_plans()?, area.names()?);
        let item = index.item(id)?;
        let status = item.first("status").map(|status| {
            let category = StatusCategory::of(names.status_category(&status.id));
            (SharedString::from(status.name.clone()), category)
        });
        let (key, summary) = (SharedString::from(item.key.clone()), summary(item));
        let kind = work_type(item, names);
        let mut label = format!("{} {} {summary}", kind.name(), shown_key(&key));
        if let Some((name, _)) = &status {
            label += &format!(", {name}");
        }
        let piece = piece.map(|(typed, found_in)| {
            let (copy, key, typed) = (self.copy.clone(), key.to_string(), typed.to_string());
            Rc::new(Piece {
                read: Box::new(move || in_item(&copy, &key, &typed, found_in)),
                text: OnceCell::new(),
            })
        });
        Some(Line {
            row: Row::Item(id),
            title: summary,
            label: label.into(),
            fit,
            look: Look::Item {
                kind,
                key: shown_key(&key),
                status,
                piece,
            },
        })
    }

    // A key that isn't here.

    fn key_line(&self, key: String, is_typed: bool) -> Line {
        // Otherwise it can be a word, such as "covid-19".
        let space = key.rsplit_once('-').map_or("", |(space, _)| space);
        let is_key = !is_typed || self.places.space_keys.iter().any(|it| it == space);
        let is_asking = self.asked.as_ref().is_some_and(|it| it.answer.is_none());
        let (label, icon) = match is_asking {
            true => (format!("Looking for {key} in Jira…"), IconName::Search),
            false => (format!("Open {key} in browser"), IconName::ExternalLink),
        };
        let fit = if is_key { 0 } else { MAYBE_A_KEY };
        plain(Row::Key(key), label, Some(icon), fit)
    }

    /// The work item that had this key before it moved to another space.
    fn moved_to(&self, key: &str, index: &Index) -> Option<u64> {
        let asked = self.asked.as_ref().filter(|asked| asked.key == key)?;
        asked
            .answer
            .flatten()
            .filter(|id| index.item(*id).is_some())
    }

    /// Asks Jira about a key that isn't here. Another text stops the question.
    fn look_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = match (&self.page, search::read(self.text().0, &self.site)) {
            (Page::Everything | Page::Only(Kind::Items), Typed::Key(key, _)) => Some(key),
            _ => None,
        };
        let index = self.board_area.read(cx).index_outside_plans();
        let key = key.filter(|key| index.is_none_or(|index| index.by_key(key).is_none()));
        let key = key.filter(|key| {
            let store = self.copy.store.borrow();
            store.as_ref().is_none_or(|it| archived(it, key).is_none())
        });
        if key.as_ref() == self.asked.as_ref().map(|asked| &asked.key) {
            return;
        }
        self.asked = key.map(|key| {
            let (questions, wanted) = (self.questions.clone(), key.clone());
            let asking = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(assignee::REST).await;
                let asking = cx.update(|_, cx| ask(questions, move |it| it.find_key(&wanted), cx));
                let Ok(asking) = asking else { return };
                let found = asking.await.ok().flatten();
                let _ = this.update_in(cx, |this, window, cx| this.found(found, window, cx));
            });
            Asked {
                key,
                answer: None,
                is_wanted: false,
                _asking: asking,
            }
        });
    }

    fn found(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = &mut self.asked else { return };
        asked.answer = Some(id);
        let is_here = |id: &u64| {
            let index = self.board_area.read(cx).index_outside_plans();
            index.is_some_and(|index| index.item(*id).is_some())
        };
        match id.filter(is_here) {
            Some(id) if asked.is_wanted => self.open(id, How::Here, window, cx),
            _ => self.refresh(cx),
        }
    }

    /// Whether work items can't be found yet.
    fn is_reading(&self, cx: &App) -> bool {
        let looks_in_them = matches!(self.page, Page::Everything | Page::Only(Kind::Items));
        looks_in_them && self.board_area.read(cx).index_outside_plans().is_none()
    }

    /// What someone has to know about this list.
    fn about(&self, cx: &App) -> Option<SharedString> {
        let area = self.board_area.read(cx);
        let mut parts: Vec<String> = Vec::new();
        let typed = search::read(self.text().0, &self.site);
        if matches!(self.page, Page::Everything) && matches!(typed, Typed::OtherSite(_)) {
            return Some("This link goes to another site".into());
        }
        if area.is_copying() {
            return Some("Still copying. Some work items may be missing.".into());
        }
        if self.is_reading(cx) {
            return Some("Reading your work items".into());
        }
        let has_nothing = match &self.page {
            Page::Space(id) => self.boards("", 1, Some(id)).is_empty(),
            _ => false,
        };
        if has_nothing && self.query.trim().is_empty() {
            parts.insert(0, "Nothing found".into());
        }
        parts.extend(self.about_confluence(cx).map(String::from));
        if self.is_cut {
            parts.push(format!("The first {MANY}, type to find others"));
        }
        (!parts.is_empty()).then(|| parts.join(". ").into())
    }

    // What someone does.

    /// Goes to a page, with nothing typed there yet.
    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected(cx);
        let page = std::mem::replace(&mut self.page, page);
        let query = std::mem::take(&mut self.query);
        self.before.push(Before {
            page,
            query,
            selected,
        });
        self.show("", None, window, cx);
    }

    fn show(
        &mut self,
        query: &str,
        selected: Option<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query = query.into();
        let query = self.query.clone();
        self.command
            .update(cx, |command, cx| command.set_query(query, window, cx));
        self.look_up(window, cx);
        self.build(selected, cx);
        self.focus_handle(cx).focus(window, cx);
    }

    /// Takes back one thing: what was typed, or the page. `false` when there is nothing left.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_typed = match &self.page {
            Page::Status(list) => {
                let is_typed = !list.read(cx).delegate().query.is_empty();
                clear(list, is_typed, window, cx)
            }
            Page::Assignee(list) => {
                let is_typed = !list.read(cx).delegate().query.is_empty();
                clear(list, is_typed, window, cx)
            }
            _ => false,
        };
        if was_typed {
            return true;
        }
        let is_kept = matches!(self.page, Page::Only(_));
        if !self.query.is_empty() && !is_kept {
            self.show("", None, window, cx);
            return true;
        }
        self.leave_page(window, cx)
    }

    /// `false` when this is the first page.
    fn leave_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(before) = self.before.pop() else {
            return false;
        };
        self.page = before.page;
        self.show(&before.query, before.selected, window, cx);
        true
    }

    fn escape(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.back(window, cx) {
            self.close_and(window, cx, |_, _, _| {});
        }
    }

    /// Closes the palette and does something in the main window.
    fn close_and(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        let _ = self.shell.update(cx, |shell, cx| {
            shell.close_floating(window, cx);
            act(shell, window, cx);
        });
    }

    /// It was opened for a new tab, so what someone chooses goes there.
    pub fn opens_tab(&mut self, cx: &mut Context<Self>) {
        self.is_for_tab = true;
        self.build(None, cx);
    }

    /// It was opened to find one of these.
    pub fn shows_tabs(
        &mut self,
        open: Vec<ShownTab>,
        closed: Vec<ShownTab>,
        cx: &mut Context<Self>,
    ) {
        self.page = Page::Tabs(open, closed);
        self.build(None, cx);
    }

    fn in_tab(&self, how: How) -> Option<InTab> {
        match how {
            How::Tab(how) => Some(how),
            _ => self.is_for_tab.then_some(InTab::Front),
        }
    }

    /// Closes the palette and opens something, which can go in a tab.
    fn close_and_open(
        &self,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        let in_tab = self.in_tab(how);
        self.close_and(window, cx, |shell, window, cx| match in_tab {
            Some(how) => shell.in_tab(how, window, cx, open),
            None => open(shell, window, cx),
        });
    }

    /// The comment or entry that a pasted link goes to.
    fn part(&self) -> Option<Part> {
        match search::read(self.text().0, &self.site) {
            Typed::Key(_, part) => part,
            _ => None,
        }
    }

    fn open(&self, id: u64, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let part = self.part();
        let in_tab = self.in_tab(how);
        self.close_and(window, cx, |shell, window, cx| {
            if let Some(how) = in_tab {
                return shell.open_item_tab(id, part, how, window, cx);
            }
            let Some(key) = shell.item(id).map(|item| item.key) else {
                return;
            };
            shell.open_edited(id, &key, window, cx);
            if let Some(part) = part {
                shell
                    .panel
                    .update(cx, |panel, cx| panel.go_to_part(part, cx));
            }
            // Someone who looked for it wants to read it.
            shell.panel.read(cx).focus.clone().focus(window, cx);
        });
    }

    fn browse(&self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(url);
        self.close_and(window, cx, |_, _, _| {});
    }

    /// Does what the row says. `how` is for what can open at the side.
    fn choose(&mut self, row: Row, how: How, window: &mut Window, cx: &mut Context<Self>) {
        // Escape comes back to it, also after a click.
        self.select = Some(row.clone());
        match row {
            Row::Item(id) => self.open(id, how, window, cx),
            Row::Key(key) => match &mut self.asked {
                Some(asked) if asked.answer.is_none() => {
                    asked.is_wanted = true;
                    // It stays here, so the arrow keys go on from where they are.
                    self.select = None;
                }
                _ => {
                    let url = browse_url(&self.site, &key);
                    let url = self.part().map_or(url.to_string(), |it| it.link(&url));
                    self.browse(&url, window, cx);
                }
            },
            Row::Board(id) => {
                self.close_and_open(how, window, cx, |shell, window, cx| {
                    shell.open_board(&id, window, cx);
                });
            }
            Row::Go(screen) => {
                self.close_and_open(how, window, cx, |shell, window, cx| {
                    shell.go(screen, window, cx);
                });
            }
            Row::Sprint(act) => {
                self.close_and(window, cx, |shell, window, cx| {
                    shell.act_on_sprint(act, window, cx);
                });
            }
            Row::Group(by) => {
                self.close_and(window, cx, |shell, window, cx| {
                    let area = shell.board_area.clone();
                    area.update(cx, |area, cx| area.group_by(by, window, cx));
                });
            }
            Row::Sprints(id) => self.go(Page::Sprints(id), window, cx),
            Row::Browser(url) => self.browse(&url, window, cx),
            Row::Link(url) => {
                let link = Link::new(url.into(), false);
                let how = self.in_tab(how).map_or(how, How::Tab);
                self.close_and(window, cx, |shell, window, cx| {
                    shell.follow_link(&link, how, window, cx);
                });
            }
            Row::Found(of, address) => {
                let how = self.in_tab(how).map_or(how, How::Tab);
                self.close_and(window, cx, |shell, window, cx| {
                    shell.open_found(&of, address.as_deref(), how, window, cx);
                });
            }
            Row::Search(words) => {
                self.close_and_open(how, window, cx, |shell, window, cx| {
                    shell.search_confluence(Some(words), window, cx);
                });
            }
            Row::Space(id) => self.go(Page::Space(id), window, cx),
            Row::Filter(id) => {
                self.close_and_open(how, window, cx, |shell, window, cx| {
                    shell.open_filter(&id, window, cx);
                });
            }
            Row::All(kind) => {
                let query = self.query.clone();
                self.go(Page::Only(kind), window, cx);
                self.show(&query, None, window, cx);
            }
            Row::Act(act) => self.act(act, window, cx),
            Row::Command(name) => {
                let command = self.places.commands.iter().find(|it| it.name == name);
                if let Some(run) = command.map(|it| it.run) {
                    self.close_and_open(how, window, cx, run);
                }
            }
            Row::Entry(name) => self.enter(name, window, cx),
            Row::Tab(id) => {
                self.close_and(window, cx, |shell, window, cx| {
                    shell.go_to_tab_with(id, window, cx);
                });
            }
            Row::Closed(id) => {
                self.close_and(window, cx, |shell, window, cx| {
                    shell.reopen_with(id, window, cx)
                });
            }
        }
    }

    /// Alt or Ctrl with Enter opens content at the side. The list itself only knows Enter alone.
    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let how = self.how(key.modifiers, cx);
        if key.key != "enter" || how == How::Here {
            return;
        }
        let is_tab = matches!(how, How::Tab(_));
        let row = self.selected(cx);
        if let Some(row) = row.filter(|it| it.opens_beside() || is_tab && it.opens()) {
            cx.stop_propagation();
            self.choose(row, how, window, cx);
        }
    }

    /// On the side of Jira there is no side panel for content.
    fn how(&self, keys: Modifiers, cx: &App) -> How {
        match self.places.side {
            Side::Jira => InTab::of(keys, cx).map_or(How::Here, How::Tab),
            Side::Confluence => How::of(keys, cx),
        }
    }

    /// Does something with the work item.
    fn enter(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.entries.iter().find(|entry| entry.name == name);
        if !self.several.is_empty() {
            let several = std::mem::take(&mut self.several);
            if let Some(run) = entry.and_then(|entry| entry.several) {
                self.close_and(window, cx, |shell, window, cx| {
                    run(shell, several, window, cx)
                });
            }
            return;
        }
        let (Some(run), Some((id, _))) = (entry.map(|entry| entry.run), self.item.clone()) else {
            return;
        };
        let shell = self.shell.clone();
        match name {
            menu::STATUS => {
                let list = shell.update(cx, |shell, cx| shell.status_list(id, true, window, cx));
                if let Ok(Some(list)) = list {
                    cx.observe(&list, |_, _, cx| cx.notify()).detach();
                    self.go(Page::Status(list), window, cx);
                }
            }
            menu::ASSIGN => {
                let list = shell.update(cx, |shell, cx| shell.assignee_list(id, window, cx));
                if let Ok(Some(list)) = list {
                    cx.observe(&list, |_, _, cx| cx.notify()).detach();
                    self.go(Page::Assignee(list), window, cx);
                }
            }
            _ => self.close_and(window, cx, |shell, window, cx| run(shell, id, window, cx)),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.close_and(window, cx, |shell, window, cx| match act {
            Act::Create => shell.create_here(window, cx),
            Act::DeleteBoard => {
                if let Some(id) = shell.current_board().map(String::from) {
                    shell.delete_board(&id, window, cx);
                }
            }
            Act::Wallboard => {
                if let Some(id) = shell.screens.dashboard().map(String::from) {
                    shell.start_wallboard(vec![id], window, cx);
                }
            }
            Act::SlideShow => shell.ask_slide_show(window, cx),
            Act::CreateBoard => shell.create_board(create_board::Start::Here, window, cx),
            Act::Star => {
                if let Some(id) = shell.current_board().map(String::from) {
                    shell.star(&id, cx);
                }
            }
            Act::Sync => shell.sync_now(cx),
            Act::Shortcuts => shell.show_shortcuts(window, cx),
            Act::Settings => shell.open_settings(window, cx),
            Act::WhatsNew => crate::updates::open(cx.weak_entity(), window, cx),
            Act::CheckForUpdates | Act::About => {
                let checks = matches!(act, Act::CheckForUpdates);
                crate::updates::open_about(cx.weak_entity(), checks, window, cx);
            }
            Act::Sidebar => shell.toggle_sidebar(window, cx),
            Act::ArrangeSidebar => shell.customize_sidebar(window, cx),
            Act::StandUp => {
                let area = shell.board_area.clone();
                area.update(cx, |area, cx| area.toggle_standup(window, cx));
            }
            Act::Insights => shell.toggle_insights(window, cx),
            Act::FullScreen => shell.toggle_full_screen(window, cx),
            Act::ExportThese | Act::ExportAll => {
                if let Some(all_work) = shell.screens.all_work() {
                    let all_fields = act == Act::ExportAll;
                    all_work.update(cx, |it, cx| it.export(all_fields, window, cx));
                }
            }
        });
    }

    // How it looks.

    fn command(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let placeholder = match &self.page {
            Page::Only(kind) => format!("Search {}", kind.in_words()),
            Page::Space(_) => "Search boards".into(),
            Page::Sprints(None) => "Search sprints".into(),
            Page::Sprints(Some(_)) => "Search actions".into(),
            Page::Tabs(..) => "Search tabs".into(),
            _ if self.is_for_tab => "Open in a new tab…".into(),
            _ => "Search or go to…".into(),
        };
        let groups = self.groups.iter().enumerate().map(|(section, group)| {
            let lines = group.lines.iter().cloned().enumerate();
            let items = lines.map(|(at, line)| {
                let (at, on) = (IndexPath::new(at).section(section), self.on.clone());
                let this = cx.weak_entity();
                let label = line.label.clone();
                CommandItem::new().label(label).child(move |_, cx| {
                    let (row, this) = (line.row.clone(), this.clone());
                    let place = div().w_full().when(row.opens(), |it| {
                        it.on_mouse_up(MouseButton::Middle, move |event, window, cx| {
                            let how = How::Tab(InTab::by_middle(event));
                            let _ = this.update(cx, |this, cx| {
                                this.choose(row.clone(), how, window, cx);
                            });
                        })
                    });
                    place.child(line.draw(on.get() == Some(at), cx))
                })
            });
            let title = group.title.clone();
            let group = CommandGroup::new().items(items);
            match title.is_empty() {
                true => group,
                false => group.label(title),
            }
        });
        // The list can change before the next frame, and this is what someone sees.
        let rows = self.groups.iter();
        let rows = rows.map(|group| group.lines.iter().map(|line| line.row.clone()).collect());
        let rows: Vec<Vec<Row>> = rows.collect();
        let (this, that, palette) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        // The line below says that it isn't here yet.
        let is_waiting = self.is_reading(cx);
        let mut command = CommandList::new(&self.command)
            .filterable(false)
            .bordered(false)
            .large()
            .max_h((window.viewport_size().height * 0.6).min(px(474.)))
            .aria_label(placeholder.clone())
            .placeholder(placeholder)
            .empty(move |_, _, cx| {
                let text = div().py_6().text_center().text_sm();
                text.text_color(cx.roles().text_muted)
                    .when(!is_waiting, |text| text.child("Nothing found"))
            })
            .on_select(move |_, _, cx| {
                let _ = palette.update(cx, |this, cx| {
                    let is_waiting = matches!(this.selected(cx), Some(Row::Key(_)));
                    if let Some(asked) = this.asked.as_mut().filter(|_| !is_waiting) {
                        // Someone moved on.
                        asked.is_wanted = false;
                    }
                    cx.notify();
                });
            })
            .on_query(move |query, window, cx| {
                let _ = this.update(cx, |this, cx| this.typed(query, window, cx));
            })
            .on_confirm(move |at, window, cx| {
                let row = rows.get(at.section).and_then(|rows| rows.get(at.row));
                if let Some(row) = row.cloned() {
                    let _ = that.update(cx, |this, cx| {
                        let how = this.how(window.modifiers(), cx);
                        this.choose(row, how, window, cx);
                    });
                }
            });
        for group in groups {
            command = command.group(group);
        }
        // This hands over the new rows, so the right one is selected in the same frame.
        let view = command.render(window, cx).into_any_element();
        if let Some(row) = self.select.take() {
            let mut groups = self.groups.iter().enumerate();
            let at = groups.find_map(|(section, group)| {
                let at = group.lines.iter().position(|line| line.row == row)?;
                Some(IndexPath::new(at).section(section))
            });
            self.command
                .update(cx, |command, cx| command.set_selected_index(at, window, cx));
        }
        if std::mem::take(&mut self.select_nothing) {
            self.command.update(cx, |command, cx| {
                command.set_selected_index(None, window, cx)
            });
        }
        self.on.set(self.command.read(cx).selected_index());
        view
    }

    /// What a screen reader hears of the selected row.
    fn said(&self, cx: &App) -> Option<SharedString> {
        match &self.page {
            Page::Status(list) => {
                let list = list.read(cx);
                let at = list.selected_index()?;
                list.delegate().item_accessibility_label(at, cx)
            }
            Page::Assignee(list) => {
                let list = list.read(cx);
                let at = list.selected_index()?;
                list.delegate().item_accessibility_label(at, cx)
            }
            _ => {
                let at = self.on.get()?;
                let line = self.groups.get(at.section)?.lines.get(at.row)?;
                Some(line.label.clone())
            }
        }
    }

    /// What a page is.
    fn title(&self) -> Option<SharedString> {
        let about_item = |what: &str| match &self.item {
            Some((_, key)) => format!("{what} {key}").into(),
            None => SharedString::from(what.to_string()),
        };
        Some(match &self.page {
            Page::Everything => return None,
            Page::Only(kind) => kind.name().into(),
            Page::Space(id) => {
                let space = self.places.spaces.iter().find(|space| space.id == *id);
                space.map_or("Space".into(), |space| space.name.clone().into())
            }
            Page::Sprints(None) => "Sprints of this board".into(),
            Page::Sprints(Some(id)) => {
                let copy = self.copy.store.borrow();
                let all = copy.as_ref().map(|it| it.references(RefKind::Sprint));
                let all = all.and_then(Result::ok).unwrap_or_default();
                let sprint = all.into_iter().find(|it| it.id == id.to_string());
                sprint.map_or("Sprint".into(), |it| it.name.into())
            }
            Page::Status(..) => about_item("Change status of"),
            Page::Assignee(..) => about_item("Assign"),
            Page::Tabs(..) => "Tabs".into(),
        })
    }

    /// Above a page: its title, and the way back for someone with a mouse.
    fn head(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = self.title()?;
        let back = Button::new("palette-back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .tooltip("Back")
            .accessibility_label("Back")
            .on_click(cx.listener(|this, _, window, cx| {
                // Not only what was typed.
                this.leave_page(window, cx);
            }));
        let head = h_flex()
            .px_2()
            .pt_2()
            .gap_1()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .children((!self.before.is_empty()).then_some(back))
            .child(div().min_w_0().child(name("palette-title", title)));
        Some(head.into_any_element())
    }
}

impl Line {
    fn about(&mut self, text: impl Into<SharedString>) -> &mut Self {
        if let Look::Plain { about, .. } = &mut self.look {
            let text = text.into();
            self.label = format!("{}, {text}", self.label).into();
            *about = Some(text);
        }
        self
    }

    fn has_keys(&mut self, now: Option<&'static str>) {
        if let Look::Plain { keys, .. } = &mut self.look {
            *keys = now;
        }
    }

    fn asks_more(&mut self) {
        if let Look::Plain { has_more, .. } = &mut self.look {
            *has_more = true;
        }
    }

    fn draw(&self, is_selected: bool, cx: &App) -> AnyElement {
        let muted = cx.roles().text_muted;
        let line = h_flex().relative().w_full().min_w_0().min_h_6().gap_2();
        let line = line.when(is_selected, |line| line.child(enter_bar(cx)));
        match &self.look {
            Look::Plain {
                icon,
                about,
                keys,
                has_more,
                piece,
            } => {
                let keys = keys.map(|keys| Kbd::label(shortcuts::spoken(keys)));
                let more = Icon::new(IconName::ChevronRight).xsmall().text_color(muted);
                line.children(icon.map(|icon| Icon::new(icon).size_3p5().text_color(muted)))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(name("title", self.title.clone()))
                            .children(piece.as_ref().and_then(|it| draw_piece(it, cx))),
                    )
                    .children(about.clone().map(|about_text| {
                        // A long title doesn't leave it with only "…".
                        let about = div().flex_shrink_0().max_w(px(160.));
                        let about = about.child(name("about", about_text));
                        // "Assign to" and then a key would read as one sentence.
                        let is_act = matches!(self.row, Row::Entry(_));
                        let about = about.when(is_act, |about| about.ml_auto());
                        about.text_xs().text_color(muted)
                    }))
                    .child(
                        h_flex()
                            .when(
                                about.is_none() || !matches!(self.row, Row::Entry(_)),
                                |end| end.ml_auto(),
                            )
                            .flex_shrink_0()
                            .gap_2()
                            .children(keys)
                            .when(*has_more, |end| end.child(more)),
                    )
                    .into_any_element()
            }
            Look::Item {
                kind,
                key,
                status,
                piece,
            } => {
                let piece = piece.as_ref().and_then(|it| draw_piece(it, cx));
                line.child(kind.icon(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(name("title", self.title.clone()))
                            .children(piece),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(key.clone()),
                    )
                    .children(status.clone().map(|(name, category)| {
                        let status = div().flex_shrink_0().max_w(px(140.));
                        status.child(Lozenge::new(name, category))
                    }))
                    .into_any_element()
            }
        }
    }
}

/// `None` when the text isn't there any more.
fn draw_piece(piece: &Piece, cx: &App) -> Option<Div> {
    let [before, word, after] = piece.text()?;
    let emphasis = div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD);
    let emphasis = emphasis.text_color(cx.roles().text);
    let line = h_flex()
        .min_w_0()
        .gap(px(3.))
        .overflow_hidden()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .when(!before.is_empty(), |piece| {
            piece.child(div().flex_shrink_0().child(before.clone()))
        })
        .child(emphasis.child(word.clone()))
        .child(div().min_w_0().truncate().child(after.clone()));
    Some(line)
}

/// Takes back what was typed in the field of a list. `false` when that is nothing.
fn clear<D: ListDelegate>(
    list: &Entity<ListState<D>>,
    is_typed: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if is_typed {
        list.update(cx, |list, cx| list.set_query("", window, cx));
    }
    is_typed
}

/// Opens by its key, and nowhere else. The index doesn't have it.
fn archived(store: &Store, key: &str) -> Option<WorkItem> {
    let item = store.work_item(key).ok()??;
    (item.fields["softArchived"]["isArchived"] == true).then_some(item)
}

fn plain(row: Row, label: impl Into<SharedString>, icon: Option<IconName>, fit: i64) -> Line {
    let label = label.into();
    Line {
        row,
        title: label.clone(),
        label,
        fit,
        look: Look::Plain {
            icon,
            about: None,
            keys: None,
            has_more: false,
            piece: None,
        },
    }
}

fn in_browser(label: SharedString, url: String) -> Line {
    plain(Row::Browser(url), label, Some(IconName::ExternalLink), 0)
}

/// How well the best of these names fits. Without a text, all do.
fn fit_any(text: &str, names: &[&str]) -> Option<i64> {
    if text.is_empty() {
        return Some(0);
    }
    names.iter().filter_map(|name| fit(text, name)).min()
}

fn sorted(mut lines: Vec<Line>, max: usize) -> Vec<Line> {
    lines.sort_by_key(|line| line.fit);
    lines.truncate(max);
    lines
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(typed) = self.typed.take() {
            window.on_next_frame(move |_, _| {
                println!(
                    "searched and drawn after {} ms",
                    typed.elapsed().as_millis()
                );
            });
        }
        let size = window.viewport_size();
        let room = Some((size.height * 0.6).min(px(360.)));
        let content = match &self.page {
            Page::Status(list) => status::menu(&list.clone(), room, cx),
            Page::Assignee(list) => assignee::menu(&list.clone(), room, false, cx),
            _ => self.command(window, cx),
        };
        let line = cx.roles().line;
        let about = match &self.page {
            Page::Status(..) | Page::Assignee(..) => None,
            _ => self.about(cx),
        };
        // The keyboard stays in the field, so nothing else says which row is selected.
        let (row, is_list) = (self.said(cx), !self.groups.is_empty());
        let has_nothing = about.is_none() && row.is_none() && !is_list;
        let is_ours = !matches!(self.page, Page::Status(_) | Page::Assignee(_));
        let heard = match &about {
            None if has_nothing && is_ours => "Nothing found".into(),
            about => about.clone().unwrap_or_default(),
        };
        let heard = div()
            .absolute()
            .size_0()
            .overflow_hidden()
            .child(LiveRegion::new("palette-row", row.unwrap_or_default()))
            .child(LiveRegion::new("palette-note", heard));
        let about = about.map(|text| div().border_t_1().border_color(line).child(note(text, cx)));
        let surface = v_flex()
            .id("palette")
            .role(Role::Dialog)
            .aria_label(self.title().unwrap_or("Search and commands".into()))
            .test_support()
            .key_context("PopoverContent")
            .occlude()
            .tab_group()
            .popover_style(cx)
            .overflow_hidden()
            .w(WIDTH.min(size.width - px(32.)))
            .capture_action(cx.listener(Self::escape))
            .capture_key_down(cx.listener(Self::press))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.close_and(window, cx, |_, _, _| {});
            }))
            .children(self.head(cx))
            .child(content)
            .children(about)
            .child(heard);
        // From a fixed height, so the field stays in place when the list gets shorter.
        h_flex()
            .items_start()
            .justify_center()
            .pt(size.height * 0.12)
            .child(surface)
    }
}
