//! A dashboard on a screen that people look at from a distance, or several in turn.

pub(crate) mod awake;
pub mod layout;
mod slides;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    time::Duration,
};

use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FocusHandle, IntoElement,
    KeystrokeEvent, MouseMoveEvent, Pixels, Point, Render, Role, SharedString, Subscription, Task,
    WeakEntity, Window,
    assets::IconName,
    base::{FocusTrapElement, TestSupportExt},
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::sync::{Command, changes_since};
use serde::{Deserialize, Serialize};

use crate::{
    dashboards::{
        gadget::Wall,
        page::{Answers, DashboardPage},
    },
    shell::{LocalCopy, Shell, Status},
    theme::{ActiveRoles, Appearance, fade, lifted_shadow},
    ui::name,
};
use awake::Awake;
use layout::{Piece, Scaled, places, stacks, turn};

/// The setting with [`Choices`].
const SETTING: &str = "app.wallboard";
const TICK: Duration = Duration::from_millis(250);
/// How long the bar stays after someone moved the pointer or pressed a key.
const BAR: Duration = Duration::from_secs(3);
/// And when the pointer or the keyboard is on it. Not for ever, or a forgotten pointer leaves it
/// there all night.
const HELD: Duration = Duration::from_secs(15);
/// The height of what is said below the gadgets, before it is drawn larger.
const STRIP: f32 = 32.;
/// The pointer has to go this far, because a desk moves too.
const MOVED: f64 = 4.;
/// How long the next dashboard may take when it is its turn already.
const GRACE: Duration = Duration::from_secs(5);
/// How long before its turn Jira is asked about the next dashboard. Until then sync keeps the one
/// on the screen fresh.
const EARLY: Duration = Duration::from_secs(15);
/// A dashboard that Jira was asked about this recently isn't asked again.
const FRESH: Duration = Duration::from_secs(5 * 60);
/// Numbers from before this say how old they are.
const OLD: TimeDelta = TimeDelta::minutes(5);

/// What someone chose for wallboards on this computer.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// The ids of those in the slide show, in order.
    pub dashboards: Vec<String>,
    pub seconds: u64,
    pub shuffle: bool,
    /// [`Appearance::word`]. `None` is the one of Jirst.
    pub theme: Option<String>,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            dashboards: Vec::new(),
            seconds: 30,
            shuffle: false,
            theme: None,
        }
    }
}

impl Choices {
    /// They are a convenience, so damaged ones count as not chosen.
    pub fn load(copy: &LocalCopy) -> Choices {
        let store = copy.store.borrow();
        let saved = store.as_ref().and_then(|it| it.setting(SETTING).ok()?);
        let saved = saved.and_then(|it| serde_json::from_str(&it).ok());
        let mut choices: Choices = saved.unwrap_or_default();
        choices.seconds = choices.seconds.clamp(5, 60 * 60);
        choices
    }

    fn each(&self) -> Duration {
        Duration::from_secs(self.seconds)
    }

    /// `None` when wallboards look like the rest of Jirst.
    pub fn appearance(&self) -> Option<Appearance> {
        let all = Appearance::ALL.into_iter();
        let mut all = all.filter(|it| *it != Appearance::System);
        all.find(|it| Some(it.word()) == self.theme.as_deref())
    }
}

/// The dashboard that comes after the one on the screen.
struct Next {
    page: Entity<DashboardPage>,
    /// When Jira was asked about it.
    asked: Option<Duration>,
    _drawn: Subscription,
}

