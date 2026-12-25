//! Dragging cards: what is in the hand, where it can go, and what a drop does.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    env,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    Animation, AnimationExt, AnyElement, Bounds, Context, CursorStyle, Entity, FontWeight,
    IntoElement, Pixels, Point, Role, SharedString, Subscription, Window,
    base::TestSupportExt,
    component::{ActiveTheme, h_flex, v_flex},
    div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    board::{self, Board, Swimlanes, Target},
    edits::{self, Transition},
    facts::{Facts, Index},
    jql::Names,
};

use super::{
    BoardArea, BoardEvent, Open, card,
    card::{Carried, Grip, shown_key},
    moves::{Place, cell, place_of},
};
use crate::{shell::thousands, theme::ActiveRoles};

/// Close to an edge, a card in the hand scrolls what is under it. Faster when it's closer.
const EDGE: f32 = 80.;
/// Pixels per second, at the edge itself.
pub const FASTEST: f32 = 1400.;
/// Between two columns. Half of it belongs to each, so a card is never over nothing there.
const GAP: f32 = 8.;
/// Below each card.
const BELOW: f32 = 6.;

/// Which end of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Top,
    Bottom,
}

/// Where things were drawn, in the window.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Drawn {
    body: Bounds<Pixels>,
    cards: HashMap<u64, Bounds<Pixels>>,
    /// The sub-tasks that show in a card.
    subtasks: HashMap<u64, Bounds<Pixels>>,
    /// By lane and column.
    troughs: HashMap<(usize, usize), Bounds<Pixels>>,
}

/// Where the card in the hand can go.
enum Moves {
    /// Jira is asked.
    Asking,
    Known(Vec<Transition>),
    /// Why Jirst doesn't know.
    Failed(String),
}

/// Another card that goes along with the one in the hand, because both are selected.
struct Along {
    item: u64,
    key: String,
    status: String,
    moves: Moves,
}

/// A card in the hand.
struct Hand {
    item: u64,
    key: String,
    /// The id of the status it shows.
    status: String,
    moves: Moves,
    /// The card it was taken from, for a sub-task that isn't a card of its own.
    parent: Option<u64>,
    /// The column and place where it still waited for Jira's answer.
    waited: Option<(usize, edits::Place)>,
    /// The others, in their order on the board.
    along: Vec<Along>,
    /// The ids of all of them, in that order too.
    order: Vec<u64>,
    all: Rc<HashSet<u64>>,
    carried: Entity<Carried>,
    /// Where in the card the pointer has it.
    grip: Point<Pixels>,
    /// The slowest frame, how many took too long, and how many there were.
    frames: Rc<Cell<(Duration, u32, u32)>>,
    _keys: Subscription,
}

/// A dropped card that isn't saved yet: Jira is asked where it can go, or someone is filling in
/// the form of the move. It shows in its new column.
struct Waiting {
    item: u64,
    key: String,
    board: String,
    column: usize,
    /// Until Jira says how to get to the status with this id.
    asks_for: Option<String>,
    place: Option<edits::Place>,
}

/// A card on its way from the hand to its place.
struct Landing {
    item: u64,
    from: Point<Pixels>,
    carried: Entity<Carried>,
    /// So that the next one starts at its own beginning.
    number: usize,
}

#[derive(Default)]
pub(super) struct Dragging {
    hand: Option<Hand>,
    waiting: Vec<Waiting>,
    landing: Option<Landing>,
    landings: usize,
    pub(super) drawn: Rc<RefCell<Drawn>>,
    /// News that came in during the drag, which would have moved the cards.
    has_news: bool,
    /// When the board scrolled last under a card at its edge.
    scrolled: Option<Instant>,
    is_scrolling: bool,
}

impl Dragging {
    /// A card in the hand or on its way can be one that Jira just gave its real id.
    pub(super) fn is_real(&mut self, was: u64, id: u64, key: &str) {
        if let Some(hand) = &mut self.hand
            && let Some(at) = hand.order.iter().position(|it| *it == was)
        {
            hand.order[at] = id;
            hand.all = Rc::new(hand.order.iter().copied().collect());
            if hand.item == was {
                (hand.item, hand.key) = (id, key.into());
            }
            for along in hand.along.iter_mut().filter(|it| it.item == was) {
                (along.item, along.key) = (id, key.into());
            }
        }
        for waits in self.waiting.iter_mut().filter(|it| it.item == was) {
            (waits.item, waits.key) = (id, key.into());
        }
        if let Some(landing) = self.landing.as_mut().filter(|it| it.item == was) {
            landing.item = id;
        }
    }
}

/// What a drop here would do.
struct Aim {
    lane: usize,
    column: usize,
    /// The part of the column that is on screen.
    area: Bounds<Pixels>,
    /// What each status of the column takes.
    targets: Vec<(String, Target)>,
    /// The one under the pointer.
    target: usize,
    place: Option<edits::Place>,
    /// Shows that place.
    line: Option<Bounds<Pixels>>,
    /// Whether this is about the sub-tasks in their card.
    in_card: bool,
}

/// The part of a scrolling area where a card in the hand scrolls it: -1 to 1.
pub fn pull(at: Pixels, start: Pixels, end: Pixels) -> f32 {
    let edge = px(EDGE).min((end - start) * 0.2);
    if edge <= px(0.) {
        return 0.;
    }
    let before = ((start + edge - at) / edge).clamp(0., 1.);
    let after = ((at - end + edge) / edge).clamp(0., 1.);
    after - before
}

/// What going to one status does.
fn target_of(status: &str, moves: &Moves, now_in: &str) -> Target {
    let column = board::Column {
        name: String::new(),
        statuses: vec![status.into()],
        min: None,
        max: None,
    };
    let known = match moves {
        Moves::Known(all) => Some(all.as_slice()),
        _ => None,
    };
    let mut targets = board::targets(&column, known, now_in);
    targets
        .pop()
        .map_or(Target::NotAllowed, |(_, target)| target)
}

/// How many of the cards in the hand can go to a status.
#[derive(Default)]
struct Count {
    can: usize,
    asking: usize,
}

impl Hand {
    fn each(&self) -> impl Iterator<Item = (u64, &str, &str, &Moves)> {
        let first = (self.item, &*self.key, &*self.status, &self.moves);
        let along = self.along.iter();
        let along = along.map(|it| (it.item, &*it.key, &*it.status, &it.moves));
        std::iter::once(first).chain(along)
    }

    /// Jirst doesn't know where any of them can go.
    fn has_failed(&self) -> bool {
        self.each().all(|(.., it)| matches!(it, Moves::Failed(_)))
    }

