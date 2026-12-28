//! Releases: the versions of a space, with how far they are.

pub mod dialog;
pub mod page;
mod release;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};

use chrono::{Local, NaiveDate};
use gpui_kit::{
    AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, Pixels, Render, Role, ScrollStrategy, SharedString, Subscription, WeakEntity,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    facts::Named,
    forms::May,
    model::{RefKind, Reference},
    releases::{Release, releases},
    site_changes::{Features, VersionForm},
};
use serde_json::Value;

use crate::{
    screens::{Screen, Tab},
    shell::Shell,
    shortcuts::LIST,
    theme::{ActiveRoles, left_behind, lifted_shadow, seen, track, unseen},
    ui::{Hint, chosen, clamped, name, person, search_icon, stay_in_view},
    window_tabs::opens::*,
};
use release::version_menu;
pub use release::{OFFLINE, done, first, work_items};

/// For a person whose name isn't in the local copy, because Jira gives only their id.
// ponytail: someone who drives a version and has no work item here keeps this name. Asking Jira for
// it needs a question of its own.
const SOMEONE: &str = "Someone without work items here";
const ROW: Pixels = px(48.);

pub const RELEASES: Tab = Tab {
    name: "Releases",
    shown: |_, on| has_releases(on),
    screen: |board, space| Screen::Releases {
        space: space.into(),
        board: board.map(|board| board.id.clone()),
        version: None,
    },
};

/// Whether a space uses them. Business spaces never do.
pub fn has_releases(on: &Features) -> bool {
    on.on("jsw.classic.releases") || on.on("jsw.agility.releases")
}

/// A version as the screens show it.
#[derive(Clone)]
pub struct Version {
    pub id: String,
    /// The id of its space.
    pub space: String,
    pub form: VersionForm,
    pub is_released: bool,
    pub is_archived: bool,
    /// Its work items: to do, in progress and done.
    pub counts: [usize; 3],
    overdue: bool,
    days_left: Option<i64>,
    approvers: Vec<Approver>,
}

#[derive(Clone)]
struct Approver {
    person: String,
    said: &'static str,
    /// Why, when they said no.
    reason: String,
}

impl Approver {
    fn of(json: &Value) -> Option<Approver> {
        let said = match json["status"].as_str().unwrap_or_default() {
            "APPROVED" => "Approved",
            "DECLINED" => "Declined",
            _ => "Waiting",
        };
        Some(Approver {
            person: json["accountId"].as_str()?.into(),
            said,
            reason: json["declineReason"].as_str().unwrap_or_default().into(),
        })
    }
}

/// The versions of the site by the id of their space. `None` until something asks.
#[derive(Default)]
pub(crate) struct Versions {
    by_space: Option<HashMap<String, OfSpace>>,
}

#[derive(Default)]
struct OfSpace {
    all: Rc<Vec<Version>>,
    /// From which work items the numbers in them are, and on which day.
    counted: Option<((u64, u64), NaiveDate)>,
}

fn by_space(all: Vec<Reference>) -> HashMap<String, OfSpace> {
    let mut spaces: HashMap<String, OfSpace> = HashMap::new();
    for it in all {
        let space = it.json["projectId"]
            .to_string()
            .trim_matches('"')
            .to_string();
        let approvers = it.json["approvers"].as_array().into_iter().flatten();
        let version = Version {
            form: VersionForm::of(&it.json),
            is_released: it.json["released"] == true,
            is_archived: it.json["archived"] == true,
            counts: [0; 3],
            overdue: false,
            days_left: None,
            approvers: approvers.filter_map(Approver::of).collect(),
            space: space.clone(),
            id: it.id,
        };
        Rc::make_mut(&mut spaces.entry(space).or_default().all).push(version);
    }
    spaces
}

impl Version {
    pub fn named(&self) -> Named {
        Named {
            id: self.id.as_str().into(),
            name: self.form.name.as_str().into(),
        }
    }