pub struct Wallboard {
    shell: WeakEntity<Shell>,
    choices: Choices,
    /// The ids. A slide show has several.
    all: Vec<String>,
    /// Those that still come in this round.
    queue: Vec<String>,
    page: Entity<DashboardPage>,
    next: Option<Next>,
    /// Since it started, whether it runs or not.
    time: Duration,
    /// How long this dashboard has been on, without pauses.
    passed: Duration,
    is_paused: bool,
    /// The next dashboard shows as soon as it is ready.
    is_due: bool,
    /// When Jira was asked about each dashboard.
    asked: HashMap<String, Duration>,
    /// What Jira said to pages that are gone, by dashboard.
    answers: HashMap<String, Answers>,
    /// How many in a row had nothing to show.
    skipped: usize,
    /// When someone last did something.
    touched: Option<Duration>,
    /// The pointer or the keyboard is on the bar.
    is_held: bool,
    is_pointed: bool,
    /// The keyboard asked for what is on the screen, so it is there at once.
    is_still: bool,
    pointer: Option<Point<Pixels>>,
    /// What says that the numbers are old.
    old: Option<SharedString>,
    /// Of the bar, which is there without its buttons too.
    pub focus: FocusHandle,
    started: DateTime<Utc>,
    /// How new the local copy was then.
    copied: Option<DateTime<Utc>>,
    /// The window wasn't full screen before.
    made_full: bool,
    _awake: Awake,
    _drawn: Subscription,
    _ticking: Task<()>,
    _keys: Subscription,
}

