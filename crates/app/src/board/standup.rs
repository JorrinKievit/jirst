//! A stand-up: whose turn it is, how long they still have, and only their cards on the board.
//!
//! The filters of a stand-up are never stored, so the ones from before are back when it ends, and
//! also when Jirst stops halfway.

use std::{
    hash::{BuildHasher, RandomState},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, Pixels, Role, ScrollHandle, SharedString, Task,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        progress::ProgressCircle,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::board::{Filters, Workload};
use serde::{Deserialize, Serialize};

use super::{BoardArea, BoardEvent, Open};
use crate::{
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::{StatusCategory, chosen, name, person, section},
};

/// The setting with the [`Choices`].
const SETTING: &str = "app.standup";
/// How wide its panel is.
pub const WIDTH: Pixels = px(280.);
/// How long everyone has, as in Jira.
const TURN: TimeDelta = TimeDelta::minutes(2);

/// Under "Customize". They count for every board.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub compact: bool,
    pub timer: bool,
    pub shuffle: bool,
    pub sound: bool,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            compact: false,
            timer: true,
            shuffle: false,
            sound: true,
        }
    }
}

impl Choices {
    /// They are a convenience, so damaged ones count as not chosen.
    pub fn load(copy: &LocalCopy) -> Choices {
        let store = copy.store.borrow();
        let saved = store.as_ref().and_then(|it| it.setting(SETTING).ok()?);
        let saved = saved.and_then(|it| serde_json::from_str(&it).ok());
        saved.unwrap_or_default()
    }
}

type Which = fn(&mut Choices) -> &mut bool;

/// The names in the menu, and what each of them turns on or off.
const CUSTOMIZE: [(&str, Which); 4] = [
    ("Compact list", |it| &mut it.compact),
    ("Timer", |it| &mut it.timer),
    ("Shuffle at the start", |it| &mut it.shuffle),
    ("Sound when time is up", |it| &mut it.sound),
];

/// `None` is "Unassigned".
type Who = Option<String>;

struct Speaker {
    who: Who,
    name: SharedString,
    /// To do, in progress and done.
    work: [usize; 3],
    had_turn: bool,
    /// Someone took them out of this stand-up.
    is_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Timer {
    Stopped,
    /// A moment, so it is right after the computer slept too.
    Runs {
        until: DateTime<Utc>,
    },
    Paused {
        left: TimeDelta,
    },
    Up,
}

impl Timer {
    fn left(self, now: DateTime<Utc>) -> TimeDelta {
        match self {
            Timer::Stopped => TURN,
            // The clock of the computer can be set back.
            Timer::Runs { until } => (until - now).clamp(TimeDelta::zero(), TURN),
            Timer::Paused { left } => left,
            Timer::Up => TimeDelta::zero(),
        }
    }
}

pub struct StandUp {
    /// The filters that come back at the end.
    pub before: Filters,
    /// While someone looks at the backlog. Then this has the filters of the stand-up.
    pub is_aside: bool,
    /// In the order they talk. [`StandUp::line_up`] puts some at the end.
    people: Vec<Speaker>,
    /// Whose turn it is. At first that is nobody.
    on: Option<Who>,
    timer: Timer,
    scroll: ScrollHandle,
    _ticking: Task<()>,
}

impl StandUp {
    /// Takes over who has work on the board. Whoever is new joins, and whoever has none left
    /// stays, so nobody loses their place.
    pub fn meet(&mut self, people: &[Workload]) {
        for speaker in &mut self.people {
            speaker.work = [0; 3];
        }
        for theirs in people {
            let who = theirs.who.as_ref().map(|who| who.id.to_string());
            let work = [theirs.to_do, theirs.in_progress, theirs.done];
            match self.people.iter_mut().find(|it| it.who == who) {
                Some(speaker) => speaker.work = work,
                None => self.people.push(Speaker {
                    who,
                    name: match &theirs.who {
                        Some(who) => who.name.to_string().into(),
                        None => "Unassigned".into(),
                    },
                    work,
                    had_turn: false,
                    is_out: false,
                }),
            }
        }
    }

    fn shuffle(&mut self) {
        let any = RandomState::new();
        self.people.sort_by_cached_key(|it| any.hash_one(&it.who));
    }

