//! The teams of a plan: who is in them, where their sprints come from and how much they can do.

use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Render, Role,
    SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent, ListState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        popover::Popover,
        radio::{Radio, RadioGroup},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{Among, Questions},
    edits::{Change, Person, Step},
    facts::Named,
    jql::Names,
    model::RefKind,
    plan::{Estimate, Plan, PlanChange, PlanTeam, Source, Style},
};
use serde_json::json;

use super::{
    PlanScreen,
    new::label,
    sources::{self, Choices},
};
use crate::{
    charts::number,
    edit::many::{buttons, show_dialog, work_items},
    fields::{
        choice::{self, Look, Offer, Pick, Picks},
        people, text,
    },
    theme::ActiveRoles,
    ui::{name as cut_off, person, problem, section, wrong},
};

/// Whether the tab shows.
pub const READY: bool = true;
/// The id of a team that only the plan has starts with this.
const OWN: &str = "plan:";
/// How many people a row shows.
const FACES: usize = 5;

pub(super) fn is_own(id: &str) -> bool {
    id.starts_with(OWN)
}

/// What an estimate is counted in.
pub(crate) fn unit(estimate: Estimate) -> &'static str {
    match estimate {
        Estimate::Points => "story points",
        Estimate::Days => "days",
        Estimate::Hours => "hours",
    }
}

/// Such as "30 story points per sprint".
fn capacity_of(team: &PlanTeam, estimate: Estimate) -> String {
    let per = match estimate {
        Estimate::Points => "sprint",
        _ => "week",
    };
    format!("{} {} per {per}", number(team.capacity), unit(estimate))
}

fn weeks(count: u8) -> String {
    match count {
        1 => "1 week".into(),
        count => format!("{count} weeks"),
    }
}

/// A new team, as Jira starts one.
fn draft(id: String, name: String, plan: &Plan) -> PlanTeam {
    let boards = plan.sources.iter();
    let mut boards = boards.filter(|it| matches!(it, Source::Board(_)));
    let source = boards.next().filter(|_| boards.next().is_none());
    PlanTeam {
        id,
        name,
        people: Vec::new(),
        style: Style::Sprints,
        source: source.cloned(),
        weeks: 2,
        capacity: match plan.estimate {
            Estimate::Points => 30.,
            Estimate::Days => 25.,
            Estimate::Hours => 200.,
        },
        other: Default::default(),
    }
}

/// What is wrong with a team, so that nobody wonders why it has no sprints.
fn trouble_of(team: &PlanTeam, estimate: Estimate) -> Option<String> {
    let length = weeks(team.weeks.max(1));
    match (team.style, &team.source, estimate) {
        (Style::Weeks, _, Estimate::Points) => Some(
            "It works by the week, and points are per sprint. Choose sprints for it, or days or \
             hours in \"Plan settings\"."
                .into(),
        ),
        (Style::Weeks, ..) | (_, Some(Source::Board(_)), _) => None,
        (_, None, _) => Some(format!(
            "Without a board as its source it has no sprints from Jira. Jirst counts in periods \
             of {length}."
        )),
        _ => Some(format!(
            "Its source isn't a board, so it has no sprints from Jira. Jirst counts in periods of \
             {length}."
        )),
    }
}

/// What an entry of "Add team" does.
type Act = Box<dyn Fn(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>)>;

impl PlanScreen {
    /// The teams that some work item has, by name.
    fn known_teams(&self, cx: &App) -> Vec<Named> {
        let names = self.area.read(cx).names();
        let field = names.and_then(|it| it.field_of_type("atlassian-team"));
        let Some((opened, field)) = self.opened.as_ref().zip(field) else {
            return Vec::new();
        };
        let mut all: Vec<Named> = opened.index.named_in(field).cloned().collect();
        all.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
        all.dedup_by(|a, b| a.id == b.id);
        all
    }

    /// Jira doesn't always give the name with a plan, and then the work items have it.
    pub(super) fn team_name(&self, team: &PlanTeam, cx: &App) -> String {
        if !team.name.trim().is_empty() {
            return team.name.clone();
        }
        let known = self.known_teams(cx).into_iter();
        let mut known = known.filter(|it| *it.id == *team.id).map(|it| it.name);
        known
            .next_back()
            .map_or("Unnamed team".into(), |it| it.to_string())
    }

    /// The team of Jira that a work item has.
    fn team_of(&self, item: u64, names: &Names) -> Option<Named> {
        let field = names.field_of_type("atlassian-team")?;
        let facts = self.opened.as_ref()?.index.item(item)?;
        facts.first(field).cloned()
    }

