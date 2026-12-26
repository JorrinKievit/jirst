//! The card of a plan: a work item with what the open scenario makes of it. What someone changes
//! here goes into the scenario.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Render,
    Role, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    edits::{Change, is_new},
    forms::Purpose,
    model::WorkItem,
    plan::Outside,
};

use super::PlanScreen;
use crate::{
    all_work::cell,
    board::card::{shown_key, work_type_of},
    edit::{ask, why},
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help, Known, Left, can_edit, value_of},
    panel::links,
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::{name as cut_off, section, title},
};

pub(super) const WIDTH: Pixels = px(360.);
const TEAM: &str = "plan:team";

struct Editing {
    field: String,
    editor: Entity<FieldEditor>,
    _listening: Subscription,
}

pub struct Card {
    plan: WeakEntity<PlanScreen>,
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    pub item: u64,
    editing: Option<Editing>,
    /// What Jira said that can be changed, and the work item that it's about.
    form: Option<(u64, Vec<FormField>)>,
    focus: FocusHandle,
    _asking: Task<()>,
}

/// A line of the card.
struct Line {
    field: String,
    name: SharedString,
    text: SharedString,
    mark: Option<SharedString>,
}

impl PlanScreen {
    /// Shows a work item in the card. With `estimate`, that is ready to type.
    pub(super) fn open_card(
        &mut self,
        item: u64,
        estimate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.card.as_ref().map(|(card, _)| card.clone());
        let card = match open.filter(|it| it.read(cx).item == item) {
            Some(card) => card,
            None => {
                self.close_card(cx);
                let (plan, shell, copy) = (cx.weak_entity(), self.shell.clone(), self.copy.clone());
                let card = cx.new(|cx| Card {
                    plan,
                    shell,
                    copy,
                    item,
                    editing: None,
                    form: None,
                    focus: cx.focus_handle(),
                    _asking: Task::ready(()),
                });
                let watching = cx.observe(&card, |_, _, cx| cx.notify());
                self.card = Some((card.clone(), watching));
                card
            }
        };
        if estimate {
            // It reads the plan, which is busy now.
            window.defer(cx, move |window, cx| {
                card.update(cx, |card, cx| card.edit_estimate(window, cx));
            });
        }
        cx.notify();
    }

