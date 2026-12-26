//! The program boards of a plan: teams as rows, and periods of a few weeks as columns. A card that
//! moves gets another sprint, other dates or another team, in the scenario.

mod cards;
mod drag;
mod filter;
mod form;
mod lines;
mod sprints;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, FontWeight, IntoElement, ListAlignment, ListOffset,
    ListState, Role, ScrollHandle, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    plan::{self, Estimate, Placed, Plan, ProgramBoard, Room, put as put_on_board},
    timeline::Dependency,
};
use serde::{Deserialize, Serialize};

use self::filter::Filter;
use super::{PlanScreen, page::with_shell};
use crate::{
    board::{BEYOND_VIEW, Step, follow},
    edit::comment::confirm,
    shell::Shell,
    theme::ActiveRoles,
    ui::name as cut_off,
};

/// Whether the tab shows.
pub const READY: bool = true;
/// The name of the tab.
pub const TAB: &str = "Program board";
/// Lines for more work items than this would be a knot.
const MOST_LINES: usize = 10;
/// What a menu calls the place of work that isn't on the board.
const UNPLANNED: &str = "Unplanned work";

/// How someone looks at the program boards of a plan.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgramView {
    /// The place of the open one.
    pub board: usize,
    pub hides_unplanned: bool,
    /// The ids of the teams whose lane is closed. The one without a team is empty.
    pub closed: Vec<String>,
    pub spaces: Vec<String>,
    pub parents: Vec<String>,
    pub types: Vec<String>,
    /// Only work with a dependency that is late.
    pub late: bool,
    /// The work items that show their dependencies as lines.
    pub lines: Vec<u64>,
    pub all_late: bool,
}

/// A column of a lane, or `None` for the unplanned work.
type Cell = Option<(usize, usize)>;

/// What is on the screen, until the plan changes.
struct Shown {
    /// After the filters.
    placed: Placed,
    /// Before them.
    all: Placed,
    /// The filters with something to choose.
    offers: Vec<Filter>,
    days: Vec<(NaiveDate, NaiveDate)>,
    /// Of each work item, also when the other end isn't on the board.
    links: HashMap<u64, Vec<Dependency>>,
    /// Per lane and column.
    rooms: Vec<Vec<Option<Room>>>,
}

/// The rows of the list: the title of a lane, and its cards when it is open.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Row {
    Title(usize),
    Cards(usize),
}

pub struct Program {
    shown: Option<Shown>,
    rows: Vec<Row>,
    list: ListState,
    unplanned: ListState,
    across: ScrollHandle,
    /// Of the cards that were drawn before.
    heights: Rc<RefCell<HashMap<u64, f32>>>,
    drag: drag::Dragging,
    selected: Option<u64>,
    /// It has to come into view.
    revealing: Option<u64>,
    pub focus: FocusHandle,
    choosing: Option<filter::Choosing>,
    /// The one whose dependencies are listed.
    links_of: Option<u64>,
    had_focus: bool,
}

impl Program {
    pub fn new(cx: &App) -> Program {
        let list = || ListState::new(0, ListAlignment::Top, px(BEYOND_VIEW));
        Program {
            shown: None,
            rows: Vec::new(),
            list: list(),
            unplanned: list(),
            across: ScrollHandle::new(),
            heights: Rc::default(),
            drag: drag::Dragging::default(),
            selected: None,
            revealing: None,
            focus: cx.focus_handle(),
            choosing: None,
            links_of: None,
            had_focus: false,
        }
    }

    pub fn drag_is_held(&self) -> bool {
        self.drag.is_held()
    }

    /// Jira gave a new work item its real id.
    pub fn is_real(&mut self, was: u64, id: u64) {
        for it in [&mut self.selected, &mut self.revealing, &mut self.links_of] {
            if *it == Some(was) {
                *it = Some(id);
            }
        }
        self.drag.is_real(was, id);
    }
}

pub(super) fn short(day: NaiveDate) -> String {
    day.format("%-d %b").to_string()
}