    /// The teams that work of the plan has and the plan itself doesn't, with how much work.
    fn missing_teams(&self, cx: &App) -> Vec<(Named, usize)> {
        let names = self.area.read(cx).names();
        let (Some(plan), Some(opened)) = (&self.plan, &self.opened) else {
            return Vec::new();
        };
        let Some(field) = names.and_then(|it| it.field_of_type("atlassian-team")) else {
            return Vec::new();
        };
        let given = &plan.scenario().teams;
        let mut found: Vec<(Named, usize)> = Vec::new();
        // Work with a team of the plan only isn't of its team in Jira here.
        for item in opened.items.iter().filter(|it| !given.contains_key(it)) {
            let Some(team) = opened.index.item(*item).and_then(|it| it.first(field)) else {
                continue;
            };
            if plan.teams.iter().any(|it| it.id == *team.id) {
                continue;
            }
            match found.iter_mut().find(|(it, _)| it.id == team.id) {
                Some((_, count)) => *count += 1,
                None => found.push((team.clone(), 1)),
            }
        }
        found.sort_by_key(|(team, _)| team.name.to_lowercase());
        found
    }

    /// The team of a work item, when the plan has teams but not that one.
    pub(super) fn missing_team(&self, item: u64, cx: &App) -> Option<Named> {
        let plan = self.plan.as_ref().filter(|it| !it.teams.is_empty())?;
        if plan.scenario().teams.contains_key(&item) {
            return None;
        }
        let team = self.team_of(item, self.area.read(cx).names()?)?;
        let is_here = plan.teams.iter().any(|it| it.id == *team.id);
        (!is_here).then_some(team)
    }

    /// Gives work to a team of the plan, or to none.
    pub(super) fn give_team(&self, items: &[u64], team: Option<&str>, cx: &App) -> PlanChange {
        let mut change = PlanChange::default();
        let (Some(plan), Some(names)) = (&self.plan, self.area.read(cx).names()) else {
            return change;
        };
        let real = team.filter(|it| !is_own(it));
        let to = real.map(|id| {
            let name = plan.teams.iter().find(|it| it.id == id);
            let name = name.map(|it| self.team_name(it, cx)).unwrap_or_default();
            json!({"id": id, "name": name})
        });
        for item in items {
            let own = team.filter(|it| is_own(it)).map(String::from);
            let is_own_team = own.is_some();
            change.teams.push((*item, own));
            let was = self.team_of(*item, names);
            if is_own_team || (was.is_none() && to.is_none()) {
                continue;
            }
            if let Some(field) = names.field_of_type("atlassian-team") {
                let was = was.map(|it| json!({"id": &*it.id, "name": &*it.name}));
                let name = self.fields.iter().find(|it| it.id == field);
                change.steps.push(Step {
                    item: *item,
                    change: Change::Field {
                        field: field.into(),
                        name: name.map_or("Team".into(), |it| it.name.clone()),
                        from: was.unwrap_or_default(),
                        to: to.clone().unwrap_or_default(),
                    },
                    after: Vec::new(),
                });
            }
        }
        change
    }

    /// Every team of the plan, to choose from.
    pub(super) fn teams_here(&self, cx: &App) -> Vec<(String, String)> {
        let teams = self.plan.iter().flat_map(|it| &it.teams);
        teams
            .map(|it| (it.id.clone(), self.team_name(it, cx)))
            .collect()
    }

    /// Adds a team that work items have. Someone fills in the rest.
    pub(super) fn add_team(&mut self, team: Named, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let team = draft(team.id.to_string(), team.name.to_string(), plan);
        self.open_team(team, true, window, cx);
    }

    fn add_own_team(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        // The same randomness as the id of a plan.
        let mut fresh = Plan::default();
        jirst_core::plan::fresh(&mut fresh);
        let team = draft(format!("{OWN}{}", fresh.id), String::new(), plan);
        self.open_team(team, true, window, cx);
    }

    fn remove_team(&mut self, id: String, cx: &mut Context<Self>) {
        let remove = move |plan: &mut Plan| {
            plan.teams.retain(|it| it.id != id);
            if is_own(&id) {
                for scenario in &mut plan.scenarios {
                    scenario.teams.retain(|_, team| *team != id);
                }
            }
        };
        self.set(remove, cx);
    }

