//! "Review changes": everything a scenario changes, next to what is there now, and saving that.

use std::{
    collections::{BTreeSet, HashSet},
    ops::Range,
    rc::Rc,
};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Pixels, Render, Role, SharedString, Size,
    Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, VirtualListScrollHandle, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    edits::{Change, Step, is_new},
    plan::{Opened, Scenario, review},
};
use serde_json::Value;

use super::{PlanScreen, changes, marks::both, scenarios::scenario_of, teams::is_own};
use crate::{
    board::card::shown_key,
    edit::{comment::confirm, many::show_dialog},
    fields::Help,
    shell::thousands,
    theme::ActiveRoles,
    ui::{name as cut_off, problem, search_icon},
};

const CHANGED: &str = "The plan changed in the meantime. Close this and look again.";
const ROW: Pixels = px(32.);
/// Of a change with something to know about it below it.
const TWO_LINES: Pixels = px(48.);

/// One change, as text.
pub(super) struct Line {
    /// Its place among the steps. `None` can't be saved.
    step: Option<usize>,
    /// The places of the steps that have to go along.
    needs: Vec<usize>,
    pub name: SharedString,
    pub was: SharedString,
    pub wanted: SharedString,
    /// What Jira has now, when that isn't what the plan started from.
    meanwhile: Option<SharedString>,
    is_new: bool,
    is_date: bool,
    /// The date of the same work item that someone else changed in Jira.
    along_with: Option<SharedString>,
    /// The id of a team of the plan only, because two can have the same name.
    team: Option<String>,
    /// Someone took its work item out of the plan.
    is_out: bool,
}

/// The changes of one work item.
pub(super) struct Group {
    item: u64,
    pub title: SharedString,
    pub lines: Vec<Line>,
    /// What the filter looks in, in small letters.
    words: String,
}

#[derive(Clone, Copy)]
enum Row {
    Item(usize),
    Line(usize, usize),
}

struct ReviewForm {
    plan: WeakEntity<PlanScreen>,
    /// What the places below are about. When the plan has others by now, nothing is saved.
    steps: Vec<Step>,
    at: usize,
    groups: Vec<Group>,
    chosen: BTreeSet<usize>,
    /// The chosen ones that nobody chose: another one can't be saved without them.
    along: BTreeSet<usize>,
    filter: Entity<InputState>,
    rows: Vec<Row>,
    scroll: VirtualListScrollHandle,
    problem: Option<SharedString>,
    _typing: Subscription,
}

/// How many work items, such as "1 work item".
fn items(count: usize) -> String {
    match count {
        1 => "1 work item".into(),
        count => format!("{} work items", thousands(count as u64)),
    }
}

/// The word for that many, further on.
fn it(count: usize) -> &'static str {
    if count == 1 { "it" } else { "them" }
}

