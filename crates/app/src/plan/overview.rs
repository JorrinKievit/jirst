//! The summary of a plan: how its work is going in a period. Every number opens that work on the
//! timeline.

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    ops::RangeInclusive,
    rc::Rc,
    sync::Arc,
};

use chrono::{Datelike, Days, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, Hsla, IntoElement, Pixels, Render, Role,
    ScrollHandle, SharedString, Stateful, Subscription, WeakEntity, Window,
    assets::IconName,
    base::{ElementExt, TestSupportExt},
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    plan::{
        self, Estimate, Holds, Load, Opened, Overview as Numbers, Period, PeriodState, TeamWork,
    },
    query::{Choice, FieldFilter},
    releases::part,
    summary::{DATES, period},
};

use super::{
    PlanScreen,
    capacity::{too_many, words},
};
use crate::{
    all_work::basic::InSpaces,
    board::card::{shown_key, summary as title_of},
    charts::{self, ChartColour, ChartState, PieChart},
    filter_bar::{FilterBar, FilterChanged},
    releases::{bar, progress, progress_text},
    shell::thousands,
    space::summary::{ROWS, Stops, WIDE, WithDates, in_words, quiet, tile},
    theme::{ActiveRoles, raised_shadow},
    ui::{Hint, chosen, if_long, name, title},
    window_tabs::opens::*,
};

pub const READY: bool = true;

/// How far the period goes back and ahead, in days, until someone chooses another one. As in Jira.
const AROUND: (u64, u64) = (14, 28);

/// How many sprints or weeks of each team show at first.
const PERIODS: usize = 4;

/// The parts that show only their first rows until someone wants all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Tops,
    Blockers,
    Capacity,
    Teams,
}

pub struct Overview {
    plan: WeakEntity<PlanScreen>,
    dates: Option<FieldFilter>,
    bar: Entity<FilterBar>,
    pie: Entity<ChartState>,
    /// What [`Overview::found`] was worked out from.
    from: Option<(Arc<Opened>, RangeInclusive<NaiveDate>)>,
    found: Rc<Numbers>,
    /// The names of the teams of the plan in its order, and of every team by its id.
    teams: Vec<SharedString>,
    team_names: HashMap<String, SharedString>,
    /// What the capacity of the teams is in.
    unit: SharedString,
    /// The level whose progress shows. `None` is the highest one that has work.
    level: Option<i64>,
    /// The name of the only status whose progress shows.
    status: Option<SharedString>,
    /// The level that counts for the teams. `None` is that of stories, or the lowest above it.
    team_level: Option<i64>,
    unfolded: Vec<Part>,
    width: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    stops: Stops,
    _listening: [Subscription; 3],
}

/// Such as "from 27 Dec to 7 Feb".
fn days(dates: &RangeInclusive<NaiveDate>) -> String {
    // A year on both only when it isn't the same.
    let is_one_year = dates.start().year() == dates.end().year();
    let day = |day: &NaiveDate| match is_one_year && day != dates.end() {
        true => day.format("%-d %b").to_string(),
        false => day.format("%-d %b %Y").to_string(),
    };
    match (*dates.start(), *dates.end()) {
        (NaiveDate::MIN, NaiveDate::MAX) => "at any time".into(),
        (NaiveDate::MIN, _) => format!("until {}", day(dates.end())),
        (_, NaiveDate::MAX) => format!("from {}", day(dates.start())),
        (start, end) if start == end => format!("on {}", day(&start)),
        _ => format!("from {} to {}", day(dates.start()), day(dates.end())),
    }
}

/// A button that says what is chosen, with a list to choose something else.
fn choice<T: Clone + PartialEq + 'static>(
    id: &'static str,
    about: &str,
    all: Vec<(SharedString, T)>,
    now: T,
    // Whether it leaves something out.
    is_on: bool,
    set: fn(&mut Overview, T),
    cx: &mut Context<Overview>,
) -> AnyElement {
    let text = all.iter().find(|it| it.1 == now);
    let text = text.map(|it| it.0.clone()).unwrap_or_default();
    let text = format!("{about}: {text}");
    let this = cx.weak_entity();
    let button = Button::new(id)
        .ghost()
        .small()
        .max_w_full()
        .accessibility_label(text.clone())
        .child(div().min_w_0().truncate().child(text.clone()))
        .child(Icon::new(IconName::ChevronDown).xsmall());
    chosen(button, is_on, cx)
        .hint(if_long(&text))
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.scrollable(true).max_h(px(400.)).max_w(px(360.));
            all.iter().fold(menu, |menu, (text, value)| {
                let (this, value) = (this.clone(), value.clone());
                let line = PopupMenuItem::new(text.clone()).checked(value == now);
                menu.item(line.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        set(this, value.clone());
                        cx.notify();
                    });
                }))
            })
        })
        .into_any_element()
}

