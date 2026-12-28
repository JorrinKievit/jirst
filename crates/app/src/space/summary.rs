//! The summary of a space: how its work is going, in numbers and charts.

#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use chrono::{DateTime, NaiveDate, Utc, Weekday};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, HighlightStyle, IntoElement,
    Pixels, Render, Role, ScrollHandle, SharedString, Stateful, StyledText, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    facts::{Fact, Facts},
    jql::Names,
    query::{Choice, Control, FieldFilter, FilterOn, Found, Test},
    summary::{self, DATES, FILTERS, Progress, Slice, lately, summary},
};

use crate::{
    all_work::basic::InSpaces,
    board::{
        BoardArea,
        card::{summary as title_of, work_type_of},
    },
    charts::{self, BarChart, ChartColour, ChartState, PieChart, Series},
    create::Start,
    fields::{DateStyle, choice::Look},
    filter_bar::{self, FilterBar, FilterChanged, Offers},
    releases::{progress, progress_text},
    screens::Screen,
    shell::{LocalCopy, Shell, ago, thousands},
    shortcuts::LIST,
    theme::{ActiveRoles, raised_shadow, ring},
    ui::{Note, name, notes_below, person, problem, scroll_to},
    window_tabs::opens::*,
};

/// Its tab is there once this is true.
pub const READY: bool = true;

/// Narrower than this, the cards are two by two and the charts below each other.
pub(crate) const WIDE: Pixels = px(760.);
/// The slices of a pie: one per colour, and the last is "Other" when there are more.
const SLICES: usize = 8;
/// How many rows a part has before "Show all".
pub(crate) const ROWS: usize = 8;
/// How many work items "What happened lately" is about.
const LATEST: usize = 50;
/// How many changes it shows at a time.
const CHANGES: usize = 20;

/// The parts that show only their first rows until someone wants all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Types,
    People,
    Epics,
}

/// One change in "What happened lately".
struct Line {
    item: u64,
    key: SharedString,
    title: SharedString,
    who: SharedString,
    /// Their account.
    who_id: Option<SharedString>,
    /// Such as "changed the status to Done".
    did: SharedString,
    at: DateTime<Utc>,
}

/// The rows of a part, for the keyboard.
#[derive(Default)]
struct Rows {
    handles: Vec<FocusHandle>,
    /// The one that Tab goes to.
    current: usize,
}

/// Where the keyboard can be. Each part is one tab stop, and the arrow keys go through its rows.
#[derive(Default)]
pub(crate) struct Stops {
    parts: Rc<RefCell<HashMap<&'static str, Rows>>>,
    /// The part and row that the keyboard is on.
    here: Option<(&'static str, usize)>,
    /// It just got there, so it has to come into view.
    is_new: Rc<Cell<bool>>,
}

impl Stops {
    /// Before the rows are made, because the row with the focus is the tab stop of its part.
    pub fn follow(&mut self, window: &Window, cx: &App) {
        let mut here = None;
        for (part, rows) in self.parts.borrow_mut().iter_mut() {
            let mut handles = rows.handles.iter();
            if let Some(at) = handles.position(|it| it.contains_focused(window, cx)) {
                rows.current = at;
                here = Some((*part, at));
            }
        }
        if here != self.here {
            self.here = here;
            self.is_new
                .set(here.is_some() && window.last_input_was_keyboard());
        }
    }

    /// Row `at` of the `count` that a part has now.
    fn handle(&self, part: &'static str, (at, count): (usize, usize), cx: &App) -> FocusHandle {
        let mut parts = self.parts.borrow_mut();
        let rows = parts.entry(part).or_default();
        rows.handles.resize_with(count, || cx.focus_handle());
        rows.current = rows.current.min(count - 1);
        rows.handles[at].clone().tab_stop(at == rows.current)
    }

    /// Something that opens with a click or Enter, as one of the rows of a part.
    pub fn row(
        &self,
        element: Stateful<Div>,
        part: &'static str,
        (at, count): (usize, usize),
        scroll: &ScrollHandle,
        cx: &App,
    ) -> Stateful<Div> {
        let handle = self.handle(part, (at, count), cx);
        let parts = self.parts.clone();
        let row = pressed(element, cx).track_focus(&handle).key_context(LIST);
        let row = row.on_key_down(move |event, window, cx| {
            let to = match event.keystroke.key.as_str() {
                _ if event.keystroke.modifiers.modified() => return,
                "up" => at.saturating_sub(1),
                "down" => (at + 1).min(count - 1),
                "home" => 0,
                "end" => count - 1,
                _ => return,
            };
            let to = parts.borrow()[part].handles[to].clone();
            to.focus(window, cx);
            cx.stop_propagation();
        });
        self.in_view(row, (part, at), scroll)
    }