    fn state(&self) -> &'static str {
        match (self.is_archived, self.is_released) {
            (true, _) => "Archived",
            (_, true) => "Released",
            _ => "Unreleased",
        }
    }

    /// What there is to know about its release date, next to the date itself.
    fn due(&self) -> Option<String> {
        match self.days_left? {
            days if days < 0 => Some("Overdue".into()),
            0 => Some("Today".into()),
            1 => Some("1 day left".into()),
            days => Some(format!("{days} days left")),
        }
    }
}

pub fn date(date: NaiveDate) -> String {
    date.format("%-d %b %Y").to_string()
}

/// Such as "1 to do, 2 in progress, 4 done".
pub fn progress_text([to_do, in_progress, done]: [usize; 3]) -> String {
    match to_do + in_progress + done {
        0 => "No work items".into(),
        _ => format!("{to_do} to do, {in_progress} in progress, {done} done"),
    }
}

/// Done, in progress and the rest, as one bar.
pub fn progress(id: impl Into<SharedString>, counts: [usize; 3], cx: &App) -> impl IntoElement {
    bar(id.into(), progress_text(counts).into(), counts, cx)
}

/// The same with other words for the numbers.
pub fn bar(
    id: SharedString,
    text: SharedString,
    counts: [usize; 3],
    cx: &App,
) -> impl IntoElement + use<> {
    let roles = cx.roles();
    let total = counts.iter().sum::<usize>().max(1) as f32;
    // The bar cuts off what is outside it, but not in the shape of its round ends.
    let part = |count: usize, colour, is_first: bool, is_last: bool| {
        let part = div().h_full().bg(colour).flex_shrink_0();
        let part = part.when(is_first, |it| it.rounded_l_full());
        let part = part.when(is_last, |it| it.rounded_r_full());
        part.w(gpui_kit::relative(count as f32 / total))
    };
    let [to_do, busy, done] = counts;
    let hint = text.clone();
    h_flex()
        .id(id)
        .role(Role::Image)
        .aria_label(text)
        .test_support()
        .w_full()
        .h(px(6.))
        .rounded_full()
        .overflow_hidden()
        .bg(track(cx))
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        .child(part(done, roles.done, true, busy + to_do == 0))
        .child(part(busy, roles.in_progress, done == 0, to_do == 0))
}

/// Between a value and what is special about it, both of a date.
fn release_date(version: &Version, cx: &App) -> Div {
    let roles = cx.roles();
    let due = version.due().map(|text| {
        let colour = match version.overdue {
            true => roles.danger,
            false => roles.text_muted,
        };
        let line = h_flex().gap_1().text_xs().text_color(colour);
        line.when(version.overdue, |line| {
            line.child(Icon::new(IconName::TriangleAlert).size_3())
        })
        .child(text)
    });
    let day = version.form.release.map(date);
    v_flex().children(day).children(due)
}

impl Shell {
    /// The versions of a space, in Jira's order. Every frame asks for them, so they are kept until
    /// sync brings others.
    pub(crate) fn versions(&self, space: &str, cx: &App) -> Rc<Vec<Version>> {
        let mut kept = self.versions.borrow_mut();
        if kept.by_space.is_none() {
            let store = self.copy.store.borrow();
            let all = store
                .as_ref()
                .and_then(|it| it.references_in_order(RefKind::Version).ok());
            kept.by_space = all.map(by_space);
        }
        let all = kept.by_space.as_mut().and_then(|it| it.get_mut(space));
        let Some(OfSpace { all, counted }) = all else {
            return Rc::default();
        };
        let area = self.board_area.read(cx);
        if let Some((index, names)) = area.index().zip(area.names()) {
            let today = Local::now().date_naive();
            let now = Some((area.version_with_plans(), today));
            if *counted != now {
                let releases = releases(index, names, space, today).into_iter();
                let mut releases: HashMap<String, Release> =
                    releases.map(|it| (it.id.clone(), it)).collect();
                for version in Rc::make_mut(all) {
                    let release = releases.remove(&version.id);
                    version.counts = release.as_ref().map(|it| it.counts).unwrap_or_default();
                    version.overdue = release.as_ref().is_some_and(|it| it.overdue);
                    version.days_left = release.and_then(|it| it.days_left);
                }
                *counted = now;
            }
        }
        all.clone()
    }