    /// `false` when it wasn't open.
    pub fn close_card(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((card, _)) = self.card.take() else {
            return false;
        };
        // What someone typed isn't lost.
        if let Some((item, change)) = card.update(cx, |card, cx| card.take_change(cx)) {
            let (shell, id) = (self.shell.clone(), self.id.clone());
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.edit_in(Some(&id), item, change, cx);
                });
            });
        }
        cx.notify();
        true
    }

    /// The card shows what the plan has now.
    pub(super) fn follow_card(&mut self, cx: &mut Context<Self>) {
        let Some((card, _)) = &self.card else { return };
        let item = card.read(cx).item;
        match self
            .opened
            .as_ref()
            .is_some_and(|it| it.items.contains(&item))
        {
            true => card.update(cx, |_, cx| cx.notify()),
            false => {
                // Someone undid it, or took it out.
                self.card = None;
                cx.notify();
            }
        }
    }

    /// Everything that is typed and not saved, for when Jirst closes.
    pub fn save_typed(&mut self, cx: &mut Context<Self>) {
        let of_table = self.table.update(cx, |table, cx| table.take_change(cx));
        let card = self.card.as_ref().map(|(card, _)| card.clone());
        let of_card = card.and_then(|card| card.update(cx, |card, cx| card.take_change(cx)));
        for (item, change) in of_table.into_iter().chain(of_card) {
            let step = jirst_core::edits::Step {
                item,
                change,
                after: Vec::new(),
            };
            let change = super::PlanChange {
                steps: vec![step],
                teams: Vec::new(),
            };
            if let Some(store) = self.copy.store.borrow_mut().as_mut() {
                // There is no window left to say that it failed.
                let _ = super::change_stored(store, &self.id, |plan| super::put(plan, change));
            }
        }
    }

    /// The fields that the card has, in its order: those that a plan is about, those of the
    /// columns, and what the scenario changed.
    fn lines(&self, item: &WorkItem, cx: &App) -> Vec<Line> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        let area = self.area.read(cx);
        let Some(names) = area.names() else {
            return Vec::new();
        };
        let rules = plan.dates.rules(names);
        let estimate = self.estimate_field(item.id);
        let first = ["status", "assignee", "parent"].map(String::from);
        let sprint = names.sprint_field().map(String::from);
        let team = names.field_of_type("atlassian-team").map(String::from);
        let columns = self.view.timeline.columns.iter().map(|it| it.field.clone());
        let changed = self.marks.fields_of(item.id);
        let ids = first
            .into_iter()
            .chain([rules.start, rules.end])
            .chain(sprint)
            .chain(estimate.map(|it| it.1))
            .chain(["fixVersions".to_string()])
            .chain(team)
            .chain(columns)
            .chain(changed);
        let mut seen: Vec<String> = Vec::new();
        for id in ids {
            // The title has it.
            if !id.is_empty() && id != "summary" && !seen.contains(&id) {
                seen.push(id);
            }
        }
        let help = Help::for_texts(&self.copy);
        let lines = seen.into_iter().filter_map(|id| {
            let field = self.fields.iter().find(|it| it.id == id)?;
            Some(Line {
                name: field.name.clone().into(),
                text: cell::words(item, field, &help).into(),
                mark: self.marks.on_cell(item.id, &id),
                field: id,
            })
        });
        let mut lines: Vec<Line> = lines.collect();
        if plan.teams.iter().any(|team| team.id.starts_with("plan:")) {
            let id = plan.scenario().teams.get(&item.id);
            let team = id.and_then(|id| plan.teams.iter().find(|it| it.id == *id));
            lines.push(Line {
                field: TEAM.into(),
                name: "Team in this plan".into(),
                text: team.map(|it| it.name.clone()).unwrap_or_default().into(),
                mark: self.marks.on_cell(item.id, "team"),
            });
        }
        lines
    }

    /// The sprint of a work item, when it is of a board that isn't in the plan.
    fn sprint_outside(&self, item: u64, cx: &App) -> Option<String> {
        let names = self.area.read(cx).names()?;
        let facts = self.opened.as_ref()?.index.item(item)?;
        let its = facts.items(names.sprint_field()?);
        if its.is_empty() {
            return None;
        }
        let mut sprints = names.sprints();
        sprints.retain(|(it, is_closed)| {
            !is_closed && its.iter().any(|its| *its.id == *it.id.to_string())
        });
        let outside = self.sprints_outside(&sprints);
        let (sprint, _) = sprints.into_iter().find(|it| outside.contains(&it.0.id))?;
        Some(sprint.name)
    }

    /// The board of the estimate of a work item, when it is that of a board, and its field.
    fn estimate_field(&self, item: u64) -> Option<(Option<String>, String)> {
        use jirst_core::plan::Estimate;
        match self.plan.as_ref()?.estimate {
            Estimate::Points => {
                let points = self.opened.as_ref()?.points.get(&item)?;
                Some((Some(points.board.clone()), points.field.clone()))
            }
            Estimate::Days | Estimate::Hours => Some((None, "timeoriginalestimate".into())),
        }
    }

    /// Why a work item is only there for something below it.
    fn why_outside(&self, item: u64) -> Option<&'static str> {
        match self.opened.as_ref()?.outside.get(&item)? {
            Outside::ByHand => {
                Some("Someone took it out of the plan. It shows for its child items.")
            }
            _ => Some("It isn't in the plan itself. It shows for its child items."),
        }
    }
}

impl Card {
    pub fn is_real(&mut self, was: u64, id: u64) {
        if self.item == was {
            self.item = id;
        }
    }

    /// What someone was still typing.
    pub fn take_change(&mut self, cx: &mut Context<Self>) -> Option<(u64, Change)> {
        let done = self.editing.take()?;
        if let Err(wrong) = done.editor.update(cx, |it, cx| it.end(cx)) {
            // The plan or the shell can be what closes it.
            cx.defer({
                let shell = self.shell.clone();
                move |cx| {
                    let text = format!("What you changed isn't saved. {wrong}");
                    let _ = shell.update(cx, |shell, cx| shell.say(text, cx));
                }
            });
            return None;
        }
        Some((self.item, done.editor.read(cx).change(cx)?))
    }