pub(super) fn period((first, last): (NaiveDate, NaiveDate)) -> String {
    format!("{} – {}", short(first), short(last))
}

fn number(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(String::from).unwrap_or(text)
}

/// Such as "24 of 20 points, 4 too many".
fn room_text(room: &Room, unit: Estimate) -> String {
    let unit = match unit {
        Estimate::Points => "points",
        Estimate::Days => "days",
        Estimate::Hours => "hours",
    };
    let over = room.planned - room.capacity;
    let text = format!(
        "{} of {} {unit}",
        number(room.planned),
        number(room.capacity)
    );
    match over > 0.05 {
        true => format!("{text}, {} too many", number(over)),
        false => text,
    }
}

impl PlanScreen {
    pub(super) fn on_program(&self) -> bool {
        self.tab == TAB
    }

    /// The open board and its place. After one was deleted, the last one.
    fn program_board(&self) -> Option<(usize, &ProgramBoard)> {
        let boards = &self.plan.as_ref()?.boards;
        let at = self.view.program.board.min(boards.len().checked_sub(1)?);
        Some((at, &boards[at]))
    }

    /// Works out what is where. Only while the tab is open.
    pub(super) fn arrange(&mut self, cx: &mut Context<Self>) {
        if !self.on_program() {
            return;
        }
        let shown = self.arranged(cx);
        let closed = &self.view.program.closed;
        let lanes = shown.iter().flat_map(|it| it.placed.lanes.iter());
        let rows = lanes.enumerate().flat_map(|(at, (team, _))| {
            let is_open = !closed.contains(&team.clone().unwrap_or_default());
            [Some(Row::Title(at)), is_open.then_some(Row::Cards(at))]
        });
        let rows: Vec<Row> = rows.flatten().collect();
        let program = &mut self.program;
        follow(&mut program.list, &program.rows, &rows, |it| it);
        program.rows = rows;
        let old = program.shown.as_ref().map(|it| &it.placed.unplanned);
        let new = shown.as_ref().map(|it| &it.placed.unplanned);
        let none = Vec::new();
        let (old, new) = (old.unwrap_or(&none), new.unwrap_or(&none));
        follow(&mut program.unplanned, old, new, |it| it);
        program.shown = shown;
        cx.notify();
    }

    fn arranged(&self, cx: &App) -> Option<Shown> {
        let (_, board) = self.program_board()?;
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let names = self.area.read(cx).names()?;
        let mut placed = plan::placed(board, plan, opened, names);
        let mut links: HashMap<u64, Vec<Dependency>> = HashMap::new();
        for link in placed.dependencies(plan, opened) {
            for end in HashSet::from([link.from, link.to]) {
                links.entry(end).or_default().push(link.clone());
            }
        }
        let all = placed.clone();
        let offers = Filter::ALL.into_iter();
        // One choice says nothing, such as the space in a plan of one space.
        let offers = offers.filter(|it| self.choices_of(*it).len() > 1);
        let offers = offers.collect();
        let view = &self.view.program;
        let passes = |id: &u64| view.passes(*id, &opened.index, links.get(id));
        placed.unplanned.retain(passes);
        let cells = placed.lanes.iter_mut().flat_map(|(_, cells)| cells);
        cells.for_each(|ids| ids.retain(passes));
        let rooms = placed.lanes.iter().map(|(team, _)| match team {
            Some(team) => plan::rooms(board, plan, opened, names, team),
            None => vec![None; board.columns.into()],
        });
        Some(Shown {
            all,
            offers,
            days: board.days(),
            rooms: rooms.collect(),
            placed,
            links,
        })
    }

    fn change_program(&mut self, act: impl FnOnce(&mut ProgramView), cx: &mut Context<Self>) {
        act(&mut self.view.program);
        self.save_view();
        self.arrange(cx);
    }

    /// What it is on the board now, without the filters.
    fn cell_of(&self, item: u64) -> Option<Cell> {
        let placed = &self.program.shown.as_ref()?.all;
        match placed.place(item) {
            Some(place) => Some(Some(place)),
            None => placed.unplanned.contains(&item).then_some(None),
        }
    }