    fn count(&self, status: &str) -> Count {
        let mut count = Count::default();
        for (_, _, now_in, moves) in self.each() {
            match target_of(status, moves, now_in) {
                Target::Here | Target::Status { .. } => count.can += 1,
                Target::Unknown if matches!(moves, Moves::Asking) => count.asking += 1,
                Target::Unknown | Target::NotAllowed => {}
            }
        }
        count
    }

    /// What each status of a column takes. Of several cards, what the most willing one does.
    fn targets(&self, column: &board::Column) -> Vec<(String, Target)> {
        let best = |status: &String| {
            let mut best = Target::NotAllowed;
            for (_, _, now_in, moves) in self.each() {
                let target = target_of(status, moves, now_in);
                let rank = |it: &Target| match it {
                    Target::NotAllowed => 0,
                    Target::Unknown => 1,
                    Target::Here => 2,
                    Target::Status { .. } => 3,
                };
                if rank(&target) > rank(&best) {
                    best = target;
                }
                if rank(&best) == 3 {
                    break;
                }
            }
            (status.clone(), best)
        };
        column.statuses.iter().map(best).collect()
    }

    /// What to say about a status that not all of them can go to.
    fn some_can(&self, status: &str) -> Option<SharedString> {
        let all = self.along.len() + 1;
        let count = (all > 1).then(|| self.count(status))?;
        match count {
            Count { asking: 1.., .. } => Some("Asking Jira…".into()),
            Count { can, .. } if can == 0 || can == all => None,
            Count { can, .. } => {
                let (can, all) = (thousands(can as u64), thousands(all as u64));
                Some(format!("{can} of {all} can go here").into())
            }
        }
    }
}

/// Before which of these the pointer is. Only those in view have bounds, and with none in view
/// nobody can see where a card would go.
fn slot(ids: &[u64], bounds: impl Fn(u64) -> Option<Bounds<Pixels>>, y: Pixels) -> Option<usize> {
    let mut last = None;
    for (at, id) in ids.iter().enumerate() {
        match bounds(*id) {
            Some(bounds) if bounds.center().y > y => return Some(at),
            Some(_) => last = Some(at + 1),
            None if last.is_some() => break,
            None => {}
        }
    }
    last
}

/// The place between the cards before and after `at`. Only those that `counts` decide a place.
/// `items` are those that go there. `None` when they are there already, next to each other.
fn between(
    ids: &[u64],
    at: usize,
    items: &HashSet<u64>,
    counts: impl Fn(u64) -> bool,
) -> Option<edits::Place> {
    let counts = |id: &&u64| !items.contains(id) && counts(**id);
    let around = |at: usize| {
        let above = ids[..at].iter().rev().find(counts).copied();
        (above, ids[at..].iter().find(counts).copied())
    };
    let was = ids.iter().position(|id| items.contains(id));
    let was = was.filter(|was| {
        let together = ids[*was..].iter().take_while(|id| items.contains(id));
        together.count() == items.len()
    });
    if was.is_some_and(|was| around(was) == around(at)) {
        return None;
    }
    match around(at) {
        (_, Some(below)) => Some(edits::Place::Before(below)),
        (Some(above), None) => Some(edits::Place::After(above)),
        (None, None) => None,
    }
}

fn is_subtask(item: &Facts, names: &Names) -> bool {
    let kind = item.first("issuetype");
    kind.and_then(|kind| names.work_type(&kind.id))
        .is_some_and(|kind| kind.is_subtask)
}

/// Whether the rank of one says something about the place of the other. Sub-tasks stay with
/// their parent, so only their siblings do.
fn ranks_with<'a>(item: u64, index: &'a Index, names: &'a Names) -> impl Fn(u64) -> bool + 'a {
    let family = move |id| {
        let item = index.item(id)?;
        let parent = item.first("parent").map(|parent| parent.id.clone());
        Some(parent.filter(|_| is_subtask(item, names)))
    };
    let own = family(item);
    move |other| own.is_some() && family(other) == own
}

/// Shows a card where it was dropped.
fn put(board: &mut Board, waiting: &Waiting) {
    let Some(Place { lane, column, at }) = place_of(board, waiting.item) else {
        return;
    };
    let cells = &mut board.lanes[lane].cells;
    // A sub-task stays in its card.
    if cells[column][at].id != waiting.item || waiting.column >= cells.len() {
        return;
    }
    let card = cells[column].remove(at);
    let to = &mut cells[waiting.column];
    let find = |id: u64| to.iter().position(|card| card.id == id);
    let at = match waiting.place {
        Some(edits::Place::Before(id)) => find(id),
        Some(edits::Place::After(id)) => find(id).map(|at| at + 1),
        None => None,
    };
    to.insert(at.unwrap_or(to.len()), card);
    for (column, by) in [(column, -1), (waiting.column, 1)] {
        let head = &mut board.columns[column];
        for count in [&mut head.total, &mut head.shown] {
            *count = count.saturating_add_signed(by);
        }
    }
}

impl Open {
    /// The part of the board that its columns scroll in. It has room around them.
    fn view(&self) -> Bounds<Pixels> {
        match self.view.swimlanes {
            Swimlanes::None => self.scroll.bounds(),
            _ => self.lanes.list.viewport_bounds(),
        }
    }

    /// What is on screen of each column, or of each column in each lane.
    fn areas(&self, drawn: &Drawn) -> Vec<((usize, usize), Bounds<Pixels>)> {
        let (across, down) = (self.scroll.bounds(), self.view());
        let areas = drawn.troughs.iter().filter_map(|(at, trough)| {
            let left = trough.left().max(across.left());
            let right = trough.right().min(across.right());
            let top = trough.top().max(down.top());
            let bottom = trough.bottom().min(down.bottom());
            let is_seen = right - left > px(1.) && bottom - top > px(1.);
            let area = Bounds::from_corners(point(left, top), point(right, bottom));
            is_seen.then_some((*at, area))
        });
        areas.collect()
    }

    /// The part of a column below its name. In a swimlane that is all of it.
    fn below_name(&self, column: usize, area: Bounds<Pixels>) -> Bounds<Pixels> {
        let list = self.columns.get(column).map(|it| it.list.viewport_bounds());
        let top = list.filter(|_| self.view.swimlanes == Swimlanes::None);
        let top = top.map(|list| list.top());
        let top = top.filter(|top| area.top() < *top && *top < area.bottom());
        let start = point(area.left(), top.unwrap_or(area.top()));
        Bounds::from_corners(start, area.bottom_right())
    }
}

impl BoardArea {
    pub(super) fn is_dragging(&self) -> bool {
        self.dragging.hand.is_some()
    }

    /// Whether this one is in the hand, on its own or with others.
    pub fn is_held(&self, item: u64) -> bool {
        let hand = self.dragging.hand.as_ref();
        hand.is_some_and(|hand| hand.all.contains(&item))
    }

