//! The panel left of the backlog, with its epics or its versions. A click on one filters, and work
//! items can be dropped on it. What only one of the two has is in [`super::epics`] and
//! [`super::versions`].

use std::{cell::Cell, collections::HashSet, rc::Rc, time::Instant};

use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, DragMoveEvent, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, MouseDownEvent, Pixels, Role, ScrollHandle, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{Group, SidePanel, Sums},
    board::{BoardKind, BoardView},
    facts::Named,
    forms::May,
};

use super::{
    BoardArea, BoardEvent,
    drag::RowInHand,
    epics::{Naming, Ranking},
    list::amount,
};
use crate::{
    board::{FASTEST, flip, pull},
    panel::day_text,
    releases::{progress, progress_text},
    reports::{Report, Subject},
    shell::thousands,
    shortcuts::LIST,
    theme::{ActiveRoles, veil},
    ui::{Hint, StatusCategory, chosen, epic_square, name},
};

/// As wide as the panel of a stand-up, which has this place on the board.
pub const WIDTH: Pixels = px(280.);
/// The panels with view settings and filters, on the right.
const SETTINGS: f32 = 320.;
/// What the backlog keeps at least. With less than this the panel waits for a wider window.
const LEAST: Pixels = px(320.);

/// What someone does in the panel that isn't only about how the backlog looks.
#[derive(Clone)]
pub enum GroupEvent {
    /// Rows were dropped on an epic or version. `None` is "No epic" or "No version".
    PutIn {
        items: Vec<u64>,
        side: SidePanel,
        group: Option<String>,
    },
    /// A new work item in it.
    CreateIn {
        side: SidePanel,
        group: String,
    },
    /// The id of the space, and the name.
    CreateEpic {
        space: String,
        name: String,
    },
    Colour {
        epic: u64,
        colour: &'static str,
    },
    Finish(u64),
    /// The id of the space.
    CreateVersion(String),
    /// A report about an epic or version.
    Report(Report, Subject),
    /// The page of a version, by its space and its own id.
    OpenVersion {
        space: String,
        version: String,
    },
}

pub(in crate::board) struct Groups {
    /// The ones that show more than their name.
    pub(super) open: Vec<(SidePanel, String)>,
    /// The field for the name of a new epic, while it is open.
    pub(in crate::board) naming: Option<Naming>,
    /// An epic that someone drags to another place.
    pub(in crate::board) ranking: Option<Ranking>,
    scroll: ScrollHandle,
    /// When it scrolled last under what is held at its edge.
    scrolled: Option<Instant>,
    focus: FocusHandle,
    /// The row that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// The name in that row.
    row_focus: FocusHandle,
    /// "Create epic" or "Create version".
    pub(super) opener: FocusHandle,
    /// How wide it and everything right of it were together in the last frame.
    pub(in crate::board) room: Rc<Cell<Pixels>>,
}

impl Groups {
    pub fn new(cx: &App) -> Groups {
        Groups {
            open: Vec::new(),
            naming: None,
            ranking: None,
            scroll: ScrollHandle::new(),
            scrolled: None,
            focus: cx.focus_handle(),
            cursor: 0,
            row_focus: cx.focus_handle(),
            opener: cx.focus_handle(),
            room: Rc::default(),
        }
    }

    /// Jira gave a new epic its real id.
    pub(in crate::board) fn is_real(&mut self, was: u64, id: u64) {
        let was = (SidePanel::Epics, was.to_string());
        let open = self.open.iter_mut().filter(|it| **it == was);
        open.for_each(|it| it.1 = id.to_string());
    }
}

pub(super) fn field_of(side: SidePanel) -> &'static str {
    match side {
        SidePanel::Epics => "parent",
        SidePanel::Versions => "fixVersions",
    }
}

/// How to find a group in a test, and what makes its parts different from those of others.
fn key(side: SidePanel, group: &Group) -> String {
    let id = group.id.as_deref().unwrap_or("none");
    match side {
        SidePanel::Epics => format!("epic-{id}"),
        SidePanel::Versions => format!("version-{id}"),
    }
}

impl BoardArea {
    /// The panel that shows now.
    pub fn side(&self) -> Option<SidePanel> {
        self.page().filter(|page| !page.lists.is_empty())?;
        self.open.as_ref()?.view.backlog.panel
    }

