//! What is drawn beside the rows, and above that.

use std::{collections::HashMap, sync::Arc};

use chrono::{Datelike, NaiveDate};
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, Hsla, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, Role, SharedString,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        popover::Popover,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    board::CardColour,
    facts::{Fact, Facts, Index, Named},
    jql::Names,
    plan::TEAM,
    spans::{From, Grip, Span},
    timeline::BarColour,
};

use super::{
    LINE, OnTop, State, Timeline,
    axis::{Unit, number, parts},
    drag::grip_width,
    lines::{HALF_DOT, sides},
};
use crate::{
    all_work::table::ROW,
    board::card::{shown_key, summary},
    theme::{ActiveRoles, Roles, faded, lifted_shadow, raised_shadow, runs_out, stripes, tint_of},
    ui::{self, Paint, StatusCategory, bar_colour, card_colour},
    window_tabs::InTab,
};

type Press = Box<dyn Fn(&MouseDownEvent, &mut gpui_kit::Window, &mut App)>;

/// Room above and below a bar.
pub(super) const GAP: f32 = 6.;
const DOT: f32 = 2. * HALF_DOT;
/// Narrower than this, the edges of a bar can't be pulled.
const NARROW: f32 = 24.;
/// About how wide a letter above the bars is.
const LETTER: f32 = 6.5;

/// Such as "3 January", with the year when that isn't this one.
pub(super) fn long_day(day: NaiveDate, today: NaiveDate) -> String {
    let format = match day.year() == today.year() {
        true => "%-d %B",
        false => "%-d %B %Y",
    };
    day.format(format).to_string()
}

fn warning_icon(cx: &App) -> Icon {
    let icon = Icon::new(IconName::TriangleAlert).xsmall();
    icon.flex_shrink_0().text_color(cx.roles().warning)
}

/// How many of the children of a work item are done, and how many there are.
pub fn progress(item: u64, index: &Index, names: &Names) -> (usize, usize) {
    done_of(index.children(item), index, names)
}

pub(super) fn done_of(items: &[u64], index: &Index, names: &Names) -> (usize, usize) {
    let is_done = |id: &&u64| {
        let status = index.item(**id).and_then(|it| it.first("status"));
        status.is_some_and(|status| names.is_done(&status.id))
    };
    (items.iter().filter(is_done).count(), items.len())
}

pub(crate) fn category(item: &Facts, names: &Names) -> StatusCategory {
    let status = item.first("status");
    StatusCategory::of(status.and_then(|it| names.status_category(&it.id)))
}

fn status_paint(category: StatusCategory, cx: &App) -> Paint {
    let (text, fill) = category.colors(cx.roles());
    Paint {
        fill,
        edge: text,
        text,
    }
}

pub(super) fn card_paint(colour: CardColour, cx: &App) -> Paint {
    let edge = card_colour(colour, cx).1;
    Paint {
        fill: tint_of(edge, cx),
        edge,
        text: cx.roles().text,
    }
}

/// The dates in words. Empty without any.
pub(crate) fn dates(span: &Span, today: NaiveDate) -> String {
    let day = |side: Option<(NaiveDate, From)>| side.map(|(day, _)| long_day(day, today));
    match (day(span.start), day(span.end)) {
        (Some(start), Some(end)) => format!("{start} to {end}"),
        (Some(start), None) => format!("from {start}"),
        (None, Some(end)) => format!("until {end}"),
        (None, None) => String::new(),
    }
}

impl Timeline {
    /// Every value of the field that colours the bars, by name.
    pub(super) fn values_of(&self, cx: &App) -> Vec<(Named, CardColour)> {
        let BarColour::Field(field, chosen) = &self.view.colour else {
            return Vec::new();
        };
        let Some(index) = self.area.read(cx).index() else {
            return Vec::new();
        };
        let mut found: HashMap<Arc<str>, Named> = HashMap::new();
        for item in self.data.scope.iter().filter_map(|id| index.item(*id)) {
            if let Some(value) = self.value_of(item, field) {
                found.entry(value.id.clone()).or_insert(value.clone());
            }
        }
        let mut all: Vec<Named> = found.into_values().collect();
        all.sort_by_key(|it| (it.name.to_lowercase(), it.id.clone()));
        // The last one is for work without a value.
        // Red comes after the others: one team in red looks like a mistake.
        let colours = CardColour::ALL.iter();
        let colours = colours.filter(|it| !matches!(it, CardColour::Grey | CardColour::Red));
        let colours = colours.chain([&CardColour::Red]).cycle();
        let all = all.into_iter().zip(colours);
        all.map(|(it, usual)| {
            let colour = chosen.get(&*it.id).unwrap_or(usual);
            (it, *colour)
        })
        .collect()
    }