    fn edit_estimate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plan = self.plan.upgrade();
        let field = plan.and_then(|it| it.read(cx).estimate_field(self.item));
        match field {
            Some((_, field)) => self.edit(field, Bounds::default(), window, cx),
            None => self.say("No board of this space has an estimate", cx),
        }
    }

    fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        let _ = self.shell.update(cx, |shell, cx| shell.say(text, cx));
    }

    /// What can be changed about it, when that is known here.
    fn form(&self, about: &FormOf) -> Option<Vec<FormField>> {
        if let Some((item, form)) = &self.form
            && *item == self.item
        {
            return Some(form.clone());
        }
        let purpose = match is_new(self.item) {
            true => Purpose::Create,
            false => Purpose::Edit,
        };
        let store = self.copy.store.borrow();
        let form = store
            .as_ref()?
            .form(&about.space, &about.work_type, purpose);
        Some(form.ok()??.fields)
    }

    /// Opens what changes a field. `at` is where its line is.
    fn edit(
        &mut self,
        field: String,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.as_ref().is_some_and(|it| it.field == field) {
            return;
        }
        if let Some((item, change)) = self.take_change(cx) {
            self.save(item, change, cx);
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let id = self.item;
        let below = at.bottom_left() + point(px(0.), px(4.));
        type Choose = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);
        let list: Option<Choose> = match &*field {
            "status" => Some(Shell::choose_status),
            "assignee" => Some(Shell::choose_assignee),
            "parent" => Some(Shell::choose_parent),
            TEAM => Some(|shell, item, window, cx| shell.choose_team(vec![item], window, cx)),
            _ => None,
        };
        if let Some(choose) = list {
            return shell.update(cx, |shell, cx| {
                shell.choose_at(below, choose, id, window, cx)
            });
        }
        let Some(item) = shell.read(cx).item(id) else {
            return;
        };
        let may = shell.read(cx).may_with(&item);
        let Some(about) = FormOf::of(&item).filter(|_| may.edit) else {
            return self.say("You can't change this work item", cx);
        };
        let board = self.plan.upgrade().and_then(|plan| {
            let (board, of) = plan.read(cx).estimate_field(id)?;
            board.filter(|_| of == field)
        });
        let area = shell.read(cx).board_area.clone();
        let is_subtask = about.is_subtask(area.read(cx));
        let known = match self.form(&about) {
            Some(form) => form.into_iter().find(|it| it.id == field),
            // Jira takes the estimate of a board without a form.
            None if board.is_some() => None,
            None => return self.ask_form(field, at, window, cx),
        };
        let known = known.or_else(|| {
            board.as_ref().map(|_| FormField {
                id: field.clone(),
                name: "Estimate".into(),
                required: false,
                kind: FieldKind::Number,
                default: None,
                operations: vec!["set".into()],
            })
        });
        let Some(form) = known.filter(|it| can_edit(&it.kind, is_subtask)) else {
            return self.say("You can't change this field here", cx);
        };
        let value = value_of(&item, &form, area.read(cx).names());
        let known = Known {
            copy: &self.copy,
            board_area: &area,
            me: shell.read(cx).me(),
            questions: shell.read(cx).editing.questions.clone(),
        };
        let place = FieldPlace {
            help: Rc::new(Help::read(known, &about, Rc::default(), cx)),
            is_subtask,
            space: about.space,
            space_key: about.space_key,
            item: Some(item.key.clone()),
            in_panel: true,
            estimate_of: board,
        };
        let editor = cx.new(|cx| FieldEditor::new(&form, &value, place, window, cx));
        let listening = cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
            let is_it = |it: &mut Editing| it.editor == *editor;
            let left = match event {
                FieldEvent::Changed => return,
                FieldEvent::Cancel => Left::Here,
                FieldEvent::Save(left) => {
                    if let Some(change) = editor.read(cx).change(cx) {
                        this.save(this.item, change, cx);
                    }
                    *left
                }
            };
            if this.editing.take_if(is_it).is_some() && left != Left::Elsewhere {
                this.focus.focus(window, cx);
            }
            cx.notify();
        });
        self.editing = Some(Editing {
            field,
            editor,
            _listening: listening,
        });
        cx.notify();
    }

    fn save(&self, item: u64, change: Change, cx: &mut Context<Self>) {
        let (shell, plan) = (self.shell.clone(), self.plan.clone());
        // The plan shows it here again.
        cx.defer(move |cx| {
            let Ok(id) = plan.read_with(cx, |plan, _| plan.id().to_string()) else {
                return;
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.edit_in(Some(&id), item, change, cx);
            });
        });
    }

    /// Asks Jira what can be changed, and opens the field then.
    fn ask_form(
        &mut self,
        field: String,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (item, questions) = (self.item, shell.read(cx).editing.questions.clone());
        if is_new(item) {
            return self.say("Jirst doesn't know yet what this work item can have", cx);
        }
        let asking = ask(questions, move |jira| jira.edit_form(item), cx);
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(form) => {
                    this.form = Some((item, form));
                    this.edit(field, at, window, cx);
                }
                Err(ApiError::Offline) => this.say(
                    "Jirst needs a connection once to know what you can change here",
                    cx,
                ),
                Err(error) => this.say(why(&error), cx),
            });
        });
    }

    fn line(&self, line: Line, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let name = section(line.name.clone(), cx).w(px(112.)).flex_shrink_0();
        let editing = self.editing.as_ref().filter(|it| it.field == line.field);
        if let Some(editing) = editing {
            return h_flex()
                .w_full()
                .gap_2()
                .items_start()
                .child(name.pt_2())
                .child(div().flex_1().min_w_0().child(editing.editor.clone()))
                .into_any_element();
        }
        let text = match line.text.is_empty() {
            true => SharedString::from("None"),
            false => line.text,
        };
        let drawn = Rc::new(Cell::new(Bounds::default()));
        let (place, field) = (drawn.clone(), line.field.clone());
        let label = match &line.mark {
            Some(was) => format!("{}: {text}. {was}", line.name),
            None => format!("{}: {text}", line.name),
        };
        let value = v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .child(
                div()
                    .max_w_full()
                    .when(text == "None", |it| it.text_color(roles.text_muted))
                    .child(cut_off("value", text)),
            )
            .children(line.mark.map(|was| {
                let was = div().text_xs().text_color(roles.text_muted).child(was);
                was.whitespace_normal()
            }));
        let button = Button::new(SharedString::from(format!("card-{}", line.field)))
            .ghost()
            .small()
            .h_auto()
            .min_h_8()
            .w_full()
            .px_2()
            .py_1()
            .accessibility_label(label)
            .child(value)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit(field.clone(), place.get(), window, cx);
            }));
        let button = div().flex_1().min_w_0().child(button);
        h_flex()
            .w_full()
            .gap_2()
            .items_start()
            .child(name.pt_2())
            .child(button.on_prepaint(move |bounds, _, _| drawn.set(bounds)))
            .into_any_element()
    }

    /// Does something with the main window about this work item.
    fn act(
        &self,
        act: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.item;
        let run = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            act(shell, item, window, cx);
        };
        super::page::with_shell(&self.shell, run, window, cx);
    }
}

