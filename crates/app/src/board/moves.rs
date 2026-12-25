//! Moving over the board with the keyboard.

use std::{collections::HashSet, iter};

use gpui_kit::{Context, ListOffset, ListState, Pixels, Window, px};
use jirst_core::board::{self, Board, Swimlanes};

use super::{
    BoardArea, COLLAPSED, NARROWEST, Open,
    lanes::{TITLE, key},
};

/// Each time more heights are known. Two or three are usual.
pub(super) const TRIES: usize = 8;
/// Of a cell, around its cards.
const PADDING: f32 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    NextColumn,
    PreviousColumn,
}

/// Where a card is on a board. Without swimlanes everything is in lane 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub lane: usize,
    pub column: usize,
    /// In its cell, from the top.
    pub at: usize,
}

pub(super) fn cell(board: &Board, lane: usize, column: usize) -> &[board::Card] {
    let cell = board.lanes.get(lane).and_then(|it| it.cells.get(column));
    cell.map_or(&[], Vec::as_slice)
}

/// The card of this work item, or the one it is a sub-task in.
pub(super) fn place_of(board: &Board, id: u64) -> Option<Place> {
    for (lane, all) in board.lanes.iter().enumerate() {
        for (column, cards) in all.cells.iter().enumerate() {
            let is_it = |card: &board::Card| card.id == id || card.subtasks.contains(&id);
            if let Some(at) = cards.iter().position(is_it) {
                return Some(Place { lane, column, at });
            }
        }
    }
    None
}

/// The places in a column from top to bottom.
fn column_places(board: &Board, column: usize) -> impl DoubleEndedIterator<Item = Place> {
    let lanes = 0..board.lanes.len();
    lanes.flat_map(move |lane| {
        let cards = 0..cell(board, lane, column).len();
        cards.map(move |at| Place { lane, column, at })
    })
}

/// What is selected on a new board: the same as before, or when that is gone the card that came
/// after it. `shows` says of a place on the new board whether its lane and column are open.
fn selected_after(
    old: Option<&Board>,
    new: &Board,
    id: u64,
    shows: impl Fn(&Place) -> bool,
) -> Option<u64> {
    if place_of(new, id).is_some() {
        return Some(id);
    }
    let old = old?;
    let was = place_of(old, id)?;
    let columns = new.lanes.first().map_or(0, |lane| lane.cells.len());
    let shown = |column| column_places(new, column).filter(&shows);
    let new_id = |it: Place| cell(new, it.lane, it.column)[it.at].id;
    let left: HashSet<u64> = (0..columns).flat_map(shown).map(new_id).collect();
    let id_at = |it: &Place| cell(old, it.lane, it.column)[it.at].id;
    let is_left = |id: &u64| left.contains(id);
    let order = |it: &Place| (it.lane, it.at);
    let below = column_places(old, was.column).filter(|it| order(it) > order(&was));
    let above = column_places(old, was.column).filter(|it| order(it) < order(&was));
    let mut nearest = below.chain(above.rev());
    // With nothing left there, the first card of this column now, or of the nearest one.
    let mut columns: Vec<usize> = (0..columns).collect();
    columns.sort_by_key(|column| (column.abs_diff(was.column), *column < was.column));
    // The card itself can still be there without the sub-task that was selected.
    let own = Some(id_at(&was)).filter(is_left);
    own.or_else(|| nearest.find_map(|it| Some(id_at(&it)).filter(is_left)))
        .or_else(|| columns.into_iter().flat_map(shown).next().map(new_id))
}

/// Whether every row from the top of the view to this one has been drawn. The list counts the ones
/// that weren't as nothing, so before that it doesn't know where this row is.
fn knows_place(list: &ListState, row: usize) -> bool {
    let mut rows = list.logical_scroll_top().item_ix..=row;
    rows.all(|row| list.bounds_for_item(row).is_some())
}

