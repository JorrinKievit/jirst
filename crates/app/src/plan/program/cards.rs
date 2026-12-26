//! How a program board looks: the unplanned work, the titles of the columns, and a lane per team.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::{
    board::{self, Face},
    plan::{Room, Source, Style},
};

use super::{PlanScreen, Row, drag::drop_events, number, period, room_text, too_much};
use crate::{
    board::{
        BEYOND_VIEW, USUAL_HEIGHT,
        card::{self, Card, CardContent, CardState},
        in_view,
    },
    edit::many::work_items,
    shortcuts::CARDS,
    theme::ActiveRoles,
    ui::{ColumnHeader, column, count_text, name as cut_off},
};

/// The unplanned work, and the least of a column.
const UNPLANNED_WIDTH: f32 = 260.;
const NARROWEST: f32 = 200.;

/// How high these cards are together. One that was never drawn has the usual height.
pub fn height_of(heights: &HashMap<u64, f32>, ids: &[u64]) -> f32 {
    let each = ids.iter().map(|id| heights.get(id).copied());
    each.map(|it| it.unwrap_or(USUAL_HEIGHT)).sum()
}

impl PlanScreen {
    pub(super) fn card_content(&self, item: u64, cx: &App) -> Option<CardContent> {
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let area = self.area.read(cx);
        let estimate = opened.estimates.get(&item);
        let estimate = estimate.and_then(|it| it.own.or(it.children));
        let unit = match plan.estimate {
            jirst_core::plan::Estimate::Points => "",
            jirst_core::plan::Estimate::Days => " d",
            jirst_core::plan::Estimate::Hours => " h",
        };
        let card = board::Card {
            id: item,
            subtasks: Vec::new(),
            parent_key: None,
            colour: None,
            face: Face {
                estimate: estimate.map(|it| Arc::from(format!("{}{unit}", number(it)))),
                ..Face::default()
            },
        };
        card::content(&card, &opened.index, area.names()?, area.site())
    }

    fn program_card(&self, item: u64, cx: &mut Context<Self>) -> AnyElement {
        let Some(content) = self.card_content(item, cx) else {
            return div().into_any_element();
        };
        let program = &self.program;
        let is_selected = program.selected == Some(item);
        let is_open = self
            .card
            .as_ref()
            .is_some_and(|it| it.0.read(cx).item == item);
        let has_ring = is_selected && self.program_ring;
        let was = self.marks.on_bar(item, &self.program_fields(cx));
        let heights = program.heights.clone();
        let area = cx.entity_id();
        let drew = self.drew_card(item, is_selected, cx);
        let shell = self.shell.clone();
        let card = Card::new(content)
            .state(match is_selected || is_open {
                true => CardState::Open,
                false => CardState::Rest,
            })
            .focused(has_ring)
            .mark(self.marks.wrong.get(&item).cloned())
            .sign(self.links_sign(item, is_selected, cx))
            .grip(self.program_grip(item, cx), item)
            .on_menu(cx.listener(move |this, _, window, cx| {
                this.program.selected = Some(item);
                super::with_shell(
                    &shell,
                    move |shell, window, cx| shell.open_card_menu(item, window, cx),
                    window,
                    cx,
                );
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.program.selected = Some(item);
                this.program.focus.focus(window, cx);
                this.open_card(item, false, window, cx);
            }));
        let changed = was.map(|was| {
            let corner = div()
                .id("changed")
                .role(Role::Image)
                .aria_label(was.clone())
                .absolute()
                .top_0()
                .right_0()
                .size(px(12.));
            let tip = move |window: &mut Window, cx: &mut App| {
                Tooltip::new(was.clone()).build(window, cx)
            };
            let corner = corner.child(self.marks.corner(cx)).tooltip(tip);
            corner.test_support()
        });
        let card = crate::theme::faded(program.drag.strength(item))
            .relative()
            .child(card)
            .children(changed)
            .on_prepaint(move |bounds, window, cx| drew(bounds, window, cx));
        div()
            .id(("program-card", item))
            .pb_1p5()
            .child(card)
            .on_prepaint(move |bounds, window, _| {
                let height = f32::from(bounds.size.height);
                let before = heights.borrow_mut().insert(item, height);
                // Lower cards leave room for more of them.
                if before.is_some_and(|before| height < before) {
                    window.on_next_frame(move |_, cx| cx.notify(area));
                }
            })
            .into_any_element()
    }