fn open(
    shell: &Shell,
    id: String,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Entity<DashboardPage> {
    let page = DashboardPage::new(shell, id, window, cx);
    page.update(cx, |page, cx| page.put_on_wall(cx));
    page
}

impl Wallboard {
    fn new(
        shell: &Shell,
        choices: Choices,
        all: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Entity<Wallboard>> {
        let mut queue = round(&all, None, choices.shuffle);
        let first = (!queue.is_empty()).then(|| queue.remove(0))?;
        // Such as the sprint that someone chose on the dashboard before this.
        let known = shell.screens.dashboard_pages();
        let known = known.map(|page| {
            let page = page.read(cx);
            (page.id().to_string(), page.answers(cx))
        });
        let answers: HashMap<_, _> = known.collect();
        let known = answers.get(&first).cloned();
        let page = open(shell, first, window, cx);
        if let Some(known) = known {
            page.update(cx, |page, cx| page.with_answers(known, cx));
        }
        // Someone else can be using the computer while a script drives this.
        let made_full = !window.is_fullscreen() && !cfg!(feature = "driver");
        if made_full {
            window.toggle_fullscreen();
        }
        let this = cx.weak_entity();
        let copied = shell.copy.store.borrow().as_ref().and_then(changes_since);
        Some(cx.new(|cx| {
            let ticking = cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let tick = this.update_in(cx, |this, window, cx| this.tick(window, cx));
                    if tick.is_err() {
                        return;
                    }
                }
            });
            Wallboard {
                shell: this,
                choices,
                all,
                queue,
                next: None,
                time: Duration::ZERO,
                passed: Duration::ZERO,
                is_paused: false,
                is_due: false,
                asked: HashMap::new(),
                answers,
                skipped: 0,
                touched: None,
                is_held: false,
                is_pointed: false,
                is_still: false,
                pointer: None,
                old: None,
                focus: cx.focus_handle(),
                started: Utc::now(),
                copied,
                made_full,
                _awake: Awake::start(cx),
                _drawn: cx.observe(&page, |_, _, cx| cx.notify()),
                page,
                _ticking: ticking,
                _keys: cx.observe_keystrokes(Self::on_key),
            }
        }))
    }

    /// Every dashboard that it holds, for news from sync.
    pub fn pages(&self) -> impl Iterator<Item = Entity<DashboardPage>> {
        let next = self.next.iter().map(|it| it.page.clone());
        std::iter::once(self.page.clone()).chain(next)
    }

    fn is_show(&self) -> bool {
        self.all.len() > 1
    }

    fn shows_bar(&self) -> bool {
        let stays = if self.is_held { HELD } else { BAR };
        self.touched.is_some_and(|at| self.time < at + stays)
    }

    fn show_bar(&mut self, cx: &mut Context<Self>) {
        if !self.shows_bar() {
            cx.notify();
        }
        self.touched = Some(self.time);
    }

    /// Escape shows the bar first, so nobody ends it by accident.
    fn on_key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.shows_bar() {
            return self.close(window, cx);
        }
        self.show_bar(cx);
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The first one only says where it is, also when nobody touched it.
        let was = *self.pointer.get_or_insert(event.position);
        if (event.position - was).magnitude() > MOVED {
            self.pointer = Some(event.position);
            self.show_bar(cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // It holds this one, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.end_wallboard(window, cx));
        });
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_bar = self.shows_bar();
        let has_keyboard =
            self.focus.contains_focused(window, cx) && !self.focus.is_focused(window);
        self.is_held = self.is_pointed || has_keyboard;
        self.time += TICK;
        if had_bar && !self.shows_bar() {
            (self.is_held, self.is_pointed) = (false, false);
            // Its buttons go, and the keyboard would go to what is behind it.
            self.focus.focus(window, cx);
            cx.notify();
        }
        if self.all.len() > 1 && self.next.is_none() {
            self.prepare(window, cx);
        }
        let turns = self.turns(cx);
        if !self.is_paused {
            self.passed += TICK;
            if self.is_show() && self.passed >= self.choices.each() && !self.is_due {
                (self.is_due, self.is_still, self.skipped) = (true, false, 0);
            }
        }
        // The first one can turn out to have nothing. Later ones are passed over before they show.
        if self.is_show() && !self.is_paused && self.skipped == 0 {
            let page = self.page.read(cx);
            self.is_due |= !page.has_gadgets() && page.is_ready(cx).is_none();
        }
        // Not sooner than halfway, so Jira has time to answer about this one first.
        let each = self.choices.each();
        let is_soon = !self.is_paused && self.passed + EARLY.min(each / 2) >= each;
        if self.is_due || is_soon {
            self.ask_next(cx);
        } else {
            let id = self.page.read(cx).id().to_string();
            self.ask(&id, cx);
        }
        if self.is_due {
            self.go_on(window, cx);
        }
        if turns != self.turns(cx) {
            self.is_still = false;
            cx.notify();
        }
        let old = self.how_old(cx);
        if self.old != old {
            self.old = old;
            cx.notify();
        }
    }

    /// Has sync keep this dashboard fresh. It does that for one at a time.
    fn ask(&mut self, id: &str, cx: &App) {
        let is_fresh = |at: &Duration| self.time - *at < FRESH;
        if self.asked.get(id).is_some_and(is_fresh) {
            return;
        }
        self.asked.insert(id.into(), self.time);
        let shell = self.shell.upgrade();
        let Some(shell) = shell.as_ref().map(|it| it.read(cx)) else {
            return;
        };
        if matches!(shell.status, Status::Offline) {
            // Jira doesn't hear it, so it counts for nothing.
            self.asked.remove(id);
        }
        if let Some(sync) = &shell.sync {
            sync.open_dashboard(Some(id.into()));
        }
    }

    fn ask_next(&mut self, cx: &App) {
        let time = self.time;
        let Some(next) = &mut self.next else { return };
        if next.asked.is_none() {
            next.asked = Some(time);
            let id = next.page.read(cx).id().to_string();
            self.ask(&id, cx);
        }
    }

    /// Opens the one that comes next, before it shows.
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue.is_empty() {
            let last = self.page.read(cx).id().to_string();
            self.queue = round(&self.all, Some(&last), self.choices.shuffle);
        }
        if let Some(next) = &self.next {
            let page = next.page.read(cx);
            self.answers.insert(page.id().into(), page.answers(cx));
        }
        let id = self.queue.remove(0);
        let answers = self.answers.get(&id).cloned();
        let shell = self.shell.clone();
        let page = shell.update(cx, |shell, cx| open(shell, id, window, cx));
        if let (Ok(page), Some(answers)) = (&page, answers) {
            page.update(cx, |page, cx| page.with_answers(answers, cx));
        }
        cx.notify();
        self.next = page.ok().map(|page| Next {
            _drawn: cx.observe(&page, |_, _, cx| cx.notify()),
            page,
            asked: None,
        });
    }

    /// Shows the next dashboard when it is ready, and passes over one that won't be.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = &self.next else {
            return self.prepare(window, cx);
        };
        let has_time = next.asked.is_none_or(|at| self.time - at < GRACE);
        match next.page.read(cx).is_ready(cx) {
            Some(false) if has_time => {}
            // It says itself what it still waits for.
            Some(_) if next.page.read(cx).has_gadgets() => {
                // When all others fail this one comes again, and there is nothing to change.
                let is_same = next.page.read(cx).id() == self.page.read(cx).id();
                if let Some(next) = self.next.take_if(|_| !is_same) {
                    let page = self.page.read(cx);
                    self.answers.insert(page.id().into(), page.answers(cx));
                    (self.page, self._drawn) = (next.page, next._drawn);
                }
                (self.passed, self.is_due, self.skipped) = (Duration::ZERO, false, 0);
                self.prepare(window, cx);
                cx.notify();
            }
            _ => {
                self.skipped += 1;
                self.prepare(window, cx);
                // Two rounds in a different order can start with the same ones.
                let all = self.all.len();
                let most = if self.choices.shuffle {
                    all * 2 - 1
                } else {
                    all
                };
                if self.skipped >= most {
                    // None of them has anything, so it tries again after a whole interval.
                    (self.passed, self.is_due, self.skipped) = (Duration::ZERO, false, 1);
                } else {
                    self.ask_next(cx);
                }
            }
        }
    }

    fn press_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_bar(cx);
        self.is_still = window.last_input_was_keyboard();
        if self.is_show() {
            self.is_due = true;
            self.ask_next(cx);
            self.go_on(window, cx);
        } else {
            let each = self.choices.each().as_millis();
            let turn = self.passed.as_millis() / each + 1;
            self.passed = Duration::from_millis((turn * each) as u64);
        }
        cx.notify();
    }

    fn pieces(&self, cx: &App) -> Vec<Piece> {
        let frames = self.page.read(cx).frames().into_iter();
        let pieces = frames.map(|frame| {
            let frame = frame.read(cx);
            Piece {
                column: frame.gadget.column,
                colour: frame.gadget.colour,
                is_spacer: frame.is_spacer(),
                height: frame.height,
            }
        });
        pieces.collect()
    }

    fn turn(&self, count: usize) -> usize {
        turn(self.passed, self.choices.each(), count, self.is_show())
    }

    /// Which one of each group shows. Nothing when they are all alone.
    fn turns(&self, cx: &App) -> Vec<usize> {
        let stacks = stacks(&self.pieces(cx));
        let several = stacks.iter().flatten().filter(|group| group.len() > 1);
        several.map(|group| self.turn(group.len())).collect()
    }

    /// Without a connection the numbers stay, and someone has to know from when they are.
    fn how_old(&self, cx: &App) -> Option<SharedString> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let is_stuck = matches!(
            shell.status,
            Status::Offline
                | Status::SignInNeeded
                | Status::Waiting { .. }
                | Status::Failed { .. }
                | Status::CopyFailed { .. }
                | Status::Starting
        );
        // Just after a start it isn't stuck yet, however old the copy is.
        if !is_stuck || Utc::now() - shell.synced_at.unwrap_or(self.started) < OLD {
            return None;
        }
        let at = shell.synced_at.or(self.copied);
        let from = at.map(|at| {
            let at = at.with_timezone(&Local);
            let is_today = at.date_naive() == Local::now().date_naive();
            let format = if is_today { "%H:%M" } else { "%-d %b, %H:%M" };
            format!("Last synced at {}", at.format(format))
        });
        let from = from.unwrap_or_else(|| "The numbers can be old".into());
        let why = match shell.status {
            Status::SignInNeeded => "Sign in again to go on",
            Status::Waiting { .. } => "Jira asked Jirst to wait",
            Status::Failed { .. } => "The last sync failed",
            Status::CopyFailed { .. } => "The local copy gave an error",
            Status::Starting => "Connecting to Jira",
            _ => "No connection to Jira",
        };
        Some(format!("{from}. {why}").into())
    }

    fn gadgets(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (frames, pieces) = (self.page.read(cx).frames(), self.pieces(cx));
        let stacks = stacks(&pieces);
        let mut room = window.viewport_size();
        if self.old.is_some() {
            room.height -= px(STRIP * layout::least(room));
        }
        let (places, scale) = places(&pieces, &stacks, room);
        let motion = cx.theme().motion_tokens();
        let easing = motion.easing_enter.clone();
        // An animation of no time, so it doesn't start when the next one does move.
        let time = match self.is_still {
            true => Duration::from_millis(1),
            false => motion.duration_slow,
        };
        let groups = stacks.iter().flatten().zip(places.into_iter().flatten());
        let all = groups.map(|(group, at)| {
            let frame = frames[group[self.turn(group.len())]].clone();
            let wall = Wall {
                width: at.size.width,
                height: at.size.height,
                scale,
            };
            frame.update(cx, |frame, cx| frame.put_on_wall(wall, cx));
            let (id, is_spacer) = (frame.entity_id(), frame.read(cx).is_spacer());
            let place = div()
                .absolute()
                .left(at.left())
                .top(at.top())
                .w(at.size.width)
                .h(at.size.height)
                // The card doesn't go when what is on it changes, or the wall would blink.
                .when(!is_spacer, |it| {
                    it.rounded(cx.theme().radius_lg * scale)
                        .bg(cx.roles().raised)
                });
            let inside = Scaled::new(scale, window, div().size_full().child(frame));
            let inside = div().size_full().child(inside);
            if cx.reduce_motion() {
                return place.child(inside).into_any_element();
            }
            // It comes in once, when it wasn't on the screen before.
            let easing = easing.clone();
            let motion = Animation::new(time).with_easing(move |time| easing.sample(time));
            place
                .child(inside.with_animation(("comes-in", id), motion, fade))
                .into_any_element()
        });
        all.collect()
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        let (icon, label) = match self.is_paused {
            true => (IconName::Play, "Play"),
            false => (IconName::Pause, "Pause"),
        };
        let pause = button("pause", icon, label).on_click(cx.listener(|this, _, _, cx| {
            this.is_paused = !this.is_paused;
            // The next one can be on its way already, and is asked for again after the pause.
            this.is_due = false;
            if let Some(next) = &mut this.next {
                next.asked = None;
            }
            this.show_bar(cx);
            cx.notify();
        }));
        let next = button("next", IconName::SkipForward, "Next").loading(self.is_due);
        let next = next.on_click(cx.listener(|this, _, window, cx| this.press_next(window, cx)));
        let close = button("close-wallboard", IconName::X, "Close");
        let close = close.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        // Otherwise there is nothing that goes on.
        let moves = self.is_show() || !self.turns(cx).is_empty();
        let title = self.page.read(cx).name().unwrap_or("Dashboard".into());
        let bar = h_flex()
            .id("bar")
            .on_hover(cx.listener(|this, is_on: &bool, _, cx| {
                (this.is_pointed, this.is_held) = (*is_on, *is_on);
                this.show_bar(cx);
            }))
            .on_mouse_move(cx.listener(Self::on_move))
            .p_1p5()
            .pl_3()
            .gap_1()
            .max_w(px(480.))
            .text_sm()
            .bg(cx.roles().menu)
            .border_1()
            .border_color(cx.roles().line)
            .rounded(cx.theme().radius_lg)
            .shadow(lifted_shadow(cx))
            .child(div().min_w_0().mr_2().child(name("title", title)))
            .when(moves, |bar| bar.child(pause).child(next))
            .child(close);
        // The keyboard is here before there are buttons.
        let shown = self.shows_bar();
        div().absolute().bottom_6().left_0().right_0().child(
            h_flex()
                .id("wallboard-controls")
                .role(Role::Toolbar)
                .aria_label("Wallboard controls")
                .justify_center()
                .when(shown, |it| it.child(bar))
                .focus_trap("wallboard-bar", &self.focus),
        )
    }

    fn nothing(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let (title, text) = self.page.read(cx).why_nothing(cx)?;
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title))
            .description(EmptyDescription::new().child(text.clone()));
        let nothing = div()
            .id("no-gadgets")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .test_support()
            .size_full()
            .child(Empty::new().header(header));
        let least = layout::least(window.viewport_size());
        Some(Scaled::new(least, window, nothing).into_any_element())
    }
}

