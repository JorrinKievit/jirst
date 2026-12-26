//! Changing a dashboard: its gadgets move, and get another title, colour or setup. Every change goes
//! to Jira by itself. It shows at once, and goes away again when Jira refuses.

use std::{collections::HashMap, rc::Rc, time::Instant};

use async_channel::Receiver;
use gpui_kit::{
    AnyElement, App, Bounds, Context, CursorStyle, Entity, Focusable as _, FontWeight, IntoElement,
    Pixels, Point, Render, Role, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{PopupMenu, PopupMenuItem},
        notification::Notification,
        scroll::ScrollableElement,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::{Gadget, GadgetColour, GadgetKind, KINDS, Kind, Setup, SetupFrom, SetupState},
    site_changes::SiteChange,
};

use super::{
    gadget::colour,
    gadgets::setup,
    page::{DashboardPage, ONE_COLUMN_EDITING},
    share::can_edit,
};
use crate::{
    board::{FASTEST, pull},
    releases::{
        OFFLINE,
        dialog::{Form, Values},
    },
    shell::Shell,
    theme::{ActiveRoles, lifted_shadow},
    ui::search_icon,
};

/// The list of gadgets to add.
pub const PANEL: Pixels = px(320.);
/// From this width, the list is open when someone starts editing.
const ROOMY: Pixels = px(900.);

/// A row and a column, as Jira has them.
pub type At = (u16, u16);

const COLOURS: [GadgetColour; 8] = [
    GadgetColour::Blue,
    GadgetColour::Red,
    GadgetColour::Yellow,
    GadgetColour::Green,
    GadgetColour::Cyan,
    GadgetColour::Purple,
    GadgetColour::Gray,
    GadgetColour::White,
];

/// Puts something in a place, as Jira does: what is there and below it moves down, and where it was
/// closes. A row below the end is the end.
pub fn put<T: PartialEq>(all: &mut Vec<(T, At)>, one: T, (row, column): At) {
    all.retain(|(it, _)| *it != one);
    close_up(all);
    let there = all.iter().filter(|(_, at)| at.1 == column).count();
    let row = row.min(there as u16);
    for (_, at) in all.iter_mut() {
        if at.1 == column && at.0 >= row {
            at.0 += 1;
        }
    }
    all.push((one, (row, column)));
}

/// Leaves no empty rows in a column.
fn close_up<T>(all: &mut [(T, At)]) {
    all.sort_by_key(|(_, at)| *at);
    let mut next = HashMap::new();
    for (_, (row, column)) in all.iter_mut() {
        let free: &mut u16 = next.entry(*column).or_default();
        *row = *free;
        *free += 1;
    }
}

/// A change that Jira hasn't answered yet.
#[derive(Clone, PartialEq)]
pub enum Pending {
    Move(u64, At),
    Look(u64, String, GadgetColour),
    Remove(u64),
    /// A gadget comes here.
    Add(At),
}

/// What the dashboard looks like once Jira has all of these.
pub fn apply(pending: &[(u64, Pending)], all: &mut Vec<Gadget>) {
    for (_, change) in pending {
        match change {
            Pending::Remove(id) => all.retain(|it| it.id != *id),
            Pending::Look(id, title, colour) => {
                if let Some(it) = all.iter_mut().find(|it| it.id == *id) {
                    (it.title, it.colour) = (Some(title.clone()), *colour);
                }
            }
            _ => {}
        }
        let mut places: Vec<_> = all.iter().map(|it| (it.id, (it.row, it.column))).collect();
        match change {
            Pending::Move(id, to) if all.iter().any(|it| it.id == *id) => {
                put(&mut places, *id, *to);
            }
            _ => close_up(&mut places),
        }
        for it in all.iter_mut() {
            if let Some((_, at)) = places.iter().find(|(id, _)| *id == it.id) {
                (it.row, it.column) = *at;
            }
        }
    }
    all.sort_by_key(|it| (it.row, it.column));
}

/// What comes after Jira said yes.
pub enum Then {
    Nothing,
    /// Someone chooses what the new gadget shows.
    SetUp,
    /// The new gadget becomes like the one that it is a copy of.
    Copy {
        setup: Option<Box<Setup>>,
        title: String,
        colour: GadgetColour,
    },
}

