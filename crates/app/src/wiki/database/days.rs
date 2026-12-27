//! Entries on the day of one of their fields: a calendar of a month, and a timeline.

use std::{cell::RefCell, ops::Range, rc::Rc};

use chrono::{Datelike, Days as Later, Months, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    Render, Role, ScrollHandle, ScrollStrategy, SharedString, Stateful, Window,
    assets::IconName,
    base::{ObservedElement, TestSupportExt},
    component::{
        ActiveTheme, ElementExt, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    timeline::Zoom,
    wiki::databases::{Kind, Layout, Value},
};

use super::DatabaseView;
use crate::{
    releases,
    shell::thousands,
    shortcuts::LIST,
    theme::{ActiveRoles, focus_ring, lifted_shadow, seen, unseen},
    timeline::axis::{self, date, day_width, number},
    ui::{Note, name, scroll_to},
};

/// How many entries a day has room for.
const FEW: usize = 3;
const DAY: f32 = 104.;
const LANE: f32 = 30.;
const WIDEST: f32 = 240.;
const ZOOMS: [(Zoom, &str); 4] = [
    (Zoom::Weeks, "Weeks"),
    (Zoom::Months, "Months"),
    (Zoom::Quarters, "Quarters"),
    (Zoom::Years, "Years"),
];

/// The entries of each line of the timeline that shows, with how far from the left they are.
type Lanes = Rc<Vec<Vec<(usize, f32)>>>;
/// What they were worked out for: the first day, how wide a day is, and how wide all of it is.
type Shape = (i64, f64, f32);

pub struct Days {
    /// The entries with a date, by that date, with their place in what shows.
    pub entries: Vec<(NaiveDate, usize)>,
    /// What someone looks at. `None` until they go somewhere.
    at: Option<NaiveDate>,
    zoom: Zoom,
    scroll: VirtualListScrollHandle,
    /// Of the weeks of a calendar.
    weeks: ScrollHandle,
    /// Working it out takes a while with many entries, so only when something is different.
    lanes: RefCell<Option<(Shape, Lanes)>>,
}

impl Default for Days {
    fn default() -> Self {
        Days {
            entries: Vec::new(),
            at: None,
            weeks: ScrollHandle::new(),
            zoom: Zoom::Months,
            scroll: VirtualListScrollHandle::new(),
            lanes: RefCell::default(),
        }
    }
}

/// An entry in the hand, on its way to another day.
#[derive(Clone)]
struct Held {
    entry: String,
    title: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(WIDEST))
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .shadow(lifted_shadow(cx))
            .text_xs()
            .child(name("held-day", self.title.clone()))
    }
}