impl Open {
    /// What stays selected when this board comes. `cards` is everything on it.
    pub(super) fn follow_selection(&mut self, board: &Board, cards: &[u64]) {
        if self.selection.is_several() {
            let cards: HashSet<u64> = cards.iter().copied().collect();
            let last = self.selection.last();
            self.selection.keep(|id| cards.contains(&id));
            if !self.selection.ids().is_empty() {
                return;
            }
            self.selection.only(last);
        }
        let now = self.selection.last();
        let shows = |it: &Place| self.shows(board, *it);
        let next = now.and_then(|id| selected_after(self.board.as_ref(), board, id, shows));
        if next != now {
            self.selection.only(next);
        }
    }

    /// The cards of the column that this one is in, from top to bottom. A sub-task that shows in
    /// a card is among its siblings.
    pub(super) fn order_around(&self, card: u64) -> Vec<u64> {
        let Some(board) = &self.board else {
            return Vec::new();
        };
        let Some(place) = place_of(board, card) else {
            return Vec::new();
        };
        let own = &cell(board, place.lane, place.column)[place.at];
        if own.id != card {
            return own.subtasks.clone();
        }
        let places = self.places(board, place.column);
        let id = |it: Place| cell(board, it.lane, it.column)[it.at].id;
        places.map(id).collect()
    }

    /// Everything that is selected, as it is on the board: by column, and from top to bottom.
    pub(super) fn selected_in_order(&self) -> Vec<u64> {
        let selected: HashSet<u64> = self.selection.ids().iter().copied().collect();
        let Some(board) = &self.board else {
            return Vec::new();
        };
        let places = (0..board.columns.len()).flat_map(|column| column_places(board, column));
        let cards = places.map(|it| &cell(board, it.lane, it.column)[it.at]);
        let all = cards.flat_map(|card| iter::once(card.id).chain(card.subtasks.iter().copied()));
        // A work item can be in two swimlanes.
        let mut seen = HashSet::new();
        all.filter(|id| selected.contains(id) && seen.insert(*id))
            .collect()
    }

    fn is_collapsed(&self, board: &Board, column: usize) -> bool {
        let name = &board.columns[column].name;
        self.view.collapsed_columns.contains(name)
    }

    fn is_lane_collapsed(&self, board: &Board, lane: usize) -> bool {
        let by = self.view.swimlanes;
        let lanes = &self.view.collapsed_lanes;
        by != Swimlanes::None && lanes.contains(&key(by, &board.lanes[lane].id))
    }

    fn shows(&self, board: &Board, place: Place) -> bool {
        !self.is_collapsed(board, place.column) && !self.is_lane_collapsed(board, place.lane)
    }

    /// The selected card, unless its column or lane is collapsed.
    fn selected_place(&self) -> Option<Place> {
        let board = self.board.as_ref()?;
        let place = place_of(board, self.selection.last()?)?;
        self.shows(board, place).then_some(place)
    }

    /// The card that a key goes to. `None` when there is none in that direction.
    fn target(&self, step: Step) -> Option<Place> {
        let board = self.board.as_ref()?;
        let was = self.selection.last().and_then(|id| place_of(board, id));
        let Some(was) = was else {
            return (0..board.columns.len()).find_map(|column| self.places(board, column).next());
        };
        let order = |it: &Place| (it.lane, it.at);
        let mut column = self.places(board, was.column);
        match step {
            // In a collapsed column there is no next card, so this leaves it.
            Step::Next | Step::Previous if self.is_collapsed(board, was.column) => {
                let after = self.beside(board, was, true);
                after.or_else(|| self.beside(board, was, false))
            }
            Step::Next => column.find(|it| order(it) > order(&was)),
            Step::Previous => column.rev().find(|it| order(it) < order(&was)),
            Step::NextColumn => self.beside(board, was, true),
            Step::PreviousColumn => self.beside(board, was, false),
        }
    }