pub struct Job {
    number: u64,
    /// For the message when it doesn't work.
    title: String,
    change: SiteChange,
    then: Then,
    /// Until it is answered.
    unsent: Option<Rc<()>>,
}

/// Sends the changes one after the other, also when nobody looks at the dashboard any more.
pub fn send_all(
    jobs: Receiver<Job>,
    dashboard: String,
    shell: WeakEntity<Shell>,
    window: &mut Window,
    cx: &mut Context<DashboardPage>,
) {
    let sending = cx.spawn_in(window, async move |page, cx| {
        while let Ok(job) = jobs.recv().await {
            let Job {
                number,
                title,
                change,
                then,
                unsent: _unsent,
            } = job;
            let is_wanted = page.read_with(cx, |page, _| {
                page.pending.iter().any(|(it, _)| *it == number)
            });
            if !is_wanted.unwrap_or(true) {
                continue;
            }
            let send = |change: SiteChange, cx: &mut gpui_kit::AsyncWindowContext| {
                shell.update(cx, |shell, cx| {
                    shell.make_on_site(title.clone(), change, cx)
                })
            };
            let Ok(sending) = send(change, cx) else {
                return;
            };
            let made = sending.await;
            let is_done = made.is_some();
            let made: Option<u64> = made.flatten().and_then(|id| id.parse().ok());
            let mut opens = None;
            match (then, made) {
                (Then::SetUp, made) => opens = made,
                (
                    Then::Copy {
                        setup,
                        title,
                        colour,
                    },
                    Some(gadget),
                ) => {
                    let dashboard = || dashboard.clone();
                    let setup = setup.map(|setup| SiteChange::SetUpGadget {
                        dashboard: dashboard(),
                        gadget,
                        setup: *setup,
                    });
                    let look = SiteChange::EditGadget {
                        dashboard: dashboard(),
                        gadget,
                        title,
                        colour: Some(colour),
                    };
                    // It is on the dashboard, so nothing has to keep its place any more.
                    let _ = page.update_in(cx, |page, window, cx| page.came(number, window, cx));
                    for change in setup.into_iter().chain([look]) {
                        let Ok(sending) = send(change, cx) else {
                            return;
                        };
                        sending.await;
                    }
                }
                _ => {}
            }
            let _ = page.update_in(cx, |page, window, cx| {
                page.answered(number, is_done, opens, window, cx);
            });
        }
    });
    sending.detach();
}

#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Gadget(u64),
    /// A new one.
    Kind(&'static GadgetKind),
}

/// What is in the hand.
#[derive(Clone)]
pub struct Held {
    pub what: What,
    pub name: SharedString,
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
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(roles.text)
            .max_w(px(240.))
            .truncate()
            .child(self.name.clone())
    }
}

pub struct Hand {
    pub what: What,
    /// Where it goes when someone lets go now.
    pub over: Option<At>,
    /// Escape puts it back.
    _keys: Subscription,
}

pub struct Editing {
    search: Entity<InputState>,
    pub shows_list: bool,
    /// A column doesn't go while someone may still want to put something in it.
    pub columns: usize,
    pub hand: Option<Hand>,
    is_scrolling: bool,
    scrolled: Option<Instant>,
    _typing: Subscription,
}

/// Where a gadget is drawn, on its way to its place.
#[derive(Clone, Copy)]
struct Glide {
    from: Point<Pixels>,
    to: Point<Pixels>,
    since: Instant,
}

#[derive(Default)]
pub struct Glides(HashMap<u64, Glide>);

impl Glides {
    /// Where to draw it now, and whether it is still moving. It turns around from where it is.
    pub fn at(
        &mut self,
        id: u64,
        to: Point<Pixels>,
        glides: bool,
        cx: &App,
    ) -> (Point<Pixels>, bool) {
        let time = cx.theme().motion_tokens().duration_normal.as_secs_f32();
        let now = Instant::now();
        let place = |it: &Glide| {
            let part = (now - it.since).as_secs_f32() / time.max(0.001);
            let left = (1. - part.min(1.)).powi(3);
            (it.to + (it.from - it.to) * left, part < 1.)
        };
        let still = Glide {
            from: to,
            to,
            since: now,
        };
        let one = self.0.entry(id).or_insert(still);
        if one.to != to {
            *one = match glides && !cx.reduce_motion() {
                true => Glide {
                    from: place(one).0,
                    ..still
                },
                false => still,
            };
        }
        if one.from == one.to {
            return (to, false);
        }
        place(one)
    }
}