    fn value_of<'a>(&'a self, item: &'a Facts, field: &str) -> Option<&'a Named> {
        match field {
            TEAM => self.data.teams.get(&item.id),
            field => item.first(field),
        }
    }

    pub(super) fn paint(&self, item: &Facts, index: &Index, names: &Names, cx: &App) -> Paint {
        match &self.view.colour {
            BarColour::Status => status_paint(category(item, names), cx),
            BarColour::Own => {
                let colour = epic_colour(item, index, names);
                bar_colour(&colour.unwrap_or_default(), cx)
            }
            BarColour::Field(field, _) => {
                let value = self.value_of(item, field);
                let known = self.values.iter().find(|(it, _)| Some(it) == value);
                card_paint(known.map_or(CardColour::Grey, |it| it.1), cx)
            }
        }
    }

    /// What a screen reader says about a line.
    fn words(
        &self,
        row: usize,
        item: &Facts,
        span: &Span,
        (index, names): (&Index, &Names),
        cx: &App,
    ) -> String {
        let days = dates(span, self.today(cx));
        let status = item.first("status").map_or("", |it| &*it.name);
        let mut words = vec![shown_key(&item.key).to_string(), summary(item).to_string()];
        words.push(match days.is_empty() {
            true => "no dates".into(),
            false => days,
        });
        words.push(status.to_lowercase());
        words.push(assignee(item.first("assignee")));
        if let (done, all @ 1..) = progress(item.id, index, names) {
            words.push(format!("{done} of {all} done"));
        }
        if let Some(before) = self.data.before.get(&item.id) {
            words.push(match dates(before, self.today(cx)) {
                before if before.is_empty() => "had no dates".into(),
                before => format!("was {before}"),
            });
        }
        words.extend(self.link_words(row, cx));
        words.extend(
            self.marks_on(item.id)
                .into_iter()
                .flatten()
                .map(String::from),
        );
        words.join(", ")
    }

    /// What a plan changed about a bar, and what is wrong with it.
    fn marks_on(&self, item: u64) -> [Option<SharedString>; 2] {
        let Some(marks) = &self.data.marks else {
            return [None, None];
        };
        [
            marks.on_bar(item, &self.data.dated_by),
            marks.wrong.get(&item).cloned(),
        ]
    }

    /// Everything beside the rows: the days behind it, then a line for each row in view.
    pub(super) fn draw(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let table = self.table.read(cx);
        let scrolled = -f32::from(table.scroll_handle(cx).offset().y);
        let height = f32::from(self.bounds.size.height);
        let row = f32::from(ROW);
        let first = (scrolled / row).floor().max(0.) as usize;
        let end = ((scrolled + height) / row).ceil().max(0.) as usize;
        let end = end.min(table.row_count(cx));
        let chosen = table.chosen_row(cx);
        let rows: Vec<_> = (first..end)
            .map(|at| (at, table.id_at(at, cx), table.is_muted(at, cx)))
            .collect();
        let rows = rows.into_iter().map(|(at, item, is_muted)| {
            let line = h_flex()
                .id(("line", at))
                .absolute()
                .left_0()
                .top(px(at as f32 * row - scrolled))
                .w_full()
                .h(ROW);
            match item {
                Some(item) => self.line(line, at, item, is_muted, cx),
                None => line.into_any_element(),
            }
        });
        let rows: Vec<AnyElement> = rows.collect();
        let chosen = chosen.filter(|at| (first..end).contains(at)).map(|at| {
            let it = div().absolute().left_0().w_full().h(ROW);
            it.top(px(at as f32 * row - scrolled)).bg(cx.roles().hover)
        });
        // Where a link in the hand would go.
        let target = self
            .join_row(cx)
            .filter(|(_, item)| self.can_join(*item, cx));
        let target = target.map(|(at, _)| {
            let it = div().absolute().left_0().w_full().h(ROW);
            it.top(px(at as f32 * row - scrolled))
                .bg(cx.roles().selected)
        });
        // Not a border of the rows, which would cover the links that run along it.
        let below = (first..end).map(|at| {
            let it = div().absolute().left_0().w_full().h_px();
            it.top(px((at + 1) as f32 * row - scrolled - 1.))
                .bg(cx.roles().line)
        });
        div()
            .relative()
            .size_full()
            .children(chosen)
            .children(target)
            .children(self.behind(cx))
            .children(below)
            // Behind the bars, so it never runs through their words.
            .child(self.today_line(cx))
            .children(self.draw_lines(cx))
            .children(rows)
            .children(self.draw_joining(cx))
            .into_any_element()
    }

