//! Changing a work item: the menus and forms for it, and the edits that Jira doesn't have yet.
//! The board, the panel, the palette and the shortcuts all change things through [`Shell`], so
//! they all do the same.

pub(crate) mod assignee;
pub(crate) mod attach;
mod backlog;
mod clone;
pub(crate) mod comment;
mod drop;
mod fitting;
mod form;
mod groups;
pub(crate) mod link;
pub(crate) mod log_time;
pub(crate) mod many;
pub(crate) mod move_item;
mod page;
pub(crate) mod pending;
pub(crate) mod remove;
mod share;
mod split;
pub(crate) mod status;
#[cfg(test)]
pub(crate) mod tests;
mod watchers;

use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::Arc,
};

use chrono::Utc;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, DismissEvent, Entity, FocusHandle, Focusable,
    IntoElement, Pixels, Point, Role, SharedString, Subscription, Window, anchored,
    base::{POPUP_PRIORITY, TestSupportExt, actions::Cancel},
    component::{
        ThemeStyled, WindowExt, h_flex,
        kbd::Kbd,
        list::ListState,
        menu::{PopupMenu, PopupMenuItem},
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::Questions,
    edits::{self, Change, Edit, EditState, Person, Place, StatusRef, Step, Transition},
    model::WorkItem,
    session::Session,
    sync::Command,
};
use serde_json::Value;

use crate::{
    board::{
        CoverPicker,
        card::{browse_url, shown_key},
    },
    item_picker::ItemPicker,
    message::Notification,
    palette::Palette,
    panel::menu::{
        ADD_VOTE, COMMENT, EDIT_DESCRIPTION, Entry, LOG_TIME, REMOVE_VOTE, SHOW_VOTERS,
        STOP_WATCHING, WATCH,
    },
    plan::NOT_IN_A_PLAN,
    shell::Shell,
    shortcuts,
    theme::ActiveRoles,
};
pub(crate) use assignee::{People, REST};
pub(crate) use link::levels;
use page::Pages;
pub(crate) use status::Moves;
use watchers::Involved;

/// Something in a menu.
pub(crate) type Act = Rc<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;

/// What is at the right end of a line in a menu.
enum Beside {
    Keys(&'static str),
    Text(SharedString),
}

/// Such as "3 votes". `None` without any.
fn votes_text(item: &WorkItem) -> Option<SharedString> {
    Some(match item.fields["votes"]["votes"].as_u64()? {
        0 => return None,
        1 => "1 vote".into(),
        count => format!("{count} votes").into(),
    })
}

/// How wide the lists of statuses and people are.
const LIST: Pixels = px(300.);

/// What Shell keeps for this.
pub struct Editing {
    /// `None` without sync. Then nothing can be asked.
    pub questions: Option<Arc<dyn Questions>>,
    /// The messages so far. A test can't read them on the screen.
    #[cfg(test)]
    pub said: std::cell::RefCell<Vec<String>>,
    /// What Jira made of the new work items since the start, by their temporary ids. A menu or a
    /// message can still have one of those.
    made: HashMap<u64, (u64, String)>,
    /// As in the local copy.
    edits: Vec<Edit>,
    /// Whether `edits` was read since the start.
    is_read: bool,
    floating: Option<Floating>,
    /// Where the next thing opens, when that isn't at the pointer or a card.
    at: Option<Point<Pixels>>,
    /// That place is a button at the bottom of the window.
    is_above: bool,
    /// Forms of moves that open after the one that is open now.
    forms: VecDeque<form::Asked>,
    /// Sub-tasks that go along when the form of their parent is sent, by that parent.
    folded: HashMap<u64, Vec<(u64, Transition)>>,
    /// One of those forms is open.
    pub(crate) has_form: bool,
    /// Changes of several work items at once, by the time at which they were made.
    batches: HashMap<i64, many::Batch>,
    /// How high the bar of what is selected is. It wraps in a narrow window.
    pub(crate) several_height: Rc<Cell<Pixels>>,
    /// The one in the list of pending edits that is open.
    open_batch: Option<i64>,
    /// The edit that someone took back last, so it didn't arrive.
    taken_back: Option<i64>,
    /// The edit whose file is on its way, and how much of it Jira has in percent.
    uploading: Option<(i64, u8)>,
    /// What the status bar says about them now.
    pending_text: Option<String>,
    /// The button in the status bar. The list opens above it.
    pending_button: Rc<Cell<Bounds<Pixels>>>,
}

impl Editing {
    /// A menu or a list of choices is open.
    pub(crate) fn is_floating(&self) -> bool {
        self.floating.is_some()
    }
}

/// What floats above the window. There is one at a time.
struct Floating {
    what: What,
    at: Point<Pixels>,
    /// It stands above that place, and not below it.
    is_above: bool,
    /// Had the keyboard before, and gets it back.
    back: Option<FocusHandle>,
    _closing: Option<Subscription>,
}

enum What {
    Card(Entity<PopupMenu>),
    Status(Entity<ListState<Moves>>),
    /// Also for someone else to watch it.
    Assignee(Entity<ListState<People>>),
    Involved(Entity<Involved>),
    /// Confluence pages to link one of.
    Pages(Entity<ListState<Pages>>),
    Pending(FocusHandle),
    Palette(Entity<Palette>),
    Cover(Entity<CoverPicker>),
    /// Work items to choose one from.
    Items {
        list: Entity<ListState<ItemPicker>>,
        label: &'static str,
        /// The work item whose parent can go.
        remove: Option<u64>,
    },
}

impl What {
    fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = match self {
            What::Card(menu) => menu.focus_handle(cx),
            What::Status(list) => list.focus_handle(cx),
            What::Assignee(list) => list.focus_handle(cx),
            What::Involved(involved) => involved.read(cx).first.clone(),
            What::Pages(list) => list.focus_handle(cx),
            What::Pending(handle) => handle.clone(),
            What::Palette(palette) => palette.focus_handle(cx),
            What::Cover(picker) => picker.read(cx).first.clone(),
            What::Items { list, .. } => list.focus_handle(cx),
        };
        handle.focus(window, cx);
    }
}

