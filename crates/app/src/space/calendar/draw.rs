//! The month on the screen, and what is in the hand.

use chrono::{Datelike, NaiveDate};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, CursorStyle, FontWeight, Hsla, IntoElement, MouseButton,
    Pixels, Point, Render, Role, SharedString, Stateful, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::Input,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div, point,
    prelude::*,
    px, relative,
};
use jirst_core::{
    month::{Entry, Piece, Week},
    spans::Grip,
};

use super::side::SIDE;
use super::{Calendar, Dates, Held, Rights, Side, is_weekend, popup::Popup, range};
use crate::{
    board::card::{is_new_key, shown_key, summary, work_type_of},
    plan::Marks,
    shortcuts::CARDS,
    theme::{ActiveRoles, left_behind, lifted_shadow, ring},
    ui::{StatusCategory, chosen, search_icon},
    window_tabs::opens::*,
};

/// The height of a line in a week, with the room below it.
const LINE: f32 = 22.;
/// Of the number of the day.
const HEAD: f32 = 26.;
/// Room for two lines, and "+3 more".
const LOWEST: f32 = HEAD + 3. * LINE + 2.;
/// A day that is narrower shows nothing of its work.
const NARROWEST: f32 = 64.;
/// Where someone takes an edge of an entry.
const GRIP: Pixels = px(6.);

/// Follows the pointer.
pub struct InHand {
    name: SharedString,
    /// The dates it would get.
    dates: Option<SharedString>,
}

impl InHand {
    pub fn new(name: SharedString) -> InHand {
        InHand { name, dates: None }
    }

    pub fn say(&mut self, dates: Option<String>, cx: &mut Context<Self>) {
        self.dates = dates.map(Into::into);
        cx.notify();
    }
}

impl Render for InHand {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let dates = self.dates.clone().map(|dates| {
            let line = div().text_xs().text_color(roles.text_muted);
            line.flex_shrink_0().child(dates)
        });
        h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .max_w(px(280.))
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(roles.text)
            .child(div().min_w_0().truncate().child(self.name.clone()))
            .children(dates)
    }
}

/// What the screen says about an entry.
pub(super) struct Shown {
    pub icon: Icon,
    /// In its bar, where a key would leave no room for the rest.
    pub short: SharedString,
    pub title: SharedString,
    /// Its status, dates and what is special about it.
    pub about: Vec<String>,
    /// Such as when Jira didn't take a change.
    pub needs_someone: bool,
    /// Its last day is over, and it isn't done.
    pub is_overdue: bool,
    /// Text, background and edge.
    pub colours: (Hsla, Hsla, Option<Hsla>),
}

/// Where the days are. All weeks are as high.
pub(super) struct Layout {
    /// The days of a week that show, from 0 to 6.
    days: Vec<usize>,
    pub height: f32,
}

impl Calendar {
    pub(super) fn layout(&self) -> Layout {
        let weeks = self.weeks.as_deref().unwrap_or_default();
        let is_shown = |at: &usize| {
            self.view.weekends || weeks.first().is_none_or(|week| !is_weekend(week.day(*at)))
        };
        let height = f32::from(self.bounds.get().size.height) / weeks.len().max(1) as f32;
        Layout {
            days: (0..7).filter(is_shown).collect(),
            height: height.max(LOWEST),
        }
    }

    /// Whether a panel is over the days, because there is too little room for both.
    pub(crate) fn is_covered(&self) -> bool {
        self.side.is_some() && self.is_narrow()
    }

    fn is_narrow(&self) -> bool {
        let room = f32::from(self.room.get()) - f32::from(SIDE);
        self.room.get() > px(0.) && room < NARROWEST * self.layout().days.len() as f32
    }

    /// The day under the pointer.
    pub(super) fn day_at(&self, at: Point<Pixels>) -> Option<NaiveDate> {
        let bounds = self.bounds.get();
        if !bounds.contains(&at) {
            return None;
        }
        let layout = self.layout();
        let from = at - bounds.origin - self.scroll.offset();
        let column = f32::from(from.x) / f32::from(bounds.size.width) * layout.days.len() as f32;
        let week = (f32::from(from.y) / layout.height) as usize;
        let week = self.weeks.as_ref()?.get(week)?;
        Some(week.day(*layout.days.get(column as usize)?))
    }

