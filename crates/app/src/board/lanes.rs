//! A board with swimlanes: one list of lanes, below the titles of the columns.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, ListAlignment, ListOffset, ListState, Pixels,
    Role, SharedString, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    canvas,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        link::Link,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::board::{self, Board, BoardView, Swimlanes};

use super::{BEYOND_VIEW, BoardArea, USUAL_HEIGHT, card, flip, follow, sized};
use crate::{
    shell::thousands,
    theme::ActiveRoles,
    ui::{Priority, column, name, person},
};

/// No card is lower than this. With it, the first frame never draws too few of them.
const LOWEST: f32 = 60.;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Row {
    /// The title of the lane with this id.
    Title(String),
    Cards(String),
    /// How many finished cards are hidden.
    Hidden,
}

pub struct Lanes {
    /// With the place of the lane on the board.
    rows: Vec<(Row, usize)>,
    pub(super) list: ListState,
    /// Of the cards that were drawn before. A lane can have thousands of cards, so it draws only
    /// those in view, and leaves room for the rest.
    // ponytail: cards that were never drawn count as USUAL_HEIGHT, so scrolling up right after a
    // jump with the scrollbar can shift the cards a little. Measure them all if that bothers.
    heights: Rc<RefCell<HashMap<u64, f32>>>,
}

/// About as high as these rows are, for the ones that aren't drawn.
pub(super) const TITLE: f32 = 36.;
const AROUND_CARDS: f32 = 16. + super::create::ROW;

/// What a collapsed lane is remembered by. Two kinds of lanes can have the same ids.
pub(super) fn key(by: Swimlanes, id: &str) -> String {
    format!("{by:?} {id}")
}

impl Lanes {
    pub fn new() -> Lanes {
        Lanes {
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(BEYOND_VIEW)),
            heights: Rc::default(),
        }
    }

    /// Takes over the lanes of a new board. What someone is looking at stays where it is.
    pub fn show(&mut self, old: Option<&Board>, board: &Board, view: &BoardView) {
        let mut rows = Vec::new();
        for (at, lane) in board.lanes.iter().enumerate() {
            rows.push((Row::Title(lane.id.clone()), at));
            if !view
                .collapsed_lanes
                .contains(&key(view.swimlanes, &lane.id))
            {
                rows.push((Row::Cards(lane.id.clone()), at));
            }
        }
        if board.hidden_done > 0 {
            rows.push((Row::Hidden, 0));
        }
        let place = old.and_then(|old| self.place(old, board, view, &rows));
        follow(&mut self.list, &self.rows, &rows, |(row, _)| row);
        self.rows = rows;
        let Some((mut row, mut offset)) = place else {
            return;
        };
        // Up from there. The list can't do this, because it only knows how high the lanes were.
        while offset < 0. && row > 0 {
            row -= 1;
            offset += self.height(row, board, view);
        }
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(offset.max(0.)),
        });
    }

    /// The row with the cards of this lane, unless it is collapsed.
    pub(super) fn cards_row(&self, lane: usize) -> Option<usize> {
        let mut rows = self.rows.iter();
        rows.position(|(row, at)| *at == lane && matches!(row, Row::Cards(_)))
    }

    /// Where a card starts and ends in its cell.
    pub(super) fn span(&self, cards: &[board::Card], at: usize) -> (f32, f32) {
        let heights = self.heights.borrow();
        let height = |card: &board::Card| heights.get(&card.id).copied().unwrap_or(USUAL_HEIGHT);
        let top: f32 = cards[..at].iter().map(height).sum();
        (top, top + height(&cards[at]))
    }

    /// About, when there are cards that were never drawn.
    fn height(&self, row: usize, board: &Board, view: &BoardView) -> f32 {
        let (Row::Cards(_), at) = &self.rows[row] else {
            return TITLE;
        };
        let heights = self.heights.borrow();
        let columns = board.lanes[*at].cells.iter().zip(&board.columns);
        let open = columns.filter(|(_, it)| !view.collapsed_columns.contains(&it.name));
        let cells = open.map(|(cards, _)| -> f32 {
            let cards = cards.iter().map(|card| heights.get(&card.id));
            cards.map(|it| it.copied().unwrap_or(USUAL_HEIGHT)).sum()
        });
        cells.fold(0., f32::max) + AROUND_CARDS
    }

    /// The row that the top of the list has to be in now, and how far in it, so what is in view
    /// stays there. Below zero is above that row. `None` at the top of the board.
    fn place(
        &self,
        old: &Board,
        new: &Board,
        view: &BoardView,
        rows: &[(Row, usize)],
    ) -> Option<(usize, f32)> {
        let top = self.list.logical_scroll_top();
        if top.item_ix == 0 && top.offset_in_item <= px(0.) {
            return None;
        }
        let now = |row: &Row| rows.iter().position(|(it, _)| it == row);
        let (row, at) = self.rows.get(top.item_ix)?;
        if let Some(row) = now(row) {
            return match self.place_in_lane(*at, rows[row].1, old, new, view) {
                Some(offset) => Some((row, offset)),
                None => Some((row + 1, 0.)),
            };
        }
        // That lane is gone or collapsed. The first row below it that is still there stays.
        let mut below = -f32::from(top.offset_in_item);
        for (at, (row, _)) in self.rows.iter().enumerate().skip(top.item_ix) {
            if let Some(row) = now(row) {
                let is_in_view = below < f32::from(self.list.viewport_bounds().size.height);
                return Some((row, if is_in_view { -below } else { 0. }));
            }
            below += self.height(at, old, view);
        }
        None
    }

    /// How far the top of the list has to be in the row it is in. `None` when that row ends
    /// above that now. `was` and `now` are the places of its lane.
    fn place_in_lane(
        &self,
        was: usize,
        now: usize,
        old: &Board,
        new: &Board,
        view: &BoardView,
    ) -> Option<f32> {
        let top = self.list.logical_scroll_top();
        let from = f32::from(top.offset_in_item);
        let is_title = !matches!(self.rows[top.item_ix].0, Row::Cards(_));
        if from <= 0. || is_title {
            return Some(from);
        }
        let heights = self.heights.borrow();
        let ends = |cards: &[board::Card]| -> Vec<(u64, f32, f32)> {
            let ends = cards.iter().scan(0., |end, card| {
                let start = *end;
                *end += heights.get(&card.id).copied().unwrap_or(USUAL_HEIGHT);
                Some((card.id, start, *end))
            });
            ends.collect()
        };
        let mut end: f32 = 0.;
        // The highest card in view or below it that is still there: where it was and is now.
        let mut anchor: Option<(f32, f32)> = None;
        let cells = old.lanes[was].cells.iter().zip(&new.lanes[now].cells);
        for ((was, now), column) in cells.zip(&new.columns) {
            if view.collapsed_columns.contains(&column.name) {
                continue;
            }
            let now = ends(now);
            end = now.last().map_or(end, |last| end.max(last.2));
            let now: HashMap<u64, f32> = now.iter().map(|it| (it.0, it.1)).collect();
            let was = ends(was).into_iter().filter(|it| it.2 > from);
            let stayed = was.filter_map(|it| Some((it.1, *now.get(&it.0)?))).next();
            if let Some(stayed) = stayed
                && anchor.is_none_or(|anchor| stayed.0 < anchor.0)
            {
                anchor = Some(stayed);
            }
        }
        match anchor {
            Some((was, now)) => {
                let below = was - from;
                let is_in_view = below < f32::from(self.list.viewport_bounds().size.height);
                Some(if is_in_view { now - below } else { now })
            }
            None => (from < end).then_some(from),
        }
    }
}

