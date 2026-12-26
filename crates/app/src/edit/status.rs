//! The menu with the moves that the workflow allows.

use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, Pixels, SharedString, Task, WeakEntity, Window,
    assets::IconName,
    component::{
        ActiveTheme, Icon, IndexPath, Sizable, h_flex,
        list::{List, ListDelegate, ListItem, ListState},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::Questions,
    edits::{StatusRef, Transition, is_new},
    forms::Purpose,
    model::WorkItem,
    search::fit,
};
use serde_json::Value;

use super::{What, ask, note, why};
use crate::{
    shell::Shell,
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, enter_bar, name, section},
};

const UNDO: &str = "Undo your change";
pub(super) const UNKNOWN_OFFLINE: &str =
    "Jirst doesn't know where this can go yet, and there's no connection";

pub(super) fn status_of(item: &WorkItem) -> Option<StatusRef> {
    StatusRef::of(&item.fields["status"])
}

pub(super) fn lozenge(status: &StatusRef) -> Lozenge {
    let category = StatusCategory::of(status.json["statusCategory"]["key"].as_str());
    Lozenge::new(status.name.clone(), category)
}

#[derive(Clone)]
enum Row {
    /// The status that Jira has. With a waiting edit, it takes that back.
    Now,
    Move(Transition),
}

/// The moves of a new work item. Jira doesn't say where one can go, so it is any other status.
fn every_status(all: Vec<StatusRef>, now: &StatusRef) -> Vec<Transition> {
    let others = all.into_iter().filter(|it| it.id != now.id);
    let moves = others.map(|to| Transition {
        id: String::new(),
        name: to.name.clone(),
        to,
        has_form: false,
        looped: false,
    });
    moves.collect()
}

/// Those that a plan can hold: it only knows the status that someone wants.
fn without_forms(mut all: Vec<Transition>) -> Vec<Transition> {
    all.retain(|it| !it.looped);
    all.iter_mut().for_each(|it| it.has_form = false);
    all
}

pub struct Moves {
    shell: WeakEntity<Shell>,
    item: u64,
    in_jira: StatusRef,
    /// `in_jira` is only what it had here before.
    is_before: bool,
    /// With the edits. This one has the check mark.
    shown: StatusRef,
    /// `None` while Jirst doesn't know them.
    known: Option<Vec<Transition>>,
    /// Why there is nothing to choose from.
    note: Option<SharedString>,
    selected: Option<IndexPath>,
    /// What someone typed to find a move.
    pub(crate) query: String,
    _asking: Task<()>,
}

impl Moves {
    fn new(shell: WeakEntity<Shell>, item: u64, in_jira: StatusRef, shown: StatusRef) -> Moves {
        Moves {
            shell,
            item,
            is_before: is_new(item),
            in_jira,
            shown,
            known: None,
            note: None,
            selected: None,
            query: String::new(),
            _asking: Task::ready(()),
        }
    }

    fn know(&mut self, all: Vec<Transition>) {
        self.note = all
            .is_empty()
            .then(|| "You can't move this work item".into());
        self.known = Some(all);
    }

    fn stays(&self, transition: &Transition) -> bool {
        transition.looped || transition.to.id == self.in_jira.id
    }

    fn rows(&self, section: usize) -> Vec<Row> {
        if section == 0 {
            // Someone who types looks for a move.
            return if self.query.is_empty() {
                vec![Row::Now]
            } else {
                vec![]
            };
        }
        let known = self.known.iter().flatten();
        // While a move waits, going back to the status in Jira is what the first row does.
        let is_waiting = self.in_jira.id != self.shown.id;
        let known = known.filter(|it| it.looped || !is_waiting || !self.stays(it));
        let fits = |it: &&Transition| {
            let names = [&it.name, &it.to.name];
            self.query.is_empty() || names.iter().any(|name| fit(&self.query, name).is_some())
        };
        let these = known
            .filter(|it| self.stays(it) == (section == 2))
            .filter(fits);
        these.cloned().map(Row::Move).collect()
    }