impl Focusable for Card {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let (grey, edge) = (roles.text_muted, roles.line);
        let area = v_flex()
            .id("plan-card")
            .role(Role::Complementary)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .border_l_1()
            .border_color(edge)
            .bg(roles.raised);
        let (Some(shell), Some(plan)) = (self.shell.upgrade(), self.plan.upgrade()) else {
            return area;
        };
        let Some(item) = shell.read(cx).item(self.item) else {
            return area;
        };
        let (lines, outside, on_work) = {
            let plan = plan.read(cx);
            let lines = plan.lines(&item, cx);
            (
                lines,
                plan.why_outside(item.id),
                plan.marks.on_work(item.id),
            )
        };
        let (no_team, no_sprint) = {
            let plan = plan.read(cx);
            (
                plan.missing_team(item.id, cx),
                plan.sprint_outside(item.id, cx),
            )
        };
        let key = shown_key(&item.key).to_string();
        let kind = shell.read(cx).board_area.read(cx).names();
        let icon = kind.map(|names| {
            let id = item.fields["issuetype"]["id"].as_str().unwrap_or_default();
            work_type_of(id, names).icon(cx)
        });
        let summary = item.fields["summary"].as_str().unwrap_or_default();
        let summary = SharedString::from(summary.to_string());
        let close = Button::new("close-card")
            .ghost()
            .small()
            .icon(IconName::Close)
            .tooltip("Close")
            .accessibility_label("Close")
            .on_click(cx.listener(|this, _, window, cx| {
                let _ = this.plan.update(cx, |plan, cx| {
                    let next = plan.focus_now(cx);
                    let this = cx.weak_entity();
                    // This card is busy now.
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |plan, cx| plan.close_card(cx));
                        next.focus(window, cx);
                    });
                });
            }));
        let head = h_flex()
            .gap_2()
            .px_4()
            .pt_3()
            .children(icon)
            .child(div().text_sm().text_color(grey).child(key.clone()))
            .child(div().flex_1())
            .child(close);
        let summary_line = match self.editing.as_ref().filter(|it| it.field == "summary") {
            Some(it) => div().px_4().child(it.editor.clone()).into_any_element(),
            None => Button::new("card-summary")
                .ghost()
                .h_auto()
                .w_full()
                .px_4()
                .py_1()
                .accessibility_label(format!("Summary: {summary}"))
                .child(title(div().w_full().whitespace_normal()).child(summary.clone()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.edit("summary".into(), Bounds::default(), window, cx);
                }))
                .into_any_element(),
        };
        let note = |id: &'static str, text: SharedString| {
            div()
                .id(id)
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .px_4()
                .text_xs()
                .text_color(grey)
                .child(text)
        };
        let all = links::read(&item.fields["issuelinks"]);
        let linked = all.into_iter().enumerate().map(|(at, link)| {
            let (id, other) = (link.link.clone(), shown_key(&link.key).to_string());
            let words = format!("{} {other}", link.relation);
            let remove = Button::new(("remove-link", at))
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::Close))
                .tooltip("Remove link")
                .accessibility_label(format!("Remove the link: {words}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (item, id) = (this.item, id.clone());
                    let ask =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.ask_unlink(item, &id, window, cx);
                        };
                    super::page::with_shell(&this.shell, ask, window, cx);
                }));
            h_flex()
                .gap_2()
                .text_sm()
                .child(div().flex_1().min_w_0().child(cut_off("link", words)))
                .child(remove)
        });
        let linked: Vec<_> = linked.collect();
        let link = Button::new("card-link")
            .ghost()
            .small()
            .icon(IconName::Link)
            .label("Link work item")
            .on_click(cx.listener(|this, _, window, cx| {
                this.act(Shell::choose_link, window, cx);
            }));
        let can_have_children = {
            let table = plan.read(cx).table().read(cx);
            table.can_create_below(self.item, cx)
        };
        let child = can_have_children.then(|| {
            Button::new("card-child")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label("Create child item")
                .on_click(cx.listener(|this, _, window, cx| {
                    let create =
                        |shell: &mut Shell, item, _: &mut Window, cx: &mut Context<Shell>| {
                            if let Some(table) = shell.work_table(cx) {
                                table.update(cx, |table, cx| table.create_below(item, cx));
                            }
                        };
                    this.act(create, window, cx);
                }))
        });
        let outside_button = (!is_new(self.item)).then(|| {
            Button::new("open-outside")
                .small()
                .label("Open outside the plan")
                .tooltip("What you change there goes to Jira at once")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.act(Shell::open_outside, window, cx);
                }))
        });
        let lines: Vec<AnyElement> = lines.into_iter().map(|it| self.line(it, cx)).collect();
        area.aria_label(format!("{key} {summary}, in this plan"))
            .child(head)
            .child(
                v_flex()
                    .id("card-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_3()
                    .pb_4()
                    .child(summary_line)
                    .children(on_work.map(|text| note("card-changed", text)))
                    .children(outside.map(|text| note("card-outside", text.into())))
                    .child(v_flex().px_4().gap_0p5().children(lines))
                    .children(no_team.map(|team| {
                        let text = format!("{} is a team that isn't in this plan", team.name);
                        let add = Button::new("card-add-team")
                            .link()
                            .xsmall()
                            .label("Add")
                            .accessibility_label(format!("Add {} to the plan", team.name))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let (plan, team) = (this.plan.clone(), team.clone());
                                // The plan draws this card again.
                                window.defer(cx, move |window, cx| {
                                    let _ = plan.update(cx, |plan, cx| {
                                        plan.add_team(team, window, cx);
                                    });
                                });
                            }));
                        let text = note("card-team", text.into());
                        h_flex().child(text).child(add)
                    }))
                    .children(no_sprint.map(|name| {
                        let text = format!("{name} is a sprint of a board that isn't in this plan");
                        note("card-sprint", text.into())
                    }))
                    .children((!linked.is_empty()).then(|| {
                        let links = v_flex().px_4().gap_1();
                        links
                            .child(section("Linked work items", cx))
                            .children(linked)
                    }))
                    .child(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .flex_wrap()
                            .child(link)
                            .children(child),
                    ),
            )
            .child(
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(edge)
                    .text_xs()
                    .text_color(grey)
                    .child(div().flex_1().child("Changes here stay in the plan."))
                    .children(outside_button),
            )
    }
}