    pub fn in_hand(&self) -> Option<u64> {
        self.dragging.hand.as_ref().map(|hand| hand.item)
    }

    /// What makes this card something you can pick up.
    pub(super) fn grip(&self, card: u64, cx: &mut Context<Self>) -> Grip {
        let area = cx.entity();
        let drawn = self.dragging.drawn.clone();
        let held = self.dragging.hand.as_ref().map(|hand| hand.all.clone());
        Grip {
            lift: Rc::new(move |subtask, at, window, cx| {
                area.update(cx, |this, cx| this.lift(card, subtask, at, window, cx))
            }),
            drawn: Rc::new(move |subtask, bounds| {
                drawn.borrow_mut().subtasks.insert(subtask, bounds);
            }),
            is_held: Rc::new(move |id| held.as_ref().is_some_and(|all| all.contains(&id))),
        }
    }

    /// How a card shows while it, or its copy, is somewhere else.
    pub(super) fn strength(&self, card: u64) -> f32 {
        if self.is_held(card) {
            return crate::theme::LEFT_BEHIND;
        }
        let is_landing = self
            .dragging
            .landing
            .as_ref()
            .is_some_and(|it| it.item == card);
        if is_landing { 0. } else { 1. }
    }

    /// Takes a card or a sub-task in it in the hand.
    fn lift(
        &mut self,
        card: u64,
        subtask: Option<u64>,
        grip: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Carried> {
        let item = subtask.unwrap_or(card);
        self.dragging.landing = None;
        // It waited for Jira's answer where it was dropped before. This drop is the one that counts.
        let waited = self.dragging.waiting.iter().find(|it| it.item == item);
        let waited = waited.and_then(|it| Some((it.column, it.place?)));
        let open = self.open.as_ref();
        let several = open.filter(|open| open.selection.is_several() && open.selection.has(item));
        let mut order = several.map_or(vec![item], Open::selected_in_order);
        if !order.contains(&item) {
            order = vec![item];
        }
        for item in &order {
            self.dragging.has_news |= self.moved(*item);
        }
        let width = self.dragging.drawn.borrow().cards.get(&card).copied();
        let width = width.map_or(px(super::NARROWEST), |bounds| bounds.size.width);
        let shown = self.board().and_then(|board| {
            let place = place_of(board, card)?;
            let shown = &cell(board, place.lane, place.column)[place.at];
            Some(match subtask {
                None => shown.clone(),
                Some(id) => board::Card {
                    id,
                    subtasks: Vec::new(),
                    parent_key: None,
                    colour: None,
                    face: board::Face::default(),
                },
            })
        });
        let (index, names) = (self.index.as_ref(), self.names.as_ref());
        let content = shown.as_ref().and_then(|shown| {
            let mut content = card::content(shown, index?, names?, &self.site)?;
            // As high as the one on the board.
            let linked = self.open.as_ref().and_then(|open| open.linked.get(&item));
            content.linked = linked.cloned();
            content.picture = self.picture_of(content.face.cover.as_ref(), cx);
            Some((content, index?.item(item)?))
        });
        let Some((content, facts)) = content else {
            // It went a moment ago.
            window.defer(cx, |window, cx| {
                cx.stop_active_drag(window);
            });
            return cx.new(|_| Carried {
                content: None,
                is_expanded: false,
                colour: None,
                width,
                count: 1,
            });
        };
        let along = order.iter().filter(|it| **it != item).filter_map(|id| {
            let facts = index?.item(*id)?;
            let status = facts.first("status").map(|it| it.id.to_string());
            Some(Along {
                item: *id,
                key: facts.key.to_string(),
                status: status.unwrap_or_default(),
                moves: Moves::Asking,
            })
        });
        let along: Vec<Along> = along.collect();
        let status = facts.first("status").map(|it| it.id.to_string());
        let status = status.unwrap_or_default();
        let key = facts.key.to_string();
        cx.emit(match along.is_empty() {
            true => BoardEvent::AskMoves(item),
            false => BoardEvent::AskAllMoves(order.clone()),
        });
        let colour = shown.and_then(|shown| shown.colour);
        let open = self.open.as_ref();
        let is_expanded = open.is_some_and(|open| open.expanded.contains(&item));
        let carried = cx.new(|_| Carried {
            content: Some(content),
            is_expanded,
            colour,
            width,
            count: along.len() + 1,
        });
        let area = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                let _ = area.update(cx, |this, cx| this.put_down(window, cx));
            }
        });
        self.dragging.hand = Some(Hand {
            item,
            key,
            status,
            moves: Moves::Asking,
            parent: subtask.map(|_| card),
            waited,
            along,
            all: Rc::new(order.iter().copied().collect()),
            order,
            carried: carried.clone(),
            grip,
            frames: Rc::default(),
            _keys: keys,
        });
        cx.notify();
        carried
    }

    /// For when the board goes away. The window forgets the card when the button comes up.
    pub(super) fn let_go(&mut self) {
        self.dragging.hand = None;
        self.dragging.landing = None;
        self.dragging.has_news = false;
    }

    /// Ends the drag without a change.
    pub(super) fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        if let Some(hand) = self.dragging.hand.take() {
            self.land(&hand, window, cx);
            self.catch_up(cx);
        }
    }

    /// Shows what came in during the drag.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging.has_news) {
            self.refresh(cx);
        }
        cx.notify();
    }

    /// Lets the card go from the hand to where it is now.
    fn land(&mut self, hand: &Hand, window: &Window, cx: &mut Context<Self>) {
        let (slowest, slow, all) = hand.frames.get();
        if env::var_os("JIRST_TIMING").is_some() {
            let slowest = slowest.as_secs_f32() * 1000.;
            println!("drag: {all} frames, slowest {slowest:.1} ms, {slow} over 16.7 ms");
        }
        if hand.parent.is_some() || cx.reduce_motion() {
            return;
        }
        let number = self.dragging.landings + 1;
        self.dragging.landings = number;
        self.dragging.landing = Some(Landing {
            item: hand.item,
            from: window.mouse_position() - hand.grip,
            carried: hand.carried.clone(),
            number,
        });
        let time = cx.theme().motion_tokens().duration_slow;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                let landing = &mut this.dragging.landing;
                if landing.as_ref().is_some_and(|it| it.number == number) {
                    *landing = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// News from sync during a drag waits, because it would move the cards under the pointer.
    /// Only when it is about a card in the hand, that card can be gone. Then those that came along
    /// stay behind, and without the card itself nothing moves. `false` when there is nothing to
    /// wait for.
    pub(super) fn holds_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(hand) = &self.dragging.hand else {
            return false;
        };
        self.dragging.has_news = true;
        let (item, key) = (hand.item, hand.key.clone());
        let each = hand.each();
        let news = each.filter(|(_, key, ..)| self.changed.iter().any(|it| it == key));
        let news = news.map(|(id, key, status, _)| (id, key.to_string(), status.to_string()));
        let news: Vec<(u64, String, String)> = news.collect();
        if news.is_empty() {
            return true;
        }
        self.changed
            .retain(|it| !news.iter().any(|(_, key, _)| key == it));
        let gone = self.gone(news);
        if gone.is_empty() {
            return true;
        }
        if !gone.iter().any(|(id, _)| *id == item) {
            self.leave_behind(&gone, cx);
            return true;
        }
        self.dragging.hand = None;
        self.dragging.has_news = false;
        cx.emit(BoardEvent::LetGo(format!(
            "{} changed while you moved it. Nothing was saved.",
            shown_key(&key)
        )));
        false
    }

    /// Which of these the board doesn't have any more, or has with another status. Each comes with
    /// its key and the status it had.
    fn gone(&mut self, mut cards: Vec<(u64, String, String)>) -> Vec<(u64, String)> {
        let copy = self.copy.store.borrow();
        let (Some(store), Some(index)) = (copy.as_ref(), &mut self.index) else {
            return Vec::new();
        };
        let keys: Vec<String> = cards.iter().map(|(_, key, _)| key.clone()).collect();
        if index.reload(store, &keys).is_err() {
            return Vec::new();
        }
        let settings = self.open.as_ref().and_then(|open| open.settings.as_ref());
        let board = match (&self.open, &self.names, settings) {
            (Some(open), Some(names), Some(settings)) => {
                let now = (self.clock)();
                let (view, answers) = (&open.view, &open.answers);
                Some(board::build(settings, view, index, names, answers, now))
            }
            _ => None,
        };
        cards.retain(|(item, _, status)| {
            let now = index.item(*item).and_then(|it| it.first("status"));
            now.is_none_or(|now| *now.id != **status)
                || board
                    .as_ref()
                    .is_some_and(|it| place_of(it, *item).is_none())
        });
        cards
            .into_iter()
            .map(|(item, key, _)| (item, key))
            .collect()
    }

    /// Takes cards that someone else changed out of the hand.
    fn leave_behind(&mut self, gone: &[(u64, String)], cx: &mut Context<Self>) {
        let Some(hand) = &mut self.dragging.hand else {
            return;
        };
        let is_gone = |item: u64| gone.iter().any(|(id, _)| *id == item);
        hand.along.retain(|it| !is_gone(it.item));
        hand.order.retain(|item| !is_gone(*item));
        hand.all = Rc::new(hand.order.iter().copied().collect());
        let count = hand.order.len();
        hand.carried.update(cx, |carried, cx| {
            carried.count = count;
            cx.notify();
        });
        cx.emit(BoardEvent::Say(match gone {
            [(_, key)] => format!("{} changed while you moved it, so it stays", shown_key(key)),
            gone => format!(
                "{} cards changed while you moved them, so they stay",
                gone.len()
            ),
        }));
        cx.notify();
    }

    /// Shows the cards that wait for something where they were dropped.
    pub(super) fn put_waiting(&self, id: &str, board: &mut Board) {
        let waiting = self.dragging.waiting.iter().filter(|it| it.board == id);
        waiting.for_each(|it| put(board, it));
    }

    /// The move of this work item is saved, or won't be. Or there is a newer choice, which a late
    /// answer must not undo.
    pub(super) fn moved(&mut self, item: u64) -> bool {
        let before = self.dragging.waiting.len();
        let waiting = &mut self.dragging.waiting;
        waiting.retain(|it| it.item != item);
        before != waiting.len()
    }

    /// Its rank was changed after it was dropped, so a late answer only gives it the status.
    pub(super) fn ranked(&mut self, item: u64) {
        let waiting = self.dragging.waiting.iter_mut();
        let waiting = waiting.filter(|it| it.item == item);
        waiting.for_each(|it| it.place = None);
    }

    /// Puts a card back that was dropped, when its move isn't saved.
    pub fn put_back(&mut self, item: u64, cx: &mut Context<Self>) {
        if self.moved(item) {
            self.refresh(cx);
        }
    }

    /// The same for several.
    pub fn put_all_back(&mut self, items: &[u64], cx: &mut Context<Self>) {
        // Not `any`, because that stops at the first one.
        if items.iter().filter(|item| self.moved(**item)).count() > 0 {
            self.refresh(cx);
        }
    }

    /// Jira's answers to [`BoardEvent::AskMoves`] and [`BoardEvent::AskAllMoves`], or why there is
    /// none. Cards that were dropped before the answers came go on together.
    pub fn know_moves(
        &mut self,
        answers: Vec<(u64, Result<Vec<Transition>, String>)>,
        cx: &mut Context<Self>,
    ) {
        let mut moves = Vec::new();
        let mut stay: Vec<(String, Vec<String>)> = Vec::new();
        let mut failed: Option<String> = None;
        let mut has_waited = false;
        for (item, answer) in answers {
            if let Some(moves) = self.moves_in_hand(item) {
                *moves = match answer {
                    Ok(all) => Moves::Known(all),
                    Err(reason) => Moves::Failed(reason),
                };
                continue;
            }
            let shown = self.index.as_ref().and_then(|index| index.item(item));
            let shown = shown.and_then(|it| it.first("status"));
            let shown = shown.map(|it| it.id.to_string()).unwrap_or_default();
            let waiting = &mut self.dragging.waiting;
            let is_it = |it: &Waiting| it.item == item && it.asks_for.is_some();
            let Some(at) = waiting.iter().position(is_it) else {
                continue;
            };
            has_waited = true;
            let mut waits = waiting.remove(at);
            let status = waits.asks_for.take().unwrap_or_default();
            match answer.map(|all| target_of(&status, &Moves::Known(all), &shown)) {
                Ok(Target::Status { transition }) => {
                    let place = waits.place;
                    if transition.has_form {
                        waiting.push(waits);
                    }
                    match place {
                        // It was dropped on its own.
                        Some(_) => cx.emit(BoardEvent::Dropped {
                            item,
                            transition: Some(transition),
                            place,
                        }),
                        None => moves.push((item, transition)),
                    }
                }
                Ok(Target::Here) => {}
                Ok(_) => match stay.iter_mut().find(|(to, _)| *to == status) {
                    Some((_, keys)) => keys.push(waits.key),
                    None => stay.push((status, vec![waits.key])),
                },
                Err(reason) => failed = Some(reason),
            }
        }
        if moves.len() > 1 {
            let moves = moves.into_iter().map(|(item, way)| (item, Some(way)));
            cx.emit(BoardEvent::DroppedSeveral {
                moves: moves.collect(),
                ranked: Vec::new(),
                place: None,
            });
        } else if let Some((item, transition)) = moves.pop() {
            cx.emit(BoardEvent::Dropped {
                item,
                transition: Some(transition),
                place: None,
            });
        }
        for (status, keys) in stay {
            let status = self.status_name(&status);
            cx.emit(BoardEvent::Say(cannot_go(&keys, &status)));
        }
        if let Some(reason) = failed {
            cx.emit(BoardEvent::Say(reason));
        }
        match has_waited {
            true => self.refresh(cx),
            false => cx.notify(),
        }
    }

    /// Where a card in the hand can go.
    fn moves_in_hand(&mut self, item: u64) -> Option<&mut Moves> {
        let hand = self.dragging.hand.as_mut()?;
        if hand.item == item {
            return Some(&mut hand.moves);
        }
        let along = hand.along.iter_mut().find(|it| it.item == item);
        along.map(|it| &mut it.moves)
    }

    fn status_name(&self, id: &str) -> SharedString {
        let name = self.names.as_ref().and_then(|names| names.status_name(id));
        name.unwrap_or("this status").to_string().into()
    }

    /// Where the pointer has the card, as it was drawn last.
    fn aim(&self, hand: &Hand, drawn: &Drawn, at: Point<Pixels>) -> Option<Aim> {
        let open = self.open.as_ref()?;
        let board = open.board.as_ref()?;
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let ranks = ranks_with(hand.item, index, names);
        let mut areas = open.areas(drawn).into_iter();
        let ((lane, column), area) = areas.find(|(_, area)| {
            let close = point(px(GAP / 2.), px(0.));
            let wide = Bounds::from_corners(area.origin - close, area.bottom_right() + close);
            wide.contains(&at)
        })?;
        let settings = open.settings.as_ref()?.columns.get(column)?;
        let here = vec![(hand.status.clone(), Target::Here)];
        // In the card of its parent it is where it was. Between the sub-tasks it can get a rank.
        if let Some(parent) = hand.parent
            && let Some(at_parent) = place_of(board, parent)
            && let Some(card) = drawn.cards.get(&parent).filter(|card| card.contains(&at))
        {
            let siblings = &cell(board, at_parent.lane, at_parent.column)[at_parent.at].subtasks;
            let bounds = |id: u64| drawn.subtasks.get(&id).copied();
            let all = siblings.iter().filter_map(|id| bounds(*id));
            let all = all.reduce(|a, b| a.union(&b));
            let is_between = board.is_ranked && all.is_some_and(|all| all.contains(&at));
            let slot = slot(siblings, bounds, at.y).filter(|_| is_between);
            let place = slot.and_then(|slot| between(siblings, slot, &hand.all, ranks));
            return Some(Aim {
                lane,
                column,
                area: card.intersect(&area),
                targets: here,
                target: 0,
                place,
                line: place.and_then(|place| line(place, bounds, 0.)),
                in_card: true,
            });
        }
        let targets = hand.targets(settings);
        let parts = targets.len().max(1);
        let below = open.below_name(column, area);
        let part = (at.y - below.top()) / below.size.height * parts as f32;
        let target = (part.max(0.) as usize).min(parts - 1);
        let is_open = !open.view.collapsed_columns.contains(&settings.name);
        let is_allowed = match targets.as_slice() {
            [(_, Target::Here | Target::Status { .. })] => true,
            [(_, Target::Unknown)] => !hand.has_failed(),
            _ => false,
        };
        let mut place = None;
        if board.is_ranked && is_open && is_allowed && hand.parent.is_none() {
            let cards = cell(board, lane, column);
            let ids: Vec<u64> = cards.iter().map(|card| card.id).collect();
            let bounds = |id: u64| drawn.cards.get(&id).copied();
            let slot = slot(&ids, bounds, at.y);
            place = slot.and_then(|slot| between(&ids, slot, &hand.all, ranks));
        }
        let bounds = |id: u64| drawn.cards.get(&id).copied();
        Some(Aim {
            lane,
            column,
            area,
            targets,
            target,
            place,
            line: place.and_then(|place| line(place, bounds, BELOW)),
            in_card: false,
        })
    }

    /// The card in the hand is dropped where the pointer is.
    pub(super) fn drop_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hand) = self.dragging.hand.take() else {
            return;
        };
        let aim = self.aim(
            &hand,
            &self.dragging.drawn.borrow(),
            window.mouse_position(),
        );
        self.land(&hand, window, cx);
        if let Some(aim) = aim {
            self.finish(hand, aim, cx);
        }
        self.catch_up(cx);
    }

    fn finish(&mut self, hand: Hand, mut aim: Aim, cx: &mut Context<Self>) {
        if aim.target >= aim.targets.len() {
            return;
        }
        if !hand.along.is_empty() {
            return self.finish_several(hand, aim, cx);
        }
        // Dropped again where it was waiting, it still has to go there.
        let waited = hand.waited.filter(|(column, _)| *column == aim.column);
        aim.place = aim.place.or(waited.map(|(_, place)| place));
        let (status, target) = aim.targets.swap_remove(aim.target);
        let (item, place) = (hand.item, aim.place);
        let transition = match (target, &hand.moves) {
            (Target::NotAllowed, _) => return,
            (Target::Unknown, Moves::Failed(reason)) => {
                return cx.emit(BoardEvent::Say(reason.clone()));
            }
            (Target::Here, _) if place.is_none() => return,
            (Target::Here, _) => None,
            (Target::Status { transition }, _) => Some(transition),
            (Target::Unknown, _) => {
                self.wait((hand.item, &hand.key), aim.column, aim.place, Some(status));
                self.dragging.has_news = true;
                return;
            }
        };
        if let Some(text) = self.lane_stays(&hand, &aim) {
            cx.emit(BoardEvent::Say(text));
        }
        if transition.as_ref().is_some_and(|it| it.has_form) {
            self.wait((hand.item, &hand.key), aim.column, aim.place, None);
            self.dragging.has_news = true;
        }
        cx.emit(BoardEvent::Dropped {
            item,
            transition,
            place,
        });
    }

    /// The same for several cards. Those that can't go there stay where they are.
    fn finish_several(&mut self, hand: Hand, aim: Aim, cx: &mut Context<Self>) {
        let (status, _) = &aim.targets[aim.target];
        let (mut moves, mut waits) = (Vec::new(), Vec::new());
        let (mut stay, mut failed) = (Vec::new(), None);
        let each: HashMap<u64, _> = hand
            .each()
            .map(|(id, key, now_in, moves)| (id, (key, now_in, moves)))
            .collect();
        for item in &hand.order {
            let Some((key, now_in, known)) = each.get(item) else {
                continue;
            };
            // Between the sub-tasks of a card, this is only about their order.
            let target = match aim.in_card {
                true => Target::Here,
                false => target_of(status, known, now_in),
            };
            match (target, known) {
                (Target::Here, _) => moves.push((*item, None)),
                (Target::Status { transition }, _) => {
                    if transition.has_form {
                        waits.push((*item, *key, None));
                    }
                    moves.push((*item, Some(transition)));
                }
                (Target::Unknown, Moves::Failed(reason)) => failed = Some(reason.clone()),
                (Target::Unknown, _) => waits.push((*item, *key, Some(status.clone()))),
                (Target::NotAllowed, _) => stay.push(key.to_string()),
            }
        }
        // The rank of a card says nothing about that of a sub-task.
        let ranked: Vec<u64> = match (&self.index, &self.names) {
            (Some(index), Some(names)) if aim.place.is_some() => {
                let ranks = ranks_with(hand.item, index, names);
                let ids = moves.iter().map(|(id, _)| *id);
                ids.filter(|id| ranks(*id)).collect()
            }
            _ => Vec::new(),
        };
        for (item, key, asks_for) in waits {
            // ponytail: one that Jirst has to ask about goes to the end of its column, and not
            // among the others. Fine as long as sync keeps the moves of the open board.
            let place = aim.place.filter(|_| asks_for.is_none());
            self.wait((item, key), aim.column, place, asks_for);
            self.dragging.has_news = true;
        }
        if !stay.is_empty() {
            let status = self.status_name(status);
            cx.emit(BoardEvent::Say(cannot_go(&stay, &status)));
        }
        if let Some(reason) = failed {
            cx.emit(BoardEvent::Say(reason));
        }
        if let Some(text) = self.lane_stays(&hand, &aim) {
            cx.emit(BoardEvent::Say(text));
        }
        moves.retain(|(id, transition)| transition.is_some() || ranked.contains(id));
        if !moves.is_empty() {
            cx.emit(BoardEvent::DroppedSeveral {
                moves,
                ranked,
                place: aim.place,
            });
        }
    }

    fn wait(
        &mut self,
        (item, key): (u64, &str),
        column: usize,
        place: Option<edits::Place>,
        asks_for: Option<String>,
    ) {
        let Some(open) = &self.open else { return };
        self.dragging.waiting.push(Waiting {
            item,
            key: key.into(),
            board: open.id.clone(),
            column,
            asks_for,
            place,
        });
    }

    /// What to say when a card was dropped in the lane of another one.
    fn lane_stays(&self, hand: &Hand, aim: &Aim) -> Option<String> {
        let open = self.open.as_ref()?;
        let what = match open.view.swimlanes {
            Swimlanes::None => return None,
            Swimlanes::Assignee => "assignee",
            Swimlanes::Epic | Swimlanes::Stories => "parent",
            Swimlanes::Priority => "priority",
            Swimlanes::Queries => "",
            Swimlanes::Space => "space",
        };
        let board = open.board.as_ref()?;
        // This runs for every frame, so it looks through one lane and not for each card.
        let lane = board.lanes.get(aim.lane)?.cells.iter().flatten();
        let ids = lane.flat_map(|card| std::iter::once(&card.id).chain(&card.subtasks));
        let here: HashSet<&u64> = ids.filter(|id| hand.all.contains(id)).collect();
        if here.len() == hand.all.len() {
            return None;
        }
        let (whose, stay) = match hand.along.is_empty() {
            true => (
                "Its",
                format!("{} stays in its own swimlane.", shown_key(&hand.key)),
            ),
            false => ("The", "Cards stay in their own swimlane.".into()),
        };
        Some(match what {
            "" => format!("{stay} The queries of the swimlanes decide that."),
            what => format!("{stay} {whose} {what} decides that."),
        })
    }

    /// Where this work item goes for one end of its column, or of the sub-tasks in its card.
    /// `None` when it is there, or when people don't decide the order of this board.
    pub fn place_at(&self, item: u64, to: End) -> Option<edits::Place> {
        let board = self.board().filter(|board| board.is_ranked)?;
        let ranks = ranks_with(item, self.index.as_ref()?, self.names.as_ref()?);
        let place = place_of(board, item)?;
        let cards = cell(board, place.lane, place.column);
        let ids: Vec<u64> = match cards[place.at].id == item {
            true => cards.iter().map(|card| card.id).collect(),
            false => cards[place.at].subtasks.clone(),
        };
        let at = match to {
            End::Top => 0,
            End::Bottom => ids.len(),
        };
        between(&ids, at, &HashSet::from([item]), ranks)
    }

    /// Moves a work item to one end of its column.
    pub fn rank(&mut self, item: u64, to: End, cx: &mut Context<Self>) {
        if let Some(place) = self.place_at(item, to) {
            cx.emit(BoardEvent::Dropped {
                item,
                transition: None,
                place: Some(place),
            });
            if self.current() == Some(item) {
                self.reveal_selected(cx);
            }
        }
    }

    /// The parent of a sub-task, when it is the only one of its family that isn't done.
    pub fn parent_to_finish(&self, item: u64) -> Option<u64> {
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let facts = index.item(item).filter(|it| is_subtask(it, names))?;
        // Dropped somewhere else since.
        if self.dragging.waiting.iter().any(|it| it.item == item) {
            return None;
        }
        let parent: u64 = facts.first("parent")?.id.parse().ok()?;
        let is_done = |id: u64| {
            let status = index.item(id).and_then(|it| it.first("status"));
            status.is_some_and(|status| names.is_done(&status.id))
        };
        index.item(parent)?;
        let mut children = index.children(parent).iter();
        (children.all(|id| is_done(*id)) && !is_done(parent)).then_some(parent)
    }

    /// Scrolls what is under a card that is held near an edge.
    fn scroll_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (at, across) = (window.mouse_position(), open.scroll.bounds());
        let list = match open.view.swimlanes {
            Swimlanes::None => {
                let drawn = self.dragging.drawn.borrow();
                let mut troughs = drawn.troughs.iter();
                let is_in = |it: &Bounds<Pixels>| it.left() <= at.x && at.x <= it.right();
                let under = troughs.find(|(_, trough)| is_in(trough));
                under.and_then(|((_, column), _)| Some(open.columns.get(*column)?.list.clone()))
            }
            _ => Some(open.lanes.list.clone()),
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
        let sideways = pull(at.x, across.left(), across.right());
        let sideways = can(
            sideways,
            -open.scroll.offset().x,
            open.scroll.max_offset().x,
        );
        let down = list.as_ref().map_or(0., |list| {
            let view = list.viewport_bounds();
            let (scrolled, end) = (
                -list.scroll_px_offset_for_scrollbar().y,
                list.max_offset_for_scrollbar().y,
            );
            can(pull(at.y, view.top(), view.bottom()), scrolled, end)
        });
        if sideways == 0. && down == 0. {
            self.dragging.scrolled = None;
            return;
        }
        // The pointer can move several times in a frame.
        if std::mem::replace(&mut self.dragging.is_scrolling, true) {
            return;
        }
        let scroll = open.scroll.clone();
        let area = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = area.update(cx, |this, cx| {
                this.dragging.is_scrolling = false;
                if this.dragging.hand.is_none() {
                    return;
                }
                let now = Instant::now();
                let since = this.dragging.scrolled.replace(now);
                let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
                // After a hiccup it doesn't jump.
                let step = |pull: f32| px(pull * FASTEST * since.clamp(0.004, 0.032));
                let was = scroll.offset();
                let x = (was.x - step(sideways)).clamp(-scroll.max_offset().x, px(0.));
                scroll.set_offset(point(x, was.y));
                if let Some(list) = &list {
                    list.scroll_by(step(down));
                }
                cx.notify();
            });
        });
    }

    /// Everything about dragging that is drawn over the board. Call it before the columns, and
    /// draw it after them.
    pub(super) fn drag_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // Dropped outside the board.
        if self.dragging.hand.is_some() && !cx.has_active_drag() {
            let area = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = area.update(cx, |this, cx| this.put_down(window, cx));
            });
        }
        if self.dragging.hand.is_some() {
            self.scroll_at_edges(window, cx);
        }
        let drawn = self.dragging.drawn.take();
        let mut layer = Vec::new();
        if let Some(hand) = &self.dragging.hand {
            layer = self.targets(hand, &drawn, window, cx);
        }
        let body = drawn.body;
        if let Some(landing) = &self.dragging.landing
            && let Some(to) = drawn.cards.get(&landing.item)
        {
            let (from, to) = (landing.from - body.origin, to.origin - body.origin);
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
        if self.dragging.hand.is_none() && self.dragging.landing.is_none() {
            return layer;
        }
        // The cards can have moved since the frame that this one was drawn with.
        let (now, area) = (self.dragging.drawn.clone(), cx.entity_id());
        let frames = self.dragging.hand.as_ref().map(|hand| hand.frames.clone());
        let started = Instant::now();
        let check = gpui_kit::canvas(
            move |_, window, _| {
                if *now.borrow() != drawn {
                    window.on_next_frame(move |_, cx| cx.notify(area));
                }
            },
            move |_, _, _, _| {
                let Some(frames) = &frames else { return };
                let (slowest, slow, all) = frames.get();
                let time = started.elapsed();
                let slow = slow + u32::from(time > Duration::from_micros(16_700));
                frames.set((slowest.max(time), slow, all + 1));
            },
        );
        layer.push(check.absolute().size_0().into_any_element());
        layer
    }

    /// What each column does with the card in the hand.
    fn targets(
        &self,
        hand: &Hand,
        drawn: &Drawn,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let Some(settings) = &open.settings else {
            return Vec::new();
        };
        let roles = cx.roles();
        let (radius, origin) = (cx.theme().radius_lg, drawn.body.origin);
        let on = |area: Bounds<Pixels>| {
            let at = area.origin - origin;
            let on = div().absolute().left(at.x).top(at.y);
            on.w(area.size.width).h(area.size.height).rounded(radius)
        };
        let aim = self.aim(hand, drawn, window.mouse_position());
        let has_failed = hand.has_failed();
        let unknown = match (has_failed, hand.along.is_empty()) {
            (true, true) => "Jirst doesn't know if it can go here",
            (true, false) => "Jirst doesn't know if they can go here",
            _ => "Asking Jira…",
        };
        let takes = |target: &Target| match target {
            Target::Here | Target::Status { .. } => true,
            Target::Unknown => !has_failed,
            Target::NotAllowed => false,
        };
        let mut layer: Vec<AnyElement> = Vec::new();
        let mut areas = open.areas(drawn);
        areas.sort_by_key(|(at, _)| *at);
        for ((lane, column), area) in areas {
            if aim
                .as_ref()
                .is_some_and(|aim| (aim.lane, aim.column) == (lane, column))
            {
                continue;
            }
            let Some(column) = settings.columns.get(column) else {
                continue;
            };
            let targets = hand.targets(column);
            if !targets.iter().any(|(_, target)| takes(target)) {
                layer.push(on(area).bg(crate::theme::veil(cx)).into_any_element());
            }
        }
        let Some(aim) = aim else { return layer };
        let below = open.below_name(aim.column, aim.area);
        if aim.targets.len() != 1 && !aim.in_card {
            // Two lines of text don't fit in a low one.
            let height = below.size.height / aim.targets.len().max(1) as f32;
            let has_room = height >= px(44.);
            let parts = aim
                .targets
                .iter()
                .enumerate()
                .map(|(at, (status, target))| {
                    let is_over = at == aim.target;
                    let about = match target {
                        _ if hand.some_can(status).is_some() => hand.some_can(status),
                        Target::Here if hand.along.is_empty() => Some("Its status now".into()),
                        Target::Here => Some("Their status now".into()),
                        Target::Status { .. } => None,
                        Target::NotAllowed => Some("Not allowed from here".into()),
                        Target::Unknown => Some(unknown.into()),
                    };
                    let takes = takes(target);
                    let name = self.status_name(status);
                    let label = about.as_ref();
                    let label = label.map_or(name.to_string(), |about| format!("{name}: {about}"));
                    v_flex()
                        .id(("part", at))
                        .role(Role::Note)
                        .aria_label(label)
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .items_center()
                        .justify_center()
                        .px_2()
                        .rounded(radius)
                        .border_2()
                        .border_color(match is_over && takes {
                            true => roles.accent_text,
                            false => roles.line,
                        })
                        .bg(match is_over && takes {
                            true => roles.selected,
                            false => roles.sunken,
                        })
                        .text_sm()
                        .text_color(match takes {
                            true => roles.text,
                            false => roles.text_muted,
                        })
                        .child(
                            div()
                                .max_w_full()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .children(about.filter(|_| has_room).map(|about| {
                            // A closed column is narrow.
                            let about = div().max_w_full().text_center().text_xs().child(about);
                            about.text_color(roles.text_muted)
                        }))
                        .test_support()
                });
            let parts: Vec<_> = parts.collect();
            let none = parts.is_empty().then(|| hint("No status here".into(), cx));
            let split = on(below).flex().flex_col().gap_1().bg(roles.sunken);
            layer.push(split.children(parts).children(none).into_any_element());
            return layer;
        }
        let is_ranked = open.board.as_ref().is_some_and(|board| board.is_ranked);
        let (status, target) = &aim.targets[0];
        let some_can = hand.some_can(status).filter(|_| !aim.in_card);
        let text: Option<SharedString> = match target {
            Target::NotAllowed => Some("Not allowed from here".into()),
            Target::Unknown => Some(unknown.into()),
            _ if some_can.is_some() => some_can,
            _ if self.lane_stays(hand, &aim).is_some() => Some(match hand.along.is_empty() {
                true => "Stays in its own swimlane".into(),
                false => "Cards stay in their own swimlane".into(),
            }),
            Target::Here if !is_ranked => Some("Ordered by the board's filter".into()),
            _ => None,
        };
        let area = on(aim.area);
        let area = match takes(target) {
            true => area.border_2().border_color(roles.accent_text),
            false => area.bg(crate::theme::veil(cx)),
        };
        layer.push(area.into_any_element());
        let start = if aim.in_card { aim.area } else { below };
        layer.extend(text.map(|text| on(start).child(hint(text, cx)).into_any_element()));
        if let Some(line) = aim.line {
            let line = on(line).bg(roles.accent_text);
            // The card in the hand is as wide as the line, so without its ends nobody would see it.
            let end = || {
                let end = div().absolute().top(px(-3.)).size_2().rounded_full();
                end.bg(roles.accent_text)
            };
            let line = line
                .child(end().left(px(-11.)))
                .child(end().right(px(-11.)));
            layer.push(line.id("drop-line").test_support().into_any_element());
        }
        layer
    }

    /// The pointer says whether a drop does something here.
    pub(super) fn drag_moves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hand) = &self.dragging.hand else {
            return;
        };
        let aim = self.aim(hand, &self.dragging.drawn.borrow(), window.mouse_position());
        let target = aim.as_ref().and_then(|aim| aim.targets.get(aim.target));
        let cursor = match target {
            Some((_, Target::NotAllowed)) => CursorStyle::OperationNotAllowed,
            Some((_, Target::Unknown)) if hand.has_failed() => CursorStyle::OperationNotAllowed,
            _ => CursorStyle::ClosedHand,
        };
        if cx.active_drag_cursor_style() != Some(cursor) {
            cx.set_active_drag_cursor_style(cursor, window);
        }
    }

    /// The first card in view of the first column, and how far the board is scrolled sideways.
    #[cfg(test)]
    pub fn scrolled(&self) -> (usize, Pixels) {
        let open = self.open.as_ref().unwrap();
        let top = open.columns[0].list.logical_scroll_top();
        (top.item_ix, open.scroll.offset().x)
    }

    pub(super) fn drew_card(&self, card: u64) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawn = self.dragging.drawn.clone();
        move |bounds| {
            drawn.borrow_mut().cards.insert(card, bounds);
        }
    }

    pub(super) fn drew_body(&self) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawn = self.dragging.drawn.clone();
        move |bounds| drawn.borrow_mut().body = bounds
    }

    pub(super) fn drew_trough(
        &self,
        lane: usize,
        column: usize,
    ) -> impl Fn(Bounds<Pixels>) + 'static {
        let drawn = self.dragging.drawn.clone();
        move |bounds| {
            drawn.borrow_mut().troughs.insert((lane, column), bounds);
        }
    }
}