    /// Below the number of a day.
    pub(super) fn below(&self, day: NaiveDate) -> Point<Pixels> {
        let (bounds, layout) = (self.bounds.get(), self.layout());
        let mut weeks = self.weeks.iter().flat_map(|weeks| weeks.iter());
        let row = weeks.position(|week| (week.day(0)..=week.day(6)).contains(&day));
        let first = self.weeks.as_ref().map(|it| it[0].day(0));
        let column = first.map_or(0, |first| (day - first).num_days().rem_euclid(7) as usize);
        let column = layout.days.iter().position(|it| *it == column);
        let width = f32::from(bounds.size.width) / layout.days.len() as f32;
        let x = column.unwrap_or(0) as f32 * width;
        let y = row.unwrap_or(0) as f32 * layout.height + HEAD;
        bounds.origin + self.scroll.offset() + point(px(x), px(y))
    }

    pub(super) fn shown(&self, entry: &Entry, cx: &App) -> Option<Shown> {
        let roles = cx.roles();
        let dates = self.moving.as_ref().filter(|it| it.entry == *entry);
        let dates = dates.map(|it| it.to).or_else(|| self.dates(entry))?;
        let is_saving = self.moving.as_ref().is_some_and(|it| it.entry == *entry);
        let mut about = Vec::new();
        let plain = (roles.text, roles.raised, Some(roles.line_input));
        let mut is_overdue = false;
        let mut shown = match entry {
            Entry::Item(id) => {
                let area = self.area.read(cx);
                let (item, names) = (self.item(*id, cx)?, area.names()?);
                let kind = item.first("issuetype")?;
                let status = item.first("status")?;
                let category = StatusCategory::of(names.status_category(&status.id));
                is_overdue = dates.1 < self.today() && category != StatusCategory::Done;
                let (text, tint) = match is_overdue {
                    true => (roles.danger, roles.danger_tint),
                    false => category.colors(roles),
                };
                let name = names.status_name(&status.id).unwrap_or(&status.name);
                about.push(name.to_string());
                about.push(own_dates(dates));
                let title = format!("{} {}", shown_key(&item.key), summary(item));
                let mark = area.mark(*id);
                about.extend(mark.map(ToString::to_string));
                about.extend(self.changed(entry).map(|(was, _)| was.to_string()));
                Shown {
                    icon: work_type_of(&kind.id, names).icon(cx),
                    needs_someone: mark.is_some(),
                    short: match is_new_key(&item.key) {
                        true => title.clone().into(),
                        false => summary(item).to_string().into(),
                    },
                    title: title.into(),
                    about,
                    is_overdue,
                    colours: (text, tint, None),
                }
            }
            Entry::Sprint(_) => {
                let sprint = self.reference(entry)?;
                about.push(sprint_state(sprint.json["state"].as_str()).into());
                about.push(own_dates(dates));
                Shown {
                    icon: Icon::new(IconName::RefreshCw),
                    short: sprint.name.clone().into(),
                    title: sprint.name.clone().into(),
                    about,
                    needs_someone: false,
                    is_overdue,
                    colours: plain,
                }
            }
            Entry::Version(_) => {
                let version = self.reference(entry)?;
                let is_released = version.json["released"] == true;
                about.push(
                    if is_released {
                        "Released"
                    } else {
                        "Unreleased"
                    }
                    .into(),
                );
                about.push(own_dates(dates));
                is_overdue = !is_released && dates.1 < self.today();
                let space = super::id_of(&version.json["projectId"]);
                let title = match space == self.space {
                    true => version.name.clone(),
                    false => {
                        let space = self.space_name(&space, cx);
                        format!("{space}: {}", version.name)
                    }
                };
                Shown {
                    icon: Icon::new(IconName::Milestone),
                    short: title.clone().into(),
                    title: title.into(),
                    about,
                    needs_someone: false,
                    is_overdue,
                    colours: plain,
                }
            }
        };
        shown.is_overdue = is_overdue;
        if is_overdue {
            shown.about.push("Overdue".into());
        }
        if is_saving {
            shown.about.push("Saving…".into());
            shown.short = format!("Saving… {}", shown.short).into();
        }
        Some(shown)
    }

