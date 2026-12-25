//! A bar in the hand. It follows the pointer day by day, and nothing changes until it is dropped.

use std::{collections::HashSet, rc::Rc, time::Instant};

use chrono::TimeDelta;
use gpui_kit::{App, Context, CursorStyle, Pixels, Point, Window, px};
use jirst_core::{
    board::Sprint,
    edits::Step,
    spans::{Grip, Span},
    timeline::{drag, place},
};

use super::{Timeline, TimelineData, TimelineEvent, axis::date};
use crate::board::{FASTEST, card::shown_key, pull};

/// How far the pointer goes before a press is a drag.
const WOBBLE: f32 = 4.;

pub(super) struct Held {
    pub item: u64,
    pub key: String,
    grip: Grip,
    /// Where it was taken: in the window, and on the days.
    from: Point<Pixels>,
    day: f64,
    /// How many days it moved.
    pub days: i64,
    is_drag: bool,
    /// The dates on screen when it was taken. News doesn't move what is in the hand.
    data: Rc<TimelineData>,
    /// What moves along.
    along: HashSet<u64>,
    /// It waits for the new dates.
    is_dropped: bool,
}

impl Held {
    pub fn is_real(&mut self, was: u64, id: u64) {
        if self.item == was {
            self.item = id;
        }
        if self.along.remove(&was) {
            self.along.insert(id);
        }
        if self.data.spans.contains_key(&was) {
            let spans = &mut Rc::make_mut(&mut self.data).spans;
            if let Some(span) = spans.remove(&was) {
                spans.insert(id, span);
            }
        }
    }

    /// `None` while it can still be a click.
    pub fn cursor(&self) -> Option<CursorStyle> {
        match (self.is_drag, self.is_dropped, self.grip) {
            (false, ..) | (_, true, _) => None,
            (.., Grip::Whole) => Some(CursorStyle::ClosedHand),
            _ => Some(CursorStyle::ResizeLeftRight),
        }
    }

    pub fn is_moving(&self) -> bool {
        self.is_drag && !self.is_dropped
    }
}

fn later(span: &mut Option<(chrono::NaiveDate, jirst_core::spans::From)>, days: i64) {
    let by = TimeDelta::try_days(days);
    if let Some((day, _)) = span
        && let Some(to) = by.and_then(|by| day.checked_add_signed(by))
    {
        *day = to;
    }
}

/// The dates as someone sees them while the bar is held here. As in [`drag`], one edge stops at
/// the other.
fn moved(span: &Span, grip: Grip, days: i64) -> Span {
    let mut span = span.clone();
    let in_order = match (span.start, span.end) {
        (Some((start, _)), Some((end, _))) => start <= end,
        _ => true,
    };
    match grip {
        Grip::Whole => {
            later(&mut span.start, days);
            later(&mut span.end, days);
        }
        Grip::Start => {
            span.start = span.start.or(span.end);
            later(&mut span.start, days);
            if let (Some(start), Some(end), true) = (&mut span.start, span.end, in_order) {
                start.0 = start.0.min(end.0);
            }
        }
        Grip::End => {
            span.end = span.end.or(span.start);
            later(&mut span.end, days);
            if let (Some(end), Some(start), true) = (&mut span.end, span.start, in_order) {
                end.0 = end.0.max(start.0);
            }
        }
    }
    span
}

impl Timeline {
    /// The dates to draw for a work item.
    pub(super) fn span(&self, item: u64) -> Option<Span> {
        if let Some(held) = self.held.as_ref().filter(|held| held.is_drag) {
            if held.item == item {
                let span = held.data.spans.get(&item)?;
                return Some(moved(span, held.grip, held.days));
            }
            if held.along.contains(&item) {
                let span = held.data.spans.get(&item)?;
                return Some(moved(span, Grip::Whole, held.days));
            }
        }
        self.data.spans.get(&item).cloned()
    }