    /// Whether the open board has this work item.
    pub(super) fn is_on_board(&self, item: u64) -> bool {
        self.on_program() && self.cell_of(item).is_some()
    }

    /// What it takes to put a work item elsewhere. A `team` of `None` is the lane without one.
    fn change_to(
        &self,
        item: u64,
        team: Option<String>,
        column: Option<usize>,
        cx: &App,
    ) -> Option<plan::PlanChange> {
        let (_, board) = self.program_board()?;
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let names = self.area.read(cx).names()?;
        let team = team.as_deref();
        Some(put_on_board(board, plan, opened, names, item, team, column))
    }

    /// Whether nothing takes this work item off the board, because it ends with its version.
    fn has_to_stay(&self, item: u64, cx: &App) -> bool {
        let is_on = self.cell_of(item).is_some_and(|it| it.is_some());
        let change = || self.change_to(item, self.team_now(item, cx), None, cx);
        is_on && change() == Some(plan::PlanChange::default())
    }

    fn move_on_board(
        &mut self,
        item: u64,
        team: Option<String>,
        column: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if column.is_none() && self.has_to_stay(item, cx) {
            return self.say("It ends with its version, so it stays on the board", cx);
        }
        let change = self.change_to(item, team, column, cx);
        if let Some(change) = change.filter(|it| *it != plan::PlanChange::default()) {
            self.change(change, cx);
        }
    }

    /// The team of a lane.
    fn team_at(&self, lane: usize) -> Option<String> {
        let shown = self.program.shown.as_ref()?;
        shown.placed.lanes.get(lane)?.0.clone()
    }

    /// The team of the plan that a work item has.
    fn team_now(&self, item: u64, cx: &App) -> Option<String> {
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let ours = plan.scenario().teams.get(&item).cloned();
        let field = self.area.read(cx).names()?.field_of_type("atlassian-team");
        let its = || Some(opened.index.item(item)?.first(field?)?.id.to_string());
        let team = ours.or_else(its)?;
        plan.teams.iter().any(|it| it.id == team).then_some(team)
    }

    fn lane_name(&self, team: Option<&str>, cx: &App) -> SharedString {
        let mut teams = self.plan.iter().flat_map(|it| &it.teams);
        let team = teams.find(|it| Some(&*it.id) == team);
        team.map_or("No team of this plan".into(), |it| {
            self.team_name(it, cx).into()
        })
    }

    // The keyboard.

    pub(super) fn card_now(&self) -> Option<u64> {
        let is_shown = self.on_program() && self.shows_card(&self.in_columns());
        self.program.selected.filter(|_| is_shown)
    }

    /// Whether the selected card is somewhere the keyboard can show it.
    fn shows_card(&self, columns: &[Vec<(usize, u64)>]) -> bool {
        let is_it = |id: u64| Some(id) == self.program.selected;
        columns.iter().flatten().any(|it| is_it(it.1))
    }

    /// The cards of each column from top to bottom, with their lane. Unplanned work comes first.
    fn in_columns(&self) -> Vec<Vec<(usize, u64)>> {
        let Some(shown) = &self.program.shown else {
            return Vec::new();
        };
        let view = &self.view.program;
        let mut all = vec![Vec::new(); shown.days.len() + 1];
        if !view.hides_unplanned {
            all[0] = shown.placed.unplanned.iter().map(|id| (0, *id)).collect();
        }
        for (lane, (team, cells)) in shown.placed.lanes.iter().enumerate() {
            if view.closed.contains(&team.clone().unwrap_or_default()) {
                continue;
            }
            for (at, ids) in cells.iter().enumerate() {
                all[at + 1].extend(ids.iter().map(|id| (lane, *id)));
            }
        }
        all
    }

