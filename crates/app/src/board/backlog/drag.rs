//! Dragging rows to another place or list. Every line has a known place, so where a drop goes is
//! worked out and not measured.

use std::{
    cell::Cell,
    collections::HashSet,
    env,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, IntoElement, Pixels, Point, Render, SharedString,
    Subscription, Window,
    base::TestSupportExt,
    component::{ActiveTheme, h_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{ListKind, Spot},
    board::BoardKind,
};

use super::{BoardArea, Line, Shown};
use crate::{
    board::{
        FASTEST,
        card::{shown_key, summary, work_type},
        pull,
    },
    shell::thousands,
    theme::{ActiveRoles, lifted_shadow},
    ui::WorkType,
};

/// The value of a drag. What is in the hand is in the board area.
pub struct RowInHand;

/// Rows in the hand.
pub struct Hand {
    /// With the sub-tasks that are folded in them.
    items: Vec<u64>,
    /// Without those.
    pub(super) rows: Vec<u64>,
    pub all: HashSet<u64>,
    /// The slowest frame, how many took too long, and how many there were.
    frames: Rc<Cell<(Duration, u32, u32)>>,
    _keys: Subscription,
}

/// What is under the pointer.
pub struct Carried {
    key: SharedString,
    summary: SharedString,
    work_type: WorkType,
    grip: Point<Pixels>,
    count: usize,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let number = (self.count > 1).then(|| {
            h_flex()
                .h_5()
                .min_w_5()
                .px_1p5()
                .flex_shrink_0()
                .justify_center()
                .rounded_full()
                .bg(roles.accent)
                .text_color(roles.on_accent)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(thousands(self.count as u64))
        });
        let row = h_flex()
            .h_8()
            .max_w(px(360.))
            .px_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(roles.text)
            .child(self.work_type.icon(cx).size_4().flex_shrink_0())
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(self.key.clone()),
            )
            .child(div().min_w_0().truncate().child(self.summary.clone()))
            .children(number);
        // A row can be as wide as the window. This is small, so it hangs at the pointer. The round
        // ends of the line that shows the place stay free.
        div()
            .pl(self.grip.x + px(12.))
            .pt(self.grip.y + px(8.))
            .child(row)
    }
}

/// Where a drop would go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::board) struct Aim {
    pub at: usize,
    pub list: ListKind,
    pub spot: Spot,
    /// Where on the page the line is.
    pub y: f32,
}

impl Shown {
    /// What a drop at this height of the window of the list means. The name on top is that of its
    /// list, and not of the row behind it.
    pub(in crate::board) fn aim_in_view(&self, y: f32) -> Option<Aim> {
        let Some(at) = self.stuck().filter(|_| y < super::list::STUCK) else {
            return self.aim(self.scrolled() + y);
        };
        let lines = self.lines_of(at);
        Some(Aim {
            at,
            list: self.list(at)?.kind,
            // A folded one has only its name.
            spot: if lines.len() == 1 {
                Spot::Bottom
            } else {
                Spot::Top
            },
            y: self.tops[lines.start + 1],
        })
    }

    /// What a drop at this height of the page means.
    pub(in crate::board) fn aim(&self, y: f32) -> Option<Aim> {
        let at = self.line_at(y.max(0.))?;
        let line = self.lines[at];
        let list = line.list();
        let here = self.list(list)?;
        let is_above = y < (self.tops[at] + self.tops[at + 1]) / 2.;
        // Of a row with its open sub-tasks.
        let end_of = |row: usize| {
            let mut below = self.lines[at..].iter();
            let is_in = |line: &Line| matches!(line, Line::Row(_, it) | Line::Subtask(_, it, _) if *it == row);
            let count = below.position(|line| !is_in(line));
            self.tops[count.map_or(self.lines.len(), |count| at + count)]
        };
        let lines = self.lines_of(list);
        // Below the last row, or below the name of a folded list.
        let is_row = |line: &Line| matches!(line, Line::Row(..) | Line::Subtask(..));
        let last = self.lines[lines.clone()].iter().rposition(is_row);
        let bottom = self.tops[lines.start + last.unwrap_or(0) + 1];
        let (spot, y) = match line {
            Line::Head(_) if lines.len() == 1 => (Spot::Bottom, bottom),
            Line::Head(_) => (Spot::Top, self.tops[lines.start + 1]),
            Line::Row(_, row) if is_above => (Spot::Before(here.rows.get(row)?.id), self.tops[at]),
            Line::Row(_, row) | Line::Subtask(_, row, _) => {
                (Spot::After(here.rows.get(row)?.id), end_of(row))
            }
            Line::Nothing(_) | Line::Form(_) | Line::New(_) => (Spot::Bottom, bottom),
        };
        let list = here.kind;
        Some(Aim {
            at: line.list(),
            list,
            spot,
            y,
        })
    }
}