    pub(super) fn take(
        &mut self,
        item: u64,
        grip: Grip,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.area.read(cx);
        let key = area.index().and_then(|index| index.item(item));
        let key = key.map_or_else(String::new, |it| shown_key(&it.key).to_string());
        self.held = Some(Held {
            item,
            key,
            grip,
            from: at,
            day: self.day_at(at.x),
            days: 0,
            is_drag: false,
            data: self.data.clone(),
            along: HashSet::new(),
            is_dropped: false,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn move_bar(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let day = self.day_at(at.x);
        // Zoomed out, what it takes to be a drag is days. Those don't count.
        let wobble = f64::from(WOBBLE) / self.day_width();
        let wobble = if wobble > 0.5 { wobble } else { 0. };
        let Some(held) = self.held.as_ref().filter(|held| !held.is_dropped) else {
            return;
        };
        let is_drag = held.is_drag || f32::from(at.x - held.from.x).abs() > WOBBLE;
        if !is_drag || (!held.is_drag && !self.can_change(held.item, cx)) {
            return;
        }
        let moved = day - held.day;
        let days = (moved - moved.clamp(-wobble, wobble)).round() as i64;
        if !held.is_drag || days != held.days {
            let steps = self.steps(days, cx);
            // What this person can't change stays.
            let along = steps.iter().map(|step| step.item);
            let along = along.filter(|item| !self.is_fixed(*item, cx)).collect();
            if let Some(held) = &mut self.held {
                (held.is_drag, held.days, held.along) = (true, days, along);
            }
            cx.notify();
        }
        self.pull(at, window, cx);
    }

    /// The edits for the bar in the hand, from the values of now.
    fn steps(&self, days: i64, cx: &App) -> Vec<Step> {
        let Some(held) = &self.held else {
            return Vec::new();
        };
        let from = self.drag_from(&held.data.spans, cx);
        from.map(|from| drag(held.item, held.grip, days, &from))
            .unwrap_or_default()
    }

    /// Scrolls while a bar or a link is held near an edge.
    pub(super) fn pull(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let by = pull(at.x, self.bounds.left(), self.bounds.right()) * FASTEST;
        // Only a link goes to another row.
        let down = match self.is_joining() {
            true => pull(at.y, self.bounds.top(), self.bounds.bottom()) * FASTEST,
            false => 0.,
        };
        if (by == 0. && down == 0.) || self.is_pulling {
            return;
        }
        self.is_pulling = true;
        let started = Instant::now();
        cx.on_next_frame(window, move |this, window, cx| {
            this.is_pulling = false;
            // After a hiccup it doesn't jump.
            let since = started.elapsed().as_secs_f32().clamp(0.004, 0.032);
            if this.held.as_ref().is_some_and(Held::is_moving) {
                this.scroll(by * since, cx);
                this.move_bar(window.mouse_position(), window, cx);
            } else if this.is_joining() {
                this.scroll(by * since, cx);
                this.table
                    .update(cx, |table, cx| table.scroll_by(-down * since, cx));
                this.pull(window.mouse_position(), window, cx);
            }
        });
    }

    pub(super) fn drop_bar(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(held) = self.held.as_ref().filter(|held| !held.is_dropped) else {
            return;
        };
        if !held.is_drag {
            let item = held.item;
            self.held = None;
            return self.open(item, window, cx);
        }
        self.move_bar(at, window, cx);
        let days = self.held.as_ref().map_or(0, |held| held.days);
        let steps = self.steps(days, cx);
        cx.notify();
        if steps.is_empty() {
            self.held = None;
            return;
        }
        if let Some(held) = &mut self.held {
            held.is_dropped = true;
            let item = held.item;
            cx.emit(TimelineEvent::Change { item, steps });
        }
    }

    /// Puts back what is in the hand. `false` when that is nothing.
    pub fn let_go(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.held.take_if(|held| !held.is_dropped).is_some();
        let had = self.joining.take().is_some() || had;
        if had {
            cx.notify();
        }
        had
    }

    /// There are new dates. What was dropped has them now, and what is gone can't be moved.
    pub(super) fn follow_data(&mut self, cx: &mut Context<Self>) {
        let Some(held) = &self.held else { return };
        if held.is_dropped {
            self.held = None;
            return;
        }
        let index = self.area.read(cx).index();
        if index.is_some_and(|index| index.item(held.item).is_none()) {
            let text = format!("{} is gone, so it can't be moved", held.key);
            self.held = None;
            self.say(text, cx);
        }
    }

    pub(super) fn say(&self, text: String, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.say(text, cx));
        });
    }

    /// A click on the line of a work item without dates.
    pub(super) fn place(&mut self, item: u64, x: Pixels, cx: &mut Context<Self>) {
        let day = date(self.day_at(x).floor() as i64);
        let from = self.drag_from(&self.data.spans, cx);
        let Some(from) = from else { return };
        let steps = place(item, day, self.view.zoom, &from);
        if !steps.is_empty() {
            cx.emit(TimelineEvent::Change { item, steps });
        } else if !self.can_stretch(item, cx) {
            self.say("No sprint here".into(), cx);
        }
    }

    pub(super) fn open(&self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.open_item(item, window, cx));
        });
    }

    /// The sprints that the bar in the hand can go to, and the one it is over.
    pub(super) fn zones(&self, cx: &App) -> Vec<(&Sprint, bool)> {
        let Some(held) = self.held.as_ref().filter(|held| held.is_moving()) else {
            return Vec::new();
        };
        let from = self.drag_from(&held.data.spans, cx);
        let goes = from.is_some_and(|from| {
            let facts = from.index.item(held.item);
            facts.is_some_and(|facts| from.goes_by_sprint(facts))
        });
        if !goes {
            return Vec::new();
        }
        let day = self.span(held.item);
        let day = day.and_then(|span| span.start.or(span.end)).map(|it| it.0);
        let open = self.data.sprints.iter().filter(|(_, is_closed)| !is_closed);
        let days = |sprint: &Sprint| self.data.sprint_days.get(&sprint.id).copied();
        let open: Vec<&Sprint> = open
            .map(|(sprint, _)| sprint)
            .filter(|sprint| days(sprint).is_some())
            .collect();
        // Where two overlap, the earliest one gets it.
        let over = open.iter().filter(|sprint| {
            let days = days(sprint).zip(day);
            days.is_some_and(|((first, last), day)| (first..=last).contains(&day))
        });
        let over = over.min_by_key(|sprint| (days(sprint), sprint.id));
        let over = over.map(|sprint| sprint.id);
        let zones = open.into_iter();
        zones.map(|it| (it, Some(it.id) == over)).collect()
    }

    #[cfg(test)]
    pub fn in_hand(&self) -> Option<(u64, i64)> {
        self.held.as_ref().map(|held| (held.item, held.days))
    }
}

/// As wide as something has to be to take it.
pub(super) fn grip_width(bar: f32) -> Pixels {
    px((bar / 4.).min(8.))
}