    /// The colour of the line that a bar lies on.
    pub(super) fn behind_row(&self, row: usize, cx: &App) -> Hsla {
        let target = self.join_row(cx).filter(|it| self.can_join(it.1, cx));
        if target.is_some_and(|(at, _)| at == row) {
            return cx.roles().selected;
        }
        match self.table.read(cx).chosen_row(cx) == Some(row) {
            true => cx.roles().hover,
            false => cx.roles().page,
        }
    }

    /// Lines between the days, weekends, and the sprints that a bar can go to.
    fn behind(&self, cx: &App) -> Vec<AnyElement> {
        let roles = cx.roles();
        let mut all = Vec::new();
        let across = |x: f32, width: f32| {
            let it = div().absolute().top_0().bottom_0();
            it.left(px(x)).w(px(width))
        };
        let width = self.day_width() as f32;
        let (lower, _) = self.units(cx);
        for part in self.parts(lower, false) {
            let is_weekend = lower == Unit::Day && {
                let day = super::date(part.first).weekday().number_from_monday();
                day > 5
            };
            if is_weekend {
                let day = across(self.x(part.first), width).bg(roles.chrome);
                all.push(day.into_any_element());
            }
            let line = across(self.x(part.first), 1.).bg(roles.line);
            all.push(line.into_any_element());
        }
        for (sprint, is_over) in self.zones(cx) {
            let (first, last) = self.data.sprint_days[&sprint.id];
            let (from, to) = (self.x(number(first)), self.x(number(last) + 1));
            let zone = across(from, to - from)
                .id(("zone", sprint.id))
                .aria_label(sprint.name.clone())
                .border_1()
                .border_color(roles.line_input)
                .when(is_over, |it| {
                    it.bg(roles.selected)
                        .border_2()
                        .border_color(roles.accent_text)
                });
            all.push(zone.test_support().into_any_element());
        }
        all
    }

    pub(super) fn units(&self, cx: &App) -> (Unit, Unit) {
        let names = self.area.read(cx).names();
        let start = names.map_or(chrono::Weekday::Mon, |names| names.week_start());
        super::units(self.day_width(), start)
    }

    fn parts(&self, unit: Unit, is_upper: bool) -> Vec<super::axis::Part> {
        let Some(left) = self.left else {
            return Vec::new();
        };
        let end = left + f64::from(self.width()) / self.day_width();
        parts(unit, left.floor() as i64, end.ceil() as i64, is_upper)
    }

    fn today_line(&self, cx: &App) -> impl IntoElement + use<> {
        let x = self.x(number(self.today(cx))) + self.day_width() as f32 / 2.;
        let line = div().id("today-line").absolute().top_0().bottom_0();
        line.left(px(x - 1.))
            .w(px(2.))
            .bg(cx.roles().accent_text)
            .test_support()
    }