impl PlanScreen {
    /// Every change of a scenario of this plan, per work item.
    pub(super) fn groups(&self, scenario: &Scenario, cx: &App) -> Option<Vec<Group>> {
        let (plan, opened) = (self.plan.as_ref()?, self.opened.as_ref()?);
        let help = Help::for_texts(&self.copy);
        let all = {
            let store = self.copy.store.borrow();
            review(scenario, store.as_ref()?).ok()?
        };
        let mut groups: Vec<Group> = Vec::new();
        let mut places = std::collections::HashMap::new();
        for it in all {
            let change = it.step.map(|at| &scenario.steps[at].change);
            let (was, now, wanted) = both(&it, &scenario.steps, &help);
            let is_create = matches!(change, Some(Change::Create(_)));
            let (was, wanted) = match change {
                None => {
                    let id = it.wanted["id"].as_str().unwrap_or_default();
                    let team = plan.teams.iter().find(|team| team.id == id);
                    let team = team.map_or(wanted, |team| self.team_name(team, cx));
                    (was, team)
                }
                Some(Change::Create(_)) => ("Not in Jira yet".into(), wanted),
                Some(Change::Rank { .. }) => (String::new(), "Another place in the order".into()),
                _ => (was, wanted),
            };
            let line = Line {
                step: it.step,
                needs: it.needs,
                name: match change {
                    Some(Change::Rank { .. }) => "Order".into(),
                    _ => it.name.clone().into(),
                },
                was: was.into(),
                wanted: wanted.into(),
                meanwhile: (it.was != it.now).then(|| now.into()),
                is_new: is_create,
                is_date: match change {
                    Some(Change::Field { from, to, .. }) => [from, to].iter().any(|it| is_date(it)),
                    _ => false,
                },
                along_with: None,
                team: match change {
                    None => it.wanted["id"].as_str().map(String::from),
                    Some(_) => None,
                },
                is_out: plan.leave_out.items.contains(&it.item),
            };
            let at = *places.entry(it.item).or_insert_with(|| {
                let facts = opened.index.item(it.item);
                let title = match facts {
                    Some(facts) => {
                        let summary = crate::board::card::summary(facts);
                        format!("{} {summary}", shown_key(&facts.key))
                    }
                    None => "A work item that is gone".into(),
                };
                groups.push(Group {
                    item: it.item,
                    title: title.into(),
                    lines: Vec::new(),
                    words: String::new(),
                });
                groups.len() - 1
            });
            groups[at].lines.push(line);
        }
        for group in &mut groups {
            group.keep_dates_together();
            let lines = group.lines.iter();
            let words = lines.flat_map(|it| [&*it.name, &*it.was, &*it.wanted]);
            let words = std::iter::once(&*group.title).chain(words);
            group.words = words.collect::<Vec<_>>().join("\n").to_lowercase();
        }
        Some(groups)
    }

    pub(crate) fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What changed in Jira since is in it too.
        self.read(cx);
        let Some(plan) = &self.plan else { return };
        let Some(groups) = self.groups(plan.scenario(), cx) else {
            return;
        };
        let (steps, at, this) = (plan.scenario().steps.clone(), plan.open, cx.weak_entity());
        let form = cx.new(|cx: &mut Context<ReviewForm>| {
            let filter =
                cx.new(|cx| InputState::new(window, cx).placeholder("Search these changes"));
            let typing = cx.subscribe(&filter, |this: &mut ReviewForm, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.arrange(cx);
                }
            });
            let mut form = ReviewForm {
                plan: this,
                steps,
                at,
                groups,
                chosen: BTreeSet::new(),
                along: BTreeSet::new(),
                filter,
                rows: Vec::new(),
                scroll: VirtualListScrollHandle::new(),
                problem: None,
                _typing: typing,
            };
            form.choose_usual();
            form.arrange(cx);
            form
        });
        let title = "Review changes";
        // The keyboard starts in the filter, where Enter mustn't send everything to Jira.
        let on_enter = |_: &mut ReviewForm, _: &mut Window, _: &mut Context<ReviewForm>| {};
        show_dialog(title, "", &form, |_, _| false, on_enter, window, cx);
    }

    /// Saves the chosen changes. A message says why it didn't work.
    fn save_steps(
        &mut self,
        (at, all): (usize, &[Step]),
        chosen: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let plan = self.plan.as_ref().ok_or(CHANGED)?;
        if plan.open != at || plan.scenario().steps != *all {
            return Err(CHANGED.into());
        }
        let mut touched: Vec<u64> = chosen.iter().map(|at| all[*at].item).collect();
        touched.sort_unstable();
        touched.dedup();
        let (id, this) = (self.id.clone(), cx.entity());
        let shell = self.shell.clone();
        // The main window reads this one.
        window.defer(cx, move |_, cx| {
            let saved = shell.update(cx, |shell, cx| {
                shell.save_scenario(&id, at, &chosen, &touched, cx)
            });
            match saved {
                Ok(Ok(())) => {
                    this.update(cx, |this, cx| this.is_saved(cx));
                    let _ = shell.update(cx, |shell, cx| {
                        let count = touched.len();
                        let text = format!("Saved {}. Jira gets {} now", items(count), it(count));
                        shell.inform(text, cx);
                    });
                }
                Ok(Err(why)) => this.update(cx, |this, cx| this.say(why, cx)),
                Err(_) => {}
            }
        });
        Ok(())
    }

    fn discard(
        &mut self,
        (at, all): (usize, &[Step]),
        chosen: &[usize],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut is_other = false;
        let act = |plan: &mut jirst_core::plan::Plan| {
            is_other = plan.open != at || plan.scenario().steps != *all;
            if !is_other {
                scenario_of(plan).remove(chosen);
            }
            Ok(())
        };
        self.write(act, cx)?;
        if is_other {
            Err(CHANGED.into())
        } else {
            Ok(())
        }
    }
}