    /// The fields that a move on the board changes.
    fn program_fields(&self, cx: &App) -> Vec<String> {
        let (Some(plan), Some(names)) = (&self.plan, self.area.read(cx).names()) else {
            return Vec::new();
        };
        let rules = plan.dates.rules(names);
        let more = [names.sprint_field(), names.field_of_type("atlassian-team")];
        let more = more.into_iter().flatten().map(String::from);
        let all = [rules.start, rules.end, "team".into()].into_iter();
        all.chain(more).collect()
    }

    /// How much there is without the filters, when they are on.
    fn total_of(&self, all: usize) -> Option<usize> {
        self.view.program.is_filtered().then_some(all)
    }

    fn unplanned_column(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.program.shown.as_ref()?;
        if self.view.program.hides_unplanned {
            return None;
        }
        let count = shown.placed.unplanned.len();
        let total = self.total_of(shown.all.unplanned.len());
        let state = self.program.unplanned.clone();
        let rows = list(
            state.clone(),
            cx.processor(|this, at: usize, _, cx| {
                let shown = this.program.shown.as_ref();
                let item = shown.and_then(|it| it.placed.unplanned.get(at)).copied();
                match item {
                    Some(item) => div().px_0p5().child(this.program_card(item, cx)),
                    None => div(),
                }
                .into_any_element()
            }),
        );
        let drew = self.drew_cell(None);
        let empty = (count == 0).then(|| {
            let text = div().px_2p5().text_sm().text_color(cx.roles().text_muted);
            text.child(match shown.all.unplanned.is_empty() {
                true => "Everything has a place",
                false => "Nothing matches the filters",
            })
        });
        Some(
            column(cx)
                .id("unplanned")
                .role(Role::List)
                .aria_label(format!("Unplanned work, {}", some_of(count, total)))
                .test_support()
                .flex_shrink_0()
                .w(px(UNPLANNED_WIDTH))
                .h_full()
                .on_prepaint(move |bounds, _, _| drew(bounds))
                .child(ColumnHeader::new("Unplanned work", count).total(total))
                .children(empty)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(rows.size_full())
                        .vertical_scrollbar(&state),
                )
                .into_any_element(),
        )
    }

    fn titles(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = self.today(cx);
        let muted = cx.roles().text_muted;
        let days = self.program.shown.iter().flat_map(|it| &it.days);
        let titles = days.enumerate().map(|(at, days)| {
            let is_now = (days.0..=days.1).contains(&today);
            let text = SharedString::from(period(*days));
            let now = is_now.then(|| div().flex_shrink_0().text_color(muted).child("Now"));
            let label = match is_now {
                true => SharedString::from(format!("{text}, now")),
                false => text.clone(),
            };
            let drew = self.drew_title(at);
            column(cx)
                .flex_1()
                .min_w(px(NARROWEST))
                .on_prepaint(move |bounds, _, _| drew(bounds))
                .child(
                    h_flex()
                        .id(("period", at))
                        .role(Role::Heading)
                        .aria_label(label)
                        .test_support()
                        .h_8()
                        .px_2p5()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .min_w_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(cut_off("period", text)),
                        )
                        .children(now),
                )
        });
        let titles: Vec<_> = titles.collect();
        let line = h_flex().flex_shrink_0().items_stretch().gap_2();
        line.children(titles).into_any_element()
    }

    /// Whether the team works in the sprints of a board, so they can be on this one.
    fn has_sprints(&self, team: &str) -> bool {
        let teams = self.plan.iter().flat_map(|it| &it.teams);
        let mut teams = teams.filter(|it| it.id == team);
        teams.next().is_some_and(|it| {
            it.style == Style::Sprints && matches!(it.source, Some(Source::Board(_)))
        })
    }

    fn lane_title(&self, lane: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((team, cells)) = self
            .program
            .shown
            .as_ref()
            .and_then(|it| it.placed.lanes.get(lane))
        else {
            return div().into_any_element();
        };
        let muted = cx.roles().text_muted;
        let shown = self.program.shown.as_ref();
        let total = shown.and_then(|it| it.all.lanes.get(lane));
        let total = total.and_then(|it| self.total_of(it.1.iter().map(Vec::len).sum()));
        let count = some_of(cells.iter().map(Vec::len).sum(), total);
        let title = self.lane_name(team.as_deref(), cx);
        let key = team.clone().unwrap_or_default();
        let is_closed = self.view.program.closed.contains(&key);
        let chevron = match is_closed {
            true => IconName::ChevronRight,
            false => IconName::ChevronDown,
        };
        let toggle = Button::new(("lane", lane))
            .ghost()
            .small()
            .min_w_0()
            .flex_shrink(1.)
            .aria_expanded(!is_closed)
            .accessibility_label(format!("{title}, {count}"))
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(Icon::new(chevron).size_3p5().text_color(muted))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(480.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(cut_off("team", title.clone())),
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
                let key = key.clone();
                this.change_program(
                    |view| match view.closed.iter().position(|it| *it == key) {
                        Some(at) => drop(view.closed.remove(at)),
                        None => view.closed.push(key),
                    },
                    cx,
                );
            }));
        let sprints = team.clone().filter(|team| self.has_sprints(team));
        let sprints = sprints.map(|team| {
            let board = self.program_board();
            let has_any = board.is_some_and(|(_, it)| it.sprints.contains_key(&team));
            let label = match has_any {
                true => "Change sprints",
                false => "Add sprints",
            };
            Button::new(("sprints", lane))
                .ghost()
                .small()
                .label(label)
                .accessibility_label(format!("{label} of {title}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_sprints(&team, window, cx);
                }))
        });
        let drew = self.drew_lane(lane);
        let across = &self.program.across;
        let (scrolled, visible) = (-across.offset().x, across.bounds().size.width);
        h_flex()
            .on_prepaint(move |bounds, _, _| drew(bounds))
            .pt_2()
            .pb_1()
            .gap_2()
            // Stays in view while the board is scrolled sideways, also what is after a long name.
            // With room for the focus ring.
            .pl(scrolled + px(3.))
            .when(visible > px(0.), |line| line.max_w(scrolled + visible))
            .child(toggle)
            .children(sprints)
            .into_any_element()
    }

    /// The sprints of a column with how full they are.
    fn cell_head(&self, lane: usize, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let team = self.team_at(lane)?;
        let (_, board) = self.program_board()?;
        board.sprints.get(&team)?;
        let names = self.sprint_names(&team, at, cx).join(", ");
        let shown = self.program.shown.as_ref()?;
        let room: Option<Room> = shown.rooms.get(lane)?.get(at).copied().flatten();
        let unit = self.plan.as_ref()?.estimate;
        let text = room.map(|it| SharedString::from(room_text(&it, unit)));
        let is_over = room.is_some_and(|it| it.planned > it.capacity + 0.05);
        let name = match names.is_empty() {
            true => "No sprint".to_string(),
            false => names,
        };
        let label = match &text {
            Some(text) => format!("{name}, {text}"),
            None => name.clone(),
        };
        let muted = cx.roles().text_muted;
        // A column has no room for how much too many.
        let tip = text.clone().filter(|_| is_over);
        let short = |text: SharedString| match text.split_once(',') {
            Some((short, _)) => SharedString::from(short.to_string()),
            None => text,
        };
        let room = text.map(short).map(|text| match is_over {
            true => too_much(text, cx).into_any_element(),
            false => div().child(text).into_any_element(),
        });
        Some(
            v_flex()
                .id(("room", at))
                .role(Role::Note)
                .aria_label(label)
                .test_support()
                .px_2()
                .pt_1()
                .pb_1p5()
                .text_xs()
                .text_color(muted)
                .child(cut_off("sprint", name))
                .children(room)
                .when_some(tip, |it, tip| {
                    it.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .into_any_element(),
        )
    }

    fn lane_cells(
        &self,
        lane: usize,
        view: Option<std::ops::Range<f32>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.program.shown.as_ref();
        let Some((shown, (team, cells))) =
            shown.and_then(|it| Some((it, it.placed.lanes.get(lane)?)))
        else {
            return div().into_any_element();
        };
        let heights = self.program.heights.clone();
        let view = view.unwrap_or_else(|| {
            // Only its end can come into view.
            let heights = heights.borrow();
            let end = cells.iter().map(|ids| height_of(&heights, ids));
            let end = end.fold(0., f32::max);
            end - 2. * BEYOND_VIEW..end
        });
        let title = self.lane_name(team.as_deref(), cx);
        let cells = cells.iter().enumerate().map(|(at, ids)| {
            let (range, above, below) = {
                let heights = heights.borrow();
                in_view(ids.iter().map(|id| heights.get(id).copied()), &view)
            };
            let cards = ids[range].iter().map(|id| self.program_card(*id, cx));
            let cards: Vec<AnyElement> = cards.collect();
            let drew = self.drew_cell(Some((lane, at)));
            let label = format!("{title}, {}", period(shown.days[at]));
            let list = v_flex()
                .id("cards")
                .role(Role::List)
                .aria_label(label)
                .test_support()
                .p_0p5()
                .child(div().h(px(above)))
                .children(cards)
                .child(div().h(px(below)));
            column(cx)
                .id(("cell", at))
                .flex_1()
                .min_w(px(NARROWEST))
                .min_h(px(64.))
                .on_prepaint(move |bounds, _, _| drew(bounds))
                .children(self.cell_head(lane, at, cx))
                .child(list)
                .test_support()
        });
        let cells: Vec<_> = cells.collect();
        // Or the buttons in one lane would be those of another.
        let row = h_flex().id(("lane-cells", lane));
        let row = row.w_full().items_stretch().gap_2().pb_2();
        row.children(cells).into_any_element()
    }

    pub(super) fn program_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_focus = self.program.focus.is_focused(window);
        self.program_ring = has_focus && window.last_input_was_keyboard();
        let columns = self.in_columns();
        let has_cards = columns.iter().any(|it| !it.is_empty());
        let shows_card = self.shows_card(&columns);
        // Someone can have scrolled the selected card away.
        if self.program_ring && !self.program.had_focus && shows_card {
            self.program.revealing = self.program.selected;
            self.program.selected.iter().for_each(|it| self.reveal(*it));
        }
        self.program.had_focus = has_focus;
        // Around everything, until a card is selected.
        let ring = (self.program_ring && has_cards && !shows_card).then(|| {
            let ring = div().id("ring").test_support();
            let ring = ring.absolute().inset_0().mx_2().mt_neg_1().mb_1();
            ring.border_2()
                .rounded(cx.theme().radius_lg)
                .border_color(cx.roles().accent_text)
        });
        // With what the last frame drew, so before the cards are drawn again.
        let layer = self.program_layer(window, cx);
        let state = self.program.list.clone();
        let top = state.logical_scroll_top();
        let rows = list(
            state.clone(),
            cx.processor(move |this, row: usize, window: &mut Window, cx| {
                let height = f32::from(window.viewport_size().height) + BEYOND_VIEW;
                let from = f32::from(top.offset_in_item);
                match this.program.rows.get(row).cloned() {
                    Some(Row::Title(lane)) => this.lane_title(lane, cx),
                    Some(Row::Cards(lane)) => {
                        let view = match row.cmp(&top.item_ix) {
                            std::cmp::Ordering::Less => None,
                            std::cmp::Ordering::Equal => Some(from - BEYOND_VIEW..from + height),
                            std::cmp::Ordering::Greater => Some(0.0..height),
                        };
                        this.lane_cells(lane, view, cx)
                    }
                    None => div().into_any_element(),
                }
            }),
        );
        // The list can move while it draws, and then the lane at the top drew the wrong cards.
        let area = cx.entity_id();
        let check = gpui_kit::canvas(
            {
                let state = state.clone();
                move |_, window, _| {
                    let now = state.logical_scroll_top();
                    if (now.item_ix, now.offset_in_item) != (top.item_ix, top.offset_in_item) {
                        window.on_next_frame(move |_, cx| cx.notify(area));
                    }
                }
            },
            |_, _, _, _| {},
        );
        let columns = self.program.shown.as_ref().map_or(0, |it| it.days.len()) as f32;
        let board = v_flex()
            .h_full()
            .w_full()
            .min_w(px(columns * (NARROWEST + 8.) - 8.))
            .gap_1()
            .child(self.titles(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full())
                    .child(check.absolute().size_0()),
            );
        let across = self.program.across.clone();
        let board = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .id("program-columns")
                    .size_full()
                    .overflow_x_scroll()
                    .track_scroll(&across)
                    .child(board),
            )
            .vertical_scrollbar(&state)
            .horizontal_scrollbar(&across);
        let nothing = self.hides_all(cx).then(|| {
            let text = "No work matches the filters";
            let line = h_flex().px_4().pb_2().gap_2().text_sm();
            line.id("no-matches")
                .role(Role::Status)
                .aria_label(text)
                .test_support()
                .text_color(cx.roles().text_muted)
                .child(text)
        });
        let lines = self.program_lines(cx);
        let drew_body = self.drew_program();
        let body = h_flex()
            .id("program-board")
            .role(Role::Group)
            .aria_label("Program board")
            .test_support()
            .track_focus(&self.program.focus.clone().tab_index(0).tab_stop(has_cards))
            .when(has_focus, |it| it.key_context(CARDS))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .px_4()
            .pb_2()
            .gap_2()
            .items_start()
            .on_prepaint(move |bounds, _, _| drew_body(bounds))
            .children(self.unplanned_column(cx))
            .child(board)
            .children(lines)
            .children(ring)
            .children(layer);
        let body = drop_events(body, cx);
        let page = v_flex().size_full().children(nothing).child(body);
        page.into_any_element()
    }
}

/// Such as "3 work items", or "3 of 12 work items" with a filter.
fn some_of(count: usize, total: Option<usize>) -> String {
    match total {
        Some(1) => format!("{count} of 1 work item"),
        Some(all) => format!("{} work items", count_text(count, Some(all), None)),
        None => work_items(count),
    }
}