    /// As in the list: "Unassigned" after the people, and then who isn't in this stand-up.
    fn line_up(&self) -> Vec<&Speaker> {
        let mut all: Vec<&Speaker> = self.people.iter().collect();
        all.sort_by_key(|it| (it.is_out, it.who.is_none()));
        all
    }

    /// The first one after this one who hasn't had their turn. After the last comes the first.
    fn next(&self) -> Option<Who> {
        let all = self.line_up();
        let on = self.on.as_ref();
        let at = on.and_then(|on| all.iter().position(|it| it.who == *on));
        let (before, after) = all.split_at(at.map_or(0, |at| at + 1));
        let mut all = after.iter().chain(before);
        let next = all.find(|it| !it.had_turn && !it.is_out && Some(&it.who) != on);
        next.map(|it| it.who.clone())
    }

    /// Whether there is someone for the time to run for.
    fn can_play(&self) -> bool {
        self.on.is_some() || self.next().is_some()
    }

    fn find(&mut self, who: &Who) -> Option<&mut Speaker> {
        self.people.iter_mut().find(|it| it.who == *who)
    }
}

/// What the button or action does.
pub fn standup_label(is_on: bool) -> &'static str {
    match is_on {
        true => "End stand-up",
        false => "Start stand-up",
    }
}

impl BoardArea {
    /// Whether a stand-up goes on here. `None` when there can't be one, because nothing is on the
    /// board.
    pub fn has_standup(&self) -> Option<bool> {
        let open = self.open.as_ref()?;
        let has_people = !open.board.as_ref()?.people.is_empty();
        (has_people || open.standup.is_some()).then_some(open.standup.is_some())
    }