/// Whether it is a day, such as "2026-12-24".
fn is_date(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|it| it.parse::<NaiveDate>().is_ok())
}

impl Group {
    /// When someone else changed one date in Jira, ours for the other one can end up on the wrong
    /// side of it. So those go together, or not at all.
    fn keep_dates_together(&mut self) {
        let dates = self.lines.iter().filter(|it| it.is_date);
        let dates: Vec<(usize, Option<SharedString>)> = dates
            .filter_map(|it| Some((it.step?, it.is_changed().then(|| it.name.clone()))))
            .collect();
        let Some(theirs) = dates.iter().find_map(|it| it.1.clone()) else {
            return;
        };
        for line in self.lines.iter_mut().filter(|it| it.is_date) {
            for (at, _) in &dates {
                if Some(*at) != line.step && !line.needs.contains(at) {
                    line.needs.push(*at);
                }
            }
            line.along_with = Some(theirs.clone());
        }
    }
}

impl Line {
    /// Whether Jira has something else by now than before, and than we want.
    fn is_changed(&self) -> bool {
        self.meanwhile
            .as_ref()
            .is_some_and(|now| *now != self.wanted)
    }

    /// What to know before saving this one, and whether that needs attention.
    fn note(&self) -> Option<(String, bool)> {
        match (&self.meanwhile, self.step) {
            (Some(now), _) if *now == self.wanted => Some(("Jira already has this".into(), false)),
            (Some(now), _) => Some((format!("Changed in Jira meanwhile: now {now}"), true)),
            (_, None) => Some(("Jira doesn't have this team".into(), false)),
            _ if self.is_out => Some(("You took this work item out of the plan".into(), true)),
            _ => self.along_with.as_ref().map(|name| {
                let text = format!("Goes together with {name}, which changed in Jira");
                (text, true)
            }),
        }
    }
}

impl ReviewForm {
    /// Everything, except what someone else changed in Jira, what is about work that someone took
    /// out of the plan, and what needs those.
    fn choose_usual(&mut self) {
        let lines = self.groups.iter().flat_map(|it| &it.lines);
        let lines = lines.filter_map(|it| Some((it.step?, it)));
        let changed: HashSet<usize> = lines
            .clone()
            .filter(|(_, it)| it.meanwhile.is_some() || it.is_out)
            .map(|(at, _)| at)
            .collect();
        let usual = lines.filter(|(at, it)| {
            !changed.contains(at) && !it.needs.iter().any(|at| changed.contains(at))
        });
        self.chosen = usual.map(|(at, _)| at).collect();
    }

    /// Every work item here with the same team of the plan only as this one. Work that is gone can't
    /// be saved, so that isn't among them.
    fn of_same_team(&self, item: u64, opened: &Opened) -> Vec<u64> {
        let team = |group: &Group| group.lines.iter().find_map(|it| it.team.clone());
        let its = self.groups.iter().find(|it| it.item == item).and_then(team);
        let same = self
            .groups
            .iter()
            .filter(|it| its.is_some() && team(it) == its && opened.index.item(it.item).is_some());
        same.map(|it| it.item).collect()
    }