impl Editing {
    pub fn new(questions: Option<Arc<dyn Questions>>) -> Editing {
        Editing {
            questions,
            #[cfg(test)]
            said: Default::default(),
            made: HashMap::new(),
            edits: Vec::new(),
            is_read: false,
            floating: None,
            at: None,
            is_above: false,
            forms: VecDeque::new(),
            folded: HashMap::new(),
            has_form: false,
            batches: HashMap::new(),
            several_height: Rc::default(),
            open_batch: None,
            taken_back: None,
            uploading: None,
            pending_text: None,
            pending_button: Rc::default(),
        }
    }
}

/// Asks Jira something, away from the screen.
pub(crate) fn ask<T: Send + 'static>(
    questions: Option<Arc<dyn Questions>>,
    question: impl FnOnce(&dyn Questions) -> Result<T, ApiError> + Send + 'static,
    cx: &App,
) -> gpui_kit::Task<Result<T, ApiError>> {
    cx.background_spawn(async move {
        let questions = questions.ok_or(ApiError::Offline)?;
        question(&*questions)
    })
}

/// Why Jira didn't answer, in its own words when it has them.
pub(crate) fn why(error: &ApiError) -> String {
    match error {
        ApiError::Refused { messages, .. } if !messages.is_empty() => messages.join(" "),
        error => error.to_string(),
    }
}

/// Who is signed in.
pub(crate) fn me(session: &Session) -> Person {
    Person {
        id: session.account.account_id.clone(),
        name: session.account.display_name.clone(),
        email: Some(session.credentials.email.clone()),
    }
}

/// A line below a list, about what isn't in it.
pub(crate) fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = text.into();
    div()
        .id("note")
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .px_3()
        .py_2()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(text)
        .into_any_element()
}

/// What the board has to know about an older edit that is sent or taken back now. It says nothing
/// about a newer rank.
fn older_change(edit: &Edit) -> Option<&Change> {
    let is_link = edit.change.other_end().is_some();
    Some(&edit.change).filter(|change| {
        is_link || matches!(change, Change::Status { .. } | Change::OnBoard { .. })
    })
}

impl Shell {
    /// Whether a menu or dialog lies above the screen.
    pub(crate) fn has_floating(&self) -> bool {
        self.editing.floating.is_some()
    }

    pub(crate) fn window_handle(&self) -> gpui_kit::AnyWindowHandle {
        self.window
    }

    /// The id that a work item has now. A new one gets another when Jira has it.
    pub(crate) fn id_now(&self, item: u64) -> u64 {
        self.editing.made.get(&item).map_or(item, |(id, _)| *id)
    }

