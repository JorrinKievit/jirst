//! Dragging a card over a program board. The card in the hand is that of a board.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Instant,
};

use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, DragMoveEvent, Entity, IntoElement,
    ListState, Pixels, Point, SharedString, Subscription, Window, component::ActiveTheme, div,
    point, prelude::*, px,
};
use jirst_core::{edits::Change, facts::Facts};

use super::{Cell, PlanScreen, period, short};
pub(super) use crate::board::card::InHand;
use crate::{
    board::{
        FASTEST,
        card::{Carried, Grip},
        hint as hint_of, pull,
    },
    theme::{ActiveRoles, veil},
};

/// Between two columns. Half of it belongs to each.
const GAP: f32 = 8.;

/// Where things were drawn, in the window.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Drawn {
    pub body: Bounds<Pixels>,
    pub cards: HashMap<u64, Bounds<Pixels>>,
    pub cells: HashMap<Cell, Bounds<Pixels>>,
    pub titles: HashMap<usize, Bounds<Pixels>>,
    pub lanes: HashMap<usize, Bounds<Pixels>>,
}

struct Hand {
    item: u64,
    carried: Entity<Carried>,
    /// Where in the card the pointer has it.
    grip: Point<Pixels>,
    /// What the hint says in the cell it is over, and whether it can go there. Working it out goes
    /// through the whole plan.
    over: RefCell<Option<(Cell, Option<SharedString>, bool)>>,
    _keys: Subscription,
}

/// A card on its way from the hand to its place.
struct Landing {
    item: u64,
    from: Point<Pixels>,
    carried: Entity<Carried>,
    number: usize,
}

#[derive(Default)]
pub struct Dragging {
    hand: Option<Hand>,
    landing: Option<Landing>,
    landings: usize,
    /// Of the frame that is drawn now, and of the one before.
    drawing: Rc<RefCell<Drawn>>,
    pub(super) drawn: Drawn,
    scrolled: Option<Instant>,
    is_scrolling: bool,
}

impl Dragging {
    pub fn is_held(&self) -> bool {
        self.hand.is_some()
    }

    pub(super) fn is_drawn(&self, item: u64) -> bool {
        self.drawing.borrow().cards.contains_key(&item) || self.drawn.cards.contains_key(&item)
    }

    pub fn is_real(&mut self, was: u64, id: u64) {
        if let Some(hand) = self.hand.as_mut().filter(|it| it.item == was) {
            hand.item = id;
        }
        if let Some(landing) = self.landing.as_mut().filter(|it| it.item == was) {
            landing.item = id;
        }
    }

    /// How a card shows while it, or its copy, is somewhere else.
    pub(super) fn strength(&self, item: u64) -> f32 {
        if self.hand.as_ref().is_some_and(|it| it.item == item) {
            return crate::theme::LEFT_BEHIND;
        }
        let is_landing = self.landing.as_ref().is_some_and(|it| it.item == item);
        if is_landing { 0. } else { 1. }
    }
}

/// Lets something take the card in the hand.
pub(super) fn drop_events<E: InteractiveElement>(body: E, cx: &mut Context<PlanScreen>) -> E {
    body.on_drag_move(cx.listener(|_, _: &DragMoveEvent<InHand>, _, cx| cx.notify()))
        .on_drop(cx.listener(|this, _: &InHand, window, cx| this.drop_on_board(window, cx)))
}

impl PlanScreen {
    pub(super) fn program_grip(&self, item: u64, cx: &mut Context<Self>) -> Grip {
        let this = cx.entity();
        let held = self.program.drag.hand.as_ref().map(|it| it.item);
        Grip {
            lift: Rc::new(move |_, at, window, cx| {
                this.update(cx, |this, cx| this.lift(item, at, window, cx))
            }),
            drawn: Rc::new(|_, _| {}),
            is_held: Rc::new(move |id| held == Some(id)),
        }
    }