/// Which cards of a column to draw, and the room that the ones above and below them take.
/// `None` is a height that isn't known yet.
pub(crate) fn in_view(
    heights: impl Iterator<Item = Option<f32>>,
    view: &Range<f32>,
) -> (Range<usize>, f32, f32) {
    let (mut cards, mut above, mut drawn, mut below) = (0..0, 0., 0., 0.);
    for (at, height) in heights.enumerate() {
        let usual = height.unwrap_or(USUAL_HEIGHT);
        if cards.is_empty() && above + usual <= view.start {
            above += usual;
            cards = at + 1..at + 1;
        } else if above + drawn < view.end {
            drawn += height.unwrap_or(LOWEST);
            cards.end = at + 1;
        } else {
            below += usual;
        }
    }
    (cards, above, below)
}

impl BoardArea {
    /// Whether every lane is collapsed. `None` without lanes.
    pub(super) fn all_lanes_collapsed(&self) -> Option<bool> {
        let open = self.open.as_ref()?;
        let (view, board) = (&open.view, open.board.as_ref()?);
        if view.swimlanes == Swimlanes::None || board.lanes.is_empty() {
            return None;
        }
        let mut lanes = board.lanes.iter();
        Some(lanes.all(|lane| {
            let collapsed = &view.collapsed_lanes;
            collapsed.contains(&key(view.swimlanes, &lane.id))
        }))
    }

    pub(super) fn collapse_all_lanes(&mut self, collapse: bool, cx: &mut Context<Self>) {
        let Some(board) = self.board() else { return };
        let ids: Vec<_> = board.lanes.iter().map(|lane| lane.id.clone()).collect();
        self.change_view(
            |view| {
                let keys: Vec<_> = ids.iter().map(|id| key(view.swimlanes, id)).collect();
                view.collapsed_lanes.retain(|key| !keys.contains(key));
                if collapse {
                    view.collapsed_lanes.extend(keys);
                }
            },
            cx,
        );
    }