impl DashboardPage {
    /// Whether a change can go to Jira now.
    pub fn can_change(&self, cx: &App) -> bool {
        self.editing.is_some() && !self.area.read(cx).is_offline()
    }

    /// Whether something can get a place now. While Jira adds a gadget, a row on the screen isn't
    /// that row in Jira yet.
    pub fn can_place(&self, cx: &App) -> bool {
        let is_add = |(_, it): &(u64, Pending)| matches!(it, Pending::Add(_));
        self.can_change(cx) && !self.pending.iter().any(is_add)
    }

    /// Dragging needs the columns side by side.
    pub fn can_drag(&self, cx: &App) -> bool {
        self.can_place(cx) && self.columns(cx) > 1
    }

    pub fn may_edit(&self) -> bool {
        self.about.as_ref().is_some_and(can_edit)
    }

    pub fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_edit() || self.editing.is_some() {
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search gadgets"));
        let typing = cx.subscribe(&search, |_, _, event, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        self.editing = Some(Editing {
            search,
            shows_list: self.width.get() >= ROOMY,
            columns: 2,
            hand: None,
            is_scrolling: false,
            scrolled: None,
            _typing: typing,
        });
        self.tell_frames(cx);
        self.focus_list(window, cx);
    }

    /// The search field of the list, or the button that opens it.
    fn focus_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.editing.as_ref().filter(|it| it.shows_list);
        let focus = match search {
            Some(editing) => editing.search.focus_handle(cx),
            None => self.add_button.clone(),
        };
        focus.focus(window, cx);
    }