/// What to say about work items that can't go to a status. Many keys would be a wall.
pub fn cannot_go(keys: &[String], status: &str) -> String {
    const FEW: usize = 5;
    match keys {
        [key] => format!("{} can't go to {status} from here", shown_key(key)),
        keys => {
            let count = thousands(keys.len() as u64);
            let names = keys.iter().take(FEW).map(|key| shown_key(key));
            let mut names = names.collect::<Vec<_>>().join(", ");
            if keys.len() > FEW {
                names += &format!(" and {} more", thousands((keys.len() - FEW) as u64));
            }
            format!("{count} work items can't go to {status} from here: {names}")
        }
    }
}

/// A line where something would go. `below` is the room between two cards.
fn line(
    place: edits::Place,
    bounds: impl Fn(u64) -> Option<Bounds<Pixels>>,
    below: f32,
) -> Option<Bounds<Pixels>> {
    let (card, y) = match place {
        edits::Place::Before(id) => bounds(id).map(|it| (it, it.top() - px(below / 2.)))?,
        edits::Place::After(id) => bounds(id).map(|it| (it, it.bottom() + px(below / 2.)))?,
    };
    let origin = point(card.left(), y - px(1.));
    Some(Bounds::new(origin, size(card.size.width, px(2.))))
}

/// A short text at the top of a column, where the card in the hand covers it least.
fn hint(text: SharedString, cx: &Context<BoardArea>) -> AnyElement {
    let roles = cx.roles();
    let text = div()
        .id("hint")
        .role(Role::Note)
        .aria_label(text.clone())
        .px_2()
        .py_1()
        .rounded(cx.theme().radius)
        .bg(roles.menu)
        .shadow(crate::theme::raised_shadow(cx))
        .text_xs()
        .text_color(roles.text_muted)
        .child(text)
        .test_support();
    let top = h_flex().w_full().justify_center().p_2();
    top.child(text.text_center()).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_between_cards() {
        use edits::Place::{After, Before};
        let ids = [1, 2, 3];
        let all = |_| true;
        let one = |id| HashSet::from([id]);
        assert_eq!(between(&ids, 0, &one(9), all), Some(Before(1)));
        assert_eq!(between(&ids, 3, &one(9), all), Some(After(3)));
        assert_eq!(between(&[], 0, &one(9), all), None);
        // On both sides of itself it stays where it is.
        assert_eq!(between(&ids, 1, &one(2), all), None);
        assert_eq!(between(&ids, 2, &one(2), all), None);
        assert_eq!(between(&ids, 0, &one(2), all), Some(Before(1)));
        // 2 is a sub-task, which says nothing about the place of another card.
        assert_eq!(between(&ids, 1, &one(9), |id| id != 2), Some(Before(3)));
        assert_eq!(between(&ids, 2, &one(1), |id| id != 2), None);
        assert_eq!(between(&[1, 2], 2, &one(9), |id| id != 2), Some(After(1)));
        // Several that are next to each other stay too, and others come together.
        let two = |a, b| HashSet::from([a, b]);
        let ids = [1, 2, 3, 4];
        assert_eq!(between(&ids, 2, &two(2, 3), all), None);
        assert_eq!(between(&ids, 2, &two(2, 4), all), Some(Before(3)));
        assert_eq!(between(&ids, 4, &two(1, 2), all), Some(After(4)));
        assert_eq!(between(&ids, 1, &two(1, 9), all), Some(Before(2)));
    }

    #[test]
    fn pulls_harder_at_the_edge() {
        let at = |y: f32| pull(px(y), px(100.), px(1100.));
        assert_eq!((at(600.), at(181.)), (0., 0.));
        assert_eq!((at(100.), at(0.), at(140.)), (-1., -1., -0.5));
        assert_eq!((at(1100.), at(1060.)), (1., 0.5));
    }
}
