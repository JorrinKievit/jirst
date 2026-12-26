//! What stands out in the sprint or on the board that is open, next to it. It takes the place of
//! the work item panel.

mod numbers;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashSet, mem, sync::Arc, time::Duration};

use chrono::{Local, Utc};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement,
    Render, Role, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::reports::{insights::Attention, sprint::What};

use crate::{
    board::{
        BoardArea, SprintAct,
        card::{colour_of, shown_key, summary, work_type, work_type_of},
        days_left,
    },
    charts::{BarChart, ChartColour, ChartState, Series, share},
    panel::part,
    releases::{bar, work_items},
    reports::{Chart, Known, Scope, Source, Trouble, burndown, history_text, sprint as report},
    screens::counted_tabs,
    shell::{Shell, thousands},
    shortcuts::PANEL,
    theme::{ActiveRoles, track},
    ui::{self, Priority, name},
};
pub use numbers::Looked;
use numbers::{Fit, Numbers, Planning, Running, days, is_scope};

/// How many rows a list has before "Show all".
const ROWS: usize = 10;
/// And how many after it. All of those are drawn again with every change.
const MOST: usize = 200;
/// How many changes in the work of a sprint. The report has the rest.
const CHANGES: usize = 5;
/// After this, an empty panel says what it waits for.
const SLOW: Duration = Duration::from_millis(300);

pub enum InsightsEvent {
    /// Someone wants to close them.
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    All,
    Stuck,
    Blocked,
    Flagged,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::All, Tab::Stuck, Tab::Blocked, Tab::Flagged];

    fn name(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Stuck => "Stuck",
            Tab::Blocked => "Blocked",
            Tab::Flagged => "Flagged",
        }
    }

    fn has(self, one: &Attention) -> bool {
        match self {
            Tab::All => true,
            Tab::Stuck => one.stuck.is_some(),
            Tab::Blocked => is_blocked(one),
            Tab::Flagged => one.flagged,
        }
    }
}

fn is_blocked(one: &Attention) -> bool {
    !one.blocked_by.is_empty() || !one.blocked_by_unknown.is_empty()
}

/// The lists that show only their first rows until someone wants all.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Long {
    Attention,
    Epics,
}

/// What the numbers were worked out from: which [`Known`], what someone looks at, the sprint they
/// chose, and the minute.
type Asked = (usize, Looked, Option<u64>, i64);

/// A row that gets the keyboard back.
struct Row {
    id: String,
    item: u64,
    focus: FocusHandle,
    /// Whether it is still there.
    is_drawn: Cell<bool>,
}

pub struct Insights {
    shell: WeakEntity<Shell>,
    area: Entity<BoardArea>,
    source: Entity<Source>,
    /// The board, whether it is its backlog, and the sprint that someone chose there.
    /// With the sprints of the filter at that time, because a filter that comes later wins.
    chosen: Option<(String, bool, Vec<u64>, u64)>,
    /// The sprint whose bar someone chose. `None` for the planned one.
    bar: Option<u64>,
    tab: Tab,
    unfolded: HashSet<Long>,
    /// Stays on the screen until there is something newer.
    worked: Option<Numbers>,
    asked: Option<Asked>,
    commitment: Entity<ChartState>,
    burndown: Entity<ChartState>,
    scroll: ScrollHandle,
    tabs_scroll: ScrollHandle,
    pub focus: FocusHandle,
    /// The row that opened the work item that is over them.
    opened: Option<Row>,
    /// It takes long enough to say so.
    is_slow: bool,
    _waiting: Option<Task<()>>,
    _working: Task<()>,
    _listening: [Subscription; 2],
}

impl EventEmitter<InsightsEvent> for Insights {}

impl Insights {
    pub fn new(
        shell: WeakEntity<Shell>,
        area: Entity<BoardArea>,
        source: Entity<Source>,
        cx: &mut Context<Self>,
    ) -> Insights {
        // It asks for what is new when it is drawn, so a closed one does nothing.
        let listening = [
            cx.observe(&source, |_, _, cx| cx.notify()),
            cx.observe(&area, |_, _, cx| cx.notify()),
        ];
        Insights {
            shell,
            area,
            source,
            chosen: None,
            bar: None,
            tab: Tab::All,
            unfolded: HashSet::new(),
            worked: None,
            asked: None,
            commitment: cx.new(|cx| ChartState::new(cx)),
            burndown: cx.new(|cx| ChartState::new(cx)),
            scroll: ScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            opened: None,
            is_slow: false,
            _waiting: None,
            _working: Task::ready(()),
            _listening: listening,
        }
    }