    /// Opens this panel in the place of the other one, or closes it.
    pub fn toggle_side(&mut self, side: SidePanel, window: &mut Window, cx: &mut Context<Self>) {
        if self.page().is_none() {
            return;
        }
        if self.groups.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.groups.naming = None;
        let panel = (self.side() != Some(side)).then_some(side);
        if panel.is_some() && !self.has_room_beside() {
            let why = "There is no room for it now. Close another panel or make the window wider";
            cx.emit(BoardEvent::Say(why.into()));
        }
        self.change_view(|view| view.backlog.panel = panel, cx);
    }

    /// How much room a panel left of the board or backlog takes.
    pub fn beside(&self) -> Pixels {
        let has_panel = self.has_standup() == Some(true) || self.side().is_some();
        if has_panel { WIDTH } else { px(0.) }
    }

    /// Whether epics are rows in the backlog, as on a kanban board that has them as cards.
    pub(crate) fn has_epics_as_rows(&self) -> bool {
        let Some(open) = &self.open else { return false };
        let settings = open.settings.as_ref();
        let is_kanban = settings.is_some_and(|it| it.kind == BoardKind::Kanban);
        is_kanban && open.view.epics == Some(true)
    }

    /// Whether the focus is in the panel.
    pub(super) fn is_in_groups(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.groups.focus.contains_focused(window, cx)
    }

    /// Whether the backlog keeps enough room next to the panel.
    fn has_room_beside(&self) -> bool {
        let right = [self.panel.is_some(), self.filter_panel.is_some()];
        let right = right.into_iter().filter(|it| *it).count() as f32 * px(SETTINGS);
        let room = self.groups.room.get();
        // Before the first frame nobody knows it.
        room == px(0.) || room - right - WIDTH >= LEAST
    }

    /// Whether the panel is open, but doesn't show because something else took its room.
    pub(in crate::board) fn is_side_waiting(&self) -> bool {
        self.side().is_some() && !self.has_room_beside()
    }