impl BoardArea {
    /// Whether a row is in the hand.
    pub(in crate::board) fn holds_row(&self, item: u64) -> bool {
        let hand = self.rows_in_hand.as_ref();
        hand.is_some_and(|hand| hand.all.contains(&item))
    }

    /// Takes a row in the hand, with the others that are selected.
    pub(in crate::board) fn lift_row(
        &mut self,
        item: u64,
        grip: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Entity<Carried> {
        self.hide_plus();
        let is_several = self.selected().len() > 1 && self.selected().contains(&item);
        let rows = match is_several {
            true => self.selected_rows(),
            false => vec![item],
        };
        let count = rows.len();
        let items = self.with_folded(&rows);
        let known = self.index.as_ref().zip(self.names.as_ref());
        let facts = known.and_then(|(index, names)| Some((index.item(item)?, names)));
        let about = facts
            .map(|(item, names)| (shown_key(&item.key), summary(item), work_type(item, names)));
        let (key, summary, work_type) = about.unwrap_or((
            SharedString::default(),
            SharedString::default(),
            WorkType::Other,
        ));
        let area = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                let _ = area.update(cx, |this, cx| this.put_rows_back(window, cx));
            }
        });
        self.rows_in_hand = Some(Hand {
            all: items.iter().copied().collect(),
            items,
            rows,
            frames: Rc::default(),
            _keys: keys,
        });
        cx.notify();
        cx.new(|_| Carried {
            key,
            summary,
            work_type,
            grip,
            count,
        })
    }

    /// With the sub-tasks that are folded in these rows. On a kanban board each has a status of its
    /// own, and Jira takes them along only while they are folded.
    pub(super) fn with_folded(&self, rows: &[u64]) -> Vec<u64> {
        let Some(open) = &self.open else {
            return rows.to_vec();
        };
        let is_kanban = open
            .settings
            .as_ref()
            .is_some_and(|it| it.kind == BoardKind::Kanban);
        if !is_kanban {
            return rows.to_vec();
        }
        let lists = open.backlog.page.iter().flat_map(|page| &page.lists);
        let all = lists.flat_map(|list| &list.rows);
        let folded = all.filter(|row| {
            rows.contains(&row.id) && !open.view.backlog.open_parents.contains(&row.id)
        });
        let subtasks: Vec<u64> = folded.flat_map(|row| row.subtasks.clone()).collect();
        let mut seen = HashSet::new();
        let mut all: Vec<u64> = rows.iter().copied().chain(subtasks).collect();
        all.retain(|id| seen.insert(*id));
        all
    }

    /// Ends the drag without a change.
    pub(in crate::board) fn put_rows_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        self.rows_in_hand = None;
        self.boundary = None;
        self.show_news(cx);
    }

    /// Shows what came in during the drag.
    pub(in crate::board) fn show_news(&mut self, cx: &mut Context<Self>) {
        self.scrolled_rows = None;
        if std::mem::take(&mut self.has_row_news) {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn aim_rows(&self, window: &Window) -> Option<Aim> {
        let shown = &self.open.as_ref()?.backlog;
        let at = window.mouse_position();
        if !shown.scroll.bounds().contains(&at) {
            return None;
        }
        shown.aim_in_view(f32::from(at.y - shown.scroll.bounds().top()))
    }

    pub(in crate::board) fn drop_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hand) = self.rows_in_hand.take() else {
            return;
        };
        if env::var_os("JIRST_TIMING").is_some() {
            let (slowest, slow, all) = hand.frames.get();
            let slowest = slowest.as_secs_f32() * 1000.;
            println!("drag: {all} frames, slowest {slowest:.1} ms, {slow} over 16.7 ms");
        }
        // The place that the line showed, before news from the drag moves the rows.
        if let Some(aim) = self.aim_rows(window) {
            self.move_items(&hand.items, aim.list, aim.spot, cx);
        }
        self.show_news(cx);
    }

    /// Scrolls the page while something is held near its top or bottom.
    fn scroll_rows_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let shown = &open.backlog;
        let view = shown.scroll.bounds();
        let pull = pull(window.mouse_position().y, view.top(), view.bottom());
        let (scrolled, most) = (shown.scrolled(), f32::from(shown.scroll.max_offset().y));
        let can = if pull < 0. {
            scrolled > 0.
        } else {
            scrolled < most
        };
        if pull == 0. || !can {
            self.scrolled_rows = None;
            return;
        }
        let area = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = area.update(cx, |this, cx| {
                if this.rows_in_hand.is_none() && this.boundary.is_none() {
                    return;
                }
                let now = Instant::now();
                let since = this.scrolled_rows.replace(now);
                let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
                let Some(open) = &this.open else { return };
                // After a hiccup it doesn't jump, and several calls in a frame count once.
                let step = pull * FASTEST * since.min(0.032);
                let shown = &open.backlog;
                let most = f32::from(shown.scroll.max_offset().y);
                shown.scroll_to((shown.scrolled() + step).min(most));
                cx.notify();
            });
        });
    }

    /// Where the rows in the hand would go, drawn over the page.
    pub(in crate::board) fn row_drag_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.rows_in_hand.is_none() && self.boundary.as_ref().is_none_or(|it| it.by_key) {
            return Vec::new();
        }
        if !cx.has_active_drag() {
            // Dropped outside the page.
            let area = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = area.update(cx, |this, cx| this.put_rows_back(window, cx));
            });
            return Vec::new();
        }
        self.scroll_rows_at_edges(window, cx);
        let (Some(open), Some(hand)) = (&self.open, &self.rows_in_hand) else {
            return Vec::new();
        };
        let mut layer = Vec::new();
        let (shown, roles) = (&open.backlog, cx.roles());
        if let Some(aim) = self.aim_rows(window) {
            let lines = shown.lines_of(aim.at);
            let scrolled = shown.scrolled();
            let height = f32::from(shown.scroll.bounds().size.height);
            let top = (shown.tops[lines.start] + super::list::GAP - scrolled).max(0.);
            let bottom = (shown.tops[lines.end] - scrolled).min(height);
            let edge = div()
                .absolute()
                .left_2()
                .right_2()
                .top(px(top))
                .h(px((bottom - top).max(0.)))
                .rounded(cx.theme().radius_lg)
                .border_2()
                .border_color(roles.accent_text);
            let is_ranked = shown.page.as_ref().is_some_and(|page| page.is_ranked);
            let is_same = || {
                hand.items
                    .iter()
                    .all(|id| self.list_of(*id).is_some_and(|it| it.kind == aim.list))
            };
            layer.push(match !is_ranked && is_same() {
                // A drop here changes nothing.
                true => {
                    let text = crate::board::drag::hint("Ordered by the board's filter".into(), cx);
                    let place = div().absolute().left_0().right_0().top(px(top));
                    place.child(text).into_any_element()
                }
                false => edge.into_any_element(),
            });
            let from = if shown.stuck().is_some() {
                super::list::STUCK
            } else {
                0.
            };
            let y = aim.y - scrolled;
            if is_ranked && y >= from && y <= height {
                let end = || {
                    let end = div().absolute().top(px(-3.)).size_2().rounded_full();
                    end.bg(roles.accent_text)
                };
                let line = div()
                    .id("drop-line")
                    .absolute()
                    .left_4()
                    .right_4()
                    .top(px(y - 1.))
                    .h(px(2.))
                    .bg(roles.accent_text)
                    .child(end().left(px(-4.)))
                    .child(end().right(px(-4.)));
                layer.push(line.test_support().into_any_element());
            }
        }
        let (frames, started) = (hand.frames.clone(), Instant::now());
        let check = gpui_kit::canvas(
            |_, _, _| {},
            move |_, _, _, _| {
                let (slowest, slow, all) = frames.get();
                let time = started.elapsed();
                let slow = slow + u32::from(time > Duration::from_micros(16_700));
                frames.set((slowest.max(time), slow, all + 1));
            },
        );
        layer.push(check.absolute().size_0().into_any_element());
        layer
    }
}
