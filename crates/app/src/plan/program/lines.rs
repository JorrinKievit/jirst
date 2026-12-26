//! The dependencies on a program board: an icon on the card with a list, and lines between cards.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, Context, IntoElement, MouseButton, PathBuilder, Pixels,
    Point, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        popover::Popover,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::timeline::Dependency;

use super::{MOST_LINES, PlanScreen, Row, UNPLANNED, period, with_shell};
use crate::{
    board::card::{shown_key, summary},
    theme::ActiveRoles,
    timeline::lines::{ARROW, DASHES, line_colour},
    ui::{name as cut_off, section},
};

/// How far a line goes on out of view.
const BEYOND: f32 = 60.;

struct Line {
    from: Point<Pixels>,
    to: Point<Pixels>,
    /// Where it leaves and arrives: 1 is the right side of a card, and -1 the left.
    sides: (f32, f32),
    late: bool,
    arrow: bool,
    words: SharedString,
}

/// Lines at the same side of a card end a bit apart, in the order of where they go to.
fn spread(ends: &[[(u64, bool); 2]], lines: &mut [Line]) {
    let mut sides = HashMap::<_, Vec<_>>::new();
    for (at, ends) in ends.iter().enumerate() {
        for (end, side) in ends.iter().enumerate() {
            sides.entry(*side).or_default().push((at, end));
        }
    }
    let other = |lines: &[Line], (at, end): (usize, usize)| match end {
        0 => lines[at].to.y,
        _ => lines[at].from.y,
    };
    let mut moves = Vec::new();
    for mut all in sides.into_values() {
        all.sort_by_key(|it| (other(lines, *it), *it));
        // They stay on the card.
        let gap = (48. / all.len() as f32).min(6.);
        let middle = (all.len() - 1) as f32 / 2.;
        let place = |(nth, it)| (it, px((nth as f32 - middle) * gap));
        moves.extend(all.into_iter().enumerate().map(place));
    }
    for ((at, end), by) in moves {
        match end {
            0 => lines[at].from.y += by,
            _ => lines[at].to.y += by,
        }
    }
}

impl PlanScreen {
    fn key_of(&self, item: u64) -> SharedString {
        let facts = self.opened.as_ref().and_then(|it| it.index.item(item));
        facts.map_or("Another work item".into(), |it| shown_key(&it.key))
    }

    /// Such as "AB-1 blocks AB-2, late".
    fn words_of(&self, link: &Dependency, cx: &App) -> SharedString {
        let names = self.area.read(cx).names();
        let kinds = names.into_iter().flat_map(|it| it.link_types());
        let mut kinds = kinds.filter(|(id, _)| **id == *link.kind);
        let relation = kinds.next().and_then(|it| it.1["outward"].as_str());
        let relation = relation.unwrap_or("is linked to");
        let (from, to) = (self.key_of(link.from), self.key_of(link.to));
        let late = if link.late { ", late" } else { "" };
        format!("{from} {relation} {to}{late}").into()
    }

    /// The chain on a card. `None` without dependencies.
    pub(super) fn links_sign(
        &self,
        item: u64,
        is_current: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let links = self.program.shown.as_ref()?.links.get(&item)?;
        let is_late = links.iter().any(|it| it.late);
        let count = links.len();
        let label = match count {
            1 => "1 dependency".to_string(),
            count => format!("{count} dependencies"),
        };
        let label = match is_late {
            true => format!("{label}, late"),
            false => label,
        };
        let roles = cx.roles();
        let colour = if is_late {
            roles.danger
        } else {
            roles.text_muted
        };
        let button = Button::new("dependencies")
            .ghost()
            .xsmall()
            .px_1()
            // Tab would otherwise stop at every card of the board.
            .tab_stop(is_current)
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(
                h_flex()
                    .gap_1()
                    .text_color(colour)
                    .when(is_late, |it| {
                        it.child(Icon::new(IconName::TriangleAlert).size_3())
                    })
                    .child(Icon::new(IconName::Link).size_3())
                    .child(count.to_string()),
            );
        let this = cx.weak_entity();
        let popover = Popover::new(("dependencies-of", item))
            .p_0()
            .open(self.program.links_of == Some(item))
            .on_open_change(cx.listener(move |this, is_open: &bool, _, cx| {
                this.program.links_of = is_open.then_some(item);
                cx.notify();
            }))
            .trigger(button)
            .content(move |_, _, cx| {
                let list = this.update(cx, |this, cx| this.links_list(item, cx)).ok();
                list.flatten().unwrap_or_else(|| div().into_any_element())
            });
        // The card would take this click too.
        let sign = div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(sign.child(popover).into_any_element())
    }