    fn line(
        &self,
        line: gpui_kit::Stateful<Div>,
        row: usize,
        item: u64,
        is_muted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let area = self.area.read(cx);
        let known = area.index().zip(area.names());
        let Some((facts, (index, names))) = known.and_then(|it| Some((it.0.item(item)?, it)))
        else {
            return line.into_any_element();
        };
        let span = self.span(item).unwrap_or_default();
        let words = self.words(row, facts, &span, (index, names), cx);
        let paint = self.paint(facts, index, names, cx);
        let title = SharedString::from(summary(facts).to_string());
        let person = facts.first("assignee").cloned();
        let can_change = self.can_change(item, cx);
        let by_sprint = !self.can_stretch(item, cx);
        let is_chosen = self.table.read(cx).chosen_row(cx) == Some(row);
        let line = line
            .role(Role::Row)
            .aria_label(words)
            .when(is_chosen, |line| line.aria_active_descendant());
        let line = line.on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                let (shell, how) = (this.shell.clone(), InTab::by_middle(event));
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.in_tab(how, window, cx, |shell, window, cx| {
                            shell.open_item(item, window, cx);
                        });
                    });
                });
            }),
        );
        let line = line.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, window, cx| {
                this.table.update(cx, |table, cx| table.choose_row(row, cx));
                let shell = this.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.open_card_menu(item, window, cx);
                    });
                });
            }),
        );
        let days = (
            span.start.map(|it| number(it.0)),
            span.end.map(|it| number(it.0)),
        );
        let (first, last) = match days {
            (None, None) => {
                return line
                    .when(can_change, |line| {
                        let hint = match by_sprint {
                            true => "Click in a sprint to plan it there",
                            false => "Click to give it dates",
                        };
                        line.cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                            .on_click(cx.listener(
                                move |this, click: &gpui_kit::ClickEvent, _, cx| {
                                    // A line runs over it, and that gets the click.
                                    let at = click.position();
                                    if this.closed_menu || this.is_on_link(at, cx) {
                                        return;
                                    }
                                    this.table.update(cx, |table, cx| table.choose_row(row, cx));
                                    this.place(item, at.x, cx);
                                },
                            ))
                    })
                    .test_support()
                    .into_any_element();
            }
            // Jira takes a start after the end. That is drawn from the one to the other.
            (Some(start), Some(end)) => (start.min(end), start.max(end)),
            (Some(day), None) | (None, Some(day)) => (day, day),
        };
        let is_mark = days.0.is_none() || days.1.is_none();
        let (left, right) = (self.x(first), self.x(last + 1));
        let line = match is_mark {
            true => {
                let mark = self.mark(row, item, left, right, &title, &paint, can_change, cx);
                line.child(
                    faded(if is_muted { 0.5 } else { 1. })
                        .absolute()
                        .inset_0()
                        .child(mark),
                )
            }
            false => {
                let bar = Bar {
                    row,
                    item,
                    left,
                    width: (right - left).max(4.),
                    title: title.clone(),
                    person,
                    paint,
                    can_change,
                };
                line.child(
                    faded(if is_muted { 0.5 } else { 1. })
                        .absolute()
                        .inset_0()
                        .child(self.bar(bar, &span, cx)),
                )
            }
        };
        let line = line.children(self.was_there(item, cx));
        let bar = sides(&span, |day| self.x(day));
        let has_keyboard = is_chosen && self.has_keyboard;
        let of_links = bar.map(|bar| {
            let handles = self.handles(row, item, bar, has_keyboard, cx);
            [handles, self.badge(row, bar, cx)]
        });
        let line = line.children(of_links.into_iter().flatten().flatten());
        line.children(self.arrow(row, left, right, first, last, &title, cx))
            .children(self.held_dates(item, left, right, &span, cx))
            .test_support()
            .into_any_element()
    }

    /// The outline of where a bar was, while a schedule shows where it would go.
    fn was_there(&self, item: u64, cx: &App) -> Option<AnyElement> {
        let span = self.data.before.get(&item)?;
        let (start, end) = (span.start.or(span.end)?.0, span.end.or(span.start)?.0);
        let (left, right) = self.place_of(start.min(end), end.max(start));
        let was = div().id(("before", item)).absolute().top(px(GAP));
        let was = was.left(px(left)).w(px((right - left).max(4.)));
        let was = was.h(ROW - px(2. * GAP)).rounded(cx.theme().radius);
        let was = was.border_1().border_dashed();
        let was = was.border_color(cx.roles().line_input);
        let label = format!("Was {}", dates(span, self.today(cx)));
        Some(was.aria_label(label).test_support().into_any_element())
    }

    /// Takes this part of a bar, or opens it when the pointer doesn't move.
    fn on_take(&self, row: usize, item: u64, grip: Grip, cx: &Context<Self>) -> Press {
        Box::new(
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.table.update(cx, |table, cx| table.choose_row(row, cx));
                this.take(item, grip, event.position, window, cx);
            }),
        )
    }

    /// Whether the edges of a bar can be pulled. Not when it follows its sprint.
    pub(super) fn can_stretch(&self, item: u64, cx: &App) -> bool {
        let from = self.drag_from(&self.data.spans, cx);
        from.is_some_and(|from| {
            let facts = from.index.item(item);
            facts.is_some_and(|facts| !from.goes_by_sprint(facts))
        })
    }

    #[cfg(test)]
    pub fn fill_of(&self, item: u64, cx: &App) -> Option<Hsla> {
        let area = self.area.read(cx);
        let (index, names) = area.index().zip(area.names())?;
        Some(self.paint(index.item(item)?, index, names, cx).fill)
    }

    fn bar(&self, bar: Bar, span: &Span, cx: &mut Context<Self>) -> AnyElement {
        let Bar {
            row,
            item,
            left,
            width,
            title,
            person,
            paint,
            can_change,
        } = bar;
        let behind = self.behind_row(row, cx);
        let height = f32::from(ROW) - 2. * GAP;
        let radius = cx.theme().radius;
        let has_children =
            |side: Option<(NaiveDate, From)>| side.is_some_and(|(_, from)| from == From::Children);
        let striped = has_children(span.start) || has_children(span.end);
        // The name stays in view when the start of the bar isn't.
        let hidden = (-left).max(0.);
        let room = width - hidden;
        let who = assignee(person.as_ref());
        let person = person.filter(|_| room > 120.);
        let inside = h_flex()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(hidden))
            .right_0()
            .px_2()
            // No words where the bar runs out.
            .when(span.open_start && hidden == 0., |it| it.pl_6())
            .when(span.open_end, |it| it.pr_6())
            .gap_1()
            .text_xs()
            .text_color(paint.text)
            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
            .children(person.map(|it| {
                let name = it.name.to_string();
                ui::person(Some(name.into()), cx).of(Some(it.id)).tiny()
            }));
        let fade = |at_start: bool| {
            let fade = div().absolute().top(px(-1.)).bottom(px(-1.));
            // Never past the other side of a narrow bar.
            let fade = fade.w(px((width / 2.).min(24.)));
            let fade = fade.bg(runs_out(behind, at_start));
            match at_start {
                true => fade.left(px(-1.)),
                false => fade.right(px(-1.)),
            }
        };
        let grip = |grip: Grip, cx: &mut Context<Self>| {
            let id = if grip == Grip::Start { "start" } else { "end" };
            let edge = div()
                .id((id, row))
                .absolute()
                .top_0()
                .bottom_0()
                .w(grip_width(width))
                .cursor_ew_resize()
                .on_mouse_down(MouseButton::Left, self.on_take(row, item, grip, cx));
            let edge = match grip {
                Grip::Start => edge.left_0(),
                _ => edge.right_0(),
            };
            edge.test_support()
        };
        // A narrow bar is all for moving it.
        let edges = (can_change && width >= NARROW && self.can_stretch(item, cx))
            .then(|| [grip(Grip::Start, cx), grip(Grip::End, cx)]);
        let is_held = self
            .held
            .as_ref()
            .is_some_and(|it| it.item == item && it.is_moving());
        let dates = dates(span, self.today(cx));
        let about = [&*title, &*dates, &*who]
            .into_iter()
            .filter(|it| !it.is_empty());
        let mut about = about.collect::<Vec<_>>().join("\n");
        let [changed, wrong] = self.marks_on(item);
        for line in [&changed, &wrong].into_iter().flatten() {
            about += &format!("\n{line}");
        }
        let corner = changed.and(self.data.marks.as_ref());
        let corner = corner.map(|marks| marks.corner(cx));
        // Beside the bar, where it has room.
        let wrong = wrong.map(|_| warning_icon(cx));
        // It would come up above the menu of this bar.
        let shell = self.shell.upgrade();
        let has_menu = shell.is_some_and(|shell| shell.read(cx).has_floating());
        div()
            .id(("bar", row))
            .aria_label(title)
            .absolute()
            .top(px(GAP))
            .left(px(left))
            .w(px(width))
            .h(px(height))
            .rounded(radius)
            .bg(paint.fill)
            .border_y_1()
            .when(!span.open_start, |it| it.border_l_1())
            .when(!span.open_end, |it| it.border_r_1())
            .border_color(paint.edge)
            .when(is_held, |it| it.shadow(lifted_shadow(cx)))
            .when(can_change, |it| it.cursor_grab())
            .on_mouse_down(MouseButton::Left, self.on_take(row, item, Grip::Whole, cx))
            // A click on the bar isn't one on the empty line.
            .on_click(|_, _, cx| cx.stop_propagation())
            .when(
                self.held.is_none() && self.joining.is_none() && !has_menu,
                |it| it.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx)),
            )
            .when(striped, |it| {
                let over = div().absolute().inset_0().rounded(radius);
                it.child(over.bg(stripes(paint.text)))
            })
            .when(span.open_start, |it| it.child(fade(true)))
            .when(span.open_end, |it| it.child(fade(false)))
            .when(room > 40., |it| it.child(inside))
            .children(edges.into_iter().flatten())
            .children(corner)
            .children(wrong.map(|icon| {
                let icon = div()
                    .absolute()
                    .left(px(width + 4.))
                    .top(px(4.))
                    // The lines behind it don't run through it.
                    .bg(behind)
                    .child(icon);
                icon.into_any_element()
            }))
            .test_support()
            .into_any_element()
    }

    /// A work item with one date is a dot on that day.
    #[allow(clippy::too_many_arguments)]
    fn mark(
        &self,
        row: usize,
        item: u64,
        left: f32,
        right: f32,
        title: &SharedString,
        paint: &Paint,
        can_change: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let middle = (left + right) / 2.;
        let dot = div()
            .flex_shrink_0()
            .size(px(DOT))
            .rounded_full()
            .bg(paint.fill)
            .border_2()
            .border_color(paint.edge);
        // The lines behind it don't run through its name.
        let name = div().min_w_0().px_1().bg(self.behind_row(row, cx));
        let name = name.child(crate::ui::name("mark", title.clone()));
        let [changed, wrong] = self.marks_on(item);
        let mut lines = vec![title.to_string()];
        lines.extend(
            [&changed, &wrong]
                .into_iter()
                .flatten()
                .map(|it| it.to_string()),
        );
        let corner = changed.and(self.data.marks.as_ref());
        let corner = corner.map(|marks| marks.beside_dot(cx));
        let about = lines.join("\n");
        h_flex()
            .id(("bar", row))
            .when(lines.len() > 1, |it| {
                it.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            })
            .aria_label(title.clone())
            .absolute()
            .left(px(middle - DOT / 2.))
            .top_0()
            .h_full()
            .max_w(px(240.))
            .text_xs()
            .when(can_change, |it| it.cursor_grab())
            .on_mouse_down(MouseButton::Left, self.on_take(row, item, Grip::Whole, cx))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(dot.relative().children(corner))
            .children(wrong.map(|_| warning_icon(cx)))
            .child(name)
            .test_support()
            .into_any_element()
    }

    /// Points to a bar that is out of view.
    #[allow(clippy::too_many_arguments)]
    fn arrow(
        &self,
        row: usize,
        left: f32,
        right: f32,
        first: i64,
        last: i64,
        title: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let is_before = right <= 0.;
        if !is_before && left < self.width() {
            return None;
        }
        let icon = match is_before {
            true => IconName::ChevronLeft,
            false => IconName::ChevronRight,
        };
        let button = Button::new(("show-bar", row))
            .ghost()
            .xsmall()
            .icon(icon)
            .tab_stop(false)
            .tooltip("Go to its dates")
            .accessibility_label(format!("Go to the dates of {title}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                // Its last days when it is behind, because those are the nearest.
                let day = if is_before { last } else { first };
                this.go_to(super::date(day), cx);
            }));
        let place = div().absolute().top(px(8.));
        let place = match is_before {
            true => place.left_1(),
            false => place.right_4(),
        };
        Some(place.child(button).into_any_element())
    }

    /// Both dates of the bar in the hand, beside it, or the sprint it is over.
    fn held_dates(
        &self,
        item: u64,
        left: f32,
        right: f32,
        span: &Span,
        cx: &App,
    ) -> Vec<AnyElement> {
        let held = self.held.as_ref();
        if held.is_none_or(|held| held.item != item || !held.is_moving()) {
            return Vec::new();
        }
        let tag = |id: &'static str, text: String| {
            div()
                .id(id)
                .aria_label(text.clone())
                .absolute()
                .top(px(8.))
                .px_1()
                .rounded(cx.theme().radius)
                .bg(cx.roles().menu)
                .shadow(raised_shadow(cx))
                .text_xs()
                .whitespace_nowrap()
                .child(text)
        };
        // Also in view when that side of the bar isn't.
        let most = (self.width() - 64.).max(0.);
        let after = px((right + 4.).clamp(0., most));
        let zones = self.zones(cx);
        if !zones.is_empty() {
            let over = zones.iter().find(|(_, is_over)| *is_over);
            let text = over.map_or("No sprint here".into(), |(it, _)| it.name.clone());
            let tag = tag("held-sprint", text).left(after);
            return vec![tag.test_support().into_any_element()];
        }
        let day = |day: NaiveDate| day.format("%-d %b").to_string();
        let start = span.start.map(|(it, _)| {
            let before = px((self.width() - left + 4.).clamp(0., most));
            tag("held-start", day(it)).right(before)
        });
        let end = span.end.map(|(it, _)| tag("held-end", day(it)).left(after));
        let tags = start.into_iter().chain(end);
        tags.map(|it| it.test_support().into_any_element())
            .collect()
    }

    /// Sprints, releases and days, above the bars.
    pub(super) fn header(
        &self,
        on_top: &[(&'static str, Vec<OnTop>, Vec<usize>)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let (lower, upper) = self.units(cx);
        let day = self.day_width();
        let today = self.x(number(self.today(cx))) + day as f32 / 2.;
        let line = |unit: Unit, is_upper: bool| {
            let parts = self.parts(unit, is_upper).into_iter().map(|part| {
                let (left, right) = (self.x(part.first), self.x(part.end));
                // The name of a month stays while a part of it is in view.
                let hidden = (-left).max(0.);
                // Its name shows when all of it does, beside "Today".
                let from = left.max(0.);
                let until = from + 8. + LETTER * part.name.chars().count() as f32;
                let is_under = !is_upper && from < today + 28. && until > today - 24.;
                let has_room = until <= right.min(self.width()) && !is_under;
                div()
                    .id((if is_upper { "upper" } else { "lower" }, part.first as u64))
                    .aria_label(part.name.clone())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(left))
                    .w(px(right - left))
                    .pl(px(hidden + 6.))
                    .pt(px(4.))
                    .border_l_1()
                    .border_color(roles.line)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(is_upper, |it| {
                        it.font_weight(FontWeight::SEMIBOLD).text_color(roles.text)
                    })
                    .when(has_room, |it| it.child(part.name))
                    .test_support()
            });
            let line = div().relative().h(LINE).w_full().flex_shrink_0();
            line.children(parts.collect::<Vec<_>>())
        };
        let days = v_flex()
            .relative()
            .w_full()
            .border_b_1()
            .border_color(roles.line)
            .child(line(upper, true))
            .child(line(lower, false));
        let x = today;
        let today = h_flex()
            .absolute()
            .bottom_0()
            .left(px(x - 40.))
            .w(px(80.))
            .justify_center()
            .child(
                div()
                    .id("today")
                    .aria_label("Today")
                    .px_1p5()
                    .rounded_t(cx.theme().radius)
                    .bg(roles.accent)
                    .text_color(roles.on_accent)
                    .child("Today")
                    .test_support(),
            );
        let on_top: Vec<AnyElement> = on_top
            .iter()
            .map(|(_, all, lanes)| {
                let count = lanes.iter().max().map_or(0, |last| last + 1);
                let all = all.iter().zip(lanes);
                let all: Vec<_> = all.map(|(it, lane)| self.top_part(it, *lane, cx)).collect();
                let line = div().relative().w_full().flex_shrink_0();
                line.h(LINE * count as f32).children(all).into_any_element()
            })
            .collect();
        v_flex()
            .id("days")
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .text_xs()
            .text_color(roles.text_muted)
            .on_scroll(cx.listener(Self::on_wheel))
            .children(on_top)
            .child(days.child(today))
            .into_any_element()
    }

    fn top_part(&self, it: &OnTop, lane: usize, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let last = self.x(number(it.last) + 1);
        let (tint, text) = it.state.colours(roles);
        let button = Button::new(SharedString::from(it.id.clone()))
            .ghost()
            .xsmall()
            .accessibility_label(format!("{}, {}", it.name, it.state.words()));
        let (left, button) = match it.first {
            Some(first) => {
                let left = self.x(number(first));
                let hidden = (-left).max(0.);
                let title = div().flex_1().min_w_0().truncate().child(it.name.clone());
                let width = (last - left - 2.).max(4.);
                let button = button
                    .w(px(width))
                    .justify_start()
                    .pl(px(hidden + 6.))
                    .bg(tint)
                    .text_color(text)
                    // Without room for a few letters there would only be a dot.
                    .when(width - hidden > 30., |it| it.child(title));
                (left, button)
            }
            None => {
                let button = button
                    .child(release_mark(it.state, cx))
                    .child(it.name.clone());
                (last - self.day_width() as f32 - 6., button)
            }
        };
        let (this, about) = (cx.weak_entity(), it.clone());
        let details = Popover::new(SharedString::from(format!("about-{}", it.id)))
            .trigger(button)
            .content(move |_, _, cx| {
                let details = this.upgrade().map(|this| this.read(cx).details(&about, cx));
                details.unwrap_or_else(|| div().into_any_element())
            });
        div()
            .absolute()
            .top(LINE * lane as f32 + px(2.))
            .left(px(left + 1.))
            .child(details)
            .into_any_element()
    }

    /// What opens at a sprint or version.
    fn details(&self, it: &OnTop, cx: &App) -> AnyElement {
        let roles = cx.roles();
        let today = self.today(cx);
        let dates = match it.first {
            Some(first) => format!("{} to {}", long_day(first, today), long_day(it.last, today)),
            None => long_day(it.last, today),
        };
        let area = self.area.read(cx);
        let done = area.index().zip(area.names()).map(|(index, names)| {
            let items = self.data.scope.iter().copied().filter(|id| {
                let facts = index.item(*id);
                facts.is_some_and(|facts| it.values.iter().any(|id| facts.has(&it.field, id)))
            });
            let items: Vec<u64> = items.collect();
            let (done, all) = done_of(&items, index, names);
            format!("{done} of {all} done")
        });
        let line = |text: String| div().text_color(roles.text_muted).child(text);
        v_flex()
            .id("about-top")
            .role(Role::Group)
            .aria_label(it.name.clone())
            .max_w(px(320.))
            .gap_1()
            .text_sm()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(it.name.clone()),
            )
            .child(line(format!("{}, {dates}", it.state.words())))
            .children(done.map(line))
            .children({
                let is_outside = |id: u64| it.id == format!("sprint-{id}");
                let is_outside = self.data.outside.iter().copied().any(is_outside);
                is_outside.then(|| line("Not in this plan, so it has no capacity".into()))
            })
            .when(!it.about.is_empty(), |all| {
                all.child(crate::ui::clamped("about", it.about.clone(), 6))
            })
            .test_support()
            .into_any_element()
    }
}