    pub(super) fn step_card(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let columns = self.in_columns();
        let now = self.program.selected.and_then(|item| {
            let mut all = columns.iter().enumerate();
            all.find_map(|(at, ids)| Some((at, ids.iter().position(|it| it.1 == item)?)))
        });
        let next = match (now, step) {
            (None, _) => columns.iter().flatten().next().copied(),
            (Some((at, row)), Step::Next) => columns[at].get(row + 1).copied(),
            (Some((at, row)), Step::Previous) => row
                .checked_sub(1)
                .and_then(|row| columns[at].get(row).copied()),
            (Some((at, row)), Step::NextColumn | Step::PreviousColumn) => {
                let lane = columns[at][row].0;
                let mut there: Vec<&Vec<(usize, u64)>> = match step {
                    Step::NextColumn => columns[at + 1..].iter().collect(),
                    _ => columns[..at].iter().rev().collect(),
                };
                there.retain(|it| !it.is_empty());
                let there = there.first().map(|it| it.iter());
                // The first of the same lane, or of the one that is closest.
                there.and_then(|it| it.min_by_key(|it| it.0.abs_diff(lane)).copied())
            }
        };
        let Some((_, item)) = next else { return };
        self.program.selected = Some(item);
        self.program.revealing = Some(item);
        self.reveal(item);
        if self.card.is_some() {
            self.open_card(item, false, window, cx);
        }
        self.program.focus.focus(window, cx);
        cx.notify();
    }

