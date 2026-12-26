//! What someone changes about several work items of a plan at once: dates, sprint and place. Also
//! the dialog with the period to show, which asks for dates in the same way.

use std::collections::HashSet;

use chrono::{Days, NaiveDate, Utc};
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, SharedString, Window,
    base::TestSupportExt,
    component::{
        Sizable, Size, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputState},
        menu::{PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::{Place, Step},
    plan::{DateTo, NewDates, PlanChange, set_dates},
    rows::Row,
};

use super::{BY_RANK, PlanScreen, new::label};
use crate::{
    board::{End, card::shown_key},
    edit::many::{buttons, show_dialog, work_items},
    fields::DateStyle,
    shell::Shell,
    timeline::settings::{day_field, day_input, read_days},
    ui::{chosen, problem, wrong},
};

const NO_SPRINT: &str = "Nothing changes: they are there already, or can't have a sprint of \
                         their own, such as epics and sub-tasks";

/// Where work items go to be at one end of those beside them, in the order of the rows. What is below
/// another one that moves comes along with it.
fn ends(rows: &[Row], items: &[u64], to: End) -> Vec<(Place, Vec<u64>)> {
    /// The rows beside each other below one parent.
    #[derive(Default)]
    struct Beside {
        moving: Vec<u64>,
        /// The first and the last that stay.
        others: Option<(u64, u64)>,
    }
    let held: HashSet<u64> = items.iter().copied().collect();
    // With several labels, one can be in several groups.
    let mut seen = HashSet::new();
    let mut all: Vec<Beside> = Vec::new();
    // The rows above this one, from the top: how deep, which of `all`, and whether it moves.
    let mut above: Vec<(u8, usize, bool)> = Vec::new();
    for row in rows {
        let Row::Item { id, depth, .. } = row else {
            // Below a heading, others are beside each other.
            above.clear();
            continue;
        };
        while above.last().is_some_and(|it| it.0 > *depth) {
            above.pop();
        }
        let at = match above.pop_if(|it| it.0 == *depth) {
            Some((_, at, _)) => at,
            None => {
                all.push(Beside::default());
                all.len() - 1
            }
        };
        let comes_along = above.last().is_some_and(|it| it.2);
        let moves = held.contains(id);
        above.push((*depth, at, moves || comes_along));
        match moves {
            true if !comes_along && seen.insert(*id) => all[at].moving.push(*id),
            true => {}
            false => {
                let others = &mut all[at].others;
                *others = Some((others.map_or(*id, |it| it.0), *id));
            }
        }
    }
    let moves = all.into_iter().filter(|it| !it.moving.is_empty());
    let moves = moves.filter_map(|Beside { moving, others }| {
        let (first, last) = others?;
        let place = match to {
            End::Top => Place::Before(first),
            End::Bottom => Place::After(last),
        };
        Some((place, moving))
    });
    moves.collect()
}

impl PlanScreen {
    /// Moves several to one end of those beside them. They keep their own order.
    pub(super) fn rank_all(&mut self, items: &[u64], to: End, cx: &mut Context<Self>) {
        if !self.is_by_rank() {
            return self.say(BY_RANK, cx);
        }
        let moves = ends(&self.shown, items, to);
        let shell = self.shell.clone();
        // It comes back here.
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| {
                let steps = moves
                    .iter()
                    .flat_map(|(place, items)| shell.rank_steps(items, *place, cx));
                let steps: Vec<Step> = steps.collect();
                shell.save_all(steps, cx);
            });
        });
    }

    /// An error says why nothing changed.
    pub(super) fn set_dates_of(
        &mut self,
        items: &[u64],
        sides: (DateTo, DateTo),
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (Some(plan), Some(opened)) = (&self.plan, &self.opened) else {
            return Ok(());
        };
        let NewDates {
            steps,
            empty,
            backwards,
        } = {
            let Some(names) = self.area.read(cx).names() else {
                return Ok(());
            };
            set_dates(items, sides, opened, &plan.dates.rules(names), names)
        };
        if let Some(first) = backwards.first().and_then(|id| opened.index.item(*id)) {
            let key = shown_key(&first.key);
            return Err(match backwards.len() {
                1 => format!("{key} would start after its end"),
                count => format!(
                    "{}, such as {key}, would start after their end",
                    work_items(count)
                ),
            });
        }
        let teams = Vec::new();
        self.change(PlanChange { steps, teams }, cx);
        match empty {
            0 => {}
            1 => self.say(
                "1 work item stays as it is: nothing below it has a date",
                cx,
            ),
            count => {
                let count = work_items(count);
                let text = format!("{count} stay as they are: nothing below them has a date");
                self.say(text, cx);
            }
        }
        Ok(())
    }
}

impl Shell {
    pub(super) fn set_dates_in_plan(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = self.screens.plan() else {
            return;
        };
        let today = plan.read(cx).today(cx);
        let title = format!("Set dates of {}", work_items(items.len()));
        let form = cx.new(|cx| DatesForm {
            plan,
            items,
            sides: [
                (To::Keep, day_input(today, window, cx)),
                (To::Keep, day_input(today, window, cx)),
            ],
            problem: None,
            wrong: [false; 2],
            first: cx.focus_handle(),
        });
        let is_changed = |form: &DatesForm, _: &App| form.sides.iter().any(|it| it.0 != To::Keep);
        let lose = "Discard these dates?";
        show_dialog(title, lose, &form, is_changed, DatesForm::send, window, cx);
        form.read(cx).first.clone().focus(window, cx);
    }