    /// Has it worked out again when there is something new.
    fn follow(&mut self, cx: &mut Context<Self>) -> Option<Trouble> {
        let looked = self.area.read(cx).looked()?;
        let is_here =
            |it: &Looked| (&it.board, it.is_backlog) == (&looked.board, looked.is_backlog);
        if self.worked.as_ref().is_some_and(|it| !is_here(&it.looked)) {
            // Those numbers are about something else.
            (self.worked, self.bar, self.asked) = (None, None, None);
            (self.is_slow, self._waiting) = (false, None);
            self.scroll = ScrollHandle::new();
            self.tab = Tab::All;
            self.unfolded.clear();
        }
        let latest = self.source.update(cx, |source, cx| {
            source.latest(&looked.board, Scope::Board, cx)
        });
        let known = match latest {
            Ok(known) => known,
            Err(trouble) => return Some(trouble),
        };
        let chosen = self.chosen.as_ref();
        let filter = &looked.view.filters.sprints;
        let place = (&looked.board, looked.is_backlog, filter);
        let chosen = chosen.filter(|it| (&it.0, it.1, &it.2) == place);
        let chosen = chosen.map(|it| it.3);
        let now = Utc::now();
        // "Now" goes on in a sprint that is running.
        let minute = now.timestamp() / 60;
        let asked = (Arc::as_ptr(&known) as usize, looked, chosen, minute);
        if self.asked.as_ref() == Some(&asked) {
            return None;
        }
        self.asked = Some(asked.clone());
        let answers = self.area.read(cx).answers();
        let working =
            cx.background_spawn(
                async move { Numbers::work_out(known, asked.1, chosen, &answers, now) },
            );
        self._working = cx.spawn(async move |this, cx| {
            let numbers = working.await;
            let _ = this.update(cx, |this, cx| {
                this.worked = Some(numbers);
                (this.is_slow, this._waiting) = (false, None);
                cx.notify();
            });
        });
        None
    }

    /// The work item that is open came from somewhere else.
    pub fn forget_row(&mut self) {
        self.opened = None;
    }

    pub fn opened_one(&self) -> bool {
        self.opened.is_some()
    }

    /// Where the keyboard goes when that work item closes.
    pub fn back_to_row(&self) -> FocusHandle {
        let Some(row) = &self.opened else {
            return self.focus.clone();
        };
        row.focus.clone()
    }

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