    /// A chart, which has a focus of its own. It comes into view too. GPUI Kit does that only for
    /// its own controls.
    pub fn holder(
        &self,
        part: &'static str,
        inside: impl IntoElement,
        scroll: &ScrollHandle,
        cx: &App,
    ) -> Div {
        let handle = self.handle(part, (0, 1), cx).tab_stop(false);
        let holder = div().track_focus(&handle);
        self.in_view(holder.child(inside), (part, 0), scroll)
    }

    fn in_view<E: ParentElement>(
        &self,
        element: E,
        place: (&'static str, usize),
        scroll: &ScrollHandle,
    ) -> E {
        if self.here != Some(place) {
            return element;
        }
        let (is_new, scroll) = (self.is_new.clone(), scroll.clone());
        element.on_prepaint(move |bounds, window, _| {
            if is_new.take() {
                // With room for the ring around it.
                scroll_to(bounds.dilate(px(4.)), &scroll, window);
            }
        })
    }
}

/// What the numbers were worked out from: another one means that they are old.
type Version = (u64, NaiveDate);

struct Shown {
    summary: summary::Summary,
    lines: Vec<Line>,
    /// There are more changes than lines.
    has_more: bool,
    /// The history of these isn't here yet.
    missing: Vec<Missing>,
}

/// A work item and when it changed: after another change its history is missing again.
type Missing = (u64, Option<DateTime<Utc>>);

/// What a filter on a space offers, and its dates.
pub(crate) struct WithDates(pub InSpaces);

impl Offers for WithDates {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        self.0.fields(cx)
    }

    fn field(&self, id: &str, cx: &App) -> FilterOn {
        match id {
            DATES => FilterOn {
                id: DATES.into(),
                name: "Dates".into(),
                control: Control::Period,
            },
            id => self.0.field(id, cx),
        }
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        self.0.options(field, test, cx)
    }

    fn look(&self, field: &str, id: &str, cx: &App) -> Look {
        self.0.look(field, id, cx)
    }

    fn me(&self, cx: &App) -> String {
        self.0.me(cx)
    }

    fn week_start(&self, cx: &App) -> Weekday {
        self.0.week_start(cx)
    }
}

pub struct Summary {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    copy: LocalCopy,
    space: String,
    board: Option<String>,
    filters: Vec<FieldFilter>,
    bar: Entity<FilterBar>,
    /// `Err` when a filter has something that is gone. `None` until the work items are here.
    shown: Option<Result<Shown, ()>>,
    version: Option<Version>,
    /// The histories that sync was asked for last.
    asked: Vec<Missing>,
    /// These show all their rows.
    unfolded: Vec<Part>,
    changes: usize,
    pie: Entity<ChartState>,
    bars: Entity<ChartState>,
    width: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    stops: Stops,
    _listening: [Subscription; 4],
}

impl Summary {
    pub fn new(
        shell: &Shell,
        (space, board): (&str, Option<&str>),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<Summary> {
        let (this, area, copy) = (
            cx.weak_entity(),
            shell.board_area.clone(),
            shell.copy.clone(),
        );
        let known = shell.spaces().iter().find(|it| it.id == space);
        let key = known.and_then(|it| it.json["key"].as_str());
        let here = Choice {
            name: key.unwrap_or_default().into(),
            ids: vec![space.into()],
        };
        cx.new(|cx| {
            let offers = Rc::new(WithDates(InSpaces::one(area.downgrade(), here)));
            let bar = cx.new(|cx| FilterBar::new(offers, false, cx.focus_handle()));
            let [pie, bars] = [(); 2].map(|()| cx.new(|cx| ChartState::new(cx)));
            let listening = [
                cx.observe(&area, |_, _, cx| cx.notify()),
                cx.observe(&pie, |_, _, cx| cx.notify()),
                cx.observe(&bars, |_, _, cx| cx.notify()),
                cx.subscribe_in(&bar, window, |this: &mut Summary, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    let mut filters = this.filters.clone();
                    match filters.iter_mut().find(|it| it.field == filter.field) {
                        Some(old) => *old = filter.clone(),
                        None => filters.push(filter.clone()),
                    }
                    filters.retain(|it| !it.test.is_empty());
                    this.set_filters(filters, window, cx);
                }),
            ];
            let mut this = Summary {
                shell: this,
                area,
                copy,
                space: space.into(),
                board: board.map(String::from),
                filters: Vec::new(),
                bar,
                shown: None,
                version: None,
                asked: Vec::new(),
                unfolded: Vec::new(),
                changes: CHANGES,
                pie,
                bars,
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(window.viewport_size().width - px(260.))),
                scroll: ScrollHandle::new(),
                stops: Stops::default(),
                _listening: listening,
            };
            this.set_filters(Vec::new(), window, cx);
            this
        })
    }

    fn set_filters(
        &mut self,
        filters: Vec<FieldFilter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filters = filters;
        self.version = None;
        self.changes = CHANGES;
        let fixed = [DATES].into_iter().chain(FILTERS).map(String::from);
        let (fixed, filters) = (fixed.collect(), self.filters.clone());
        self.bar
            .update(cx, |bar, cx| bar.show(fixed, filters, window, cx));
        cx.notify();
    }