    /// Gives work another team, because Jira doesn't have the one it is given here.
    fn use_team(&mut self, items: &[u64], team: &str, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.plan.update(cx, |plan, cx| {
            let change = plan.give_team(items, Some(team), cx);
            plan.try_change(change, cx)?;
            let scenario = plan.plan.as_ref().ok_or(CHANGED)?.scenario();
            let groups = plan.groups(scenario, cx).ok_or(CHANGED)?;
            Ok::<_, String>((scenario.steps.clone(), groups))
        });
        match changed {
            Ok(Ok((steps, groups))) => {
                let was = std::mem::replace(&mut self.steps, steps);
                let chosen = std::mem::take(&mut self.chosen);
                let along = std::mem::take(&mut self.along);
                self.groups = groups;
                // What someone chose or not stays so. Only the new steps are chosen for them.
                self.choose_usual();
                for (at, step) in self.steps.iter().enumerate() {
                    let Some(before) = was.iter().position(|it| it == step) else {
                        continue;
                    };
                    match chosen.contains(&before) {
                        true => _ = self.chosen.insert(at),
                        false => _ = self.chosen.remove(&at),
                    }
                    if along.contains(&before) {
                        self.along.insert(at);
                    }
                }
                let lines = self.groups.iter().flat_map(|it| &it.lines);
                let lacks = lines.filter(|it| it.needs.iter().any(|at| !self.chosen.contains(at)));
                let lacks: Vec<usize> = lacks.filter_map(|it| it.step).collect();
                self.chosen.retain(|at| !lacks.contains(at));
                self.arrange(cx);
            }
            Ok(Err(why)) => {
                self.problem = Some(why.into());
                cx.notify();
            }
            Err(_) => window.close_dialog(cx),
        }
    }