    /// Of the board, as it was drawn last.
    fn visible_width(&self) -> Pixels {
        let open = self.open.as_ref();
        open.map_or(px(0.), |open| open.scroll.bounds().size.width - px(32.))
    }

    /// The titles of the columns, and the lanes below them.
    pub(super) fn swimlanes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let state = open.lanes.list.clone();
        let titles = (0..open.board.as_ref()?.columns.len()).filter_map(|at| {
            let (is_collapsed, header) = self.column_header(at, cx)?;
            let mut title = sized(column(cx), is_collapsed).id(("column", at));
            if is_collapsed {
                title = self.opens_column(title, at, cx);
            }
            Some(title.child(header).test_support())
        });
        let titles: Vec<_> = titles.collect();
        let top = state.logical_scroll_top();
        let area = cx.entity_id();
        let rows = list(
            state.clone(),
            cx.processor(move |this, row: usize, window: &mut Window, cx| {
                let from = f32::from(top.offset_in_item);
                let height = f32::from(window.viewport_size().height) + BEYOND_VIEW;
                let view = match row.cmp(&top.item_ix) {
                    // Just above the visible part, so only its end can come into view.
                    std::cmp::Ordering::Less => None,
                    std::cmp::Ordering::Equal => Some(from - BEYOND_VIEW..from + height),
                    std::cmp::Ordering::Greater => Some(0.0..height),
                };
                this.lane_row(row, view, cx)
            }),
        );
        // When there is less to scroll than before, the list moves while it draws, and the lane
        // at the top drew the wrong cards. The titles of the lanes need to know the width.
        let check = canvas(
            {
                let (state, scroll) = (state.clone(), open.scroll.clone());
                let width = scroll.bounds().size.width;
                move |_, window, _| {
                    let now = state.logical_scroll_top();
                    if (now.item_ix, now.offset_in_item) != (top.item_ix, top.offset_in_item)
                        || scroll.bounds().size.width != width
                    {
                        window.on_next_frame(move |_, cx| cx.notify(area));
                    }
                }
            },
            |_, _, _, _| {},
        );
        let board = v_flex()
            .size_full()
            .gap_1()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_stretch()
                    .gap_2()
                    .children(titles),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full())
                    .child(check.absolute().size_0()),
            );
        Some(board.into_any_element())
    }

    fn lane_row(&self, row: usize, view: Option<Range<f32>>, cx: &mut Context<Self>) -> AnyElement {
        let found = self.open.as_ref().and_then(|open| {
            let (row, at) = open.lanes.rows.get(row)?;
            Some((row, *at, open.board.as_ref()?.lanes.get(*at)?))
        });
        match found {
            Some((Row::Title(_), _, lane)) => self.lane_title(lane, cx),
            Some((Row::Cards(_), number, lane)) => self.lane_cards(lane, number, view, cx),
            Some((Row::Hidden, ..)) => {
                let line = h_flex()
                    .w_full()
                    .justify_end()
                    .children(self.hidden_line(cx));
                line.into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn lane_title(&self, lane: &board::Lane, cx: &mut Context<Self>) -> AnyElement {
        let (Some(open), Some(index), Some(names)) = (&self.open, &self.index, &self.names) else {
            return div().into_any_element();
        };
        let muted = cx.roles().text_muted;
        let by = open.view.swimlanes;
        let key = key(by, &lane.id);
        let is_collapsed = open.view.collapsed_lanes.contains(&key);
        let item = lane.item.and_then(|id| index.item(id));
        let icon = match by {
            Swimlanes::Assignee => {
                let who = (!lane.id.is_empty()).then(|| lane.title.clone().into());
                let id = Some(lane.id.clone()).filter(|id| !id.is_empty());
                Some(person(who, cx).of(id).into_any_element())
            }
            Swimlanes::Priority => names.priority_level(&lane.id).map(|level| {
                let icon = Priority::ALL[level].icon(cx);
                icon.into_any_element()
            }),
            _ => item.map(|item| card::work_type(item, names).icon(cx).into_any_element()),
        };
        let count = match lane.count {
            1 => "1 work item".into(),
            count => format!("{} work items", thousands(count as u64)),
        };
        let title = SharedString::from(lane.title.clone());
        let chevron = match is_collapsed {
            true => IconName::ChevronRight,
            false => IconName::ChevronDown,
        };
        let id = SharedString::from(format!("lane-{}", lane.id));
        let toggle = Button::new("toggle")
            .ghost()
            .small()
            .min_w_0()
            .flex_shrink(1.)
            .aria_expanded(!is_collapsed)
            .accessibility_label(format!("{title}, {count}"))
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(Icon::new(chevron).size_3p5().text_color(muted))
                    .children(icon)
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(480.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(px(20.))
                            .child(name("title", title)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(count),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_view(|view| flip(&mut view.collapsed_lanes, key.clone()), cx);
            }));
        let link = item.map(|item| {
            let link = Link::new("link")
                .when_some(card::link_to(&self.site, &item.key), |it, url| it.href(url))
                .text_xs()
                .text_color(muted)
                .text_decoration_0()
                .child(card::shown_key(&item.key));
            let link = div().id("key").flex_shrink_0().child(link);
            link.test_support()
        });
        // Stays in view while the board is scrolled sideways, also what is after a long title.
        let (scrolled, visible) = (-open.scroll.offset().x, self.visible_width());
        h_flex()
            .id(id)
            .pl(scrolled)
            .when(visible > px(0.), |line| line.max_w(scrolled + visible))
            .pt_2()
            .pb_1()
            .gap_2()
            .child(toggle)
            .children(link)
            .test_support()
            .into_any_element()
    }

    fn lane_cards(
        &self,
        lane: &board::Lane,
        number: usize,
        view: Option<Range<f32>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((open, board)) = self.open.as_ref().zip(self.board()) else {
            return div().into_any_element();
        };
        let heights = open.lanes.heights.clone();
        let height = |card: &board::Card| heights.borrow().get(&card.id).copied();
        let is_collapsed = |at: usize| {
            let name = &board.columns[at].name;
            open.view.collapsed_columns.contains(name)
        };
        let view = view.unwrap_or_else(|| {
            let all = |cards: &Vec<board::Card>| -> f32 {
                let all = cards.iter().map(|it| height(it).unwrap_or(USUAL_HEIGHT));
                all.sum()
            };
            let end = lane.cells.iter().map(all).fold(0., f32::max);
            end - 2. * BEYOND_VIEW..end
        });
        let area = cx.entity_id();
        let cells = lane.cells.iter().enumerate().map(|(at, cards)| {
            let drew = self.drew_trough(number, at);
            let cell = sized(column(cx), is_collapsed(at)).id(("cell", at));
            let cell = cell.on_prepaint(move |bounds, _, _| drew(bounds));
            if is_collapsed(at) {
                return self.opens_column(cell, at, cx).into_any_element();
            }
            let (shown, above, below) = in_view(cards.iter().map(height), &view);
            let first = shown.start;
            let cards = cards[shown].iter().enumerate().map(|(nth, card)| {
                let (id, heights) = (card.id, heights.clone());
                let card = div()
                    .relative()
                    .child(self.card(card, lane.item, cx))
                    .children(self.new_between(number, at, first + nth, cx));
                card.on_prepaint(move |bounds, window, _| {
                    let height = f32::from(bounds.size.height);
                    let before = heights.borrow_mut().insert(id, height);
                    // Lower cards leave room for more of them.
                    if before.is_some_and(|before| height < before) {
                        window.on_next_frame(move |_, cx| cx.notify(area));
                    }
                })
            });
            let cards: Vec<_> = cards.collect();
            let cards = v_flex()
                .id("cards")
                .role(Role::List)
                .aria_label(format!("{}, {}", lane.title, board.columns[at].name))
                .p_0p5()
                .child(div().h(px(above)))
                .children(cards)
                .child(div().h(px(below)));
            let group = SharedString::from(format!("cell-{number}-{at}"));
            let new = self.new_row(number, at, Some(group.clone()), cx);
            let new = div().px_0p5().child(new);
            let cell = cell.group(group).child(cards).child(new);
            cell.test_support().into_any_element()
        });
        let cells: Vec<_> = cells.collect();
        let row = h_flex().w_full().items_stretch().gap_2().pb_2();
        // Or the buttons in one lane would be those of another.
        let row = row.id(("lane-cells", number));
        row.children(cells).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_what_is_in_view() {
        let known = |all: &[f32]| all.iter().map(|it| Some(*it)).collect::<Vec<_>>();
        let four = known(&[100., 50., 100., 100.]);
        let show = |all: &[Option<f32>], view| in_view(all.iter().copied(), &view);
        assert_eq!(show(&four, 0.0..350.), (0..4, 0., 0.));
        assert_eq!(show(&four, 0.0..120.), (0..2, 0., 200.));
        assert_eq!(show(&four, 100.0..120.), (1..2, 100., 200.));
        assert_eq!(show(&four, 149.0..151.), (1..3, 100., 100.));
        // A short column next to a long one.
        assert_eq!(show(&four, 900.0..990.), (4..4, 350., 0.));
        assert_eq!(show(&[], 0.0..100.), (0..0, 0., 0.));
        // Cards that aren't drawn yet can be low, so more of them can fit.
        let unknown = vec![None; 10];
        let (cards, above, below) = show(&unknown, 200.0..320.);
        assert_eq!((cards, above, below), (2..4, 200., 600.));
    }
}