    /// Goes through the rows. With Ctrl or Shift, Enter filters on several, as a click does.
    fn on_group_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.side() else { return };
        let (key, groups) = (&event.keystroke, self.groups_of(side));
        let last = groups.len().saturating_sub(1);
        let now = self.groups.cursor.min(last);
        let with = key.modifiers;
        if &*key.key == "enter" && (with.shift || with.secondary(cx)) {
            let is_here = self.groups.row_focus.is_focused(window);
            if let Some(group) = groups.get(now).filter(|_| is_here) {
                let id = group.id.clone();
                cx.stop_propagation();
                self.choose_group(side, id, true, cx);
            }
            return;
        }
        if with.modified() {
            return;
        }
        self.groups.cursor = match &*key.key {
            "up" => now.saturating_sub(1),
            "down" => (now + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        cx.stop_propagation();
        // Without epics or versions there is a text above "No epic".
        let above = usize::from(last == 0);
        let to = self.groups.cursor + above;
        self.groups.scroll.scroll_to_item(to);
        self.groups.row_focus.focus(window, cx);
        cx.notify();
    }

    /// Remembers how much room there is, and draws again when the panel now fits or doesn't.
    pub(in crate::board) fn measure_beside(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let (room, area) = (self.groups.room.clone(), cx.weak_entity());
        move |bounds, _, cx| {
            if room.replace(bounds.size.width) != bounds.size.width {
                let area = area.clone();
                cx.defer(move |cx| drop(area.update(cx, |_, cx| cx.notify())));
            }
        }
    }

    pub(super) fn groups_of(&self, side: SidePanel) -> &[Group] {
        let page = self.page();
        page.map_or(&[], |page| match side {
            SidePanel::Epics => &page.epics,
            SidePanel::Versions => &page.versions,
        })
    }

    /// What this person may do in a space. Until sync knows, Jira refuses what they may not.
    pub(super) fn may_in(&self, space: &str) -> May {
        let store = self.copy.store.borrow();
        let may = store.as_ref().and_then(|it| it.may(space).ok()?);
        may.unwrap_or_else(May::everything)
    }

    fn is_filtered_on(&self, side: SidePanel, group: &Group) -> bool {
        let Some(open) = &self.open else { return false };
        match side {
            SidePanel::Epics => open.view.filters.parents.contains(&group.id),
            SidePanel::Versions => self.is_chosen_version(group.id.as_deref()),
        }
    }

    /// Filters on this one, or not any more when it was the only one. With `more` next to others.
    fn choose_group(
        &mut self,
        side: SidePanel,
        id: Option<String>,
        more: bool,
        cx: &mut Context<Self>,
    ) {
        if side == SidePanel::Versions {
            return self.choose_version(id, more, cx);
        }
        let choose = |view: &mut BoardView| {
            let filters = &mut view.filters;
            // The panel of filters can say "is not", and a field has one filter.
            filters.more.retain(|it| it.field != "parent");
            match more {
                true => flip(&mut filters.parents, id),
                false if filters.parents == [id.clone()] => filters.parents.clear(),
                false => filters.parents = vec![id],
            }
        };
        self.change_view(choose, cx);
    }

    /// The spaces of the rows in the hand, by id.
    fn spaces_in_hand(&self) -> HashSet<&str> {
        let rows = self.rows_in_hand.iter().flat_map(|hand| &hand.rows);
        let items = rows.filter_map(|id| self.index.as_ref()?.item(*id));
        let spaces = items.filter_map(|it| Some(&*it.first("project")?.id));
        spaces.collect()
    }

    /// Whether a group takes at least one work item of these spaces.
    fn takes_from(&self, side: SidePanel, group: &Group, spaces: &HashSet<&str>) -> bool {
        let (Some(own), Some(names)) = (group.space.as_deref(), &self.names) else {
            return true;
        };
        let is_open = |space: &str| side == SidePanel::Epics && !names.is_team_managed(space);
        spaces
            .iter()
            .any(|it| *it == own || is_open(own) && is_open(it))
    }

    fn drop_in_group(&mut self, side: SidePanel, group: Option<String>, cx: &mut Context<Self>) {
        if let Some(hand) = self.rows_in_hand.take() {
            cx.emit(BoardEvent::Group(GroupEvent::PutIn {
                items: hand.rows,
                side,
                group,
            }));
        }
        self.show_news(cx);
    }

    /// Scrolls the panel while something is held near its top or bottom.
    fn scroll_groups_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_held = self.rows_in_hand.is_some() || self.groups.ranking.is_some();
        let (view, at) = (self.groups.scroll.bounds(), window.mouse_position());
        let is_here = at.x >= view.left() && at.x <= view.right();
        let pull = match is_held && is_here && cx.has_active_drag() {
            true => pull(at.y, view.top(), view.bottom()),
            false => 0.,
        };
        let now = self.groups.scroll.offset().y;
        let least = -self.groups.scroll.max_offset().y;
        let can = pull < 0. && now < px(0.) || pull > 0. && now > least;
        if !can {
            self.groups.scrolled = None;
            return;
        }
        let area = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = area.update(cx, |this, cx| {
                let now = Instant::now();
                let since = this.groups.scrolled.replace(now);
                let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
                // After a hiccup it doesn't jump, and several calls in a frame count once.
                let step = px(pull * FASTEST * since.min(0.032));
                let mut offset = this.groups.scroll.offset();
                offset.y = (offset.y - step).clamp(least, px(0.));
                this.groups.scroll.set_offset(offset);
                cx.notify();
            });
        });
    }

    // How it looks.

    /// The panel left of the lists.
    pub(in crate::board) fn side_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let side = self.side().filter(|_| self.has_room_beside())?;
        if !cx.has_active_drag() {
            // An epic that was dropped outside the list stays where it was.
            self.groups.ranking = None;
        }
        self.scroll_groups_at_edges(window, cx);
        let roles = cx.roles();
        let (title, close) = match side {
            SidePanel::Epics => ("Epics", "Close epics"),
            SidePanel::Versions => ("Versions", "Close versions"),
        };
        let close = Button::new("close-side")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label(close)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_side(side, window, cx)));
        let head = h_flex()
            .flex_shrink_0()
            .justify_between()
            .pl_4()
            .pr_2()
            .pt_3()
            .pb_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(close);
        let groups = self.groups_of(side);
        let spaces = self.spaces_in_hand();
        let is_held = self.rows_in_hand.is_some();
        // ponytail: all of them are drawn, also those out of view. With hundreds of open epics on
        // one board this needs a virtual list.
        let cursor = self.groups.cursor.min(groups.len().saturating_sub(1));
        let rows = groups.iter().enumerate().map(|(at, group)| {
            let takes = !is_held || self.takes_from(side, group, &spaces);
            self.group(side, (at, at == cursor), group, takes, cx)
        });
        let rows: Vec<_> = rows.collect();
        let nothing = (groups.len() <= 1).then(|| {
            let as_cards = self.has_epics_as_rows();
            let text = match side {
                SidePanel::Epics if as_cards => {
                    "The epics of this board are rows in its backlog. Turn off \"Show epics as cards\" on the board to have them here."
                }
                SidePanel::Epics => {
                    "No open epics yet. An epic holds work that belongs together. Drag work items onto one to add them."
                }
                SidePanel::Versions => {
                    "No unreleased versions yet. A version holds work that goes out together. Drag work items onto one to add them."
                }
            };
            div()
                .id("no-groups")
                .role(Role::Note)
                .aria_label(text)
                .px_2()
                .pb_3()
                .text_sm()
                .text_color(roles.text_muted)
                .child(text)
                .test_support()
        });
        let list = v_flex()
            .id("groups")
            .role(Role::List)
            .aria_label(title)
            .key_context(LIST)
            .on_key_down(cx.listener(Self::on_group_key))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.groups.scroll)
            .on_drag_move(cx.listener(|_, _: &DragMoveEvent<RowInHand>, _, cx| cx.notify()))
            .px_2()
            // Room for the focus ring.
            .py_0p5()
            .gap_0p5()
            .children(nothing)
            .children(rows);
        let list = div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(list)
            .vertical_scrollbar(&self.groups.scroll);
        let new = match side {
            SidePanel::Epics => self.new_epic(cx),
            SidePanel::Versions => self.new_version(cx),
        };
        let panel = v_flex()
            .id("side-panel")
            .role(Role::Group)
            .aria_label(title)
            .track_focus(&self.groups.focus)
            .w(WIDTH)
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_r_1()
            .border_t_1()
            .border_color(roles.line)
            .child(head)
            .child(list)
            .children(new.map(|new| div().flex_shrink_0().p_2().child(new)))
            .test_support();
        Some(panel.into_any_element())
    }

    fn group(
        &self,
        side: SidePanel,
        (at, has_cursor): (usize, bool),
        group: &Group,
        takes: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let key = key(side, group);
        let part = |part: &str| SharedString::from(format!("{part}-{key}"));
        let title = SharedString::from(group.name.clone());
        let is_on = self.is_filtered_on(side, group);
        let of_group = |id: &String| (side, id.clone());
        let place = group.id.as_ref().map(of_group);
        let is_open = place
            .as_ref()
            .is_some_and(|it| self.groups.open.contains(it));

        let fold = place.map(|place| {
            let (icon, does) = match is_open {
                true => (IconName::ChevronDown, "Hide details of"),
                false => (IconName::ChevronRight, "Show details of"),
            };
            Button::new(part("fold"))
                .ghost()
                .xsmall()
                .icon(Icon::new(icon).text_color(roles.text_muted))
                .aria_expanded(is_open)
                .tab_stop(has_cursor)
                .accessibility_label(format!("{does} {title}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.groups.cursor = at;
                    flip(&mut this.groups.open, place.clone());
                    cx.notify();
                }))
        });
        let id = group.id.clone();
        let square = (side == SidePanel::Epics && id.is_some())
            .then(|| epic_square(group.colour.as_deref(), cx));
        let line = h_flex()
            .w_full()
            .gap_2()
            .line_height(px(20.))
            .children(square)
            .child(div().flex_1().min_w_0().child(name("name", title.clone())))
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(thousands(group.counts.iter().sum::<usize>() as u64)),
            );
        let choose = Button::new(part("choose"))
            .ghost()
            .flex_1()
            .min_w_0()
            .h_12()
            .px_2()
            .justify_start()
            .toggled(is_on)
            .tab_stop(has_cursor)
            .when(has_cursor, |it| it.track_focus(&self.groups.row_focus))
            .accessibility_label(format!("{title}: {}", progress_text(group.counts)))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(line)
                    .child(progress(part("progress"), group.counts, cx)),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                this.groups.cursor = at;
                let with = click.modifiers();
                let more = with.shift || with.secondary(cx);
                this.choose_group(side, id.clone(), more, cx);
            }));
        let menu = self.group_menu(side, group, (part("more"), has_cursor), cx);
        // On the line of the name, and not halfway the bar.
        let by_name = || div().size_5().flex_shrink_0().mt_2();
        let head = h_flex()
            .items_start()
            .gap_0p5()
            // So "No epic" lines up with the others.
            .child(by_name().children(fold))
            .child(chosen(choose, is_on, cx))
            .children(menu.map(|menu| {
                // The keys go on from here.
                let here = cx.listener(move |this, _: &MouseDownEvent, _, _| {
                    this.groups.cursor = at;
                });
                by_name().capture_any_mouse_down(here).child(menu)
            }));
        let details = is_open.then(|| self.details(side, group, (&key, has_cursor), cx));

        let to = group.id.clone();
        let row = v_flex()
            .id(SharedString::from(key.clone()))
            .role(Role::ListItem)
            .aria_label(title.clone())
            .flex_shrink_0()
            .relative()
            .rounded(cx.theme().radius)
            .child(head)
            .children(details)
            .drag_over::<RowInHand>(move |style, _, _, cx| match takes {
                true => style.bg(cx.roles().selected),
                false => style,
            })
            .on_drop(cx.listener(move |this, _: &RowInHand, _, cx| {
                this.drop_in_group(side, to.clone(), cx);
            }))
            .when(!takes, |row| {
                let veil = div().absolute().inset_0().bg(veil(cx));
                row.child(veil.rounded(cx.theme().radius))
            });
        let epic = group.id.as_ref().and_then(|id| id.parse::<u64>().ok());
        let row = match epic.filter(|_| side == SidePanel::Epics) {
            Some(epic) => self.can_be_ranked(row, epic, title, cx),
            None => row,
        };
        row.test_support().into_any_element()
    }

    /// What is below an open one.
    fn details(
        &self,
        side: SidePanel,
        group: &Group,
        (key, has_cursor): (&str, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let line = |what: &'static str, value: String| {
            let says = format!("{what}: {value}");
            h_flex()
                .id(SharedString::from(format!("{key}-{what}")))
                .role(Role::Note)
                .aria_label(says)
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(roles.text_muted)
                        .child(what),
                )
                .child(div().min_w_0().truncate().child(value))
                .test_support()
        };
        let date = |day: Option<chrono::NaiveDate>| day.map_or("None".into(), day_text);
        let end = match side {
            SidePanel::Epics => "Due date",
            SidePanel::Versions => "Release date",
        };
        let estimate = self.page().and_then(|page| page.estimate.as_deref());
        let Sums {
            to_do,
            in_progress,
            done,
            without,
        } = group.sums;
        let of = [
            ("To do", StatusCategory::ToDo, to_do),
            ("In progress", StatusCategory::InProgress, in_progress),
            ("Done", StatusCategory::Done, done),
        ];
        let counts = of
            .into_iter()
            .zip(group.counts)
            .map(|((what, category, sum), count)| {
                let mut value = thousands(count as u64);
                if let Some(field) = estimate.filter(|_| sum > 0.) {
                    value += &format!(" · {}", amount(sum, field));
                }
                line(what, value).text_color(category.colors(roles).0)
            });
        let without = (estimate.is_some() && without > 0)
            .then(|| line("Without an estimate", thousands(without as u64)));
        let id = group.id.clone().unwrap_or_default();
        let space = group.space.clone().unwrap_or_default();
        let view = {
            let (id, space) = (id.clone(), space.clone());
            Button::new(SharedString::from(format!("view-{key}")))
                .small()
                .label("View details")
                .tab_stop(has_cursor)
                .accessibility_label(format!("View details of {}", group.name))
                .on_click(cx.listener(move |_, _, _, cx| match side {
                    SidePanel::Epics => {
                        if let Ok(id) = id.parse() {
                            cx.emit(BoardEvent::Selected(id));
                        }
                    }
                    SidePanel::Versions => {
                        cx.emit(BoardEvent::Group(GroupEvent::OpenVersion {
                            space: space.clone(),
                            version: id.clone(),
                        }));
                    }
                }))
        };
        let can_view = side == SidePanel::Epics || self.has_release_page(&space);
        let can_create = self.creating.spaces.iter().any(|it| *it.id == *space);
        let create = can_create.then(|| {
            Button::new(SharedString::from(format!("create-in-{key}")))
                .small()
                .label("Create work item")
                .tab_stop(has_cursor)
                .accessibility_label(format!("Create work item in {}", group.name))
                .on_click(cx.listener(move |_, _, _, cx| {
                    let group = id.clone();
                    cx.emit(BoardEvent::Group(GroupEvent::CreateIn { side, group }));
                }))
        });
        v_flex()
            // Below the name.
            .pl(px(30.))
            .pr_2()
            .pt_1()
            .pb_3()
            .gap_1()
            .text_xs()
            .child(line("Start date", date(group.start)))
            .child(line(end, date(group.end)))
            .children(counts)
            .children(without)
            .child(
                h_flex()
                    .pt_1p5()
                    .flex_wrap()
                    .gap_1p5()
                    .children(can_view.then_some(view))
                    .children(create),
            )
            .into_any_element()
    }

    fn group_menu(
        &self,
        side: SidePanel,
        group: &Group,
        (id, has_cursor): (SharedString, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group_id = group.id.clone()?;
        let reports = self.group_reports(side, &group_id);
        let epic = match side {
            SidePanel::Epics => Some(group_id.parse::<u64>().ok()?),
            // Everything else about a version is on its page.
            SidePanel::Versions if reports.is_empty() => return None,
            SidePanel::Versions => None,
        };
        let area = cx.weak_entity();
        let menu = Button::new(id)
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Ellipsis).text_color(cx.roles().text_muted))
            .tab_stop(has_cursor)
            .accessibility_label(format!("More actions for {}", group.name))
            .hint("More actions")
            .dropdown_menu(move |menu, window, cx| {
                let menu = match epic {
                    Some(epic) => super::epics::menu(menu, &area, epic, window, cx),
                    None => menu,
                };
                let has_more = epic.is_some() && !reports.is_empty();
                let menu = menu.when(has_more, PopupMenu::separator);
                reports.iter().fold(menu, |menu, (report, about)| {
                    let (area, report, about) = (area.clone(), *report, about.clone());
                    let item = PopupMenuItem::new(report.name());
                    menu.item(item.on_click(move |_, _, cx| {
                        let event = GroupEvent::Report(report, about.clone());
                        let _ = area.update(cx, |_, cx| cx.emit(BoardEvent::Group(event)));
                    }))
                })
            });
        Some(menu.into_any_element())
    }

    /// The reports about an epic or version that this board has.
    fn group_reports(&self, side: SidePanel, id: &str) -> Vec<(Report, Subject)> {
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        let Some(kind) = settings.map(|it| it.kind) else {
            return Vec::new();
        };
        let (reports, about) = match side {
            SidePanel::Epics => {
                let Ok(id) = id.parse() else {
                    return Vec::new();
                };
                ([Report::Epic, Report::EpicBurndown], Subject::Epic(id))
            }
            SidePanel::Versions => (
                [Report::Version, Report::ReleaseBurndown],
                Subject::Version(id.into()),
            ),
        };
        let reports = reports.into_iter().filter(|it| it.is_for(kind));
        reports.map(|it| (it, about.clone())).collect()
    }

    /// The button at the bottom of the panel, that makes something in one of these spaces. With
    /// several it asks which. `off` says why it can't now.
    pub(super) fn create_button(
        &self,
        label: &'static str,
        spaces: Vec<Named>,
        off: Option<&'static str>,
        act: fn(&mut BoardArea, String, &mut Window, &mut Context<BoardArea>),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let first = spaces.first()?.id.to_string();
        let button = Button::new("create-group")
            .track_focus(&self.groups.opener)
            .ghost()
            .w_full()
            .justify_start()
            .disabled(off.is_some())
            .when_some(off, |button, off| button.tooltip(off))
            .accessibility_label(label)
            .child(
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .text_color(cx.roles().text_muted)
                    .child(Icon::new(IconName::Plus).size_3p5())
                    .child(label),
            );
        if spaces.len() == 1 || off.is_some() {
            let button = button.on_click(cx.listener(move |this, _, window, cx| {
                act(this, first.clone(), window, cx);
            }));
            return Some(button.into_any_element());
        }
        let area = cx.weak_entity();
        let menu = button
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                spaces.iter().fold(menu, |menu, space| {
                    let (area, id) = (area.clone(), space.id.to_string());
                    let item = PopupMenuItem::new(space.name.to_string());
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = area.update(cx, |area, cx| act(area, id.clone(), window, cx));
                    }))
                })
            });
        Some(menu.into_any_element())
    }
}