    /// The key that goes with [`Shell::id_now`].
    pub(crate) fn key_now(&self, item: u64) -> String {
        let made = || Some(self.editing.made.get(&item)?.1.clone());
        let here = self.item_in_jira(item).or_else(|| self.item(item));
        here.map(|it| it.key).or_else(made).unwrap_or_default()
    }

    /// Jira has a new work item now, and gave it an id and a key.
    pub(crate) fn is_real(&mut self, was: u64, id: u64, key: String, cx: &mut Context<Self>) {
        self.editing.made.insert(was, (id, key.clone()));
        // The next start doesn't know the id from before.
        self.remember_window(cx);
        self.board_area
            .update(cx, |area, cx| area.is_real(was, id, &key, cx));
        self.panel
            .update(cx, |panel, cx| panel.is_real(was, id, cx));
        if let Some(all_work) = self.screens.hidden_all_work() {
            let table = all_work.read(cx).table().clone();
            table.update(cx, |table, cx| table.is_real(was, id, cx));
        }
        for list in self.screens.lists() {
            list.update(cx, |list, cx| list.is_real(was, id, cx));
        }
        for plan in self.screens.plans() {
            plan.update(cx, |plan, cx| plan.is_real(was, id, cx));
        }
        if let Some(calendar) = self.calendar(cx) {
            calendar.update(cx, |calendar, cx| calendar.is_real(was, id, cx));
        }
        if let Some(palette) = self.palette().cloned() {
            palette.update(cx, |palette, cx| palette.is_real(was, id, &key, cx));
        }
        self.read_edits(cx);
        let form = self.creating.clone();
        let act = move |window: &mut Window, cx: &mut App| {
            if let Some(form) = form {
                form.update(cx, |form, cx| form.is_real((was, id, &key), window, cx));
            }
            // A message can show the key.
            window.refresh();
        };
        self.in_window(act, cx);
        self.link_made_items(cx);
        cx.notify();
    }

    /// Saves a change, shows it and sends it. `false` when it couldn't be saved. Then a message
    /// says why.
    pub fn edit(&mut self, item: u64, change: Change, cx: &mut Context<Self>) -> bool {
        match self.save_edit(item, change, None, cx) {
            Ok(()) => true,
            Err(reason) => {
                self.say_not_saved(reason, cx);
                false
            }
        }
    }

    pub(crate) fn say_not_saved(&self, reason: String, cx: &mut Context<Self>) {
        let title = "This change isn't saved";
        self.notify(Notification::error(reason).title(title), cx);
    }