impl Overview {
    pub fn new(
        plan: &PlanScreen,
        this: WeakEntity<PlanScreen>,
        window: &mut Window,
        cx: &mut Context<PlanScreen>,
    ) -> Entity<Overview> {
        let (area, screen) = (plan.area.downgrade(), cx.entity());
        cx.new(|cx| {
            let everywhere = Choice {
                name: String::new(),
                ids: Vec::new(),
            };
            let offers = Rc::new(WithDates(InSpaces::one(area, everywhere)));
            let bar = cx.new(|cx| FilterBar::new(offers, false, cx.focus_handle()));
            let pie = cx.new(|cx| ChartState::new(cx));
            let listening = [
                cx.observe(&screen, |_, _, cx| cx.notify()),
                cx.observe(&pie, |_, _, cx| cx.notify()),
                cx.subscribe_in(&bar, window, |this: &mut Overview, _, event, window, cx| {
                    let FilterChanged(filter) = event;
                    this.dates = Some(filter.clone()).filter(|it| !it.test.is_empty());
                    this.show_dates(window, cx);
                }),
            ];
            let mut this = Overview {
                plan: this,
                dates: None,
                bar,
                pie,
                from: None,
                found: Rc::default(),
                teams: Vec::new(),
                team_names: HashMap::new(),
                unit: SharedString::default(),
                level: None,
                status: None,
                team_level: None,
                unfolded: Vec::new(),
                // Close enough for the first frame, beside the sidebar.
                width: Rc::new(Cell::new(window.viewport_size().width - px(260.))),
                scroll: ScrollHandle::new(),
                stops: Stops::default(),
                _listening: listening,
            };
            this.show_dates(window, cx);
            this
        })
    }