/// The picture in a bar doesn't say who it is.
fn assignee(who: Option<&Named>) -> String {
    format!("Assignee: {}", who.map_or("Unassigned", |it| &*it.name))
}

struct Bar {
    row: usize,
    item: u64,
    left: f32,
    width: f32,
    title: SharedString,
    person: Option<Named>,
    paint: Paint,
    can_change: bool,
}

impl State {
    /// Behind its name, and of the name itself.
    pub(super) fn colours(self, roles: &Roles) -> (Hsla, Hsla) {
        match self {
            State::Active => (roles.in_progress_tint, roles.in_progress),
            State::Future => (roles.todo_tint, roles.todo),
            State::Closed => (roles.done_tint, roles.done),
            State::Released => (roles.page, roles.done),
            State::Unreleased => (roles.page, roles.info),
            State::Overdue => (roles.page, roles.danger),
        }
    }

    pub(super) fn words(self) -> &'static str {
        match self {
            State::Active => "Active",
            State::Future => "Future",
            State::Closed => "Closed",
            State::Released => "Released",
            State::Unreleased => "Unreleased",
            State::Overdue => "Overdue",
        }
    }
}

/// The colour of the epic that a work item is in, or its own when it is one.
fn epic_colour(item: &Facts, index: &Index, names: &Names) -> Option<String> {
    let field = names.colour_field()?;
    let levels = names.levels();
    let mut now = item;
    // A circle in damaged data ends too.
    for _ in 0..10 {
        let level = now.first("issuetype").and_then(|it| levels.get(&*it.id));
        if level.is_some_and(|level| *level >= 1) {
            break;
        }
        let parent = now.first("parent").and_then(|it| it.id.parse().ok());
        match parent.and_then(|id| index.item(id)) {
            Some(parent) => now = parent,
            None => break,
        }
    }
    match now.get(field)? {
        Fact::Text(colour) => Some(colour.to_string()),
        _ => None,
    }
}

/// In front of a version. Not only its colour says how it is going.
pub(super) fn release_mark(state: State, cx: &App) -> AnyElement {
    let roles = cx.roles();
    let icon = |icon: IconName, colour: Hsla| Icon::new(icon).size_3().text_color(colour);
    match state {
        State::Released => icon(IconName::Check, roles.done).into_any_element(),
        State::Overdue => icon(IconName::TriangleAlert, roles.danger).into_any_element(),
        _ => {
            let dot = div().size_2().mx_0p5().flex_shrink_0().rounded_full();
            dot.bg(roles.info).into_any_element()
        }
    }
}