    fn row(&self, at: IndexPath) -> Option<Row> {
        self.rows(at.section).into_iter().nth(at.row)
    }

    fn first(&self) -> Option<IndexPath> {
        let section = (0..3).find(|section| !self.rows(*section).is_empty())?;
        Some(IndexPath::new(0).section(section))
    }

    fn checked(&self) -> Option<IndexPath> {
        let rows = (0..3).flat_map(|section| {
            let rows = self.rows(section).into_iter().enumerate();
            rows.map(move |(at, row)| (IndexPath::new(at).section(section), row))
        });
        let mut rows = rows.filter(|(at, row)| self.is_checked(*at, row));
        rows.next().map(|(at, _)| at)
    }

    fn is_checked(&self, at: IndexPath, row: &Row) -> bool {
        match row {
            Row::Now => self.in_jira.id == self.shown.id,
            Row::Move(it) => {
                let is_it = |row: &Row| matches!(row, Row::Move(it) if it.to.id == self.shown.id);
                // Two moves can lead there, and one check mark is enough.
                let first = || self.rows(at.section).iter().position(is_it);
                !self.stays(it) && it.to.id == self.shown.id && first() == Some(at.row)
            }
        }
    }
}

/// A move whose name says something else than where it goes, such as "Pick up".
fn has_own_name(transition: &Transition) -> bool {
    transition.name.trim().to_lowercase() != transition.to.name.trim().to_lowercase()
}

impl ListDelegate for Moves {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        3
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.rows(section).len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.trim().into();
        if self.query.is_empty() {
            // The list selects its first row now, and with a waiting edit that one undoes it.
            cx.defer_in(window, |list, window, cx| {
                if list.delegate().query.is_empty() {
                    let start = list.delegate().checked();
                    list.set_selected_index(start, window, cx);
                    cx.notify();
                }
            });
        }
        Task::ready(())
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let line = div().py_3().px_2().text_sm();
        line.text_color(cx.roles().text_muted)
            // Otherwise the line below the list says why.
            .when(self.note.is_none(), |line| {
                line.child("No status with that name")
            })
    }

    fn render_section_header(
        &mut self,
        at: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        if self.rows(at).is_empty() {
            return None;
        }
        let title = match at {
            0 if self.in_jira.id != self.shown.id && self.is_before => "Before your change",
            0 if self.in_jira.id != self.shown.id => "In Jira now",
            0 => "Current status",
            1 => "Move to",
            _ => "Keeps the status",
        };
        Some(section(title, cx).h_7().px_2().pt_2())
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let row = self.row(at)?;
        let line = h_flex()
            .relative()
            .min_h_6()
            .w_full()
            .min_w_0()
            .gap_2()
            .text_sm();
        let line = line.children((self.selected == Some(at)).then(|| enter_bar(cx)));
        let line = match &row {
            Row::Now => {
                line.child(lozenge(&self.in_jira))
                    .when(self.in_jira.id != self.shown.id, |line| {
                        let undo = div().ml_auto().flex_shrink_0().text_xs();
                        line.child(undo.text_color(cx.roles().text_muted).child(UNDO))
                    })
            }
            Row::Move(it) => {
                let own = self.stays(it) || has_own_name(it);
                let text = div().min_w_0().child(name("name", it.name.clone()));
                line.when(own, |line| line.child(text))
                    .when(!self.stays(it), |line| {
                        let arrow = Icon::new(IconName::ArrowRight).xsmall().flex_shrink_0();
                        let arrow = arrow.text_color(cx.roles().text_muted);
                        let to = div().min_w_0().max_w(px(180.)).child(lozenge(&it.to));
                        line.when(own, |line| line.child(arrow)).child(to)
                    })
                    .when(it.has_form, |line| {
                        let text = "Asks for more information";
                        let more = Icon::new(IconName::Ellipsis).xsmall();
                        let more = div().id("form").ml_auto().flex_shrink_0().child(more);
                        line.child(
                            more.tooltip(move |window, cx| Tooltip::new(text).build(window, cx)),
                        )
                    })
            }
        };
        let item = ListItem::new(at).h_8().px_2().rounded(cx.theme().radius);
        let is_checked = self.is_checked(at, &row);
        Some(
            item.confirmed(is_checked)
                .check_icon(IconName::Check)
                .child(line),
        )
    }

    fn item_accessibility_label(&self, at: IndexPath, _: &App) -> Option<SharedString> {
        let row = self.row(at)?;
        let mut label = match &row {
            Row::Now if self.in_jira.id != self.shown.id => {
                format!("{}, undo your change", self.in_jira.name)
            }
            Row::Now => self.in_jira.name.clone(),
            Row::Move(it) if !self.stays(it) && has_own_name(it) => {
                format!("{}, to {}", it.name, it.to.name)
            }
            Row::Move(it) => it.name.clone(),
        };
        if matches!(&row, Row::Move(it) if it.has_form) {
            label += ", asks for more information";
        }
        if self.is_checked(at, &row) {
            label += ", chosen";
        }
        Some(label.into())
    }

    fn set_selected_index(
        &mut self,
        at: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = at;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some((at, row)) = self.selected.and_then(|at| Some((at, self.row(at)?))) else {
            return;
        };
        let is_checked = self.is_checked(at, &row);
        let (item, was, to) = (self.item, self.shown.clone(), self.in_jira.clone());
        let shell = self.shell.clone();
        // The menu closes, and this list with it.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.close_floating(window, cx);
                match row {
                    _ if is_checked => {}
                    Row::Now => {
                        let moves = shell.waiting_moves(item);
                        let filled_in = moves.into_iter().find(|it| it.change.is_filled_in());
                        let act = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                            shell.take_back_move(item, &was, to.clone(), cx)
                        };
                        match filled_in {
                            Some(edit) => shell.ask_discard(&edit, act, window, cx),
                            None => act(shell, cx),
                        }
                    }
                    Row::Move(it) => shell.move_to(item, it, None, window, cx),
                }
            });
        });
    }
}