    /// What to do about a team that Jira doesn't have.
    fn team_buttons(&self, item: u64, team: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = self.plan.upgrade()?;
        let plan = plan.read(cx);
        plan.opened.as_ref()?.index.item(item)?;
        let mut teams = plan.teams_here(cx);
        teams.retain(|(id, _)| !is_own(id));
        let site = plan.shell.upgrade()?;
        let site = &site.read(cx).session().credentials.site;
        let url = format!("{site}/jira/people");
        let create = Button::new(("create-team", item))
            .link()
            .xsmall()
            .label("Create this team in browser")
            .accessibility_label(format!("Create {team} in browser"))
            .on_click(move |_, _, cx| cx.open_url(&url));
        let this = cx.weak_entity();
        let other = Button::new(SharedString::from(format!("use-team-{item}")))
            .link()
            .xsmall()
            .dropdown_caret(true)
            .label("Use another team")
            .accessibility_label(format!("Use another team than {team}"));
        let same = Rc::new(self.of_same_team(item, plan.opened.as_ref()?));
        let other = other.dropdown_menu(move |menu: PopupMenu, _, _| {
            if teams.is_empty() {
                return menu.label("This plan has no team that Jira has too");
            }
            let menu = match same.len() {
                0 | 1 => menu,
                count => menu.label(format!(
                    "For all {} with it",
                    crate::edit::many::work_items(count)
                )),
            };
            teams.iter().fold(menu, |menu, (id, name)| {
                let (this, id, same) = (this.clone(), id.clone(), same.clone());
                let line = PopupMenuItem::new(name.clone());
                menu.item(line.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.use_team(&same, &id, window, cx));
                }))
            })
        });
        let both = h_flex().gap_2().child(create).child(other);
        Some(both.into_any_element())
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let words = self.filter.read(cx).value().trim().to_lowercase();
        let groups = self.groups.iter().enumerate();
        let groups = groups.filter(|(_, it)| it.words.contains(&words));
        let rows = groups.flat_map(|(at, group)| {
            let lines = (0..group.lines.len()).map(move |line| Row::Line(at, line));
            std::iter::once(Row::Item(at)).chain(lines)
        });
        self.rows = rows.collect();
        cx.notify();
    }

    /// Chooses these with what they need, or takes them away with what needs them.
    fn choose(&mut self, steps: &[usize], is_on: bool, cx: &mut Context<Self>) {
        let lines = || self.groups.iter().flat_map(|it| &it.lines);
        let its = lines().filter_map(|it| Some((it.step?, &it.needs)));
        match is_on {
            true => {
                let more = its.filter(|(at, _)| steps.contains(at));
                let more: Vec<usize> = more.flat_map(|it| it.1).copied().collect();
                let more = more.into_iter().filter(|at| !steps.contains(at));
                self.along.retain(|at| !steps.contains(at));
                for at in more {
                    if self.chosen.insert(at) {
                        self.along.insert(at);
                    }
                }
                self.chosen.extend(steps);
            }
            false => {
                let gone = its.filter(|(at, needs)| {
                    steps.contains(at) || needs.iter().any(|it| steps.contains(it))
                });
                let gone: Vec<usize> = gone.map(|it| it.0).collect();
                self.chosen.retain(|at| !gone.contains(at));
                self.along.retain(|at| !gone.contains(at));
            }
        }
        self.problem = None;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chosen.is_empty() {
            return;
        }
        let (chosen, steps) = (self.chosen.iter().copied().collect(), self.steps.clone());
        let at = self.at;
        let saved = self.plan.update(cx, |plan, cx| {
            plan.save_steps((at, &steps), chosen, window, cx)
        });
        match saved {
            Ok(Err(why)) => {
                self.problem = Some(why.into());
                cx.notify();
            }
            _ => window.close_dialog(cx),
        }
    }

    /// The chosen changes, without those that only came along with one of the others. Dates that
    /// go together do that here too.
    fn to_discard(&self) -> Vec<usize> {
        let lines = self.groups.iter().flat_map(|it| &it.lines);
        let own = |at: &usize| self.chosen.contains(at) && !self.along.contains(at);
        let tied = lines.clone().filter(|it| it.along_with.is_some());
        let tied: HashSet<usize> = tied.filter_map(|it| it.step).collect();
        let own = lines.filter(|it| it.step.as_ref().is_some_and(own));
        let needed: HashSet<usize> = own.flat_map(|it| &it.needs).copied().collect();
        let is_along =
            |at: &usize| self.along.contains(at) && needed.contains(at) && !tied.contains(at);
        let all = self.chosen.iter().filter(|at| !is_along(at));
        all.copied().collect()
    }

    fn ask_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (at, steps, chosen) = (self.at, self.steps.clone(), self.to_discard());
        let scenario = Scenario {
            steps: steps.clone(),
            ..Scenario::default()
        };
        let all = scenario.goes_with(&chosen).len();
        let title = match all - chosen.len() {
            0 => format!("Discard {}?", changes(all)),
            more => format!(
                "Discard {}, with {} that can't stay without {}?",
                changes(chosen.len()),
                thousands(more as u64),
                if chosen.len() == 1 { "it" } else { "them" }
            ),
        };
        let this = cx.weak_entity();
        let discard = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let plan = this.plan.clone();
                let done = plan.update(cx, |plan, cx| plan.discard((at, &steps), &chosen, cx));
                match done {
                    Ok(Err(why)) => {
                        this.problem = Some(why.into());
                        cx.notify();
                    }
                    _ => window.close_all_dialogs(cx),
                }
            });
        };
        let keep = if all == 1 { "Keep it" } else { "Keep them" };
        confirm(title, ("Discard", keep), discard, window, cx);
    }

    fn row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let line = h_flex().w_full().h(ROW).gap_2().text_sm();
        match row {
            Row::Item(at) => {
                let group = &self.groups[at];
                let steps: Vec<usize> = group.lines.iter().filter_map(|it| it.step).collect();
                let is_on = !steps.is_empty() && steps.iter().all(|it| self.chosen.contains(it));
                let is_empty = steps.is_empty();
                let count = steps.iter().filter(|it| self.chosen.contains(it)).count();
                let part = (count > 0 && !is_on).then(|| format!("{count} of {}", steps.len()));
                let label = match &part {
                    Some(part) => format!("{}, {part}", group.title),
                    None => group.title.to_string(),
                };
                // What someone else changed meanwhile is only chosen by itself, or after the rest.
                let is_changed = |at: &usize| {
                    let mut lines = group.lines.iter();
                    lines.any(|it| it.step == Some(*at) && it.meanwhile.is_some())
                };
                let safe = group
                    .lines
                    .iter()
                    .filter(|it| it.meanwhile.is_none() && !it.needs.iter().any(is_changed));
                let safe: Vec<usize> = safe.filter_map(|it| it.step).collect();
                let has_safe = safe.iter().any(|it| !self.chosen.contains(it));
                let to_choose = if has_safe { safe } else { steps.clone() };
                let check = Checkbox::new(SharedString::from(format!("review-{}", group.item)))
                    .checked(is_on)
                    .disabled(is_empty)
                    .accessibility_label(label)
                    .on_click(cx.listener(move |this, is_on: &bool, _, cx| {
                        this.choose(if *is_on { &to_choose } else { &steps }, *is_on, cx);
                    }));
                let title = div().min_w_0().font_weight(gpui_kit::FontWeight::SEMIBOLD);
                line.pt_1()
                    .child(check)
                    .child(title.child(cut_off("title", group.title.clone())))
                    .children(part.map(|part| {
                        let part = div().flex_shrink_0().text_xs().child(part);
                        part.text_color(roles.text_muted)
                    }))
                    .into_any_element()
            }
            Row::Line(at, place) => {
                let item = self.groups[at].item;
                let it = &self.groups[at].lines[place];
                let change = match it.was.is_empty() {
                    _ if it.step.is_none() => {
                        format!("{} → {}, which Jira doesn't have", it.was, it.wanted)
                    }
                    true => it.wanted.to_string(),
                    false => format!("{} → {}", it.was, it.wanted),
                };
                let spoken = match it.was.is_empty() {
                    true => format!("{}: {}", it.name, it.wanted),
                    false => format!("{}: from {} to {}", it.name, it.was, it.wanted),
                };
                let note = it.note();
                let label = std::iter::once(spoken).chain(note.clone().map(|it| it.0));
                let label = label.collect::<Vec<_>>().join(". ");
                let step = it.step;
                let teams = step
                    .is_none()
                    .then(|| self.team_buttons(item, &it.wanted, cx))
                    .flatten();
                let it = &self.groups[at].lines[place];
                let check = Checkbox::new(SharedString::from(format!("review-{item}-{place}")))
                    .checked(step.is_some_and(|it| self.chosen.contains(&it)))
                    .disabled(step.is_none())
                    .accessibility_label(label.clone())
                    .on_click(cx.listener(move |this, is_on: &bool, _, cx| {
                        if let Some(step) = step {
                            this.choose(&[step], *is_on, cx);
                        }
                    }));
                let name = div().w(px(120.)).flex_shrink_0();
                let name = name.text_color(roles.text_muted);
                line.id(SharedString::from(format!("change-{item}-{place}")))
                    .role(Role::Row)
                    .aria_label(label)
                    .test_support()
                    .pl_6()
                    .child(check)
                    .child(name.child(cut_off("field", it.name.clone())))
                    .when(note.is_some(), |line| line.h(TWO_LINES))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(cut_off("change", change))
                            .children(teams)
                            // The buttons take the place of the note, which the change says too.
                            .children(note.filter(|_| step.is_some()).map(|(note, matters)| {
                                let note = div().text_xs().child(cut_off("note", note));
                                note.text_color(match matters {
                                    true => roles.warning,
                                    false => roles.text_muted,
                                })
                            })),
                    )
                    .into_any_element()
            }
        }
    }

    /// What saving does, for the line above the buttons.
    fn says(&self) -> String {
        let lines = self.groups.iter().filter(|group| {
            let mut steps = group.lines.iter().filter_map(|it| it.step);
            steps.any(|it| self.chosen.contains(&it))
        });
        let groups: Vec<&Group> = lines.collect();
        let new = groups.iter().filter(|it| is_new(it.item));
        let new = new.filter(|it| it.lines.iter().any(|it| it.is_new)).count();
        match (groups.len(), new) {
            (0, _) => "Choose what to save or discard. The rest stays in the plan.".into(),
            (count, 0) => format!(
                "Changes {} in Jira. People who watch {} get an email.",
                items(count),
                it(count)
            ),
            (count, new) if count == new => {
                format!("Makes {} in Jira. People can get an email.", items(new))
            }
            (count, new) => format!(
                "Changes {} in Jira, and people who watch {} get an email. Also makes {}.",
                items(count - new),
                it(count - new),
                items(new)
            ),
        }
    }
}