    /// A button as wide as the panel that opens a work item.
    fn opens(&self, id: String, label: String, item: u64, cx: &mut Context<Self>) -> Button {
        let opened = self.opened.as_ref();
        let opened = opened.filter(|it| it.id == id && it.item == item);
        if let Some(it) = opened {
            it.is_drawn.set(true);
        }
        Button::new(SharedString::from(id.clone()))
            .when_some(opened, |button, it| button.track_focus(&it.focus))
            .ghost()
            .h_auto()
            .w_full()
            .px_2()
            .py_1()
            .justify_start()
            .font_weight(FontWeight::NORMAL)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let row = Row {
                    id: id.clone(),
                    item,
                    focus: cx.focus_handle(),
                    is_drawn: Cell::new(false),
                };
                this.tell(window, cx, move |shell, window, cx| {
                    shell.open_item(item, window, cx);
                    // After that, because whatever opens a work item forgets the row.
                    shell.insights.update(cx, |it, _| it.opened = Some(row));
                });
            }))
    }

    fn show_all(&self, list: Long, count: usize, cx: &mut Context<Self>) -> Option<Div> {
        let is_open = self.unfolded.contains(&list);
        let label = match is_open {
            true => "Show fewer".to_string(),
            false if count > MOST => format!("Show {MOST} of {}", thousands(count as u64)),
            false => format!("Show all {}", thousands(count as u64)),
        };
        let (id, what) = match list {
            Long::Attention => ("all-attention", "work items that need attention"),
            Long::Epics => ("all-epics", "epics"),
        };
        (count > ROWS).then(|| {
            let button = Button::new(id).link().small().label(label.clone());
            let button = button.accessibility_label(format!("{label} {what}"));
            h_flex().child(button.on_click(cx.listener(move |this, _, _, cx| {
                if !this.unfolded.remove(&list) {
                    this.unfolded.insert(list);
                }
                cx.notify();
            })))
        })
    }

    fn most(&self, list: Long) -> usize {
        match self.unfolded.contains(&list) {
            true => MOST,
            false => ROWS,
        }
    }

    // The parts, from top to bottom.

    /// Which sprint it is about, with the others to choose from.
    fn sprint_picker(&self, worked: &Numbers, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = worked.sprint.as_ref()?;
        if worked.sprints.len() < 2 {
            return Some(name("sprint", now.name.clone()));
        }
        let all = worked.sprints.iter();
        let all: Vec<_> = all
            .map(|it| match it.active {
                true => (it.id, SharedString::from(format!("{} (active)", it.name))),
                false => (it.id, SharedString::from(it.name.clone())),
            })
            .collect();
        let looked = &worked.looked;
        let filter = looked.view.filters.sprints.clone();
        let place = (looked.board.clone(), looked.is_backlog, filter);
        let (this, id) = (cx.weak_entity(), now.id);
        let button = Button::new("insights-sprint")
            .small()
            .max_w_full()
            .accessibility_label(format!("Sprint: {}", now.name))
            .when(now.name.len() >= ui::LONG_NAME, |it| {
                it.tooltip(now.name.clone())
            })
            .child(div().min_w_0().truncate().child(now.name.clone()))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.scrollable(true).max_h(px(400.)).max_w(px(360.));
                all.iter().fold(menu, |menu, (sprint, name)| {
                    let (this, place, sprint) = (this.clone(), place.clone(), *sprint);
                    let item = PopupMenuItem::new(name.clone()).checked(sprint == id);
                    menu.item(item.on_click(move |_, _, cx| {
                        let place = place.clone();
                        let _ = this.update(cx, |this, cx| {
                            this.chosen = Some((place.0, place.1, place.2, sprint));
                            this.bar = None;
                            cx.notify();
                        });
                    }))
                })
            });
        Some(button.into_any_element())
    }

    fn planning(
        &self,
        worked: &Numbers,
        planning: &Planning,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let sprint = worked.sprint.as_ref()?;
        let (unit, last) = (worked.unit(), &planning.commitment.last);
        let planned = planning.commitment.planned;
        let range = planning.range(unit);
        let verdict = match (planning.fit(unit), range) {
            (Some(fit), Some((low, high))) => {
                let word = match fit {
                    Fit::Below => "Below",
                    Fit::Within => "Within",
                    Fit::Above => "Above",
                };
                let (low, high) = (unit.write(low), worked.amount(high));
                format!("{word} your usual range of {low} to {high}")
            }
            _ => "Needs two completed sprints to know what is usual for this team".into(),
        };
        let is_above = planning.fit(unit) == Some(Fit::Above);
        let verdict = line("verdict", verdict).when(is_above, |line| {
            let icon = Icon::new(IconName::TriangleAlert).size_4();
            let icon = icon.flex_shrink_0().text_color(cx.roles().warning);
            // Before the text.
            h_flex().gap_1p5().child(icon).child(line)
        });
        let title = |id: u64| {
            let mut closed = worked.known.closed.iter();
            let sprint = closed.find(|it| it.id == id);
            sprint.map(|it| it.name.clone()).unwrap_or_default()
        };
        let names = last.iter().map(|it| title(it.sprint));
        let names = names.chain([sprint.name.clone()]);
        let done = last.iter().enumerate();
        let done = done.map(|(at, it)| (at as f64, it.completed));
        let this = cx.weak_entity();
        let ids: Vec<u64> = last.iter().map(|it| it.sprint).collect();
        let planned_bar = Series::new(
            "Planned",
            ChartColour::Remaining,
            [(last.len() as f64, planned)],
        );
        let chart = BarChart::new(&self.commitment, "Sprint commitment", "", names)
            .unit(unit)
            .height(px(150.))
            .stacked()
            .bars(Series::new("Completed", ChartColour::Done, done))
            .bars(planned_bar)
            .on_open(move |marked, _, cx| {
                let bar = ids.get(marked.index).copied();
                let _ = this.update(cx, |this, cx| {
                    this.bar = bar;
                    cx.notify();
                });
            });
        let chart = match range {
            Some((low, high)) => chart.band(low, high, "Usual"),
            None => chart,
        };
        let of_bar = self
            .bar
            .and_then(|id| last.iter().find(|it| it.sprint == id));
        let about = match of_bar {
            Some(it) => {
                let (done, open) = (worked.amount(it.completed), worked.amount(it.open));
                let of = share(it.completed, it.completed + it.open);
                let name = title(it.sprint);
                format!("{name}: {done} completed ({of}), {open} not completed")
            }
            None => format!("{}: {} planned", sprint.name, worked.amount(planned)),
        };
        let about = line("about-bar", about).text_color(cx.roles().text_muted);
        let commitment = part("Sprint commitment", None, cx).child(
            v_flex()
                .gap_3()
                .child(verdict)
                // Nothing to compare with.
                .when(!last.is_empty(), |it| it.child(chart))
                .child(about),
        );
        Some(
            v_flex()
                .gap_6()
                .child(commitment)
                .child(self.types(worked, planning, cx)),
        )
    }

    fn types(&self, worked: &Numbers, planning: &Planning, cx: &App) -> Div {
        let types = &planning.types;
        let part = part("Types of work", None, cx);
        let total: usize = types.iter().map(|(_, count)| count).sum();
        let Some((first, most)) = types.first() else {
            return part.child(quiet("types", "Add work items to this sprint first", cx));
        };
        let is_tie = types.get(1).is_some_and(|(_, count)| count == most);
        let words = (!is_tie).then(|| {
            let (name, most) = (&first.name, thousands(*most as u64));
            format!("Most common: {name}, {most} of {}", work_items(total))
        });
        let rows = types.iter().enumerate().map(|(at, (kind, count))| {
            let icon = work_type_of(&kind.id, &worked.known.names).icon(cx);
            let (number, of) = (thousands(*count as u64), share(*count as f64, total as f64));
            let label = format!("{}: {number}, {of}", kind.name);
            let name = name("type", kind.name.to_string());
            row(("type", at), label, Some(icon.into_any_element()), name)
                .child(filled(*count as f64 / *most as f64, cx))
                .child(number_cell(number, 32.))
                .child(number_cell(of, 40.).text_color(cx.roles().text_muted))
        });
        let rows: Vec<_> = rows.collect();
        part.children(words.map(|it| line("most-common", it)))
            .child(v_flex().children(rows))
    }

    fn running(&self, worked: &Numbers, running: &Running, cx: &mut Context<Self>) -> Div {
        let roles = cx.roles();
        let [to_do, busy, done] = running.progress;
        let total = to_do + busy + done;
        let sprint = worked.sprint.as_ref();
        let end = sprint.and_then(|it| it.end);
        let end = end.map(|end| end.with_timezone(&Local).date_naive());
        let left = end.map(|end| {
            let text = days_left(end, Local::now().date_naive());
            let text = line("insights-days-left", text).text_xs();
            text.text_color(roles.text_muted).into_any_element()
        });
        let progress = part("Sprint progress", left, cx);
        let progress = if total <= 0. {
            let has_work = !running.epics.is_empty();
            let text = match has_work {
                true => "The work in this sprint has no estimates",
                false => "No work in this sprint",
            };
            progress.child(quiet("no-progress", text, cx))
        } else {
            let words = format!(
                "{} not started, {} in progress, {} done",
                worked.amount(to_do),
                worked.amount(busy),
                worked.amount(done)
            );
            let kinds = [
                ("Done", done, roles.done),
                ("In progress", busy, roles.in_progress),
                ("Not started", to_do, track(cx)),
            ];
            let kinds = kinds.map(|(name, value, colour)| {
                let label = format!("{name}: {}", share(value, total));
                h_flex()
                    .id(name)
                    .role(Role::Note)
                    .aria_label(label)
                    .test_support()
                    .gap_1p5()
                    .child(div().size_2().rounded_full().bg(colour))
                    .child(div().text_color(roles.text_muted).child(name))
                    .child(share(value, total))
            });
            let legend = h_flex().flex_wrap().gap_x_4().gap_y_1().text_xs();
            progress.child(
                v_flex()
                    .pt_1()
                    .gap_2()
                    .child(bar(
                        "progress".into(),
                        words.into(),
                        counts(running.progress),
                        cx,
                    ))
                    .child(legend.children(kinds)),
            )
        };
        v_flex()
            .gap_6()
            .child(progress)
            .children(self.small_burndown(worked, running, cx))
    }

    fn small_burndown(
        &self,
        worked: &Numbers,
        running: &Running,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let id = worked.sprint.as_ref()?.id;
        let known: &Known = &worked.known;
        let off = report::Options::default().hides_days_off;
        let chart = burndown::chart(off, running.report.seen(known), &self.burndown);
        let Chart::Time(chart) = chart else {
            return None;
        };
        let shell = self.shell.clone();
        let open = move |window: &mut Window, cx: &mut App| {
            let shell = shell.clone();
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.act_on_sprint(SprintAct::Burndown(id), window, cx);
                });
            });
        };
        let by_button = open.clone();
        let button = Button::new("open-burndown")
            .link()
            .xsmall()
            .label("Open report")
            .accessibility_label("Open the burndown chart of this sprint")
            .on_click(move |_, window, cx| by_button(window, cx));
        let steps = running.report.report.steps.iter();
        // The last one first.
        let changes: Vec<_> = steps.rev().filter(|it| is_scope(it.what)).collect();
        let count = changes.len();
        let rows = changes.iter().take(CHANGES).enumerate();
        let rows = rows.filter_map(|(at, step)| {
            let id = *step.items.first()?;
            let item = known.index.item(id)?;
            let (key, title) = (shown_key(&item.key), summary(item));
            let what = match step.what {
                What::Added => "Added",
                What::Removed => "Removed",
                _ => "New estimate",
            };
            let size = match step.change {
                0. => "–".to_string(),
                it if it > 0. => format!("+{}", worked.unit().write(it)),
                it => format!("−{}", worked.unit().write(-it)),
            };
            let when = step.at.with_timezone(&known.days.zone);
            let when = when.format("%-d %b").to_string();
            let label = format!("{key} {title}: {what}, {size}, {when}");
            let muted = cx.roles().text_muted;
            let row = h_flex()
                .w_full()
                .gap_2()
                .text_xs()
                .child(div().flex_shrink_0().child(key))
                .child(div().flex_1().min_w_0().child(name("changed", title)))
                .child(div().flex_shrink_0().child(what))
                .child(div().flex_shrink_0().child(size))
                .child(number_cell(when, 44.).text_color(muted));
            // From the first one, so a new change leaves the others as they are.
            let id_of_row = format!("change-{}", count - 1 - at);
            Some(self.opens(id_of_row, label, id, cx).child(row))
        });
        let rows: Vec<_> = rows.collect();
        let about = match count {
            0 => "No work was added or removed since the start".into(),
            1 => "1 change to the work in this sprint".into(),
            _ if count > CHANGES => format!(
                "The last {CHANGES} of {} changes to the work in this sprint",
                thousands(count as u64)
            ),
            _ => format!("{count} changes to the work in this sprint"),
        };
        let about = line("scope-changes", about).text_xs();
        let about = about.text_color(cx.roles().text_muted);
        let chart = chart
            .height(px(150.))
            .on_open(move |_, window, cx| open(window, cx));
        Some(
            part("Burndown chart", Some(button.into_any_element()), cx)
                .child(chart)
                .child(div().pt_2().child(about))
                .child(v_flex().mx_neg_2().children(rows)),
        )
    }

    fn attention(&self, worked: &Numbers, cx: &mut Context<Self>) -> Div {
        let part = part("Needs attention", None, cx);
        let all = &worked.attention;
        if all.is_empty() {
            let text = "Nothing is stuck, blocked or flagged";
            return part.child(quiet("no-attention", text, cx));
        }
        let count = |tab: Tab| all.iter().filter(|it| tab.has(it)).count();
        let this = cx.weak_entity();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.tab = Tab::ALL[at];
                this.unfolded.remove(&Long::Attention);
                cx.notify();
            });
        };
        let tabs = counted_tabs(
            "Needs attention",
            Tab::ALL.into_iter().map(|it| (it.name(), Some(count(it)))),
            Tab::ALL.iter().position(|it| *it == self.tab),
            open,
            &self.tabs_scroll,
            cx.roles().raised,
            cx,
        );
        let found: Vec<_> = all.iter().filter(|it| self.tab.has(it)).collect();
        let rows = found.iter().take(self.most(Long::Attention));
        let rows = rows.filter_map(|it| self.needs(worked, it, cx));
        let rows: Vec<_> = rows.collect();
        let nothing = match self.tab {
            Tab::All => "",
            Tab::Stuck => "Nothing is stuck",
            Tab::Blocked => "Nothing is blocked",
            Tab::Flagged => "Nothing has a flag",
        };
        let is_empty = rows.is_empty();
        // The names line up with the heading.
        part.child(div().mx(px(-16.)).child(tabs))
            .child(v_flex().mx_neg_2().gap_1().children(rows))
            .when(is_empty, |it| it.child(quiet("no-rows", nothing, cx)))
            .children(self.show_all(Long::Attention, found.len(), cx))
    }

    /// A work item with what is wrong.
    fn needs(&self, worked: &Numbers, one: &Attention, cx: &mut Context<Self>) -> Option<Button> {
        let (index, names) = (&worked.known.index, &worked.known.names);
        let roles = cx.roles();
        let item = index.item(one.item)?;
        let mut why = Vec::new();
        if let Some(time) = one.stuck {
            let status = item.first("status").map(|it| &*it.id);
            let status = status
                .and_then(|it| names.status_name(it))
                .unwrap_or_default();
            let text = format!("{status} for {}, longer than 85% of work here", days(time));
            why.push((IconName::Clock, text, roles.warning));
        }
        if is_blocked(one) {
            let known = one.blocked_by.iter().filter_map(|id| index.item(*id));
            let mut all: Vec<String> = known.map(|it| shown_key(&it.key).to_string()).collect();
            match one.blocked_by_unknown.len() {
                0 => {}
                1 => all.push("1 work item that isn't copied".into()),
                count => all.push(format!("{} that aren't copied", work_items(count))),
            }
            why.push((
                IconName::Link,
                format!("Blocked by {}", all.join(", ")),
                roles.danger,
            ));
        }
        if one.flagged {
            why.push((IconName::Flag, "Flagged".into(), roles.danger));
        }
        let (key, title) = (shown_key(&item.key), summary(item));
        let words: Vec<_> = why.iter().map(|(_, text, _)| text.clone()).collect();
        let label = format!("{key} {title}: {}", words.join(". "));
        let priority = item.first("priority");
        let priority = priority.and_then(|it| names.priority_level(&it.id));
        let why = why.into_iter().map(|(icon, text, colour)| {
            let icon = Icon::new(icon).size_3().mt_0p5().flex_shrink_0();
            let text = div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_left()
                // A button cuts off the tail of a "g".
                .line_height(px(16.))
                .child(text);
            h_flex()
                .w_full()
                .items_start()
                .gap_1p5()
                .text_xs()
                .text_color(roles.text_muted)
                .child(icon.text_color(colour))
                .child(text)
        });
        let top = h_flex()
            .w_full()
            .gap_2()
            .child(work_type(item, names).icon(cx))
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(key),
            )
            .child(div().flex_1().min_w_0().child(name("summary", title)))
            .children(priority.map(|at| Priority::ALL[at].icon(cx)));
        let inside = v_flex()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(top)
            .child(v_flex().w_full().pl_6().children(why));
        let button = self.opens(format!("attention-{}", one.item), label, one.item, cx);
        Some(button.child(inside))
    }

    fn times(&self, worked: &Numbers, cx: &App) -> Div {
        let part = part("Time in status", None, cx);
        let Some((_, most)) = worked.times.first() else {
            return part.child(quiet("no-times", "Shows up once there is open work", cx));
        };
        let about = match worked.sprint {
            Some(_) => "The average time that work in this sprint was in a status",
            None => "The average time that work on this board was in a status",
        };
        let about = line("times", about).text_xs();
        let rows = worked.times.iter().enumerate();
        let rows = rows.map(|(at, (status, time))| {
            let text = days(*time);
            let label = format!("{status}: {text}");
            row(("status", at), label, None, name("status", status.clone()))
                .child(filled(if *most > 0. { time / most } else { 0. }, cx))
                .child(number_cell(text, 88.))
        });
        let rows: Vec<_> = rows.collect();
        part.child(about.text_color(cx.roles().text_muted))
            .child(v_flex().children(rows))
    }

    fn epics(&self, worked: &Numbers, running: &Running, cx: &mut Context<Self>) -> Option<Div> {
        let all = &running.epics;
        // Without them it would say the same as the progress of the sprint.
        if all.iter().all(|(epic, _)| epic.is_none()) {
            return None;
        }
        let known = &worked.known;
        let rows = all.iter().take(self.most(Long::Epics)).enumerate();
        let rows = rows.map(|(at, (epic, sums))| {
            let item = epic.and_then(|id| known.index.item(id));
            let title = match (epic, item) {
                (None, _) => SharedString::from("Without an epic"),
                (_, Some(item)) => summary(item),
                (Some(_), None) => "An epic that isn't copied".into(),
            };
            let total: f64 = sums.iter().sum();
            let words = match total > 0. {
                true => format!(
                    "{} not started, {} in progress, {} done",
                    worked.unit().write(sums[0]),
                    worked.unit().write(sums[1]),
                    worked.amount(sums[2])
                ),
                false => "No estimates".into(),
            };
            let of = match total > 0. {
                true => share(sums[2], total),
                false => "–".into(),
            };
            let square = item.map(|item| {
                let colour = colour_of(item, &known.names);
                ui::epic_square(colour.as_deref(), cx).into_any_element()
            });
            let square =
                square.unwrap_or_else(|| div().size_3().flex_shrink_0().into_any_element());
            let label = format!("{title}: {of} done. {words}");
            let head = h_flex()
                .w_full()
                .gap_2()
                .child(square)
                .child(div().flex_1().min_w_0().child(name("epic", title)))
                .child(number_cell(of, 44.));
            let id = format!("epic-bar-{at}");
            let inside = v_flex().w_full().gap_1p5().child(head).child(bar(
                id.into(),
                words.into(),
                counts(*sums),
                cx,
            ));
            match item {
                Some(item) => {
                    let row = self.opens(format!("epic-{}", item.id), label, item.id, cx);
                    row.child(inside).into_any_element()
                }
                None => {
                    let row = div().id(("epic", at)).role(Role::Note).aria_label(label);
                    let row = row.test_support().px_2().py_1().text_sm();
                    row.child(inside).into_any_element()
                }
            }
        });
        let rows: Vec<_> = rows.collect();
        let part = part("Epics in this sprint", None, cx);
        let part = part.child(v_flex().mx_neg_2().gap_1().children(rows));
        Some(part.children(self.show_all(Long::Epics, all.len(), cx)))
    }

    /// What someone has to know before they trust the numbers.
    fn notes(&self, worked: &Numbers, cx: &App) -> Vec<String> {
        let area = self.area.read(cx);
        let mut notes = Vec::new();
        if worked.missing.history > 0 {
            let missing = worked.missing.history;
            notes.push(history_text(missing, area.is_offline(), "These numbers"));
        }
        if worked.missing.not_copied > 0 {
            let count = work_items(worked.missing.not_copied);
            notes.push(format!(
                "{count} not counted, from a space that Jirst doesn't copy"
            ));
        }
        let trouble = self.source.read(cx);
        if trouble
            .trouble(&worked.looked.board, &Scope::Board)
            .is_some()
        {
            notes.push("These numbers miss the last changes".into());
        }
        notes
    }

    /// Instead of the numbers.
    fn nothing(&mut self, trouble: Option<Trouble>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_offline = self.area.read(cx).is_offline();
        let waits = |text: &str| match is_offline {
            true => "It needs a connection once.".to_string(),
            false => text.to_string(),
        };
        let mut button = None;
        let (title, text) = match (&self.worked, trouble) {
            (_, Some(Trouble::NoBoard)) => (
                "Getting this board from Jira",
                waits("Its insights show up in a moment."),
            ),
            (_, Some(Trouble::AskJira)) => (
                "Jira has to answer the filter of this board",
                waits("The insights show up as soon as it did."),
            ),
            (_, Some(Trouble::Broken(reason))) => {
                let again = Button::new("read-insights").small().label("Try again");
                button = Some(again.on_click(cx.listener(|this, _, _, cx| {
                    this.source.update(cx, |source, cx| source.read_again(cx));
                })));
                ("Jirst can't read its copy of this board", reason)
            }
            (Some(worked), _) if worked.missing.history > 0 && !worked.known.past.has_history() => {
                (
                    "Reading the history of your work items",
                    waits("The insights show up as soon as some of it is here."),
                )
            }
            (Some(worked), _) => {
                let has_sprints = worked.known.settings.kind.has_sprints();
                if !has_sprints || worked.sprint.is_some() {
                    return None;
                }
                match worked.looked.is_backlog {
                    true => (
                        "No sprint yet",
                        "Create one to see how your plan fits.".into(),
                    ),
                    false => (
                        "No active sprint",
                        "Insights show up when someone starts a sprint.".into(),
                    ),
                }
            }
            // Too short to say anything about.
            (None, _) if !self.is_slow => {
                if self._waiting.is_none() {
                    self._waiting = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(SLOW).await;
                        let _ = this.update(cx, |this: &mut Insights, cx| {
                            this.is_slow = true;
                            cx.notify();
                        });
                    }));
                }
                return Some(div().into_any_element());
            }
            (None, _) => (
                "Working out the insights",
                "This takes longer on a board with a lot of work.".into(),
            ),
        };
        let nothing = v_flex()
            .id("no-insights")
            .role(Role::Note)
            .aria_label(format!("{title}. {text}"))
            .test_support()
            .items_start()
            .gap_1()
            .text_sm()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_color(cx.roles().text_muted).child(text))
            .children(button.map(|it| div().pt_2().child(it)));
        Some(nothing.into_any_element())
    }

    fn body(&mut self, trouble: Option<Trouble>, cx: &mut Context<Self>) -> AnyElement {
        if let Some(nothing) = self.nothing(trouble, cx) {
            return nothing;
        }
        // The parts read it while they make listeners.
        let Some(worked) = mem::take(&mut self.worked) else {
            return div().into_any_element();
        };
        let notes = self.notes(&worked, cx).into_iter().enumerate();
        let notes_below: Vec<_> = notes
            .map(|(at, text)| {
                let note = div().id(("insights-note", at)).role(Role::Note);
                note.aria_label(text.clone()).test_support().child(text)
            })
            .collect();
        let muted = cx.roles().text_muted;
        // Those come and go by themselves, so they are where they don't move anything.
        let has_notes = !notes_below.is_empty();
        let notes = v_flex().gap_1().text_xs().text_color(muted);
        let notes = notes.children(notes_below);
        let is_filtered = worked.looked.is_filtered();
        let filtered = "Only about the work items that your filters leave";
        let is_backlog = worked.looked.is_backlog;
        let planning = worked.planning.as_ref();
        let planning = planning.and_then(|it| self.planning(&worked, it, cx));
        let running = worked.running.as_ref();
        let epics = running.and_then(|it| self.epics(&worked, it, cx));
        let running = running.map(|it| self.running(&worked, it, cx));
        let body = v_flex()
            .gap_6()
            .when(is_filtered, |body| {
                body.child(quiet("only-filtered", filtered, cx).text_xs())
            })
            .children(planning)
            .children(running)
            .when(!is_backlog, |body| {
                body.child(self.attention(&worked, cx))
                    .child(self.times(&worked, cx))
            })
            .children(epics)
            .when(has_notes, |body| body.child(notes));
        self.worked = Some(worked);
        body.into_any_element()
    }
}