    /// Scrolls to about where a card is. When it is drawn, it goes there exactly.
    fn reveal(&self, item: u64) {
        let program = &self.program;
        let Some(shown) = &program.shown else { return };
        let Some((lane, column)) = shown.placed.place(item) else {
            let ids = &shown.placed.unplanned;
            if let Some(at) = ids.iter().position(|it| *it == item) {
                program.unplanned.scroll_to_reveal_item(at);
            }
            return;
        };
        if program.drag.is_drawn(item) {
            return;
        }
        let row = program.rows.iter().position(|it| *it == Row::Cards(lane));
        let ids = &shown.placed.lanes[lane].1[column];
        let at = ids.iter().position(|it| *it == item).unwrap_or_default();
        let above = cards::height_of(&program.heights.borrow(), &ids[..at]);
        if let Some(row) = row {
            program.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(above),
            });
        }
    }

    // Menus.

    /// Asks which column a work item goes to.
    fn choose_column(&mut self, item: u64, cx: &mut Context<Self>) {
        let (team, cell) = (self.team_now(item, cx), self.cell_of(item));
        let Some((_, board)) = self.program_board() else {
            return;
        };
        let Some(cell) = cell else {
            return self.say("It isn't on this board", cx);
        };
        let now = cell.map(|it| it.1);
        let lines = board.days().into_iter().enumerate().map(|(at, days)| {
            let sprints = team.as_deref().map(|team| self.sprint_names(team, at, cx));
            let sprints = sprints.unwrap_or_default();
            let text = match sprints.is_empty() {
                true => period(days),
                false => format!("{}, {}", period(days), sprints.join(", ")),
            };
            (Some(at), text)
        });
        let lines: Vec<(Option<usize>, String)> =
            lines.chain([(None, UNPLANNED.to_string())]).collect();
        let this = cx.weak_entity();
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let menu = PopupMenu::build(window, cx, |menu, _, _| {
                let menu = menu.accessibility_label("Move to");
                lines.into_iter().fold(menu, |menu, (column, text)| {
                    let (this, team) = (this.clone(), team.clone());
                    let line = PopupMenuItem::new(text).checked(column == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.move_on_board(item, team.clone(), column, cx);
                        });
                    }))
                })
            });
            shell.float_menu(menu, window, cx);
        };
        self.in_shell(open, cx);
    }

    /// Asks for the team of work on the board. It stays in its column.
    pub(super) fn choose_team_on_board(&mut self, item: u64, cx: &mut Context<Self>) {
        let (now, column) = (self.team_now(item, cx), self.cell_of(item).flatten());
        let column = column.map(|it| it.1);
        let teams = self.plan.iter().flat_map(|it| &it.teams);
        let teams = teams.map(|it| Some(it.id.clone())).chain([None]);
        let teams = teams.map(|id| (id.clone(), self.lane_name(id.as_deref(), cx)));
        let teams: Vec<_> = teams.collect();
        let this = cx.weak_entity();
        let open = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let menu = PopupMenu::build(window, cx, |menu, _, _| {
                let menu = menu.accessibility_label("Change team");
                teams.into_iter().fold(menu, |menu, (id, name)| {
                    let this = this.clone();
                    let line = PopupMenuItem::new(name).checked(id == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let id = id.clone();
                        let _ = this.update(cx, |this, cx| {
                            this.move_on_board(item, id, column, cx);
                        });
                    }))
                })
            });
            shell.float_menu(menu, window, cx);
        };
        self.in_shell(open, cx);
    }

    /// The main window is often busy with what brought someone here.
    fn in_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let Some(window) = shell.read_with(cx, |shell, _| shell.window).ok() else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
            });
        });
    }

    /// Which board is open, and what someone can do with it.
    fn board_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (now, board) = self.program_board()?;
        let today = self.today(cx);
        let boards = self.plan.iter().flat_map(|it| &it.boards).enumerate();
        let boards = boards.map(|(at, it)| (at, it.name.clone(), it.is_finished(today)));
        let boards: Vec<(usize, String, bool)> = boards.collect();
        let title = SharedString::from(board.name.clone());
        let this = cx.weak_entity();
        let button = Button::new("program-boards")
            .ghost()
            .small()
            .max_w(px(280.))
            .dropdown_caret(true)
            .accessibility_label(format!("Program board: {title}"))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(cut_off("board", title.clone())),
            );
        let menu = button.dropdown_menu(move |menu: PopupMenu, _, _| {
            let list = |menu: PopupMenu, is_finished: bool| {
                let all = boards.iter().filter(|it| it.2 == is_finished);
                all.fold(menu, |menu, (at, name, _)| {
                    let (this, at) = (this.clone(), *at);
                    let line = PopupMenuItem::new(name.clone()).checked(at == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change_program(|view| view.board = at, cx);
                        });
                    }))
                })
            };
            type Act = fn(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>);
            let entry = |menu: PopupMenu, label: &'static str, act: Act| {
                let this = this.clone();
                let line = PopupMenuItem::new(label);
                menu.item(line.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| act(this, window, cx));
                }))
            };
            let menu = list(menu.min_w(px(220.)), false);
            let menu = match boards.iter().any(|it| it.2) {
                true => list(menu.label("Finished"), true),
                false => menu,
            };
            let menu = entry(
                menu.separator(),
                "Create program board",
                |this, window, cx| {
                    this.make_board(window, cx);
                },
            );
            let menu = entry(menu, "Edit program board", |this, window, cx| {
                this.edit_board(window, cx);
            });
            entry(menu, "Delete program board", |this, window, cx| {
                this.ask_delete_board(window, cx);
            })
        });
        Some(menu.into_any_element())
    }

    fn ask_delete_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, board)) = self.program_board() else {
            return;
        };
        let title = format!("Delete {}? Its work stays as it is.", board.name);
        let this = cx.weak_entity();
        let delete = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let act = move |plan: &mut Plan| {
                    if at < plan.boards.len() {
                        plan.boards.remove(at);
                    }
                };
                this.set(act, cx);
                this.change_program(|view| view.board = at.saturating_sub(1), cx);
            });
        };
        confirm(title, ("Delete", "Cancel"), delete, window, cx);
    }

    fn view_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = self.view.program.clone();
        let this = cx.weak_entity();
        let teams = self.program.shown.iter().flat_map(|it| &it.placed.lanes);
        let teams: Vec<String> = teams.map(|it| it.0.clone().unwrap_or_default()).collect();
        let button = Button::new("program-view")
            .ghost()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label("View settings");
        button.dropdown_menu(move |menu: PopupMenu, _, _| {
            let entry = |menu: PopupMenu,
                         label: &'static str,
                         is_on: bool,
                         act: Rc<dyn Fn(&mut ProgramView)>| {
                let this = this.clone();
                let line = PopupMenuItem::new(label).checked(is_on);
                menu.item(line.on_click(move |_, _, cx| {
                    let act = act.clone();
                    let _ = this.update(cx, |this, cx| {
                        this.change_program(|view| act(view), cx);
                    });
                }))
            };
            let menu = entry(
                menu,
                "Show unplanned work",
                !view.hides_unplanned,
                Rc::new(|view| view.hides_unplanned = !view.hides_unplanned),
            );
            let menu = entry(
                menu,
                "Show lines for all late dependencies",
                view.all_late,
                Rc::new(|view| view.all_late = !view.all_late),
            );
            let menu = match view.lines.is_empty() {
                true => menu,
                false => entry(
                    menu,
                    "Hide the other lines",
                    false,
                    Rc::new(|view| view.lines.clear()),
                ),
            };
            let menu = entry(
                menu.separator(),
                "Expand all swimlanes",
                false,
                Rc::new(|view| view.closed.clear()),
            );
            let teams = teams.clone();
            entry(
                menu,
                "Collapse all swimlanes",
                false,
                Rc::new(move |view| view.closed = teams.clone()),
            )
        })
    }

    fn program_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let board = self.board_button(cx)?;
        let left = h_flex().gap_1().flex_wrap().child(board);
        let left = left.children(self.filter_buttons(cx));
        let clear = self.clear_button(cx);
        Some(
            h_flex()
                .id("program-tools")
                .role(Role::Toolbar)
                .aria_label("Program board")
                .test_support()
                .flex_shrink_0()
                .flex_wrap()
                .px_4()
                .pb_2()
                .gap_2()
                .child(left)
                // It has its own room, so the first filter doesn't move the board.
                .child(
                    h_flex()
                        .ml_auto()
                        .gap_2()
                        .child(h_flex().w(px(96.)).justify_end().children(clear))
                        .child(self.view_button(cx)),
                )
                .into_any_element(),
        )
    }

    fn no_board(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = "No program board yet";
        let text = "It shows the work of every team in periods of a few weeks. Drag work into the \
                    period in which it has to be done.";
        let create = Button::new("create-program-board")
            .icon(IconName::Plus)
            .label("Create program board")
            .on_click(cx.listener(|this, _, window, cx| this.make_board(window, cx)));
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let content = EmptyContent::new().child(h_flex().justify_center().child(create));
        div()
            .id("no-program-board")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .test_support()
            .size_full()
            .child(Empty::new().header(header).content(content))
            .into_any_element()
    }

    /// The tab. The notes and tools of the plan are above it.
    pub(super) fn program_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.program.shown.is_none() {
            return match self.program_board() {
                None => self.no_board(cx),
                Some(_) => div().into_any_element(),
            };
        }
        let body = self.program_body(window, cx);
        v_flex()
            .size_full()
            .children(self.program_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// The names of the sprints of a team in one column.
    fn sprint_names(&self, team: &str, column: usize, cx: &App) -> Vec<String> {
        let area = self.area.read(cx);
        let (Some((_, board)), Some(names)) = (self.program_board(), area.names()) else {
            return Vec::new();
        };
        let sprints = board.sprints.get(team).and_then(|it| it.get(column));
        let sprints = sprints.into_iter().flatten();
        let name = |id: &u64| names.sprint(&id.to_string()).map(|it| it.name);
        sprints.filter_map(name).collect()
    }
}

/// The triangle and text about something that can't be right.
fn too_much(text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let icon = Icon::new(IconName::TriangleAlert).size_3();
    let line = h_flex().gap_1().text_color(cx.roles().warning);
    line.child(icon).child(text)
}

impl Shell {
    /// Whether the menu of a work item is about its card on a program board.
    pub(super) fn on_program_board(&self, cx: &App) -> bool {
        self.screens
            .plan()
            .is_some_and(|it| it.read(cx).on_program())
    }

    pub(super) fn move_to_column(
        &mut self,
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = self.screens.plan() else {
            return;
        };
        // The menu it comes from closes after this.
        with_shell(
            &cx.weak_entity(),
            move |_, _, cx| plan.update(cx, |plan, cx| plan.choose_column(item, cx)),
            window,
            cx,
        );
    }
}