    /// Works the numbers out again when something changed or another day began.
    /// With `JIRST_TIMING=1`, prints how long that took.
    fn follow(&mut self, cx: &App) {
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return;
        };
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else { return };
        let now = Utc::now();
        let zone = store.time_zone().ok().flatten().unwrap_or(Tz::UTC);
        let version = (area.version(), now.with_timezone(&zone).date_naive());
        if self.version == Some(version) {
            return;
        }
        self.version = Some(version);
        let started = std::env::var_os("JIRST_TIMING").map(|_| std::time::Instant::now());
        let items = index.iter().filter(|it| it.has("project", &self.space));
        let items: Vec<u64> = items.map(|it| it.id).collect();
        let found = summary(&items, &self.filters, index, names, now, zone);
        self.shown = Some(match found {
            Err(_) => Err(()),
            Ok(summary) => {
                // Every work item that the filters leave has a place in the types of work.
                let left = summary.work_types.iter().flat_map(|it| &it.items);
                let mut left: Vec<_> = left.filter_map(|id| index.item(*id)).collect();
                left.sort_by_cached_key(|it| std::cmp::Reverse((updated(it), it.id)));
                left.truncate(LATEST);
                let ids: Vec<u64> = left.iter().map(|it| it.id).collect();
                let entries = store.history_of(&ids);
                let missing = store.without_history(&ids);
                // What can't be read isn't here either.
                let missing = missing.ok().filter(|_| entries.is_ok()).unwrap_or(ids);
                let missing = missing.into_iter();
                let missing = missing.map(|id| (id, index.item(id).and_then(updated)));
                let entries = entries.unwrap_or_default();
                let mut found = lately(&entries, self.changes + 1);
                let has_more = found.len() > self.changes;
                found.truncate(self.changes);
                let lines = found.into_iter().filter_map(|(id, change)| {
                    let item = index.item(id)?;
                    let by = change[0].by.as_ref().filter(|by| !by.name.is_empty());
                    Some(Line {
                        item: id,
                        key: item.key.to_string().into(),
                        title: title_of(item).to_string().into(),
                        who_id: by.map(|by| by.id.clone().into()),
                        who: by.map_or("Someone".into(), |by| by.name.clone().into()),
                        did: store.words_of(id, change).ok()?.into(),
                        at: change[0].at,
                    })
                });
                Ok(Shown {
                    lines: lines.filter(|it| !it.did.is_empty()).collect(),
                    has_more,
                    missing: missing.collect(),
                    summary,
                })
            }
        });
        if let Some(started) = started {
            println!("summary: {} ms", started.elapsed().as_millis());
        }
    }

    /// Has sync fetch the histories that "What happened lately" misses.
    fn ask(&mut self, cx: &App) {
        let Some(Ok(shown)) = &self.shown else { return };
        if self.asked == shown.missing {
            return;
        }
        self.asked = shown.missing.clone();
        if let Some(shell) = self.shell.upgrade().filter(|_| !self.asked.is_empty())
            && let Some(sync) = &shell.read(cx).sync
        {
            sync.want_history(self.asked.iter().map(|it| it.0).collect());
        }
    }

    /// Does something with the shell, which draws this screen and so is busy now.
    fn tell(
        &self,
        window: &mut Window,
        cx: &mut App,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    /// Opens the list with exactly these work items.
    fn open(&self, title: String, items: Vec<u64>, window: &mut Window, cx: &mut App) {
        if items.is_empty() {
            return;
        }
        let to = Screen::SpaceList {
            space: self.space.clone(),
            board: self.board.clone(),
            only: Some((title, items)),
        };
        self.tell(window, cx, |shell, window, cx| shell.go(to, window, cx));
    }

    fn open_other(&self, space: String, window: &mut Window, cx: &mut App) {
        self.tell(window, cx, move |shell, window, cx| {
            shell.open_any_space(&space, window, cx);
        });
    }

    fn row(
        &self,
        element: Stateful<Div>,
        part: &'static str,
        place: (usize, usize),
        cx: &App,
    ) -> Stateful<Div> {
        self.stops.row(element, part, place, &self.scroll, cx)
    }

    fn holder(&self, part: &'static str, inside: impl IntoElement, cx: &App) -> Div {
        self.stops.holder(part, inside, &self.scroll, cx)
    }

    fn is_wide(&self) -> bool {
        self.width.get() >= WIDE
    }

    /// When the cards are about, such as "in the last 7 days".
    fn period(&self, is_ahead: bool) -> String {
        let dates = self.filters.iter().find(|it| it.field == DATES);
        match dates.map(|it| &it.test) {
            None if is_ahead => "in the next 7 days".into(),
            None => "in the last 7 days".into(),
            Some(Test::ThisWeek) => "this week".into(),
            Some(test) => {
                let text = filter_bar::summary(test, DATES, DateStyle::of_system());
                match test {
                    Test::Last { .. } | Test::Next { .. } => {
                        let text = text.replacen("The", "the", 1);
                        format!("in {}", text.replacen(" 1 ", " ", 1))
                    }
                    Test::Dates { from, to } if from == to => format!("on {text}"),
                    Test::Dates {
                        from: Some(_),
                        to: Some(_),
                    } => format!("from {text}"),
                    // "From" or "Until" one day.
                    _ => text
                        .replacen("From", "from", 1)
                        .replacen("Until", "until", 1),
                }
            }
        }
    }

    fn cards(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let what = ["completed", "updated", "created", "due"];
        let cards = what.into_iter().zip(&shown.summary.cards).enumerate();
        let cards = cards.map(|(at, (what, items))| {
            let roles = cx.roles();
            let when = self.period(at == 3);
            let count = thousands(items.len() as u64);
            let title = format!("{count} {what} {when}");
            let is_empty = items.is_empty();
            let items = items.clone();
            let label = title.clone();
            v_flex()
                .id(what)
                .aria_label(label)
                .min_w_0()
                .px_4()
                .py_3()
                .rounded(cx.theme().radius_lg)
                .bg(roles.raised)
                .shadow(raised_shadow(cx))
                .map(|card| match is_empty {
                    true => card.role(Role::Note),
                    false => self.row(card, what, (0, 1), cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.open(title.clone(), items.clone(), window, cx);
                        },
                    )),
                })
                .child(
                    h_flex()
                        .items_baseline()
                        .gap_1p5()
                        // Muted, because a zero has nothing to open.
                        .when(is_empty, |it| it.text_color(roles.text_muted))
                        .child(crate::ui::title(div()).child(count))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(what),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(roles.text_muted)
                        .child(name("when", when)),
                )
                .test_support()
        });
        let cards: Vec<_> = cards.collect();
        let columns = if self.is_wide() { 4 } else { 2 };
        div().grid().grid_cols(columns).gap_3().children(cards)
    }

    fn statuses(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let all = &shown.summary.statuses;
        let named = |it: &Slice, cx: &App| match &it.of {
            Some(of) => self
                .with_names(cx, |names| names.status_name(&of.id).map(String::from))
                .unwrap_or_else(|| of.name.to_string()),
            None => "None".into(),
        };
        let own = if all.len() > SLICES {
            SLICES - 1
        } else {
            SLICES
        };
        let mut slices: Vec<(String, Vec<u64>)> = Vec::new();
        for (at, it) in all.iter().enumerate() {
            match slices.last_mut().filter(|_| at > own) {
                Some((_, items)) => items.extend(&it.items),
                None if at == own => slices.push(("Other".into(), it.items.clone())),
                None => slices.push((named(it, cx), it.items.clone())),
            }
        }
        const COLOURS: [ChartColour; SLICES] = [
            ChartColour::One,
            ChartColour::Two,
            ChartColour::Three,
            ChartColour::Four,
            ChartColour::Five,
            ChartColour::Six,
            ChartColour::Seven,
            ChartColour::Eight,
        ];
        let is_other = |at: usize| at == own && all.len() > SLICES;
        let parts = slices
            .iter()
            .enumerate()
            .map(|(at, (name, items))| charts::Slice {
                name: name.clone().into(),
                colour: match is_other(at) {
                    true => ChartColour::Quiet,
                    false => COLOURS[at],
                },
                value: items.len() as f64,
            });
        let label = in_words("Status overview", &slices);
        let parts: Vec<_> = parts.collect();
        let chart = PieChart::new(&self.pie, label, "No work items", parts);
        let this = cx.weak_entity();
        let chart = chart.on_open(move |marked, window, cx| {
            let (status, items) = slices[marked.index].clone();
            let title = format!("{} in {status}", count(items.len()));
            let _ = this.update(cx, |this, cx| this.open(title, items, window, cx));
        });
        let about = match self.filters.iter().any(|it| it.field == DATES) {
            true => "",
            false => "Without work finished more than 14 days ago",
        };
        // Its percentages are above those of the rows below it.
        let chart = self.holder("pie", chart, cx).mx_neg_2();
        tile("statuses", "Status overview", about, cx).child(chart)
    }

    fn priorities(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let slices = shown.summary.priorities.iter().map(|it| {
            let name = it.of.as_ref().map(|of| {
                let now = self.with_names(cx, |names| {
                    let mut all = names.priorities();
                    all.find(|(id, _)| *id == &*of.id).map(|(_, it)| it.into())
                });
                now.unwrap_or_else(|| of.name.to_string())
            });
            (name.unwrap_or("None".into()), it.items.clone())
        });
        let slices: Vec<(String, Vec<u64>)> = slices.collect();
        let label = in_words("Priorities", &slices);
        let places: Vec<String> = slices.iter().map(|(name, _)| name.clone()).collect();
        let points = slices.iter().enumerate();
        let points = points.map(|(at, (_, items))| (at as f64, items.len() as f64));
        let series = Series::new("Work items", ChartColour::One, points);
        let this = cx.weak_entity();
        // As high as the part beside it, which has a line below its heading without dates.
        let height = match self.filters.iter().any(|it| it.field == DATES) {
            true => 200.,
            false => 220.,
        };
        let chart = BarChart::new(&self.bars, label, "No work items", places)
            .bars(series)
            .height(px(height))
            .on_open(move |marked, window, cx| {
                let (priority, items) = slices[marked.index].clone();
                let title = format!("{} with priority {priority}", count(items.len()));
                let _ = this.update(cx, |this, cx| this.open(title, items, window, cx));
            });
        tile("priorities", "Priorities", "", cx).child(self.holder("bars", chart, cx))
    }

    /// A part with a bar for each thing, and its share of all of them.
    fn shares(
        &self,
        (part, slices): (Part, &[Slice]),
        (id, heading, about): (&'static str, &'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> Div {
        let total: usize = slices.iter().map(|it| it.items.len()).sum();
        let most = slices.iter().map(|it| it.items.len()).max().unwrap_or(1);
        let shown = slices.len().min(self.most_rows(part));
        let rows = slices.iter().take(shown).enumerate();
        let rows = rows.map(|(at, it)| {
            let items = it.items.clone();
            let (icon, text, title) = match part {
                Part::People => {
                    let who = it.of.as_ref().map(|of| SharedString::from(&*of.name));
                    let title = match &who {
                        Some(who) => format!("{} assigned to {who}", open_items(items.len())),
                        None => format!("{} without an assignee", open_items(items.len())),
                    };
                    let text = who.clone().unwrap_or("Unassigned".into());
                    let id = it.of.as_ref().map(|of| of.id.to_string());
                    (person(who, cx).of(id).into_any_element(), text, title)
                }
                _ => {
                    let of = it.of.as_ref();
                    let (icon, text) = self.with_type(of.map(|it| &*it.id), cx);
                    let text = text.or(of.map(|it| it.name.to_string()));
                    let text = SharedString::from(text.unwrap_or("None".into()));
                    let title = format!("{} of type {text}", count(items.len()));
                    (icon, text, title)
                }
            };
            let number = thousands(items.len() as u64);
            let share = charts::share(items.len() as f64, total as f64);
            let label = format!("{text}: {number}, {share}");
            let roles = cx.roles();
            let row = h_flex()
                .id((id, at))
                .aria_label(label)
                .h_8()
                .px_2()
                .gap_2()
                .rounded(cx.theme().radius)
                .child(div().flex_shrink_0().child(icon))
                .child(div().w(relative(0.35)).min_w_0().child(name("what", text)))
                .child(
                    div().flex_1().h(px(6.)).child(
                        div()
                            .h_full()
                            .min_w(px(2.))
                            .w(relative(items.len() as f32 / most as f32))
                            .rounded_full()
                            .bg(roles.chart_1),
                    ),
                )
                .child(div().w_12().flex_shrink_0().text_right().child(number))
                .child(
                    div()
                        .w_10()
                        .flex_shrink_0()
                        .text_right()
                        .text_color(roles.text_muted)
                        .child(share),
                );
            self.row(row, id, (at, shown), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.open(title.clone(), items.clone(), window, cx);
                }))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        tile(id, heading, about, cx)
            .child(v_flex().mx_neg_2().text_sm().children(rows))
            .when(is_empty, |it| it.child(quiet("No open work", cx)))
            .children(self.show_all(part, slices.len(), cx))
    }

    fn epics(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let all = &shown.summary.epics;
        let is_filtered = !self.filters.is_empty();
        let area = self.area.clone();
        let index = area.read(cx).index();
        let shown = all.iter().take(self.most_rows(Part::Epics));
        let shown = shown.filter(|it| index.is_some_and(|index| index.item(it.item).is_some()));
        let shown: Vec<&Progress> = shown.collect();
        // An epic is one, and its child items another.
        let stops = |epics: &[&Progress]| {
            let children = epics.iter().filter(|it| !it.children.is_empty());
            epics.len() + children.count()
        };
        let all_stops = stops(&shown);
        let rows = shown.iter().enumerate().filter_map(|(at, epic)| {
            let Progress {
                item,
                children,
                to_do,
                in_progress,
                done,
            } = *epic;
            let (key, title) = {
                let facts = area.read(cx).index()?.item(*item)?;
                (facts.key.to_string(), title_of(facts).to_string())
            };
            let counts = [*to_do, *in_progress, *done];
            let words = match (children.is_empty(), is_filtered) {
                (true, true) => "No child items match".into(),
                (true, false) => "No child items".into(),
                _ => progress_text(counts),
            };
            let id = *item;
            let stop = stops(&shown[..at]);
            let open = h_flex()
                .id(("epic", at))
                .aria_label(format!("Open {key} {title}"))
                .min_w_0()
                .gap_2()
                .px_2()
                .rounded(cx.theme().radius)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(key.clone()),
                )
                .child(name("epic-name", title.clone()));
            let open = self
                .row(open, "epics", (stop, all_stops), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.tell(window, cx, move |shell, window, cx| {
                        shell.open_item(id, window, cx);
                    });
                }))
                .test_support();
            let children = children.clone();
            let label = format!("{} in {key}", count(children.len()));
            let how_far = v_flex()
                .id(("epic-children", at))
                .aria_label(format!("{key}: {words}"))
                .px_2()
                .py_1()
                .gap_1()
                .rounded(cx.theme().radius)
                .when(!children.is_empty(), |it| {
                    it.child(progress(format!("epic-bar-{at}"), counts, cx))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(words),
                );
            let how_far = match children.is_empty() {
                true => how_far.role(Role::Note),
                false => self
                    .row(how_far, "epics", (stop + 1, all_stops), cx)
                    .on_open(cx.listener(move |this, _, window, cx| {
                        this.open(label.clone(), children.clone(), window, cx);
                    })),
            };
            Some(v_flex().child(open).child(how_far.test_support()))
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        tile("epics", "Progress of epics", "", cx)
            .child(v_flex().mx_neg_2().gap_2().text_sm().children(rows))
            .when(is_empty, |it| {
                it.child(quiet(
                    if is_filtered {
                        "No epics match"
                    } else {
                        "No epics"
                    },
                    cx,
                ))
            })
            .children(self.show_all(Part::Epics, all.len(), cx))
    }

    fn related(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let shell = self.shell.upgrade();
        let rows = shown.summary.related.iter().take(ROWS);
        let rows = rows.filter_map(|(id, changed)| {
            let space = shell.as_ref()?.read(cx).space(id)?.name.clone();
            Some((id, changed, space))
        });
        let rows: Vec<_> = rows.collect();
        let shown = rows.len();
        let rows = rows.into_iter().enumerate();
        let rows = rows.map(|(at, (id, changed, space))| {
            let words = format!("{} changed", count(*changed));
            let row = h_flex()
                .id(("related", at))
                .aria_label(format!("Open {space}: {words}"))
                .h_8()
                .px_2()
                .gap_2()
                .rounded(cx.theme().radius)
                .child(div().flex_1().min_w_0().child(name("space", space)))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(cx.roles().text_muted)
                        .child(words),
                );
            let id = id.clone();
            let row = self.row(row, "related", (at, shown), cx);
            let row = row.on_click(cx.listener(move |this, _, window, cx| {
                this.open_other(id.clone(), window, cx);
            }));
            row.test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        let about = "Where people from here had work in the last 30 days";
        tile("related-spaces", "Related spaces", about, cx)
            .child(v_flex().mx_neg_2().text_sm().children(rows))
            .when(is_empty, |it| it.child(quiet("No other spaces", cx)))
    }

    fn lately(&self, shown: &Shown, cx: &mut Context<Self>) -> Div {
        let now = Utc::now();
        let rows = shown.lines.iter().enumerate().map(|(at, line)| {
            let Line {
                item,
                key,
                title,
                who,
                who_id,
                did,
                at: moment,
            } = line;
            let when = ago(*moment, now);
            let exact = crate::panel::time_text(*moment);
            let muted = cx.roles().text_muted;
            let row = h_flex()
                .id(("change", at))
                .aria_label(format!("{who} {did}, {key} {title}, {when}"))
                .items_start()
                .px_2()
                .py_1p5()
                .gap_2()
                .rounded(cx.theme().radius)
                .child(
                    div()
                        .flex_shrink_0()
                        .child(person(Some(who.clone()), cx).of(who_id.clone())),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div().line_clamp(2).child(
                                StyledText::new(format!("{who} {did}"))
                                    .with_highlights([(0..who.len(), bold())]),
                            ),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .text_xs()
                                .text_color(muted)
                                .child(div().flex_shrink_0().child(key.clone()))
                                .child(div().min_w_0().truncate().child(title.clone())),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted)
                        .child(when),
                )
                .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx));
            let item = *item;
            self.row(row, "changes", (at, shown.lines.len()), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.tell(window, cx, move |shell, window, cx| {
                        shell.open_item(item, window, cx);
                    });
                }))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty() && shown.missing.is_empty();
        let more = shown.has_more.then(|| {
            let more = Button::new("more-changes")
                .link()
                .small()
                .label("Show more");
            let more = more.on_click(cx.listener(|this, _, _, cx| {
                this.changes += CHANGES;
                this.version = None;
                cx.notify();
            }));
            h_flex().child(more)
        });
        let is_offline = self.area.read(cx).is_offline();
        let notes = (!shown.missing.is_empty()).then(|| Note {
            text: "Not complete yet".into(),
            detail: match is_offline {
                true => "Some history isn't here yet. It comes when the connection is back.",
                false => "Some history isn't here yet. Jirst keeps asking Jira for it.",
            }
            .into(),
            is_problem: false,
            button: None,
        });
        let notes = notes_below(notes.into_iter().collect(), cx);
        tile("lately", "What happened lately", "", cx)
            .child(v_flex().mx_neg_2().text_sm().children(rows))
            // Below the rows, so they don't move when it goes.
            .children(notes.map(|it| div().mx_neg_4().child(it)))
            .when(is_empty, |it| it.child(quiet("Nothing changed yet", cx)))
            .children(more)
    }

    fn most_rows(&self, part: Part) -> usize {
        match self.unfolded.contains(&part) {
            true => usize::MAX,
            false => ROWS,
        }
    }

    fn show_all(&self, part: Part, count: usize, cx: &mut Context<Self>) -> Option<Div> {
        let is_open = self.unfolded.contains(&part);
        let label = match is_open {
            true => "Show fewer".to_string(),
            false => format!("Show all {}", thousands(count as u64)),
        };
        let id = match part {
            Part::Types => "all-types",
            Part::People => "all-people",
            Part::Epics => "all-epics",
        };
        (count > ROWS).then(|| {
            let button = Button::new(id).link().small().label(label);
            let button = button.on_click(cx.listener(move |this, _, _, cx| {
                match is_open {
                    true => this.unfolded.retain(|it| *it != part),
                    false => this.unfolded.push(part),
                }
                cx.notify();
            }));
            h_flex().child(button)
        })
    }

    fn with_names<R>(&self, cx: &App, read: impl FnOnce(&Names) -> Option<R>) -> Option<R> {
        read(self.area.read(cx).names()?)
    }

    /// The icon of a work type, and its name of today.
    fn with_type(&self, id: Option<&str>, cx: &App) -> (AnyElement, Option<String>) {
        let found = id.and_then(|id| {
            self.with_names(cx, |names| {
                let name = names.work_type(id).map(|it| it.name.to_string());
                Some((work_type_of(id, names), name))
            })
        });
        let (kind, name) = found.unwrap_or((crate::ui::WorkType::Other, None));
        (kind.icon(cx).into_any_element(), name)
    }

    /// In place of the numbers.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let empty = |title: &'static str, text: &'static str| {
            let header = EmptyHeader::new()
                .title(EmptyTitle::new().child(title))
                .description(EmptyDescription::new().child(text));
            let status = div().id("nothing").role(Role::Status).aria_label(title);
            (status, Empty::new().header(header))
        };
        let (status, empty) = match self.shown.as_ref()? {
            Err(()) => {
                let text = "This filter has something that is gone. Clear the filters to go on.";
                let gone = div().id("gone").role(Role::Alert).aria_label(text);
                let gone = gone.p_4().child(problem(text, cx)).test_support();
                return Some(gone.into_any_element());
            }
            Ok(shown) if !shown.summary.work_types.is_empty() => return None,
            Ok(_) if !self.filters.is_empty() => {
                let (status, empty) = empty("No work items match", "Try a wider filter.");
                let clear = self.clear("clear-here", cx).label("Clear filters");
                let buttons = h_flex().justify_center().child(clear);
                (status, empty.content(EmptyContent::new().child(buttons)))
            }
            Ok(_) if self.area.read(cx).is_copying() => empty(
                "No work items yet",
                "They come in while Jirst copies the site.",
            ),
            Ok(_) => {
                let text = "Once there is work here, you see how it is going.";
                let (status, empty) = empty("No work items yet", text);
                let create = Button::new("create-here")
                    .icon(IconName::Plus)
                    .label("Create");
                let create = create.on_click(cx.listener(|this, _, window, cx| {
                    let space = Some(this.space.clone());
                    this.tell(window, cx, |shell, window, cx| {
                        let start = Start {
                            space,
                            ..Start::default()
                        };
                        shell.create(start, window, cx);
                    });
                }));
                let buttons = h_flex().justify_center().child(create);
                (status, empty.content(EmptyContent::new().child(buttons)))
            }
        };
        let nothing = status.size_full().child(empty).test_support();
        Some(nothing.into_any_element())
    }

    fn clear(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id).on_click(cx.listener(|this, _, window, cx| {
            this.set_filters(Vec::new(), window, cx);
        }))
    }

    fn parts(&self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let Shown { summary, .. } = shown;
        let is_business = self.shell.upgrade().is_some_and(|shell| {
            let space = shell.read(cx).space(&self.space).map(|it| &it.json);
            space.is_some_and(|it| it["projectTypeKey"] == "business")
        });
        // Without priorities there is nothing to compare.
        let has_priorities = summary.priorities.iter().any(|it| it.of.is_some());
        let types = ("types", "Types of work", "");
        let people = ("people", "Work per person", "Open work");
        let mut left = vec![self.statuses(shown, cx)];
        left.push(self.shares((Part::Types, &summary.work_types), types, cx));
        left.push(match is_business {
            true => self.related(shown, cx),
            false => self.epics(shown, cx),
        });
        let mut right = Vec::new();
        if has_priorities {
            right.push(self.priorities(shown, cx));
        }
        right.push(self.shares((Part::People, &summary.people), people, cx));
        right.push(self.lately(shown, cx));
        let column = |parts: Vec<Div>| v_flex().flex_1().min_w_0().gap_3().children(parts);
        let charts = match self.is_wide() {
            true => h_flex()
                .items_start()
                .gap_3()
                .child(column(left))
                .child(column(right)),
            false => {
                // As they are read from left to right.
                let (mut left, mut right) = (left.into_iter(), right.into_iter());
                let mut all = Vec::new();
                loop {
                    let pair = [left.next(), right.next()];
                    if pair.iter().all(Option::is_none) {
                        break;
                    }
                    all.extend(pair.into_iter().flatten());
                }
                column(all)
            }
        };
        let copying = self.area.read(cx).is_copying().then(|| Note {
            text: "Still copying. Some work items may be missing.".into(),
            detail: String::new().into(),
            is_problem: false,
            button: None,
        });
        let copying = notes_below(copying.into_iter().collect(), cx);
        v_flex()
            .px_4()
            .pt_1()
            .pb_4()
            .gap_3()
            .children(copying.map(|it| div().id("copying").mx_neg_4().child(it)))
            .child(self.cards(shown, cx))
            .child(charts)
            .into_any_element()
    }
}