/// The dashboards in the order that they come. `last` isn't the first again.
fn round(all: &[String], last: Option<&str>, shuffle: bool) -> Vec<String> {
    let mut round = all.to_vec();
    if shuffle {
        let any = RandomState::new();
        round.sort_by_cached_key(|id| any.hash_one(id));
        if round.len() > 1 && round.first().map(String::as_str) == last {
            round.rotate_left(1);
        }
    }
    round
}

impl Render for Wallboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The next one isn't drawn, and has to be ready too.
        cx.defer_in(window, |this, window, cx| {
            for page in this.pages().collect::<Vec<_>>() {
                page.update(cx, |page, cx| page.stay_fresh(window, cx));
            }
        });
        let shown = match self.nothing(window, cx) {
            Some(nothing) => vec![nothing],
            None => self.gadgets(window, cx),
        };
        let least = layout::least(window.viewport_size());
        let says = |id: &'static str, text: SharedString| {
            div()
                .id(id)
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .px_2()
                .py_0p5()
                .rounded(cx.theme().radius)
                .text_color(cx.roles().text)
                .text_base()
                .child(text)
        };
        let old = self.old.clone().map(|text| {
            let text = says("old-numbers", text).bg(cx.roles().warning_tint);
            // Below the gadgets, which leave this room.
            let strip = h_flex()
                .size_full()
                .px_2p5()
                .pb_2()
                .justify_end()
                .child(text);
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(STRIP * least))
                .child(Scaled::new(least, window, strip))
        });
        // It stays when the bar goes, or a paused wall looks as if it goes on.
        let paused = self.is_paused.then(|| {
            let text = says("paused", "Paused".into())
                .text_sm()
                .bg(cx.roles().pressed);
            // On the line of a title, at the edge of what is below it.
            div()
                .absolute()
                .top(px(17. * least))
                .right(px(22. * least))
                .child(Scaled::new(least, window, text))
        });
        // Nothing below this can be pressed, because a wallboard is to look at.
        let cover = div()
            .id("cover")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_move(cx.listener(Self::on_move));
        div()
            .id("wallboard")
            .role(Role::Group)
            .aria_label(self.page.read(cx).name().unwrap_or("Dashboard".into()))
            .test_support()
            .relative()
            .size_full()
            .bg(cx.roles().page)
            .children(shown)
            .child(cover)
            .children(old)
            .children(paused)
            .child(self.bar(cx))
    }
}