    fn add_team_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let button = Button::new(id).small().icon(IconName::Plus);
        button
            .track_focus(&self.adds_team)
            .label("Add team")
            .dropdown_menu(move |menu: PopupMenu, _, cx| {
                let known = this.upgrade().map(|it| {
                    let it = it.read(cx);
                    let mut known = it.known_teams(cx);
                    let here = it.teams_here(cx);
                    known.retain(|team| here.iter().all(|(id, _)| *id != *team.id));
                    known
                });
                let known = known.unwrap_or_default();
                let has_known = !known.is_empty();
                let later = |act: Act| {
                    let (this, act) = (this.clone(), std::rc::Rc::new(act));
                    move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                        let (this, act) = (this.clone(), act.clone());
                        // The menu gives the keyboard back first.
                        window.defer(cx, move |window, cx| {
                            let _ = this.update(cx, |this, cx| act(this, window, cx));
                        });
                    }
                };
                let menu =
                    known
                        .into_iter()
                        .fold(menu.scrollable(true).max_h(px(360.)), |menu, team| {
                            let line = PopupMenuItem::new(team.name.to_string());
                            menu.item(line.on_click(later(Box::new(move |this, window, cx| {
                                this.add_team(team.clone(), window, cx);
                            }))))
                        });
                let own = PopupMenuItem::new("A team for this plan only…");
                let own = own.on_click(later(Box::new(|this, window, cx| {
                    this.add_own_team(window, cx);
                })));
                menu.when(has_known, |menu| menu.separator()).item(own)
            })
    }

    fn team_row(&self, team: &PlanTeam, plan: &Plan, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let name = self.team_name(team, cx);
        let source = match &team.source {
            Some(source) => self.name_of(source),
            None => "No source".into(),
        };
        let style = match team.style {
            Style::Sprints => format!("Sprints of {}", weeks(team.weeks.max(1))),
            Style::Weeks => "Works by the week".into(),
        };
        let people = match team.people.len() {
            0 => "Nobody filled in, so it counts as one person".into(),
            1 => "1 person".to_string(),
            count => format!("{count} people"),
        };
        let about = [style, capacity_of(team, plan.estimate), source, people].join(" · ");
        let faces = team.people.iter().take(FACES).map(|it| {
            let face = person(Some(it.name.clone().into()), cx);
            face.of(Some(it.id.clone()))
        });
        let faces: Vec<_> = faces.collect();
        let more = team.people.len().saturating_sub(FACES);
        let more = (more > 0).then(|| div().text_xs().child(format!("+{more}")));
        let trouble = trouble_of(team, plan.estimate).or_else(|| {
            let gone = team.source.as_ref()?;
            let why = self.failed.iter().find(|(it, _)| it == gone)?;
            Some(format!(
                "{} didn't come from Jira. {}",
                self.name_of(gone),
                why.1
            ))
        });
        let label = [Some(name.clone()), Some(about.clone()), trouble.clone()];
        let label = label.into_iter().flatten().collect::<Vec<_>>().join(". ");
        let (editing, id) = (team.clone(), team.id.clone());
        let edit = Button::new(SharedString::from(format!("edit-{}", team.id)))
            .ghost()
            .small()
            .label("Edit")
            .accessibility_label(format!("Edit {name}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_team(editing.clone(), false, window, cx);
            }));
        let remove = Button::new(SharedString::from(format!("remove-{}", team.id)))
            .ghost()
            .small()
            .icon(IconName::Trash)
            .tooltip("Remove from the plan")
            .accessibility_label(format!("Remove {name} from the plan"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.remove_team(id.clone(), cx);
                // This button goes away.
                this.adds_team.focus(window, cx);
            }));
        let badge = is_own(&team.id).then(|| {
            let badge = div().flex_shrink_0().px_1p5().rounded_sm().text_xs();
            badge.bg(roles.sunken).child("Only in this plan")
        });
        h_flex()
            .id(SharedString::from(format!("team-{}", team.id)))
            .role(Role::ListItem)
            .aria_label(label)
            .test_support()
            .gap_3()
            .py_3()
            .border_b_1()
            .border_color(roles.line)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(cut_off("team", name)),
                            )
                            .children(badge),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(roles.text_muted)
                            .child(cut_off("about", about)),
                    )
                    .children(trouble.map(|text| {
                        let line = div().text_sm().text_color(roles.warning);
                        line.whitespace_normal().child(text)
                    })),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .children(faces)
                    .children(more),
            )
            .child(edit)
            .child(remove)
            .into_any_element()
    }

    /// The tab with the teams.
    pub(super) fn teams_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(plan) = &self.plan else {
            return div().into_any_element();
        };
        let missing = self.missing_teams(cx);
        if plan.teams.is_empty() && missing.is_empty() {
            let text = "A team has people, sprints or weeks, and a number for how much fits in \
                        one. With teams, Jirst shows how full each sprint is and can make a \
                        schedule.";
            let header = EmptyHeader::new()
                .title(EmptyTitle::new().child("No teams yet"))
                .description(EmptyDescription::new().child(text));
            let add = h_flex().justify_center();
            let add = add.child(self.add_team_button("add-team", cx));
            let content = EmptyContent::new().child(add);
            return Empty::new()
                .header(header)
                .content(content)
                .into_any_element();
        }
        let rows = plan.teams.iter().map(|it| self.team_row(it, plan, cx));
        let rows: Vec<AnyElement> = rows.collect();
        let roles = cx.roles();
        let outside = missing.into_iter().map(|(team, count)| {
            let count = work_items(count);
            let words = format!("{}, {count}", team.name);
            let (id, name) = (team.id.clone(), team.name.to_string());
            let add = Button::new(SharedString::from(format!("add-{}", team.id)))
                .small()
                .label("Add")
                .accessibility_label(format!("Add {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.add_team(team.clone(), window, cx);
                }));
            let count = div().text_sm().text_color(roles.text_muted).child(count);
            h_flex()
                .id(SharedString::from(format!("missing-{id}")))
                .role(Role::ListItem)
                .aria_label(format!("{words}. Not in this plan"))
                .test_support()
                .gap_3()
                .py_2()
                .child(div().min_w_0().child(cut_off("missing", name)))
                .child(count)
                .child(div().flex_1())
                .child(add)
        });
        let outside: Vec<_> = outside.collect();
        let outside = (!outside.is_empty()).then(|| {
            let group = v_flex().child(section("Not in this plan", cx));
            group.children(outside)
        });
        v_flex()
            .id("teams")
            .role(Role::List)
            .aria_label("Teams")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .px_4()
            .pb_4()
            .gap_4()
            .child(
                v_flex()
                    .max_w(px(960.))
                    .children(rows)
                    .child(h_flex().pt_3().child(self.add_team_button("add-team", cx))),
            )
            .children(outside.map(|it| it.max_w(px(960.))))
            .into_any_element()
    }

    /// The form of a team.
    fn open_team(
        &mut self,
        team: PlanTeam,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = &self.plan else { return };
        let estimate = plan.estimate;
        let title = match (is_new, is_own(&team.id)) {
            (true, true) => "Add a team for this plan only".to_string(),
            (true, false) => format!("Add {}", self.team_name(&team, cx)),
            (false, _) => format!("Edit {}", self.team_name(&team, cx)),
        };
        let screen = cx.entity();
        let form = cx.new(|cx: &mut Context<TeamForm>| {
            let name = cx.new(|cx| InputState::new(window, cx).default_value(team.name.clone()));
            let capacity =
                cx.new(|cx| InputState::new(window, cx).default_value(number_to_type(&team)));
            let typing = [&name, &capacity].map(|input| {
                cx.subscribe(input, |this: &mut TeamForm, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.is_changed = true;
                        this.problems = Default::default();
                        cx.notify();
                    }
                })
            });
            TeamForm {
                plan: screen.downgrade(),
                team,
                estimate,
                name,
                capacity,
                open: None,
                problems: Default::default(),
                is_changed: false,
                _typing: typing,
            }
        });
        let is_changed = |form: &TeamForm, _: &App| form.is_changed;
        let lose = "Discard the changes to this team?";
        show_dialog(title, lose, &form, is_changed, TeamForm::send, window, cx);
        let first = match is_own(&form.read(cx).team.id) {
            true => form.read(cx).name.clone(),
            false => form.read(cx).capacity.clone(),
        };
        first.focus_handle(cx).focus(window, cx);
    }

    /// People to choose for a team: those with work in the spaces of the plan, and who Jira finds.
    fn people_list(
        &self,
        chosen: &[Person],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Choices {
        let store = self.copy.store.borrow();
        let spaces = store
            .as_ref()
            .and_then(|it| it.references(RefKind::Space).ok());
        drop(store);
        let keys = spaces.into_iter().flatten();
        let keys = keys.filter(|it| self.spaces.contains(&it.id));
        let keys = keys.filter_map(|it| Some(it.json["key"].as_str()?.to_string()));
        let keys: Vec<String> = keys.collect();
        let area = self.area.read(cx);
        let mut known: Vec<Person> = keys.iter().flat_map(|key| area.people_in(key)).collect();
        known.sort_by_cached_key(|it| (it.name.to_lowercase(), it.id.clone()));
        known.dedup_by(|a, b| a.id == b.id);
        let find = move |jira: &dyn Questions, text: &str| {
            let mut found: Vec<Person> = Vec::new();
            for key in &keys {
                for person in jira.assignable(Among::Space(key), text)? {
                    if found.iter().all(|it| it.id != person.id) {
                        found.push(person);
                    }
                }
            }
            Ok(found.iter().map(people::pick).collect())
        };
        let offer = Offer {
            none: None,
            look: Look::Person,
            several: true,
            known: known.iter().map(people::pick).collect(),
            headings: &[],
            source: choice::Source::Typed(Arc::new(find)),
            creates: false,
        };
        let shell = self.shell.upgrade();
        let questions = shell.and_then(|it| it.read(cx).editing.questions.clone());
        let picks = Picks::new(
            offer,
            chosen.iter().map(people::pick).collect(),
            questions,
            cx,
        );
        cx.new(|cx| ListState::new(picks, window, cx).searchable(true))
    }
}