fn updated(item: &Facts) -> Option<DateTime<Utc>> {
    match item.get("updated")? {
        Fact::Time(at) => Some(*at),
        _ => None,
    }
}

/// Something that opens with a click or Enter.
pub(crate) fn pressed(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let roles = cx.roles();
    let (hover, down, line) = (roles.hover, roles.pressed, roles.accent_text);
    let raised = roles.raised;
    element
        .role(Role::Button)
        .cursor_pointer()
        .hover(move |it| it.bg(hover))
        .active(move |it| it.bg(down))
        // The shadow fills what is see-through, so it needs a background.
        .focus_visible(move |it| it.bg(raised).shadow(vec![ring(line, 2.)]))
}

/// A part of the summary, with its heading.
pub(crate) fn tile(
    id: &'static str,
    heading: &'static str,
    about: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let about = about.into();
    let head = v_flex()
        .id(id)
        .role(Role::Heading)
        .aria_label(heading)
        .when(!about.is_empty(), |it| it.aria_description(about.clone()))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(heading),
        )
        .when(!about.is_empty(), |it| {
            let about = div().text_xs().child(about);
            it.child(about.text_color(cx.roles().text_muted))
        });
    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .rounded(cx.theme().radius_lg)
        .bg(cx.roles().raised)
        .shadow(raised_shadow(cx))
        .child(head.test_support())
}