    /// Someone presses "Done".
    pub fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for frame in self.frames() {
            let Some(title) = frame.update(cx, |frame, cx| frame.typed_title(cx)) else {
                continue;
            };
            if !self.can_change(cx) {
                // The title stays there until it can be saved.
                let note = Notification::warning("It is saved when there is a connection again.")
                    .title("The new title isn't saved yet");
                let _ = self.shell.update(cx, |shell, cx| shell.notify(note, cx));
                return;
            }
            let id = frame.read(cx).gadget.id;
            self.change_look(id, Some(title), None, window, cx);
        }
        self.stop_editing(window, cx);
        self.edit_button.focus(window, cx);
    }

    pub fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_hand = self.editing.take().is_some_and(|it| it.hand.is_some());
        if has_hand {
            cx.stop_active_drag(window);
        }
        self.tell_frames(cx);
    }

    /// What frames draw depends on this.
    pub fn tell_frames(&self, cx: &mut Context<Self>) {
        let (is_editing, can_drag) = (self.editing.is_some(), self.can_drag(cx));
        for frame in self.frames() {
            frame.update(cx, |frame, cx| frame.set_editing(is_editing, can_drag, cx));
        }
        cx.notify();
    }

    fn send(
        &mut self,
        pending: Pending,
        (title, change): (String, SiteChange),
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_job += 1;
        let number = self.last_job;
        self.pending.push((number, pending));
        let job = Job {
            number,
            title,
            change,
            then,
            unsent: self.shell.upgrade().map(|it| it.read(cx).unsent.clone()),
        };
        // It is open for as long as this page is there.
        let _ = self.jobs.try_send(job);
        self.read(window, cx);
    }

    /// The gadget that this job adds is there.
    fn came(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.read(window, cx);
        self.pending.retain(|(it, _)| *it != number);
        self.read(window, cx);
    }

    fn answered(
        &mut self,
        number: u64,
        is_done: bool,
        opens: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Before it is forgotten, so what comes in counts as our own change.
        self.read(window, cx);
        let at = self.pending.iter().position(|(it, _)| *it == number);
        let answered = at.map(|at| self.pending.remove(at).1);
        if !is_done && !matches!(answered, None | Some(Pending::Look(..))) {
            // The moves after it started from a dashboard that never was.
            self.pending
                .retain(|(_, it)| !matches!(it, Pending::Move(..)));
        }
        self.read(window, cx);
        self.fill(None, cx);
        let is_here = self
            .shell
            .upgrade()
            .is_some_and(|it| it.read(cx).screens.dashboard() == Some(&*self.id));
        if let Some(id) = opens.filter(|_| is_here)
            && let Some(frame) = self.frame(id, cx)
        {
            self.reveal(id, cx);
            if let Kind::Known(kind) = &frame.read(cx).gadget.kind
                && !kind.asks.is_empty()
            {
                self.set_up(id, window, cx);
            }
        }
    }

    pub fn gadget(&self, id: u64, cx: &App) -> Option<Gadget> {
        Some(self.frame(id, cx)?.read(cx).gadget.clone())
    }

    pub fn move_to(&mut self, id: u64, to: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gadget) = self.gadget(id, cx).filter(|_| self.can_place(cx)) else {
            return;
        };
        if (gadget.row, gadget.column) == to {
            return;
        }
        let title = self.title_of(id, cx);
        let change = SiteChange::MoveGadget {
            dashboard: self.id.clone(),
            gadget: id,
            to,
        };
        let what = (format!("Move {title}"), change);
        self.send(Pending::Move(id, to), what, Then::Nothing, window, cx);
    }

    fn title_of(&self, id: u64, cx: &App) -> String {
        let frame = self.frame(id, cx);
        frame.map_or(String::new(), |it| it.read(cx).title().to_string())
    }

    /// Another title or colour.
    pub fn change_look(
        &mut self,
        id: u64,
        title: Option<String>,
        colour: Option<GadgetColour>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gadget) = self.gadget(id, cx).filter(|_| self.can_change(cx)) else {
            return;
        };
        let was = self.title_of(id, cx);
        let title = title
            .map(|it| it.trim().to_string())
            .filter(|it| !it.is_empty())
            .unwrap_or(was.clone());
        let colour = colour.filter(|it| *it != gadget.colour);
        if title == was && colour.is_none() {
            return;
        }
        let change = SiteChange::EditGadget {
            dashboard: self.id.clone(),
            gadget: id,
            // Only what someone changed, because a colleague can have changed the other one.
            title: match title == was {
                true => String::new(),
                false => title.clone(),
            },
            colour,
        };
        let what = (format!("Change {was}"), change);
        self.send(
            Pending::Look(id, title, colour.unwrap_or(gadget.colour)),
            what,
            Then::Nothing,
            window,
            cx,
        );
    }

    fn copy(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gadget) = self.gadget(id, cx).filter(|_| self.can_place(cx)) else {
            return;
        };
        let Kind::Known(kind) = gadget.kind else {
            return;
        };
        let title = self.title_of(id, cx);
        let setup = match gadget.setup {
            // What someone chose for themselves isn't for everyone.
            SetupState::Ready {
                from: SetupFrom::Nothing | SetupFrom::Mine,
                ..
            }
            | SetupState::Asks { .. } => None,
            SetupState::Ready { setup, .. } => Some(Box::new(setup)),
        };
        let then = Then::Copy {
            setup,
            title: title.clone(),
            colour: gadget.colour,
        };
        let what = (format!("Duplicate {title}"), self.adding(kind, (0, 0)));
        self.send(Pending::Add((0, 0)), what, then, window, cx);
        self.scroll.set_offset(Point::default());
    }

    fn adding(&self, kind: &GadgetKind, at: At) -> SiteChange {
        SiteChange::AddGadget {
            dashboard: self.id.clone(),
            kind: kind.id.into(),
            at,
        }
    }

    pub fn add(&mut self, kind: &GadgetKind, at: At, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_place(cx) {
            let what = (format!("Add {}", kind.name), self.adding(kind, at));
            self.send(Pending::Add(at), what, Then::SetUp, window, cx);
            if at == (0, 0) {
                // Where it comes.
                self.scroll.set_offset(Point::default());
            }
        }
    }

    pub fn remove(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gadget) = self.gadget(id, cx).filter(|_| self.can_change(cx)) else {
            return;
        };
        let title = self.title_of(id, cx);
        let change = SiteChange::RemoveGadget {
            dashboard: self.id.clone(),
            gadget: id,
        };
        // The keyboard goes to the one after it, or before it.
        let frames = self.frames();
        let at = frames.iter().position(|it| it.read(cx).gadget.id == id);
        let next = at.and_then(|at| {
            let before = || frames.get(at.checked_sub(1)?);
            frames.get(at + 1).or_else(before)
        });
        let next = next.map_or(self.add_button.clone(), |it| it.read(cx).focus.clone());
        if !has_setup(&gadget) {
            next.focus(window, cx);
            let what = (format!("Remove {title}"), change);
            return self.send(Pending::Remove(id), what, Then::Nothing, window, cx);
        }
        let form = Form {
            title: format!("Remove {title}"),
            button: "Remove",
            is_danger: true,
            about: Some("What it is set up to show goes too. This can't be undone.".into()),
            rows: Vec::new(),
        };
        let make = move |_: &Values| change.clone();
        let _ = self.shell.update(cx, |shell, cx| {
            let done = move |_: &mut Shell,
                             _,
                             _: &Values,
                             window: &mut Window,
                             cx: &mut Context<Shell>| {
                // After the dialog gave the keyboard back.
                let next = next.clone();
                window.defer(cx, move |window, cx| next.focus(window, cx));
            };
            shell.ask("", form, make, done, window, cx);
        });
    }

    /// Goes back to the setup that everyone has.
    pub fn use_shared(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_mine(id, None, window, cx);
    }

    /// Keeps a setup on this computer only.
    pub fn keep_mine(
        &mut self,
        id: u64,
        setup: Option<&Setup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.set_my_setup(id, setup),
            None => return,
        };
        if let Err(error) = kept {
            let note = Notification::error(error.to_string()).title("Jirst can't keep this");
            let _ = self.shell.update(cx, |shell, cx| shell.notify(note, cx));
            return;
        }
        // It can be about a board that isn't here yet.
        let _ = self
            .shell
            .update(cx, |shell, _| shell.fetch_dashboard(&self.id));
        self.read(window, cx);
        self.fill(None, cx);
    }

    pub fn set_up(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        setup::open(self, id, window, cx);
    }

    /// Someone takes a gadget in the hand.
    pub fn pick_up(&mut self, what: What, cx: &mut Context<Self>) {
        let keys = cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
            }
        });
        if let Some(editing) = &mut self.editing {
            editing.hand = Some(Hand {
                what,
                over: None,
                _keys: keys,
            });
            cx.notify();
        }
    }

    pub fn drag_over(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let what = self.hand().map(|it| it.what);
        let over = what.and_then(|what| self.target(what, at, cx));
        if let Some(hand) = self.editing.as_mut().and_then(|it| it.hand.as_mut())
            && hand.over != over
        {
            hand.over = over;
            cx.notify();
        }
    }

    pub fn hand(&self) -> Option<&Hand> {
        self.editing.as_ref()?.hand.as_ref()
    }

    pub fn drop_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag_over(window.mouse_position(), cx);
        let hand = self.editing.as_mut().and_then(|it| it.hand.take());
        cx.notify();
        let Some((what, to)) = hand.and_then(|it| Some((it.what, it.over?))) else {
            return;
        };
        match what {
            What::Gadget(id) => self.move_to(id, to, window, cx),
            What::Kind(kind) => self.add(kind, to, window, cx),
        }
    }

    /// Follows what happened to the thing in the hand, just before drawing.
    pub fn follow_hand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hand().is_none() {
            return;
        }
        if !cx.has_active_drag() {
            // Let go somewhere else, or put back with Escape.
            if let Some(editing) = &mut self.editing {
                editing.hand = None;
            }
            return;
        }
        if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
            cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        }
        self.scroll_at_edges(window, cx);
    }

    /// Someone else changed the places, so where this would go means something else now.
    pub fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hand = self.editing.as_mut().and_then(|it| it.hand.take());
        if hand.is_none() {
            return;
        }
        cx.stop_active_drag(window);
        let note = Notification::warning("Nothing was moved. You can drag it again.")
            .title("Someone changed this dashboard");
        let _ = self.shell.update(cx, |shell, cx| shell.notify(note, cx));
    }

    fn scroll_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (at, view) = (window.mouse_position(), self.scroll.bounds());
        let pull = match view.contains(&at) {
            true => pull(at.y, view.top(), view.bottom()),
            false => 0.,
        };
        let (was, most) = (self.scroll.offset(), self.scroll.max_offset().y);
        let to = move |by: Pixels| (was.y - by).clamp(-most, px(0.));
        let Some(editing) = &mut self.editing else {
            return;
        };
        if to(px(pull)) == was.y {
            editing.scrolled = None;
            return;
        }
        // The pointer can move several times in a frame.
        if std::mem::replace(&mut editing.is_scrolling, true) {
            return;
        }
        cx.on_next_frame(window, move |this, window, cx| {
            let Some(editing) = &mut this.editing else {
                return;
            };
            editing.is_scrolling = false;
            let now = Instant::now();
            let since = editing.scrolled.replace(now);
            let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
            // After a hiccup it doesn't jump.
            let step = px(pull * FASTEST * since.clamp(0.004, 0.032));
            this.scroll.set_offset(point(was.x, to(step)));
            // Another gadget is under the pointer now.
            this.drag_over(window.mouse_position(), cx);
            cx.notify();
        });
    }

    /// The gadgets that can be added.
    pub fn list_of_kinds(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editing = self.editing.as_ref().filter(|it| it.shows_list)?;
        let roles = cx.roles();
        let words = editing.search.read(cx).value().trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let kinds = KINDS.iter().filter(|it| has(it.name) || has(it.about));
        let (can_change, can_drag) = (self.can_change(cx), self.can_drag(cx));
        let can_place = self.can_place(cx);
        let row = |kind: &'static GadgetKind, cx: &mut Context<Self>| {
            let add = Button::new(SharedString::from(format!("add-{}", kind.id)))
                .small()
                .label("Add")
                .accessibility_label(format!("Add {}", kind.name))
                .disabled(!can_place)
                .when(!can_change, |it| it.tooltip(OFFLINE))
                .on_click(cx.listener(|this, _, window, cx| this.add(kind, (0, 0), window, cx)));
            let held = Held {
                what: What::Kind(kind),
                name: kind.name.into(),
            };
            let page = cx.weak_entity();
            h_flex()
                .id(SharedString::from(format!("kind-{}", kind.id)))
                .role(Role::ListItem)
                .aria_label(format!("{}. {}", kind.name, kind.about))
                .test_support()
                .items_start()
                .px_4()
                .py_2()
                .gap_3()
                .when(can_drag, |row| {
                    row.cursor(CursorStyle::OpenHand)
                        .on_drag(held, move |held, _, _, cx| {
                            let what = held.what;
                            let _ = page.update(cx, |page, cx| page.pick_up(what, cx));
                            cx.new(|_| held.clone())
                        })
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(kind.name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.roles().text_muted)
                                .child(kind.about),
                        ),
                )
                .child(add)
        };
        let rows: Vec<_> = kinds.map(|kind| row(kind, cx).into_any_element()).collect();
        let nothing = rows.is_empty().then(|| {
            div()
                .id("no-kinds")
                .role(Role::Status)
                .aria_label("No gadgets match")
                .test_support()
                .px_4()
                .text_sm()
                .text_color(roles.text_muted)
                .child("No gadgets match")
        });
        let close = Button::new("close-gadget-list")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close the list of gadgets")
            .on_click(cx.listener(|this, _, window, cx| {
                this.flip_list(cx);
                this.focus_list(window, cx);
            }));
        // In one column nothing can be dragged.
        let is_in_the_way = self.columns(cx) == 1 && self.width.get() >= ONE_COLUMN_EDITING;
        let hint = is_in_the_way.then(|| {
            div()
                .flex_shrink_0()
                .px_4()
                .pb_2()
                .text_xs()
                .text_color(roles.text_muted)
                .child("Close this list to drag gadgets")
        });
        let head = h_flex()
            .flex_shrink_0()
            .px_4()
            .pt_4()
            .pb_2()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Add a gadget"),
            )
            .child(close);
        let search = Input::new(&editing.search)
            .id("search-gadgets")
            .aria_label("Search gadgets")
            .cleanable(true)
            .prefix(search_icon(cx));
        let list = v_flex()
            .id("gadget-kinds")
            .role(Role::List)
            .aria_label("Gadgets")
            .pb_4()
            .children(rows)
            .children(nothing);
        let panel = v_flex()
            .id("gadget-list")
            .test_support()
            .w(PANEL)
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .child(head)
            .child(div().flex_shrink_0().px_4().pb_2().child(search))
            .children(hint)
            .child(div().flex_1().min_h_0().child(list.overflow_y_scrollbar()));
        Some(panel.into_any_element())
    }

    pub fn flip_list(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.shows_list = !editing.shows_list;
        }
        // It can be one column now, or two.
        self.tell_frames(cx);
    }

    /// The next place in each direction, if there is one.
    fn ways(&self, id: u64, cx: &App) -> [(&'static str, Option<At>); 4] {
        let all: Vec<(u64, At)> = self
            .frames()
            .iter()
            .map(|it| {
                let gadget = &it.read(cx).gadget;
                (gadget.id, (gadget.row, gadget.column))
            })
            .collect();
        let at = all.iter().find(|(it, _)| *it == id).map(|(_, at)| *at);
        let (row, column) = at.unwrap_or_default();
        let count = |column: u16| all.iter().filter(|(_, at)| at.1 == column).count() as u16;
        let last = self.used_columns(cx) as u16 - 1;
        // Beside where it is now, or at the end of a shorter column.
        let beside = |to: u16| (row.min(count(to)), to);
        [
            ("Move up", (row > 0).then(|| (row - 1, column))),
            (
                "Move down",
                (row + 1 < count(column)).then(|| (row + 1, column)),
            ),
            ("Move left", (column > 0).then(|| beside(column - 1))),
            ("Move right", (column < last).then(|| beside(column + 1))),
        ]
    }
}