/// With `room`, it is a page of the palette instead of a menu.
pub(crate) fn menu(list: &Entity<ListState<Moves>>, room: Option<Pixels>, cx: &App) -> AnyElement {
    let about = list.read(cx).delegate().note.clone();
    v_flex()
        .child(
            List::new(list)
                .search_placeholder("Search statuses")
                .max_h(room.unwrap_or(px(360.)))
                .when(room.is_some(), |list| list.large())
                .p_1(),
        )
        .children(about.map(|text| note(text, cx)))
        .into_any_element()
}

impl Shell {
    /// The moves of a work item, when they are here.
    pub(super) fn known_moves(&self, item: u64) -> Option<Vec<Transition>> {
        if self.in_plan() {
            return self.moves_in_plan(item);
        }
        // Those that are here belong to the status it had before someone else moved it.
        if self.item_in_jira(item).as_ref().and_then(status_of) != self.status_in_jira(item) {
            return None;
        }
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let item = self.id_now(item);
        if !is_new(item) {
            return store.transitions(item).ok()?;
        }
        let new = store.new_item(item).ok()??;
        let id = |value: &Value| value["id"].as_str().map(String::from);
        let (space, work_type) = (id(&new.space)?, id(&new.work_type)?);
        let form = store.form(&space, &work_type, Purpose::Create).ok()??;
        let all = every_status(form.statuses, &self.status_in_jira(item)?);
        (!all.is_empty()).then_some(all)
    }