    pub fn toggle_standup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.has_standup() {
            Some(true) => self.end_standup(window, cx),
            Some(false) => self.start_standup(window, cx),
            None => {}
        }
    }

    fn start_standup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(board) = &open.board else { return };
        let mut standup = StandUp {
            before: open.view.filters.clone(),
            is_aside: false,
            people: Vec::new(),
            on: None,
            timer: Timer::Stopped,
            scroll: ScrollHandle::new(),
            _ticking: Task::ready(()),
        };
        standup.meet(&board.people);
        if self.standup_choices.shuffle {
            standup.shuffle();
        }
        open.standup = Some(standup);
        if window.last_input_was_keyboard() {
            self.next_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn end_standup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let standup = self.open.as_mut().and_then(|open| open.standup.take());
        let Some(standup) = standup else { return };
        self.change_view(|view| view.filters = standup.before, cx);
        if window.last_input_was_keyboard() {
            self.focus.focus(window, cx);
        }
    }

    fn standup_mut(&mut self) -> Option<&mut StandUp> {
        self.open.as_mut()?.standup.as_mut()
    }

    /// Shows only the cards of this person, or everything when nobody is left. While time runs or
    /// is up, theirs starts at once.
    fn give_turn(&mut self, to: Option<Who>, cx: &mut Context<Self>) {
        let Some(standup) = self.standup_mut() else {
            return;
        };
        if standup.on != to {
            if let Some(on) = standup.on.take()
                && let Some(speaker) = standup.find(&on)
            {
                speaker.had_turn |= !speaker.is_out;
            }
            let goes_on = matches!(standup.timer, Timer::Runs { .. } | Timer::Up);
            standup.timer = Timer::Stopped;
            standup.on.clone_from(&to);
            if let Some(speaker) = to.as_ref().and_then(|to| standup.find(to)) {
                speaker.is_out = false;
                let at = standup
                    .line_up()
                    .iter()
                    .position(|it| Some(&it.who) == to.as_ref());
                standup.scroll.scroll_to_item(at.unwrap_or_default());
                if goes_on {
                    self.play(cx);
                }
            }
        }
        let filters = Filters {
            assignees: to.into_iter().collect(),
            ..Filters::default()
        };
        self.change_view(|view| view.filters = filters, cx);
    }

    fn next_turn(&mut self, cx: &mut Context<Self>) {
        let next = self.standup_mut().and_then(|standup| standup.next());
        if next.is_some() {
            self.give_turn(next, cx);
        }
    }

    /// Takes someone out of this stand-up. When it is their turn, the next one gets it.
    fn leave_out(&mut self, who: &Who, cx: &mut Context<Self>) {
        let Some(standup) = self.standup_mut() else {
            return;
        };
        // Before they move to the end of the list.
        let next = standup.next();
        let is_on = standup.on.as_ref() == Some(who);
        if let Some(speaker) = standup.find(who) {
            speaker.is_out = true;
        }
        if is_on {
            self.give_turn(next, cx);
        }
        cx.notify();
    }

    fn add_back(&mut self, who: &Who, cx: &mut Context<Self>) {
        if let Some(speaker) = self.standup_mut().and_then(|it| it.find(who)) {
            speaker.is_out = false;
        }
        cx.notify();
    }

    // The timer.

    /// Starts the time, or goes on where it was paused.
    fn play(&mut self, cx: &mut Context<Self>) {
        let now = (self.clock)();
        let Some(open) = &mut self.open else { return };
        let Some(standup) = &mut open.standup else {
            return;
        };
        let left = match standup.timer {
            Timer::Paused { left } => left,
            _ => TURN,
        };
        standup.timer = Timer::Runs { until: now + left };
        let board = open.id.clone();
        standup._ticking = cx.spawn(async move |this, cx| {
            while let Ok(Some(wait)) = this.update(cx, |this, cx| this.tick(&board, cx)) {
                cx.background_executor().timer(wait).await;
            }
        });
        cx.notify();
    }

    /// Looks at the clock. Gives how long the number on the screen stays right, while time runs.
    fn tick(&mut self, board: &str, cx: &mut Context<Self>) -> Option<Duration> {
        let now = (self.clock)();
        // Someone can be on another screen meanwhile.
        let mut all = self.open.iter_mut().chain(&mut self.kept);
        let standup = all.find(|open| open.id == board)?.standup.as_mut()?;
        if !matches!(standup.timer, Timer::Runs { .. }) {
            return None;
        }
        cx.notify();
        let left = standup.timer.left(now).num_milliseconds();
        if left == 0 {
            standup.timer = Timer::Up;
            if self.standup_choices.sound {
                cx.emit(BoardEvent::Bell);
            }
            return None;
        }
        let wait = (left - 1) % 1000 + 1;
        Some(Duration::from_millis(wait.unsigned_abs()))
    }

    /// Play and pause are one button. Without anyone on, the first one is.
    fn toggle_timer(&mut self, cx: &mut Context<Self>) {
        let now = (self.clock)();
        let Some(standup) = self.standup_mut() else {
            return;
        };
        if matches!(standup.timer, Timer::Runs { .. }) {
            let left = standup.timer.left(now);
            standup.timer = Timer::Paused { left };
            return cx.notify();
        }
        if !standup.can_play() {
            return;
        }
        if standup.on.is_none() {
            self.next_turn(cx);
        }
        self.play(cx);
    }

    fn stop_timer(&mut self, cx: &mut Context<Self>) {
        if let Some(standup) = self.standup_mut() {
            standup.timer = Timer::Stopped;
        }
        cx.notify();
    }

    fn customize(&mut self, change: impl FnOnce(&mut Choices), cx: &mut Context<Self>) {
        change(&mut self.standup_choices);
        let choices = self.standup_choices;
        if !choices.timer {
            for open in self.open.iter_mut().chain(&mut self.kept) {
                if let Some(standup) = &mut open.standup {
                    standup.timer = Timer::Stopped;
                }
            }
        }
        if let (Some(store), Ok(choices)) = (
            self.copy.store.borrow_mut().as_mut(),
            serde_json::to_string(&choices),
        ) {
            // Without it, only the next start is different.
            let _ = store.set_setting(SETTING, &choices);
        }
        cx.notify();
    }

    // How it looks.

    /// The panel left of the columns.
    pub(super) fn standup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Open { standup, .. } = self.open.as_ref()?;
        let standup = standup.as_ref()?;
        let roles = cx.roles();
        let choices = self.standup_choices;
        let area = cx.weak_entity();
        let customize = Button::new("customize-standup")
            .ghost()
            .small()
            .icon(IconName::Settings2)
            .tooltip("Customize")
            .accessibility_label("Customize stand-up")
            .dropdown_menu(move |menu, _, _| {
                CUSTOMIZE.into_iter().fold(menu, |menu, (name, which)| {
                    let (area, mut now) = (area.clone(), choices);
                    let item = PopupMenuItem::new(name).checked(*which(&mut now));
                    menu.item(item.on_click(move |_, _, cx| {
                        let flip = |it: &mut Choices| *which(it) = !*which(it);
                        let _ = area.update(cx, |area, cx| area.customize(flip, cx));
                    }))
                })
            });
        let title = h_flex()
            .justify_between()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Stand-up"))
            .child(customize);
        // The one main button is what comes now.
        let is_over = standup.next().is_none();
        let next = Button::new("next-person")
            .when(!is_over, |next| next.primary())
            .w_full()
            .track_focus(&self.next_focus)
            .label("Next")
            .accessibility_label("Next person")
            .disabled(is_over)
            .on_click(cx.listener(|this, _, _, cx| this.next_turn(cx)));
        let end = Button::new("end-standup")
            .when(is_over, |end| end.primary())
            .w_full()
            .label(standup_label(true))
            .on_click(cx.listener(|this, _, window, cx| this.end_standup(window, cx)));
        let top = v_flex()
            .flex_shrink_0()
            .p_4()
            .pb_3()
            .gap_3()
            .child(title)
            .children(choices.timer.then(|| self.timer(standup, cx)))
            .child(next);
        let line_up = standup.line_up();
        let (out, present): (Vec<&Speaker>, _) = line_up.into_iter().partition(|it| it.is_out);
        let present: Vec<_> = present
            .into_iter()
            .map(|it| self.speaker(it, standup, cx))
            .collect();
        let left_out = (!out.is_empty()).then(|| {
            let rows: Vec<_> = out
                .into_iter()
                .map(|it| self.speaker(it, standup, cx))
                .collect();
            let title = section("Not in this stand-up", cx).px_2().pt_4().pb_1();
            v_flex().child(title).children(rows)
        });
        let people = div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                v_flex()
                    .id("speakers")
                    .role(Role::List)
                    .aria_label("People in the stand-up")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&standup.scroll)
                    .px_2()
                    // Room for the focus ring.
                    .py_0p5()
                    .children(present)
                    .children(left_out),
            )
            .vertical_scrollbar(&standup.scroll);
        let panel = v_flex()
            .id("standup")
            .role(Role::Group)
            .aria_label("Stand-up")
            .w(WIDTH)
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_r_1()
            .border_t_1()
            .border_color(roles.line)
            .child(top)
            .child(people)
            .child(div().flex_shrink_0().p_4().pt_3().child(end))
            .test_support();
        // Its shadowless edge isn't part of the troughs next to it.
        Some(
            div()
                .h_full()
                .flex_shrink_0()
                .child(panel)
                .into_any_element(),
        )
    }

    /// The ring with the time, and its buttons.
    fn timer(&self, standup: &StandUp, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let left = standup.timer.left((self.clock)());
        // Rounded up, so it says 0:00 when time is up and not a second before.
        let seconds = (left.num_milliseconds() + 999) / 1000;
        let time = SharedString::from(format!("{}:{:02}", seconds / 60, seconds % 60));
        let is_up = standup.timer == Timer::Up;
        // It moves with the seconds. Someone who wants less motion has the numbers.
        let part = match (cx.reduce_motion(), is_up) {
            (true, false) => 100.,
            _ => seconds as f32 / TURN.num_seconds() as f32 * 100.,
        };
        let colour = if is_up {
            roles.warning
        } else {
            roles.accent_text
        };
        let ring = ProgressCircle::new("time")
            .size(px(64.))
            .flex_shrink_0()
            .color(colour)
            .value(part)
            .accessibility_label(format!("Time left: {time}"))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(is_up, |it| it.text_color(roles.warning))
                    .child(time),
            );
        let runs = matches!(standup.timer, Timer::Runs { .. });
        let (icon, label) = match runs {
            true => (IconName::Pause, "Pause"),
            false => (IconName::Play, "Play"),
        };
        let button = |id: &'static str, icon, label: &'static str| {
            Button::new(id)
                .ghost()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        let play = button("play", icon, label)
            .disabled(!standup.can_play())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_timer(cx)));
        let stop = button("stop", IconName::Square, "Stop")
            .disabled(standup.timer == Timer::Stopped)
            .on_click(cx.listener(|this, _, _, cx| this.stop_timer(cx)));
        let (icon, label) = match self.standup_choices.sound {
            true => (IconName::Volume2, "Mute"),
            false => (IconName::VolumeX, "Unmute"),
        };
        let mute = button("mute", icon, label)
            .on_click(cx.listener(|this, _, _, cx| this.customize(|it| it.sound = !it.sound, cx)));
        // Always one line, so the buttons stay where they are.
        let about: SharedString = match standup.timer {
            Timer::Stopped => "2 minutes each".into(),
            Timer::Runs { .. } => "Time left".into(),
            Timer::Paused { .. } => "Paused".into(),
            Timer::Up => "Time is up".into(),
        };
        let about = div()
            .id("about-time")
            .role(if is_up { Role::Alert } else { Role::Note })
            .aria_label(about.clone())
            .px_2()
            .text_color(if is_up {
                roles.warning
            } else {
                roles.text_muted
            })
            .when(is_up, |it| it.font_weight(FontWeight::SEMIBOLD))
            .child(about)
            .test_support();
        h_flex()
            .gap_3()
            .child(ring)
            .child(
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(about)
                    .child(h_flex().child(play).child(stop).child(mute)),
            )
            .into_any_element()
    }

    fn speaker(&self, it: &Speaker, standup: &StandUp, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let is_on = standup.on.as_ref() == Some(&it.who);
        let is_compact = self.standup_choices.compact;
        let key = it.who.clone().unwrap_or_default();
        let [to_do, in_progress, done] = it.work;
        let work = format!("{to_do} to do, {in_progress} in progress, {done} done");
        let mut label = format!("{}: {work}", it.name);
        if it.had_turn {
            label += ", had their turn";
        }
        if it.is_out {
            label += ", not in this stand-up";
        }
        let numbers = is_compact.then(|| {
            let categories = [
                StatusCategory::ToDo,
                StatusCategory::InProgress,
                StatusCategory::Done,
            ];
            let numbers = categories
                .into_iter()
                .zip(it.work)
                .map(|(category, count)| {
                    let (text, tint) = category.colors(roles);
                    let number = h_flex().h_5().min_w_5().px_1().justify_center();
                    let number = number.rounded_full().bg(tint).text_color(text);
                    number.text_xs().child(count.to_string())
                });
            h_flex().flex_shrink_0().gap_0p5().children(numbers)
        });
        let who = it.who.is_some().then(|| it.name.clone());
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .child(
                div()
                    .max_w_full()
                    .line_height(px(20.))
                    .when(it.is_out, |name| name.text_color(roles.text_muted))
                    .child(name("name", it.name.clone())),
            )
            .children((!is_compact).then(|| {
                div()
                    .max_w_full()
                    .truncate()
                    .line_height(px(16.))
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(work.clone())
            }));
        // It has its room before there is one, so names don't move.
        let tick = div().w_4().flex_shrink_0().children(
            it.had_turn
                .then(|| Icon::new(IconName::Check).small().text_color(roles.done)),
        );
        let to = it.who.clone();
        let choose = Button::new(SharedString::from(format!("speaker-{key}")))
            .ghost()
            .flex_1()
            .min_w_0()
            .px_2()
            .map(|row| if is_compact { row.h_8() } else { row.h_12() })
            .justify_start()
            .toggled(is_on)
            .accessibility_label(label)
            .when(is_compact, |row| row.tooltip(work))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(person(who, cx))
                    .child(text)
                    .children(numbers)
                    .child(tick),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.give_turn(Some(to.clone()), cx)));
        let to = it.who.clone();
        let (icon, tip, is_out) = match it.is_out {
            true => (IconName::UserPlus, "Add to stand-up", true),
            false => (IconName::X, "Remove", false),
        };
        let leave = Button::new(SharedString::from(format!("leave-{key}")))
            .ghost()
            .small()
            .icon(Icon::new(icon).text_color(roles.text_muted))
            .tooltip(tip)
            .accessibility_label(format!("{tip}: {}", it.name))
            .on_click(cx.listener(move |this, _, window, cx| {
                match is_out {
                    true => this.add_back(&to, cx),
                    false => this.leave_out(&to, cx),
                }
                // The button went to another place in the list. A second Enter would undo it.
                if window.last_input_was_keyboard() {
                    this.next_focus.focus(window, cx);
                }
            }));
        h_flex()
            .id(SharedString::from(format!("row-{key}")))
            .role(Role::ListItem)
            .flex_shrink_0()
            .gap_1()
            .child(chosen(choose, is_on, cx))
            .child(leave)
            .into_any_element()
    }
}