impl Render for ReviewForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        if self.groups.is_empty() {
            let text = "This scenario has no changes. Drag a bar, change a cell or make a work \
                        item, and it shows up here.";
            let close = Button::new("close-review")
                .label("Close")
                .on_click(|_, window, cx| window.close_dialog(cx));
            return v_flex()
                .gap_4()
                .child(div().text_sm().text_color(muted).child(text))
                .child(h_flex().justify_end().child(close));
        }
        let filter = Input::new(&self.filter)
            .id("filter-changes")
            .aria_label("Search these changes")
            .cleanable(true)
            .prefix(search_icon(cx));
        let sizes = self.rows.iter().map(|row| match row {
            Row::Line(at, place) if self.groups[*at].lines[*place].note().is_some() => TWO_LINES,
            _ => ROW,
        });
        let sizes: Vec<Size<Pixels>> = sizes.map(|high| size(px(0.), high)).collect();
        let height = (window.viewport_size().height - px(340.)).max(px(120.));
        let height = height.min(sizes.iter().fold(px(0.), |all, it| all + it.height));
        let rows = v_virtual_list(
            cx.entity(),
            "changes",
            Rc::new(sizes),
            |this, range: Range<usize>, _, cx| {
                let rows = this.rows.get(range).unwrap_or_default().to_vec();
                let rows = rows.into_iter().map(|it| this.row(it, cx));
                rows.collect::<Vec<_>>()
            },
        );
        let rows = match self.rows.is_empty() {
            true => {
                let none = div().text_sm().text_color(muted);
                none.child("No changes match").into_any_element()
            }
            false => div()
                .h(height)
                .child(rows.size_full().track_scroll(&self.scroll))
                .vertical_scrollbar(&self.scroll)
                .into_any_element(),
        };
        let says = self.says();
        let is_empty = self.chosen.is_empty();
        let discard = Button::new("discard-changes")
            .ghost()
            .label("Discard")
            .disabled(is_empty)
            .on_click(cx.listener(|this, _, window, cx| this.ask_discard(window, cx)));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let save = Button::new("save-to-jira")
            .primary()
            .label("Save to Jira")
            .disabled(is_empty)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        v_flex()
            .gap_3()
            .child(filter)
            .child(rows)
            .child(
                div()
                    .id("what-is-saved")
                    .role(Role::Status)
                    .aria_label(says.clone())
                    .test_support()
                    .text_sm()
                    .text_color(muted)
                    .child(says),
            )
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx).id("problem").role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(discard)
                    .child(div().flex_1())
                    .child(cancel)
                    .child(save),
            )
    }
}