    /// The next one who asks reads them from the local copy again.
    pub(crate) fn forget_versions(&self) {
        self.versions.borrow_mut().by_space = None;
    }

    /// What this person may do in a space. Until sync knows, Jira refuses what they may not.
    pub(crate) fn may_in(&self, space: &str) -> May {
        let store = self.copy.store.borrow();
        let may = store.as_ref().and_then(|it| it.may(space).ok()?);
        may.unwrap_or_else(May::everything)
    }

    /// The name of someone Jira gives only the id of.
    fn person_name(&self, id: &str, cx: &App) -> SharedString {
        self.known_person(id, cx).unwrap_or(SOMEONE.into())
    }

    pub(crate) fn known_person(&self, id: &str, cx: &App) -> Option<SharedString> {
        let me = self.me();
        if me.id == id {
            return Some(me.name.into());
        }
        let index = self.board_area.read(cx).index();
        let fields = ["assignee", "reporter", "creator"];
        let mut all = fields
            .iter()
            .flat_map(|field| index.into_iter().flat_map(|index| index.named_in(field)));
        let found = all.find(|it| *it.id == *id);
        found.map(|it| it.name.to_string().into())
    }

    /// The space whose releases the open board can make: where it belongs to, when that uses them
    /// and this person may change them.
    pub(crate) fn space_to_release(&self) -> Option<String> {
        let space = self.board(self.current_board()?)?.space_id.clone()?;
        let store = self.copy.store.borrow();
        let features = store.as_ref()?.features(&space).ok()?;
        drop(store);
        (has_releases(&features) && self.may_in(&space).versions).then_some(space)
    }
}

/// Where a version goes when it is dropped at `target`: after which one. Outside is `None` when it
/// is there already, inside when it becomes the first.
fn place(all: &[&str], id: &str, target: &str, is_after: bool) -> Option<Option<String>> {
    let before = |id: &str| {
        let at = all.iter().position(|it| *it == id)?;
        at.checked_sub(1).map(|at| all[at])
    };
    if id == target {
        return None;
    }
    let after = match is_after {
        true => Some(target),
        false => before(target),
    };
    (after != Some(id) && after != before(id)).then(|| after.map(String::from))
}

/// Where the row with this id is now, for a cursor that stays on it. `id` gives the one in a row.
pub fn still_at<'a>(
    cursor: usize,
    was: Option<String>,
    count: usize,
    id: impl Fn(usize) -> &'a String,
) -> usize {
    let is_it = |row: &usize| was.as_ref() == Some(id(*row));
    if cursor < count && is_it(&cursor) {
        return cursor;
    }
    let now = (0..count).find(is_it);
    now.unwrap_or(cursor.min(count.saturating_sub(1)))
}