    pub(super) fn choose_sprint_in_plan(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = self.screens.plan() else {
            return;
        };
        let chart = plan.read(cx).chart().clone();
        let sprints = chart.read(cx).open_sprints().into_iter();
        let sprints = sprints.map(|(id, name)| (Some(id), name));
        let sprints: Vec<_> = sprints.chain([(None, "No sprint".into())]).collect();
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label("Change sprint");
            let menu = menu.scrollable(true).max_h(px(360.));
            sprints.into_iter().fold(menu, |menu, (id, name)| {
                let (plan, chart, items) = (plan.clone(), chart.clone(), items.clone());
                let line = PopupMenuItem::new(name);
                menu.item(line.on_click(move |_, _, cx| {
                    let steps = chart.read(cx).steps_to_sprint(&items, id, cx);
                    let teams = Vec::new();
                    plan.update(cx, |plan, cx| match steps.is_empty() {
                        true => plan.say(NO_SPRINT, cx),
                        false => plan.change(PlanChange { steps, teams }, cx),
                    });
                }))
            })
        });
        self.float_menu(menu, window, cx);
    }

    pub(super) fn rank_in_plan(&mut self, items: &[u64], to: End, cx: &mut Context<Self>) {
        if let Some(plan) = self.screens.plan() {
            plan.update(cx, |plan, cx| plan.rank_all(items, to, cx));
        }
    }
}

/// What someone chose for a date. The day is in a field beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum To {
    Keep,
    Clear,
    Children,
    Set,
}

struct DatesForm {
    plan: Entity<PlanScreen>,
    items: Vec<u64>,
    /// The start and the end.
    sides: [(To, Entity<InputState>); 2],
    problem: Option<SharedString>,
    /// Which of the two it is about.
    wrong: [bool; 2],
    /// The first choice, where the keyboard starts.
    first: FocusHandle,
}

impl DatesForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = DateStyle::of_system();
        let read = |(to, input): &(To, Entity<InputState>)| match to {
            To::Keep => Ok(DateTo::Keep),
            To::Clear => Ok(DateTo::Clear),
            To::Children => Ok(DateTo::Children),
            To::Set => {
                let day = style.read(&input.read(cx).value()).map(DateTo::Day);
                let today = style.write(Utc::now().date_naive());
                day.ok_or(format!("Enter dates like {today}"))
            }
        };
        let sides = match (read(&self.sides[0]), read(&self.sides[1])) {
            (Ok(DateTo::Day(start)), Ok(DateTo::Day(end))) if start > end => {
                Err(([false, true], "The end is before the start".into()))
            }
            (Ok(start), Ok(end)) => Ok((start, end)),
            (start, end) => {
                let wrong = [start.is_err(), end.is_err()];
                Err((wrong, start.err().or(end.err()).unwrap_or_default()))
            }
        };
        cx.notify();
        let sides = match sides {
            Ok(sides) => sides,
            Err((wrong, why)) => {
                (self.wrong, self.problem) = (wrong, Some(why.into()));
                let first = &self.sides[usize::from(!wrong[0])].1;
                return first.focus_handle(cx).focus(window, cx);
            }
        };
        let items = &self.items;
        let done = self
            .plan
            .update(cx, |plan, cx| plan.set_dates_of(items, sides, cx));
        match done {
            Ok(()) => window.close_dialog(cx),
            Err(why) => (self.wrong, self.problem) = ([false; 2], Some(why.into())),
        }
    }

    fn side(
        &self,
        at: usize,
        name: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (now, input) = &self.sides[at];
        let ways = [
            ("Keep", To::Keep),
            ("Clear", To::Clear),
            ("From child items", To::Children),
            ("Set", To::Set),
        ];
        let ways = ways.map(|(way, to)| {
            let button = Button::new(SharedString::from(format!("{name} {way}")))
                .ghost()
                .small()
                .label(way)
                .aria_selected(to == *now)
                .when(at == 0 && to == To::Keep, |it| it.track_focus(&self.first))
                .on_click(cx.listener(move |this, _, window, cx| {
                    (this.sides[at].0, this.problem) = (to, None);
                    this.wrong = [false; 2];
                    if to == To::Set {
                        let input = this.sides[at].1.clone();
                        input.update(cx, |input, cx| input.select_all(window, cx));
                        input.focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }));
            chosen(button, to == *now, cx)
        });
        let day = (*now == To::Set).then(|| {
            let is_focused = input.focus_handle(cx).is_focused(window);
            let input = Input::new(input).small().aria_label(name);
            let input = match self.wrong[at] {
                true => wrong(input, is_focused, cx).into_any_element(),
                false => input.into_any_element(),
            };
            div().w(px(130.)).ml_1().child(input)
        });
        v_flex().gap_1().child(label(name)).child(
            h_flex()
                .id(name)
                .role(Role::Group)
                .aria_label(name)
                // As high as the field, so nothing below it moves.
                .min_h_8()
                .gap_0p5()
                .children(ways)
                .children(day),
        )
    }
}