fn number_to_type(team: &PlanTeam) -> String {
    text::write(&json!(team.capacity))
}

fn person_of(pick: &Pick) -> Person {
    Person {
        id: pick.id.clone(),
        name: pick.name.to_string(),
        email: pick.detail.as_ref().map(|it| it.to_string()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    People,
    Source,
}

struct TeamForm {
    plan: WeakEntity<PlanScreen>,
    /// As it is filled in, without what is typed.
    team: PlanTeam,
    estimate: Estimate,
    name: Entity<InputState>,
    capacity: Entity<InputState>,
    open: Option<(Which, Choices, Subscription)>,
    /// What is wrong with the name, and with the capacity.
    problems: [Option<&'static str>; 2],
    is_changed: bool,
    _typing: [Subscription; 2],
}

impl TeamForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = is_own(&self.team.id);
        let name = self.name.read(cx).value().trim().to_string();
        let capacity = text::number(&self.capacity.read(cx).value()).filter(|it| *it >= 0.);
        self.problems = [
            (own && name.is_empty()).then_some("Fill this in"),
            capacity.is_none().then_some("Enter a number, such as 30"),
        ];
        cx.notify();
        match self.problems {
            [Some(_), _] => return self.name.focus_handle(cx).focus(window, cx),
            [_, Some(_)] => return self.capacity.focus_handle(cx).focus(window, cx),
            _ => {}
        }
        let mut team = self.team.clone();
        if own {
            team.name = name;
        }
        team.capacity = capacity.unwrap_or_default();
        window.close_dialog(cx);
        let plan = self.plan.clone();
        window.defer(cx, move |_, cx| {
            let _ = plan.update(cx, |plan, cx| {
                let keep = move |plan: &mut Plan| match plan
                    .teams
                    .iter_mut()
                    .find(|it| it.id == team.id)
                {
                    Some(old) => *old = team,
                    None => plan.teams.push(team),
                };
                plan.set(keep, cx);
            });
        });
    }

    fn open(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let (people, source) = (self.team.people.clone(), self.team.source.clone());
        let list = self.plan.update(cx, |plan, cx| match which {
            Which::People => plan.people_list(&people, window, cx),
            Which::Source => sources::one_source(source.as_ref(), &plan.copy, window, cx),
        });
        let Ok(list) = list else { return };
        let choosing = cx.subscribe(&list, move |this: &mut Self, list, event, cx| {
            if matches!(event, ListEvent::Confirm(_)) {
                this.is_changed = true;
                match which {
                    Which::People => {
                        let chosen = &list.read(cx).delegate().chosen;
                        this.team.people = chosen.iter().map(person_of).collect();
                    }
                    Which::Source => {
                        this.team.source = sources::chosen(&list, cx).into_iter().next();
                        this.open = None;
                    }
                }
                cx.notify();
            }
        });
        list.focus_handle(cx).focus(window, cx);
        self.open = Some((which, list, choosing));
        cx.notify();
    }

    fn choice(
        &self,
        which: Which,
        id: &'static str,
        about: &'static str,
        text: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = Button::new(id)
            .dropdown_caret(true)
            .accessibility_label(format!("{about}: {text}"))
            .label(text);
        let open = self.open.as_ref().filter(|it| it.0 == which);
        let popover = Popover::new(SharedString::from(format!("choose-{id}")))
            .p_0()
            .open(open.is_some())
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                match is_open {
                    true => this.open(which, window, cx),
                    false => this.open = None,
                }
                cx.notify();
            }))
            .trigger(button);
        let control = match open.map(|it| it.1.clone()) {
            None => popover.into_any_element(),
            Some(list) => popover
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, _| {
                    List::new(&list)
                        .search_placeholder("Search")
                        .w(px(320.))
                        .max_h(px(300.))
                        .p_1()
                })
                .into_any_element(),
        };
        let field = v_flex().gap_1().items_start().child(label(about));
        field.child(control).into_any_element()
    }

    fn typed(
        &self,
        id: &'static str,
        about: &'static str,
        input: &Entity<InputState>,
        trouble: Option<&'static str>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let is_focused = input.focus_handle(cx).is_focused(window);
        let field = Input::new(input).id(id).aria_label(about);
        let field = match trouble {
            Some(_) => wrong(field, is_focused, cx).into_any_element(),
            None => field.into_any_element(),
        };
        v_flex()
            .gap_1()
            .child(label(about))
            .child(field)
            .children(trouble.map(|text| {
                let line = problem(text, cx).id("problem").role(Role::Alert);
                line.aria_label(text).test_support()
            }))
            .into_any_element()
    }
}