    /// Where a work item is, for the list.
    fn where_is(&self, item: u64, cx: &App) -> String {
        let shown = self.program.shown.as_ref();
        let place = shown.and_then(|it| Some((it, it.all.place(item)?)));
        match place {
            Some((shown, (lane, column))) => {
                let team = shown.placed.lanes[lane].0.as_deref();
                format!(
                    "{}, {}",
                    self.lane_name(team, cx),
                    period(shown.days[column])
                )
            }
            None if self.is_on_board(item) => UNPLANNED.into(),
            None => "Not on this board".into(),
        }
    }

    fn links_list(&self, item: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let links = self.program.shown.as_ref()?.links.get(&item)?;
        let opened = self.opened.as_ref()?;
        let roles = cx.roles();
        let rows = links.iter().enumerate().map(|(at, link)| {
            let other = if link.from == item {
                link.to
            } else {
                link.from
            };
            let facts = opened.index.item(other);
            let title = facts.map(|it| summary(it).to_string()).unwrap_or_default();
            let words = self.words_of(link, cx);
            let place = self.where_is(other, cx);
            let id = link.link.to_string();
            let open = Button::new(("dependency", at))
                .ghost()
                .small()
                .flex_1()
                .min_w_0()
                .h_auto()
                .py_1()
                .accessibility_label(format!("{words}. {title}. {place}"))
                .disabled(facts.is_none())
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .child(
                            div()
                                .max_w_full()
                                .text_color(if link.late { roles.danger } else { roles.text })
                                .child(cut_off("words", words.clone())),
                        )
                        .child(div().max_w_full().child(cut_off("summary", title)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(roles.text_muted)
                                .child(place.clone()),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.program.links_of = None;
                    if this.is_on_board(other) {
                        this.program.selected = Some(other);
                        this.program.revealing = Some(other);
                        this.reveal(other);
                    }
                    this.open_or_say(other, window, cx);
                }));
            let shell = self.shell.clone();
            let remove = Button::new(("remove-dependency", at))
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tooltip("Remove")
                .accessibility_label(format!("Remove: {words}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.program.links_of = None;
                    let id = id.clone();
                    with_shell(
                        &shell,
                        move |shell, window, cx| shell.ask_unlink(item, &id, window, cx),
                        window,
                        cx,
                    );
                }));
            h_flex().gap_1().child(open).child(remove)
        });
        let rows: Vec<_> = rows.collect();
        let lines = &self.view.program.lines;
        let has_lines = lines.contains(&item);
        // One that left the plan doesn't count.
        let is_here = |id: &u64| opened.items.contains(id);
        let count = lines.iter().filter(|id| is_here(id)).count();
        let is_full = !has_lines && count >= MOST_LINES;
        let show = Button::new("show-lines")
            .small()
            .label(if has_lines {
                "Hide lines"
            } else {
                "Show lines"
            })
            .disabled(is_full)
            .when(is_full, |it| {
                it.tooltip("Lines show for up to 10 work items")
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.program.links_of = None;
                this.change_program(
                    |view| match view.lines.iter().position(|it| *it == item) {
                        Some(at) => drop(view.lines.remove(at)),
                        None => view.lines.push(item),
                    },
                    cx,
                );
            }));
        let shell = self.shell.clone();
        let add = Button::new("add-dependency")
            .ghost()
            .small()
            .label("Add dependency")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.program.links_of = None;
                with_shell(
                    &shell,
                    move |shell, window, cx| shell.choose_link(item, window, cx),
                    window,
                    cx,
                );
            }));
        let label = SharedString::from(format!("Dependencies of {}", self.key_of(item)));
        Some(
            v_flex()
                .id("dependencies-list")
                .role(Role::Group)
                .aria_label(label.clone())
                .test_support()
                .w(px(340.))
                .p_3()
                .gap_2()
                .text_sm()
                .child(section(label, cx))
                .child(
                    v_flex()
                        .id("dependency-rows")
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .child(h_flex().gap_2().child(show).child(add))
                .into_any_element(),
        )
    }

    /// One outside the plan has no card, so it opens as everywhere else.
    fn open_or_say(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self
            .opened
            .as_ref()
            .is_some_and(|it| it.items.contains(&item));
        match is_here {
            true => self.open_card(item, false, window, cx),
            false => {
                let shell = self.shell.clone();
                let open = move |shell: &mut crate::shell::Shell,
                                 window: &mut Window,
                                 cx: &mut Context<crate::shell::Shell>| {
                    shell.open_outside(item, window, cx);
                };
                with_shell(&shell, open, window, cx);
            }
        }
    }

    /// Where a card is, or about where it would be when it is scrolled away or its lane is closed.
    fn spot_of(&self, item: u64) -> Option<Bounds<Pixels>> {
        let program = &self.program;
        let drawn = &program.drag.drawn;
        if let Some(bounds) = drawn.cards.get(&item) {
            return Some(*bounds);
        }
        let (lane, column) = program.shown.as_ref()?.placed.place(item)?;
        let title = drawn.titles.get(&column)?;
        let view = program.list.viewport_bounds();
        let row = program.rows.iter().position(|it| *it == Row::Cards(lane));
        let y = match (row, drawn.lanes.get(&lane)) {
            (None, Some(bounds)) => bounds.center().y,
            _ => {
                let row = program.rows.iter().position(|it| *it == Row::Title(lane))?;
                let is_above = row < program.list.logical_scroll_top().item_ix;
                match is_above {
                    true => view.top() - px(BEYOND),
                    false => view.bottom() + px(BEYOND),
                }
            }
        };
        let place = point(title.left() + px(4.), y);
        let size = gpui_kit::size(title.size.width - px(8.), px(0.));
        Some(Bounds::new(place, size))
    }

    fn lines_to_draw(&self, cx: &App) -> Vec<Line> {
        let view = &self.view.program;
        let Some(shown) = &self.program.shown else {
            return Vec::new();
        };
        if view.lines.is_empty() && !view.all_late {
            return Vec::new();
        }
        let placed = self.on_columns();
        let origin = self.program.drag.drawn.body.origin;
        let mut seen = HashSet::new();
        let links = shown.links.values().flatten().filter(|link| {
            let is_chosen = view.lines.contains(&link.from) || view.lines.contains(&link.to);
            let is_shown = is_chosen || (view.all_late && link.late);
            // Unplanned work has no place to go to.
            let has_ends = placed.contains(&link.from) && placed.contains(&link.to);
            is_shown && has_ends && seen.insert((&link.kind, link.from, link.to))
        });
        let lines = links.filter_map(|link| {
            let (from, to) = (self.spot_of(link.from)?, self.spot_of(link.to)?);
            let columns = [link.from, link.to].map(|id| shown.placed.place(id).map(|it| it.1));
            let sides = match columns[0].cmp(&columns[1]) {
                std::cmp::Ordering::Less => (1., -1.),
                std::cmp::Ordering::Equal => (1., 1.),
                std::cmp::Ordering::Greater => (-1., 1.),
            };
            let end = |it: Bounds<Pixels>, side: f32| {
                let x = if side > 0. { it.right() } else { it.left() };
                point(x, it.center().y) - origin
            };
            let ends = [(link.from, sides.0 > 0.), (link.to, sides.1 > 0.)];
            let line = Line {
                from: end(from, sides.0),
                to: end(to, sides.1),
                sides,
                late: link.late,
                arrow: link.arrow,
                words: self.words_of(link, cx),
            };
            Some((ends, line))
        });
        let mut lines: Vec<_> = lines.collect();
        // The links come in any order, and their ends shouldn't change places.
        lines.sort_by(|one, other| one.1.words.cmp(&other.1.words));
        let (ends, mut lines): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
        spread(&ends, &mut lines);
        lines
    }

    /// The lines, over the cards.
    pub(super) fn program_lines(&self, cx: &App) -> Vec<AnyElement> {
        let lines = self.lines_to_draw(cx);
        if lines.is_empty() {
            return Vec::new();
        }
        // For a screen reader.
        let words = lines.iter().enumerate().map(|(at, line)| {
            div()
                .id(("line", at))
                .role(Role::Image)
                .aria_label(line.words.clone())
                .test_support()
                .absolute()
                .left(line.from.x)
                .top(line.from.y)
                .size(px(1.))
                .into_any_element()
        });
        let words: Vec<AnyElement> = words.collect();
        let across = self.program.across.bounds();
        let down = self.program.list.viewport_bounds();
        let view = Bounds::from_corners(
            point(across.left(), down.top()),
            point(across.right(), down.bottom()),
        );
        let roles = cx.roles();
        let colours = [false, true].map(|late| line_colour(late, roles));
        let painting = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.with_content_mask(Some(ContentMask { bounds: view }), |window| {
                    for line in &lines {
                        let (path, arrow) = paths(line, bounds.origin);
                        for path in [path, arrow].into_iter().flatten() {
                            window.paint_path(path, colours[usize::from(line.late)]);
                        }
                    }
                });
            },
        );
        let painting = painting.absolute().inset_0().size_full();
        std::iter::once(painting.into_any_element())
            .chain(words)
            .collect()
    }
}