impl Shell {
    /// Shows a dashboard as a wallboard, or several in turn.
    pub(crate) fn start_wallboard(
        &mut self,
        dashboards: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.wallboard.is_some() {
            return;
        }
        let choices = Choices::load(&self.copy);
        let appearance = choices.appearance();
        let Some(wallboard) = Wallboard::new(self, choices, dashboards, window, cx) else {
            return;
        };
        wallboard.read(cx).focus.clone().focus(window, cx);
        self.wallboard = Some(wallboard);
        Appearance::on_wall(appearance, window, cx);
        // Someone looks at it, also when the keyboard is in another window.
        if let Some(sync) = &self.sync {
            sync.send(Command::Focused(true));
        }
        cx.notify();
    }

    pub(crate) fn end_wallboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wallboard) = self.wallboard.take() else {
            return;
        };
        if wallboard.read(cx).made_full && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        Appearance::on_wall(None, window, cx);
        if let Some(sync) = &self.sync {
            sync.send(Command::Focused(window.is_window_active()));
        }
        self.window_active(window.is_window_active(), cx);
        self.focus.focus(window, cx);
        // Sync kept the ones of the wallboard fresh.
        self.dashboard_opened(cx);
        cx.notify();
    }

    pub(crate) fn save_wallboard(&mut self, choices: &Choices, cx: &mut Context<Self>) {
        if let Ok(choices) = serde_json::to_string(choices) {
            self.set(SETTING, &choices, cx);
        }
    }
}