    /// What the scenario of a plan changed about the dates of a work item.
    fn changed(&self, entry: &Entry) -> Option<(SharedString, &Marks)> {
        let (Some(plan), Entry::Item(id)) = (&self.plan, entry) else {
            return None;
        };
        Some((plan.marks.on_bar(*id, &plan.dated_by)?, &plan.marks))
    }

    pub(super) fn space_name(&self, id: &str, cx: &App) -> String {
        let shell = self.shell.upgrade();
        let name = shell.and_then(|it| Some(it.read(cx).space(id)?.name.clone()));
        name.unwrap_or_default()
    }

    /// The month, the search and what opens the panels.
    pub(super) fn top(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = self.month.format("%B %Y").to_string();
        let page = |id: &'static str, icon, label: &'static str, forward: bool| {
            Button::new(id)
                .ghost()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.turn(forward, cx)))
        };
        let today = Button::new("today").label("Today");
        let today = today.on_click(cx.listener(|this, _, _, cx| this.go_to_today(cx)));
        let filter = &self.view.filter;
        let is_filtered = !filter.fields.is_empty() || !filter.text.trim().is_empty();
        let clear = is_filtered.then(|| {
            Button::new("clear-filters")
                .link()
                .small()
                .label("Clear filters")
                .on_click(cx.listener(|this, _, window, cx| this.clear_filters(window, cx)))
        });
        let toggle = |side: Side, id: &'static str, label: &'static str| {
            let is_on = self.side == Some(side);
            chosen(Button::new(id), is_on, cx)
                .ghost()
                .small()
                .toggled(is_on)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_side(side, cx)))
        };
        let search = Input::new(&self.search)
            .id("search-calendar")
            .aria_label("Search this calendar")
            .cleanable(true)
            .prefix(search_icon(cx));
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_start()
            .gap_x_2()
            .gap_y_1()
            .px_4()
            // In a plan the tabs above it already have this room.
            .when(self.plan.is_none(), |it| it.pt_2())
            .pb_2()
            .child(
                h_flex()
                    .gap_1()
                    .child(today)
                    .child(page(
                        "previous",
                        IconName::ChevronLeft,
                        "Previous month",
                        false,
                    ))
                    .child(page("next", IconName::ChevronRight, "Next month", true))
                    .child(
                        div()
                            .id("month")
                            .role(Role::Heading)
                            .aria_label(title.clone())
                            .test_support()
                            // As wide as "September 2027", so nothing after it moves.
                            .min_w(px(132.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .child(div().w(px(200.)).child(search))
            .child(self.bar.clone())
            // Small buttons, on one line with the search.
            .children(clear.map(|it| h_flex().h_8().child(it)))
            .child(
                h_flex()
                    .h_8()
                    .ml_auto()
                    .gap_2()
                    .child(toggle(
                        Side::Unscheduled,
                        "unscheduled-work",
                        "Unscheduled work",
                    ))
                    .child({
                        let settings = toggle(Side::Settings, "view-settings", "View settings");
                        settings.icon(IconName::SlidersHorizontal)
                    }),
            )
            .into_any_element()
    }

    pub(super) fn grid(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let layout = self.layout();
        let Some(weeks) = self.weeks.clone() else {
            let text = "Loading work items";
            return div()
                .id("calendar-loading")
                .role(Role::Status)
                .aria_label(text)
                .flex_1()
                .p_4()
                .text_color(roles.text_muted)
                .child(text)
                .into_any_element();
        };
        let has_keyboard = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let names = layout.days.iter().filter_map(|at| {
            let day = weeks.first()?.day(*at);
            let name = div()
                .id(("day-name", *at))
                .role(Role::ColumnHeader)
                .aria_label(day.format("%A").to_string());
            let name = name.flex_1().min_w_0().px_2().text_center();
            Some(name.child(day.format("%a").to_string()))
        });
        let names = h_flex()
            .flex_shrink_0()
            .h_6()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(roles.text_muted)
            .children(names);
        let rows: Vec<_> = weeks
            .iter()
            .map(|week| self.week(week, &layout, has_keyboard, cx))
            .collect();
        let (bounds, this) = (self.bounds.clone(), cx.weak_entity());
        let month = self.month.format("%B %Y").to_string();
        let grid = v_flex()
            .id("days")
            .role(Role::Grid)
            .aria_label(format!("{month}, by day"))
            .test_support()
            .track_focus(&self.focus)
            .tab_stop(true)
            .key_context(CARDS)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_prepaint(move |now, _, cx| {
                if bounds.replace(now) != now {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .on_drag_move(
                cx.listener(|this, event: &gpui_kit::DragMoveEvent<Held>, _, cx| {
                    this.drag_to(event.event.position, cx);
                }),
            )
            .on_drop(cx.listener(|this, _: &Held, window, cx| this.drop_here(window, cx)))
            .children(rows);
        // Here the month turns when something stays there.
        let turns = self.turning.as_ref().and_then(|it| match it.0 {
            super::Edge::Left => Some(true),
            super::Edge::Right => Some(false),
            _ => None,
        });
        let turns = turns.map(|is_left| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(super::EDGE)
                .map(|it| if is_left { it.left_0() } else { it.right_0() })
                .bg(roles.selected)
        });
        let days = div()
            .relative()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_l_1()
            .border_color(roles.line)
            .child(grid)
            .children(turns)
            .vertical_scrollbar(&self.scroll);
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pl_4()
            .child(names)
            .child(days)
            .into_any_element()
    }

    fn week(
        &mut self,
        week: &Week,
        layout: &Layout,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_shown = |it: &&Piece| {
            layout
                .days
                .iter()
                .any(|day| (it.first..=it.last).contains(day))
        };
        let shown: Vec<&Piece> = week.pieces.iter().filter(is_shown).collect();
        let fit = ((layout.height - HEAD - 2.) / LINE) as usize;
        let lines = shown.iter().map(|it| it.line + 1).max().unwrap_or(0);
        // The last line says how many there are more.
        let fit = if lines > fit { fit - 1 } else { fit };
        let days: Vec<_> = layout
            .days
            .iter()
            .map(|at| {
                let mut here: Vec<_> = shown
                    .iter()
                    .filter(|it| (it.first..=it.last).contains(at))
                    .collect();
                here.sort_by_key(|it| it.line);
                let what = self.listed(&here, cx);
                self.day(week.day(*at), what, layout, has_keyboard, cx)
            })
            .collect();
        let more: Vec<_> = layout
            .days
            .iter()
            .enumerate()
            .filter_map(|(column, at)| {
                let hidden = shown.iter();
                let hidden =
                    hidden.filter(|it| it.line >= fit && (it.first..=it.last).contains(at));
                let hidden = hidden.count();
                (hidden > 0).then(|| {
                    let day = week.day(*at);
                    let more = Button::new(SharedString::from(format!("more-{day}")))
                        .link()
                        .xsmall()
                        // Enter on the day opens the same list.
                        .tab_stop(false)
                        .label(format!("+{hidden} more"))
                        .accessibility_label(format!("{hidden} more on {}", spoken(day)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The day below it makes a new one.
                            cx.stop_propagation();
                            this.open_list(day, window, cx);
                        }));
                    div()
                        .absolute()
                        .left(relative(column as f32 / layout.days.len() as f32))
                        .top(px(HEAD + fit as f32 * LINE))
                        .px_1()
                        .child(more)
                })
            })
            .collect();
        let pieces: Vec<_> = shown
            .iter()
            .filter(|it| it.line < fit)
            .filter_map(|it| self.piece(week, it, &layout.days, cx))
            .collect();
        h_flex()
            .id(SharedString::from(format!("week-{}", week.monday_or_first)))
            .role(Role::Row)
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(layout.height))
            .items_start()
            .children(days)
            .children(pieces)
            .children(more)
            .into_any_element()
    }

    /// What a screen reader says after the day.
    fn listed(&self, here: &[&&Piece], cx: &App) -> String {
        const NAMED: usize = 3;
        let named = here.iter().take(NAMED);
        let named = named.filter_map(|it| self.shown(&it.entry, cx));
        let mut text: Vec<String> = named
            .map(|it| match it.is_overdue {
                true => format!("{}, overdue", it.title),
                false => it.title.to_string(),
            })
            .collect();
        if here.len() > NAMED {
            text.push(format!("and {} more", here.len() - NAMED));
        }
        text.join(", ")
    }

    fn day(
        &self,
        day: NaiveDate,
        what: String,
        layout: &Layout,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let is_today = day == self.today();
        let is_other = (day.year(), day.month()) != (self.month.year(), self.month.month());
        let is_target = self.target.as_ref().is_some_and(|it| it.contains(&day));
        // It stays clear for which days the open form is.
        let is_target = is_target || self.new_days().is_some_and(|days| days.contains(&day));
        let has_cursor = has_keyboard && day == self.cursor;
        let number = match day.day() {
            1 => day.format("%-d %b").to_string(),
            day => day.to_string(),
        };
        let number = div()
            .h_5()
            .min_w_5()
            .px_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_xs()
            .map(|it| match (is_today, is_other) {
                (true, _) => it
                    .bg(roles.accent)
                    .text_color(roles.on_accent)
                    .font_weight(FontWeight::SEMIBOLD),
                (_, true) => it.text_color(roles.text_muted),
                _ => it,
            })
            .child(number);
        let label = match what.is_empty() {
            true => spoken(day),
            false => format!("{}: {what}", spoken(day)),
        };
        let label = if is_today {
            format!("Today, {label}")
        } else {
            label
        };
        let this = cx.weak_entity();
        let is_empty_handed = self.hand.is_none();
        let can_create = self.can_create();
        let id = SharedString::from(format!("day-{day}"));
        div()
            .id(id)
            .role(Role::GridCell)
            .aria_label(label)
            .aria_selected(day == self.cursor)
            .when(has_cursor, |it| it.aria_active_descendant())
            .test_support()
            .flex_1()
            .min_w_0()
            .h(px(layout.height))
            .p(px(3.))
            .border_r_1()
            .border_b_1()
            .border_color(roles.line)
            .bg(match (is_target, is_other, is_weekend(day)) {
                (true, ..) => roles.selected,
                (_, true, _) => roles.page,
                (_, _, true) => roles.day_off,
                _ => roles.raised,
            })
            .when(is_empty_handed && can_create, |it| {
                it.hover(|it| it.bg(roles.raised_hover))
            })
            .when(has_cursor, |it| {
                let mut edge = ring(roles.accent_text, 2.);
                edge.inset = true;
                it.shadow(vec![edge])
            })
            .when(can_create, |it| {
                it.on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                    let closed = this.closed_at.take();
                    if let ClickEvent::Mouse(click) = click
                        && closed == Some(click.down.position)
                    {
                        return;
                    }
                    this.start_new(None, day, window, cx);
                }))
                .on_drag(Held::New(day), move |held, _, _, cx| {
                    let pick = |this: &mut Calendar, cx: &mut Context<Calendar>| {
                        this.pick_up(held.clone(), "New work item".into(), cx)
                    };
                    let nothing = |cx: &mut App| cx.new(|_| InHand::new("".into()));
                    let chip = this.update(cx, pick);
                    chip.unwrap_or_else(|_| nothing(cx))
                })
            })
            .child(h_flex().justify_center().child(number))
            .into_any_element()
    }

    /// The bar of an entry in one week.
    fn piece(
        &mut self,
        week: &Week,
        piece: &Piece,
        days: &[usize],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let is_here = |day: &usize| (piece.first..=piece.last).contains(day);
        let first = days.iter().position(is_here)?;
        let last = days.iter().rposition(is_here)?;
        let begins = piece.begins && days[first] == piece.first;
        let ends = piece.ends && days[last] == piece.last;
        let shown = self.shown(&piece.entry, cx)?;
        let rights = self.can_move(&piece.entry, cx);
        let dates = self.dates(&piece.entry)?;
        let count = days.len() as f32;
        let id = match &piece.entry {
            Entry::Item(id) => format!("item-{id}"),
            Entry::Sprint(id) => format!("sprint-{id}"),
            Entry::Version(id) => format!("version-{id}"),
        };
        let id = SharedString::from(match piece.begins {
            true => id,
            false => format!("{id}-{}", week.monday_or_first),
        });
        let name = shown.title.clone();
        let bar = self.bar(id.clone(), &piece.entry, shown, rights, cx);
        let bar = bar
            .h(px(LINE - 2.))
            .when(!begins, |bar| bar.rounded_l_none())
            .when(!ends, |bar| bar.rounded_r_none());
        let (shown_days, this) = (days[first..=last].to_vec(), cx.weak_entity());
        let from_day = {
            let week = week.clone();
            move |x: f32| {
                let at = (x * shown_days.len() as f32).max(0.) as usize;
                week.day(shown_days[at.min(shown_days.len() - 1)])
            }
        };
        let width = f32::from(self.bounds.get().size.width) * (last - first + 1) as f32 / count;
        let entry = piece.entry.clone();
        let take = |grip: Grip, from: Option<NaiveDate>| {
            let (entry, name, this) = (entry.clone(), name.clone(), this.clone());
            let from_day = from_day.clone();
            // Without a pointer that moved yet, the day comes from where it was pressed.
            let held = Held::Entry {
                entry,
                grip,
                from: from.unwrap_or(dates.1),
                dates,
            };
            let pick = move |held: &Held, offset: Point<Pixels>, _: &mut Window, cx: &mut App| {
                let mut held = held.clone();
                if let (Held::Entry { from: day, .. }, None) = (&mut held, from) {
                    *day = from_day(f32::from(offset.x) / width);
                }
                let chip = this.update(cx, |this, cx| this.pick_up(held, name.clone(), cx));
                chip.unwrap_or_else(|_| cx.new(|_| InHand::new("".into())))
            };
            (held, pick)
        };
        let edge = |grip: Grip, day: NaiveDate| {
            let side = if grip == Grip::Start { "start" } else { "end" };
            let (held, pick) = take(grip, Some(day));
            div()
                .id(SharedString::from(format!("{side}-{id}")))
                .absolute()
                .top_0()
                .bottom_0()
                .w(GRIP)
                .cursor(CursorStyle::ResizeLeftRight)
                .map(|it| match grip {
                    Grip::Start => it.left_0(),
                    _ => it.right_0(),
                })
                .on_drag(held, pick)
                .test_support()
        };
        let shown_start = dates.0.filter(|start| *start <= dates.1).unwrap_or(dates.1);
        let is_free = self.hand.is_none();
        let bar = bar
            .when(rights.due.is_ok(), |bar| {
                let (held, pick) = take(Grip::Whole, None);
                bar.cursor(CursorStyle::OpenHand).on_drag(held, pick)
            })
            .when(begins && rights.start.is_ok() && is_free, |bar| {
                bar.child(edge(Grip::Start, shown_start))
            })
            .when(ends && rights.due.is_ok() && is_free, |bar| {
                bar.child(edge(Grip::End, dates.1))
            });
        let held = self.hand.as_ref().map(|hand| &hand.held);
        let is_held = matches!(held, Some(Held::Entry { entry, .. }) if *entry == piece.entry);
        let place = div()
            .absolute()
            .left(relative(first as f32 / count))
            .w(relative((last - first + 1) as f32 / count))
            .top(px(HEAD + piece.line as f32 * LINE))
            .when(begins, |it| it.pl(px(2.)))
            // The line between the days stays in view.
            .when(ends, |it| it.pr(px(3.)))
            .when(is_held, left_behind)
            .child(bar.test_support());
        Some(place.into_any_element())
    }

    /// An entry as a bar. The list of a day has the same. Tests find it after `test_support`.
    pub(super) fn bar(
        &self,
        id: SharedString,
        entry: &Entry,
        shown: Shown,
        rights: Rights,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui_kit::Div> {
        let roles = cx.roles();
        let (text, tint, line) = shown.colours;
        let about = shown.about.join(", ");
        let why = match (entry, rights.due, rights.start) {
            (_, Err(why), _) => Some(why),
            (Entry::Item(_), _, Err(why)) => Some(why),
            _ => None,
        };
        let label = format!("{}, {about}", shown.title);
        let (title, hint) = (shown.title.clone(), SharedString::from(about));
        let is_selected = self.selected.as_ref() == Some(entry);
        let (to_open, to_menu) = (entry.clone(), entry.clone());
        let shell = self.shell.upgrade();
        let has_menu = shell.is_some_and(|it| it.read(cx).editing.is_floating());
        let covered = has_menu || self.popup.is_some();
        h_flex()
            .id(id)
            .role(Role::Button)
            .aria_label(match why {
                Some(why) => format!("{label}. {why}"),
                None => label,
            })
            .relative()
            .w_full()
            .px_1p5()
            .gap_1()
            .overflow_hidden()
            .rounded(cx.theme().radius_tokens().sm)
            .bg(tint)
            .text_color(text)
            .text_xs()
            .when_some(line, |bar, line| bar.border_1().border_color(line))
            .when(is_selected, |bar| {
                let mut edge = ring(roles.accent_text, if self.by_key { 2. } else { 1. });
                edge.inset = true;
                bar.shadow(vec![edge])
            })
            // The day below it has to know when something is dropped.
            .when(self.hand.is_none(), |bar| {
                bar.occlude().when(!is_selected, |bar| {
                    bar.hover(|bar| {
                        let mut edge = ring(text, 1.);
                        edge.inset = true;
                        bar.shadow(vec![edge])
                    })
                })
            })
            // It would cover what a click opens.
            .when(!covered, |bar| {
                bar.tooltip(move |window, cx| {
                    let (title, hint) = (title.clone(), hint.clone());
                    Tooltip::element(move |_, cx| {
                        let muted = cx.roles().text_muted;
                        v_flex()
                            .max_w(px(320.))
                            .child(title.clone())
                            .child(div().text_xs().child(hint.clone()))
                            .children(why.map(|why| div().text_xs().text_color(muted).child(why)))
                    })
                    .build(window, cx)
                })
            })
            .on_open(cx.listener(move |this, click: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_entry(&to_open, click.position(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &gpui_kit::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(&to_menu, press.position, window, cx);
                }),
            )
            .child(
                match (shown.needs_someone, shown.is_overdue) {
                    (true, _) => Icon::new(IconName::TriangleAlert),
                    (_, true) => Icon::new(IconName::Clock),
                    _ => shown.icon,
                }
                .size_3()
                .flex_shrink_0(),
            )
            .child(div().min_w_0().truncate().child(shown.short))
            .children(self.changed(entry).map(|(_, marks)| marks.corner(cx)))
    }

    /// Opens a work item in the panel, and says more about the others.
    pub(super) fn open_entry(
        &mut self,
        entry: &Entry,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match entry {
            Entry::Item(id) => self.open_item(*id, window, cx),
            entry => {
                self.selected = Some(entry.clone());
                self.show_popup(Popup::About(entry.clone(), at), window, cx);
            }
        }
    }

    fn open_menu(
        &mut self,
        entry: &Entry,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Entry::Item(item) = *entry else {
            return self.open_entry(entry, at, window, cx);
        };
        self.selected = Some(entry.clone());
        self.leave_popup();
        cx.notify();
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let choose = crate::shell::Shell::open_card_menu;
            let _ = shell.update(cx, |shell, cx| {
                shell.choose_at(at, choose, item, window, cx)
            });
        });
    }
}

/// As someone would say it. A start after the end is said, because the calendar can't show it.
fn own_dates((start, end): Dates) -> String {
    match start {
        Some(start) if start > end => {
            format!(
                "Due {}, but starts {}",
                range(None, end, true),
                range(None, start, true)
            )
        }
        start => range(start, end, true),
    }
}

pub(super) fn sprint_state(state: Option<&str>) -> &'static str {
    match state {
        Some("active") => "Active",
        Some("closed") => "Closed",
        _ => "Future",
    }
}

/// Such as "Thursday 14 January 2027".
pub(super) fn spoken(day: NaiveDate) -> String {
    day.format("%A %-d %B %Y").to_string()
}