type Act = Box<dyn Fn(&mut DashboardPage, &mut Window, &mut Context<DashboardPage>)>;

fn act(page: &WeakEntity<DashboardPage>, label: &'static str, act: Act) -> PopupMenuItem {
    let page = page.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = page.update(cx, |page, cx| act(page, window, cx));
    })
}

/// What can be done with one gadget.
pub fn gadget_menu(
    menu: PopupMenu,
    page: &WeakEntity<DashboardPage>,
    id: u64,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(this) = page.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let Some(gadget) = this.gadget(id, cx) else {
        return menu;
    };
    let can_set_up = matches!(&gadget.kind, Kind::Known(kind) if !kind.asks.is_empty());
    let is_mine = matches!(
        &gadget.setup,
        SetupState::Ready {
            from: SetupFrom::Mine,
            ..
        }
    );
    let label = match this.may_edit() {
        true => "Set up…",
        false => "Choose for yourself…",
    };
    let menu = menu
        .when(can_set_up, |menu| {
            let act = act(
                page,
                label,
                Box::new(move |it, window, cx| it.set_up(id, window, cx)),
            );
            menu.item(act)
        })
        .when(is_mine, |menu| {
            let act = act(
                page,
                "Use the setup of this dashboard",
                Box::new(move |it, window, cx| it.use_shared(id, window, cx)),
            );
            menu.item(act)
        });
    if this.editing.is_none() {
        return menu;
    }
    let is_off = !this.can_change(cx);
    let is_stuck = !this.can_place(cx);
    let is_known = matches!(gadget.kind, Kind::Known(_));
    let ways = this.ways(id, cx);
    let frame = this.frame(id, cx);
    let rename = PopupMenuItem::new("Rename")
        .disabled(is_off)
        .on_click(move |_, window, cx| {
            let Some(frame) = frame.clone() else { return };
            // The menu gives the keyboard back when it closes.
            window.defer(cx, move |window, cx| {
                frame.update(cx, |frame, cx| frame.start_renaming(window, cx));
            });
        });
    let (chosen, to_colour) = (gadget.colour, page.clone());
    let menu = menu
        .when(can_set_up || is_mine, PopupMenu::separator)
        .when(is_off, |menu| menu.label(OFFLINE))
        .item(rename);
    let menu = match is_off {
        true => menu.item(PopupMenuItem::new("Colour").disabled(true)),
        false => menu.submenu("Colour", window, cx, move |menu, _, cx| {
            COLOURS.iter().fold(menu, |menu, it| {
                let (page, it) = (to_colour.clone(), *it);
                let (name, _) = colour(it, cx);
                let item = PopupMenuItem::element(move |_, cx| {
                    let square = div()
                        .size_3()
                        .flex_shrink_0()
                        .bg(colour(it, cx).1)
                        // White is as good as the surface behind it.
                        .when(it == GadgetColour::White, |square| {
                            square.border_1().border_color(cx.roles().line_input)
                        });
                    h_flex()
                        .gap_2()
                        .child(square.rounded(cx.theme().radius_tokens().sm))
                        .child(name)
                });
                let item = item.accessibility_label(name).checked(it == chosen);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.change_look(id, None, Some(it), window, cx);
                    });
                }))
            })
        }),
    };
    let copy = act(
        page,
        "Duplicate",
        Box::new(move |it, window, cx| it.copy(id, window, cx)),
    );
    let menu = menu.item(copy.disabled(is_stuck || !is_known)).separator();
    let menu = ways.into_iter().fold(menu, |menu, (label, to)| {
        let to_there: Act = Box::new(move |it, window, cx| {
            if let Some(to) = to {
                it.move_to(id, to, window, cx);
                it.reveal(id, cx);
            }
        });
        menu.item(act(page, label, to_there).disabled(is_stuck || to.is_none()))
    });
    let remove = act(
        page,
        if has_setup(&gadget) {
            "Remove…"
        } else {
            "Remove"
        },
        Box::new(move |it, window, cx| it.remove(id, window, cx)),
    );
    menu.separator().item(remove.disabled(is_off))
}