fn first_of(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn by_months(day: NaiveDate, by: i32) -> NaiveDate {
    let months = Months::new(by.unsigned_abs());
    let moved = match by < 0 {
        true => day.checked_sub_months(months),
        false => day.checked_add_months(months),
    };
    moved.unwrap_or(day)
}

/// About how wide a letter is, a little too wide.
const LETTER: f32 = 7.;

/// About how wide an entry is on the timeline.
fn chip_width(title: &str) -> f32 {
    (title.chars().count() as f32 * LETTER + 28.).min(WIDEST)
}

impl DatabaseView {
    fn day_of(&self, value: &Value) -> Option<NaiveDate> {
        match value {
            Value::Day(day) => Some(*day),
            Value::Time(time) => Some(time.with_timezone(&self.data.zone).date_naive()),
            _ => None,
        }
    }

    pub(super) fn sort_by_day(&self) -> Vec<(NaiveDate, usize)> {
        *self.days.lanes.borrow_mut() = None;
        let Some(field) = self.group_field(&Kind::Date) else {
            return Vec::new();
        };
        let entries = self.data.shown.entries.iter().enumerate();
        let days = entries.filter_map(|(at, it)| Some((self.day_of(it.value(&field.id))?, at)));
        let mut days: Vec<_> = days.collect();
        // Those on one day stay in the order of the view.
        days.sort();
        days
    }

    pub(super) fn notes_of_layout(&self, _: &App) -> Vec<Note> {
        let is_by_day = matches!(self.view.layout, Layout::Calendar | Layout::Timeline);
        let field = self.group_field(&Kind::Date).filter(|_| is_by_day);
        let Some(field) = field else {
            return Vec::new();
        };
        let text = match self.data.shown.entries.len() - self.days.entries.len() {
            0 => return Vec::new(),
            1 => format!("1 entry has no {}", field.name),
            count => format!("{} entries have no {}", thousands(count as u64), field.name),
        };
        let detail = "They only show in the other layouts.";
        vec![Note {
            text: text.into(),
            detail: detail.into(),
            is_problem: false,
            button: None,
        }]
    }

    fn today(&self) -> NaiveDate {
        Utc::now().with_timezone(&self.data.zone).date_naive()
    }

    /// The day that someone looks at. At first that is where the entries are.
    fn looked_at(&self) -> NaiveDate {
        let today = self.today();
        self.days.at.unwrap_or_else(|| {
            let days = self.days.entries.iter().map(|it| it.0);
            let nearest = days.min_by_key(|it| (*it - today).num_days().abs());
            nearest.unwrap_or(today)
        })
    }

    pub(super) fn look_at(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.days.at = Some(day);
        cx.notify();
    }

    /// The first day on the timeline, how wide a day is, and how many days there are.
    fn range(&self) -> (i64, f64, i64) {
        let width = self.body_width().max(1.);
        let day = day_width(self.days.zoom, width);
        let count = (f64::from(width) / day).ceil() as i64;
        // With some of what was before it.
        (number(self.looked_at()) - count / 4, day, count)
    }

    /// Goes one screen back or on.
    fn turn(&mut self, is_on: bool, cx: &mut Context<Self>) {
        let now = self.looked_at();
        let sign = if is_on { 1 } else { -1 };
        let to = match self.view.layout {
            Layout::Calendar => by_months(first_of(now), sign),
            _ => date(number(now) + i64::from(sign) * (self.range().2 / 2).max(1)),
        };
        self.look_at(to, cx);
    }

    fn on_day_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_on_entry(event, window, cx) {
            return cx.stop_propagation();
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let days = &self.days.entries;
        let id = |at: usize| self.data.shown.entries[days[at].1].id.clone();
        let now = (0..days.len()).find(|it| Some(id(*it)) == self.cursor);
        let to = match &*event.keystroke.key {
            "pageup" => return self.turn(false, cx),
            "pagedown" => return self.turn(true, cx),
            "left" | "up" => now.map_or(0, |it| it.saturating_sub(1)),
            "right" | "down" => now.map_or(0, |it| it + 1),
            "home" => 0,
            "end" => days.len(),
            _ => return,
        };
        cx.stop_propagation();
        let to = to.min(days.len().saturating_sub(1));
        let Some((day, _)) = days.get(to).copied() else {
            return;
        };
        self.cursor = Some(id(to));
        let is_in_view = match self.view.layout {
            Layout::Calendar => first_of(day) == first_of(self.looked_at()),
            _ => {
                let (from, _, count) = self.range();
                (from..from + count).contains(&number(day))
            }
        };
        if !is_in_view {
            self.days.at = Some(day);
        }
        if self.view.layout == Layout::Timeline {
            let place = days[to].1;
            let lanes = self.lanes();
            let lane = lanes
                .iter()
                .position(|it| it.iter().any(|(at, _)| *at == place));
            if let Some(lane) = lane {
                self.days
                    .scroll
                    .scroll_to_item(lane, ScrollStrategy::Nearest);
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Always one of the entries that show has the keyboard. `false` when there are none.
    fn keep_cursor(&mut self, shows: impl Fn(NaiveDate) -> bool) -> bool {
        let id = |at: usize| &self.data.shown.entries[at].id;
        let mut here = self.days.entries.iter().filter(|it| shows(it.0));
        let is_here = here
            .clone()
            .any(|it| Some(id(it.1)) == self.cursor.as_ref());
        if is_here {
            return true;
        }
        self.cursor = here.next().map(|it| id(it.1).clone());
        self.cursor.is_some()
    }

    /// Gives an entry another day, and keeps its time.
    fn move_to_day(&mut self, id: &str, to: NaiveDate, cx: &mut Context<Self>) {
        let id = &*self.id_now(id);
        let field = self.group_field(&Kind::Date);
        let Some((field, entry)) = field.zip(self.data.entry(id).cloned()) else {
            return;
        };
        let saw = entry.value(&field.id).clone();
        if let Some(why) = self.why_not(&field, &saw) {
            return self.say(why.to_string(), cx);
        }
        if self.day_of(&saw) == Some(to) {
            return;
        }
        let new = match &saw {
            Value::Time(time) => {
                let zone = self.data.zone;
                let time = to.and_time(time.with_timezone(&zone).time());
                Value::Time(jirst_core::sprints::on_the_clock(time, zone).fixed_offset())
            }
            _ => Value::Day(to),
        };
        self.cursor = Some(id.into());
        self.change(id, &field, saw, new, cx);
    }

    // How it looks.

    fn day_head(&self, title: String, of: &'static str, cx: &mut Context<Self>) -> gpui_kit::Div {
        let title = SharedString::from(title);
        let button = |id: &'static str, label: String| {
            let button = Button::new(id).ghost().small();
            button.tooltip(label.clone()).accessibility_label(label)
        };
        let back = button("previous-days", format!("Previous {of}"))
            .icon(IconName::ChevronLeft)
            .on_click(cx.listener(|this, _, _, cx| this.turn(false, cx)));
        let on = button("next-days", format!("Next {of}"))
            .icon(IconName::ChevronRight)
            .on_click(cx.listener(|this, _, _, cx| this.turn(true, cx)));
        let today = Button::new("to-today")
            .ghost()
            .small()
            .label("Today")
            .on_click(cx.listener(|this, _, _, cx| this.look_at(this.today(), cx)));
        h_flex()
            .flex_shrink_0()
            .h_9()
            .px_3()
            .gap_1()
            .child(
                div()
                    .id("days-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title.clone())
                    .test_support()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(today)
            .child(back)
            .child(on)
    }

    /// An entry on its day.
    fn chip(
        &self,
        place: usize,
        day: NaiveDate,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<ObservedElement<Stateful<gpui_kit::Div>>> {
        let entry = self.data.shown.entries.get(place)?;
        let roles = cx.roles();
        let title = self.data.title(entry);
        let has_cursor = self.cursor.as_ref() == Some(&entry.id);
        let is_open = self.open_id() == Some(&entry.id);
        let has_ring =
            has_cursor && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let is_stopped = self.data.stopped.keys().any(|it| it.0 == entry.id);
        let is_calendar = self.view.layout == Layout::Calendar;
        let weeks = self.days.weeks.clone();
        let (id, of) = (entry.id.clone(), entry.id.clone());
        let held = Held {
            entry: entry.id.clone(),
            title: title.clone(),
        };
        let chip = h_flex()
            .id(SharedString::from(format!("day-entry-{}", entry.id)))
            .role(Role::ListItem)
            .aria_label(format!("{title}, {}", releases::date(day)))
            .aria_selected(is_open)
            .test_support()
            .when(has_cursor, |it| it.track_focus(&self.focus))
            .relative()
            .flex_shrink_0()
            .h(px(22.))
            .min_w_0()
            .px_1p5()
            .rounded(cx.theme().radius)
            .bg(if is_open {
                roles.selected
            } else {
                roles.pressed
            })
            .when(is_open, |it| it.border_1().border_color(roles.accent))
            .hover(|it| it.bg(cx.roles().hover))
            .cursor_pointer()
            .text_xs()
            .gap_1()
            .when(is_stopped, |it| {
                let icon = Icon::new(IconName::TriangleAlert).xsmall().flex_shrink_0();
                it.child(icon.text_color(roles.warning))
            })
            .child(name("day-entry", title))
            .when(has_ring && is_calendar, |it| {
                it.on_prepaint(move |bounds, window, _| {
                    scroll_to(bounds.dilate(px(4.)), &weeks, window)
                })
            })
            .when(has_ring, |it| it.child(focus_ring(roles.focus, cx)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_entry(&id, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let Some(entry) = this.data.entry(&of).cloned() else {
                        return;
                    };
                    this.cursor = Some(of.clone());
                    this.menu_of_entry(&entry, None, event.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            // Nothing on the timeline takes it.
            .when(self.may.is_ok() && is_calendar, |it| {
                it.on_drag(held, |held, _, _, cx| cx.new(|_| held.clone()))
            });
        Some(self.with_place(chip, has_cursor))
    }

    pub(super) fn draw_calendar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(field) = self.group_field(&Kind::Date) else {
            let text = "A calendar needs a field with a date, and this database has none.";
            return self.no_field(text, cx);
        };
        let month = first_of(self.looked_at());
        let start = month.week(self.help.week_start).first_day();
        let next = by_months(month, 1);
        let weeks = ((next - start).num_days() as u64).div_ceil(7);
        let end = start + Later::new(weeks * 7);
        let has_entries = self.keep_cursor(|day| (start..end).contains(&day));
        let roles = cx.roles();
        let names = (0..7).map(|at| {
            let day = (start + Later::new(at)).format("%a").to_string();
            div().flex_1().min_w_0().px_1p5().child(day)
        });
        let names = h_flex()
            .flex_shrink_0()
            .h_6()
            .px_3()
            .text_xs()
            .text_color(roles.text_muted)
            .children(names.collect::<Vec<_>>());
        let mut rows = Vec::new();
        for week in 0..weeks {
            let mut days = Vec::new();
            for at in 0..7 {
                let day = start + Later::new(week * 7 + at);
                days.push(self.day(day, first_of(day) != month, &field.id, window, cx));
            }
            rows.push(h_flex().items_stretch().children(days));
        }
        let grid = v_flex()
            .border_t_1()
            .border_l_1()
            .border_color(roles.line)
            .children(rows);
        let title = month.format("%B %Y").to_string();
        v_flex()
            .id("database-calendar")
            .role(Role::List)
            .aria_label(format!("Calendar by {}", field.name))
            .key_context(LIST)
            .when(!has_entries, |it| it.track_focus(&self.focus))
            .on_key_down(cx.listener(Self::on_day_key))
            .test_support()
            .size_full()
            .child(self.day_head(title, "month", cx))
            .child(names)
            .child(
                div()
                    .id("calendar-days")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.days.weeks)
                    .px_3()
                    .pb_3()
                    .child(grid),
            )
            .into_any_element()
    }

    fn day(
        &self,
        day: NaiveDate,
        is_faint: bool,
        field: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let from = self.days.entries.partition_point(|it| it.0 < day);
        let to = self.days.entries.partition_point(|it| it.0 <= day);
        let here: Vec<usize> = self.days.entries[from..to].iter().map(|it| it.1).collect();
        // The one with the keyboard always shows.
        let mut shown: Vec<usize> = here.iter().copied().take(FEW).collect();
        let has_cursor =
            |it: &usize| Some(&self.data.shown.entries[*it].id) == self.cursor.as_ref();
        if let Some(cursor) = here.iter().skip(FEW).find(|it| has_cursor(it)) {
            shown[FEW - 1] = *cursor;
        }
        let rest = here.len() - shown.len();
        let is_today = day == self.today();
        let when = releases::date(day);
        let more = (rest > 0).then(|| {
            let this = cx.weak_entity();
            let all: Vec<_> = here
                .iter()
                .map(|it| {
                    let entry = &self.data.shown.entries[*it];
                    (entry.id.clone(), self.data.title(entry))
                })
                .collect();
            Button::new(SharedString::from(format!("more-{day}")))
                .ghost()
                .xsmall()
                .label(format!("+{}", thousands(rest as u64)))
                // The arrows go to each of them.
                .tab_stop(false)
                .accessibility_label(format!("All {} entries on {when}", here.len()))
                .dropdown_menu(move |menu, _, _| {
                    let menu = menu.scrollable(true).max_h(px(320.));
                    all.iter().fold(menu, |menu, (id, title)| {
                        let (this, id) = (this.clone(), id.clone());
                        let item = PopupMenuItem::new(title.clone());
                        menu.item(item.on_click(move |_, window, cx| {
                            let (this, id) = (this.clone(), id.clone());
                            window.defer(cx, move |window, cx| {
                                let _ = this.update(cx, |it, cx| it.open_entry(&id, window, cx));
                            });
                        }))
                    })
                })
        });
        // Both don't fit beside the number in a narrow window.
        let has_room = rest == 0 || self.body_width() >= 7. * 90.;
        let add = (self.may.is_ok() && has_room).then(|| {
            let field = field.to_string();
            let add = Button::new(SharedString::from(format!("add-on-{day}")))
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                // "Add entry" above it does this for the keyboard.
                .tab_stop(false)
                .accessibility_label(format!("Add entry on {when}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = (field.clone(), Value::Day(day));
                    this.add_entry([value].into_iter().collect(), cx);
                }));
            unseen(div()).group_hover("day", seen).child(add)
        });
        let number = div()
            .flex_1()
            .text_xs()
            .text_color(match (is_today, is_faint) {
                (true, _) => roles.accent_text,
                (_, true) => roles.text_muted,
                _ => roles.text,
            })
            .when(is_today, |it| it.font_weight(FontWeight::SEMIBOLD))
            .child(day.day().to_string());
        let mut chips = Vec::new();
        for place in shown {
            chips.extend(self.chip(place, day, window, cx));
        }
        let selected = roles.selected;
        v_flex()
            .id(SharedString::from(format!("day-{day}")))
            .group("day")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h(px(DAY))
            .p_1()
            .gap_0p5()
            .border_b_1()
            .border_r_1()
            .border_color(roles.line)
            .when(is_faint, |it| it.bg(roles.day_off))
            .drag_over::<Held>(move |style, _, _, _| style.bg(selected))
            .on_drop(cx.listener(move |this, held: &Held, _, cx| {
                this.move_to_day(&held.entry, day, cx);
            }))
            .child(
                h_flex()
                    .h_5()
                    .px_0p5()
                    .child(number)
                    .children(more)
                    .children(add),
            )
            .children(chips)
            .into_any_element()
    }

    /// The entries that show on the timeline, one line for each that lies over another.
    fn lanes(&self) -> Lanes {
        let (from, day, count) = self.range();
        let key = (from, day, self.body_width());
        if let Some((of, lanes)) = &*self.days.lanes.borrow()
            && *of == key
        {
            return lanes.clone();
        }
        let days = self.days.entries.iter();
        let days = days.filter(|it| (from..from + count).contains(&number(it.0)));
        let days: Vec<_> = days
            .map(|(on, place)| {
                let x = (number(*on) - from) as f64 * day;
                let title = self.data.title(&self.data.shown.entries[*place]);
                (*place, x, x + f64::from(chip_width(&title)) + 6.)
            })
            .collect();
        let places: Vec<_> = days.iter().map(|it| (it.1, it.2)).collect();
        let mut lanes: Vec<Vec<(usize, f32)>> = Vec::new();
        for (lane, (place, x, _)) in axis::lanes(&places).into_iter().zip(&days) {
            if lanes.len() <= lane {
                lanes.resize_with(lane + 1, Vec::new);
            }
            lanes[lane].push((*place, *x as f32));
        }
        let lanes = Rc::new(lanes);
        *self.days.lanes.borrow_mut() = Some((key, lanes.clone()));
        lanes
    }

    pub(super) fn draw_timeline(&mut self, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(field) = self.group_field(&Kind::Date) else {
            let text = "A timeline needs a field with a date, and this database has none.";
            return self.no_field(text, cx);
        };
        let (from, day, count) = self.range();
        let has_entries = self.keep_cursor(|it| (from..from + count).contains(&number(it)));
        let lanes = self.lanes();
        let roles = cx.roles();
        let x = move |it: i64| ((it - from) as f64 * day) as f32;
        let (lower, upper) = axis::units(day, self.help.week_start);
        let line = |unit, is_upper: bool| {
            let parts = axis::parts(unit, from, from + count, is_upper);
            let parts = parts.into_iter().map(|part| {
                // The name of what began before it stays in view.
                let left = x(part.first).max(0.);
                let width = x(part.end) - left;
                let has_room = width >= 8. + LETTER * part.name.chars().count() as f32;
                div()
                    .absolute()
                    .left(px(left))
                    .w(px(width))
                    .h_full()
                    .px_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(is_upper, |it| it.font_weight(FontWeight::SEMIBOLD))
                    .when(has_room, |it| it.child(part.name))
            });
            let line = div().relative().flex_shrink_0().h_5().overflow_hidden();
            line.text_xs().children(parts.collect::<Vec<_>>())
        };
        let lines = axis::parts(lower, from, from + count, false);
        let lines = lines.into_iter().map(|part| {
            let line = div().absolute().top_0().bottom_0().w(px(1.));
            line.left(px(x(part.first))).bg(roles.line)
        });
        let today = number(self.today());
        let today = (from..from + count).contains(&today).then(|| {
            let line = div().id("today-line").absolute().top_0().bottom_0();
            line.left(px(x(today) + day as f32 / 2. - 1.))
                .w(px(2.))
                .bg(roles.accent_text)
                .test_support()
        });
        let zoom = {
            let (this, now) = (cx.weak_entity(), self.days.zoom);
            let label = ZOOMS
                .iter()
                .find(|it| it.0 == now)
                .map_or("Months", |it| it.1);
            Button::new("zoom")
                .ghost()
                .small()
                .label(label)
                .dropdown_caret(true)
                .accessibility_label(format!("Zoom: {label}"))
                .dropdown_menu(move |menu, _, _| {
                    ZOOMS.iter().fold(menu, |menu, (zoom, label)| {
                        let (this, zoom) = (this.clone(), *zoom);
                        let item = PopupMenuItem::new(*label).checked(zoom == now);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.days.zoom = zoom;
                                cx.notify();
                            });
                        }))
                    })
                })
        };
        let sizes = Rc::new(vec![size(px(0.), px(LANE)); lanes.len()]);
        let list = v_virtual_list(
            cx.entity(),
            "timeline-lanes",
            sizes,
            move |this, range: Range<usize>, window, cx| {
                let lanes = this.lanes();
                let mut rows = Vec::new();
                for lane in range {
                    let mut chips = Vec::new();
                    for (place, left) in lanes.get(lane).into_iter().flatten() {
                        let Some(entry) = this.data.shown.entries.get(*place) else {
                            continue;
                        };
                        let field = this.group_field(&Kind::Date);
                        let day = field.and_then(|it| this.day_of(entry.value(&it.id)));
                        let width = chip_width(&this.data.title(entry));
                        let Some(chip) = day.and_then(|it| this.chip(*place, it, window, cx))
                        else {
                            continue;
                        };
                        chips.push(
                            div()
                                .absolute()
                                .left(px(*left))
                                .top(px(4.))
                                .max_w(px(width))
                                .child(chip),
                        );
                    }
                    rows.push(div().relative().w_full().h(px(LANE)).children(chips));
                }
                rows
            },
        );
        let list = list.size_full().track_scroll(&self.days.scroll);
        let nothing = lanes.is_empty().then(|| {
            let text = "Nothing in these days.";
            div().p_4().child(super::cell::says("no-days", text, cx))
        });
        let title = format!(
            "{} to {}",
            releases::date(date(from)),
            releases::date(date(from + count - 1))
        );
        v_flex()
            .id("database-timeline")
            .role(Role::List)
            .aria_label(format!("Timeline by {}", field.name))
            .key_context(LIST)
            .when(!has_entries, |it| it.track_focus(&self.focus))
            .on_key_down(cx.listener(Self::on_day_key))
            .test_support()
            .size_full()
            .overflow_hidden()
            .child(self.day_head(title, "days", cx).child(zoom))
            .child(line(upper, true).text_color(roles.text))
            .child(
                line(lower, false)
                    .text_color(roles.text_muted)
                    .border_b_1()
                    .border_color(roles.line),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .children(lines.collect::<Vec<_>>())
                    .children(today)
                    .children(nothing)
                    .child(list)
                    .vertical_scrollbar(&self.days.scroll),
            )
            .into_any_element()
    }
}