/// A curve from one card to another, and its arrow.
fn paths(line: &Line, origin: Point<Pixels>) -> (Option<gpui_kit::Path>, Option<gpui_kit::Path>) {
    let (from, to) = (line.from + origin, line.to + origin);
    let bend = (f32::from(to.x - from.x).abs() / 2.).clamp(24., 120.);
    let end = match line.arrow {
        true => point(to.x + px(line.sides.1 * ARROW / 2.), to.y),
        false => to,
    };
    let mut path = PathBuilder::stroke(px(1.5));
    if line.late {
        path = path.dash_array(&DASHES);
    }
    path.move_to(from);
    path.cubic_bezier_to(
        end,
        point(from.x + px(line.sides.0 * bend), from.y),
        point(end.x + px(line.sides.1 * bend), end.y),
    );
    let mut arrow = PathBuilder::fill();
    if line.arrow {
        let back = to.x + px(line.sides.1 * ARROW);
        arrow.move_to(to);
        arrow.line_to(point(back, to.y - px(ARROW * 0.7)));
        arrow.line_to(point(back, to.y + px(ARROW * 0.7)));
        arrow.close();
    }
    let arrow = line.arrow.then(|| arrow.build().ok()).flatten();
    (path.build().ok(), arrow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_at_one_card_end_apart() {
        let line = |to: f32| Line {
            from: point(px(0.), px(50.)),
            to: point(px(90.), px(to)),
            sides: (1., -1.),
            late: false,
            arrow: true,
            words: "".into(),
        };
        let mut lines = vec![line(80.), line(20.)];
        spread(
            &[[(1, true), (2, false)], [(1, true), (3, false)]],
            &mut lines,
        );
        let ys = |it: &Line| (it.from.y, it.to.y);
        assert_eq!(ys(&lines[0]), (px(53.), px(80.)));
        assert_eq!(ys(&lines[1]), (px(47.), px(20.)));
    }
}