/// Whether removing this gadget can lose what someone chose. When Jirst can't read that, it can.
fn has_setup(gadget: &Gadget) -> bool {
    let is_plain = matches!(
        &gadget.setup,
        SetupState::Ready {
            from: SetupFrom::Nothing,
            ..
        }
    );
    !is_plain || !matches!(gadget.kind, Kind::Known(_))
}

/// Where the thing in the hand, or one that Jira is making, comes.
pub fn gap(at: Bounds<Pixels>, cx: &App) -> AnyElement {
    div()
        .id("gap")
        .role(Role::Status)
        .aria_label("A gadget comes here")
        .test_support()
        .absolute()
        .left(at.left())
        .top(at.top())
        .w(at.size.width)
        .h(at.size.height)
        .rounded(cx.theme().radius_lg)
        .bg(cx.roles().selected)
        .border_2()
        .border_color(cx.roles().accent_text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the test site did it on 2026-12-25.
    #[test]
    fn places_as_in_jira() {
        let mut all = vec![("0", (0, 0)), ("1", (1, 0)), ("2", (2, 0)), ("3", (3, 0))];
        let mut moved = |one, to| {
            put(&mut all, one, to);
            let mut now: Vec<_> = all.iter().map(|(it, at)| ((at.1, at.0), *it)).collect();
            now.sort();
            let column = |wanted: u16| {
                let there = now.iter().filter(|((column, _), _)| *column == wanted);
                there.map(|(_, it)| *it).collect::<String>()
            };
            (column(0), column(1))
        };
        let is = |left: &str, right: &str| (left.to_string(), right.to_string());
        assert_eq!(moved("0", (2, 0)), is("1203", ""));
        assert_eq!(moved("3", (0, 0)), is("3120", ""));
        assert_eq!(moved("1", (3, 0)), is("3201", ""));
        assert_eq!(moved("2", (0, 1)), is("301", "2"));
        assert_eq!(moved("0", (1, 1)), is("31", "20"));
        assert_eq!(moved("3", (0, 1)), is("1", "320"));
        assert_eq!(moved("3", (9, 1)), is("1", "203"));
    }
}