    fn show_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.dates.iter().cloned().collect();
        self.bar.update(cx, |bar, cx| {
            bar.show(vec![DATES.into()], filters, window, cx);
        });
        cx.notify();
    }

    /// Works the numbers out again when the plan or the period is another one.
    fn follow(&mut self, screen: &PlanScreen, cx: &App) -> Option<()> {
        let (plan, opened) = (screen.plan.as_ref()?, screen.opened.as_ref()?);
        let names = screen.area.read(cx).names()?;
        let today = Utc::now().with_timezone(&names.zone()).date_naive();
        let chosen = self.dates.as_ref();
        let dates = chosen.and_then(|it| period(&it.test, names, today));
        let dates = dates.unwrap_or_else(|| {
            let (back, ahead) = AROUND;
            today - Days::new(back)..=today + Days::new(ahead)
        });
        let is_same = self.from.as_ref();
        if is_same.is_some_and(|(of, days)| Arc::ptr_eq(of, opened) && *days == dates) {
            return Some(());
        }
        let days = |day: &NaiveDate| (*day - today).num_days().unsigned_abs();
        let is_long = days(dates.start()).max(days(dates.end())) > plan::AROUND_TODAY;
        self.found = Rc::new(plan::overview(plan, opened, &dates, names, today));
        self.from = Some((opened.clone(), dates));
        self.team_names = screen.team_names(cx);
        let unit = match plan.estimate {
            Estimate::Points => "Story points",
            Estimate::Days => "Days",
            Estimate::Hours => "Hours",
        };
        let limit = if is_long {
            ", at most a year from today"
        } else {
            ""
        };
        self.unit = format!("{unit} planned, of what fits{limit}").into();
        let teams = plan.teams.iter().map(|it| self.team_name(&it.id));
        self.teams = teams.collect();
        Some(())
    }

    fn team_name(&self, id: &str) -> SharedString {
        let name = self.team_names.get(id).cloned();
        name.unwrap_or("A team without a name".into())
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

    fn open(&self, items: Vec<u64>, window: &mut Window, cx: &mut App) {
        let plan = self.plan.clone();
        // It draws this, and is busy now.
        window.defer(cx, move |window, cx| {
            let _ = plan.update(cx, |plan, cx| plan.show_on_timeline(&items, window, cx));
        });
    }

    fn period(&self) -> String {
        let dates = self.from.as_ref().map(|it| days(&it.1));
        dates.unwrap_or_default()
    }

    fn cards(&self, cx: &mut Context<Self>) -> Div {
        let what = ["without assignee", "high priority", "late", "blocked"];
        let cards = what.into_iter().zip(&self.found.cards);
        let cards =
            cards.map(|(what, items)| {
                let (roles, is_empty) = (cx.roles(), items.is_empty());
                let number = thousands(items.len() as u64);
                let label = format!("{number} {what}, open work, {}", self.period());
                let items = items.clone();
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
                        false => self.row(card, what, (0, 1), cx).on_open(cx.listener(
                            move |this, _, window, cx| this.open(items.clone(), window, cx),
                        )),
                    })
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_1p5()
                            // Muted, because a zero has nothing to open.
                            .when(is_empty, |it| it.text_color(roles.text_muted))
                            .child(title(div()).child(number))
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
                            .child("open work"),
                    )
                    .test_support()
            });
        let cards: Vec<_> = cards.collect();
        let columns = if self.is_wide() { 4 } else { 2 };
        div().grid().grid_cols(columns).gap_3().children(cards)
    }

    fn is_wide(&self) -> bool {
        self.width.get() >= WIDE
    }

    fn statuses(&self, cx: &mut Context<Self>) -> Div {
        let kinds = [
            ("To do", ChartColour::Quiet),
            ("In progress", ChartColour::Remaining),
            ("Done", ChartColour::Done),
        ];
        let all = kinds.into_iter().zip(&self.found.statuses);
        let all = all.filter(|(_, items)| !items.is_empty());
        let all: Vec<_> = all.collect();
        let slices = all.iter().map(|((name, colour), items)| charts::Slice {
            name: (*name).into(),
            colour: *colour,
            value: items.len() as f64,
        });
        let slices: Vec<_> = slices.collect();
        let named = all.iter();
        let named = named.map(|((name, _), items)| (name.to_string(), items.to_vec()));
        let named: Vec<_> = named.collect();
        let label = in_words("Status overview", &named);
        let this = cx.weak_entity();
        let chart = PieChart::new(&self.pie, label, "No work in this period", slices);
        let chart = chart.on_open(move |marked, window, cx| {
            let items = named[marked.index].1.clone();
            let _ = this.update(cx, |this, cx| this.open(items, window, cx));
        });
        let chart = self.stops.holder("pie", chart, &self.scroll, cx);
        tile("statuses", "Status overview", "", cx).child(chart.mx_neg_2())
    }

    /// The key and summary of a work item, on one line.
    fn work(&self, item: u64, cx: &App) -> (String, Div) {
        let facts = self.from.as_ref();
        let facts = facts.and_then(|it| it.0.index.item(item));
        let (key, title) = match facts {
            Some(it) => (shown_key(&it.key).to_string(), title_of(it).to_string()),
            None => (String::new(), "Work that isn't on this computer".into()),
        };
        let line = h_flex()
            .min_w_0()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.roles().text_muted)
                    .child(key.clone()),
            )
            .child(name("work-name", title.clone()));
        (format!("{key} {title}"), line)
    }

    /// The levels above stories that have work, the highest first, and the one that shows.
    fn levels(&self) -> (Vec<i64>, Option<i64>) {
        let mut all: Vec<i64> = self.found.tops.iter().map(|it| it.level).collect();
        all.dedup();
        let now = self.level.filter(|it| all.contains(it));
        let now = now.or(all.first().copied());
        (all, now)
    }

    fn level_name(&self, level: i64, cx: &App) -> String {
        let screen = self.plan.upgrade();
        let area = screen.map(|it| it.read(cx).area.clone());
        let names = area.as_ref().and_then(|it| it.read(cx).names());
        let of = names.into_iter().flat_map(|names| {
            let levels = names.levels().into_iter();
            let ids = levels.filter(|it| it.1 == level).map(|it| it.0);
            ids.filter_map(|id| Some(names.work_type(id)?.name.to_string()))
        });
        let mut of: Vec<String> = of.collect();
        of.sort();
        of.dedup();
        of.join(", ")
    }

    /// The levels on which teams have work, the highest first, and the one that counts.
    fn team_levels(&self) -> (Vec<i64>, Option<i64>) {
        let mut all: Vec<i64> = self.found.teams.iter().map(|it| it.level).collect();
        all.dedup();
        let now = self.team_level.filter(|it| all.contains(it));
        let story = || all.iter().rfind(|it| **it >= 0).copied();
        let now = now.or_else(story).or(all.first().copied());
        (all, now)
    }

    /// The name of its status, and whether that is to do, in progress or done.
    fn status_of(&self, item: u64, cx: &App) -> Option<(SharedString, usize)> {
        let (opened, _) = self.from.as_ref()?;
        let item = opened.index.item(item)?;
        let status = item.first("status")?;
        let area = self.plan.upgrade()?.read(cx).area.clone();
        let names = area.read(cx).names()?;
        // Work items can still have an older name.
        let name = names.status_name(&status.id).unwrap_or(&status.name);
        Some((name.to_string().into(), part(item, names)))
    }

    /// The button to choose a level with, when there are several.
    fn level_choice(
        &self,
        id: &'static str,
        levels: &[i64],
        now: Option<i64>,
        set: fn(&mut Self, i64),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = now.filter(|_| levels.len() > 1)?;
        let named = levels.iter();
        let named = named.map(|it| (self.level_name(*it, cx).into(), *it));
        Some(choice(id, "Level", named.collect(), now, false, set, cx))
    }

    fn tops(&self, cx: &mut Context<Self>) -> Div {
        let (levels, now) = self.levels();
        let of_level = self.found.tops.iter().filter(|it| Some(it.level) == now);
        let of_level: Vec<_> = of_level
            .map(|it| (it, self.status_of(it.item, cx)))
            .collect();
        // One that nothing has now stays, or nobody could see why the list is empty.
        let gone = self.status.iter().map(|it| (it.clone(), usize::MAX));
        let known = of_level.iter().filter_map(|it| it.1.clone());
        let statuses: BTreeMap<SharedString, usize> = gone.chain(known).collect();
        let mut statuses: Vec<_> = statuses.into_iter().collect();
        statuses.sort_by_cached_key(|(name, part)| (*part, name.to_lowercase()));
        let is_chosen = |status: &Option<(SharedString, usize)>| {
            self.status.is_none() || status.as_ref().map(|it| &it.0) == self.status.as_ref()
        };
        let tops = of_level.iter().filter(|it| is_chosen(&it.1));
        let tops: Vec<_> = tops.map(|it| it.0).collect();
        let shown = tops.len().min(self.most(Part::Tops));
        let rows = tops.iter().take(shown).enumerate().map(|(at, top)| {
            let counts = [0, 1, 2].map(|part: usize| top.below[part].len());
            let words = match counts.iter().sum::<usize>() {
                0 => "Nothing below it in the plan".to_string(),
                _ => progress_text(counts),
            };
            let (label, line) = self.work(top.item, cx);
            let mut items = vec![top.item];
            items.extend(top.below.iter().flatten());
            let row = v_flex()
                .id(("top", at))
                .aria_label(format!("{label}: {words}"))
                .px_2()
                .py_1()
                .gap_1()
                .rounded(cx.theme().radius)
                .child(line)
                .child(progress(format!("top-bar-{at}"), counts, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(words),
                );
            self.row(row, "tops", (at, shown), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.open(items.clone(), window, cx);
                }))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        let of_level = |this: &mut Self, level| this.level = Some(level);
        let level = self.level_choice("top-level", &levels, now, of_level, cx);
        let named = statuses.into_iter().map(|(it, _)| (it.clone(), Some(it)));
        let all = std::iter::once(("Any".into(), None)).chain(named);
        let of_status = |this: &mut Self, status| this.status = status;
        let status = (!levels.is_empty()).then(|| {
            choice(
                "top-status",
                "Status",
                all.collect(),
                self.status.clone(),
                self.status.is_some(),
                of_status,
                cx,
            )
        });
        let choices = (!levels.is_empty()).then(|| {
            let choices = h_flex().mx_neg_2().flex_wrap();
            choices.children(level).children(status)
        });
        tile("tops", "Progress", "", cx)
            .children(choices)
            .child(v_flex().mx_neg_2().gap_1().text_sm().children(rows))
            .when(is_empty, |it| {
                it.child(match levels.is_empty() {
                    true => quiet("No epics or higher in this period", cx),
                    false => quiet("Nothing here has this status", cx),
                })
            })
            .children(self.show_all(Part::Tops, tops.len(), shown, cx))
    }

    fn blockers(&self, cx: &mut Context<Self>) -> Div {
        let all = &self.found.blockers;
        let shown = all.len().min(self.most(Part::Blockers));
        let rows = all.iter().take(shown).enumerate().map(|(at, blocker)| {
            let roles = cx.roles();
            let (word, icon, colour): (_, _, Hsla) = match blocker.holds {
                Holds::Late => ("Late", IconName::TriangleAlert, roles.danger),
                Holds::Chain => ("In a chain", IconName::Link, roles.warning),
                Holds::Later => ("Later", IconName::Link, roles.text_muted),
            };
            let (label, line) = self.work(blocker.item, cx);
            let words = format!("Holds up {}", thousands(blocker.held.len() as u64));
            let mut items = vec![blocker.item];
            items.extend(&blocker.held);
            let row = h_flex()
                .id(("blocker", at))
                .aria_label(format!("{label}: {word}, {}", words.to_lowercase()))
                .h_8()
                .px_2()
                .gap_2()
                .rounded(cx.theme().radius)
                .child(Icon::new(icon).small().text_color(colour).flex_shrink_0())
                .child(line.flex_1())
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(colour)
                        .child(word),
                )
                .child(div().flex_shrink_0().text_xs().child(words));
            self.row(row, "blockers", (at, shown), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.open(items.clone(), window, cx);
                }))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        let about = "Open work that other work waits for";
        tile("blockers", "Dependencies that hold up most", about, cx)
            .child(v_flex().mx_neg_2().text_sm().children(rows))
            .when(is_empty, |it| it.child(quiet("Nothing waits", cx)))
            .children(self.show_all(Part::Blockers, all.len(), shown, cx))
    }

    fn capacity(&self, cx: &mut Context<Self>) -> Div {
        let teams = self.teams.iter().zip(&self.found.capacity);
        let all = self.found.capacity.iter().map(Vec::len).sum();
        // A few of each team, so that the first one doesn't hide the others.
        let most = match self.most(Part::Capacity) {
            ROWS => PERIODS,
            most => most,
        };
        let lines = teams.flat_map(|(team, periods)| {
            // Without room for all of them, those that are over go first.
            let is_over = |it: &&(Period, Load)| {
                matches!(it.0.state, PeriodState::Past | PeriodState::Closed)
            };
            let over = periods.iter().take_while(is_over).count();
            let periods = periods
                .iter()
                .skip(over.min(periods.len().saturating_sub(most)));
            let periods = periods.take(most);
            periods.map(move |(it, load)| (team.clone(), it, load))
        });
        let lines: Vec<(SharedString, &Period, &Load)> = lines.collect();
        let shown = lines.len();
        let rows = lines.iter().enumerate();
        let rows = rows.map(|(at, (team, period, load))| {
            let roles = cx.roles();
            let is_over = too_many(period, load).is_some();
            let when = match period.name.is_empty() {
                true => format!(
                    "{} to {}",
                    period.start.format("%-d %b"),
                    period.end.format("%-d %b")
                ),
                false => period.name.clone(),
            };
            let words = words(period, load);
            let items: Vec<u64> = load.items.iter().map(|it| it.0).collect();
            let part = |it: f64| (it.max(0.) * 100.) as usize;
            let taken = load.planned.min(period.capacity);
            let free = (period.capacity - taken).max(0.);
            let full = [part(free), part(taken), 0];
            let is_first = at == 0 || lines[at - 1].0 != *team;
            let row = h_flex()
                .id(("capacity", at))
                .aria_label(format!("{team}, {when}: {words}"))
                .h_8()
                .px_2()
                .gap_2()
                .rounded(cx.theme().radius)
                .child(
                    div()
                        .w(px(120.))
                        .min_w_0()
                        .child(name("period", when.clone())),
                )
                .child(div().flex_1().child(bar(
                    format!("full-{at}").into(),
                    words.clone().into(),
                    full,
                    cx,
                )))
                .when(is_over, |it| {
                    let icon = Icon::new(IconName::TriangleAlert).xsmall();
                    it.child(icon.text_color(roles.warning))
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .when(is_over, |it| it.text_color(roles.warning))
                        .child(words),
                );
            let row = match items.is_empty() {
                true => row.role(Role::Note).test_support().into_any_element(),
                false => self
                    .row(row, "capacity", (at, shown), cx)
                    .on_open(cx.listener(move |this, _, window, cx| {
                        this.open(items.clone(), window, cx);
                    }))
                    .test_support()
                    .into_any_element(),
            };
            let head = div().px_2().pt_1().font_weight(FontWeight::SEMIBOLD);
            v_flex()
                .when(is_first, |it| it.child(head.child(team.clone())))
                .child(row)
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        let nothing = match self.teams.is_empty() {
            true => "This plan has no teams",
            false => "No sprints or weeks in this period",
        };
        tile("team-capacity", "Team capacity", self.unit.clone(), cx)
            .child(v_flex().mx_neg_2().text_sm().children(rows))
            .when(is_empty, |it| it.child(quiet(nothing, cx)))
            .children(self.show_all(Part::Capacity, all, shown, cx))
    }

    fn teams(&self, cx: &mut Context<Self>) -> Div {
        let (levels, now) = self.team_levels();
        let all = self.found.teams.iter();
        let all: Vec<_> = all.filter(|it| Some(it.level) == now).collect();
        let shown = all.len().min(self.most(Part::Teams));
        let rows = all.iter().take(shown).enumerate();
        let rows = rows.map(|(at, TeamWork { team, parts, .. })| {
            let team = self.team_name(team);
            let counts = [0, 1, 2].map(|part: usize| parts[part].len());
            let words = progress_text(counts);
            let items: Vec<u64> = parts.iter().flatten().copied().collect();
            let row = v_flex()
                .id(("team", at))
                .aria_label(format!("{team}: {words}"))
                .px_2()
                .py_1()
                .gap_1()
                .rounded(cx.theme().radius)
                .child(name("team-name", team))
                .child(progress(format!("team-bar-{at}"), counts, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.roles().text_muted)
                        .child(words),
                );
            self.row(row, "teams", (at, shown), cx)
                .on_open(cx.listener(move |this, _, window, cx| {
                    this.open(items.clone(), window, cx);
                }))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let is_empty = rows.is_empty();
        let set = |this: &mut Self, level| this.team_level = Some(level);
        let level = self.level_choice("team-level", &levels, now, set, cx);
        tile("team-progress", "Progress per team", "", cx)
            .children(level.map(|it| h_flex().mx_neg_2().child(it)))
            .child(v_flex().mx_neg_2().gap_1().text_sm().children(rows))
            .when(is_empty, |it| {
                it.child(quiet("No work here has a team", cx))
            })
            .children(self.show_all(Part::Teams, all.len(), shown, cx))
    }

    fn most(&self, part: Part) -> usize {
        match self.unfolded.contains(&part) {
            true => usize::MAX,
            false => ROWS,
        }
    }

    fn show_all(
        &self,
        part: Part,
        count: usize,
        shown: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let is_open = self.unfolded.contains(&part);
        let label = match is_open {
            true => "Show fewer".to_string(),
            false => format!("Show all {}", thousands(count as u64)),
        };
        (count > shown || (is_open && count > PERIODS)).then(|| {
            let id = SharedString::from(format!("all-{}", part as usize));
            let button = Button::new(id).link().small().label(label);
            h_flex().child(button.on_click(cx.listener(move |this, _, _, cx| {
                match is_open {
                    true => this.unfolded.retain(|it| *it != part),
                    false => this.unfolded.push(part),
                }
                cx.notify();
            })))
        })
    }

    fn parts(&self, cx: &mut Context<Self>) -> AnyElement {
        let left = vec![self.statuses(cx), self.tops(cx), self.teams(cx)];
        let right = vec![self.blockers(cx), self.capacity(cx)];
        let column = |parts: Vec<Div>| v_flex().flex_1().min_w_0().gap_3().children(parts);
        let both = match self.is_wide() {
            true => h_flex()
                .items_start()
                .gap_3()
                .child(column(left))
                .child(column(right)),
            false => column(left.into_iter().chain(right).collect()),
        };
        v_flex()
            .px_4()
            .pt_1()
            .pb_4()
            .gap_3()
            .child(self.cards(cx))
            .child(both)
            .into_any_element()
    }
}

impl Render for Overview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(screen) = self.plan.upgrade() {
            self.follow(screen.read(cx), cx);
        }
        self.stops.follow(window, cx);
        let content = self.from.is_some().then(|| self.parts(cx));
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let around = h_flex()
            .flex_shrink_0()
            .px_4()
            .pb_2()
            .gap_3()
            .text_sm()
            .child(self.bar.clone())
            .child(
                div()
                    .id("plan-period")
                    .role(Role::Status)
                    .aria_label(format!("Work that starts or ends {}", self.period()))
                    .test_support()
                    .text_color(cx.roles().text_muted)
                    .child(format!("Work that starts or ends {}", self.period())),
            );
        v_flex()
            .id("plan-overview")
            .aria_label("Summary")
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(around)
            .child(
                div()
                    .id("plan-parts")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .children(content)
                    .vertical_scrollbar(&self.scroll),
            )
            .test_support()
    }
}