impl Render for TeamForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_points = self.estimate == Estimate::Points;
        let people = &self.team.people;
        let people = match &people[..] {
            [] => "Choose people".into(),
            [one] => one.name.clone(),
            all => format!("{} people", all.len()),
        };
        let plan = self.plan.upgrade();
        let source = self.team.source.as_ref().zip(plan);
        let source = source.map(|(it, plan)| plan.read(cx).name_of(it));
        let source = source.unwrap_or("No source".into());
        let is_sprints = self.team.style == Style::Sprints;
        let style = RadioGroup::vertical("team-style")
            .child(Radio::new("in-sprints").label("In sprints"))
            .child(
                Radio::new("by-week")
                    .label(match is_points {
                        true => "By the week (not when the plan counts in points)",
                        false => "By the week",
                    })
                    .disabled(is_points),
            )
            .selected_index(Some(usize::from(!is_sprints)))
            .on_change(cx.listener(|this, at: &usize, _, cx| {
                this.team.style = match at {
                    0 => Style::Sprints,
                    _ => Style::Weeks,
                };
                this.is_changed = true;
                cx.notify();
            }));
        let length = RadioGroup::horizontal("team-weeks")
            .children(
                [1u8, 2, 3, 4].map(|it| Radio::new(("weeks", usize::from(it))).label(weeks(it))),
            )
            .selected_index(Some(usize::from(self.team.weeks.clamp(1, 4)) - 1))
            .on_change(cx.listener(|this, at: &usize, _, cx| {
                this.team.weeks = *at as u8 + 1;
                this.is_changed = true;
                cx.notify();
            }));
        let muted = cx.roles().text_muted;
        let about = match self.estimate {
            Estimate::Points => "Capacity, in story points per sprint",
            Estimate::Days => "Capacity, in days per week",
            Estimate::Hours => "Capacity, in hours per week",
        };
        let trouble = trouble_of(&self.team, self.estimate).map(|text| {
            let line = div().id("no-sprints").role(Role::Note);
            let line = line.aria_label(text.clone()).test_support();
            line.text_sm().text_color(muted).child(text)
        });
        let [of_name, of_capacity] = self.problems;
        let name = is_own(&self.team.id)
            .then(|| self.typed("team-name", "Name", &self.name, of_name, window, cx));
        let send = Button::new("save-team")
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .children(name)
            .child(self.choice(Which::People, "team-people", "People", people, cx))
            .child(self.choice(Which::Source, "team-source", "Source", source, cx))
            .child(
                v_flex()
                    .id("works")
                    .role(Role::Group)
                    .aria_label("Works")
                    .gap_1()
                    .child(label("Works"))
                    .child(style),
            )
            .when(is_sprints, |form| {
                let field = v_flex().id("length").role(Role::Group);
                let field = field.aria_label("Length of a sprint").gap_1();
                form.child(field.child(label("Length of a sprint")).child(length))
            })
            .children(trouble)
            .child(self.typed("capacity", about, &self.capacity, of_capacity, window, cx))
            .child(buttons(send))
    }
}