    /// The same for a change with the comment that was written with it.
    fn save_edit(
        &mut self,
        item: u64,
        change: Change,
        comment: Option<Change>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let item = self.id_now(item);
        if self.in_plan() {
            if comment.is_some() {
                return Err(NOT_IN_A_PLAN.into());
            }
            let after = Vec::new();
            return self.put_in_plan(
                vec![Step {
                    item,
                    change,
                    after,
                }],
                cx,
            );
        }
        let closes = drop::closes(&change);
        let newest = change.clone();
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store
                .add_move(item, change, comment, Utc::now())
                .map_err(|error| error.to_string()),
            None => Err("Jirst is closing".into()),
        };
        saved?;
        self.edited(item, Some(&newest), cx);
        if let Some(to) = closes {
            self.offer_parent(item, to, cx);
        }
        Ok(())
    }

    /// Shows what changed, and has sync look at the edits. `change` when a dropped card that still
    /// waits for Jira has to know about it.
    pub(crate) fn edited(&mut self, item: u64, change: Option<&Change>, cx: &mut Context<Self>) {
        self.read_edits(cx);
        // Also of one that waits to be deleted, and has to go from the board.
        let key = self.item_in_jira(item).map(|item| item.key);
        // One that was discarded has to go from the board.
        let key = key.or_else(|| edits::is_new(item).then(|| edits::new_key(item)));
        let mut keys: Vec<String> = key.into_iter().collect();
        let subtasks = self.subtask_keys(&keys);
        keys.extend(subtasks.iter().cloned());
        let changes = change.map(|change| (item, change));
        self.board_area
            .update(cx, |area, cx| area.show_all_changes(changes, keys, cx));
        for plan in self.screens.plans() {
            plan.update(cx, |plan, cx| plan.news(cx));
        }
        // A sub-task moves, goes and comes back with its parent.
        let open = self.panel.read(cx).item();
        let shown = open.filter(|it| self.is_one_of(*it, &subtasks));
        self.panel.update(cx, |panel, cx| {
            panel.show_changes(shown.unwrap_or(item), cx);
        });
        // The other end of a link shows it too.
        if let Some(other) = change.and_then(Change::other_end).map(|it| it.id) {
            let key = self.item(other).map(|item| item.key);
            self.board_area
                .update(cx, |area, cx| area.show_changes(other, key, None, cx));
            self.panel
                .update(cx, |panel, cx| panel.show_changes(other, cx));
        }
        if let Some(sync) = &self.sync {
            sync.send(Command::Send);
        }
    }

    /// The keys of the sub-tasks of these. They go along when a work item moves, is archived or is
    /// deleted, and come back with it.
    fn subtask_keys(&self, keys: &[String]) -> Vec<String> {
        let store = self.copy.store.borrow();
        let store = store.as_ref();
        let of = |key: &String| store.and_then(|it| it.subtask_keys(key).ok());
        keys.iter().filter_map(of).flatten().collect()
    }

    /// Whether a work item has one of these keys.
    fn is_one_of(&self, item: u64, keys: &[String]) -> bool {
        let store = self.copy.store.borrow();
        let key = store.as_ref().and_then(|it| it.key_of(item).ok()?);
        key.is_some_and(|key| keys.contains(&key))
    }

    /// Does what a transition does. One with a form asks for that first, and changes nothing
    /// until it is sent. `then` is the place the work item gets after it.
    pub fn move_to(
        &mut self,
        item: u64,
        transition: Transition,
        then: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // In a plan it isn't sent, so there is nothing to ask yet.
        if transition.has_form && !self.in_plan() {
            // One can be open for others, when Jira's answer about this one came late.
            self.ask_later(item, transition, then);
            return self.next_form(window, cx);
        }
        if let Some(change) = self.move_change(item, &transition, None)
            && self.edit(item, change, cx)
        {
            self.place(item, then, cx);
        }
    }

    fn place(&mut self, item: u64, place: Option<Place>, cx: &mut Context<Self>) {
        let area = self.board_area.read(cx);
        let changes = place.map(|place| area.rank_changes(&[item], place));
        for (item, change) in changes.into_iter().flatten() {
            self.edit(item, change, cx);
        }
    }

    /// `None` when the work item isn't here any more.
    fn move_change(
        &self,
        item: u64,
        transition: &Transition,
        form: Option<Value>,
    ) -> Option<Change> {
        let from = status::status_of(&self.item(item)?)?;
        let in_jira = self.status_in_jira(item)?;
        let (id, to) = (transition.id.clone(), transition.to.clone());
        // Going to the status it has already can still do something in the workflow.
        let stays = transition.looped || (to.id == from.id && to.id == in_jira.id);
        Some(match stays {
            true => Change::Action {
                transition: id,
                name: transition.name.clone(),
                form,
            },
            false => Change::Status {
                from,
                to,
                transition: id,
                form,
            },
        })
    }

    /// The status that Jira has, as far as we know. Someone else's change can be known before the
    /// work item itself is fetched again.
    fn status_in_jira(&self, item: u64) -> Option<StatusRef> {
        let item = self.id_now(item);
        if self.in_plan() {
            // What it goes back to there is what it has without the plan.
            let before = self.item_outside_plans(item).or_else(|| self.item(item));
            return status::status_of(&before?);
        }
        let theirs = self.editing.edits.iter().find_map(|edit| {
            let is_it = edit.item == item && matches!(edit.change, Change::Status { .. });
            match &edit.state {
                EditState::Conflict { theirs } if is_it => StatusRef::of(theirs),
                _ => None,
            }
        });
        theirs.or_else(|| status::status_of(&self.item_in_jira(item)?))
    }

    /// The moves of a work item that aren't done, the last one first.
    fn waiting_moves(&self, item: u64) -> Vec<Edit> {
        // A plan doesn't touch those.
        if self.in_plan() {
            return Vec::new();
        }
        let item = self.id_now(item);
        let moves = self.editing.edits.iter().rev().filter(|edit| {
            let is_refused = matches!(edit.state, EditState::Refused { .. });
            edit.item == item && !is_refused && matches!(edit.change, Change::Status { .. })
        });
        moves.cloned().collect()
    }

    /// Goes back to the status that Jira had: takes back the moves that Jira certainly doesn't
    /// have, and makes a move of its own when it can have one. `was` is what the person saw.
    fn take_back_move(
        &mut self,
        item: u64,
        was: &StatusRef,
        to: StatusRef,
        cx: &mut Context<Self>,
    ) {
        let moves = self.waiting_moves(item);
        let mut all_back = !moves.is_empty();
        for edit in &moves {
            all_back &= !edit.may_have_arrived && self.take_back(edit, cx);
        }
        let shown = self.item(item).as_ref().and_then(status::status_of);
        if moves.is_empty() && shown.as_ref().is_some_and(|it| it.id != was.id) {
            // Ours is done, and someone else went on from there.
            let text = "It has another status in Jira by now";
            return self.notify(Notification::info(text), cx);
        }
        if let Some(from) = shown.filter(|it| !all_back && it.id != to.id) {
            let transition = String::new();
            let form = None;
            let back = Change::Status {
                from,
                to,
                transition,
                form,
            };
            self.edit(item, back, cx);
        }
    }

    pub fn assign_to_me(&mut self, item: u64, cx: &mut Context<Self>) {
        self.assign(item, Some(self.me()), cx);
    }

    fn assign(&mut self, item: u64, to: Option<Person>, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let from = Person::of(&now.fields["assignee"]);
        let id = |person: &Option<Person>| person.as_ref().map(|it| it.id.clone());
        if id(&from) != id(&to) {
            self.edit(item, Change::Assignee { from, to }, cx);
        }
    }

    pub(crate) fn me(&self) -> Person {
        me(self.session())
    }

    /// As people see it, with its edits, and in a plan with the changes of that.
    pub(crate) fn item(&self, id: u64) -> Option<WorkItem> {
        let id = self.id_now(id);
        if let Some(opened) = self
            .copy
            .over
            .borrow()
            .as_ref()
            .and_then(|it| it.opened.as_ref())
        {
            let store = self.copy.store.borrow();
            return opened.item(store.as_ref()?, id).ok()?;
        }
        self.item_outside_plans(id)
    }

    fn item_outside_plans(&self, id: u64) -> Option<WorkItem> {
        let key = self.item_in_jira(id)?.key;
        let store = self.copy.store.borrow();
        store.as_ref()?.work_item(&key).ok()?
    }

    pub(crate) fn item_in_jira(&self, id: u64) -> Option<WorkItem> {
        let store = self.copy.store.borrow();
        store.as_ref()?.work_item_in_jira(self.id_now(id)).ok()?
    }

    /// Opens a work item in the panel, and selects it on the board when it is there.
    pub(crate) fn open_edited(
        &mut self,
        id: u64,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.id_now(id);
        if self.wants_tab() && self.item_in_jira(id).is_some() {
            return self.open_item(id, window, cx);
        }
        if self.open_card(id, window, cx) {
            return;
        }
        if self.item_in_jira(id).is_none() {
            let site = &self.session().credentials.site;
            return cx.open_url(&browse_url(site, key));
        }
        self.board_area
            .update(cx, |area, cx| area.show_item(id, cx));
        self.open_item(id, window, cx);
    }

    pub(crate) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        menu: Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing.at = Some(at);
        self.float(What::Card(menu), window, cx);
        self.editing.at = None;
    }

    /// Opens a menu at a place in the panel.
    pub fn choose_at(
        &mut self,
        at: Point<Pixels>,
        choose: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        item: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing.at = Some(at);
        choose(self, item, window, cx);
        self.editing.at = None;
    }

    /// Opens a menu in the place of the one that is open, or at the work item.
    pub(crate) fn float_menu(
        &mut self,
        menu: Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.float(What::Card(menu), window, cx);
    }

    pub(crate) fn open_menu_at(
        &mut self,
        at: Point<Pixels>,
        menu: Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing.at = Some(at);
        self.float(What::Card(menu), window, cx);
        self.editing.at = None;
    }

    /// The same above a button, for all of these work items.
    fn choose_above(
        &mut self,
        button: Bounds<Pixels>,
        choose: many::ActOnAll,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing.at = Some(button.origin - point(px(0.), px(4.)));
        self.editing.is_above = true;
        choose(self, items, window, cx);
        self.editing.at = None;
        self.editing.is_above = false;
    }

    /// For what has no window at hand, such as news from sync.
    pub(crate) fn in_window(
        &self,
        act: impl FnOnce(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| act(window, cx));
        });
    }

    pub(crate) fn notify(&self, notification: Notification, cx: &mut Context<Self>) {
        self.in_window(
            move |window, cx| window.push_notification(notification, cx),
            cx,
        );
    }

    /// Where to open something about a work item: at the pointer, or at the card or the panel that
    /// has the keyboard.
    fn spot(&self, window: &Window, cx: &App) -> Point<Pixels> {
        if let Some(at) = self.editing.at {
            return at;
        }
        if let Some(open) = &self.editing.floating {
            return open.at;
        }
        let panel = self.panel.read(cx);
        if window.last_input_was_keyboard() && panel.focus.contains_focused(window, cx) {
            return panel.spot();
        }
        if let Some(table) = self
            .work_table(cx)
            .filter(|_| window.last_input_was_keyboard())
            && let Some(at) = table.read(cx).spot(cx)
        {
            return at;
        }
        if let Some(list) = self
            .screens
            .notifications()
            .filter(|_| window.last_input_was_keyboard())
            && let Some(row) = list.read(cx).spot()
        {
            return row.origin + point(px(40.), px(32.));
        }
        if window.last_input_was_keyboard()
            && let Some(plan) = self.screens.plan()
            && let Some(at) = plan.read(cx).spot(cx)
        {
            return at;
        }
        let card = self.board_area.read(cx).selected_bounds();
        match card.filter(|_| window.last_input_was_keyboard()) {
            Some(card) => card.origin + point(px(8.), px(24.)),
            None => window.mouse_position(),
        }
    }

    fn float(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.spot(window, cx);
        // What a menu opens comes in its place.
        let was_above = self.editing.floating.as_ref().is_some_and(|it| it.is_above);
        let is_above = self.editing.is_above || (was_above && self.editing.at.is_none());
        // What was open is replaced, so the keyboard goes back to where it was before that.
        let back = match self.editing.floating.take() {
            Some(open) => open.back,
            None => window.focused(cx),
        };
        what.focus(window, cx);
        let closing = match &what {
            What::Card(menu) => {
                let close = |this: &mut Shell,
                             menu: &Entity<PopupMenu>,
                             _: &DismissEvent,
                             window: &mut Window,
                             cx: &mut Context<Shell>| {
                    let open = this.editing.floating.as_ref();
                    // It can have opened something else already.
                    if open.is_none_or(|open| !matches!(&open.what, What::Card(it) if it == menu)) {
                        return;
                    }
                    // A dialog that it opened keeps the keyboard.
                    let focus = menu.focus_handle(cx);
                    if window.focused(cx).is_none() || focus.contains_focused(window, cx) {
                        return this.close_floating(window, cx);
                    }
                    this.editing.floating = None;
                    cx.notify();
                };
                Some(cx.subscribe_in(menu, window, close))
            }
            _ => None,
        };
        self.editing.floating = Some(Floating {
            what,
            at,
            is_above,
            back,
            _closing: closing,
        });
        cx.notify();
    }

    /// Closes what floats, and gives the keyboard back.
    pub(crate) fn close_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.editing.floating.take() else {
            return;
        };
        if let Some(back) = open.back {
            back.focus(window, cx);
        }
        self.board_area.update(cx, |area, cx| area.menu_closed(cx));
        cx.notify();
    }

    pub(crate) fn float_cover(
        &mut self,
        picker: Entity<CoverPicker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.float(What::Cover(picker), window, cx);
    }

    /// What someone can do with a card, or with everything that is selected when it is one of those.
    pub fn open_card_menu(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.several(cx);
        // The panel is about one work item.
        let in_panel = self.panel.read(cx).focus.contains_focused(window, cx);
        if selected.len() > 1 && selected.contains(&item) && self.editing.at.is_none() && !in_panel
        {
            return self.open_menu_of_several(selected, window, cx);
        }
        let Some(key) = self.item(item).map(|item| item.key) else {
            return;
        };
        let actions = self.actions(item, cx).into_iter().map(|action| {
            let run = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                (action.run)(shell, item, window, cx)
            };
            (action, Rc::new(run) as Act)
        });
        let own = self.calendar(cx).map(|it| it.read(cx).actions(item, cx));
        let actions = own.into_iter().flatten().chain(actions).collect();
        let needs_you = self.marks().contains_key(&item);
        self.open_actions(
            format!("Actions for {}", shown_key(&key)),
            vec![item],
            actions,
            needs_you,
            window,
            cx,
        );
    }

    fn open_menu_of_several(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("Actions for {}", many::work_items(items.len()));
        let marks = self.marks();
        let needs_you = items.iter().any(|item| marks.contains_key(item));
        let actions = self.actions_of_several(&items, cx);
        let actions = actions.into_iter().filter_map(|action| {
            let (act, items) = (action.several?, items.clone());
            let run = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                act(shell, items.clone(), window, cx)
            };
            Some((action, Rc::new(run) as Act))
        });
        let actions = actions.collect();
        self.open_actions(label, items, actions, needs_you, window, cx);
    }

    fn open_actions(
        &mut self,
        label: String,
        items: Vec<u64>,
        actions: Vec<(Entry, Act)>,
        needs_you: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        let has_shortcuts = self.has_shortcuts;
        let lists = self.lists_to_move_to(&items, cx);
        let in_panel = self.panel.read(cx).focus.contains_focused(window, cx);
        let is_backlog = self.board_area.read(cx).page().is_some() && !in_panel;
        let on_timeline = self.chart(cx).is_some() && !in_panel;
        // What a timeline has more, for one work item.
        let one = (items.len() == 1).then(|| items[0]);
        let chart = self.chart(cx).zip(one);
        let of_time = chart.and_then(|(chart, item)| chart.read(cx).menu_of(item, &chart, cx));
        // Of the one that the menu is about.
        let votes = match items[..] {
            [item] => self.item(item).and_then(|it| votes_text(&it)),
            _ => None,
        };
        // It only scrolls when the window is too low for all of them.
        let room = window.viewport_size().height - px(24.);
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            let entry = |name: &'static str, beside: Option<Beside>, act: Act| {
                let shell = shell.clone();
                let line = |label: String, beside: Beside| {
                    PopupMenuItem::element(move |_, cx| {
                        let line = h_flex().w_full().justify_between().gap_4().child(name);
                        line.child(match &beside {
                            Beside::Keys(keys) => {
                                Kbd::label(shortcuts::spoken(keys)).into_any_element()
                            }
                            Beside::Text(text) => {
                                let text = div().text_xs().child(text.clone());
                                text.text_color(cx.roles().text_muted).into_any_element()
                            }
                        })
                    })
                    .accessibility_label(label)
                };
                let line = match beside {
                    None => PopupMenuItem::new(name),
                    Some(Beside::Text(text)) => line(format!("{name}, {text}"), Beside::Text(text)),
                    Some(keys) => line(name.into(), keys),
                };
                line.on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        // A dialog gives the keyboard back to what has it now.
                        let open = shell.editing.floating.as_ref();
                        if let Some(back) = open.and_then(|open| open.back.clone()) {
                            back.focus(window, cx);
                        }
                        act(shell, window, cx);
                    });
                })
            };
            let pending: Act = Rc::new(|shell, window, cx| shell.show_pending(window, cx));
            let mut menu = menu
                .accessibility_label(label)
                .min_w(px(200.))
                .max_h(room)
                .when(needs_you, |menu| {
                    menu.item(entry("Show pending edit", None, pending))
                        .separator()
                });
            let mut before = None;
            let is_vote = |name: &str| [ADD_VOTE, REMOVE_VOTE].contains(&name);
            let can_vote = actions.iter().any(|it| is_vote(it.0.name));
            for (action, act) in actions {
                let is_next = before
                    .replace(action.group)
                    .is_some_and(|it| it != action.group);
                // There those keys show the epics, months, quarters and weeks.
                let is_taken = (is_backlog && action.name == EDIT_DESCRIPTION)
                    || (on_timeline
                        && matches!(action.name, COMMENT | LOG_TIME | WATCH | STOP_WATCHING));
                let keys = action.key.filter(|_| !is_taken).map(|key| key());
                let keys = keys.and_then(|key| shortcuts::keys_of(&*key, has_shortcuts));
                let menu_so_far = menu.when(is_next, |menu| menu.separator());
                let has_count = match can_vote {
                    true => is_vote(action.name),
                    false => action.name == SHOW_VOTERS,
                };
                let votes = votes.clone().filter(|_| has_count).map(Beside::Text);
                let beside = keys.map(Beside::Keys).or(votes);
                menu = menu_so_far.item(entry(action.name, beside, act));
            }
            if let Some(more) = of_time {
                menu = more.add_to(menu.separator(), window, cx);
            }
            if lists.is_empty() {
                return menu;
            }
            let shell = shell.clone();
            menu.separator()
                .submenu("Move to", window, cx, move |menu, _, _| {
                    backlog::move_menu(menu, &shell, &items, &lists)
                })
        });
        self.float(What::Card(menu), window, cx);
    }

    pub(crate) fn floating(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.editing.floating.as_ref()?;
        if let What::Palette(palette) = &open.what {
            let layer = div().absolute().inset_0().occlude().child(palette.clone());
            return Some(
                deferred(layer)
                    .with_priority(POPUP_PRIORITY)
                    .into_any_element(),
            );
        }
        let mut corner = match open.is_above {
            true => Anchor::BottomLeft,
            false => Anchor::TopLeft,
        };
        let mut at = open.at;
        let wide = |menu: AnyElement| div().w(LIST).child(menu).into_any_element();
        let (label, content) = match &open.what {
            // It has a surface of its own.
            What::Card(menu) => ("", menu.clone().into_any_element()),
            What::Palette(palette) => ("", palette.clone().into_any_element()),
            What::Cover(picker) => ("Select cover", picker.clone().into_any_element()),
            What::Status(list) => ("Change status", wide(status::menu(list, None, cx))),
            What::Involved(involved) => (
                involved.read(cx).label(),
                wide(involved.clone().into_any_element()),
            ),
            What::Pages(list) => {
                let list = div().w(px(360.)).child(page::menu(list, cx));
                ("Link Confluence page", list.into_any_element())
            }
            What::Assignee(list) => (
                list.read(cx).delegate().label(),
                wide(assignee::menu(list, None, open.is_above, cx)),
            ),
            What::Items {
                list,
                label,
                remove,
            } => {
                let (list, remove) = (list.clone(), *remove);
                (
                    *label,
                    div()
                        .w(px(360.))
                        .child(link::menu(&list, remove, cx))
                        .into_any_element(),
                )
            }
            What::Pending(_) => {
                corner = Anchor::BottomLeft;
                at = self.editing.pending_button.get().origin - point(px(0.), px(4.));
                ("Pending edits", self.pending_list(window, cx))
            }
        };
        let content = match &open.what {
            What::Card(_) => content,
            what => {
                let button = match what {
                    What::Pending(_) => Some(self.editing.pending_button.clone()),
                    What::Involved(it) if it.read(cx).is_watching() => {
                        Some(self.panel.read(cx).watchers_at.clone())
                    }
                    _ => None,
                };
                v_flex()
                    .id("floating")
                    .role(Role::Dialog)
                    .aria_label(label)
                    .test_support()
                    .key_context("PopoverContent")
                    .occlude()
                    .tab_group()
                    .popover_style(cx)
                    .map(|it| match what {
                        What::Pending(handle) => it.track_focus(handle),
                        _ => it,
                    })
                    .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                        cx.stop_propagation();
                        this.close_floating(window, cx)
                    }))
                    .on_mouse_down_out(cx.listener(
                        move |this, press: &gpui_kit::MouseDownEvent, window, cx| {
                            // That button closes the list itself.
                            let at = button.as_ref().map(|it| it.get());
                            if !at.is_some_and(|it| it.contains(&press.position)) {
                                this.close_floating(window, cx);
                            }
                        },
                    ))
                    .child(content)
                    .into_any_element()
            }
        };
        let place = anchored()
            .anchor(corner)
            .position(at)
            .snap_to_window_with_margin(px(8.))
            .child(content);
        let floating = deferred(place).with_priority(POPUP_PRIORITY);
        Some(floating.into_any_element())
    }

    /// Opens the command palette, or closes it.
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette().is_some() {
            return self.close_floating(window, cx);
        }
        let palette = Palette::new(self, window, cx);
        self.float(What::Palette(palette), window, cx);
    }

    pub(crate) fn palette(&self) -> Option<&Entity<Palette>> {
        match &self.editing.floating.as_ref()?.what {
            What::Palette(palette) => Some(palette),
            _ => None,
        }
    }

    /// Per work item that has an edit someone has to look at, what is wrong.
    fn marks(&self) -> HashMap<u64, SharedString> {
        let edits = self.editing.edits.iter();
        let marks = edits.filter_map(|edit| Some((edit.item, pending::trouble(edit)?.into())));
        marks.collect()
    }
}