impl Render for DatesForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = Button::new("set-dates")
            .label("Set dates")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(self.side(0, "Start date", window, cx))
            .child(self.side(1, "End date", window, cx))
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx)
                    .id("dates-problem")
                    .role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .child(buttons(send))
    }
}

/// Asks which work shows by its days.
pub(super) fn ask_period(
    screen: &mut PlanScreen,
    window: &mut Window,
    cx: &mut Context<PlanScreen>,
) {
    let today = screen.today(cx);
    let now = screen.view.narrow.dates;
    let (first, last) = now.unwrap_or_else(|| (today, today + Days::new(90)));
    let plan = cx.entity();
    let form = cx.new(|cx| PeriodForm {
        plan,
        from: day_input(first, window, cx),
        to: day_input(last, window, cx),
        is_on: now.is_some(),
        wrong: None,
    });
    let title = "Work between two dates";
    show_dialog(title, "", &form, |_, _| false, PeriodForm::send, window, cx);
    let from = form.read(cx).from.clone();
    from.focus_handle(cx).focus(window, cx);
}

struct PeriodForm {
    plan: Entity<PlanScreen>,
    from: Entity<InputState>,
    to: Entity<InputState>,
    /// There is one now, which can go.
    is_on: bool,
    /// What is wrong, and whether that is in the first field.
    wrong: Option<(bool, String)>,
}

impl PeriodForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match read_days(&self.from, &self.to, cx) {
            Ok(days) => self.set(Some(days), window, cx),
            Err(why) => {
                let field = if why.0 { &self.from } else { &self.to };
                field.focus_handle(cx).focus(window, cx);
                self.wrong = Some(why);
                cx.notify();
            }
        }
    }

    fn set(
        &mut self,
        days: Option<(NaiveDate, NaiveDate)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.close_dialog(cx);
        self.plan.update(cx, |plan, cx| {
            plan.view.narrow.dates = days;
            plan.view_changed(cx);
        });
    }
}

impl Render for PeriodForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let day = |name: &'static str, input: &Entity<InputState>, is_first| {
            let why = self.wrong.as_ref().filter(|it| it.0 == is_first);
            let why = why.map(|it| &*it.1);
            let input = day_field(name, input, why, Size::Medium, window, cx);
            v_flex().flex_1().gap_1().child(label(name)).child(input)
        };
        let days = h_flex()
            .gap_3()
            .child(day("First day", &self.from, true))
            .child(day("Last day", &self.to, false));
        let any = self.is_on.then(|| {
            let any = Button::new("any-period")
                .link()
                .small()
                .label("Show all dates");
            let any = any.on_click(cx.listener(|this, _, window, cx| this.set(None, window, cx)));
            h_flex().child(any)
        });
        let send = Button::new("set-period")
            .label("Show")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(days)
            .children(self.wrong.clone().map(|(_, text)| {
                let line = problem(text.clone(), cx)
                    .id("period-problem")
                    .role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .children(any)
            .child(buttons(send))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two epics, and what is below them.
    fn rows() -> Vec<Row> {
        let all = [
            (1, 0),
            (11, 1),
            (12, 1),
            (13, 1),
            (2, 0),
            (21, 1),
            (22, 1),
            (3, 0),
        ];
        let row = |(id, depth)| Row::Item {
            id,
            depth,
            children: 0,
            open: true,
            muted: false,
        };
        all.map(row).to_vec()
    }

    #[test]
    fn several_to_one_end() {
        let top = |items: &[u64]| ends(&rows(), items, End::Top);
        let bottom = |items: &[u64]| ends(&rows(), items, End::Bottom);
        // In the order of the rows, whatever the order they were chosen in.
        assert_eq!(top(&[13, 12]), [(Place::Before(11), vec![12, 13])]);
        assert_eq!(bottom(&[11, 12]), [(Place::After(13), vec![11, 12])]);
        // Each beside its own.
        let both = [(Place::Before(11), vec![13]), (Place::Before(21), vec![22])];
        assert_eq!(top(&[22, 13]), both);
        // What is below one that moves comes along.
        assert_eq!(top(&[2, 22]), [(Place::Before(1), vec![2])]);
        assert_eq!(bottom(&[2, 21]), [(Place::After(3), vec![2])]);
        // Every heading starts again.
        let rest = Row::Rest {
            count: 2,
            open: true,
        };
        let mut with_rest = rows();
        with_rest.push(rest);
        with_rest.extend(rows().split_off(5).into_iter().take(1));
        with_rest.push(Row::Item {
            id: 5,
            depth: 1,
            children: 0,
            open: true,
            muted: false,
        });
        assert_eq!(
            ends(&with_rest, &[5], End::Top),
            [(Place::Before(21), vec![5])]
        );
        // Nothing stays to put them beside.
        assert_eq!(top(&[21, 22]), []);
    }
}