/// Text that a screen reader finds by itself.
fn line(id: &'static str, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    let line = div().id(id).role(Role::Note).aria_label(text.clone());
    div().text_sm().child(line.test_support().child(text))
}

fn quiet(id: &'static str, text: &'static str, cx: &App) -> Div {
    line(id, text).text_color(cx.roles().text_muted)
}

/// A name with a bar and a number after it.
fn row(
    id: (&'static str, usize),
    label: String,
    icon: Option<AnyElement>,
    name: impl IntoElement,
) -> impl IntoElement + ParentElement {
    h_flex()
        .id(id)
        .role(Role::Note)
        .aria_label(label)
        .test_support()
        .h_7()
        .gap_2()
        .text_sm()
        .children(icon)
        .child(div().w(relative(0.4)).min_w_0().child(name))
}

fn filled(part: f64, cx: &App) -> Div {
    let bar = div()
        .h_full()
        .min_w(px(2.))
        .w(relative(part as f32))
        .rounded_full()
        .bg(cx.roles().chart_1);
    div().flex_1().h(px(6.)).child(bar)
}

fn number_cell(text: impl Into<SharedString>, width: f32) -> Div {
    let cell = div().w(px(width)).flex_shrink_0().text_right();
    cell.child(text.into())
}

/// For a bar, which takes whole numbers.
fn counts(sums: [f64; 3]) -> [usize; 3] {
    sums.map(|it| (it * 100.).round() as usize)
}

impl Render for Insights {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.follow(cx);
        if let Some(row) = &self.opened {
            row.is_drawn.set(false);
        }
        let body = self.body(trouble, cx);
        // The numbers changed meanwhile, and that work item isn't in them any more.
        let gone = self.opened.as_ref().filter(|it| !it.is_drawn.get());
        if gone.is_some_and(|it| it.focus.is_focused(window)) {
            self.opened = None;
            self.focus.focus(window, cx);
        }
        let picker = self.worked.as_ref();
        let picker = picker.and_then(|worked| self.sprint_picker(worked, cx));
        let title = div()
            .id("insights-title")
            .role(Role::Heading)
            .aria_label("Insights")
            .test_support()
            .flex_shrink_0()
            .font_weight(FontWeight::SEMIBOLD)
            .child("Insights");
        let close = Button::new("close-insights")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close insights")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(InsightsEvent::Close)));
        let head = h_flex()
            .flex_shrink_0()
            .h(px(48.))
            .pl_4()
            .pr_2()
            .gap_3()
            .child(title)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .children(picker),
            )
            .child(close);
        let content = div()
            .id("insights-body")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().px_4().pt_2().pb_6().child(body));
        v_flex()
            .id("insights")
            .role(Role::Region)
            .aria_label("Insights")
            .test_support()
            .key_context(PANEL)
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.roles().raised)
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .vertical_scrollbar(&self.scroll),
            )
    }
}