/// Where the arrow keys, Home and End go from this row. `None` for other keys.
pub fn row_after(cursor: usize, count: usize, event: &KeyDownEvent) -> Option<usize> {
    let key = &event.keystroke;
    if key.modifiers.modified() {
        return None;
    }
    let last = count.saturating_sub(1);
    match &*key.key {
        "up" => Some(cursor.saturating_sub(1)),
        "down" => Some((cursor + 1).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

/// The state that a version is in, to filter on.
const STATES: [&str; 3] = ["Unreleased", "Released", "Archived"];

/// A version in the hand, with its place in the list.
#[derive(Clone)]
struct Held {
    id: String,
    name: SharedString,
    at: usize,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        div()
            .px_3()
            .py_1p5()
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(roles.text)
            .max_w(px(240.))
            .truncate()
            .child(self.name.clone())
    }
}

/// The list of versions.
pub struct Releases {
    shell: WeakEntity<Shell>,
    space: String,
    board: Option<String>,
    search: Entity<InputState>,
    /// The states that show.
    states: Vec<&'static str>,
    /// All of them, as in the last frame.
    all: Rc<Vec<Version>>,
    /// The places in `all` of those that show, in the order on screen.
    shown: Vec<usize>,
    /// The row that the keyboard is on. Tab goes only through the buttons of that one.
    cursor: usize,
    /// Someone put the cursor there. Only then the list goes along with that version.
    is_pointed: bool,
    /// The name in that row.
    row_focus: FocusHandle,
    /// The one that Jira is moving, and after which one it goes. It shows there already.
    moving: Option<(String, Option<String>)>,
    /// Escape lets go of what is in the hand.
    _keys: Option<Subscription>,
    width: Rc<Cell<Pixels>>,
    scroll: VirtualListScrollHandle,
    _listening: [Subscription; 2],
}

impl Releases {
    pub fn new(
        shell: &Shell,
        (space, board): (String, Option<String>),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Releases> {
        let (this, area) = (cx.weak_entity(), shell.board_area.clone());
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search versions"));
            let typing = cx.subscribe(&search, |this: &mut Releases, _, event, cx| {
                if let InputEvent::Change = event {
                    this.start_over(cx);
                }
            });
            Releases {
                shell: this,
                space,
                board,
                search,
                states: vec![STATES[0]],
                all: Rc::default(),
                shown: Vec::new(),
                cursor: 0,
                is_pointed: false,
                row_focus: cx.focus_handle(),
                moving: None,
                _keys: None,
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(window.viewport_size().width - px(260.))),
                scroll: VirtualListScrollHandle::new(),
                // It has the work items, and hears of every change.
                _listening: [typing, cx.observe(&area, |_, _, cx| cx.notify())],
            }
        })
    }

    /// Takes the versions as they are now, and works out which show.
    fn arrange(&mut self, shell: &Shell, cx: &App) {
        let was = self.version_at(self.cursor).filter(|_| self.is_pointed);
        let was = was.map(|it| it.id.clone());
        self.all = shell.versions(&self.space, cx);
        let all = &self.all;
        let place = |id: &str| all.iter().position(|it| it.id == id);
        let mut order: Vec<usize> = (0..all.len()).collect();
        if let Some((id, after)) = &self.moving
            && let Some(from) = place(id)
        {
            order.remove(from);
            let after = after.as_deref().and_then(place);
            let at = order.iter().position(|it| Some(*it) == after);
            order.insert(at.map_or(0, |at| at + 1), from);
        }
        let words = self.search.read(cx).value().trim().to_lowercase();
        order.retain(|at| {
            let it = &all[*at];
            let has = |text: &str| words.is_empty() || text.to_lowercase().contains(&words);
            self.states.contains(&it.state()) && (has(&it.form.name) || has(&it.form.description))
        });
        self.shown = order;
        let id = |row: usize| &self.all[self.shown[row]].id;
        let now = still_at(self.cursor, was, self.shown.len(), id);
        if now != self.cursor {
            // Outside the window the cursor would go to another one.
            self.cursor = now;
            self.scroll.scroll_to_item(now, ScrollStrategy::Nearest);
        }
    }

    /// Other versions show now.
    fn start_over(&mut self, cx: &mut Context<Self>) {
        (self.cursor, self.is_pointed) = (0, false);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = row_after(self.cursor, self.shown.len(), event) {
            (self.cursor, self.is_pointed) = (to, true);
            cx.stop_propagation();
            self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
            self.row_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn open(&self, version: &str, window: &mut Window, cx: &mut App) {
        let to = Screen::Releases {
            space: self.space.clone(),
            board: self.board.clone(),
            version: Some(version.into()),
        };
        let shell = self.shell.clone();
        // It draws this screen, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
        });
    }

    /// Puts a version next to another one.
    fn put(&mut self, id: &str, target: &str, is_after: bool, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade().filter(|_| self.moving.is_none()) else {
            return;
        };
        let all = shell.read(cx).versions(&self.space, cx);
        let ids: Vec<&str> = all.iter().map(|it| &*it.id).collect();
        let Some(after) = place(&ids, id, target, is_after) else {
            return;
        };
        let Some(version) = all.iter().find(|it| it.id == id) else {
            return;
        };
        self.moving = Some((id.into(), after.clone()));
        cx.notify();
        let moving = shell.update(cx, |shell, cx| shell.move_version(version, after, cx));
        cx.spawn(async move |this, cx| {
            moving.await;
            let _ = this.update(cx, |this, cx| {
                this.moving = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn tools(&self, can_create: bool, is_offline: bool, cx: &mut Context<Self>) -> AnyElement {
        let is_narrow = !Columns::at(self.width.get()).state;
        let search = Input::new(&self.search)
            .id("search-versions")
            .aria_label("Search versions")
            .w(px(if is_narrow { 136. } else { 200. }))
            .cleanable(true)
            .prefix(search_icon(cx));
        let states = STATES.map(|state| {
            let is_on = self.states.contains(&state);
            chosen(Button::new(state), is_on, cx)
                .ghost()
                .toggled(is_on)
                .label(state)
                .on_click(cx.listener(move |this, _, _, cx| {
                    match this.states.iter().position(|it| *it == state) {
                        Some(at) => drop(this.states.remove(at)),
                        None => this.states.push(state),
                    }
                    this.start_over(cx);
                }))
        });
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_1()
            .child(search.mr_2())
            .children(states)
            .child(div().flex_1())
            .when(can_create, |bar| {
                bar.child(self.create(is_narrow, is_offline, cx))
            })
            .into_any_element()
    }

    fn create(&self, is_small: bool, is_offline: bool, cx: &mut Context<Self>) -> Button {
        Button::new("create-version")
            .icon(IconName::Plus)
            .map(|it| match is_small {
                true => it
                    .accessibility_label("Create version")
                    .tooltip("Create version"),
                false => it.label("Create version"),
            })
            .disabled(is_offline)
            .when(is_offline, |it| it.tooltip(OFFLINE))
            .on_click(cx.listener(|this, _, window, cx| {
                let space = this.space.clone();
                let _ = this
                    .shell
                    .update(cx, |shell, cx| shell.create_version(&space, window, cx));
            }))
    }

    fn nothing(
        &self,
        has_some: bool,
        can_create: bool,
        is_offline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, text) = match has_some {
            true => (
                "No versions match",
                "Look for something else, or show versions in another state.",
            ),
            false => (
                "No versions yet",
                "A version is a set of work items that go out together.",
            ),
        };
        let button = match has_some {
            true => Some(
                Button::new("show-all-states")
                    .label("Show all versions")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.states = STATES.to_vec();
                        this.search
                            .update(cx, |search, cx| search.set_value("", window, cx));
                        cx.notify();
                    })),
            ),
            false => can_create.then(|| self.create(false, is_offline, cx)),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text));
        let empty = Empty::new().header(header);
        let empty = match button {
            Some(button) => empty.content(EmptyContent::new().child(button)),
            None => empty,
        };
        empty.into_any_element()
    }

    fn version_at(&self, row: usize) -> Option<&Version> {
        self.all.get(*self.shown.get(row)?)
    }

    fn row(
        &self,
        at: usize,
        can_move: bool,
        shell: &Entity<Shell>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let version = self.version_at(at)?;
        let driver = version.form.driver.as_ref();
        let driver = driver.map(|it| shell.read(cx).person_name(&it.id, cx));
        let has_cursor = at == self.cursor;
        let roles = cx.roles();
        let id = version.id.clone();
        let title = version.form.name.clone();
        let link = Button::new(SharedString::from(format!("open-{id}")))
            .link()
            .tab_stop(has_cursor)
            .when(has_cursor, |link| link.track_focus(&self.row_focus))
            .accessibility_label(format!("Open {title}"))
            .min_w_0()
            .max_w_full()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(name("name", title.clone())),
            )
            .on_open({
                let id = id.clone();
                cx.listener(move |this, _, window, cx| this.open(&id, window, cx))
            });
        let menu = {
            let (shell, version) = (self.shell.clone(), version.clone());
            let beside = |at: Option<usize>| Some(self.version_at(at?)?.id.clone());
            let (above, below) = (beside(at.checked_sub(1)), beside(Some(at + 1)));
            let this = cx.weak_entity();
            Button::new(SharedString::from(format!("more-{id}")))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .tab_stop(has_cursor)
                .accessibility_label(format!("More actions for {title}"))
                .hint("More actions")
                .dropdown_menu(move |menu, _, cx| {
                    let menu = version_menu(menu, &shell, &version, cx);
                    let moves = [("Move up", &above, false), ("Move down", &below, true)];
                    let moves = moves.into_iter().filter(|_| can_move);
                    let moves = moves.filter_map(|(label, to, is_after)| {
                        let (to, id) = (to.clone()?, version.id.clone());
                        let this = this.clone();
                        Some(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| this.put(&id, &to, is_after, cx));
                        }))
                    });
                    let moves: Vec<_> = moves.collect();
                    let menu = menu.when(!moves.is_empty(), |menu| menu.separator());
                    moves.into_iter().fold(menu, |menu, it| menu.item(it))
                })
        };
        let group = SharedString::from(format!("version-{id}"));
        let grip = div()
            .w_4()
            .flex_shrink_0()
            .text_color(roles.text_muted)
            .when(can_move, |grip| {
                let icon = unseen(div()).group_hover(group.clone(), seen);
                grip.child(icon.child(Icon::new(IconName::GripVertical).xsmall()))
            });
        let columns = Columns::at(self.width.get());
        let below = (!columns.state && self.states.len() > 1).then(|| {
            let state = div().text_xs().text_color(roles.text_muted);
            state.child(version.state())
        });
        let done = version.counts[2];
        let total: usize = version.counts.iter().sum();
        let how_far = v_flex()
            .gap_1()
            .child(progress(format!("progress-{id}"), version.counts, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(match total {
                        0 => "No work items".to_string(),
                        _ => format!("{done} of {total} done"),
                    }),
            );
        let label = [
            title.clone(),
            version.state().into(),
            progress_text(version.counts),
            version.form.release.map(date).unwrap_or_default(),
            version.due().unwrap_or_default(),
        ];
        let label: Vec<_> = label.into_iter().filter(|it| !it.is_empty()).collect();
        let held = Held {
            id: id.clone(),
            name: title.into(),
            at,
        };
        let line = move |after: bool| BoxShadow {
            color: roles.accent_text,
            offset: point(px(0.), px(if after { -2. } else { 2. })),
            blur_radius: px(0.),
            spread_radius: px(0.),
            // Outside, the next row covers it.
            inset: true,
        };
        let (target, this) = (id.clone(), cx.weak_entity());
        let row = h_flex()
            .id(group.clone())
            .group(group)
            .role(Role::Row)
            .aria_position_in_set(at)
            .aria_label(label.join(", "))
            .test_support()
            .size_full()
            .gap_3()
            .px_1()
            .bg(roles.page)
            .border_b_1()
            .border_color(roles.line)
            .text_sm()
            .when(
                self.moving.as_ref().is_some_and(|it| it.0 == id),
                left_behind,
            )
            .when(can_move, |row| {
                row.on_drag(held, move |held, _, _, cx| {
                    let _ = this.update(cx, |this, cx| this.pick_up(cx));
                    cx.new(|_| held.clone())
                })
                .drag_over::<Held>(move |style, held, _, _| match held.at == at {
                    true => style,
                    false => style.shadow(vec![line(held.at < at)]),
                })
                .on_drop(cx.listener(move |this, held: &Held, _, cx| {
                    this._keys = None;
                    this.put(&held.id, &target, held.at < at, cx);
                }))
            })
            .child(grip)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(120.))
                    .items_start()
                    .child(link)
                    .children(below),
            )
            .when(columns.state, |row| {
                row.child(columns.cell(80., div().child(version.state())))
            })
            .child(columns.cell(columns.progress(), how_far))
            .when(columns.start, |row| {
                let start = version.form.start.map(date).unwrap_or_default();
                row.child(columns.cell(96., div().child(start)))
            })
            .child(columns.cell(104., release_date(version, cx)))
            .when(columns.description, |row| {
                let text = version.form.description.replace('\n', " ");
                let text = clamped("description", text, 2).text_color(roles.text_muted);
                row.child(div().flex_1().min_w_0().child(text))
            })
            .when(columns.driver, |row| {
                let driver_id = version.form.driver.as_ref().map(|it| it.id.clone());
                let driver = driver.map(|it| {
                    let hint = it.clone();
                    div()
                        .id("driver")
                        .aria_label(format!("Driver: {it}"))
                        .role(Role::Image)
                        .test_support()
                        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                        .child(person(Some(it), cx).of(driver_id))
                });
                row.child(columns.cell(40., div().children(driver)))
            })
            .child(menu);
        // Beside the scrollbar.
        let row = div().w_full().h(ROW).px_4().child(row);
        // Before its buttons get it, because those keep it to themselves.
        let row = row.capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
            (this.cursor, this.is_pointed) = (at, true);
            cx.notify();
        }));
        Some(row.into_any_element())
    }

    fn pick_up(&mut self, cx: &mut Context<Self>) {
        self._keys = Some(cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        }));
    }
}