    /// The same in a plan.
    fn moves_in_plan(&self, item: u64) -> Option<Vec<Transition>> {
        let item = self.id_now(item);
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        if !is_new(item) {
            return Some(without_forms(store.transitions(item).ok()??));
        }
        let now = self.item(item)?;
        let id = |field: &str| now.fields[field]["id"].as_str();
        let form = store.form(id("project")?, id("issuetype")?, Purpose::Create);
        let all = every_status(form.ok()??.statuses, &status_of(&now)?);
        (!all.is_empty()).then_some(all)
    }

    /// Asks Jira for the moves of a work item, or of one that it doesn't have yet.
    pub(super) fn ask_transitions(
        &self,
        item: u64,
        cx: &App,
    ) -> Task<Result<Vec<Transition>, ApiError>> {
        let item = self.id_now(item);
        let questions = self.editing.questions.clone();
        let new = self.item(item).filter(|_| is_new(item));
        let in_plan = self.in_plan();
        let Some(now) = new.as_ref().and_then(status_of) else {
            let moves = move |jira: &dyn Questions| {
                let all = jira.transitions(item)?;
                Ok(if in_plan { without_forms(all) } else { all })
            };
            return ask(questions, moves, cx);
        };
        let fields = new.map(|it| it.fields).unwrap_or_default();
        let id = |field: &str| fields[field]["id"].as_str().unwrap_or_default().to_string();
        let (space, work_type) = (id("project"), id("issuetype"));
        ask(
            questions,
            move |jira| {
                let mut all = jira.statuses(&space)?.into_iter();
                let all = all.find(|(it, _)| *it.id == *work_type);
                Ok(every_status(all.map(|it| it.1).unwrap_or_default(), &now))
            },
            cx,
        )
    }

    /// Opens the menu with the moves of a work item.
    pub fn choose_status(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.status_list(item, false, window, cx) {
            self.float(What::Status(list), window, cx);
        }
    }

    /// The moves of a work item. Choosing one closes what floats.
    pub(crate) fn status_list(
        &self,
        item: u64,
        searchable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ListState<Moves>>> {
        let in_jira = self.status_in_jira(item);
        let shown = self.item(item).as_ref().and_then(status_of);
        let (in_jira, shown) = in_jira.zip(shown)?;
        let known = self.known_moves(item);
        let mut moves = Moves::new(cx.weak_entity(), item, in_jira, shown);
        moves.is_before |= self.in_plan();
        let is_known = known.is_some();
        match known {
            Some(all) => moves.know(all),
            None => moves.note = Some("Asking Jira…".into()),
        }
        let list = cx.new(|cx| {
            let mut list = ListState::new(moves, window, cx).searchable(searchable);
            // So that "down" goes to the first move, and Enter alone changes nothing.
            let start = list.delegate().checked();
            list.set_selected_index(start, window, cx);
            list
        });
        if !is_known {
            let asking = self.ask_transitions(item, cx);
            let (shell, asked) = (cx.weak_entity(), list.downgrade());
            let asking = cx.spawn_in(window, async move |_, cx| {
                let answer = asking.await;
                let _ = asked.update_in(cx, |list, window, cx| {
                    let moves = list.delegate_mut();
                    match answer {
                        Ok(all) => moves.know(all),
                        Err(ApiError::Offline) => moves.note = Some(UNKNOWN_OFFLINE.into()),
                        Err(error) => moves.note = Some(why(&error).into()),
                    }
                    // Someone can have typed already, when there was nothing to select.
                    let at = list.selected_index();
                    if at.and_then(|at| list.delegate().row(at)).is_none() {
                        let moves = list.delegate();
                        // Without a text, Enter alone changes nothing.
                        let first = match moves.query.is_empty() {
                            true => moves.checked(),
                            false => moves.first(),
                        };
                        list.set_selected_index(first, window, cx);
                    }
                    cx.notify();
                });
                // The line below the list is drawn there.
                let _ = shell.update(cx, |_, cx| cx.notify());
            });
            list.update(cx, |list, _| list.delegate_mut()._asking = asking);
        }
        Some(list)
    }
}