    /// The places in a column that are on screen when you scroll there.
    fn places<'a>(
        &'a self,
        board: &'a Board,
        column: usize,
    ) -> impl DoubleEndedIterator<Item = Place> + 'a {
        column_places(board, column).filter(move |it| self.shows(board, *it))
    }

    /// The card at about the same height in the nearest column that way.
    fn beside(&self, board: &Board, was: Place, forward: bool) -> Option<Place> {
        let columns: Vec<usize> = match forward {
            true => (was.column + 1..board.columns.len()).collect(),
            false => (0..was.column).rev().collect(),
        };
        if self.view.swimlanes == Swimlanes::None {
            let mut level = columns.iter();
            return level.find_map(|column| self.level_on_screen(board, was, *column));
        }
        let mut in_lane = columns.iter();
        let in_lane = in_lane.find_map(|column| self.level_in_lane(board, was, *column));
        // A lane can have cards in one column only. Then the nearest lane has the card.
        in_lane.or_else(|| {
            let mut columns = columns.iter();
            columns.find_map(|column| {
                let mut below = self.places(board, *column);
                let below = below.find(|it| it.lane > was.lane);
                let above = self.places(board, *column).rev();
                below.or_else(|| above.into_iter().find(|it| it.lane < was.lane))
            })
        })
    }

    /// Columns scroll by themselves, so what counts is where cards are on the screen.
    fn level_on_screen(&self, board: &Board, was: Place, column: usize) -> Option<Place> {
        let last = self.places(board, column).next_back()?;
        let (from, to) = (
            &self.columns.get(was.column)?.list,
            &self.columns.get(column)?.list,
        );
        let view = from.viewport_bounds();
        let height = match from.bounds_for_item(was.at) {
            Some(card) => card.center().y.clamp(view.top(), view.bottom()),
            None if was.at < from.logical_scroll_top().item_ix => view.top(),
            None => view.bottom(),
        };
        let in_view = to.logical_scroll_top().item_ix..=last.at;
        let in_view = in_view.map_while(|at| Some((at, to.bounds_for_item(at)?.center().y)));
        let nearest = in_view.min_by_key(|(_, center)| (*center - height).abs());
        let at = nearest.map_or(was.at.min(last.at), |(at, _)| at);
        Some(Place { at, ..last })
    }

    /// The cells of a lane start at the same height.
    fn level_in_lane(&self, board: &Board, was: Place, column: usize) -> Option<Place> {
        let place = Place { column, ..was };
        if !self.shows(board, place) {
            return None;
        }
        let center = |cards: &[board::Card], at: usize| {
            let (top, bottom) = self.lanes.span(cards, at);
            (top + bottom) / 2.
        };
        let height = center(cell(board, was.lane, was.column), was.at);
        let cards = cell(board, was.lane, column);
        let far = |at: usize| (center(cards, at) - height).abs();
        let nearest = (0..cards.len()).min_by(|a, b| far(*a).total_cmp(&far(*b)));
        nearest.map(|at| Place { at, ..place })
    }

    /// Scrolls no further than needed. Cards that weren't drawn yet have a guessed height, so this
    /// can miss. See [`BoardArea::reveal_selected`].
    fn reveal(&self, place: Place) {
        let Some(board) = &self.board else { return };
        self.reveal_column(board, place.column);
        if self.view.swimlanes == Swimlanes::None {
            let Some(column) = self.columns.get(place.column) else {
                return;
            };
            return match knows_place(&column.list, place.at) {
                true => column.list.scroll_to_reveal_item(place.at),
                false => column.list.scroll_to(ListOffset {
                    item_ix: place.at,
                    offset_in_item: px(0.),
                }),
            };
        }
        let Some(row) = self.lanes.cards_row(place.lane) else {
            return;
        };
        let (top, bottom) = self
            .lanes
            .span(cell(board, place.lane, place.column), place.at);
        let list = &self.lanes.list;
        let from_top = || -f32::from(list.scroll_px_offset_for_scrollbar().y);
        let to = |item_ix, offset: f32| {
            list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(offset.max(0.)),
            });
            list.scroll_by(px(offset.min(0.)));
        };
        // The title of a lane is the row above its cards.
        let above = if place.at == 0 { TITLE } else { PADDING };
        let to_top = || match place.at {
            0 => to(row.saturating_sub(1), 0.),
            _ => to(row, top - above),
        };
        if row < list.logical_scroll_top().item_ix || !knows_place(list, row) {
            return to_top();
        }
        // Where the lane starts, seen from the top of the view.
        let (was, scrolled) = (list.logical_scroll_top(), from_top());
        to(row, 0.);
        let start = from_top() - scrolled;
        list.scroll_to(was);
        let view = f32::from(list.viewport_bounds().size.height);
        let below = PADDING;
        // Of a card that is higher than the view, the top matters most.
        let fits = above + bottom - top + below <= view;
        if start + top < above || (!fits && start + top > above) {
            to_top();
        } else if fits && start + bottom + below > view {
            to(row, bottom + below - view);
        }
    }

    fn reveal_column(&self, board: &Board, column: usize) {
        let hidden = self.scroll.max_offset().x;
        if hidden <= px(0.) {
            return;
        }
        // Only a board that is too wide scrolls, and then every column is as narrow as it gets.
        let width = |at: usize| match self.is_collapsed(board, at) {
            true => COLLAPSED,
            false => NARROWEST,
        };
        const GAP: f32 = 8.;
        const EDGE: f32 = 16.;
        let left: f32 = (0..column).map(|at| width(at) + GAP).sum();
        let right = left + 2. * EDGE + width(column) - f32::from(self.scroll.bounds().size.width);
        let mut offset = self.scroll.offset();
        let now = -f32::from(offset.x);
        let to = now.max(right).min(left);
        offset.x = -px(to).clamp(Pixels::ZERO, hidden);
        self.scroll.set_offset(offset);
    }
}