/// Which columns fit.
#[derive(Clone, Copy)]
struct Columns {
    /// Without it, the state is below the name.
    state: bool,
    start: bool,
    driver: bool,
    description: bool,
}

impl Columns {
    fn at(width: Pixels) -> Columns {
        Columns {
            state: width >= px(590.),
            driver: width >= px(640.),
            start: width >= px(760.),
            description: width >= px(960.),
        }
    }

    fn progress(self) -> f32 {
        if self.state { 140. } else { 96. }
    }

    fn cell(self, width: f32, content: Div) -> Div {
        content.w(px(width)).flex_shrink_0()
    }

    fn head(self, cx: &App) -> Div {
        let cell = |width: f32, name: &'static str| self.cell(width, div().child(name));
        h_flex()
            .flex_shrink_0()
            .h_7()
            .gap_3()
            .px_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.roles().text_muted)
            .border_b_1()
            .border_color(cx.roles().line)
            .child(div().w_4().flex_shrink_0())
            .child(div().flex_1().min_w(px(120.)).child("Version"))
            .when(self.state, |head| head.child(cell(80., "Status")))
            .child(cell(self.progress(), "Progress"))
            .when(self.start, |head| head.child(cell(96., "Start date")))
            .child(cell(104., "Release date"))
            .when(self.description, |head| {
                head.child(div().flex_1().min_w_0().child("Description"))
            })
            .when(self.driver, |head| head.child(cell(40., "Driver")))
            .child(div().w_6().flex_shrink_0())
    }
}