    fn lift(
        &mut self,
        item: u64,
        grip: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Carried> {
        let content = self.card_content(item, cx);
        let bounds = self.program.drag.drawing.borrow().cards.get(&item).copied();
        let bounds = bounds.or(self.program.drag.drawn.cards.get(&item).copied());
        let carried = cx.new(|_| Carried {
            content,
            is_expanded: false,
            colour: None,
            width: bounds.map_or(px(200.), |it| it.size.width),
            count: 1,
        });
        let this = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                let _ = this.update(cx, |this, cx| this.put_down(window, cx));
            }
        });
        self.program.drag.landing = None;
        self.program.links_of = None;
        self.program.drag.hand = Some(Hand {
            item,
            carried: carried.clone(),
            grip,
            over: RefCell::default(),
            _keys: keys,
        });
        self.program.focus.focus(window, cx);
        cx.notify();
        carried
    }

    /// Ends the drag without a change.
    fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        if let Some(hand) = self.program.drag.hand.take() {
            self.land(&hand, window, cx);
        }
        cx.notify();
    }

    fn land(&mut self, hand: &Hand, window: &Window, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return;
        }
        let drag = &mut self.program.drag;
        drag.landings += 1;
        let number = drag.landings;
        drag.landing = Some(Landing {
            item: hand.item,
            from: window.mouse_position() - hand.grip,
            carried: hand.carried.clone(),
            number,
        });
        let time = cx.theme().motion_tokens().duration_slow;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                let landing = &mut this.program.drag.landing;
                if landing.as_ref().is_some_and(|it| it.number == number) {
                    *landing = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The part of the board that its lanes scroll in.
    fn lanes_view(&self) -> Bounds<Pixels> {
        let (across, down) = (
            self.program.across.bounds(),
            self.program.list.viewport_bounds(),
        );
        Bounds::from_corners(
            point(across.left(), down.top()),
            point(across.right(), down.bottom()),
        )
    }

    /// The column under the pointer, and what is on screen of it.
    fn cell_at(&self, at: Point<Pixels>) -> Option<(Cell, Bounds<Pixels>)> {
        let view = self.lanes_view();
        let close = point(px(GAP / 2.), px(0.));
        let cells = self.program.drag.drawn.cells.iter();
        let mut cells = cells.map(|(cell, bounds)| match cell {
            None => (*cell, *bounds),
            Some(_) => (*cell, bounds.intersect(&view)),
        });
        cells.find(|(_, area)| {
            let wide = Bounds::from_corners(area.origin - close, area.bottom_right() + close);
            !area.is_empty() && wide.contains(&at)
        })
    }

    fn drop_on_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hand) = self.program.drag.hand.take() else {
            return;
        };
        let target = self.cell_at(window.mouse_position()).map(|it| it.0);
        self.land(&hand, window, cx);
        self.program.selected = Some(hand.item);
        if let Some(target) = target.filter(|it| self.cell_of(hand.item) != Some(*it)) {
            let team = match target {
                Some((lane, _)) => self.team_at(lane),
                None => self.team_now(hand.item, cx),
            };
            self.move_on_board(hand.item, team, target.map(|it| it.1), cx);
        }
        cx.notify();
    }

    /// What letting go here does.
    fn hint_for(&self, item: u64, cell: Cell, cx: &App) -> Option<SharedString> {
        let Some((lane, column)) = cell else {
            return Some(match self.has_to_stay(item, cx) {
                true => "Ends with its version".into(),
                false => "Takes it off the board".into(),
            });
        };
        let shown = self.program.shown.as_ref()?;
        let days = *shown.days.get(column)?;
        let opened = self.opened.as_ref()?;
        let level = |item: &Facts| {
            let kind = item.first("issuetype")?;
            let names = self.area.read(cx).names()?;
            names.levels().get(&*kind.id).copied()
        };
        if opened.index.item(item).and_then(level).unwrap_or_default() > 0 {
            return Some(format!("Ends {}", short(days.1)).into());
        }
        let team = self.team_at(lane);
        let sprints = team
            .as_deref()
            .map(|team| self.sprint_names(team, column, cx));
        let sprints = sprints.unwrap_or_default();
        match sprints.len() {
            0 => Some(period(days).into()),
            // It is at the top of the column, with its capacity, and the hint would hide that.
            1 => None,
            // The one with room.
            _ => {
                let change = self.change_to(item, team, Some(column), cx)?;
                let field = self.area.read(cx).names()?.sprint_field()?;
                let mut steps = change.steps.iter().filter_map(|step| match &step.change {
                    Change::Field { field: it, to, .. } if it == field => to["name"].as_str(),
                    _ => None,
                });
                // Without an open one it gets the days.
                let sprint = steps.next().map(|it| it.to_string().into());
                sprint.or_else(|| Some(period(days).into()))
            }
        }
    }

    fn scroll_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = window.mouse_position();
        let program = &self.program;
        let (view, body) = (self.lanes_view(), program.drag.drawn.body);
        let unplanned = program.drag.drawn.cells.get(&None);
        let is_unplanned = unplanned.is_some_and(|it| it.contains(&at));
        let state: ListState = match is_unplanned {
            true => program.unplanned.clone(),
            false => program.list.clone(),
        };
        // At the end there is nothing to scroll.
        let can = |pull: f32, scrolled: Pixels, end: Pixels| {
            let can = if pull < 0. {
                scrolled > px(0.)
            } else {
                scrolled < end
            };
            if can { pull } else { 0. }
        };
        let across = program.across.clone();
        let sideways = match is_unplanned || !body.contains(&at) {
            true => 0.,
            false => can(
                pull(at.x, view.left(), view.right()),
                -across.offset().x,
                across.max_offset().x,
            ),
        };
        let down = {
            let area = state.viewport_bounds();
            let pull = pull(at.y, area.top(), area.bottom());
            let scrolled = -state.scroll_px_offset_for_scrollbar().y;
            can(pull, scrolled, state.max_offset_for_scrollbar().y)
        };
        if sideways == 0. && down == 0. {
            self.program.drag.scrolled = None;
            return;
        }
        // The pointer can move several times in a frame.
        if std::mem::replace(&mut self.program.drag.is_scrolling, true) {
            return;
        }
        let this = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = this.update(cx, |this, cx| {
                let drag = &mut this.program.drag;
                drag.is_scrolling = false;
                if drag.hand.is_none() {
                    return;
                }
                let now = Instant::now();
                let since = drag.scrolled.replace(now);
                let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
                // After a hiccup it doesn't jump.
                let step = |pull: f32| px(pull * FASTEST * since.clamp(0.004, 0.032));
                let was = across.offset();
                let x = (was.x - step(sideways)).clamp(-across.max_offset().x, px(0.));
                across.set_offset(point(x, was.y));
                state.scroll_by(step(down));
                cx.notify();
            });
        });
    }

    /// Everything about dragging that lies over the board. Call it before the cards are drawn.
    pub(super) fn program_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.program.drag.drawn = self.program.drag.drawing.take();
        // Dropped outside the board.
        if self.program.drag.is_held() && !cx.has_active_drag() {
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.put_down(window, cx));
            });
        }
        if self.program.drag.is_held() {
            self.scroll_program(window, cx);
        }
        let drag = &self.program.drag;
        let origin = drag.drawn.body.origin;
        let mut layer = Vec::new();
        if let Some(hand) = &drag.hand
            && let Some((cell, area)) = self.cell_at(window.mouse_position())
        {
            let roles = cx.roles();
            let at = area.origin - origin;
            let mut over = hand.over.borrow_mut();
            let (_, hint, takes_it) = match over.take().filter(|it| it.0 == cell) {
                Some(known) => over.insert(known),
                None => over.insert((
                    cell,
                    self.hint_for(hand.item, cell, cx),
                    cell.is_some() || !self.has_to_stay(hand.item, cx),
                )),
            };
            let is_there = self.cell_of(hand.item) == Some(cell);
            let hint = hint.clone().filter(|_| !is_there);
            let hint = hint.map(|it| hint_of(it, cx));
            let target = div()
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(area.size.width)
                .h(area.size.height)
                .rounded(cx.theme().radius_lg)
                .map(|it| match *takes_it {
                    true => it.border_2().border_color(roles.accent_text),
                    false => it.bg(veil(cx)),
                })
                .children(hint);
            layer.push(target.into_any_element());
        }
        if let Some(landing) = &drag.landing
            && let Some(to) = drag.drawn.cards.get(&landing.item)
        {
            let (from, to) = (landing.from - origin, to.origin - origin);
            let motion = cx.theme().motion_tokens();
            let easing = motion.easing_enter.clone();
            let flight = Animation::new(motion.duration_slow);
            let flight = flight.with_easing(move |time| easing.sample(time));
            let card = div().absolute().child(landing.carried.clone());
            let card = card.with_animation(("landing", landing.number), flight, move |card, at| {
                let place = from + (to - from) * at;
                card.left(place.x).top(place.y)
            });
            layer.push(card.into_any_element());
        }
        let has_lines = self.view.program.all_late || !self.view.program.lines.is_empty();
        if drag.hand.is_none() && drag.landing.is_none() && !has_lines {
            return layer;
        }
        // The cards can have moved since the frame that this one was drawn with.
        let (now, before, area) = (drag.drawing.clone(), drag.drawn.clone(), cx.entity_id());
        let check = gpui_kit::canvas(
            move |_, window, _| {
                if *now.borrow() != before {
                    window.on_next_frame(move |_, cx| cx.notify(area));
                }
            },
            |_, _, _, _| {},
        );
        layer.push(check.absolute().size_0().into_any_element());
        layer
    }

    // Where things are drawn.

    /// The selected card can be out of view after a key.
    pub(super) fn drew_card(
        &self,
        item: u64,
        is_selected: bool,
        cx: &mut Context<Self>,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let drawing = self.program.drag.drawing.clone();
        let this = cx.weak_entity();
        let reveals = is_selected && self.program.revealing == Some(item);
        move |bounds, window, cx| {
            drawing.borrow_mut().cards.insert(item, bounds);
            if reveals {
                let this = this.clone();
                window.defer(cx, move |_, cx| {
                    let _ = this.update(cx, |this, cx| this.bring_into_view(item, bounds, cx));
                });
            }
        }
    }

    fn bring_into_view(&mut self, item: u64, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.program.revealing = None;
        let Some(cell) = self.cell_of(item) else {
            return;
        };
        let (state, view) = match cell {
            None => {
                let state = self.program.unplanned.clone();
                let view = state.viewport_bounds();
                (state, view)
            }
            Some(_) => (self.program.list.clone(), self.lanes_view()),
        };
        // How far to go, with some room for the ring.
        let by = |start: Pixels, end: Pixels, first: Pixels, last: Pixels| {
            if start - px(4.) < first {
                start - px(4.) - first
            } else {
                (end + px(4.) - last).max(px(0.))
            }
        };
        let down = by(bounds.top(), bounds.bottom(), view.top(), view.bottom());
        if down != px(0.) {
            state.scroll_by(down);
        }
        if cell.is_some() {
            let aside = by(bounds.left(), bounds.right(), view.left(), view.right());
            let across = &self.program.across;
            let was = across.offset();
            let x = (was.x - aside).clamp(-across.max_offset().x, px(0.));
            across.set_offset(point(x, was.y));
        }
        cx.notify();
    }

    pub(super) fn drew_program(&self) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawing = self.program.drag.drawing.clone();
        move |bounds| drawing.borrow_mut().body = bounds
    }

    pub(super) fn drew_cell(&self, cell: Cell) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawing = self.program.drag.drawing.clone();
        move |bounds| {
            drawing.borrow_mut().cells.insert(cell, bounds);
        }
    }

    pub(super) fn drew_title(&self, column: usize) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawing = self.program.drag.drawing.clone();
        move |bounds| {
            drawing.borrow_mut().titles.insert(column, bounds);
        }
    }

    pub(super) fn drew_lane(&self, lane: usize) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawing = self.program.drag.drawing.clone();
        move |bounds| {
            drawing.borrow_mut().lanes.insert(lane, bounds);
        }
    }

    /// The items that have a place on the board now.
    pub(super) fn on_columns(&self) -> HashSet<u64> {
        let shown = self.program.shown.iter();
        let cells = shown.flat_map(|it| &it.placed.lanes).flat_map(|it| &it.1);
        cells.flatten().copied().collect()
    }
}