impl BoardArea {
    /// Everything that is selected, as it is on the board.
    pub fn selected_in_order(&self) -> Vec<u64> {
        if self.is_backlog {
            return self.selected_rows();
        }
        let open = self.open.as_ref();
        open.map(Open::selected_in_order).unwrap_or_default()
    }

    /// Whether the selected card is somewhere on screen or a scroll away.
    pub(super) fn shows_selected(&self) -> bool {
        if self.is_backlog {
            return self.shows_selected_row();
        }
        let open = self.open.as_ref();
        open.is_some_and(|open| open.selected_place().is_some())
    }

    /// Selects the next card in some direction, and takes the keyboard to the board.
    ///
    /// This doesn't send `BoardEvent::Selected`, because that means someone wants to see it.
    pub fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_backlog {
            return self.step_rows(step, false, window, cx);
        }
        let Some(open) = &mut self.open else { return };
        let Some(board) = &open.board else { return };
        if board.lanes.is_empty() {
            return;
        }
        // At the end it stays where it is, but someone may have scrolled away.
        if let Some(place) = open.target(step) {
            let id = cell(board, place.lane, place.column)[place.at].id;
            open.selection.only(Some(id));
        }
        self.focus.focus(window, cx);
        self.reveal_selected(cx);
    }

    /// Selects the next card too, or takes the last one out again on the way back.
    pub fn step_more(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_backlog {
            return self.step_rows(step, true, window, cx);
        }
        let Some(open) = &self.open else { return };
        if open.selection.last().is_none() {
            return self.step(step, window, cx);
        }
        if let Some(board) = &open.board
            && let Some(place) = open.target(step)
        {
            let id = cell(board, place.lane, place.column)[place.at].id;
            self.select_more(id, true, cx);
        }
        self.focus.focus(window, cx);
        self.reveal_selected(cx);
    }

    /// Brings the selected card into view.
    pub(super) fn reveal_selected(&mut self, cx: &mut Context<Self>) {
        if self.is_backlog {
            return self.reveal_row(cx);
        }
        self.is_sideways = false;
        self.revealing = TRIES;
        self.reveal_again(cx);
    }

    /// Brings the column of the selected card into view, and leaves the cards where they are.
    pub(super) fn reveal_column_of_selected(&mut self, cx: &mut Context<Self>) {
        self.is_sideways = true;
        self.revealing = TRIES;
        self.reveal_again(cx);
    }

    /// Runs after every frame while `revealing` counts down. By then the heights around the card
    /// are known, so this looks again until nothing moves any more.
    pub(super) fn reveal_again(&mut self, cx: &mut Context<Self>) {
        if self.is_backlog {
            self.revealing = 0;
            return self.reveal_row(cx);
        }
        // The panel that opens with a card takes its room a frame later.
        let is_early = self.revealing > TRIES - 3;
        self.revealing = self.revealing.saturating_sub(1);
        cx.notify();
        let place = self.open.as_ref().and_then(|open| {
            let place = open.selected_place()?;
            let list = match open.view.swimlanes {
                Swimlanes::None => &open.columns.get(place.column)?.list,
                _ => &open.lanes.list,
            };
            Some((open, place, list))
        });
        let Some((open, place, list)) = place else {
            self.revealing = 0;
            return;
        };
        let top = || {
            let top = list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        };
        let was = top();
        match (self.is_sideways, &open.board) {
            (true, Some(board)) => open.reveal_column(board, place.column),
            _ => open.reveal(place),
        }
        if top() == was && !is_early {
            self.revealing = 0;
        }
    }

    /// From a text field to the cards. Without cards the keyboard stays in the field, because that
    /// is where someone gets them back.
    pub fn leave_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.nothing().is_none() {
            self.focus.focus(window, cx);
        }
    }

    /// Selects a work item and scrolls to it. `false` when it isn't on this board.
    pub fn show_item(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let is_here = match self.is_backlog {
            true => self.list_of(id).is_some(),
            false => self
                .board()
                .is_some_and(|board| place_of(board, id).is_some()),
        };
        if !is_here {
            return false;
        }
        self.select(Some(id), cx);
        self.reveal_selected(cx);
        true
    }

    /// Whether "View settings" is open.
    pub fn has_panel(&self) -> bool {
        self.panel.is_some()
    }

    /// Back to one work item, the one that the panel shows. Or to none.
    pub fn select_less(&mut self, keeps_last: bool, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            let last = open.selection.last().filter(|_| keeps_last);
            open.selection.only(last);
            cx.notify();
        }
    }

    /// Closes the panel, or takes the selection away.
    pub fn close_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            return self.toggle_panel(window, cx);
        }
        if self.filter_panel.is_some() {
            return self.toggle_filters(window, cx);
        }
        self.select(None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cards by lane and column.
    fn board(lanes: &[&[&[u64]]]) -> Board {
        let card = |id: &u64| board::Card {
            id: *id,
            // 901 is a sub-task in card 9.
            subtasks: vec![id * 100 + 1],
            parent_key: None,
            colour: None,
            face: board::Face::default(),
        };
        let lanes = lanes.iter().enumerate().map(|(at, cells)| board::Lane {
            id: at.to_string(),
            title: String::new(),
            item: None,
            count: 0,
            cells: cells
                .iter()
                .map(|cards| cards.iter().map(card).collect())
                .collect(),
        });
        Board {
            columns: Vec::new(),
            lanes: lanes.collect(),
            options: Default::default(),
            people: Vec::new(),
            items: Vec::new(),
            notes: Vec::new(),
            hidden_done: 0,
            asks: Vec::new(),
            spaces: Vec::new(),
            is_ranked: true,
        }
    }

    #[test]
    fn the_next_card_is_selected_when_one_goes() {
        let old = board(&[&[&[1, 2, 3], &[4]], &[&[5], &[]]]);
        let after = |new: &[&[&[u64]]], id| selected_after(Some(&old), &board(new), id, |_| true);
        // The same one, also in another column or as a sub-task.
        assert_eq!(after(&[&[&[1, 3], &[4, 2]]], 2), Some(2));
        assert_eq!(after(&[&[&[1, 2, 3], &[4]]], 201), Some(201));
        assert_eq!(after(&[&[&[1, 3], &[4]], &[&[5], &[]]], 2), Some(3));
        assert_eq!(after(&[&[&[1], &[4]], &[&[5], &[]]], 2), Some(5));
        assert_eq!(after(&[&[&[1], &[4]]], 3), Some(1));
        // From another column when its own is empty.
        assert_eq!(after(&[&[&[], &[4]]], 3), Some(4));
        assert_eq!(after(&[&[&[1], &[]]], 4), Some(1));
        assert_eq!(after(&[&[&[], &[]]], 3), None);
        assert_eq!(selected_after(None, &old, 9, |_| true), None);
        // The nearest column, and not one that is collapsed.
        let old = board(&[&[&[1], &[2], &[], &[4]]]);
        let new = board(&[&[&[1], &[], &[], &[4]]]);
        assert_eq!(selected_after(Some(&old), &new, 2, |_| true), Some(1));
        let shows = |it: &Place| it.column != 0;
        assert_eq!(selected_after(Some(&old), &new, 2, shows), Some(4));
    }
}