impl Render for Releases {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        self.is_pointed |= self.row_focus.is_focused(window);
        let (may, is_offline) = {
            let shell = shell.read(cx);
            self.arrange(shell, cx);
            (shell.may_in(&self.space).versions, shell.is_offline())
        };
        let has_some = !self.all.is_empty();
        // One at a time, because the next one goes by the order that Jira then has.
        let can_move = may && !is_offline && self.moving.is_none();
        let body = match self.shown.is_empty() {
            true => self.nothing(has_some, may, is_offline, cx),
            false => {
                let sizes = vec![size(px(0.), ROW); self.shown.len()];
                let rows = v_virtual_list(
                    cx.entity(),
                    "version-rows",
                    Rc::new(sizes),
                    move |this, range: Range<usize>, _, cx| {
                        stay_in_view(&mut this.cursor, &range, this.shown.len());
                        range
                            .filter_map(|at| this.row(at, can_move, &shell, cx))
                            .collect::<Vec<_>>()
                    },
                );
                let list = div()
                    .id("versions")
                    .role(Role::Table)
                    .aria_label("Versions")
                    .aria_size_of_set(self.shown.len())
                    .key_context(LIST)
                    .on_key_down(cx.listener(Self::on_key))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full().pb_4().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll);
                // It stays while the rows scroll.
                let head = div().flex_shrink_0().px_4();
                let head = head.child(Columns::at(self.width.get()).head(cx));
                let all = v_flex().size_full().child(head).child(list);
                all.into_any_element()
            }
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("releases")
            .aria_label("Releases")
            .test_support()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .when(has_some, |list| list.child(self.tools(may, is_offline, cx)))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