fn bold() -> HighlightStyle {
    HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    }
}

pub(crate) fn quiet(text: &'static str, cx: &App) -> Div {
    let text = div().text_sm().child(text);
    text.text_color(cx.roles().text_muted)
}

pub(crate) fn count(items: usize) -> String {
    match items {
        1 => "1 work item".into(),
        items => format!("{} work items", thousands(items as u64)),
    }
}

fn open_items(items: usize) -> String {
    count(items).replacen(" work", " open work", 1)
}

/// The numbers of a chart, for a screen reader.
pub(crate) fn in_words(chart: &str, slices: &[(String, Vec<u64>)]) -> String {
    let parts = slices.iter();
    let parts = parts.map(|(name, items)| format!("{name} {}", thousands(items.len() as u64)));
    format!("{chart}: {}", parts.collect::<Vec<_>>().join(", "))
}

impl Render for Summary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        self.ask(cx);
        self.stops.follow(window, cx);
        let content = match (self.nothing(cx), &self.shown) {
            (Some(nothing), _) => nothing,
            (None, Some(Ok(shown))) => self.parts(shown, cx),
            _ => div().into_any_element(),
        };
        let clear = (!self.filters.is_empty()).then(|| {
            let clear = self.clear("clear-all", cx).link().small();
            clear.label("Clear filters")
        });
        let bar = h_flex()
            .flex_shrink_0()
            .items_start()
            .px_4()
            .py_2()
            .gap_2()
            .text_sm()
            .child(div().flex_1().min_w_0().child(self.bar.clone()))
            .children(clear.map(|it| h_flex().h_8().flex_shrink_0().child(it)));
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("summary")
            .aria_label("Summary")
            .size_full()
            .bg(cx.roles().page)
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .child(bar)
            .child(
                div()
                    .id("summary-parts")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(content)
                    .vertical_scrollbar(&self.scroll)
                    .test_support(),
            )
            .test_support()
    }
}
